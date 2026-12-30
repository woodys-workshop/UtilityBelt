//! Who wrote the random cursor at an event of the log, in the words of the list and of the
//! detail: the readers data at its addresses in the connected build, and the readers that
//! the log has met.

use std::collections::HashMap;
use std::ops::Range;
use std::ptr;

use belt_data::{Call, CursorWrite, WriteKind};
use belt_protocol::RandomWrite;

use crate::model::Model;
use crate::rng::capture::Places;
use crate::world::{Fields, creature_name};

/// The bytes of the random table.
pub(super) const TABLE: usize = 2048;
/// How far the game takes the cursor back when it is past this position.
const WRAP: u32 = 1500;
/// The most positions that a read of the game moves the cursor.
const READ: u32 = 4;

/// The game's update function. Its direct calls are the phases of an update.
pub(super) const UPDATE: &str = "Toy2::Game::MainLoop";
/// The phases, in the order of the calls: the offset of each call's return address in the
/// update function, and the name as the detail shows it. The calls of one step of the
/// update share a name.
pub(super) const PHASES: [Phase; 30] = [
    (0x128, "Input"),
    (0x152, "Shadow reset"),
    (0x157, "Cutscene"),
    (BUZZ, "Buzz"),
    (0x166, "Camera"),
    (0x170, "Camera apply"),
    (ACTORS, "Actors"),
    (0x17D, "Respawn anchor"),
    (0x182, "Pickups"),
    (0x187, "Gadgets"),
    (0x18C, "Particle hits"),
    (0x19A, "Actor contact"),
    (0x1A6, "Level script"),
    (0x1AE, "Buzz light"),
    (0x1BA, "Buzz animation"),
    (0x1BF, "Unused variable"),
    (0x1C4, "Contact effects"),
    (0x1C9, "Ambient"),
    (0x1CE, "Particles"),
    (0x21C, "Exit tint"),
    (0x254, "Exit tint"),
    (0x28B, "Exit tint"),
    (0x2D8, "Pause entry"),
    (0x2DD, "Pause entry"),
    (0x309, "Pause entry"),
    (0x32C, "Timers"),
    (0x331, "HUD"),
    (0x336, "Render list"),
    (0x33B, "Nullsub"),
    (0x342, "Render"),
];
/// The phase of Buzz's update, whose reads are Buzz's, and the phase of the actors, whose
/// reads alone have an actor.
const BUZZ: u32 = 0x161;
const ACTORS: u32 = 0x178;
/// The globals that the update function passes to Buzz's update and to the call behind
/// the camera's update.
const BUZZ_ACTOR: &str = "Toy2::g_buzzActor";
const CAMERA_TRANSFORM: &str = "Toy2::Camera::g_activeCameraTransform";

/// A phase: the offset of its return address in the update function, and its name.
pub(super) type Phase = (u32, &'static str);

/// What names the events of the log in a connected build.
pub struct Names {
    places: Places,
    /// The addresses of `UPDATE`, `BUZZ_ACTOR` and `CAMERA_TRANSFORM`.
    update: u32,
    buzz_actor: u32,
    camera_transform: u32,
    /// The image of the game's executable, which a return address of the game lies in.
    image: Range<u32>,
    /// The address and the length of the actors, and where an actor has its creature.
    actors: (u32, u32),
    actor: Fields<1>,
    /// The names of the creatures, by their numbers.
    creatures: Vec<String>,
}

impl Names {
    /// Resolves what the log needs beside the places of the readers data, which the
    /// capture has, and the image of the game's executable. The error names what the
    /// build lacks.
    pub fn new(model: &Model, places: Places, image: Range<u32>) -> Result<Self, String> {
        // An actor holds its creature in one byte.
        let creatures = (0..=255).map(|number| creature_name(model, number));
        Ok(Self {
            update: model.address(UPDATE)?,
            buzz_actor: model.address(BUZZ_ACTOR)?,
            camera_transform: model.address(CAMERA_TRANSFORM)?,
            actors: model.range("Toy2::g_levelActors")?,
            actor: Fields::new(model, "Toy2::CreatureActor", [".creatureId"])?,
            creatures: creatures.collect(),
            places,
            image,
        })
    }

    pub fn places(&self) -> &Places {
        &self.places
    }

    /// The phase that is under way at a write, from the three stack words of its event.
    /// The update function has its calls at three stack depths, so the return address of
    /// the call under way is in the first slot that holds one. Another mod can call Buzz's
    /// update in the game's place: the first slot then has the argument of that call and
    /// the second something else than the argument of the camera's. The third slot comes
    /// last because it keeps the return address of an earlier call.
    fn phase(&self, slots: [u32; 3]) -> Option<Phase> {
        let phase = |returns: u32| {
            let index = PHASES.binary_search_by_key(&returns, |phase| phase.0);
            Some(PHASES[index.ok()?])
        };
        let [first, second, third] = slots.map(|slot| phase(slot.wrapping_sub(self.update)));
        let other_mod = slots[0] == self.buzz_actor && slots[1] != self.camera_transform;
        let buzz = other_mod.then(|| phase(BUZZ)).flatten();
        first.or(second).or(buzz).or(third)
    }

    /// The call that the caller word of a write names, if it leads to the write's function:
    /// the word is the return address of the function that holds the write. While a log
    /// redirects the actor's call, the function that it goes to returns into the agent. A
    /// word outside the game's image then names that call at a write of that function.
    fn caller(&self, write: &CursorWrite, word: u32) -> Option<&'static Call> {
        let calls = &self.places.calls;
        let outside = word != 0 && !self.image.contains(&word);
        let redirected = calls.get(&(self.places.actor_call + 5)).filter(|_| outside);
        let call = calls.get(&word).or(redirected).copied()?;
        call.leads_to(&write.function).then_some(call)
    }

    /// The address and the length of the actors, whose bytes of a frame's read `Log::take`
    /// names the actors by.
    pub fn actors(&self) -> (u32, u32) {
        self.actors
    }

    /// The address and the length of the random table.
    pub fn table(&self) -> (u32, u32) {
        (self.places.table, TABLE as u32)
    }

    /// The position in the random table that a value of the random cursor is.
    pub fn position(&self, cursor: u32) -> u32 {
        cursor.wrapping_sub(self.places.table)
    }

    /// The slot of the actor at an address.
    fn slot(&self, actor: u32) -> Option<usize> {
        let (offset, size) = (actor.checked_sub(self.actors.0)?, self.actor.size as u32);
        (offset < self.actors.1 && offset.is_multiple_of(size)).then_some((offset / size) as usize)
    }

    /// The creature of the actor at an address as a frame's read has the actors, or 0.
    fn creature(&self, actors: Option<&[u8]>, actor: u32) -> i16 {
        let slot = self.slot(actor).zip(actors);
        let bytes = slot.and_then(|(slot, actors)| actors.chunks_exact(self.actor.size).nth(slot));
        bytes.map_or(0, |bytes| self.actor.values(bytes)[0] as i16)
    }

    /// An actor as the map names it: `Actor 32: ZURG3`. A slot is in use while its
    /// creature is above 0.
    fn actor(&self, actor: u32, creature: i16) -> String {
        let name = usize::try_from(creature).ok().filter(|number| *number > 0);
        let name = name.and_then(|number| self.creatures.get(number));
        match (self.slot(actor), name) {
            (Some(slot), Some(name)) => format!("Actor {slot}: {name}"),
            (Some(slot), None) => format!("Actor {slot}"),
            (None, _) => format!("Actor at {actor:#010x}"),
        }
    }
}

/// What a write did to the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Move {
    /// Forward, behind a read of the byte at the cursor.
    Read,
    /// Back by 1,500.
    Wrap,
    /// To the start of the table.
    Reset,
    /// What no instruction of the game does.
    Other,
}

impl Move {
    /// What a write between two positions was, at an instruction of the readers data or
    /// at one that it does not have.
    fn of(write: Option<&CursorWrite>, before: u32, after: u32) -> Self {
        match write.map(|write| write.kind) {
            _ if after > before && after - before <= READ => Self::Read,
            Some(WriteKind::Reset) | None if after == 0 => Self::Reset,
            Some(WriteKind::Wrap) | None if before.wrapping_sub(after) == WRAP => Self::Wrap,
            _ => Self::Other,
        }
    }
}

/// An instruction that writes the cursor: its entry of the readers data, or for one
/// without an entry its address.
#[derive(Clone, Copy)]
pub struct Site {
    pub write: Option<&'static CursorWrite>,
    pub address: u32,
}

impl Site {
    /// As a text names it: `Camera::SetupViewMatrix+0x449`, or the address.
    pub fn place(&self) -> String {
        match self.write {
            Some(write) => format!("{}+{:#x}", short(&write.function), write.offset),
            None => format!("{:#010x}", self.address),
        }
    }

    fn is(&self, other: &Self) -> bool {
        match (self.write, other.write) {
            (Some(one), Some(other)) => ptr::eq(one, other),
            (None, None) => self.address == other.address,
            _ => false,
        }
    }
}

/// Who wrote the cursor, as one line of the detail has it: writes that follow each other
/// and have one reader are one run.
pub struct Reader {
    pub kind: Move,
    /// The call of the game's update function that was under way: nothing outside an
    /// update.
    pub phase: String,
    /// The short name of the code that wrote.
    pub name: String,
    /// The game objects that it wrote for: the actor, Buzz, what its caller names.
    pub object: String,
    /// The call that led to its function, with what the call asked for.
    pub caller: String,
    /// The name as the list has it, with the object in it.
    pub listed: String,
    /// Its instructions that the log has met.
    pub sites: Vec<Site>,
    /// The reader that the totals of a range count it as: the first one with this name
    /// of the list and this object.
    pub counts_as: u32,
    /// The words that a filter is held against, in lower case.
    words: String,
}

impl Reader {
    /// What a line of the detail has of the reader.
    fn line(&self) -> (Move, [&str; 4]) {
        let texts = [&self.phase, &self.name, &self.object, &self.caller];
        (self.kind, texts.map(String::as_str))
    }

    /// Whether a text, which is in lower case, is in the reader's name, phase, object or
    /// caller, or in the label or the function of one of its instructions or in what
    /// its read depends on.
    pub fn has(&self, text: &str) -> bool {
        self.words.contains(text)
    }

    fn words(&self) -> String {
        let mut words = vec![&*self.name, &self.listed, &self.phase, &self.object];
        words.push(&self.caller);
        for write in self.sites.iter().filter_map(|site| site.write) {
            words.extend([&*write.label, &write.function]);
            words.extend(write.depends.iter().map(String::as_str));
        }
        words.join("\n").to_lowercase()
    }
}

/// Where a write comes from, which says who its reader is: the address of the
/// instruction, the caller, the return offset of the phase, the actor with its creature,
/// and the move.
type Origin = (u32, Option<u32>, Option<u32>, Option<(u32, i16)>, Move);

/// The readers that the log has met. It keeps them through its connections.
#[derive(Default)]
pub struct Readers {
    pub list: Vec<Reader>,
    /// The number of the reader of each origin that a write has had.
    origins: HashMap<Origin, u32>,
    /// Goes up with every reader and every instruction that is new.
    pub version: u32,
}

impl Readers {
    /// The reader of a write of the cursor, and the positions before and after the write.
    /// `actors` are the actors as the frame's read has them.
    pub fn of(
        &mut self,
        names: &Names,
        actors: Option<&[u8]>,
        write: &RandomWrite,
    ) -> (u32, u32, u32) {
        let RandomWrite { at, actor, .. } = *write;
        // The game has 0 for the caller of a place without a depth.
        let caller = Some(write.caller).filter(|caller| *caller != 0);
        let (before, after) = (names.position(write.before), names.position(write.after));
        let places = &names.places;
        let entry = places.writes.get(&at).copied();
        let kind = Move::of(entry, before, after);
        // A write outside an update has zeros for its stack words, and so no phase.
        // Only the phase of the actors has an actor.
        let phase = names.phase(write.slots);
        let is = |returns: u32| phase.is_some_and(|phase| phase.0 == returns);
        let of_actor = is(ACTORS) && actor != 0;
        let actor = of_actor.then(|| (actor, names.creature(actors, actor)));
        let origin = (at, caller, phase.map(|phase| phase.0), actor, kind);
        let reader = match self.origins.get(&origin) {
            Some(reader) => *reader,
            None => {
                let call = entry.zip(caller);
                let call = call.and_then(|(entry, word)| names.caller(entry, word));
                let mut objects = Vec::new();
                if let Some((actor, creature)) = actor {
                    objects.push(("actor".to_owned(), names.actor(actor, creature)));
                } else if is(BUZZ) {
                    objects.push(("Buzz".to_owned(), "Buzz".to_owned()));
                }
                if let Some(object) = call.and_then(Call::object) {
                    // The words before its number say what kind of thing it is.
                    let kind = object.rsplit_once(' ').map_or(&*object, |(kind, _)| kind);
                    objects.push((kind.to_owned(), object));
                }
                let site = Site {
                    write: entry,
                    address: at,
                };
                let name = entry.map_or_else(|| site.place(), |entry| entry.name.clone());
                let texts = objects.iter().map(|(_, text)| &**text);
                let reader = self.add(
                    Reader {
                        kind,
                        phase: phase.map_or_else(String::new, |phase| phase.1.to_owned()),
                        object: Vec::from_iter(texts).join(", "),
                        caller: match (call, caller) {
                            (Some(call), _) => called(call),
                            // A return address that the data has no call for shows as it
                            // is.
                            (None, Some(word)) => format!("{word:#010x}"),
                            (None, None) => String::new(),
                        },
                        listed: listed(&name, &objects),
                        name,
                        sites: Vec::new(),
                        counts_as: 0,
                        words: String::new(),
                    },
                    site,
                );
                self.origins.insert(origin, reader);
                reader
            }
        };
        (reader, before, after)
    }

    /// The number of a reader, which is new or one that the log has met at another
    /// instruction or behind another caller word, with an instruction of it.
    fn add(&mut self, new: Reader, site: Site) -> u32 {
        let line = new.line();
        let met = self.list.iter().position(|reader| reader.line() == line);
        let index = met.unwrap_or(self.list.len());
        if met.is_none() {
            let same = |reader: &Reader| reader.listed == new.listed && reader.object == new.object;
            let counts_as = self.list.iter().position(same).unwrap_or(index) as u32;
            self.list.push(Reader { counts_as, ..new });
        }
        let reader = &mut self.list[index];
        if !reader.sites.iter().any(|known| known.is(&site)) {
            reader.sites.push(site);
            reader.words = reader.words();
            self.version += 1;
        }
        index as u32
    }
}

/// A function without the namespace of the game.
fn short(name: &str) -> &str {
    let nu3d = || name.strip_prefix("Nu3D::");
    name.strip_prefix("Toy2::").or_else(nu3d).unwrap_or(name)
}

/// A call as a line names it: its function, the offset of the call instruction, and in
/// brackets what the call asked for where that is not the object of the read.
fn called(call: &Call) -> String {
    let object = call.object();
    let asked = call.asked().filter(|asked| Some(asked) != object.as_ref());
    let asked = asked.map_or_else(String::new, |asked| format!(" ({asked})"));
    format!("{}+{:#x}{asked}", short(&call.function), call.at())
}

/// The name of a reader as the list has it, with its objects, each as the kind of thing
/// that it is and its text: the first object whose kind the name begins with stands in
/// the place of those words, as in `sound effect 44 pitch variation`, and where there is
/// none the objects follow in brackets, as in `particle preset (Buzz)`.
fn listed(name: &str, objects: &[(String, String)]) -> String {
    let within = |(kind, text): &(String, String)| {
        let rest = name.strip_prefix(&**kind)?;
        rest.starts_with(' ').then(|| format!("{text}{rest}"))
    };
    let texts = objects.iter().map(|(_, text)| &**text);
    match objects.iter().find_map(within) {
        Some(listed) => listed,
        None if objects.is_empty() => name.to_owned(),
        None => format!("{name} ({})", Vec::from_iter(texts).join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use belt_data::symbol_tables;

    use super::*;
    use crate::model::tests::us;

    /// What names the events of a build that is loaded where the US executable is.
    fn names(model: &Model) -> Result<Names, String> {
        Names::new(model, Places::new(model)?, 0x0040_0000..0x00E7_F000)
    }

    /// The names of the log are in the symbol table of every executable, and a build
    /// without one of them has no log.
    #[test]
    fn names_of_every_executable() {
        for table in symbol_tables() {
            let label = &table.build.label;
            assert!(names(&Model::new(&table.symbols)).is_ok(), "{label}");
        }
        let us = &symbol_tables()[0].symbols;
        for name in [
            "g_randDatBufferPtr",
            "g_randDatBuffer",
            "Toy2::Game::UpdateActors",
            UPDATE,
            BUZZ_ACTOR,
            CAMERA_TRANSFORM,
            "Toy2::g_levelActors",
        ] {
            let mut symbols = us.clone();
            symbols.remove(name);
            let missing = names(&Model::new(&symbols)).err();
            assert_eq!(missing, Some(format!("no symbol {name}")));
        }
    }

    /// The four kinds of caller words of the game, and words that name no caller.
    #[test]
    fn callers() {
        let model = us();
        let names = names(&model).unwrap();
        let caller = |(function, offset): (&str, u32), word: u32| {
            let at = model.place(function).unwrap().0 + offset;
            let call = names.caller(names.places.writes[&at], word)?;
            Some((call.function.as_str(), call.at()))
        };
        let sound = ("AudioManager::PlaySoundEffect", 0x16C);
        let movement = ("Toy2::Actor::UpdateAIMovement", 0x121);
        // A direct call of the function.
        let zurg = ("Toy2::CreatureBehaviour::Zurg3", 0x51);
        assert_eq!(caller(sound, 0x0040_6276), Some(zurg));
        // A level's script returns into the update function.
        let rain = ("Toy2::TarmacTrouble::Interactions", 0x7BC);
        let script = Some(("Toy2::Game::MainLoop", 0x1A1));
        assert_eq!(caller(rain, 0x0049_E186), script);
        // A behaviour returns into the function that calls it through the actor's pointer.
        let dodge = ("Toy2::CreatureBehaviour::Zurg3", 0xA5);
        assert_eq!(caller(dodge, 0x0040_85FF), Some((movement.0, 0xF0D)));
        // The function of the actor's call returns into the agent while a log is on.
        let actors = Some(("Toy2::Game::UpdateActors", 0x22B));
        assert_eq!(caller(movement, 0x79A6_D1FF), actors);
        assert_eq!(caller(movement, 0x0040_8920), actors);
        // A call of another function, a word of the code that is no return address of
        // the file, a word of the game's data, a word outside the image at another
        // function, and no word.
        assert_eq!(caller(sound, 0x0040_8920), None);
        assert_eq!(caller(movement, 0x0040_8921), None);
        assert_eq!(caller(movement, 0x0052_ADAC), None);
        assert_eq!(caller(sound, 0x79A6_D1FF), None);
        assert_eq!(caller(movement, 0), None);
    }

    #[test]
    fn phases_by_stack_words() {
        let model = us();
        let names = names(&model).unwrap();
        let phase = |slots: [u32; 3]| names.phase(slots).map(|phase| phase.1);
        let (buzz, camera) = (names.buzz_actor, names.camera_transform);
        // The actors' call is at the first depth. The third slot has what the call behind
        // the camera's update left there.
        assert_eq!(phase([0x0049_E158, 0, 0x0049_E150]), Some("Actors"));
        // The game's own call of Buzz's update and the level's script are at the second.
        assert_eq!(phase([buzz, 0x0049_E141, 0x300]), Some("Buzz"));
        assert_eq!(phase([14, 0x0049_E186, 0x0049_E150]), Some("Level script"));
        // Another mod's call of Buzz's update: an address of the mod in the second slot.
        assert_eq!(phase([buzz, 0x1000_2345, 0x300]), Some("Buzz"));
        // The call behind the camera's update is at the third, with both arguments above.
        assert_eq!(phase([buzz, camera, 0x0049_E150]), Some("Camera apply"));
        // Outside an update the three words are 0.
        assert_eq!(phase([0, 0, 0]), None);
        assert_eq!(phase([buzz, camera, 0x300]), None);
        // The phases are in the order of their return offsets, by which a slot finds its
        // phase.
        assert!(PHASES.is_sorted_by(|one, next| one.0 < next.0));
    }
}
