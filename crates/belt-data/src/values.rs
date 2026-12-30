//! Handwritten descriptions of game values in `data/values/`. This module's tests validate
//! the files. See `docs/research/known-values.md` for the meaning of the entries.

use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::value::MapAccessDeserializer;
use serde::de::{Deserializer, Error, MapAccess, Visitor};

/// One values file. Each of its sections can be left out.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ValuesFile {
    /// The flag sets, by name.
    #[serde(deserialize_with = "unique")]
    pub bits: BTreeMap<String, FlagSet>,
    /// What holds for a field of a struct or for a global wherever it is shown. The key is
    /// the name of the global, or `Type.field` with the field as the type table names it.
    #[serde(deserialize_with = "unique")]
    pub fields: BTreeMap<String, FieldEntry>,
    /// What the Values tool lists.
    pub groups: Vec<Group>,
    /// The common list: the values that the window shows at a glance, by section. One file
    /// has it.
    pub common: Vec<Section>,
}

/// The meaning of the bits of a flag field.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlagSet {
    /// 8, 16 or 32 bits.
    pub width: u32,
    /// The masks of the entries cover the width exactly once.
    pub bits: Vec<BitEntry>,
}

/// The bits of one mask of a flag set. With a name they are a flag, or a number when the
/// mask has several bits. Without a name they stand for bits that have none.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BitEntry {
    #[serde(with = "crate::hex")]
    pub mask: u32,
    pub name: Option<String>,
    /// Only a name has a kind.
    pub kind: Option<BitKind>,
    pub status: BitStatus,
    pub note: Option<String>,
}

impl BitEntry {
    /// Whether a run has observed what the name says. The views mark every other name.
    pub fn observed(&self) -> bool {
        let follows = matches!(self.kind, Some(BitKind::Recomputed | BitKind::Input));
        self.status == BitStatus::Effect || (self.status == BitStatus::Rule && follows)
    }
}

/// How code treats a named bit, which decides what counts as observing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BitKind {
    /// Code sets and clears it at events, so a write stays.
    Stored,
    /// One function works it out again in every update, so a write lasts one update.
    Recomputed,
    /// Read from the devices once per frame.
    Input,
    /// Loaded or copied from a table. No update changes it.
    Data,
}

/// How much is known about the bits of an entry. The first four go with a name, the others
/// with bits that have none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BitStatus {
    /// A run measured the effect of the bit against a control.
    Effect,
    /// A run saw the bit follow the state or the key that it is computed from.
    Rule,
    /// Not observed. A writer and a reader were read in the original instructions.
    Bytes,
    /// Not observed. They were read in the source of the decompilation.
    Source,
    /// Code uses the bit, or the bit was not studied, and no meaning is established.
    Unknown,
    /// No code uses the bit by itself. A use of the whole value or loaded data can carry it.
    Unmasked,
    /// Nothing can set the bit.
    Unused,
}

/// What holds for a field of a struct or for a global. On an array it holds for every
/// element.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldEntry {
    /// The flag set that names the bits of the integer.
    pub bits: Option<String>,
    /// The enum of the type table whose values the integer holds.
    #[serde(rename = "enum")]
    pub enumeration: Option<String>,
    pub unit: Option<Unit>,
    /// A run or another tool for the PC game confirms the note.
    #[serde(default)]
    pub seen: bool,
    /// Why a write can break the game.
    pub hazard: Option<String>,
    pub note: Option<String>,
}

/// A group of the Values tool.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub name: String,
    pub values: Vec<KnownValue>,
}

/// A value of a group.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnownValue {
    pub label: String,
    /// A symbol with steps into its type, as the command line takes it. It can be a struct
    /// or an array.
    pub place: String,
    /// Of every number in the place.
    pub unit: Option<Unit>,
    /// A run or another tool for the PC game confirms the note.
    #[serde(default)]
    pub seen: bool,
    pub note: Option<String>,
}

/// A section of the common list.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub name: String,
    /// Whether only advanced mode shows the section.
    #[serde(default)]
    pub advanced: bool,
    pub values: Vec<CommonEntry>,
}

/// An entry of the common list. In JSON: a place, or a readout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommonEntry {
    /// The place of a value of a group, which gives the entry its label, unit and note.
    Value(String),
    Readout(Readout),
}

/// A number that the app computes from the values that it reads.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Readout {
    #[serde(rename = "readout")]
    pub kind: ReadoutKind,
    pub label: String,
    /// The group of the Values tool that lists the readout too, behind its values.
    pub group: Option<String>,
    /// What the number is and how the app computes it.
    pub note: String,
}

/// The computations that the app has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReadoutKind {
    Speed,
    VerticalSpeed,
    TokenCount,
    RandomTablePosition,
    RngValue,
    DrawnObjectCount,
    ActiveActorCount,
    VisibleActorCount,
    MeshesPerFrame,
    VerticesPerFrame,
}

// Written by hand: the error of an untagged enum says neither what is wrong with a readout
// nor where it is.
impl<'de> Deserialize<'de> for CommonEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Entry;

        impl<'de> Visitor<'de> for Entry {
            type Value = CommonEntry;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a place or a readout")
            }

            fn visit_str<E: Error>(self, place: &str) -> Result<Self::Value, E> {
                Ok(CommonEntry::Value(place.to_owned()))
            }

            fn visit_map<A: MapAccess<'de>>(self, readout: A) -> Result<Self::Value, A::Error> {
                let readout = Readout::deserialize(MapAccessDeserializer::new(readout))?;
                Ok(CommonEntry::Readout(readout))
            }
        }

        deserializer.deserialize_any(Entry)
    }
}

/// The scale of a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Units,
    UnitsPerTick,
    AngleUnits,
    Ticks,
}

impl Unit {
    /// The unit as the values files write it and the tools show it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Units => "units",
            Self::UnitsPerTick => "units/tick",
            Self::AngleUnits => "angle units",
            Self::Ticks => "ticks",
        }
    }

    /// What the unit is, as the tools tell their user.
    pub fn description(self) -> &'static str {
        match self {
            Self::Units => "32 per world unit",
            Self::UnitsPerTick => "units of position per tick",
            Self::AngleUnits => "4096 per turn",
            Self::Ticks => "1/60 s",
        }
    }
}

impl<'de> Deserialize<'de> for Unit {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        let units = [
            Self::Units,
            Self::UnitsPerTick,
            Self::AngleUnits,
            Self::Ticks,
        ];
        let unit = units.into_iter().find(|unit| unit.name() == name);
        unit.ok_or_else(|| D::Error::custom(format!("no unit {name}")))
    }
}

/// Reads a map in which a key that stands twice is an error. serde keeps the last of them.
fn unique<'de, D, V>(deserializer: D) -> Result<BTreeMap<String, V>, D::Error>
where
    D: Deserializer<'de>,
    V: Deserialize<'de>,
{
    struct Unique<V>(PhantomData<V>);

    impl<'de, V: Deserialize<'de>> Visitor<'de> for Unique<V> {
        type Value = BTreeMap<String, V>;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("a map")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Self::Value, A::Error> {
            let mut map = BTreeMap::new();
            while let Some((key, value)) = entries.next_entry::<String, V>()? {
                if map.contains_key(&key) {
                    return Err(A::Error::custom(format!("the key {key} stands twice")));
                }
                map.insert(key, value);
            }
            Ok(map)
        }
    }

    deserializer.deserialize_map(Unique(PhantomData))
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use serde_json::{Value, from_value, json};

    use super::*;
    use crate::{Primitive, TypeKind, TypeRef, TypeTable, symbol_tables, type_table, values_files};

    static TYPES: LazyLock<TypeTable> = LazyLock::new(type_table);

    type Files<'a> = [(&'a str, ValuesFile)];

    /// The format rules that the files break, each as the file, the entry and the rule.
    fn problems(files: &Files) -> Vec<String> {
        let mut problems = Vec::new();
        let mut check = |entry: String, broken: Vec<&str>| {
            problems.extend(broken.iter().map(|rule| format!("{entry}: {rule}")));
        };
        for (file, content) in files {
            for (name, set) in &content.bits {
                check(format!("{file}: {name}"), set_rules(files, name, set));
                // The mask as the files write it, with the digits of the width.
                let digits = 2 + set.width as usize / 4;
                for entry in &set.bits {
                    let entry_name = format!("{file}: {name} {:#0digits$X}", entry.mask);
                    check(entry_name, bit_rules(set, entry));
                }
            }
            for (key, entry) in &content.fields {
                check(format!("{file}: {key}"), field_rules(files, key, entry));
            }
            for group in &content.groups {
                let name = &group.name;
                check(format!("{file}: {name}"), group_rules(files, group));
                for value in &group.values {
                    let value_name = format!("{file}: {name}: {}", value.label);
                    check(value_name, value_rules(files, group, value));
                }
            }
            for section in &content.common {
                let name = &section.name;
                check(format!("{file}: {name}"), section_rules(files, section));
                for entry in &section.values {
                    let entry_name = match entry {
                        CommonEntry::Value(place) => place,
                        CommonEntry::Readout(readout) => &readout.label,
                    };
                    let entry_name = format!("{file}: {name}: {entry_name}");
                    check(entry_name, entry_rules(files, entry));
                }
            }
        }
        problems
    }

    /// The values of every group.
    fn values<'a>(files: &'a Files) -> impl Iterator<Item = &'a KnownValue> {
        let groups = files.iter().flat_map(|(_, file)| &file.groups);
        groups.flat_map(|group| &group.values)
    }

    fn longer(note: Option<&str>, limit: usize) -> bool {
        note.is_some_and(|note| note.chars().count() > limit)
    }

    /// The rules that a set breaks.
    fn set_rules(files: &Files, name: &str, set: &FlagSet) -> Vec<&'static str> {
        let mut broken = Vec::new();
        let all = || files.iter().map(|(_, file)| file);
        if all().filter(|file| file.bits.contains_key(name)).count() > 1 {
            broken.push("the name of a set is unique across the files");
        }
        let mut fields = all().flat_map(|file| file.fields.values());
        if !fields.any(|entry| entry.bits.as_deref() == Some(name)) {
            broken.push("a set is used by an entry of `fields`");
        }
        if ![8, 16, 32].contains(&set.width) {
            broken.push("a set has a width of 8, 16 or 32 bits");
        }
        let covered = set.bits.iter().fold(0, |bits, entry| bits | entry.mask);
        if u64::from(covered) != (1 << set.width.min(32)) - 1 {
            broken.push("the masks of a set cover its width");
        }
        broken
    }

    /// The rules that an entry of a set breaks.
    fn bit_rules(set: &FlagSet, entry: &BitEntry) -> Vec<&'static str> {
        use BitStatus::{Bytes, Effect, Rule, Source};
        let mut broken = Vec::new();
        let mask = entry.mask;
        if mask == 0 {
            broken.push("a mask is not 0");
        }
        let overlaps = |other: &&BitEntry| other.mask & mask != 0;
        if set.bits.iter().filter(overlaps).count() > 1 {
            broken.push("the masks of a set do not overlap");
        }
        if let Some(name) = &entry.name {
            if mask.leading_zeros() + mask.count_ones() + mask.trailing_zeros() != 32 {
                broken.push("a named mask is one run of bits");
            }
            let letter = |letter: char| letter.is_ascii_lowercase();
            let rest = |rest: char| letter(rest) || rest.is_ascii_digit() || rest == '_';
            if !name.starts_with(letter) || !name.chars().all(rest) || name.len() > 24 {
                broken.push("a name is a lower-case identifier of at most 24 characters");
            }
            if name == "other" {
                broken.push("a name is not `other`");
            }
            let same = |other: &&BitEntry| other.name == entry.name;
            if set.bits.iter().filter(same).count() > 1 {
                broken.push("a name is unique in its set");
            }
        }
        if entry.name.is_some() != matches!(entry.status, Effect | Rule | Bytes | Source) {
            broken.push("a name and the status effect, rule, bytes or source go together");
        }
        if entry.name.is_some() != entry.kind.is_some() {
            broken.push("a name and a kind go together");
        }
        if entry.name.is_none() && entry.note.is_none() {
            broken.push("an entry without a name has a note");
        }
        if longer(entry.note.as_deref(), 160) {
            broken.push("the note of a bit has at most 160 characters");
        }
        broken
    }

    /// The type behind a key of `fields`: of a global, or of a field of a struct.
    fn key_type(key: &str) -> Option<&'static TypeRef> {
        // No name of a type or of a global has a dot. The name of a field can have one.
        let Some((owner, name)) = key.split_once('.') else {
            return symbol_tables()[0].symbols.get(key)?.ty.as_ref();
        };
        let TypeKind::Struct(fields) = &TYPES.types.get(owner)?.kind else {
            return None;
        };
        Some(&fields.iter().find(|field| field.name == name)?.ty)
    }

    /// The bits of an integer, or of each integer in an array.
    fn integer_bits(ty: &TypeRef) -> Option<u32> {
        match ty {
            TypeRef::Array { array, .. } => integer_bits(array),
            TypeRef::Primitive(Primitive::Char | Primitive::U8) => Some(8),
            TypeRef::Primitive(Primitive::I16 | Primitive::U16) => Some(16),
            TypeRef::Primitive(Primitive::I32 | Primitive::U32) => Some(32),
            _ => None,
        }
    }

    /// The rules that an entry of `fields` breaks.
    fn field_rules(files: &Files, key: &str, entry: &FieldEntry) -> Vec<&'static str> {
        let mut broken = Vec::new();
        let all = || files.iter().map(|(_, file)| file);
        if all().filter(|file| file.fields.contains_key(key)).count() > 1 {
            broken.push("a key is unique across the files");
        }
        let ty = key_type(key);
        if ty.is_none() {
            broken.push("a key is `Type.field` of the type table or a US global with a type");
        }
        let width = ty.and_then(integer_bits);
        let decoded = entry.bits.is_some() || entry.enumeration.is_some();
        if decoded && ty.is_some() && width.is_none() {
            broken.push("`bits` and `enum` stand on an integer or an array of integers");
        }
        if entry.bits.is_some() && entry.enumeration.is_some() {
            broken.push("an entry has `bits` or `enum`, not both");
        }
        let fits = |set: &FlagSet| {
            let mut named = set.bits.iter().filter(|entry| entry.name.is_some());
            named.all(|entry| u64::from(entry.mask) >> width.unwrap_or(32) == 0)
        };
        if let Some(name) = &entry.bits {
            match all().find_map(|file| file.bits.get(name)) {
                None => broken.push("`bits` names a set"),
                Some(set) if !fits(set) => broken.push("the named masks of a set fit the integer"),
                Some(_) => {}
            }
        }
        if let Some(name) = &entry.enumeration {
            let ty = TYPES.types.get(name);
            if !ty.is_some_and(|ty| matches!(ty.kind, TypeKind::Enum(_))) {
                broken.push("`enum` names an enum of the type table");
            }
        }
        if longer(entry.note.as_deref(), 320) {
            broken.push("a note has at most 320 characters");
        }
        broken
    }

    /// The rules that a group breaks.
    fn group_rules(files: &Files, group: &Group) -> Vec<&'static str> {
        let mut broken = Vec::new();
        let groups = files.iter().flat_map(|(_, file)| &file.groups);
        if groups.filter(|other| other.name == group.name).count() > 1 {
            broken.push("the name of a group is unique across the files");
        }
        broken
    }

    /// The rules that a value of a group breaks.
    fn value_rules(files: &Files, group: &Group, value: &KnownValue) -> Vec<&'static str> {
        let mut broken = Vec::new();
        let same = |other: &&KnownValue| other.label == value.label;
        if group.values.iter().filter(same).count() > 1 {
            broken.push("a label is unique in its group");
        }
        let placed = values(files).filter(|other| other.place == value.place);
        if placed.count() > 1 {
            broken.push("a place stands once in the groups");
        }
        if value.label.chars().count() > 40 {
            broken.push("a label has at most 40 characters");
        }
        if longer(value.note.as_deref(), 320) {
            broken.push("a note has at most 320 characters");
        }
        broken
    }

    /// The rules that a section of the common list breaks.
    fn section_rules(files: &Files, section: &Section) -> Vec<&'static str> {
        let mut broken = Vec::new();
        let lists = files.iter().filter(|(_, file)| !file.common.is_empty());
        if lists.count() > 1 {
            broken.push("one file has the common list");
        }
        let sections = files.iter().flat_map(|(_, file)| &file.common);
        if sections.filter(|other| other.name == section.name).count() > 1 {
            broken.push("the name of a section is unique");
        }
        broken
    }

    /// The rules that an entry of the common list breaks.
    fn entry_rules(files: &Files, entry: &CommonEntry) -> Vec<&'static str> {
        use CommonEntry::{Readout, Value};
        let mut broken = Vec::new();
        let sections = files.iter().flat_map(|(_, file)| &file.common);
        let entries = sections.flat_map(|section| &section.values);
        // A readout is the same one under another label.
        let same = |other: &&CommonEntry| match (entry, other) {
            (Readout(readout), Readout(other)) => readout.kind == other.kind,
            _ => entry == *other,
        };
        if entries.filter(same).count() > 1 {
            broken.push("a place and a readout stand once in the common list");
        }
        match entry {
            Value(place) => {
                if !values(files).any(|value| value.place == *place) {
                    broken.push("a place of the common list is that of a value of a group");
                }
            }
            Readout(readout) => {
                let groups = || files.iter().flat_map(|(_, file)| &file.groups);
                let named = |group: &String| groups().any(|other| other.name == *group);
                if readout.group.as_ref().is_some_and(|group| !named(group)) {
                    broken.push("the group of a readout is a group of the files");
                }
                if readout.label.chars().count() > 40 {
                    broken.push("a label has at most 40 characters");
                }
                if longer(Some(&readout.note), 320) {
                    broken.push("a note has at most 320 characters");
                }
            }
        }
        broken
    }

    /// The files of `data/values/` break no rule.
    #[test]
    fn files_keep_the_rules() {
        let problems = problems(&values_files());
        assert!(problems.is_empty(), "\n{}", problems.join("\n"));
    }

    const NONE: Vec<String> = Vec::new();

    /// The problems of a file `a.json` with this content.
    fn problems_of(content: Value) -> Vec<String> {
        problems(&[("a.json", from_value(content).unwrap())])
    }

    /// Asserts that the problems are those of one rule, which these entries break.
    #[track_caller]
    fn assert_rule(problems: Vec<String>, entries: &[&str], rule: &str) {
        let entries = entries.iter().map(|entry| format!("{entry}: {rule}"));
        assert_eq!(problems, entries.collect::<Vec<_>>());
    }

    const FLAGS: &str = "Toy2::BuzzActor.actorFlags";

    /// A file with the set `s` of 8 bits, which a field of 16 bits uses.
    fn set(bits: Value) -> Value {
        json!({
            "bits": { "s": { "width": 8, "bits": bits } },
            "fields": { FLAGS: { "bits": "s" } },
        })
    }

    /// A flag of a set.
    fn flag(mask: &str, name: &str) -> Value {
        json!({ "mask": mask, "name": name, "kind": "stored", "status": "source" })
    }

    /// Bits of a set without a name.
    fn rest(mask: &str) -> Value {
        json!({ "mask": mask, "status": "unused", "note": "Nothing sets them" })
    }

    #[test]
    fn rules_of_masks() {
        let overlap = set(json!([rest("0x0F"), rest("0xF8")]));
        let entries = ["a.json: s 0x0F", "a.json: s 0xF8"];
        let rule = "the masks of a set do not overlap";
        assert_rule(problems_of(overlap), &entries, rule);
        // A bit without an entry, and a bit above the width.
        for mask in ["0x7F", "0x1FF"] {
            let gap = problems_of(set(json!([rest(mask)])));
            assert_rule(gap, &["a.json: s"], "the masks of a set cover its width");
        }
        let split = set(json!([flag("0x05", "a"), rest("0xFA")]));
        let rule = "a named mask is one run of bits";
        assert_rule(problems_of(split), &["a.json: s 0x05"], rule);
        // A number of several bits.
        let number = set(json!([flag("0x3C", "a"), rest("0xC3")]));
        assert_eq!(problems_of(number), NONE);
    }

    #[test]
    fn rules_of_names() {
        let named = |name: &str| problems_of(set(json!([flag("0x01", name), rest("0xFE")])));
        for name in ["Up", "2nd", "a-b", "", &"a".repeat(25)] {
            let rule = "a name is a lower-case identifier of at most 24 characters";
            assert_rule(named(name), &["a.json: s 0x01"], rule);
        }
        for name in ["a_2", &"a".repeat(24)] {
            assert_eq!(named(name), NONE);
        }
    }

    #[test]
    fn rules_of_fields() {
        let field = |key: &str, entry: Value| problems_of(json!({ "fields": { key: entry } }));
        let creature = || json!({ "enum": "Toy2::Actor::CreatureId" });
        for key in [
            "Toy2::g_nope",
            // A function, and a global without a type.
            "Toy2::Game::MainLoop",
            "__crtheap",
            "Toy2::Nope.health",
            "Toy2::BuzzActor.nope",
            "Toy2::BuzzActor.transform.pos",
        ] {
            let rule = "a key is `Type.field` of the type table or a US global with a type";
            assert_rule(field(key, creature()), &[&format!("a.json: {key}")], rule);
        }
        // The name of a field can have a dot.
        let dotted = "Nu3D::Patch::PatchVertices.data.verticesTL";
        assert_eq!(field(dotted, json!({})), NONE);
        // A struct, a `float` and a pointer.
        let no_integer = "`bits` and `enum` stand on an integer or an array of integers";
        for key in [
            "Toy2::BuzzActor.transform",
            "Nu3D::Camera::g_cameraFarZ",
            "NGNLoader::g_ngnImage",
        ] {
            let entry = format!("a.json: {key}");
            assert_rule(field(key, creature()), &[&entry], no_integer);
        }

        let at = ["a.json: Toy2::BuzzActor.actorFlags"];
        let no_set = field(FLAGS, json!({ "bits": "s" }));
        assert_rule(no_set, &at, "`bits` names a set");
        // A type that the table does not have, and a struct.
        for name in ["Toy2::Nope", "Toy2::BuzzActor"] {
            let rule = "`enum` names an enum of the type table";
            assert_rule(field(FLAGS, json!({ "enum": name })), &at, rule);
        }

        // A set of 16 bits with a name in its high byte, on 16 bits, on 8 and on an array.
        let high = |key: &str| {
            let bits = json!([flag("0x0100", "a"), rest("0xFEFF")]);
            let sets = json!({ "s": { "width": 16, "bits": bits } });
            problems_of(json!({ "bits": sets, "fields": { key: { "bits": "s" } } }))
        };
        assert_eq!(high(FLAGS), NONE);
        for key in [
            "SaveManager::Save0Data.cameraType",
            "SaveManager::Save0Data.tokens",
        ] {
            let rule = "the named masks of a set fit the integer";
            assert_rule(high(key), &[&format!("a.json: {key}")], rule);
        }
    }

    #[test]
    fn files_that_do_not_parse() {
        #[track_caller]
        fn assert_error(json: &str, start: &str) {
            let error = serde_json::from_str::<ValuesFile>(json).unwrap_err();
            assert!(error.to_string().starts_with(start), "{error}");
        }
        // A key that stands twice, in a map and in an entry.
        let twice = r#"{ "fields": { "g_a": {}, "g_a": {} } }"#;
        assert_error(twice, "the key g_a stands twice");
        let empty = r#""s": { "width": 8, "bits": [] }"#;
        let twice = format!(r#"{{ "bits": {{ {empty}, {empty} }} }}"#);
        assert_error(&twice, "the key s stands twice");
        let twice = r#"{ "fields": { "g_a": { "note": "", "note": "" } } }"#;
        assert_error(twice, "duplicate field `note`");
        // A key that the format does not have, in the file and in each kind of entry.
        for unknown in [
            r#"{ "sets": {} }"#,
            r#"{ "bits": { "s": { "width": 8, "bits": [], "note": "" } } }"#,
            r#"{ "bits": { "s": { "width": 8, "bits": [{ "mask": "0xFF", "seen": true }] } } }"#,
            r#"{ "fields": { "g_a": { "hazzard": "" } } }"#,
            r#"{ "groups": [{ "name": "G", "values": [], "note": "" }] }"#,
            r#"{ "groups": [{ "name": "G", "values": [{ "label": "L", "hazard": "" }] }] }"#,
            r#"{ "common": [{ "name": "S", "values": [], "note": "" }] }"#,
            r#"{ "common": [{ "name": "S", "values": [{ "readout": "speed", "unit": "" }] }] }"#,
        ] {
            assert_error(unknown, "unknown field");
        }
        // In the common list: an entry that is no place and no readout, a readout that the
        // app does not compute, and a readout without its note.
        for (entry, start) in [
            (
                "0",
                "invalid type: integer `0`, expected a place or a readout",
            ),
            (
                r#"{ "readout": "altitude", "label": "L", "note": "N" }"#,
                "unknown variant",
            ),
            (
                r#"{ "readout": "speed", "label": "L" }"#,
                "missing field `note`",
            ),
        ] {
            let list = format!(r#"{{ "common": [{{ "name": "S", "values": [{entry}] }}] }}"#);
            assert_error(&list, start);
        }
        // A mask that is no hexadecimal number.
        let mask = r#"{ "bits": { "s": { "width": 8, "bits": [{ "mask": "255" }] } } }"#;
        assert_error(mask, "bad hexadecimal number: 255");
    }

    #[test]
    fn observed_names() {
        let observed = |kind: &str, status: &str| {
            let entry = json!({ "mask": "0x01", "name": "a", "kind": kind, "status": status });
            from_value::<BitEntry>(entry).unwrap().observed()
        };
        assert!(observed("stored", "effect") && observed("input", "effect"));
        assert!(observed("recomputed", "rule") && observed("input", "rule"));
        // A stored bit that was seen set or cleared has shown nothing of what it does.
        assert!(!observed("stored", "rule") && !observed("data", "rule"));
        assert!(!observed("recomputed", "bytes") && !observed("input", "source"));
    }
}
