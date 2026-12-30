//! Who reads the game's random table: `data/readers.json`, kept by hand. The game has no
//! random function. Its code reads the byte at the random cursor in place and writes the
//! cursor back, at 250 instructions. The file names each of them that lies in a function
//! with a symbol, and each call behind which one can run, by a function and an offset in
//! it, so that one file holds for every executable. This module's tests validate the file.

use serde::Deserialize;

/// The readers file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Readers {
    /// The instructions that write the random cursor.
    pub writes: Vec<CursorWrite>,
    /// The calls that lead to a function with a write. A call that asks that function
    /// for something that it reads no byte for is left out: a sound effect without a
    /// pitch shift, a particle without a random part.
    pub calls: Vec<Call>,
}

/// An instruction that writes the random cursor.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CursorWrite {
    pub function: String,
    /// Of the instruction, from the start of the function, in bytes.
    #[serde(with = "crate::hex")]
    pub offset: u32,
    /// Left out for a read.
    #[serde(default)]
    pub kind: WriteKind,
    /// How far a read moves the cursor, 2 to 4, and left out for 1. It reads the byte at
    /// the cursor, and a larger step passes the bytes behind that one over.
    pub advance: Option<u32>,
    /// The bytes from the stack pointer at the instruction to the return address of the
    /// function. None where the function runs before a log can be on.
    pub depth: Option<u32>,
    /// The short name of the reader. Writes that are one reader share it.
    pub name: String,
    /// What the byte decides.
    pub label: String,
    /// What decides whether the read runs, beside the state of play.
    #[serde(default)]
    pub depends: Vec<String>,
}

/// What an instruction does to the random cursor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WriteKind {
    /// Behind a read of the byte at the cursor: the cursor moves on.
    #[default]
    Read,
    /// The cursor goes back by 1,500 when it is past position 1500.
    Wrap,
    /// The cursor goes to the start of the table.
    Reset,
}

/// A call that leads to a function with a write. Its return address is on the stack while
/// that function runs, so it names who asked for a read.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    /// The function that holds the call.
    pub function: String,
    /// The offset of the call's return address in it.
    #[serde(with = "crate::hex")]
    pub returns: u32,
    /// The function that a direct call goes to.
    pub to: Option<String>,
    /// The functions with a write that run on this return address without a call of
    /// their own: `to` jumps into them, or the call goes through a pointer.
    #[serde(default)]
    pub enters: Vec<String>,
    /// The sound effects that the call can ask for. Empty where the number is no constant
    /// of the call.
    pub sound: Option<Vec<i32>>,
    /// The particle presets that it can ask for, with `particle`.
    pub preset: Option<Vec<u32>>,
    /// The particle types that it can ask for.
    pub particle: Option<Vec<u32>>,
    /// What else it asks for, in words.
    pub text: Option<String>,
}

impl Call {
    /// The offset of the call instruction in its function, by which a tool names the call.
    pub fn at(&self) -> u32 {
        self.returns.saturating_sub(self.length())
    }

    /// The bytes of the call instruction: 5 for a direct call, and 2 for one through a
    /// register.
    fn length(&self) -> u32 {
        if self.to.is_some() { 5 } else { 2 }
    }

    /// Whether a function with a write runs on this call's return address.
    pub fn leads_to(&self, function: &str) -> bool {
        self.to.as_deref() == Some(function) || self.enters.iter().any(|name| name == function)
    }

    /// What the call asks for, as a tool words it: `sound effect 44`, `sound effect 2|6`,
    /// `particle preset 4, type 4`, `particle type 61`, or the text. A `?` stands for a
    /// number that is no constant of the call.
    pub fn asked(&self) -> Option<String> {
        match (&self.sound, &self.preset, &self.particle) {
            (Some(sound), ..) => Some(format!("sound effect {}", numbers(sound))),
            (_, Some(preset), Some(particle)) => {
                let (preset, particle) = (numbers(preset), numbers(particle));
                Some(format!("particle preset {preset}, type {particle}"))
            }
            (_, None, Some(particle)) => Some(format!("particle type {}", numbers(particle))),
            _ => self.text.clone(),
        }
    }

    /// The one thing that the call asks for, where a read behind it is for that thing:
    /// `sound effect 44`. A tool shows it as the object of the read.
    pub fn object(&self) -> Option<String> {
        match self.sound.as_deref() {
            Some([_]) => self.asked(),
            _ => None,
        }
    }
}

/// Numbers that stand for each other, or a `?` for none.
fn numbers<T: ToString>(numbers: &[T]) -> String {
    if numbers.is_empty() {
        return "?".to_owned();
    }
    let numbers: Vec<String> = numbers.iter().map(T::to_string).collect();
    numbers.join("|")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::{Value, from_value, json};

    use super::*;
    use crate::{SymbolKind, SymbolTable, readers, symbol_tables};

    /// What a read can depend on: a timer or a counter that the frame delta advances, a
    /// period of 2 to 64 ticks that has come round, the position or the angles of the
    /// camera, whether the actor is in the camera's view, whether it is active (alive and
    /// near the camera), a table of the game's data, and the progress in the save file.
    const DEPENDS: [&str; 7] = [
        "frame delta",
        "tick pulse",
        "camera",
        "visibility",
        "active actor",
        "data table",
        "save data",
    ];

    /// Whether the US table has a function with this name.
    fn function(name: &str) -> bool {
        let symbol = symbol_tables()[0].symbols.get(name);
        symbol.is_some_and(|symbol| symbol.kind != SymbolKind::Global)
    }

    /// The format rules that the file breaks, each as the entry and the rule.
    fn problems(readers: &Readers) -> Vec<String> {
        let mut problems = Vec::new();
        let mut check = |entry: String, broken: Vec<&str>| {
            problems.extend(broken.iter().map(|rule| format!("{entry}: {rule}")));
        };
        for write in &readers.writes {
            let entry = format!("{}+{:#X}", write.function, write.offset);
            check(entry, write_rules(readers, write));
        }
        for call in &readers.calls {
            let entry = format!("{}+{:#X}", call.function, call.returns);
            check(entry, call_rules(readers, call));
        }
        problems
    }

    /// The rules that a write breaks.
    fn write_rules(readers: &Readers, write: &CursorWrite) -> Vec<&'static str> {
        let mut broken = Vec::new();
        let place = |write: &CursorWrite| (write.function.clone(), write.offset);
        let same = |other: &&CursorWrite| place(other) == place(write);
        if readers.writes.iter().filter(same).count() > 1 {
            broken.push("a place stands once in the writes");
        }
        if !function(&write.function) {
            broken.push("a write is in a US function");
        }
        let advance = match write.kind {
            WriteKind::Read => matches!(write.advance, None | Some(2..=4)),
            WriteKind::Wrap | WriteKind::Reset => write.advance.is_none(),
        };
        if !advance {
            broken.push("a read advances by 2 to 4 or by 1 unsaid, a wrap and a reset by nothing");
        }
        if write.name.is_empty() || write.name.chars().count() > 40 {
            broken.push("a write has a short name of at most 40 characters");
        }
        if write.label.is_empty() || write.label.chars().count() > 320 {
            broken.push("a write has a label of at most 320 characters");
        }
        let known = |depends: &String| DEPENDS.contains(&depends.as_str());
        if !write.depends.iter().all(known) {
            broken.push("what a read depends on is of the known ones");
        }
        let leads = |call: &Call| call.leads_to(&write.function);
        if !readers.calls.iter().any(leads) {
            broken.push("a call of the file leads to the function of a write");
        }
        broken
    }

    /// The rules that a call breaks.
    fn call_rules(readers: &Readers, call: &Call) -> Vec<&'static str> {
        let mut broken = Vec::new();
        let place = |call: &Call| (call.function.clone(), call.returns);
        let same = |other: &&Call| place(other) == place(call);
        if readers.calls.iter().filter(same).count() > 1 {
            broken.push("a return offset stands once in the calls of a function");
        }
        if !function(&call.function) || call.to.as_deref().is_some_and(|to| !function(to)) {
            broken.push("a call is in a US function and goes to one");
        }
        if call.returns < call.length() {
            broken.push("a call returns behind its instruction");
        }
        let holds = |name: &str| readers.writes.iter().any(|write| write.function == name);
        let leads = match call.enters.as_slice() {
            [] => call.to.as_deref().is_some_and(holds),
            enters => enters.iter().all(|name| holds(name)),
        };
        if !leads {
            broken.push("a call leads to functions with a write");
        }
        let (sound, particle) = (call.sound.is_some(), call.particle.is_some());
        let asked = [sound, particle, call.text.is_some()];
        if asked.iter().filter(|asked| **asked).count() > 1 {
            broken.push("a call asks for one thing");
        }
        if call.preset.is_some() && call.particle.is_none() {
            broken.push("a particle preset stands with a particle type");
        }
        broken
    }

    /// The file of `data/` breaks no rule.
    #[test]
    fn file_keeps_the_rules() {
        let problems = problems(readers());
        assert!(problems.is_empty(), "\n{}", problems.join("\n"));
    }

    /// The functions of the file that a table lacks.
    fn lacking(readers: &Readers, table: &SymbolTable) -> BTreeSet<String> {
        let writes = readers.writes.iter().map(|write| &write.function);
        let calls = readers.calls.iter().flat_map(|call| {
            let named = [Some(&call.function), call.to.as_ref()];
            named.into_iter().flatten().chain(&call.enters)
        });
        let functions = writes.chain(calls);
        let lacking = functions.filter(|name| !table.symbols.contains_key(*name));
        lacking.cloned().collect()
    }

    /// Each table names every function of the file, but for two functions of the menus in
    /// the tables of the separate builds. So the file has 238 of the game's 250 writes,
    /// and five of them have no place in nine builds.
    #[test]
    fn functions_of_each_table() {
        let readers = readers();
        let recap = "danish dutch finnish french german italian norwegian spanish swedish";
        let act_clear = "danish dutch finnish french german norwegian spanish swedish";
        assert_eq!(symbol_tables().len(), 14);
        for table in symbol_tables() {
            let label = table.build.label.as_str();
            let lacks = |labels: &str| labels.split(' ').any(|other| other == label);
            let mut expected = BTreeSet::new();
            expected.extend(lacks(recap).then(|| "Toy2::PostGameRecap::Tick".to_owned()));
            expected.extend(lacks(act_clear).then(|| "Toy2::ShowActClearScreen".to_owned()));
            assert_eq!(lacking(readers, table), expected, "{label}");
        }
        let count = |kind: WriteKind, advance: Option<u32>| {
            let same = |write: &&CursorWrite| write.kind == kind && write.advance == advance;
            readers.writes.iter().filter(same).count()
        };
        let advances = [None, Some(2), Some(3), Some(4)];
        let reads = advances.map(|advance| count(WriteKind::Read, advance));
        let others = [WriteKind::Wrap, WriteKind::Reset].map(|kind| count(kind, None));
        assert_eq!((reads, others), ([215, 7, 7, 1], [4, 4]));
        assert_eq!(readers.writes.len(), 238);
        // The reset at the program's start runs before a client connects.
        let no_depth = |write: &&CursorWrite| write.depth.is_none();
        let without = readers.writes.iter().filter(no_depth);
        let places = without.map(|write| (write.function.as_str(), write.offset));
        assert_eq!(Vec::from_iter(places), [("Toy2::OneInit", 0x235)]);
        assert_eq!(readers.calls.len(), 381);
    }

    /// The places of the file in the US game, which were held against the executable. A
    /// changed offset or a name that the US table has given to other code changes these
    /// sums: hold the entry against the executable, and then put the new sums here.
    #[test]
    fn places_of_the_us_game() {
        let address = |name: &String| symbol_tables()[0].symbols[name].address;
        let mixed = |sum: u32, (at, to): &(u32, u32)| {
            (sum ^ at ^ to.rotate_left(16)).wrapping_mul(0x0100_0193)
        };
        let sum = |places: BTreeSet<(u32, u32)>| places.iter().fold(0x811C_9DC5, mixed);
        let writes = readers().writes.iter();
        let writes = writes.map(|write| (address(&write.function) + write.offset, 0));
        let calls = readers().calls.iter().map(|call| {
            let to = call.to.as_ref().map_or(0, address);
            (address(&call.function) + call.returns, to)
        });
        let sums = (sum(writes.collect()), sum(calls.collect()));
        assert_eq!(sums, (0x9A52_B79B, 0x814C_F3B5));
    }

    #[test]
    fn what_a_call_asks_for() {
        // What a call asks for in words, and whether that is the object of its reads.
        #[track_caller]
        fn assert_asks(mut call: Value, asked: Option<&str>, object: bool) {
            (call["function"], call["returns"]) = (json!("F"), json!("0x5"));
            let call: Call = from_value(call).unwrap();
            assert_eq!(call.asked().as_deref(), asked);
            assert_eq!(call.object(), call.asked().filter(|_| object));
        }
        assert_asks(json!({ "sound": [44] }), Some("sound effect 44"), true);
        assert_asks(json!({ "sound": [-2] }), Some("sound effect -2"), true);
        assert_asks(json!({ "sound": [2, 6] }), Some("sound effect 2|6"), false);
        assert_asks(json!({ "sound": [] }), Some("sound effect ?"), false);
        let preset = json!({ "preset": [4], "particle": [4] });
        assert_asks(preset, Some("particle preset 4, type 4"), false);
        let preset = json!({ "preset": [], "particle": [36, 98] });
        assert_asks(preset, Some("particle preset ?, type 36|98"), false);
        assert_asks(json!({ "particle": [61] }), Some("particle type 61"), false);
        assert_asks(json!({ "text": "platform 2" }), Some("platform 2"), false);
        assert_asks(json!({}), None, false);

        // The behaviour call of the file, which goes through a pointer.
        let behaviour = |call: &&Call| call.to.is_none();
        let behaviour = readers().calls.iter().find(behaviour).unwrap();
        assert_eq!((behaviour.at(), behaviour.enters.len()), (0xF0D, 22));
        assert_eq!(behaviour.asked().as_deref(), Some("actor behavior"));
        assert!(behaviour.leads_to("Toy2::CreatureBehaviour::Zurg3"));
        assert!(!behaviour.leads_to("Toy2::Actor::UpdateAIMovement"));
    }

    /// A key that the file's format has not does not parse: it could be a misspelt one.
    #[test]
    fn unknown_keys() {
        let write = json!({
            "function": "F", "offset": "0x1", "depth": 4, "name": "N", "label": "L", "note": "",
        });
        let error = from_value::<CursorWrite>(write).unwrap_err().to_string();
        assert!(error.starts_with("unknown field `note`"), "{error}");
        let call = json!({ "function": "F", "returns": "0x5", "to": "G", "type": [1] });
        let error = from_value::<Call>(call).unwrap_err().to_string();
        assert!(error.starts_with("unknown field `type`"), "{error}");
    }
}
