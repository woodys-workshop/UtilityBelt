//! A recording: the input of one visit of a level, a row for each update from the level
//! start on, and what Buzz brought into the level. It is made from the records of the
//! agent's recorder, kept as a text file, and turned into the records that the agent plays.
//! The module knows no game and no agent: bytes and text go in and come out.

use std::array;
use std::fmt::Write as _;
use std::ops::Range;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What the recorder reads before every update, in the order of a record: the input, the
/// check values, what marks a level start, what Buzz brings into the level, the timer that
/// turns the level's coins, which runs on from before it, and the level file. 77 bytes.
pub const RECORD: [&str; 20] = [
    "InputManager::g_curButtonsPressed",
    "InputManager::g_prevButtonsPressed",
    "InputManager::g_analogInputX",
    "InputManager::g_analogInputY",
    "InputManager::g_directionalInputCount",
    "Renderer::g_frameDelta",
    "Nu3D::Camera::g_cameraSkewPhase",
    "Toy2::g_buzzActor.transform.pos",
    "g_randDatBufferPtr",
    "Toy2::g_levelTransition",
    "Toy2::g_levelTransitionTimer",
    "Toy2::g_tickAccumulators",
    "Toy2::g_demoMode",
    "Toy2::g_buzzActor.lives",
    "Toy2::g_buzzActor.health",
    "Toy2::g_playerUnlocks",
    "SaveManager::g_curLevelTokenData",
    "SaveManager::g_save0Data.cameraType",
    "Toy2::g_pickupAnimTimer",
    "Toy2::g_levelFileIndex",
];
/// The input of an update, which a `Play` writes: the first seven places of a record, 24
/// bytes.
pub const INPUT: [&str; 7] = *RECORD.first_chunk().unwrap();
/// The length of a record of the recorder.
pub const RECORD_LENGTH: usize = 77;

/// The format and the version in the first line of a file.
const FORMAT: &str = "toy2 recording";
const VERSION: u32 = 1;

/// The actions of a file, in the order of a row's 13 characters: the letter of each, its
/// bit in the game's actions, and its name in the game's controls menu.
pub const ACTIONS: [(char, u16, &str); 13] = [
    ('U', UP, "Up"),
    ('D', DOWN, "Down"),
    ('L', LEFT, "Left"),
    ('R', RIGHT, "Right"),
    ('J', 0x4000, "Jump"),
    ('F', 0x8000, "Fire"),
    ('S', 0x2000, "Spin"),
    ('<', 0x0100, "Camera left"),
    ('>', 0x0200, "Camera right"),
    ('V', 0x0400, "Visor toggle"),
    ('T', 0x0800, "Target lock"),
    ('C', 0x1000, "Cancel"),
    ('X', 0x0001, "Exit"),
];
const UP: u16 = 0x0010;
const RIGHT: u16 = 0x0020;
const DOWN: u16 = 0x0040;
const LEFT: u16 = 0x0080;
/// The action that opens the game's pause menu, which no replay goes through.
const MENU: u16 = 0x0008;
/// The dead zone of the game's read of a stick: an axis beyond it sets the direction of its
/// side, and a stick within it on both axes is none.
pub const DEAD_ZONE: i32 = 11_200;
/// The bits of the five tokens in the token byte of a level.
const TOKENS: u32 = 0x1F;
/// The token byte of a level that is passed without a token.
const PASSED: u8 = 0x80;

/// The input of one visit of a level.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recording {
    pub header: Header,
    /// A row for each update, from the level start on.
    pub rows: Vec<Row>,
}

/// The first line of a file: what a replay has to know of the game and of the level start.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    /// The SHA-256 of the game's executable.
    pub executable: String,
    /// Whether ToyStory2Fix had replaced the game's frame delay.
    pub toystory2fix: bool,
    pub level_file: i32,
    /// What Buzz brought into the level.
    pub lives: i16,
    pub health: i16,
    pub unlocks: u16,
    /// The token byte of the level.
    pub level_tokens: u32,
    /// The byte with the control scheme and the camera mode.
    pub options: u8,
    /// The picture wobble phase of the first row.
    pub phase: i32,
    /// The pickup animation timer at the level start, which turns the coins of the level
    /// in the picture. The game does not set it there.
    pub pickup_timer: i16,
    /// How often rows of the recording were dropped.
    pub rerecords: u32,
}

/// The input of one update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    /// The actions that are pressed, as the game's bits.
    pub actions: u16,
    /// The frame delta.
    pub delta: u32,
    pub axes: Axes,
    /// The previous actions, where they are not the actions of the row before.
    pub previous: Option<u16>,
    /// Nothing for a row that no replay has confirmed.
    pub checks: Option<Checks>,
}

/// The stick of a row. Its count is 0 or 1 by these kinds: a count of 3 opens the game's
/// pause.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axes {
    /// No stick, and the axes that the keyboard's rule gives.
    Rule,
    /// No stick, and other axes than the rule's.
    Keyboard(i32, i32),
    /// The two axes of a controller's stick.
    Stick(i32, i32),
}

/// The check values: Buzz's position and the random cursor before an update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checks {
    pub position: [i32; 3],
    /// As an index of the random table.
    pub cursor: u16,
}

/// The first line of a file, as JSON.
#[derive(Serialize)]
struct FirstLine<'a> {
    format: &'a str,
    version: u32,
    #[serde(flatten)]
    header: &'a Header,
}

/// The one test of a row, which every row passes before it can reach the game: a row of a
/// file, an edited row and a row that becomes bytes for `Play`. A frame delta of 0 makes
/// the game divide by zero.
pub fn test(row: &Row) -> Result<(), String> {
    if !(1..=4).contains(&row.delta) {
        let delta = row.delta;
        return Err(format!("a frame delta of {delta}, which must be 1 to 4"));
    }
    if let Axes::Keyboard(x, y) | Axes::Stick(x, y) = row.axes
        && let Some(axis) = [x, y].into_iter().find(|axis| axis.unsigned_abs() > 32768)
    {
        return Err(format!("an axis of {axis}, which must be -32768 to 32768"));
    }
    if row.actions & MENU != 0 {
        return Err("the action Menu, which opens the game's pause menu".into());
    }
    Ok(())
}

impl Recording {
    /// Reads a file. The error names the line.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        let first = |error| format!("line 1: {error}");
        let json = serde_json::from_str::<Value>(lines.next().unwrap_or_default());
        let json = json.map_err(first)?;
        // Before the fields: a file of a later version can have other ones.
        if json["format"] != FORMAT || json["version"] != VERSION {
            return Err(format!(
                "line 1: not version {VERSION} of the format \"{FORMAT}\""
            ));
        }
        let row = |(line, number): (&str, usize)| {
            Row::parse(line).map_err(|reason| format!("line {number}: {reason}"))
        };
        Ok(Self {
            header: serde_json::from_value(json).map_err(first)?,
            rows: lines.zip(2..).map(row).collect::<Result<_, _>>()?,
        })
    }

    /// The text of a file, for rows that pass the test: a file has no letter for Menu. Each
    /// part goes into the one text, which a window writes between two of its frames.
    pub fn write(&self) -> String {
        let first = FirstLine {
            format: FORMAT,
            version: VERSION,
            header: &self.header,
        };
        let mut text = serde_json::to_string(&first).expect("a first line is JSON");
        text.push('\n');
        for row in &self.rows {
            text.extend(letters(row.actions));
            let _ = write!(text, " {}", row.delta);
            let _ = match row.axes {
                Axes::Rule => Ok(()),
                Axes::Keyboard(x, y) => write!(text, " k{x},{y}"),
                Axes::Stick(x, y) => write!(text, " s{x},{y}"),
            };
            if let Some(previous) = row.previous {
                text += " p";
                text.extend(letters(previous));
            }
            if let Some(checks) = row.checks {
                let ([x, y, z], cursor) = (checks.position, checks.cursor);
                let _ = write!(text, " ={x},{y},{z},{cursor}");
            }
            text.push('\n');
        }
        text
    }

    /// The records for `Play` of the rows from `first` up to `end`, each the 24 bytes of
    /// `INPUT`. The error names the row that fails the test, by the number of its update.
    pub fn tape(&self, first: usize, end: usize) -> Result<Vec<u8>, String> {
        // What the rows before leave: the actions, the stick's axes and the wobble phase.
        let (mut before, mut axes, mut phase) = (0, (0, 0), self.header.phase);
        let mut tape = Vec::new();
        for (index, row) in self.rows.iter().enumerate().take(end) {
            axes = row.own_axes().unwrap_or(axes);
            if index > 0 {
                // The game's rule: it adds this once the frame delay has set the delta.
                phase = phase.wrapping_add(((row.delta << 16) / 360) as i32);
            }
            if index >= first {
                test(row).map_err(|reason| format!("row {}: {reason}", index + 1))?;
                let stick = i32::from(matches!(row.axes, Axes::Stick(..)));
                tape.extend(row.actions.to_le_bytes());
                tape.extend(row.previous.unwrap_or(before).to_le_bytes());
                tape.extend(axes.0.to_le_bytes());
                tape.extend(axes.1.to_le_bytes());
                tape.extend(stick.to_le_bytes());
                tape.extend(row.delta.to_le_bytes());
                tape.extend(phase.to_le_bytes());
            }
            before = row.actions;
        }
        Ok(tape)
    }

    /// The first line of a visit from a record of the recorder, or nothing for a record
    /// without the marks of a level start.
    pub fn start(record: &[u8], executable: &str, toystory2fix: bool) -> Option<Header> {
        let (_, start) = read(record.try_into().ok()?, 0);
        Some(Header {
            executable: executable.into(),
            toystory2fix,
            ..start?
        })
    }

    /// Adds the row of each record. `random_table` is the address of the random table.
    pub fn push(&mut self, records: &[u8], random_table: u32) {
        // What the rows so far leave: the actions and the stick's axes.
        let mut before = self.rows.last().map_or(0, |row| row.actions);
        let axes = self.rows.iter().rev().find_map(Row::own_axes);
        let mut axes = axes.unwrap_or_default();
        for record in records.as_chunks().0 {
            let (mut row, _) = read(record, random_table);
            // A row leaves out what follows from the rows before it: the previous actions,
            // and the axes that the keyboard's rule gives.
            row.previous = row.previous.filter(|previous| *previous != before);
            let (x, y) = keyboard(row.actions).unwrap_or(axes);
            if row.axes == Axes::Keyboard(x, y) {
                row.axes = Axes::Rule;
            }
            (before, axes) = (row.actions, row.own_axes().unwrap_or(axes));
            self.rows.push(row);
        }
    }

    /// The first row from `first` on whose check values the records do not have, and which
    /// value. With `fill`, a row without check values gets those of its record.
    pub fn compare(
        &mut self,
        first: usize,
        records: &[u8],
        random_table: u32,
        fill: bool,
    ) -> Option<(usize, &'static str)> {
        let position = |checks: Option<Checks>| checks.map(|checks| checks.position);
        let rows = self.rows.iter_mut().enumerate().skip(first);
        for ((index, row), record) in rows.zip(records.as_chunks().0) {
            let game = read(record, random_table).0.checks;
            if fill {
                row.checks = row.checks.or(game);
            }
            if row.checks.is_none() {
                continue;
            }
            if position(row.checks) != position(game) {
                return Some((index, "Buzz's position"));
            }
            if row.checks != game {
                return Some((index, "the random cursor"));
            }
        }
        None
    }

    /// Why a game cannot replay the recording, from the first record of its level start.
    /// What a replay writes there is not compared: lives, health, pickup timer and options.
    pub fn fits(&self, record: &[u8], executable: &str, toystory2fix: bool) -> Result<(), String> {
        let game = Self::start(record, executable, toystory2fix);
        let game = game.ok_or("the game is not at a level start")?;
        let ours = &self.header;
        // The five tokens alone. The other bits of the byte change one thing in a level: with
        // a byte of 31 or more, the hint character says that Buzz has all the tokens.
        let tokens = |header: &Header| header.level_tokens & TOKENS;
        differ(&[
            (ours.executable != game.executable, "the executable"),
            (ours.toystory2fix != game.toystory2fix, "ToyStory2Fix"),
            (ours.level_file != game.level_file, "the level"),
            (ours.unlocks != game.unlocks, "the unlocks"),
            (tokens(ours) != tokens(&game), "the tokens of the level"),
        ])
    }
}

/// The refusal that names the first thing in which a recording and a game differ. Each
/// thing comes with whether they differ in it.
pub fn differ(differences: &[(bool, &str)]) -> Result<(), String> {
    match differences.iter().find(|(differs, _)| *differs) {
        Some((_, what)) => Err(format!("the recording and the game differ in {what}")),
        None => Ok(()),
    }
}

impl Header {
    /// The token byte with which the game loads the level as the first line has it: the
    /// byte that the game holds where it has the five tokens of the first line, and else
    /// that of the first line, or `PASSED` in the place of 0, so that the level stays passed.
    pub fn token_byte(&self, held: u8) -> u8 {
        match self.level_tokens as u8 {
            ours if u32::from(ours ^ held) & TOKENS == 0 => held,
            0 => PASSED,
            ours => ours,
        }
    }
}

/// The edits. Each tests the rows that it changes and drops the check values from the first
/// of them on.
impl Recording {
    /// Switches an action of a row on or off. A direction makes the row one of the
    /// keyboard, whose axes follow its actions.
    pub fn switch(&mut self, row: usize, action: u16) -> Result<(), String> {
        self.edit(row..row + 1, |row| {
            row.actions ^= action;
            if action & (UP | DOWN | LEFT | RIGHT) != 0 {
                row.axes = Axes::Rule;
            }
        })
    }

    pub fn set_delta(&mut self, row: usize, delta: u32) -> Result<(), String> {
        self.edit(row..row + 1, |row| row.delta = delta)
    }

    /// Makes rows those of a controller's stick with these axes, and with the directions
    /// that the game's read of a stick sets for them. Without axes they become rows of the
    /// keyboard, which keep their directions.
    pub fn set_stick(
        &mut self,
        rows: Range<usize>,
        stick: Option<(i32, i32)>,
    ) -> Result<(), String> {
        // An axis beyond the dead zone gives the direction of its side.
        let side = |axis: i32, above, below| match axis {
            _ if axis > DEAD_ZONE => above,
            _ if axis < -DEAD_ZONE => below,
            _ => 0,
        };
        self.edit(rows, |row| match stick {
            None => row.axes = Axes::Rule,
            Some((x, y)) => {
                row.axes = Axes::Stick(x, y);
                row.actions &= !(UP | DOWN | LEFT | RIGHT);
                row.actions |= side(x, RIGHT, LEFT) | side(y, UP, DOWN);
            }
        })
    }

    /// Adds a row without an action before a row, or after the last one.
    pub fn insert(&mut self, row: usize) {
        let row = row.min(self.rows.len());
        self.rows.insert(row, Row::new(0, 1));
        self.uncheck(row);
    }

    pub fn delete(&mut self, rows: Range<usize>) {
        let end = rows.end.min(self.rows.len());
        let start = rows.start.min(end);
        self.rows.drain(start..end);
        self.uncheck(start);
    }

    /// Changes rows. A changed row that fails the test leaves all as they are: the error
    /// names it by the number of its update.
    fn edit(&mut self, rows: Range<usize>, change: impl Fn(&mut Row)) -> Result<(), String> {
        let missing = "the recording has no such row";
        let mut changed = self.rows.get(rows.clone()).ok_or(missing)?.to_vec();
        for (row, update) in changed.iter_mut().zip(rows.start + 1..) {
            change(row);
            test(row).map_err(|reason| format!("update {update}: {reason}"))?;
        }
        self.rows[rows.clone()].copy_from_slice(&changed);
        self.uncheck(rows.start);
        Ok(())
    }

    /// Drops the check values from a row on: an edit changes what the game does from there.
    pub fn uncheck(&mut self, from: usize) {
        for row in self.rows.iter_mut().skip(from) {
            row.checks = None;
        }
    }
}

impl Row {
    /// A row of the keyboard without the parts that a row can do without.
    pub const fn new(actions: u16, delta: u32) -> Self {
        Self {
            actions,
            delta,
            axes: Axes::Rule,
            previous: None,
            checks: None,
        }
    }

    /// The row of a line of a file: `ACTIONS DELTA`, then the parts that it needs.
    fn parse(line: &str) -> Result<Self, String> {
        let mut words = line.split_whitespace();
        let pressed = actions(words.next().unwrap_or_default())?;
        let delta = words.next().and_then(|delta| delta.parse().ok());
        let mut row = Self::new(pressed, delta.ok_or("no frame delta after the actions")?);
        for part in words {
            let mut rest = part.chars();
            match (rest.next(), rest.as_str()) {
                (Some('s'), axes) if row.axes == Axes::Rule => {
                    let [x, y] = numbers(axes)?;
                    row.axes = Axes::Stick(x, y);
                }
                (Some('k'), axes) if row.axes == Axes::Rule => {
                    let [x, y] = numbers(axes)?;
                    row.axes = Axes::Keyboard(x, y);
                }
                (Some('p'), previous) if row.previous.is_none() => {
                    row.previous = Some(actions(previous)?);
                }
                (Some('='), checks) if row.checks.is_none() => {
                    let [x, y, z, cursor] = numbers(checks)?;
                    let cursor = u16::try_from(cursor);
                    let cursor = cursor.map_err(|_| format!("{part} has no random cursor"))?;
                    let position = [x, y, z];
                    row.checks = Some(Checks { position, cursor });
                }
                _ => {
                    let parts = "one of sX,Y and kX,Y, one pACTIONS and one =X,Y,Z,CURSOR";
                    return Err(format!("{part}: a row takes {parts}"));
                }
            }
        }
        test(&row)?;
        Ok(row)
    }

    /// The stick's axes, or nothing where they stay as the row before left them.
    fn own_axes(&self) -> Option<(i32, i32)> {
        match self.axes {
            Axes::Rule => keyboard(self.actions),
            Axes::Keyboard(x, y) | Axes::Stick(x, y) => Some((x, y)),
        }
    }
}

/// The keyboard's rule: the stick's axes that the game's read of the keyboard stores for
/// the actions, with its first key configuration. With no key down it stores none.
fn keyboard(actions: u16) -> Option<(i32, i32)> {
    let pressed = |action| actions & action != 0;
    // Right decides over Left, and Down over Up.
    let x = match (pressed(RIGHT), pressed(LEFT)) {
        (true, _) => 32768,
        (false, true) => -32768,
        (false, false) => 0,
    };
    let y = match (pressed(DOWN), pressed(UP)) {
        (true, _) => -32768,
        (false, true) => 32768,
        (false, false) => 0,
    };
    (actions != 0).then_some((x, y))
}

/// The 13 characters of actions in a file: the letter of each that is pressed, and a dot
/// for any other.
fn letters(actions: u16) -> impl Iterator<Item = char> {
    let letter = move |(letter, bit, _)| if actions & bit != 0 { letter } else { '.' };
    ACTIONS.into_iter().map(letter)
}

/// The actions of 13 characters of a file.
fn actions(text: &str) -> Result<u16, String> {
    let pressed = |(letter, (own, bit, _))| if letter == own { bit } else { 0 };
    let actions = text.chars().zip(ACTIONS).map(pressed).sum();
    // The text has to be what is written for the actions.
    if letters(actions).eq(text.chars()) {
        Ok(actions)
    } else {
        let all = String::from_iter(ACTIONS.map(|(letter, ..)| letter));
        Err(format!(
            "\"{text}\" is not 13 characters, each a dot or its letter of {all}"
        ))
    }
}

/// The numbers of a part of a row, which has commas between them.
fn numbers<const N: usize>(text: &str) -> Result<[i32; N], String> {
    let numbers = text.split(',').map(|number| number.parse().ok());
    let numbers = numbers.collect::<Option<Vec<i32>>>();
    let numbers = numbers.and_then(|numbers| numbers.try_into().ok());
    numbers.ok_or_else(|| format!("\"{text}\" is not {N} numbers with commas between them"))
}

/// What a record of the recorder holds, read in the order of `RECORD`: the row of its
/// update with every part, and what a first line has of a level start, if the record has
/// the marks of one. The game stores a number little-endian.
fn read(record: &[u8; RECORD_LENGTH], random_table: u32) -> (Row, Option<Header>) {
    let rest = &mut record.as_slice();
    let actions = u16::from_le_bytes(take(rest));
    let previous = u16::from_le_bytes(take(rest));
    let [x, y, count] = array::from_fn(|_| i32::from_le_bytes(take(rest)));
    let delta = u32::from_le_bytes(take(rest));
    let phase = i32::from_le_bytes(take(rest));
    let position = array::from_fn(|_| i32::from_le_bytes(take(rest)));
    let cursor = u32::from_le_bytes(take(rest)).wrapping_sub(random_table) as u16;
    let row = Row {
        actions,
        delta,
        axes: match count {
            0 => Axes::Keyboard(x, y),
            _ => Axes::Stick(x, y),
        },
        previous: Some(previous),
        checks: Some(Checks { position, cursor }),
    };
    // The marks: no level transition, its timer at 90, tick phases of 0 and no demo.
    let [transition, timer] = array::from_fn(|_| i16::from_le_bytes(take(rest)));
    let (tick_phases, demo): ([u8; 12], [u8; 4]) = (take(rest), take(rest));
    let start = (transition, timer, tick_phases, demo) == (0, 90, [0; 12], [0; 4]);
    let header = Header {
        lives: i16::from_le_bytes(take(rest)),
        health: i16::from_le_bytes(take(rest)),
        unlocks: u16::from_le_bytes(take(rest)),
        level_tokens: u32::from_le_bytes(take(rest)),
        options: u8::from_le_bytes(take(rest)),
        phase,
        pickup_timer: i16::from_le_bytes(take(rest)),
        level_file: i32::from_le_bytes(take(rest)),
        ..Header::default()
    };
    (row, start.then_some(header))
}

/// Takes the bytes of a number from the front of a record.
fn take<const N: usize>(record: &mut &[u8]) -> [u8; N] {
    let (number, rest) = record.split_first_chunk().expect("a whole record");
    *record = rest;
    *number
}

#[cfg(test)]
mod tests {
    use std::fmt::Display;

    use super::*;
    use crate::model::Model;
    use crate::model::tests::us;

    const JUMP: u16 = 0x4000;
    const FIRE: u16 = 0x8000;
    /// The address of the random table in the records of the tests.
    const TABLE: u32 = 0x0084_C3E0;
    /// The first line of the files of the tests.
    const FIRST: &str = concat!(
        r#"{"format":"toy2 recording","version":1,"#,
        r#""executable":"023eb6a9459443b34d24cf685591bfeb3b95e1acf579405f6d8fa4407ccbdaf0","#,
        r#""toystory2fix":true,"level_file":1,"lives":5,"health":14,"unlocks":0,"#,
        r#""level_tokens":128,"options":192,"phase":31668,"pickup_timer":7,"rerecords":12}"#,
    );

    /// The recording of a file with these rows.
    fn file(rows: &[impl Display]) -> Recording {
        let lines = rows.iter().map(|row| format!("{row}\n"));
        Recording::parse(&format!("{FIRST}\n{}", String::from_iter(lines))).unwrap()
    }

    /// The rows of a recording as a file has them.
    fn rows(recording: &Recording) -> Vec<String> {
        let text = recording.write();
        text.lines().skip(1).map(String::from).collect()
    }

    /// The 24 bytes of an input: the actions, the previous actions, the two axes and the
    /// count of the stick, the frame delta and the wobble phase.
    fn input(actions: u16, previous: u16, stick: [i32; 3], delta: u32, phase: i32) -> Vec<u8> {
        let (actions, previous) = (actions.to_le_bytes(), previous.to_le_bytes());
        let stick = stick.map(i32::to_le_bytes).concat();
        let (delta, phase) = (delta.to_le_bytes(), phase.to_le_bytes());
        [&actions[..], &previous, &stick, &delta, &phase].concat()
    }

    /// A record of the recorder: an input, Buzz's position, the random cursor, and a level
    /// start that Buzz enters with 5 lives, a health of 14, the unlocks 3, the token byte
    /// 0x82 and the options 0xC0, with a pickup animation timer of 7, of the level file 1.
    fn record(input: &[u8], position: [i32; 3], cursor: u32) -> Vec<u8> {
        let mut record = input.to_vec();
        record.extend(position.map(i32::to_le_bytes).concat());
        record.extend((TABLE + cursor).to_le_bytes());
        // No level transition, its timer at 90, tick phases of 0 and no demo.
        record.extend([0, 0, 90, 0]);
        record.extend([0; 16]);
        record.extend([5, 0, 14, 0, 3, 0, 0x82, 0, 0, 0, 0xC0]);
        record.extend([7, 0]);
        record.extend([1, 0, 0, 0]);
        record
    }

    #[test]
    fn a_file_written_and_read_back() {
        // Each part of a row there and left out.
        let lines = [
            "............. 1 =194774,60029,-361401,0",
            "U..RJ........ 2",
            "UDLRJFS<>VTCX 3 s-32768,12800 p............. =1,-2,3,2047",
            "............X 4 k0,32768 p.....F.......",
        ];
        let recording = file(&lines);
        assert_eq!(rows(&recording), lines);
        assert_eq!(recording.write().lines().next(), Some(FIRST));
        assert_eq!(recording.header.phase, 31668);
        let checks = |position, cursor| Some(Checks { position, cursor });
        let expected = [
            Row {
                checks: checks([194_774, 60_029, -361_401], 0),
                ..Row::new(0, 1)
            },
            Row::new(UP | RIGHT | JUMP, 2),
            Row {
                axes: Axes::Stick(-32768, 12800),
                previous: Some(0),
                checks: checks([1, -2, 3], 2047),
                ..Row::new(0xFFF1, 3)
            },
            Row {
                axes: Axes::Keyboard(0, 32768),
                previous: Some(FIRE),
                ..Row::new(0x0001, 4)
            },
        ];
        assert_eq!(recording.rows, expected);
        // A row that a person has changed: its parts in another order, other white space
        // and the line end of Windows.
        let changed = "  UDLRJFS<>VTCX 3\t=1,-2,3,2047   p............. s-32768,12800 \r";
        assert_eq!(file(&[changed]).rows, expected[2..3]);
    }

    #[test]
    fn a_broken_file_is_refused_with_the_number_of_its_line() {
        // Whether a file is refused with this number of a line and with this reason.
        let refused = |text: &str, line: &str, reason: &str| {
            let message = Recording::parse(text).unwrap_err();
            message.starts_with(line) && message.contains(reason)
        };
        // A first line that is no JSON, that lacks a field, and one of another format or of
        // another version.
        let first = [
            (String::new(), "EOF"),
            ("U............ 1".into(), "expected value"),
            (FIRST.replace("\"lives\":5,", ""), "missing field `lives`"),
            (FIRST.replace("toy2", "toy3"), "not version 1 of the format"),
            (FIRST.replacen(":1,", ":2,", 1), "not version 1"),
            // A later version, whose first line has other fields.
            (
                FIRST.replacen(":1,", ":2,", 1).replace("lives", "life"),
                "not version 1",
            ),
            ("7".into(), "not version 1"),
        ];
        for (first, reason) in first {
            let text = format!("{first}\nU............ 1\n");
            assert!(refused(&text, "line 1: ", reason), "{reason}");
        }
        let rows = [
            // Another number of action characters, an unknown one, and a letter that is not
            // in its place.
            ("U........... 1", "\"U...........\" is not 13 characters"),
            ("U...J.......... 1", "is not 13 characters"),
            ("U...j........ 1", "or its letter of UDLRJFS<>VTCX"),
            (".U........... 1", "is not 13 characters"),
            ("U............ 1 pU", "\"U\" is not 13 characters"),
            ("", "\"\" is not 13 characters"),
            ("U............", "no frame delta"),
            ("U............ one", "no frame delta"),
            // Both `s` and `k`, a part twice, and a part that a row does not have.
            ("U............ 1 s1,2 k1,2", "k1,2: a row takes one of"),
            ("U............ 1 =1,2,3,4 =1,2,3,4", "=1,2,3,4: a row takes"),
            ("U............ 1 x", "x: a row takes"),
            ("U............ 1 s1", "\"1\" is not 2 numbers"),
            ("U............ 1 =1,2,3,four", "is not 4 numbers"),
            ("U............ 1 =1,2,3,-4", "has no random cursor"),
        ];
        for (row, reason) in rows {
            let text = format!("{FIRST}\nU............ 1\n{row}\n............. 2\n");
            assert!(refused(&text, "line 3: ", reason), "{row}");
        }
    }

    #[test]
    fn the_test_of_a_row_from_each_of_its_callers() {
        let delta = |delta: u32| format!("a frame delta of {delta}, which must be 1 to 4");
        let axis = |axis: i32| format!("an axis of {axis}, which must be -32768 to 32768");
        let menu = "the action Menu, which opens the game's pause menu".to_owned();
        // The second row has the largest frame delta and the largest axes that pass.
        let good = file(&["U............ 1", "............. 4 s-32768,32768"]);
        assert_eq!(good.tape(0, 2).map(|tape| tape.len()), Ok(48));
        // What makes the second row one that the test refuses, and why it does.
        type Change = fn(&mut Row);
        let changes: [(Change, String); 5] = [
            (|row| row.delta = 0, delta(0)),
            (|row| row.delta = 5, delta(5)),
            (|row| row.axes = Axes::Stick(40_000, 0), axis(40_000)),
            (|row| row.axes = Axes::Keyboard(0, -40_000), axis(-40_000)),
            (|row| row.actions = JUMP | MENU, menu.clone()),
        ];
        for (change, reason) in changes {
            let mut bad = good.clone();
            change(&mut bad.rows[1]);
            assert_eq!(test(&bad.rows[1]), Err(reason.clone()));
            // The bytes for `Play` name the row, the reader of a file names the line, and an
            // edit of the row names its update. A file has no letter for Menu.
            assert_eq!(bad.tape(0, 2), Err(format!("row 2: {reason}")));
            assert!(bad.tape(0, 1).is_ok());
            if reason != menu {
                let read = Recording::parse(&bad.write());
                assert_eq!(read, Err(format!("line 3: {reason}")));
            }
            assert_eq!(bad.switch(1, FIRE), Err(format!("update 2: {reason}")));
        }
        // An edit that would make such a row changes nothing.
        let mut edited = good.clone();
        let refused = |reason: String| Err(format!("update 1: {reason}"));
        assert_eq!(edited.set_delta(0, 0), refused(delta(0)));
        assert_eq!(edited.set_delta(0, 5), refused(delta(5)));
        assert_eq!(edited.switch(0, MENU), refused(menu));
        assert_eq!(edited, good);
    }

    #[test]
    fn rows_of_a_recorded_visit() {
        // Three samples of keyboard input from Andy's House, with 24 bytes per update: the
        // level start, simultaneous Up and Down, and axes retained after key release.
        let kept = include_str!("../testdata/recording/keyboard.txt");
        for run in kept.split("\n\n") {
            let inputs = Vec::from_iter(run.split_whitespace().map(|row| {
                let byte = |at| u8::from_str_radix(&row[at..at + 2], 16).unwrap();
                Vec::from_iter((0..row.len()).step_by(2).map(byte))
            }));
            let mut recording = Recording::default();
            recording.header.phase = i32::from_le_bytes(inputs[0][20..].try_into().unwrap());
            for input in &inputs {
                recording.push(&record(input, [0; 3], 0), TABLE);
            }
            // The keyboard's rule gives the axes of every row.
            assert!(rows(&recording).iter().all(|row| !row.contains('k')));
            let read = Recording::parse(&recording.write()).unwrap();
            assert_eq!(read, recording);
            assert_eq!(read.tape(0, inputs.len()).unwrap(), inputs.concat());
            assert_eq!(read.tape(12, 20).unwrap(), inputs[12..20].concat());
        }
    }

    #[test]
    fn axes_off_the_rule_and_of_a_controller() {
        let inputs = [
            input(UP, 0, [0, 32768, 0], 1, 0),
            // Other axes than those of the first key configuration, which stay while no key
            // is down, and the previous actions as the game's pause menu leaves them.
            input(UP, UP, [0, 20000, 0], 1, 182),
            input(0, UP, [0, 20000, 0], 1, 364),
            input(0, JUMP, [0, 0, 0], 1, 546),
            // A controller, also where its axes are those of the rule.
            input(UP, 0, [5120, 32512, 1], 2, 910),
            input(UP | JUMP, UP, [0, 32768, 1], 1, 1092),
            input(0, UP | JUMP, [0, 32768, 0], 1, 1274),
        ];
        let mut recording = Recording::default();
        for input in &inputs {
            recording.push(&record(input, [1, 2, 3], 4), TABLE);
        }
        let lines = [
            "U............ 1 =1,2,3,4",
            "U............ 1 k0,20000 =1,2,3,4",
            "............. 1 =1,2,3,4",
            "............. 1 k0,0 p....J........ =1,2,3,4",
            "U............ 2 s5120,32512 =1,2,3,4",
            "U...J........ 1 s0,32768 =1,2,3,4",
            "............. 1 =1,2,3,4",
        ];
        assert_eq!(rows(&recording), lines);
        // The rows of the file are those of the records, and so are their bytes for `Play`.
        let read = Recording::parse(&recording.write()).unwrap();
        assert_eq!(read, recording);
        assert_eq!(read.tape(0, 7).unwrap(), inputs.concat());
    }

    #[test]
    fn the_wobble_phase_by_the_rule_of_the_game() {
        let recording = file(&[1, 1, 2, 3, 4].map(|delta| format!("............. {delta}")));
        let tape = recording.tape(0, 5).unwrap();
        let (records, _) = tape.as_chunks::<24>();
        let phase = |record: &[u8; 24]| i32::from_le_bytes(*record.last_chunk().unwrap());
        // The first row has the phase of the first line, whatever its frame delta, and a
        // frame delta of 1, 2, 3 and 4 adds 182, 364, 546 and 728.
        let phases = [31668, 31850, 32214, 32760, 33488];
        assert_eq!(Vec::from_iter(records.iter().map(phase)), phases);
        // The rows from a later one on have the bytes that they have in the whole tape.
        assert_eq!(recording.tape(3, 5).unwrap(), tape[3 * 24..]);
        assert_eq!(recording.tape(2, 9).unwrap(), tape[2 * 24..]);
        assert!(recording.tape(3, 2).unwrap().is_empty());
    }

    #[test]
    fn an_edit_drops_the_check_values_from_its_row_on() {
        let first = "U............ 1 =1,2,3,4";
        let pad = "U............ 2 s5,-6 =1,2,3,4";
        let recorded = file(&[first, pad, "............. 3 =1,2,3,4"]);
        // The rows after an edit.
        let edited = |edit: fn(&mut Recording)| {
            let mut recording = recorded.clone();
            edit(&mut recording);
            rows(&recording)
        };
        // A row of a controller keeps its axes until one of its directions is switched.
        let jump = edited(|recording| recording.switch(1, JUMP).unwrap());
        assert_eq!(jump, [first, "U...J........ 2 s5,-6", "............. 3"]);
        let no_up = edited(|recording| recording.switch(1, UP).unwrap());
        assert_eq!(no_up, [first, "............. 2", "............. 3"]);
        let delta = edited(|recording| recording.set_delta(2, 4).unwrap());
        assert_eq!(delta, [first, pad, "............. 4"]);
        let inserted = edited(|recording| recording.insert(1));
        let moved = ["U............ 2 s5,-6", "............. 3"];
        assert_eq!(inserted, [first, "............. 1", moved[0], moved[1]]);
        let deleted = edited(|recording| recording.delete(0..2));
        assert_eq!(deleted, ["............. 3"]);
        // Rows that the recording does not have.
        let after = edited(|recording| recording.insert(9));
        assert_eq!(after[3], "............. 1");
        let none = edited(|recording| recording.delete(3..9));
        assert_eq!(none, rows(&recorded));
        let mut recording = recorded.clone();
        let missing = Err("the recording has no such row".into());
        assert_eq!(recording.switch(3, JUMP), missing);
        assert_eq!(recording.set_delta(3, 2), missing);
        assert_eq!(recording, recorded);
    }

    #[test]
    fn a_stick_gives_the_directions_of_its_axes() {
        let first = "............. 1 =1,2,3,4";
        let others = ["UD..J........ 2 =1,2,3,4", "..L.......... 1 =1,2,3,4"];
        let mut recording = file(&[first, others[0], others[1]]);
        // An axis beyond the dead zone gives the direction of its side, and the rows have
        // no other direction. The check values go from the first of the rows on.
        let sticks = [
            ((0, 32768), "U..."),
            ((-32768, -11264), ".DL."),
            ((11264, 11200), "...R"),
            ((11200, -11200), "...."),
        ];
        for ((x, y), directions) in sticks {
            recording.set_stick(1..3, Some((x, y))).unwrap();
            let second = format!("{directions}J........ 2 s{x},{y}");
            let third = format!("{directions}......... 1 s{x},{y}");
            assert_eq!(rows(&recording), [first.to_owned(), second, third]);
        }
        // Without its stick a row is one of the keyboard, with the directions that it had.
        recording.set_stick(1..3, Some((20000, 20000))).unwrap();
        recording.set_stick(1..2, None).unwrap();
        let keys = ["U..RJ........ 2", "U..R......... 1 s20000,20000"];
        assert_eq!(rows(&recording)[1..], keys);
        // An axis that the test refuses, and a row that the recording does not have: no row
        // changes.
        let axis = Err("update 1: an axis of 40000, which must be -32768 to 32768".into());
        assert_eq!(recording.set_stick(0..3, Some((40000, 0))), axis);
        let missing = Err("the recording has no such row".into());
        assert_eq!(recording.set_stick(2..4, Some((0, 32768))), missing);
        assert_eq!(rows(&recording), [first, keys[0], keys[1]]);
    }

    #[test]
    fn the_first_row_whose_check_values_differ() {
        let idle = input(0, 0, [0; 3], 1, 0);
        let before = |x: i32, cursor: u32| record(&idle, [x, -x, 7], cursor);
        let visit = [before(10, 1), before(20, 2), before(30, 3)].concat();
        let mut recording = Recording::default();
        recording.push(&visit, TABLE);
        let second = "............. 1 =20,-20,7,2";
        assert_eq!(rows(&recording)[1], second);

        // A replay in step, from the first row and from the second.
        assert_eq!(recording.compare(0, &visit, TABLE, true), None);
        let rest = &visit[RECORD_LENGTH..];
        assert_eq!(recording.compare(1, rest, TABLE, true), None);
        // Buzz at another place before the third update, and another random cursor before
        // the second.
        let replay = [before(10, 1), before(20, 2), before(31, 9)].concat();
        let position = Some((2, "Buzz's position"));
        assert_eq!(recording.compare(0, &replay, TABLE, true), position);
        let replay = [before(20, 9), before(31, 9)].concat();
        let cursor = Some((1, "the random cursor"));
        assert_eq!(recording.compare(1, &replay, TABLE, true), cursor);
        // A row without check values is in step with any record, and gets the check values
        // of its record where it is to.
        recording.rows[1].checks = None;
        assert_eq!(recording.compare(1, &replay, TABLE, false), position);
        assert_eq!(recording.rows[1].checks, None);
        assert_eq!(recording.compare(0, &visit, TABLE, true), None);
        assert_eq!(rows(&recording)[1], second);
    }

    #[test]
    fn the_first_line_of_a_visit_held_against_a_game() {
        let start = record(&input(0, 0, [0; 3], 1, 31668), [0; 3], 0);
        let header = Recording::start(&start, "us", true).unwrap();
        let first = concat!(
            r#"{"format":"toy2 recording","version":1,"executable":"us","toystory2fix":true,"#,
            r#""level_file":1,"lives":5,"health":14,"unlocks":3,"level_tokens":130,"#,
            r#""options":192,"phase":31668,"pickup_timer":7,"rerecords":0}"#,
            "\n",
        );
        let rows = vec![];
        let recording = Recording { header, rows };
        assert_eq!(recording.write(), first);
        // A record with another byte at one of its places.
        let other = |at: usize, byte: u8| {
            let mut record = start.clone();
            record[at] = byte;
            record
        };
        // No level start: a level transition, another timer of it, a tick phase that has
        // moved, a demo, and bytes that are no record.
        let later = [(40, 1), (42, 89), (44, 1), (55, 1), (56, 1)];
        for record in later.map(|(at, byte)| other(at, byte)) {
            assert_eq!(Recording::start(&record, "us", true), None);
            let fits = recording.fits(&record, "us", true);
            assert_eq!(fits, Err("the game is not at a level start".into()));
        }
        assert_eq!(Recording::start(&start[1..], "us", true), None);

        // Other lives, another health, another control scheme or camera mode and another
        // pickup animation timer, which a replay writes, and a token byte without the bit
        // `cleared`, which the cheat `level` sets.
        let written = [
            other(60, 1),
            other(62, 1),
            other(70, 0x80),
            other(71, 1),
            other(66, 0x02),
        ];
        for record in [vec![start.clone()], written.to_vec()].concat() {
            assert_eq!(recording.fits(&record, "us", true), Ok(()));
        }
        let refusals = [
            (&start, "uk", true, "the executable"),
            (&start, "us", false, "ToyStory2Fix"),
            (&other(73, 2), "us", true, "the level"),
            (&other(64, 1), "us", true, "the unlocks"),
            (&other(66, 0x92), "us", true, "the tokens of the level"),
        ];
        for (record, executable, toystory2fix, what) in refusals {
            let fits = recording.fits(record, executable, toystory2fix);
            let reason = format!("the recording and the game differ in {what}");
            assert_eq!(fits, Err(reason));
        }
    }

    #[test]
    fn the_token_byte_for_the_load_of_a_level() {
        let with = |level_tokens| Header {
            level_tokens,
            ..Header::default()
        };
        // The game's byte stays where it has the five tokens of the first line, and is that
        // of the first line elsewhere.
        let puzzle = [(0x97, 0x08), (0x09, 0x08), (0x18, 0x08), (0x88, 0x88)];
        for (held, byte) in puzzle {
            assert_eq!(with(0x08).token_byte(held), byte, "{held:#04X}");
        }
        assert_eq!(with(0x88).token_byte(0x1F), 0x88);
        // Without a token of the first line, a level that the game has passed stays passed.
        let none = [(0x00, 0x00), (0x80, 0x80), (0x1F, 0x80), (0x7F, 0x80)];
        for (held, byte) in none {
            assert_eq!(with(0).token_byte(held), byte, "{held:#04X}");
        }
    }

    /// What the module holds of the game is what the data files have: the lengths of the
    /// places of a record, in every executable, and the bits of the actions and the tokens.
    #[test]
    fn the_places_and_the_bits_of_the_data_files() {
        let lengths = [2, 2, 4, 4, 4, 4, 4, 12, 4, 2, 2, 12, 4, 2, 2, 2, 4, 1, 2, 4];
        assert_eq!(lengths.iter().sum::<u32>() as usize, RECORD_LENGTH);
        for table in belt_data::symbol_tables() {
            let model = Model::new(&table.symbols);
            let places = RECORD.map(|place| model.range(place).map(|range| range.1));
            assert_eq!(places, lengths.map(Ok), "{}", table.build.label);
        }
        assert_eq!(INPUT, RECORD[..7]);

        let model = us();
        let (_, actions) = model.typed(INPUT[0], None).unwrap();
        // The data files name an action as the controls menu does: `camera_left`.
        for (_, bit, name) in ACTIONS {
            let name = name.to_lowercase().replace(' ', "_");
            assert_eq!(model.mask(&actions, &name), Ok(u32::from(bit)), "{name}");
        }
        assert_eq!(model.mask(&actions, "menu"), Ok(u32::from(MENU)));
        let (_, tokens) = model.typed(RECORD[16], None).unwrap();
        let five = ["coin", "collectible", "challenge", "puzzle", "boss"];
        let five = five.map(|name| model.mask(&tokens, name).unwrap());
        assert_eq!(five.iter().sum::<u32>(), TOKENS);
        assert_eq!(model.mask(&tokens, "cleared"), Ok(u32::from(PASSED)));
    }
}
