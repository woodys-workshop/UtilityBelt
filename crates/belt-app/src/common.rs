//! The Common values panel: the values that a player looks at during play, with the numbers
//! that the panel computes from them, the user's favorites, and a search that pins any
//! known value.

use std::collections::{BTreeMap, BTreeSet};

use belt_data::{CommonEntry, Readout, ReadoutKind};
use eframe::egui;
use serde::{Deserialize, Serialize};

use self::drawn::Scan;
use crate::cli;
use crate::inspector::{Edit, Tree, toggle};
use crate::link::Link;
use crate::memory::Memory;
use crate::model::{self, Model, integer};
use crate::shell::{self, Shared};
use crate::values::{NO_MATCH, has, search, show};
use crate::world::Level;

mod drawn;

/// The random cursor, which holds the address of the next random byte, and the random
/// table, which it points into.
const CURSOR: &str = "g_randDatBufferPtr";
const RANDOM_TABLE: &str = "g_randDatBuffer";
/// The last place of the random table that the cursor has when an update has made its
/// wrap: the game takes 1,500 off a cursor that is past it. The tool puts and freezes the
/// cursor at no place behind it, from where an update would read past the table sooner
/// than the game does.
const LAST_PLACE: u32 = 1500;
/// The flags of Buzz.
const BUZZ_FLAGS: &str = "Toy2::g_buzzActor.actorFlags";
/// The game's running total of the instances of the scene that it draws through portals.
const SCENE: &str = "Nu3D::Portal::g_renderedScalerCount";
/// In the sample of the drawn objects, in place of the instances that the scan of the grid
/// draws: the frame was drawn through portals, and the read does not hold the scan yet.
const PORTALS: u32 = u32::MAX;
const READING: u32 = u32::MAX - 1;
/// The width of the button of a found value, which holds `Unpin`.
const PIN_WIDTH: f32 = 48.0;
/// The grey text of the search field.
const FIND: &str = "find a value to pin, by label or symbol";
/// The sections that simple mode has closed at a first start.
const CLOSED: [&str; 2] = ["Level", "Camera"];

/// What the panel keeps between runs. A panel has it as `shared.kept.common`.
#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// The places of the favorites, in the order in which they were pinned.
    pub favorites: Vec<String>,
    /// The entries that the user removed from the common list: a value by its place, a
    /// readout by its label.
    pub removed: Vec<String>,
    /// Text that the label or the place of a value has to contain to be found.
    search: String,
    /// Whether the box `Edit` is ticked: every line then starts with an `x` that removes it.
    editing: bool,
    /// The places of the lines that are open.
    open: BTreeSet<String>,
    /// The names of the sections that are closed, in simple mode and in advanced mode.
    closed: [BTreeSet<String>; 2],
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            favorites: Vec::new(),
            removed: Vec::new(),
            search: String::new(),
            editing: false,
            open: BTreeSet::new(),
            closed: [CLOSED.map(String::from).into(), BTreeSet::new()],
        }
    }
}

/// The state of the panel, which ends with the connection.
#[derive(Default)]
pub struct Common {
    /// The scalar that the user is typing a new value for.
    edit: Option<Edit>,
    readouts: Readouts,
    /// The scan of the grid for the drawn objects, once a frame has shown them.
    scan: Option<Scan>,
}

/// For each readout, by the number of its kind: the frame of the window that showed it last,
/// its sample of the read before, and its number.
pub type Readouts = BTreeMap<u8, (u64, Vec<u8>, f64)>;

impl Common {
    /// Draws the panel.
    pub fn ui(&mut self, ui: &mut egui::Ui, shared: &mut Shared<'_>) {
        let (model, level, kept) = (shared.model, shared.level, &mut shared.kept.common);
        let field = |ui: &mut egui::Ui| search(ui, &mut kept.search, FIND);
        let controls = |ui: &mut egui::Ui| {
            ui.checkbox(&mut kept.editing, "Edit");
            if kept.editing && ui.button("Reset list").clicked() {
                kept.removed.clear();
            }
        };
        egui::Sides::new().shrink_left().show(ui, field, controls);
        let text = kept.search.trim().to_lowercase();
        if !text.is_empty() {
            return found(ui, model, &mut kept.favorites, &text);
        }

        // While the list is edited, a line starts with an `x` over its box: true when the
        // `x` is clicked.
        let editing = kept.editing;
        let x = |ui: &mut egui::Ui, line: egui::Response| {
            let size = egui::Vec2::splat(line.rect.height());
            let start = egui::Rect::from_min_size(line.rect.min, size);
            editing && ui.place(start, egui::Button::new("x")).clicked()
        };
        // The favorite and the entry of the list that an `x` takes out.
        let (mut unpinned, mut removed) = (None, None);
        let (open, edit) = (&mut kept.open, &mut self.edit);
        let closed = &mut kept.closed[usize::from(shared.advanced)];
        Tree::dense(ui, model, shared.memory, edit, open, |ui, tree| {
            let known = |place: &String| model.known(place);
            let favorites = Vec::from_iter(kept.favorites.iter().filter_map(known));
            if !favorites.is_empty() {
                Self::section(ui, closed, "Favorites", |ui| {
                    for value in favorites {
                        let line = show(ui, tree, value);
                        if x(ui, line) {
                            unpinned = Some(value.known.place.clone());
                        }
                    }
                });
            }
            for section in &model.common {
                let shown =
                    |entry: &&CommonEntry| !kept.removed.iter().any(|gone| gone == key(entry));
                let mut entries = section.values.iter().filter(shown).peekable();
                if (section.advanced && !shared.advanced) || entries.peek().is_none() {
                    continue;
                }
                Self::section(ui, closed, &section.name, |ui| {
                    for entry in entries {
                        let line = match entry {
                            CommonEntry::Value(place) => match model.known(place) {
                                Some(value) => show(ui, tree, value),
                                None => continue,
                            },
                            CommonEntry::Readout(readout) => {
                                let (readouts, scan) = (&mut self.readouts, &mut self.scan);
                                show_readout(ui, tree, readouts, level, scan, readout)
                            }
                        };
                        if x(ui, line) {
                            removed = Some(key(entry).to_owned());
                        }
                    }
                });
            }
        });
        if let Some(place) = unpinned {
            kept.favorites.retain(|favorite| *favorite != place);
        }
        kept.removed.extend(removed);
    }

    /// Draws a section of the list: a header with its name, which a click closes and opens,
    /// and under an open one what `add` draws. The lines of a section are in a scope of
    /// their own: a favorite can show the place of an entry of the list.
    fn section(
        ui: &mut egui::Ui,
        closed: &mut BTreeSet<String>,
        name: &str,
        add: impl FnOnce(&mut egui::Ui),
    ) {
        let header = egui::CollapsingHeader::new(name).open(Some(!closed.contains(name)));
        if header.show(ui, add).header_response.clicked() {
            toggle(closed, name);
        }
    }
}

/// What an entry of the common list is kept under while it is removed.
fn key(entry: &CommonEntry) -> &str {
    match entry {
        CommonEntry::Value(place) => place,
        CommonEntry::Readout(readout) => &readout.label,
    }
}

/// Shows the values that the search finds, in place of the lists: each as a line with the
/// button that pins it to the favorites or takes it out of them, its label and in grey its
/// group.
fn found(ui: &mut egui::Ui, model: &Model, favorites: &mut Vec<String>, text: &str) {
    let groups = model.groups.iter();
    let found = groups.flat_map(|(group, values)| {
        let values = values.iter().filter(|value| has(value, text));
        values.map(move |value| (group, value))
    });
    let found = Vec::from_iter(found);
    if found.is_empty() {
        ui.weak(NO_MATCH);
    }
    let height = ui.spacing().interact_size.y;
    let list = shell::scroll().auto_shrink(false);
    // Only the visible lines are laid out.
    list.show_rows(ui, height, found.len(), |ui, lines| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        for (group, value) in &found[lines] {
            let (known, about) = (&value.known, value.about());
            let line = ui.horizontal(|ui| {
                let pinned = favorites.iter().position(|place| *place == known.place);
                let button = egui::Button::new(if pinned.is_some() { "Unpin" } else { "Pin" });
                let button = ui.add(button.min_size(egui::vec2(PIN_WIDTH, 0.0)));
                if button.clicked() {
                    match pinned {
                        Some(at) => {
                            favorites.remove(at);
                        }
                        None => favorites.push(known.place.clone()),
                    }
                }
                ui.label(format!("{}{}", known.label, about.mark()));
                ui.weak(group.as_str());
            });
            let note = about.note.unwrap_or_default();
            let tip = format!("{}\n{note}", known.place);
            line.response.on_hover_text(tip);
        }
    });
}

/// Shows a readout as a number without a box: with its number, or with the reason why it
/// has none. The pointer on it shows how it is computed. The two readouts of the random
/// cursor are numbers that take a change: each has the box that freezes the cursor, and an
/// edit that moves it. `level` is the level state of the frame, which has the counts of
/// actors, and `scan` is for the drawn objects.
pub fn show_readout(
    ui: &mut egui::Ui,
    tree: &mut Tree<'_>,
    readouts: &mut Readouts,
    level: &Result<Level, String>,
    scan: &mut Option<Scan>,
    readout: &Readout,
) -> egui::Response {
    let kind = readout.kind;
    let now = match sample(kind, tree.model, tree.memory, level, scan) {
        Ok(now) => now,
        Err(reason) => return tree.missing(ui, &readout.label, &reason),
    };
    let (drawn, before, shown) = readouts.entry(kind as u8).or_default();
    // A readout starts again when the frame before did not show it.
    let frame = ui.ctx().cumulative_frame_nr();
    if before.len() != now.len() || frame > *drawn + 1 {
        before.clone_from(&now);
    }
    *drawn = frame;
    // A readout of two reads keeps its number while nothing lies between them.
    if let Some(number) = number(kind, before, &now) {
        (*before, *shown) = (now, number);
    }
    let text = match kind {
        ReadoutKind::Speed | ReadoutKind::VerticalSpeed => format!("{shown:.2}"),
        _ => format!("{shown:.0}"),
    };
    // The two readouts of the random cursor have the freeze box and the edit of the cursor.
    let line = if matches!(
        kind,
        ReadoutKind::RandomTablePosition | ReadoutKind::RngValue
    ) && let Ok(address) = tree.model.address(CURSOR)
    {
        let moved = |typed: &str| cursor_for(kind, before, typed);
        tree.derived(
            ui,
            &readout.label,
            &text,
            address,
            cursor_bytes(before),
            moved,
        )
    } else {
        tree.number(ui, &readout.label, &text)
    };
    line.on_hover_text(format!("{} {text}\n{}", readout.label, readout.note))
}

/// What a readout is computed from, as the last read has it: the bytes of the places that
/// it reads, and behind them four bytes that are not the game's. They hold the address of
/// the random table for the two readouts of the random cursor, and for the numbers of a
/// frame the updates that the hook has counted. A count of actors is that of the level
/// state, in four bytes. `scan` is the scan of the grid, which the drawn objects resolve
/// when they are first shown.
fn sample(
    kind: ReadoutKind,
    model: &Model,
    memory: &Memory,
    level: &Result<Level, String>,
    scan: &mut Option<Scan>,
) -> Result<Vec<u8>, String> {
    let places: &[&str] = match kind {
        ReadoutKind::Speed | ReadoutKind::VerticalSpeed => &[
            "Toy2::g_buzzActor.transform.pos",
            "Toy2::g_tickAccumulators.tick64Acc",
        ],
        ReadoutKind::TokenCount => &["SaveManager::g_save0Data.tokens"],
        ReadoutKind::RandomTablePosition | ReadoutKind::RngValue => &[CURSOR, RANDOM_TABLE],
        ReadoutKind::DrawnObjectCount => return drawn_objects(model, memory, level, scan),
        ReadoutKind::ActiveActorCount | ReadoutKind::VisibleActorCount => {
            let (active, visible) = level.as_ref().map_err(String::clone)?.counts();
            let count = match kind {
                ReadoutKind::ActiveActorCount => active,
                _ => visible,
            };
            return Ok((count as u32).to_le_bytes().into());
        }
        ReadoutKind::MeshesPerFrame => &["Renderer::g_type9DrawCallCount"],
        ReadoutKind::VerticesPerFrame => &["Renderer::g_type9VertexCount"],
    };
    let other = match kind {
        ReadoutKind::RandomTablePosition | ReadoutKind::RngValue => model.address(RANDOM_TABLE)?,
        _ => memory.status.map_or(0, |status| status.updates),
    };
    // Every place is asked for before the first that is missing ends the frame.
    let read = places.iter().map(|place| {
        let (address, size) = model.range(place)?;
        Ok::<_, String>(memory.get(address, size)?)
    });
    let mut sample = Vec::new();
    for bytes in Vec::from_iter(read) {
        sample.extend(bytes?);
    }
    sample.extend(other.to_le_bytes());
    // A cursor that the game's pause menu has moved past the table points at no byte of it.
    if kind == ReadoutKind::RngValue && cursor(&sample).0 as usize >= cursor(&sample).1.len() {
        return Err("Random cursor is outside Random table".into());
    }
    Ok(sample)
}

/// The place of the random cursor in the random table, and the bytes of the table, from
/// the sample of a readout of the cursor: the cursor, the table and the table's address.
fn cursor(sample: &[u8]) -> (u32, &[u8]) {
    let at = |place: usize| integer(&sample[place..place + 4], false) as u32;
    let table = sample.len() - 4;
    (at(0).wrapping_sub(at(table)), &sample[4..table])
}

/// The bytes of the random cursor in such a sample, at which the tool freezes it. Or why
/// it does not: the cursor is at a place behind the last one that the tool gives it.
fn cursor_bytes(sample: &[u8]) -> Result<&[u8], &'static str> {
    if cursor(sample).0 > LAST_PLACE {
        return Err("Random cursor is past position 1500: the next update moves it back by 1500");
    }
    Ok(&sample[..4])
}

/// The bytes that put the random cursor where a number that is typed for one of its two
/// readouts asks: at that place of the table, or at the next place that holds that value,
/// from the cursor's own place on and from the table's start where none follows. Both
/// keep to the places up to `LAST_PLACE`.
fn cursor_for(kind: ReadoutKind, sample: &[u8], text: &str) -> Result<Vec<u8>, String> {
    let (cursor, table) = cursor(sample);
    let typed = model::number(text)?;
    let place = match kind {
        ReadoutKind::RandomTablePosition if typed <= LAST_PLACE => typed,
        ReadoutKind::RandomTablePosition => {
            return Err(format!("a position is 0 to {LAST_PLACE}"));
        }
        _ if typed > 255 => return Err("a random number is 0 to 255".into()),
        _ => {
            let from = if cursor <= LAST_PLACE { cursor } else { 0 };
            let holds = |place: &u32| table.get(*place as usize) == Some(&(typed as u8));
            let place = (from..=LAST_PLACE).chain(0..from).find(holds);
            place.ok_or(format!("no position up to {LAST_PLACE} holds {typed}"))?
        }
    };
    let table = integer(&sample[sample.len() - 4..], false) as u32;
    Ok((table + place).to_le_bytes().to_vec())
}

/// What the command `set` writes for a readout, which it takes by its name in the values
/// files: the address of the random cursor and its bytes for the number, for the two
/// readouts of the cursor. No other readout takes a change.
pub fn set(
    link: &mut dyn Link,
    model: &Model,
    kind: ReadoutKind,
    words: &[String],
) -> cli::Result<(u32, Vec<u8>)> {
    let ([number], ReadoutKind::RandomTablePosition | ReadoutKind::RngValue) = (words, kind) else {
        return Err("set takes one number for random-table-position or rng-value".into());
    };
    // Reads until the cursor and the table are there, as the window's frames do. A readout
    // of the cursor takes nothing from the level state and from the scan.
    let ask = |memory: &Memory| sample(kind, model, memory, &Err(String::new()), &mut None);
    let sample = Memory::default().until(link, ask)?;
    Ok((model.address(CURSOR)?, cursor_for(kind, &sample, number)?))
}

/// The sample of the drawn objects, four numbers: the game's running total of the
/// instances of the scene that it draws through portals, the instances that the scan of
/// the grid draws in a frame without portals or one of the two marks, the actors that the
/// frame draws, which are the visible ones of the level state and Buzz while he is
/// visible, and the updates that the hook has counted.
fn drawn_objects(
    model: &Model,
    memory: &Memory,
    level: &Result<Level, String>,
    scan: &mut Option<Scan>,
) -> Result<Vec<u8>, String> {
    let (total, length) = model.range(SCENE)?;
    let (buzz, flags) = model.typed(BUZZ_FLAGS, None)?;
    let visible = model.mask(&flags, "visible")?;
    let scan = match scan {
        Some(scan) => scan,
        None => scan.insert(Scan::new(model)?),
    };
    let (_, actors) = level.as_ref().map_err(String::clone)?.counts();
    // Every place is asked for before the first that is missing ends the frame.
    let total = memory.get(total, length);
    let buzz = memory.get(buzz, model.size(&flags));
    let scene = match scan.drawn(memory) {
        Ok(Some(drawn)) => drawn,
        Ok(None) => PORTALS,
        Err(reason) if reason.is_empty() => READING,
        Err(reason) => return Err(reason),
    };
    let buzz = u32::from(integer(buzz?, false) as u32 & visible != 0);
    let updates = memory.status.map_or(0, |status| status.updates);
    let sample = [
        integer(total?, false) as u32,
        scene,
        actors as u32 + buzz,
        updates,
    ];
    Ok(Vec::from_iter(
        sample.iter().flat_map(|part| part.to_le_bytes()),
    ))
}

/// The number of a readout from its samples of two reads, the read before and the last one.
/// `None` for a readout of two reads while nothing lies between them: no tick for a speed,
/// no update for a number of a frame.
fn number(kind: ReadoutKind, before: &[u8], now: &[u8]) -> Option<f64> {
    // The number in four bytes of a sample, and how far it has grown between the two.
    let at = |sample: &[u8], place: usize| integer(&sample[place..place + 4], false) as u32;
    let grown = |place: usize| f64::from(at(now, place).wrapping_sub(at(before, place)) as i32);
    match kind {
        // Buzz's position in units, and the tick phase, which wraps at 64: the units that
        // he moved in a tick, as the game's velocities are.
        ReadoutKind::Speed | ReadoutKind::VerticalSpeed => {
            let ticks = now[12].wrapping_sub(before[12]) % 64;
            let moved = match kind {
                ReadoutKind::Speed => grown(0).hypot(grown(8)),
                _ => grown(4),
            };
            (ticks != 0).then(|| moved / f64::from(ticks))
        }
        // The level select counts bits 0 to 4 of the bytes of the level files 1 to 15.
        ReadoutKind::TokenCount => {
            let tokens = now[1..16].iter().map(|level| (level & 0x1F).count_ones());
            Some(tokens.sum::<u32>().into())
        }
        // The place of the cursor in the table, and the byte of the table there.
        ReadoutKind::RandomTablePosition => Some(cursor(now).0.into()),
        ReadoutKind::RngValue => {
            let (place, table) = cursor(now);
            table.get(place as usize).map(|byte| (*byte).into())
        }
        // The count of the level state.
        ReadoutKind::ActiveActorCount | ReadoutKind::VisibleActorCount => Some(at(now, 0).into()),
        // A running total, and the updates.
        ReadoutKind::MeshesPerFrame | ReadoutKind::VerticesPerFrame => {
            let updates = grown(4);
            (updates != 0.0).then(|| grown(0) / updates)
        }
        // The instances of the scene, with the actors that are drawn: the growth of the
        // game's total in an update where the game draws through portals, and else what
        // the scan of the grid draws.
        ReadoutKind::DrawnObjectCount => {
            let scene = match at(now, 4) {
                READING => return None,
                PORTALS if grown(12) == 0.0 => return None,
                PORTALS => grown(0) / grown(12),
                drawn => f64::from(drawn),
            };
            Some(scene + f64::from(at(now, 8)))
        }
    }
}

#[cfg(test)]
mod tests {
    use belt_data::symbol_tables;

    use super::*;
    use crate::model::tests::us;
    use crate::world::tests::level;

    /// The sample of a speed: Buzz's position in units, the tick phase, and the updates.
    fn position(position: [i32; 3], tick: u8) -> Vec<u8> {
        let position = position.iter().flat_map(|axis| axis.to_le_bytes());
        Vec::from_iter(position.chain([tick, 0, 0, 0, 0]))
    }

    /// A sample of two numbers.
    fn pair(first: u32, second: u32) -> Vec<u8> {
        [first.to_le_bytes(), second.to_le_bytes()].concat()
    }

    /// The sample of a readout of the random cursor in the US executable, with the cursor
    /// at a place of a table whose byte at each place is the place's number modulo 200.
    fn cursor_sample(place: u32) -> Vec<u8> {
        let (table, _) = us().place(RANDOM_TABLE).unwrap();
        let bytes = (0..2048).map(|place| (place % 200) as u8);
        let cursor = (table + place).to_le_bytes();
        Vec::from_iter(cursor.into_iter().chain(bytes).chain(table.to_le_bytes()))
    }

    /// The place that a number typed for a readout of the random cursor moves the cursor to.
    fn moved(kind: ReadoutKind, from: u32, text: &str) -> Result<f64, String> {
        let sample = cursor_sample(from);
        let mut after = sample.clone();
        after[..4].copy_from_slice(&cursor_for(kind, &sample, text)?);
        Ok(number(ReadoutKind::RandomTablePosition, &[], &after).unwrap())
    }

    /// At a first start, and with a settings file without the field of the closed sections,
    /// simple mode has Level and Camera closed and advanced mode none. The two are sections
    /// that simple mode shows.
    #[test]
    fn sections_closed_at_first() {
        let without_closed = serde_json::from_str(r#"{ "editing": true }"#).unwrap();
        for kept in [Kept::default(), without_closed] {
            let [simple, advanced] = kept.closed;
            assert_eq!(Vec::from_iter(simple), ["Camera", "Level"]);
            assert!(advanced.is_empty());
        }
        let model = us();
        let shown = model.common.iter().filter(|section| !section.advanced);
        let names = Vec::from_iter(shown.map(|section| section.name.as_str()));
        assert!(CLOSED.iter().all(|name| names.contains(name)), "{names:?}");
    }

    #[test]
    fn changes_of_the_random_cursor() {
        use ReadoutKind::{RandomTablePosition, RngValue};
        // A place is taken as it is, up to the last one that an update's wrap leaves.
        assert_eq!(moved(RandomTablePosition, 700, "0"), Ok(0.0));
        assert_eq!(moved(RandomTablePosition, 700, "0x5DC"), Ok(1500.0));
        let outside = Err("a position is 0 to 1500".into());
        assert_eq!(moved(RandomTablePosition, 700, "1501"), outside);
        assert!(moved(RandomTablePosition, 700, "-1").is_err());
        // A value: the next place that holds it, which can be the cursor's own.
        assert_eq!(moved(RngValue, 700, "100"), Ok(700.0));
        assert_eq!(moved(RngValue, 700, "150"), Ok(750.0));
        assert_eq!(moved(RngValue, 700, "99"), Ok(899.0));
        // Behind the last place the search goes on at the table's start: place 1500 has a
        // 100, and the last 101 is at place 1301.
        assert_eq!(moved(RngValue, 1500, "100"), Ok(1500.0));
        assert_eq!(moved(RngValue, 1301, "101"), Ok(1301.0));
        assert_eq!(moved(RngValue, 1302, "101"), Ok(101.0));
        // From a cursor past the last place, as after a frame's drawing or in the game's
        // pause menu, it starts there too.
        assert_eq!(moved(RngValue, 1503, "150"), Ok(150.0));
        assert_eq!(moved(RngValue, 5000, "0"), Ok(0.0));
        let none = Err("no position up to 1500 holds 200".into());
        assert_eq!(moved(RngValue, 700, "200"), none);
        let large = Err("a random number is 0 to 255".into());
        assert_eq!(moved(RngValue, 700, "256"), large);
        assert_eq!(moved(RngValue, 700, "x"), Err("bad number: x".into()));

        // The box freezes the cursor where it is, unless that is past the last place.
        let bytes = |place| cursor_bytes(&cursor_sample(place)).map(<[u8]>::to_vec);
        assert_eq!(bytes(1500), Ok(cursor_sample(1500)[..4].to_vec()));
        assert!(bytes(1501).is_err() && bytes(5000).is_err());
    }

    #[test]
    fn readouts() {
        use ReadoutKind::*;
        // In three ticks, across the wrap of the tick phase, Buzz moves 288 units in X, 60 up
        // and 384 in Z: 480 units along the floor, 160 in a tick.
        let before = position([1000, 500, -2000], 62);
        let now = position([1288, 440, -1616], 1);
        assert_eq!(number(Speed, &before, &now), Some(160.0));
        assert_eq!(number(VerticalSpeed, &before, &now), Some(-20.0));
        // No tick has passed: a hold, or two reads of one update.
        let held = position([0, 0, 0], 62);
        assert_eq!(number(Speed, &before, &held), None);
        assert_eq!(number(VerticalSpeed, &before, &held), None);

        // Level file 1 has five tokens, 2 has two, 3 is a cleared boss level and 15 has one.
        // The byte before them belongs to no level.
        let mut tokens = vec![0; 20];
        tokens[..4].copy_from_slice(&[0x1F, 0x1F, 0x03, 0x80]);
        tokens[15] = 0x90;
        assert_eq!(number(TokenCount, &[], &tokens), Some(8.0));

        // The cursor is 1499 bytes into the table of the US executable.
        let random = cursor_sample(1499);
        assert_eq!(number(RandomTablePosition, &[], &random), Some(1499.0));
        assert_eq!(number(RngValue, &[], &random), Some(99.0));
        // The game's pause menu can move it past the table's end, where it has no byte.
        assert_eq!(
            number(RandomTablePosition, &[], &cursor_sample(2048)),
            Some(2048.0)
        );
        assert_eq!(number(RngValue, &[], &cursor_sample(2048)), None);

        // Two updates draw 900 mesh entries, also across the wrap of the running total.
        let (before, now) = (pair(u32::MAX - 99, 7), pair(800, 9));
        assert_eq!(number(MeshesPerFrame, &before, &now), Some(450.0));
        assert_eq!(number(VerticesPerFrame, &before, &now), Some(450.0));
        // No update has run: a hold, or the game's pause.
        assert_eq!(number(MeshesPerFrame, &before, &pair(900, 7)), None);

        // The drawn objects: the game's total, the scan of the grid, the drawn actors and
        // the updates. Through portals two updates draw 240 instances, also across the wrap
        // of the total, and the last frame three actors.
        let drawn =
            |sample: [u32; 4]| Vec::from_iter(sample.iter().flat_map(|part| part.to_le_bytes()));
        let before = drawn([u32::MAX - 39, PORTALS, 2, 7]);
        let portals = drawn([200, PORTALS, 3, 9]);
        assert_eq!(number(DrawnObjectCount, &before, &portals), Some(123.0));
        // No update has run, and the read does not hold the scan yet.
        assert_eq!(
            number(DrawnObjectCount, &before, &drawn([200, PORTALS, 3, 7])),
            None
        );
        assert_eq!(
            number(DrawnObjectCount, &before, &drawn([200, READING, 3, 9])),
            None
        );
        // Without portals the scan has the instances of the frame, with or without an update.
        assert_eq!(
            number(DrawnObjectCount, &portals, &drawn([200, 95, 1, 9])),
            Some(96.0)
        );

        // The counts of actors are those of the level state: the game updates two actors of
        // the level of the tests, of which the camera sees one.
        let mut level = level();
        level.actors[0].active = true;
        let (model, memory, level) = (us(), Memory::default(), Ok(level));
        let count = |kind| {
            let sample = sample(kind, &model, &memory, &level, &mut None).unwrap();
            number(kind, &[], &sample)
        };
        assert_eq!(count(ActiveActorCount), Some(2.0));
        assert_eq!(count(VisibleActorCount), Some(1.0));
    }

    /// Every readout of the common list finds its places in the symbol table of every
    /// executable: without a read its sample has no bytes yet, and no other reason.
    #[test]
    fn readouts_of_every_executable() {
        for table in symbol_tables() {
            let (model, memory) = (Model::new(&table.symbols), Memory::default());
            let entries = model.common.iter().flat_map(|section| &section.values);
            let readouts = entries.filter_map(|entry| match entry {
                CommonEntry::Readout(readout) => Some(readout),
                CommonEntry::Value(_) => None,
            });
            let level = Err(String::new());
            let missing =
                readouts.map(|readout| sample(readout.kind, &model, &memory, &level, &mut None));
            let missing = Vec::from_iter(missing.filter(|sample| *sample != Err(String::new())));
            assert!(missing.is_empty(), "{}: {missing:?}", table.build.label);
        }
    }
}
