//! Type layouts and the types of globals, read from C++ source through libclang.

use std::collections::HashSet;
use std::collections::btree_map::{BTreeMap, Entry};

use belt_data::{Field, Primitive, Type, TypeKind, TypeRef};
use clang::diagnostic::Severity;
use clang::source::Location;
use clang::{Clang, Entity, EntityKind, Index, Unsaved};

type Result<T> = std::result::Result<T, String>;

pub struct Layouts {
    /// The structs, unions and enums that the source defines outside system headers, and
    /// every type that those and the globals refer to. By qualified name.
    pub types: BTreeMap<String, Type>,
    /// The type of the global of each definition, or `None` where the definition does not
    /// compile.
    pub globals: Vec<Option<TypeRef>>,
}

/// The name of the compiled text. No such file needs to exist.
const MAIN: &str = "utility-belt.cpp";

/// Compiles `source`, followed by one line for each of `definitions`, for the game's target.
/// `arguments` go to the compiler, and it finds `files` as if they were on disk.
pub fn parse(
    arguments: &[String],
    files: &[Unsaved],
    source: &str,
    definitions: &[&str],
) -> Result<Layouts> {
    let first_definition = source.lines().count() + 1;
    let lines: Vec<&str> = source.lines().chain(definitions.iter().copied()).collect();
    let mut files = files.to_vec();
    files.push(Unsaved::new(MAIN, lines.join("\n")));
    // Without the limit of 0, the compiler stops after 20 errors.
    let mut all_arguments = vec!["-xc++", "--target=i686-pc-windows-msvc", "-ferror-limit=0"];
    all_arguments.extend(arguments.iter().map(String::as_str));

    let clang = Clang::new()?;
    let index = Index::new(&clang, false, false);
    let unit = index
        .parser(MAIN)
        .arguments(&all_arguments)
        .unsaved(&files)
        .parse()?;
    let main = unit.get_file(MAIN);
    // The index of the definition on the line of a location.
    let definition_at = |location: Location| {
        let definition = (location.line as usize).checked_sub(first_definition);
        definition.filter(|_| location.file == main)
    };

    // An error in a definition leaves its global without a type. Any other error ends the
    // run. That includes a size assertion of the source that does not hold.
    let mut failed = HashSet::new();
    for diagnostic in unit.get_diagnostics() {
        if diagnostic.get_severity() >= Severity::Error {
            // For an error inside a macro, this is the place where the macro is used.
            let location = diagnostic.get_location().get_file_location();
            let Some(definition) = definition_at(location) else {
                let file = location.file.map(|file| file.get_path());
                let (file, text) = (file.unwrap_or_default(), diagnostic.get_text());
                return Err(format!("{}:{}: {text}", file.display(), location.line));
            };
            failed.insert(definition);
        }
    }

    let mut found = Vec::new();
    declarations(unit.get_entity(), &mut found);
    let mut referenced = Vec::new();
    let mut globals = vec![None; definitions.len()];
    for entity in found {
        if entity.get_kind() == EntityKind::VarDecl {
            if let Some(location) = entity.get_location()
                && let Some(definition) = definition_at(location.get_file_location())
                && !failed.contains(&definition)
                && let Some(ty) = entity.get_type()
            {
                globals[definition] = Some(type_ref(ty, &mut referenced)?);
            }
        } else if entity.is_definition() && !entity.is_anonymous() {
            referenced.push(entity);
        }
    }

    let mut types = BTreeMap::new();
    while let Some(definition) = referenced.pop() {
        if let Entry::Vacant(entry) = types.entry(qualified_name(definition)?) {
            entry.insert(layout(definition, &mut referenced)?);
        }
    }
    Ok(Layouts { types, globals })
}

/// Finds the variables and the struct, union and enum declarations outside system headers,
/// in `scope` and in the namespaces and records inside it.
fn declarations<'tu>(scope: Entity<'tu>, found: &mut Vec<Entity<'tu>>) {
    for entity in scope.get_children() {
        if entity.is_in_system_header() {
            continue;
        }
        match entity.get_kind() {
            EntityKind::Namespace => declarations(entity, found),
            EntityKind::StructDecl | EntityKind::UnionDecl | EntityKind::ClassDecl => {
                found.push(entity);
                declarations(entity, found);
            }
            EntityKind::EnumDecl | EntityKind::VarDecl => found.push(entity),
            _ => {}
        }
    }
}

/// The layout of a struct, union or enum. Adds the definitions it refers to to `referenced`.
fn layout<'tu>(definition: Entity<'tu>, referenced: &mut Vec<Entity<'tu>>) -> Result<Type> {
    let ty = definition.get_type().expect("a definition has a type");
    let kind = if definition.get_kind() == EntityKind::EnumDecl {
        let values = definition.get_children().into_iter();
        let value = |value: Entity| Some((value.get_name()?, value.get_enum_constant_value()?.0));
        TypeKind::Enum(values.filter_map(value).collect())
    } else {
        TypeKind::Struct(fields(ty, 0, "", referenced)?)
    };
    let size = ty.get_sizeof()? as u32;
    Ok(Type { size, kind })
}

/// The fields of a struct or union, with `base` added to their offsets and `prefix` before
/// their names.
fn fields<'tu>(
    record: clang::Type<'tu>,
    base: u32,
    prefix: &str,
    referenced: &mut Vec<Entity<'tu>>,
) -> Result<Vec<Field>> {
    let mut fields = Vec::new();
    for field in record.get_fields().unwrap_or_default() {
        let name = format!("{prefix}{}", field.get_name().unwrap_or_default());
        if field.is_bit_field() {
            let record = record.get_display_name();
            return Err(format!(
                "{record} has the bit-field {name}, which the type data cannot describe"
            ));
        }
        let offset = base + (field.get_offset_of_field()? / 8) as u32;
        let ty = field.get_type().expect("a field has a type");
        let ty = ty.get_canonical_type();
        // A struct or union without a name of its own cannot be referred to, so its fields
        // join those of the enclosing struct.
        let unnamed = ty
            .get_declaration()
            .filter(|member| ty.get_kind() == clang::TypeKind::Record && member.is_anonymous());
        match unnamed {
            // `struct { ... };`
            Some(member) if member.is_anonymous_record_decl() => {
                fields.extend(self::fields(ty, offset, prefix, referenced)?);
            }
            // `struct { ... } name;`
            Some(_) => fields.extend(self::fields(ty, offset, &format!("{name}."), referenced)?),
            None => fields.push(Field {
                name,
                offset,
                ty: type_ref(ty, referenced)?,
            }),
        }
    }
    Ok(fields)
}

/// The reference to a type. Adds the definitions of the structs, unions and enums in it to
/// `referenced`.
fn type_ref<'tu>(ty: clang::Type<'tu>, referenced: &mut Vec<Entity<'tu>>) -> Result<TypeRef> {
    use clang::TypeKind as Kind;
    let ty = ty.get_canonical_type();
    let primitive = match ty.get_kind() {
        Kind::ConstantArray | Kind::IncompleteArray => {
            let element = ty.get_element_type().expect("an array has an element type");
            return Ok(TypeRef::Array {
                array: Box::new(type_ref(element, referenced)?),
                length: ty.get_size().unwrap_or(0) as u32,
            });
        }
        Kind::Pointer => {
            let pointee = ty.get_pointee_type().expect("a pointer has a pointee type");
            return Ok(TypeRef::Pointer {
                pointer: Box::new(type_ref(pointee, referenced)?),
            });
        }
        Kind::Record | Kind::Enum => {
            // A type that is declared and never defined has no layout.
            let Some(definition) = ty
                .get_declaration()
                .and_then(|entity| entity.get_definition())
            else {
                return Ok(TypeRef::Primitive(Primitive::Void));
            };
            referenced.push(definition);
            return Ok(TypeRef::Named(qualified_name(definition)?));
        }
        Kind::Void | Kind::FunctionPrototype => Primitive::Void,
        Kind::CharS => Primitive::Char,
        Kind::UChar => Primitive::U8,
        Kind::Short => Primitive::I16,
        Kind::UShort => Primitive::U16,
        // `long` has 32 bits for the game's target.
        Kind::Int | Kind::Long => Primitive::I32,
        Kind::UInt | Kind::ULong => Primitive::U32,
        Kind::LongLong => Primitive::I64,
        Kind::Float => Primitive::F32,
        _ => return Err(format!("unsupported type {}", ty.get_display_name())),
    };
    Ok(TypeRef::Primitive(primitive))
}

/// The name of a struct, union or enum with its namespaces and enclosing structs.
fn qualified_name(definition: Entity) -> Result<String> {
    if definition.is_anonymous() {
        let name = definition.get_name().unwrap_or_default();
        return Err(format!("{name} cannot be referred to by name"));
    }
    let mut names = Vec::new();
    let mut entity = definition;
    // The chain of scopes ends at the translation unit, which has no parent.
    while let Some(scope) = entity.get_semantic_parent() {
        // An `extern "C"` block is a scope without a name.
        names.extend(entity.get_name());
        entity = scope;
    }
    names.reverse();
    Ok(names.join("::"))
}

#[cfg(test)]
mod tests {
    use serde_json::{json, to_value};

    use super::*;

    // The line marker with flag 3 starts a system header, the one with flag 2 returns from it.
    const SOURCE: &str = r#"
typedef int int32_t;
typedef unsigned char uint8_t;

# 1 "sdk.h" 1 3
typedef struct tagRECT { long left; unsigned long top; } RECT;
struct Unused { int value; };
# 9 "utility-belt.cpp" 2

struct Opaque;

union Color
{
	struct
	{
		uint8_t b, g, r, a;
	};
	unsigned int value;
};

namespace Game
{
	enum Mode { MODE_IDLE, MODE_RUN = 5, MODE_OFF = -1 };

	struct Actor
	{
		struct Part
		{
			float weight;
			const char* name;
		};

		int32_t position[3];
		Color colors[2];
		union
		{
			Actor* next;
			Opaque* other;
		} link;
		Mode mode;
		Part part;
		RECT bounds;
		void (*update)(Actor* actor);
		long long id;
		short unused;
		unsigned short tail[];
	};

	struct Font
	{
		static int32_t g_height;
	};
}
"#;

    // One test for every case: tests run in parallel, and only one `Clang` can exist at a time.
    #[test]
    fn reads_layouts() {
        let definitions = [
            "namespace Game { Actor* g_actors[4]; }",
            "namespace Game { int32_t Font::g_height; }",
            "Missing g_missing;",
            "static RECT g_bounds;",
        ];
        let layouts = parse(&[], &[], SOURCE, &definitions).unwrap();
        let field =
            |name: &str, offset: u32, ty| json!({ "name": name, "offset": offset, "type": ty });
        let types = json!({
            "Color": { "size": 4, "fields": [
                field("b", 0, json!("uint8_t")),
                field("g", 1, json!("uint8_t")),
                field("r", 2, json!("uint8_t")),
                field("a", 3, json!("uint8_t")),
                field("value", 0, json!("uint32_t")),
            ] },
            "Game::Actor": { "size": 64, "fields": [
                field("position", 0, json!({ "array": "int32_t", "length": 3 })),
                field("colors", 12, json!({ "array": "Color", "length": 2 })),
                field("link.next", 20, json!({ "pointer": "Game::Actor" })),
                field("link.other", 20, json!({ "pointer": "void" })),
                field("mode", 24, json!("Game::Mode")),
                field("part", 28, json!("Game::Actor::Part")),
                field("bounds", 36, json!("tagRECT")),
                field("update", 44, json!({ "pointer": "void" })),
                field("id", 48, json!("int64_t")),
                field("unused", 56, json!("int16_t")),
                field("tail", 58, json!({ "array": "uint16_t", "length": 0 })),
            ] },
            "Game::Actor::Part": { "size": 8, "fields": [
                field("weight", 0, json!("float")),
                field("name", 4, json!({ "pointer": "char" })),
            ] },
            "Game::Font": { "size": 1, "fields": [] },
            "Game::Mode": { "size": 4, "values": { "MODE_IDLE": 0, "MODE_OFF": -1, "MODE_RUN": 5 } },
            "tagRECT": { "size": 8, "fields": [
                field("left", 0, json!("int32_t")),
                field("top", 4, json!("uint32_t")),
            ] },
        });
        assert_eq!(to_value(&layouts.types).unwrap(), types);
        let globals = json!([{ "array": { "pointer": "Game::Actor" }, "length": 4 }, "int32_t", null, "tagRECT"]);
        assert_eq!(to_value(&layouts.globals).unwrap(), globals);

        let bit_field = parse(&[], &[], "struct Flags { unsigned int low : 4; };", &[]);
        assert!(bit_field.is_err_and(|error| error.contains("bit-field")));
        let assertion = parse(
            &[],
            &[],
            "typedef char holds[sizeof(long) == 8 ? 1 : -1];",
            &[],
        );
        assert!(assertion.is_err_and(|error| error.contains("negative size")));
    }
}
