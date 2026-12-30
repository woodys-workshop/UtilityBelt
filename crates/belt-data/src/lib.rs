//! The game data files: one symbol table per game executable, the layouts of the types that
//! the symbols refer to, what is known about single values, who reads the random table, and
//! the files of releases on GitHub that a game can load from its folder. The files are JSON
//! under `data/`. The tables are written by `cargo xtask data` and `cargo xtask port`, the
//! values files and the readers file by hand, and the lists of the known files by
//! `cargo xtask known`. With the known files: the reader of the INI of ToyStory2Fix, whose
//! settings the list has for each release.

mod embedded;
mod ini;
mod known;
mod readers;
mod values;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use embedded::{
    hex, known_file, known_files, readers, symbol_table, symbol_tables, type_table, values_files,
};
pub use ini::{Carried, carry, ini_settings};
pub use known::{Broken, KnownFile};
pub use readers::{Call, CursorWrite, Readers, WriteKind};
pub use values::{
    BitEntry, BitKind, BitStatus, CommonEntry, FieldEntry, FlagSet, Group, KnownValue, Readout,
    ReadoutKind, Section, Unit, ValuesFile,
};

/// The symbols of one game executable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolTable {
    pub build: Build,
    pub source: Source,
    /// By fully qualified C++ name, for example `Toy2::g_buzzActor`.
    pub symbols: BTreeMap<String, Symbol>,
}

/// One game executable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Build {
    pub label: String,
    /// SHA-256 of the executable file, in lowercase hexadecimal.
    pub sha256: String,
    /// The symbol addresses are valid when the executable is loaded here.
    #[serde(with = "hex")]
    pub image_base: u32,
}

/// Where a generated file came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub decomp_commit: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Symbol {
    pub kind: SymbolKind,
    #[serde(with = "hex")]
    pub address: u32,
    /// Only globals have a type, and not every global does.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub ty: Option<TypeRef>,
}

/// The symbols of an executable other than the US one, as the blocks of the US table that are
/// in it. A symbol outside every block is not known for the build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortedTable {
    pub build: Build,
    /// Of the US table that the blocks refer to.
    pub source: Source,
    pub blocks: Vec<Block>,
}

/// Symbols that follow each other in the US table and are at the same distances from each
/// other in the other build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    /// The US address of the first symbol.
    #[serde(with = "hex")]
    pub first: u32,
    /// The US address of the last symbol.
    #[serde(with = "hex")]
    pub last: u32,
    /// The address of the first symbol in the other build.
    #[serde(with = "hex")]
    pub address: u32,
}

impl PortedTable {
    /// The symbol table of the build, made from the US table.
    pub fn symbols(&self, us: &SymbolTable) -> SymbolTable {
        let moved = |(name, symbol): (&String, &Symbol)| {
            let inside = |block: &&Block| (block.first..=block.last).contains(&symbol.address);
            let block = self.blocks.iter().find(inside)?;
            let address = symbol.address - block.first + block.address;
            let symbol = Symbol {
                address,
                ..symbol.clone()
            };
            Some((name.clone(), symbol))
        };
        SymbolTable {
            build: self.build.clone(),
            source: self.source.clone(),
            symbols: us.symbols.iter().filter_map(moved).collect(),
        }
    }
}

/// The kinds are those of the decompilation's address markers. All but `Global` are functions:
/// a stub is not decompiled yet, a library function belongs to the C runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SymbolKind {
    Global,
    Function,
    Stub,
    Library,
}

/// The layouts of the game's types.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeTable {
    pub source: Source,
    /// By fully qualified C++ name, for example `Toy2::BuzzActor`.
    pub types: BTreeMap<String, Type>,
}

impl TypeTable {
    /// The size of a value in bytes. A named type has to be in the table.
    pub fn size_of(&self, ty: &TypeRef) -> u32 {
        match ty {
            TypeRef::Primitive(Primitive::Void) => 0,
            TypeRef::Primitive(Primitive::Char | Primitive::U8) => 1,
            TypeRef::Primitive(Primitive::I16 | Primitive::U16) => 2,
            TypeRef::Primitive(Primitive::I32 | Primitive::U32 | Primitive::F32) => 4,
            TypeRef::Primitive(Primitive::I64) => 8,
            TypeRef::Named(name) => self.types[name].size,
            TypeRef::Pointer { .. } => 4,
            TypeRef::Array { array, length } => length * self.size_of(array),
            TypeRef::Decoded { integer, .. } => self.size_of(&TypeRef::Primitive(*integer)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Type {
    /// In bytes.
    pub size: u32,
    #[serde(flatten)]
    pub kind: TypeKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TypeKind {
    /// A struct or a union. The fields of a union overlap.
    #[serde(rename = "fields")]
    Struct(Vec<Field>),
    /// An enum: the value of each enumerator.
    #[serde(rename = "values")]
    Enum(BTreeMap<String, i64>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    /// A member of an unnamed struct or union inside the struct is listed as a field of the
    /// struct itself. If the unnamed member has a name, the field is `member.field`.
    pub name: String,
    /// From the start of the struct, in bytes.
    pub offset: u32,
    #[serde(rename = "type")]
    pub ty: TypeRef,
}

/// A reference to a type. In JSON: a name, `{ "pointer": T }` or `{ "array": T, "length": N }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TypeRef {
    Primitive(Primitive),
    /// The name of a struct, union or enum in the type table.
    Named(String),
    /// A 32-bit address in the game's address space.
    Pointer {
        pointer: Box<TypeRef>,
    },
    /// The length is 0 where the declaration gives none, as in a flexible array member.
    Array {
        array: Box<TypeRef>,
        length: u32,
    },
    /// An integer whose bits or values have names. No data file has this form: the app's
    /// game model puts it in place of an integer that the values files describe. `names` is
    /// the flag set that names its bits, or else the enum of the type table that names its
    /// values.
    #[serde(skip)]
    Decoded {
        integer: Primitive,
        names: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Primitive {
    /// Only behind a pointer: a function, or a type whose layout is not known.
    #[serde(rename = "void")]
    Void,
    /// A signed byte. The decompilation's `int8_t` is this type as well.
    #[serde(rename = "char")]
    Char,
    #[serde(rename = "uint8_t")]
    U8,
    #[serde(rename = "int16_t")]
    I16,
    #[serde(rename = "uint16_t")]
    U16,
    #[serde(rename = "int32_t")]
    I32,
    #[serde(rename = "uint32_t")]
    U32,
    #[serde(rename = "int64_t")]
    I64,
    #[serde(rename = "float")]
    F32,
}

/// Addresses and masks are written as hexadecimal strings: `"0x0052F300"`.
mod hex {
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(address: &u32, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format!("{address:#010X}"))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.strip_prefix("0x")
            .and_then(|digits| u32::from_str_radix(digits, 16).ok())
            .ok_or_else(|| D::Error::custom(format!("bad hexadecimal number: {text}")))
    }
}
