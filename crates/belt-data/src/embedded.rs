//! The data files, compiled into the crate, and their loader.

use std::sync::LazyLock;

use serde::de::DeserializeOwned;

use crate::{KnownFile, PortedTable, Readers, SymbolTable, TypeTable, ValuesFile};

/// The table of the US executable, which the decompilation describes.
const US_TABLE: &str = include_str!("../../../data/symbols/us.json");
/// One file for each of the other executables.
const PORTED_TABLES: &[&str] = &[
    include_str!("../../../data/symbols/czech.json"),
    include_str!("../../../data/symbols/danish.json"),
    include_str!("../../../data/symbols/dutch.json"),
    include_str!("../../../data/symbols/finnish.json"),
    include_str!("../../../data/symbols/french.json"),
    include_str!("../../../data/symbols/german.json"),
    include_str!("../../../data/symbols/italian.json"),
    include_str!("../../../data/symbols/norwegian.json"),
    include_str!("../../../data/symbols/polish.json"),
    include_str!("../../../data/symbols/russian.json"),
    include_str!("../../../data/symbols/spanish.json"),
    include_str!("../../../data/symbols/swedish.json"),
    include_str!("../../../data/symbols/uk.json"),
];
const TYPE_TABLE: &str = include_str!("../../../data/types.json");

/// The name and the text of a values file.
macro_rules! values_file {
    ($name:literal) => {
        ($name, include_str!(concat!("../../../data/values/", $name)))
    };
}
/// The values files, in the order in which the Values tool lists their groups.
const VALUES_FILES: &[(&str, &str)] = &[
    values_file!("player.json"),
    values_file!("world.json"),
    values_file!("game.json"),
    values_file!("input.json"),
    values_file!("render.json"),
    values_file!("levels.json"),
    values_file!("actors.json"),
    values_file!("common.json"),
];

/// The known files, as `cargo xtask known` sorts them.
static KNOWN_FILES: LazyLock<Vec<KnownFile>> =
    LazyLock::new(|| parse(include_str!("../../../data/known/files.json")));

/// The readers file. It is written by hand, so the message names it.
static READERS: LazyLock<Readers> = LazyLock::new(|| {
    let json = include_str!("../../../data/readers.json");
    serde_json::from_str(json).unwrap_or_else(|error| panic!("readers.json: {error}"))
});

/// The symbol table of every executable, the US one first: the others are made from it.
static TABLES: LazyLock<Vec<SymbolTable>> = LazyLock::new(|| {
    let us: SymbolTable = parse(US_TABLE);
    let ported = PORTED_TABLES.iter().map(|json| parse::<PortedTable>(json));
    let mut tables: Vec<SymbolTable> = ported.map(|ported| ported.symbols(&us)).collect();
    tables.insert(0, us);
    tables
});

/// The symbol table of the executable with this SHA-256, if there is one.
pub fn symbol_table(sha256: &[u8; 32]) -> Option<&'static SymbolTable> {
    let sha256 = hex(sha256);
    TABLES.iter().find(|table| table.build.sha256 == sha256)
}

/// The symbol table of every executable, the US one first.
pub fn symbol_tables() -> &'static [SymbolTable] {
    &TABLES
}

pub fn type_table() -> TypeTable {
    parse(TYPE_TABLE)
}

/// The release that has the file with this SHA-256, if one is known. Of several releases
/// with the file it is the one that was uploaded first.
pub fn known_file(sha256: &[u8; 32]) -> Option<&'static KnownFile> {
    let sha256 = hex(sha256);
    KNOWN_FILES.iter().find(|file| file.sha256 == sha256)
}

/// The known files, in the order of their list: by the time of the upload first.
pub fn known_files() -> &'static [KnownFile] {
    &KNOWN_FILES
}

/// The values files in the order of the Values tool, each with its name.
pub fn values_files() -> Vec<(&'static str, ValuesFile)> {
    let file = |&(name, json)| match serde_json::from_str(json) {
        Ok(file) => (name, file),
        // These files are written by hand, so the message names the file.
        Err(error) => panic!("{name}: {error}"),
    };
    VALUES_FILES.iter().map(file).collect()
}

/// Who reads the random table: the readers file.
pub fn readers() -> &'static Readers {
    &READERS
}

fn parse<T: DeserializeOwned>(json: &str) -> T {
    serde_json::from_str(json).expect("the tests of this crate parse every data file")
}

/// Bytes in lowercase hexadecimal, as the data files write a SHA-256.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::{Value, from_value, json, to_value};

    use super::*;
    use crate::SymbolKind::{Function, Global};
    use crate::{Broken, TypeKind, TypeRef};

    const US: &str = "023eb6a9459443b34d24cf685591bfeb3b95e1acf579405f6d8fa4407ccbdaf0";

    /// The SHA-256 of an executable, from its hexadecimal form.
    fn hash(text: &str) -> [u8; 32] {
        std::array::from_fn(|index| u8::from_str_radix(&text[2 * index..][..2], 16).unwrap())
    }

    #[test]
    fn us_symbols() {
        let table = symbol_table(&hash(US)).unwrap();
        assert_eq!(table.build.image_base, 0x0040_0000);
        let symbol = |name: &str| {
            let symbol = &table.symbols[name];
            (symbol.kind, symbol.address, to_value(&symbol.ty).unwrap())
        };
        let buzz = json!("Toy2::BuzzActor");
        assert_eq!(symbol("Toy2::g_buzzActor"), (Global, 0x0052_F300, buzz));
        let actors = json!({ "array": "Toy2::CreatureActor", "length": 64 });
        assert_eq!(symbol("Toy2::g_levelActors"), (Global, 0x0052_C840, actors));
        let delta = (Global, 0x0052_F2D4, json!("uint32_t"));
        assert_eq!(symbol("Renderer::g_frameDelta"), delta);
        let main_loop = (Function, 0x0049_DFE0, json!(null));
        assert_eq!(symbol("Toy2::Game::MainLoop"), main_loop);
        // 128 entries when the decompilation's APPLY_FIXES is defined.
        let records = json!({ "array": { "pointer": "Toy2::Levels::RecordData" }, "length": 96 });
        assert_eq!(symbol("Toy2::Levels::g_recordData").2, records);
    }

    #[test]
    fn no_table_for_another_executable() {
        assert_eq!(symbol_table(&[0; 32]), None);
    }

    #[test]
    fn ported_symbols() {
        let us: SymbolTable = parse(US_TABLE);
        let mut tables = BTreeMap::new();
        for json in PORTED_TABLES {
            let ported: PortedTable = parse(json);
            let table = symbol_table(&hash(&ported.build.sha256)).unwrap();
            assert_eq!((&table.build, &table.source), (&ported.build, &us.source));
            tables.insert(ported.build.label, &table.symbols);
        }
        assert_eq!(tables.len(), 13);

        // The Polish executable is the US one with patches.
        assert_eq!(
            tables["polish"]["Toy2::g_buzzActor"],
            us.symbols["Toy2::g_buzzActor"]
        );
        // The LiveSplit autosplitter reads the player's position, at +8, from 0x530488.
        let buzz = &tables["uk"]["Toy2::g_buzzActor"];
        assert_eq!(
            (buzz.address, &buzz.ty),
            (0x0053_0480, &us.symbols["Toy2::g_buzzActor"].ty)
        );
        assert_eq!(tables["uk"]["Toy2::Game::MainLoop"].address, 0x0049_F060);
        // The table has 128 entries there, which is not what its type says.
        assert!(!tables["uk"].contains_key("Toy2::Levels::g_recordData"));
    }

    #[test]
    fn types() {
        let table = type_table();
        let field = |ty: &str, name: &str| {
            let TypeKind::Struct(fields) = &table.types[ty].kind else {
                panic!("{ty} is not a struct");
            };
            let field = fields.iter().find(|field| field.name == name).unwrap();
            (field.offset, to_value(&field.ty).unwrap())
        };
        assert_eq!(table.types["Toy2::BuzzActor"].size, 0xA0);
        let actors: TypeRef =
            from_value(json!({ "array": "Toy2::CreatureActor", "length": 64 })).unwrap();
        assert_eq!(table.size_of(&actors), 64 * 0x9C);
        let pointers: TypeRef =
            from_value(json!({ "array": { "pointer": "char" }, "length": 3 })).unwrap();
        assert_eq!(table.size_of(&pointers), 12);
        assert_eq!(field("Toy2::BuzzActor", "health"), (0x96, json!("int16_t")));
        // RGBA is a union of an unnamed struct and `value`.
        assert_eq!(field("RGBA", "a"), (3, json!("uint8_t")));
        assert_eq!(field("RGBA", "value"), (0, json!("uint32_t")));
        // `data` is a member of an unnamed union type.
        let vertices = json!({ "pointer": "Nu3D::VertexTL" });
        let patch = field("Nu3D::Patch::PatchVertices", "data.verticesTL");
        assert_eq!(patch, (8, vertices));

        let TypeKind::Enum(values) = &table.types["Toy2::Actor::CreatureId"].kind else {
            panic!("not an enum");
        };
        assert_eq!(values["CREATURE_BUZZ"], 0);
    }

    /// The struct, union or enum that a type refers to.
    fn target(ty: &TypeRef) -> Option<&str> {
        match ty {
            TypeRef::Primitive(_) | TypeRef::Decoded { .. } => None,
            TypeRef::Named(name) => Some(name),
            TypeRef::Pointer { pointer: inner } | TypeRef::Array { array: inner, .. } => {
                target(inner)
            }
        }
    }

    #[test]
    fn every_type_reference_resolves() {
        let types = type_table().types;
        let us: SymbolTable = parse(US_TABLE);
        let of_symbols = us.symbols.values().filter_map(|symbol| symbol.ty.as_ref());
        let of_fields = types.values().flat_map(|ty| match &ty.kind {
            TypeKind::Struct(fields) => fields.iter().map(|field| &field.ty).collect(),
            TypeKind::Enum(_) => Vec::new(),
        });
        for name in of_symbols.chain(of_fields).filter_map(target) {
            assert!(types.contains_key(name), "{name}");
        }
    }

    /// The two lists of the known files are as `cargo xtask known` writes them.
    #[test]
    fn known_files() {
        let broken: Vec<Broken> = parse(include_str!("../../../data/known/broken.json"));
        assert!(KNOWN_FILES.is_sorted() && broken.is_sorted());
        for file in KNOWN_FILES.iter() {
            let digit = |digit: u8| digit.is_ascii_digit() || (b'a'..=b'f').contains(&digit);
            assert!(file.sha256.len() == 64 && file.sha256.bytes().all(digit));
            let listed = broken.iter().any(|entry| entry.id == Some(file.id));
            assert!(!listed, "{} is in both lists", file.id);
            // ToyStory2Fix alone has an INI, and each release of it has its defaults.
            let fix = file.path.eq_ignore_ascii_case("scripts/ToyStory2Fix.asi");
            assert_eq!(file.defaults.is_some(), fix, "the defaults of {}", file.id);
        }
    }

    #[test]
    fn known_file_by_sha256() {
        let name = |sha256: &str| {
            let file = known_file(&hash(sha256))?;
            Some((file.repository.as_str(), file.release.as_str()))
        };
        // The `dsound.dll` that ToyStory2Fix ships, which the release has as `dxwrapper.dll`.
        let loader = "096651439bbb95c823c139a8dcc3ea767a7fe6ebd1ee9c9e2c417dd4af7a421b";
        let dxwrapper = ("elishacloud/dxwrapper", "v1.0.2383.20");
        assert_eq!(name(loader), Some(dxwrapper));
        // In `Win32-latest` too, as `dsound.dll`, since 32 seconds after the release.
        let loader = "fb4424b1927e447c64d097bd78db0ce5805ae1e4b28307cabdb92a037edcbefa";
        let ultimate = ("ThirteenAG/Ultimate-ASI-Loader", "v10.0.5");
        assert_eq!(name(loader), Some(ultimate));
        // The 32-bit `SDL3.dll` of SDL 3.4.22, which the release has in two of its archives.
        let sdl = "2aee8bc9b9dc4fdb00890013ab872dbdd4f04c2c474f9d6f96c116835d0d6ef8";
        assert_eq!(name(sdl), Some(("libsdl-org/SDL", "release-3.4.22")));
        assert_eq!(name(US), None);
    }

    /// Writing a table gives the content of its file.
    #[test]
    fn round_trip() {
        let file = |json| serde_json::from_str::<Value>(json).unwrap();
        assert_eq!(
            to_value(parse::<SymbolTable>(US_TABLE)).unwrap(),
            file(US_TABLE)
        );
        for &json in PORTED_TABLES {
            assert_eq!(to_value(parse::<PortedTable>(json)).unwrap(), file(json));
        }
        assert_eq!(to_value(type_table()).unwrap(), file(TYPE_TABLE));
    }
}
