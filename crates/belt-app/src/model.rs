//! The game model: the symbols and types of the connected build, name resolution, the layout
//! and decoding of typed values, and what the values files say about them.

use std::collections::BTreeMap;
use std::iter;
use std::ops::Range;

use belt_data::{
    BitEntry, CommonEntry, FieldEntry, FlagSet, KnownValue, Primitive, Readout, Section, Symbol,
    TypeKind, TypeRef, TypeTable, Unit, symbol_table, type_table, values_files,
};
use belt_protocol::Identity;

/// The tables of one build and the values files. Every name of a type, a flag set or an enum
/// in them is in its table: the tests of `belt-data` check the data files for that, and
/// `named` checks the names it is given.
pub struct Model {
    symbols: BTreeMap<String, Symbol>,
    layouts: TypeTable,
    /// The flag sets of the values files, by name.
    sets: BTreeMap<String, FlagSet>,
    /// What the values files say about a field or a global, by `Type.field` or its name.
    fields: BTreeMap<String, FieldEntry>,
    /// The groups of the values files in the order of the Values tool: the name of each and
    /// its values.
    pub groups: Vec<(String, Vec<Value>)>,
    /// The common list of the values files, by its sections.
    pub common: Vec<Section>,
}

/// A part of a value: its step in a path (`.field` or `[index]`), where its bytes are in the
/// value, and its type.
pub type Part<'a> = (String, Range<usize>, &'a TypeRef);

/// A value of a group of the values files.
pub struct Value {
    /// Its label, its place and what the group says about it.
    pub known: KnownValue,
    /// The address and the type of its place in the connected build, or what that lacks:
    /// `no symbol` with the name.
    pub at: Result<(u32, TypeRef), String>,
    /// Why a write to its place can break the game.
    pub hazard: Option<String>,
}

impl Value {
    /// What the group says about the value, and the hazard of its place.
    pub fn about(&self) -> About<'_> {
        About {
            unit: self.known.unit,
            note: self.known.note.as_deref(),
            unseen: !self.known.seen,
            hazard: self.hazard.as_deref(),
        }
    }
}

/// What the values files say about a value.
#[derive(Clone, Copy, Default)]
pub struct About<'a> {
    /// The scale of the numbers in it.
    pub unit: Option<Unit>,
    pub note: Option<&'a str>,
    /// Whether nothing has confirmed the unit and the note.
    unseen: bool,
    /// Why a write can break the game.
    pub hazard: Option<&'a str>,
}

impl<'a> About<'a> {
    /// What follows the name of the value where it is shown: a question mark while it is
    /// not confirmed.
    pub fn mark(&self) -> &'static str {
        if self.unseen { "?" } else { "" }
    }

    /// What holds for a part of the value, given the entry of the part. The unit and the
    /// hazard of a struct or an array hold for what is in it.
    fn part(self, entry: Option<&'a FieldEntry>) -> Self {
        let Some(entry) = entry else {
            return Self {
                note: None,
                unseen: false,
                ..self
            };
        };
        Self {
            unit: entry.unit.or(self.unit),
            note: entry.note.as_deref(),
            // An entry with only a set, an enum or a hazard says nothing to confirm.
            unseen: !entry.seen && (entry.unit.is_some() || entry.note.is_some()),
            hazard: entry.hazard.as_deref().or(self.hazard),
        }
    }
}

impl Model {
    /// The tables for the game with this identity, or why its build is unsupported.
    pub fn load(identity: &Identity) -> Result<Self, String> {
        let table = symbol_table(&identity.exe_sha256)
            .ok_or("unsupported build: no symbol table for this executable")?;
        // The addresses in the table hold for one image base.
        let (loaded, expected) = (identity.image_base, table.build.image_base);
        if loaded != expected {
            return Err(format!(
                "unsupported build: loaded at {loaded:#010X}, \
                 the symbol table is for {expected:#010X}"
            ));
        }
        Ok(Self::new(&table.symbols))
    }

    /// The model of the build with these symbols.
    pub fn new(symbols: &BTreeMap<String, Symbol>) -> Self {
        let (mut symbols, mut layouts) = (symbols.clone(), type_table());
        let (mut sets, mut fields) = (BTreeMap::new(), BTreeMap::new());
        let (mut groups, mut common) = (Vec::new(), Vec::new());
        for (_, file) in values_files() {
            sets.extend(file.bits);
            fields.extend(file.fields);
            groups.extend(file.groups);
            common.extend(file.common);
        }
        // An integer with a set or an enum gets the decoded form of its type.
        for (key, entry) in &fields {
            if let Some(names) = entry.bits.as_ref().or(entry.enumeration.as_ref()) {
                decode(&mut symbols, &mut layouts, key, names);
            }
        }
        let mut model = Self {
            symbols,
            layouts,
            sets,
            fields,
            groups: Vec::new(),
            common,
        };
        let resolved = |known: KnownValue| Value {
            at: model.typed(&known.place, None),
            hazard: model.about(&known.place).hazard.map(String::from),
            known,
        };
        let groups = groups.into_iter().map(|group| {
            let values = group.values.into_iter().map(resolved);
            (group.name, values.collect())
        });
        model.groups = groups.collect();
        model
    }

    /// The value that a group of the values files has at a place.
    pub fn known(&self, place: &str) -> Option<&Value> {
        let mut values = self.groups.iter().flat_map(|(_, values)| values);
        values.find(|value| value.known.place == place)
    }

    /// The readouts of the common list that a group lists too.
    pub fn readouts<'a>(&'a self, group: &'a str) -> impl Iterator<Item = &'a Readout> {
        let entries = self.common.iter().flat_map(|section| &section.values);
        entries.filter_map(move |entry| match entry {
            CommonEntry::Readout(readout) if readout.group.as_deref() == Some(group) => {
                Some(readout)
            }
            _ => None,
        })
    }

    /// The address of a symbol, or of the part of it that the `.field` and `[index]` steps
    /// after its name lead to, and the type of what is there. Functions and some globals
    /// have no type.
    pub fn place(&self, path: &str) -> Result<(u32, Option<TypeRef>), String> {
        let (address, ty, _) = self.resolve(path)?;
        Ok((address, ty.cloned()))
    }

    /// The address of a symbol or of a part of it, as `place` resolves it.
    pub fn address(&self, path: &str) -> Result<u32, String> {
        Ok(self.resolve(path)?.0)
    }

    /// What the values files say about the value at a place. Nothing, if there is no such
    /// place.
    pub fn about(&self, path: &str) -> About<'_> {
        let resolved = self.resolve(path);
        resolved.map(|(.., about)| about).unwrap_or_default()
    }

    /// Why a write to a place can break the game, if the values files have a reason: the
    /// hazard of the first number in it that has one.
    pub fn hazard(&self, path: &str) -> Option<&str> {
        let (_, ty) = self.typed(path, None).ok()?;
        let mut scalars = self.scalars(&ty).into_iter();
        scalars.find_map(|(step, ..)| self.about(&format!("{path}{step}")).hazard)
    }

    /// What the values files say about the part of a value that `step` leads to, given the
    /// type of the value and what they say about it.
    pub fn part<'a>(&'a self, about: About<'a>, ty: &TypeRef, step: &str) -> About<'a> {
        // The key of a field is `Type.field`, and its step is `.field`.
        about.part(match ty {
            TypeRef::Named(owner) => self.fields.get(&format!("{owner}{step}")),
            _ => None,
        })
    }

    /// Resolves the path of a place: its address, the type of what is there, and what the
    /// values files say about it.
    fn resolve(&self, path: &str) -> Result<(u32, Option<&TypeRef>, About<'_>), String> {
        let (name, mut rest) = path.split_at(path.find(['.', '[']).unwrap_or(path.len()));
        let symbol = self.symbols.get(name);
        let symbol = symbol.ok_or_else(|| format!("no symbol {name}"))?;
        let (mut address, mut ty) = (symbol.address, symbol.ty.as_ref());
        let mut about = About::default().part(self.fields.get(name));
        while !rest.is_empty() {
            let step = ty.and_then(|of| Some((of, self.step(of, rest)?)));
            let (of, (offset, part, after)) =
                step.ok_or_else(|| format!("{path}: no field or element {rest}"))?;
            about = self.part(about, of, &rest[..rest.len() - after.len()]);
            (address, ty, rest) = (address + offset, Some(part), after);
        }
        Ok((address, ty, about))
    }

    /// The address and the type of a value, from the arguments of a `read` that prints
    /// values: `place` is a number in the format of the command line or the path of a
    /// place, and `ty` names the type to see the value as. Without `ty` the place has to
    /// have a type.
    pub fn typed(&self, place: &str, ty: Option<&str>) -> Result<(u32, TypeRef), String> {
        let (address, own) = if is_number(place) {
            (number(place)?, None)
        } else {
            self.place(place)?
        };
        let ty = match ty {
            Some(name) => self.named(name)?,
            None => own.ok_or_else(|| format!("{place} has no type"))?,
        };
        Ok((address, ty))
    }

    /// The address and the size of the value at a place, which has to have a type.
    pub fn range(&self, place: &str) -> Result<(u32, u32), String> {
        let (address, ty) = self.typed(place, None)?;
        Ok((address, self.size(&ty)))
    }

    /// The struct, union or enum with this name.
    pub fn named(&self, name: &str) -> Result<TypeRef, String> {
        if self.layouts.types.contains_key(name) {
            Ok(TypeRef::Named(name.to_owned()))
        } else {
            Err(format!("no type {name}"))
        }
    }

    /// Takes the first step of `path` into a value: the offset and type of that part, and
    /// the rest of the path.
    fn step<'a, 'p>(
        &'a self,
        ty: &'a TypeRef,
        path: &'p str,
    ) -> Option<(u32, &'a TypeRef, &'p str)> {
        if let TypeRef::Array { array, length } = ty {
            let (index, rest) = path.strip_prefix('[')?.split_once(']')?;
            let index = index.parse::<u32>().ok().filter(|index| index < length)?;
            return Some((index * self.size(array), array, rest));
        }
        // A field name can contain a dot, as in `data.vertices`, so the path is not split.
        self.parts(ty).find_map(|(step, bytes, part)| {
            let rest = path.strip_prefix(step.as_str())?;
            let ends = rest.is_empty() || rest.starts_with(['.', '[']);
            ends.then_some((bytes.start as u32, part, rest))
        })
    }

    /// The size of a value in bytes: 0 for a flexible array member, whose length is 0.
    pub fn size(&self, ty: &TypeRef) -> u32 {
        self.layouts.size_of(ty)
    }

    /// The fields of a struct or the elements of an array. A scalar has no parts. The fields
    /// of a union overlap.
    pub fn parts<'a>(&'a self, ty: &'a TypeRef) -> Box<dyn Iterator<Item = Part<'a>> + 'a> {
        match ty {
            TypeRef::Named(name) => match &self.layouts.types[name].kind {
                TypeKind::Struct(fields) => Box::new(fields.iter().map(|field| {
                    let start = field.offset as usize;
                    let bytes = start..start + self.size(&field.ty) as usize;
                    (format!(".{}", field.name), bytes, &field.ty)
                })),
                TypeKind::Enum(_) => Box::new(iter::empty()),
            },
            TypeRef::Array { array, length } => {
                let size = self.size(array) as usize;
                Box::new((0..*length as usize).map(move |index| {
                    let bytes = index * size..(index + 1) * size;
                    (format!("[{index}]"), bytes, &**array)
                }))
            }
            TypeRef::Primitive(_) | TypeRef::Pointer { .. } | TypeRef::Decoded { .. } => {
                Box::new(iter::empty())
            }
        }
    }

    /// The scalars in a value: every part that has no parts itself, with its path from the
    /// value.
    pub fn scalars<'a>(&'a self, ty: &'a TypeRef) -> Vec<Part<'a>> {
        let mut parts = self.parts(ty).peekable();
        if parts.peek().is_none() {
            return vec![(String::new(), 0..self.size(ty) as usize, ty)];
        }
        let scalars = parts.flat_map(|(step, bytes, part)| {
            let scalars = self.scalars(part).into_iter();
            scalars.map(move |(path, inner, ty)| {
                let bytes = bytes.start + inner.start..bytes.start + inner.end;
                (format!("{step}{path}"), bytes, ty)
            })
        });
        scalars.collect()
    }

    /// The value of a scalar as text: a number, the number and name of an enumerator, the
    /// address in a pointer, or a flag value with the names of its bits. A `char` array has
    /// a value too: its text. Empty for any other type without a value of its own.
    pub fn value(&self, ty: &TypeRef, bytes: &[u8]) -> String {
        match ty {
            TypeRef::Array { array, .. } if **array == TypeRef::Primitive(Primitive::Char) => {
                // The game's text has one byte per character and ends with a zero byte.
                let text = bytes
                    .iter()
                    .copied()
                    .take_while(|byte| *byte != 0)
                    .map(char::from);
                let text = text.map(|letter| if letter.is_control() { '.' } else { letter });
                format!("\"{}\"", String::from_iter(text))
            }
            TypeRef::Primitive(Primitive::Void) | TypeRef::Array { .. } => String::new(),
            TypeRef::Primitive(Primitive::F32) => {
                format!("{:?}", f32::from_bits(integer(bytes, false) as u32))
            }
            TypeRef::Primitive(primitive) => integer(bytes, signed(*primitive)).to_string(),
            TypeRef::Pointer { .. } => format!("{:#010X}", integer(bytes, false)),
            TypeRef::Named(name) => match &self.layouts.types[name].kind {
                TypeKind::Struct(_) => String::new(),
                TypeKind::Enum(_) => self.enumerator(name, integer(bytes, true)),
            },
            // An integer with an enum has its own sign.
            TypeRef::Decoded {
                integer: stored,
                names,
            } => match self.sets.get(names) {
                Some(set) => flag_text(set, bytes),
                None => self.enumerator(names, integer(bytes, signed(*stored))),
            },
        }
    }

    /// A value of an enum as text: the number, and the name of the enumerator with that
    /// value if there is one.
    fn enumerator(&self, name: &str, value: i64) -> String {
        let kind = self.layouts.types.get(name).map(|ty| &ty.kind);
        let Some(TypeKind::Enum(values)) = kind else {
            return value.to_string();
        };
        match values.iter().find(|(_, of)| **of == value) {
            Some((name, _)) => format!("{value} {name}"),
            None => value.to_string(),
        }
    }

    /// The flag set that names the bits of a value of this type, if it is a flag value.
    pub fn flags(&self, ty: &TypeRef) -> Option<&FlagSet> {
        match ty {
            TypeRef::Decoded { names, .. } => self.sets.get(names),
            _ => None,
        }
    }

    /// The bits of a name in the flag values of this type.
    pub fn mask(&self, ty: &TypeRef, name: &str) -> Result<u32, String> {
        let entries = self.flags(ty).map_or(&[][..], |set| &set.bits);
        Ok(named_entry(entries, name)?.mask)
    }

    /// The bytes of a scalar from text: a finite `float`, or a number, which for an enum is
    /// its value and for a pointer the address in it. A number is decimal, or hexadecimal
    /// with `0x`, and has to fit the type as a signed or as an unsigned number.
    pub fn encode(&self, ty: &TypeRef, text: &str) -> Result<Vec<u8>, String> {
        let bad = || format!("bad value: {text}");
        if *ty == TypeRef::Primitive(Primitive::F32) {
            let value: f32 = text.parse().map_err(|_| bad())?;
            // `nan`, the infinities and a number too large for a `float` parse too.
            if !value.is_finite() {
                return Err(format!("{text} is not a finite float"));
            }
            return Ok(value.to_le_bytes().to_vec());
        }
        let number = match text.strip_prefix("0x") {
            Some(hex) => i64::from_str_radix(hex, 16),
            None => text.parse(),
        };
        let number = number.map_err(|_| bad())?;
        let bytes = number.to_le_bytes();
        let bytes = bytes.get(..self.size(ty) as usize).ok_or_else(bad)?;
        if integer(bytes, true) != number && integer(bytes, false) != number {
            return Err(format!("{text} does not fit in {} bytes", bytes.len()));
        }
        Ok(bytes.to_vec())
    }
}

/// A number starts with a digit. The names of symbols and types do not.
pub fn is_number(text: &str) -> bool {
    text.starts_with(|first: char| first.is_ascii_digit())
}

/// Decimal, or hexadecimal with `0x`.
pub fn number(text: &str) -> Result<u32, String> {
    let number = match text.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => text.parse(),
    };
    number.map_err(|_| format!("bad number: {text}"))
}

/// The integer in at most eight bytes, as the game stores it: little-endian.
pub fn integer(bytes: &[u8], signed: bool) -> i64 {
    let negative = signed && bytes.last().is_some_and(|last| last & 0x80 != 0);
    let mut buffer = [if negative { 0xFF } else { 0 }; 8];
    buffer[..bytes.len()].copy_from_slice(bytes);
    i64::from_le_bytes(buffer)
}

/// Whether the integers of a primitive type have a sign.
fn signed(primitive: Primitive) -> bool {
    !matches!(primitive, Primitive::U8 | Primitive::U16 | Primitive::U32)
}

/// Puts the names of a flag set or an enum on the integer that a key of the values files
/// stands for: a global, or `Type.field`. Nothing changes if the build lacks it.
fn decode(
    symbols: &mut BTreeMap<String, Symbol>,
    layouts: &mut TypeTable,
    key: &str,
    names: &str,
) -> Option<()> {
    // No name of a type or of a global has a dot. The name of a field can have one.
    let mut ty = match key.split_once('.') {
        None => symbols.get_mut(key)?.ty.as_mut()?,
        Some((owner, name)) => {
            let TypeKind::Struct(fields) = &mut layouts.types.get_mut(owner)?.kind else {
                return None;
            };
            &mut fields.iter_mut().find(|field| field.name == name)?.ty
        }
    };
    // On an array the names are those of every element.
    while let TypeRef::Array { array, .. } = ty {
        ty = array;
    }
    if let TypeRef::Primitive(integer) = *ty {
        let names = names.to_owned();
        *ty = TypeRef::Decoded { integer, names };
    }
    Some(())
}

/// The names of a flag value, in the order of the set: each entry that has one, its name as
/// the views show it, which ends in a question mark while no run has observed it, and the
/// number in its bits.
pub fn names(set: &FlagSet, value: u32) -> impl Iterator<Item = (&BitEntry, String, u32)> {
    set.bits.iter().filter_map(move |entry| {
        let name = entry.name.as_ref()?;
        let mark = if entry.observed() { "" } else { "?" };
        let number = (value & entry.mask) >> entry.mask.trailing_zeros();
        Some((entry, format!("{name}{mark}"), number))
    })
}

/// The entry with a name among the entries of a flag set.
fn named_entry<'a>(entries: &'a [BitEntry], name: &str) -> Result<&'a BitEntry, String> {
    let mut entries = entries.iter();
    let entry = entries.find(|entry| entry.name.as_deref() == Some(name));
    entry.ok_or_else(|| format!("no bits named {name}"))
}

/// The bytes of a flag value with a number stored in the bits of an entry of its set.
pub fn store(bytes: &[u8], entry: &BitEntry, number: u32) -> Vec<u8> {
    let value = integer(bytes, false) as u32 & !entry.mask;
    let value = value | (number << entry.mask.trailing_zeros());
    value.to_le_bytes()[..bytes.len()].to_vec()
}

/// The bytes of a flag value after a named change: `name=number` stores a number in the bits
/// of a name, and `+name` and `-name` store 1 and 0 there, which sets and clears a single bit.
pub fn change(set: &FlagSet, bytes: &[u8], change: &str) -> Result<Vec<u8>, String> {
    let (name, text) = match change.split_once('=') {
        Some(parts) => parts,
        None if change.starts_with('+') => (&change[1..], "1"),
        None if change.starts_with('-') => (&change[1..], "0"),
        None => return Err(format!("bad change: {change}")),
    };
    let entry = named_entry(&set.bits, name)?;
    let number = number(text)?;
    let limit = entry.mask >> entry.mask.trailing_zeros();
    if number > limit {
        return Err(format!("{name} holds at most {limit}"));
    }
    Ok(store(bytes, entry, number))
}

/// A flag value as text: the number in hexadecimal with the digits of its size, the name of
/// each bit that is set, `name=number` for each name of several bits, and `other=` with the
/// set bits that have no name.
fn flag_text(set: &FlagSet, bytes: &[u8]) -> String {
    let digits = 2 + 2 * bytes.len();
    let value = integer(bytes, false) as u32;
    let mut text = format!("{value:#0digits$X}");
    let mut other = value;
    for (entry, name, number) in names(set, value) {
        other &= !entry.mask;
        if entry.mask.count_ones() > 1 {
            text += &format!(" {name}={number}");
        } else if number == 1 {
            text += &format!(" {name}");
        }
    }
    if other != 0 {
        text += &format!(" other={other:#0digits$X}");
    }
    text
}

#[cfg(test)]
pub mod tests {
    use belt_data::{BitKind, BitStatus, symbol_tables};

    use super::*;
    use crate::link::tests::identity;

    const US: [u8; 32] = [
        0x02, 0x3e, 0xb6, 0xa9, 0x45, 0x94, 0x43, 0xb3, 0x4d, 0x24, 0xcf, 0x68, 0x55, 0x91, 0xbf,
        0xeb, 0x3b, 0x95, 0xe1, 0xac, 0xf5, 0x79, 0x40, 0x5f, 0x6d, 0x8f, 0xa4, 0x40, 0x7c, 0xcb,
        0xda, 0xf0,
    ];
    const BASE: u32 = 0x0040_0000;

    fn load(exe_sha256: [u8; 32], image_base: u32) -> Result<Model, String> {
        Model::load(&Identity {
            exe_sha256,
            image_base,
            ..identity()
        })
    }

    /// The model of the US executable, for the tests of the tools too.
    pub fn us() -> Model {
        Model::new(&symbol_tables()[0].symbols)
    }

    #[test]
    fn unsupported_builds() {
        let reason = |sha256, base| load(sha256, base).err().unwrap();
        assert!(reason([0; 32], BASE).starts_with("unsupported build: no symbol table"));
        assert!(reason(US, BASE + 0x1000).starts_with("unsupported build: loaded at 0x00401000"));
    }

    #[test]
    fn places() {
        let model = us();
        // The address, and the size of the type if there is one.
        let place = |path| {
            let (address, ty) = model.place(path).unwrap();
            (address, ty.map(|ty| model.size(&ty)))
        };
        assert_eq!(place("Toy2::g_buzzActor"), (0x0052_F300, Some(0xA0)));
        let actors = 0x0052_C840;
        assert_eq!(place("Toy2::g_levelActors"), (actors, Some(64 * 0x9C)));
        let y = (actors + 3 * 0x9C + 4, Some(4));
        assert_eq!(place("Toy2::g_levelActors[3].transform.pos.y"), y);
        assert_eq!(place("Renderer::g_frameDelta"), (0x0052_F2D4, Some(4)));
        assert_eq!(place("Toy2::Game::MainLoop"), (0x0049_DFE0, None));
        // A member of an unnamed union that is itself a named member: `data.verticesTL`.
        let vertices = (0x009F_2F28 + 8, Some(4));
        assert_eq!(
            place("Renderer::g_FVF_152_Buffer.data.verticesTL"),
            vertices
        );

        for path in [
            "Toy2::g_nope",
            "Toy2::g_levelActors[64]",
            "Toy2::g_levelActors[0",
            "Toy2::g_levelActors.transform",
            "Toy2::g_buzzActor.healthy",
            "Toy2::g_buzzActor.health.x",
            "Toy2::g_buzzActor[0]",
            "Toy2::Game::MainLoop.x",
        ] {
            assert!(model.place(path).is_err(), "{path}");
        }
    }

    #[test]
    fn typed_values() {
        let model = us();
        let buzz = model.named("Toy2::BuzzActor").unwrap();
        let at = |address| Ok((address, buzz.clone()));
        assert_eq!(model.typed("Toy2::g_buzzActor", None), at(0x0052_F300));
        let seen_as = Some("Toy2::BuzzActor");
        assert_eq!(model.typed("0x0052F300", seen_as), at(0x0052_F300));
        let second = 0x0052_C840 + 0x9C;
        assert_eq!(model.typed("Toy2::g_levelActors[1]", seen_as), at(second));

        for (place, ty) in [
            ("0x0052F300", None),
            ("Toy2::Game::MainLoop", None),
            ("0x52F3OO", seen_as),
            ("Toy2::g_buzzActor", Some("Toy2::Nope")),
        ] {
            assert!(model.typed(place, ty).is_err(), "{place}");
        }
    }

    #[test]
    fn scalars_of_a_struct() {
        let model = us();
        let mut actor = [0; 0xA0];
        actor[0x04..0x08].copy_from_slice(&(-1920_i32).to_le_bytes());
        actor[0x34..0x38].copy_from_slice(&[1, 2, 3, 4]);
        actor[0x96..0x98].copy_from_slice(&14_i16.to_le_bytes());
        let buzz = model.named("Toy2::BuzzActor").unwrap();
        let scalars = model.scalars(&buzz).into_iter();
        let values: BTreeMap<String, String> = scalars
            .map(|(path, bytes, ty)| (path, model.value(ty, &actor[bytes])))
            .collect();
        assert_eq!(values.len(), 60);
        assert_eq!(values[".transform.pos.y"], "-1920");
        assert_eq!(values[".health"], "14");
        // The fields of the union RGBA overlap.
        assert_eq!(values[".lightColor.b"], "1");
        assert_eq!(values[".lightColor.a"], "4");
        assert_eq!(values[".lightColor.value"], "67305985");

        // The flexible array member `data` has no bytes.
        let record = model.named("Toy2::Levels::RecordData").unwrap();
        let scalars = model.scalars(&record).into_iter();
        let ranges: Vec<_> = scalars.map(|(path, bytes, _)| (path, bytes)).collect();
        let expected = [
            (".recordCount", 0..2),
            (".recordType", 2..4),
            (".data", 4..4),
        ];
        assert_eq!(
            ranges,
            expected.map(|(path, bytes)| (path.to_owned(), bytes))
        );
    }

    #[test]
    fn values() {
        let model = us();
        let primitive = |primitive, bytes: &[u8]| {
            let ty = TypeRef::Primitive(primitive);
            assert_eq!(model.size(&ty) as usize, bytes.len());
            model.value(&ty, bytes)
        };
        assert_eq!(primitive(Primitive::Char, &[0xFF]), "-1");
        assert_eq!(primitive(Primitive::U8, &[0xFF]), "255");
        assert_eq!(primitive(Primitive::I16, &[0xFE, 0xFF]), "-2");
        assert_eq!(primitive(Primitive::U16, &[0xFE, 0xFF]), "65534");
        assert_eq!(primitive(Primitive::I32, &[0, 0, 0, 0x80]), "-2147483648");
        assert_eq!(primitive(Primitive::U32, &[0, 0, 0, 0x80]), "2147483648");
        assert_eq!(primitive(Primitive::I64, &[0xFF; 8]), "-1");
        assert_eq!(primitive(Primitive::F32, &1.5_f32.to_le_bytes()), "1.5");
        assert_eq!(
            primitive(Primitive::F32, &48000_f32.to_le_bytes()),
            "48000.0"
        );

        let (_, image) = model.typed("NGNLoader::g_ngnImage", None).unwrap();
        assert_eq!(model.value(&image, &[0x78, 0xEA, 0x5B, 0x02]), "0x025BEA78");
        // A `char` array is text up to its first zero byte, without control characters.
        let (_, name) = model.typed("Toy2::g_padPathFile", None).unwrap();
        let text = model.value(&name, b"PAD\\PATH\n\xE9\0BIN\0\0\0");
        assert_eq!(text, "\"PAD\\PATH.\u{E9}\"");

        // Enum values are signed, and a value without an enumerator is only a number.
        let flags = model.named("Renderer::RenderFlags").unwrap();
        let parallax = model.value(&flags, &[0, 0, 0, 0x80]);
        assert_eq!(parallax, "-2147483648 RENDER_PARALLAX_BG");
        let creature = model.named("Toy2::Actor::CreatureId").unwrap();
        assert_eq!(model.value(&creature, &[62, 0, 0, 0]), "62 CREATURE_6_REX");
        assert_eq!(model.value(&creature, &[200, 0, 0, 0]), "200");
    }

    /// Every place of every group and of the common list is a value of the US executable.
    #[test]
    fn places_of_the_groups() {
        let model = us();
        let mut missing = Vec::new();
        let mut check = |list: &str, value: &Value| {
            if let Err(error) = &value.at {
                missing.push(format!("{list}: {}: {error}", value.known.label));
            }
        };
        for (group, values) in &model.groups {
            values.iter().for_each(|value| check(group, value));
        }
        assert!(missing.is_empty(), "\n{}", missing.join("\n"));
        // Every place of the common list is the place of a value of a group.
        let entries = model.common.iter().flat_map(|section| &section.values);
        for entry in entries {
            if let CommonEntry::Value(place) = entry {
                assert!(model.known(place).is_some(), "{place} is in no group");
            }
        }
        // A decoded integer takes its names from a flag set, or else from an enum.
        for set in model.sets.keys() {
            assert!(!model.layouts.types.contains_key(set), "{set}");
        }
    }

    #[test]
    fn flag_values() {
        let named = |mask, name: &str, status| BitEntry {
            mask,
            name: Some(name.into()),
            kind: Some(BitKind::Recomputed),
            status,
            note: None,
        };
        let text = |bits, value: i32, size| {
            let set = FlagSet { width: 16, bits };
            flag_text(&set, &value.to_le_bytes()[..size])
        };
        let flags = || {
            vec![
                named(0x0001, "visible", BitStatus::Rule),
                named(0x0008, "respawn_point_updated", BitStatus::Rule),
                named(0x0010, "instant_death", BitStatus::Bytes),
            ]
        };
        let marked = "0x0019 visible respawn_point_updated instant_death?";
        assert_eq!(text(flags(), 0x0019, 2), marked);
        // A negative number is printed unsigned, and bits without a name are `other`.
        let negative = "0x8009 visible respawn_point_updated other=0x8000";
        assert_eq!(text(flags(), -32759, 2), negative);
        // A place that is wider than its set.
        let wide = "0x00010010 instant_death? other=0x00010000";
        assert_eq!(text(flags(), 0x0001_0010, 4), wide);
        // A name of several bits is a number, also when it is 0.
        let vertex = || {
            vec![
                named(0x01, "position", BitStatus::Bytes),
                named(0x02, "normal", BitStatus::Bytes),
                named(0x04, "color", BitStatus::Bytes),
                named(0x08, "specular", BitStatus::Bytes),
                named(0xF0, "texture_sets", BitStatus::Bytes),
            ]
        };
        let format = "0x00000017 position? normal? color? texture_sets?=1";
        assert_eq!(text(vertex(), 0x17, 4), format);
        let zero = "0x0100 texture_sets?=0 other=0x0100";
        assert_eq!(text(vertex(), 0x0100, 2), zero);
    }

    /// The fields and globals that the values files give a set or an enum.
    #[test]
    fn decoded_values() {
        let model = us();
        // Without the question marks, which go when a run observes a name.
        let value = |place: &str, bytes: &[u8]| {
            let (_, ty) = model.typed(place, None).unwrap();
            assert_eq!(model.size(&ty) as usize, bytes.len(), "{place}");
            model.value(&ty, bytes).replace('?', "")
        };
        let flags = value("Toy2::g_buzzActor.actorFlags", &[0x49, 0]);
        assert_eq!(flags, "0x0049 visible respawn_point_updated launched");
        let contact = value("Toy2::g_buzzActor.collisionFlags", &[1, 1]);
        assert_eq!(contact, "0x0101 floor_contact=1 substep_floor_contact=1");
        let action = value("Toy2::Buzz::g_buzzActionState", &[1, 0, 0, 0]);
        assert_eq!(action, "0x00000001 grounded");
        // On an array the set is that of every element.
        assert_eq!(value("SaveManager::g_save0Data.tokens[15]", &[0]), "0x00");

        // An integer with an enum has its own sign.
        let creature = "Toy2::g_levelActors[0].creatureId";
        assert_eq!(value(creature, &[6, 0]), "6 CREATURE_SHEEP");
        assert_eq!(value(creature, &[0xFF, 0xFF]), "-1");
        let spawned = "RawLoader::g_creatureListRam[0].creatureId";
        assert_eq!(value(spawned, &[0xFF]), "255 CREATURE_INVALID");

        // A decoded integer is written as a number.
        let (_, flags) = model.typed("Toy2::g_buzzActor.actorFlags", None).unwrap();
        assert_eq!(model.encode(&flags, "0x8009"), Ok(vec![0x09, 0x80]));
    }

    #[test]
    fn named_changes() {
        let model = us();
        let changed = |place, bytes: &[u8], text| {
            let (_, ty) = model.typed(place, None).unwrap();
            change(model.flags(&ty).unwrap(), bytes, text)
        };
        let flags = |bytes, text| changed("Toy2::g_buzzActor.actorFlags", bytes, text);
        assert_eq!(flags(&[0x09, 0], "+flashing"), Ok(vec![0x29, 0]));
        assert_eq!(flags(&[0x29, 1], "-visible"), Ok(vec![0x28, 1]));
        assert_eq!(flags(&[0x29, 0], "flashing=0"), Ok(vec![0x09, 0]));
        let contact = |bytes, text| changed("Toy2::g_buzzActor.collisionFlags", bytes, text);
        let substep = contact(&[1, 1], "substep_floor_contact=0x80");
        assert_eq!(substep, Ok(vec![1, 0x80]));
        assert_eq!(contact(&[7, 1], "-floor_contact"), Ok(vec![0, 1]));
        // One byte, and four with the highest bit set.
        let camera = changed("SaveManager::g_save0Data.cameraType", &[0xC1], "scheme=62");
        assert_eq!(camera, Ok(vec![0xFE]));
        let action = "Toy2::Buzz::g_buzzActionState";
        let grounded = changed(action, &[0, 0, 0, 0x80], "+grounded");
        assert_eq!(grounded, Ok(vec![1, 0, 0, 0x80]));

        for (text, error) in [
            ("flashing", "bad change: flashing"),
            ("+flash", "no bits named flash"),
            ("+other", "no bits named other"),
            ("flashing=2", "flashing holds at most 1"),
            ("flashing=on", "bad number: on"),
        ] {
            assert_eq!(flags(&[0x09, 0], text), Err(error.into()));
        }
        let large = Err("floor_contact holds at most 255".into());
        assert_eq!(contact(&[1, 1], "floor_contact=256"), large);
    }

    #[test]
    fn what_the_files_say() {
        let entry = |unit, seen, hazard: Option<&str>| FieldEntry {
            bits: None,
            enumeration: None,
            unit,
            seen,
            hazard: hazard.map(String::from),
            note: None,
        };
        let units = entry(Some(Unit::Units), false, None);
        let around = About::default().part(Some(&units));
        assert_eq!((around.unit, around.mark()), (Some(Unit::Units), "?"));
        // The unit holds for a part without an entry, the question mark does not.
        let inside = around.part(None);
        assert_eq!((inside.unit, inside.mark()), (Some(Unit::Units), ""));
        // An entry that describes nothing has no question mark.
        let index = entry(None, false, Some("An index"));
        let index = around.part(Some(&index));
        assert_eq!((index.unit, index.mark()), (Some(Unit::Units), ""));
        assert_eq!(index.part(None).hazard, Some("An index"));
        let seen = entry(Some(Unit::Ticks), true, None);
        let seen = index.part(Some(&seen));
        assert_eq!((seen.unit, seen.mark()), (Some(Unit::Ticks), ""));

        // The hazard of an array holds for its elements, and a place has those in it.
        let model = us();
        let own = |place| model.about(place).hazard.is_some();
        assert!(own("Toy2::g_buzzActor.animState") && own("Toy2::Actor::g_activeActors[3]"));
        assert!(!own("Toy2::g_buzzActor") && model.hazard("Toy2::g_buzzActor").is_some());
        assert!(model.hazard("Toy2::g_levelActors").is_some());
        assert_eq!(model.hazard("Toy2::g_buzzActor.transform"), None);
        assert_eq!(model.hazard("Toy2::g_nope"), None);
        let x = model.about("Toy2::g_levelActors[3].transform.pos.x");
        assert_eq!(x.unit, Some(Unit::Units));
    }

    #[test]
    fn encoded_values() {
        let model = us();
        let primitive = |primitive, text| model.encode(&TypeRef::Primitive(primitive), text);
        assert_eq!(primitive(Primitive::I16, "-2"), Ok(vec![0xFE, 0xFF]));
        assert_eq!(primitive(Primitive::I16, "65534"), Ok(vec![0xFE, 0xFF]));
        assert_eq!(primitive(Primitive::U8, "0xFF"), Ok(vec![0xFF]));
        assert_eq!(primitive(Primitive::I64, "-1"), Ok(vec![0xFF; 8]));
        let float = primitive(Primitive::F32, "48000.0");
        assert_eq!(float, Ok(48000_f32.to_le_bytes().to_vec()));
        for (primitive_type, text) in [
            (Primitive::I16, "65536"),
            (Primitive::I16, "-32769"),
            (Primitive::U8, "256"),
            (Primitive::I32, "1.5"),
            (Primitive::I32, "0x"),
            (Primitive::F32, "fast"),
            (Primitive::F32, "nan"),
            (Primitive::F32, "-inf"),
            (Primitive::U32, ""),
            (Primitive::U32, "1 2"),
        ] {
            assert!(primitive(primitive_type, text).is_err(), "{text}");
        }

        // A number too large for a `float` would be an infinity.
        let large = primitive(Primitive::F32, "1e39");
        assert_eq!(large, Err("1e39 is not a finite float".into()));

        // A pointer and an enum are numbers. A pointer is written as `value` prints it.
        let (_, image) = model.typed("NGNLoader::g_ngnImage", None).unwrap();
        let address = [0x78, 0xEA, 0x5B, 0x02];
        assert_eq!(
            model.encode(&image, &model.value(&image, &address)),
            Ok(address.to_vec())
        );
        let creature = model.named("Toy2::Actor::CreatureId").unwrap();
        assert_eq!(model.encode(&creature, "62"), Ok(vec![62, 0, 0, 0]));
        assert!(model.encode(&creature, "CREATURE_6_REX").is_err());
        // A struct has no value to write.
        let buzz = model.named("Toy2::BuzzActor").unwrap();
        assert!(model.encode(&buzz, "0").is_err());
    }
}
