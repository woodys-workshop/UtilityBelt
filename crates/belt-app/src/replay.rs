//! The recording tool: while recording is on, it records the input of every visit of a
//! level, replays a recording from a level start or from a save state, and moves the game
//! to a row of it. In advanced mode it holds every level start for a moment and saves its
//! state. Recording is off until the user turns it on, and the tool then asks the game for
//! nothing. The agent writes and reads the input as its tape. The window has the tool for
//! as long as it runs, and the commands `record` and `replay` have it for a connection.
//!
//! This file has the tool's state, what a frame of the window brings it, which is the
//! exchange with the agent, the records of its tape and a restore, the level start, and
//! the files of a recording. The rest is in the files of `replay/`:
//!
//! - `hold.rs`: the game's hold as the tool asks for it and lets go of it, and what the
//!   tool waits for.
//! - `moves.rs`: the mode and the moves, as they are asked for and as the tool does them
//!   in a hold: the switch, a replay from the first row, a move to a row, a step back, and
//!   what a replay or a move that waits for its level writes to the game.
//! - `steps.rs`: the edits of the rows, with `Undo` and `Redo`.
//! - `line.rs`: the status line, with every text that the tool shows of the game.
//! - `cli.rs`: the commands `record` and `replay` of the command line, and their
//!   connection.
//! - `panel.rs`: the Recording panel of the window.
//! - `tests.rs`: the unit tests of all of these.

mod cli;
mod hold;
mod line;
mod moves;
mod panel;
mod steps;
#[cfg(test)]
pub mod tests;

pub use cli::{Connection, record, replay};
use hold::Hold;
pub use line::capital;
use line::{level, told};

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;
use std::{fs, mem};

use belt_protocol::{Identity, Mode, NOT_SYNCED, Reply, Request, Status};

use crate::frames::FrameControl;
use crate::link::Link;
use crate::memory::{Memory, Sent};
use crate::model::{Model, integer};
use crate::recording::{Header, INPUT, RECORD, RECORD_LENGTH, Recording, Row, test};
use crate::states::{BEHIND, LAST_MOVE, LEVEL_START, SaveStates};

/// Why a visit is not recorded whose level start the tool has not seen.
const UNSEEN: &str = "its level start was not recorded";
/// Why the game is off a recording with a name, after a restore.
const NOT_LED: &str = "the game is at a save state that the recording does not lead to";
/// Why a visit is not recorded any more once the agent could not send its records.
const NO_MEMORY: &str = "the game has no memory left, and rows of the visit are lost";
/// Why a visit is not recorded where the frame control cannot test the game's code.
const NO_FIX: &str = "the tool cannot tell whether ToyStory2Fix is loaded";
/// Why the valid rows end where the game played a row with a frozen value.
const FROZEN: &str = "a value was frozen";
/// Why the game is off a recording whose changed row it had played.
const PLAYED: &str = "a row that the game had played was changed";
/// Why nothing of the tool applies while recording is off.
const TURNED_OFF: &str = "recording is off";
/// The slots of the tool's own save states.
const OWN: [u8; 3] = [LEVEL_START, LAST_MOVE, BEHIND];

/// A row from which on the game is not what a replay of the rows before it gives, and why.
type Mark = (usize, String);

/// What led to a save state: the first line of the recording that the game was on, the rows
/// that it had played, and the row from which on it was not what they give, if there was one.
#[derive(Clone)]
struct Led {
    header: Header,
    rows: Vec<Row>,
    off: Option<Mark>,
}

/// A recording that the window has closed, with what the window knew of it.
struct Closed {
    name: String,
    recording: Recording,
    marked: Option<Mark>,
    file: Vec<Row>,
}

/// A change of the rows that `Undo` takes back: the rows from the first changed one on as
/// they were, with the mark that the recording had.
struct Step {
    first: usize,
    rows: Vec<Row>,
    marked: Option<Mark>,
    /// The game recorded the changed rows where a replay had ended: `Undo` leaves the game
    /// at the end of that replay again.
    ended: bool,
}

/// What the tool tells the log of the random reads, which lists the updates that the game
/// has played by their rows, in the order in which it comes about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stamp {
    /// The tool has taken a record as a row or held it against a row: the record's number,
    /// which is the agent's number of its update, the row, and the row as it then was.
    Played(u32, usize, Row),
    /// The rows from this one on are other rows than they were.
    Changed(usize),
    /// A save state was restored before the update with this number.
    Restored(u32),
}

/// What gives the game its input while the game is on the recording: the mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    /// `record`: the keyboard and the controller, and each row that the game plays goes into
    /// the recording at the place.
    Keys,
    /// `replay`: the rows of the recording, as far as a replay has them. Where it has none
    /// left, an update takes the keyboard and the controller, and the mode is `record`.
    Rows,
}

/// What the tool does with the rows that the game plays.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum State {
    /// The game is not on the recording.
    #[default]
    Off,
    /// The game takes the input of the keyboard and the controller, and each row that it
    /// plays goes into the recording at the place.
    Recording,
    /// The agent's player has the rows from the place on, and the tool compares the check
    /// values of what the game plays with those of the rows.
    Replaying,
}

/// What the tool is to do in a hold of the game.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wanted {
    /// A recording that begins at the level start of the visit, which the tool's save state
    /// of it brings back, with the game held there.
    New,
    /// The game in the state before a row, by the restore of a save state or from the next
    /// level start, in a mode from there on: held, running, or without `hold` as it was.
    Go {
        row: usize,
        input: Input,
        hold: Option<bool>,
    },
    /// The other mode at the place.
    Switch,
    /// The rows from the place on for the agent once more: an edit has changed this row
    /// and none before it.
    Again(usize),
    /// The last change of the rows taken back, or with `true` made again.
    Turn(bool),
}

/// The recording tool. The window keeps it through its connections.
#[derive(Default)]
pub struct Replay {
    /// Why the tool is disabled for the connected game: the name that its build lacks.
    pub disabled: Option<String>,
    /// In the connected game: the places of a record, the level transition with its timer
    /// and the flag of the game's pause menu, the address of the random table, that of the
    /// token bytes, which has the byte of a level at the number of its level file, and the
    /// place of the level that the level select was on last, by its number there from 0.
    record: Vec<(u32, u32)>,
    level: [(u32, u32); 3],
    table: u32,
    tokens: u32,
    selected: (u32, u32),
    /// The SHA-256 of the connected executable, as a recording names it.
    executable: String,

    // What the window keeps: it is not of one connection.
    /// Whether recording is on: the user has turned it on, or has opened a recording.
    /// While it is off the tool asks the game for nothing.
    on: bool,
    recording: Recording,
    name: String,
    /// The first row of the recording that a replay cannot repeat, and why.
    marked: Option<Mark>,
    /// The rows that the file of the recording has: those that `Open` read or `Save` wrote.
    file: Vec<Row>,
    /// The recording that was closed last.
    before: Option<Closed>,
    /// The changes of the rows that `Undo` takes back, the last one last, and those that
    /// `Redo` makes again.
    undone: Vec<Step>,
    redone: Vec<Step>,
    /// By slot, what led to each save state of the visit.
    states: BTreeMap<u8, Led>,
    /// Why what was asked of the tool did not come about, until rows are played again.
    notice: String,
    status: String,
    /// What `Save`, `Keep state` or `Open` of the panel last did, or why it did not.
    filed: Option<Result<String, String>>,
    /// The backup that the window has of the recording: its file, and what that holds.
    backed: Option<(PathBuf, Recording)>,
    /// Why the backup cannot be written, while the recording has what its backup lacks.
    no_backup: Option<String>,
    /// When the window last held the recording against its backup.
    checked: Option<Instant>,
    /// The stick's two axes and its count as a replay found them, until the tool has
    /// written them back.
    stick: Option<Vec<u8>>,

    // Of the connection.
    /// Whether the agent's recorder runs.
    recorder: bool,
    state: State,
    /// The row that the game plays next, while it is on the recording.
    place: usize,
    /// The row at which the last replay ended, where the game is until it plays on.
    ended: Option<usize>,
    /// While replaying: the row up to which the agent's player has the rows.
    until: usize,
    /// While moving: the row of the move.
    to: usize,
    /// Whether the player's rows are those of a move: they end where the game is to be
    /// held, and a fast-forward of the tool's own skips them.
    moving: bool,
    /// Of a move that is under way: whether the game is in `record` when it has arrived,
    /// and the mode that the game then gets, which is none for a hold.
    keys: bool,
    after: Option<Mode>,
    /// The row that the game has read for its next update, while it is held at the end of
    /// the rows, in `record` or where a replay has ended.
    next: Option<Row>,
    /// The fast-forward of a move presents every Nth update, and none for 0.
    every: u32,
    /// The row from which on the game is not what a replay of the rows before it gives, and
    /// why: the tool wrote to the game, or the game played a row that no replay can play.
    off: Option<Mark>,
    /// The first row of the replay whose check values the game did not have, and which
    /// value.
    out: Option<(usize, &'static str)>,
    /// The first row of the replay that had no check values.
    unchecked: Option<usize>,
    wanted: Option<Wanted>,
    /// The game's hold as the tool has it, and what the tool waits for.
    hold: Hold,
    /// Why the visit that the game is in is not recorded.
    unrecorded: String,
    /// Whether a value that no row has was frozen as of the frame before: a request of
    /// this frame can have frozen one after a level start among its records.
    frozen_before: bool,
    /// For the log of the random reads: a number that no record to come is below (that of
    /// the tape's next record, or of an earlier one behind a frame without records), and
    /// what the tool has told the log since the log last took it, from its first take on.
    number: u32,
    stamps: Option<Vec<Stamp>>,
}

/// What a frame hands the tool: the link, the frame's read, and the tools whose requests
/// it sends.
struct Frame<'a> {
    link: &'a mut dyn Link,
    memory: &'a Memory,
    states: &'a SaveStates,
    frames: &'a FrameControl,
}

impl Frame<'_> {
    /// Sends a request of the tool's own. Nothing if the game refuses it.
    fn send(&mut self, request: Request) -> io::Result<Option<Status>> {
        Ok(match self.link.request(&request)? {
            Reply::Done(status) => Some(status),
            _ => None,
        })
    }

    /// The bytes of ranges, one after the other, or nothing if one cannot be read.
    fn read(&mut self, ranges: &[(u32, u32)]) -> io::Result<Option<Vec<u8>>> {
        let ranges = ranges.to_vec();
        Ok(match self.link.request(&Request::Read { ranges })? {
            Reply::Data { ranges, .. } => {
                let ranges = ranges.into_iter().collect::<Option<Vec<_>>>();
                ranges.map(|ranges| ranges.concat())
            }
            _ => None,
        })
    }

    /// Asks for the fast-forward of a move, which presents every Nth update, or without a
    /// number for that of the frame control again.
    fn fast(&mut self, every: Option<u32>) -> io::Result<()> {
        if let Ok(request) = self.frames.fast_forward(self.memory, every) {
            self.send(request)?;
        }
        Ok(())
    }
}

impl Replay {
    /// Resolves the names that the tool needs, for a game that the app has connected to.
    /// The tape of the connection before has ended with it. What the window keeps stays.
    pub fn connect(&mut self, model: &Model, identity: &Identity) {
        if self.state != State::Off {
            let what = ["replay", "recording"][usize::from(self.state == State::Recording)];
            let place = self.place;
            self.notice = format!("the connection was lost: the {what} ended at update {place}");
        }
        (self.state, self.recorder, self.wanted, self.hold) = Default::default();
        (self.moving, self.off, self.unrecorded) = Default::default();
        (self.frozen_before, self.next) = Default::default();
        self.executable = belt_data::hex(&identity.exe_sha256);
        let places = || {
            let record = RECORD.iter().map(|place| model.range(place));
            let record = record.collect::<Result<Vec<_>, _>>()?;
            let level = [record[9], record[10], model.range("Toy2::g_isPaused")?];
            let tokens = model.address("SaveManager::g_save0Data.tokens")?;
            let selected = model.range("Toy2::g_levelIndex")?;
            let table = model.address("g_randDatBuffer")?;
            Ok((record, level, table, tokens, selected))
        };
        let resolved = places().map(|(record, level, table, tokens, selected)| {
            (self.record, self.level, self.table) = (record, level, table);
            (self.tokens, self.selected) = (tokens, selected);
        });
        self.disabled = resolved.err();
    }

    /// The mode, while the game is on the recording.
    pub fn input(&self) -> Option<Input> {
        match self.state {
            State::Off => None,
            // A move plays rows in both modes.
            State::Replaying if !(self.moving && self.keys) => Some(Input::Rows),
            // Where a replay has ended, the mode stays until the game plays an update.
            State::Recording if self.ended() => Some(Input::Rows),
            _ => Some(Input::Keys),
        }
    }

    /// Whether a replay or a move waits for a level start.
    pub fn waits_for_a_level_start(&self) -> bool {
        let waits = self.state == State::Off || self.hold.for_level_start();
        matches!(self.wanted, Some(Wanted::Go { .. })) && waits
    }

    /// The action `recording-on`: the tool records from the next level start on. A level
    /// that is played has passed its start, so its visit is not recorded.
    pub fn turn_on(&mut self, played: bool) {
        self.on = true;
        if played {
            self.unrecorded = UNSEEN.into();
        }
    }

    /// The action `recording-off`: the next frame ends what the tool had asked of the game.
    pub fn turn_off(&mut self) {
        self.on = false;
    }

    /// Whether recording is on.
    pub fn on(&self) -> bool {
        self.on
    }

    /// Whether an action of the tool with this label applies at all. The error is the
    /// line of the top bar: the name that the build lacks, or that recording is off.
    fn applies(&self, label: &str) -> Result<(), String> {
        match &self.disabled {
            Some(missing) => Err(format!("Disabled: {missing}")),
            None if !self.on => Err(format!("{label}: {TURNED_OFF}")),
            None => Ok(()),
        }
    }

    /// The action `new-recording`: closes the recording and, where the tool has the save
    /// state of the level start, begins one there with the game held. Elsewhere the next
    /// level that is entered is recorded.
    pub fn new_recording(&mut self) -> Result<(), String> {
        self.applies("New")?;
        self.open(Recording::default(), String::new());
        self.unrecorded.clear();
        if self.states.contains_key(&LEVEL_START) {
            self.wanted = Some(Wanted::New);
        }
        Ok(())
    }

    /// The action `hold` while the game's hold is the tool's own: the game then stays held
    /// when the tool has done its part. False otherwise: the action is the frame control's.
    pub fn hold(&mut self) -> bool {
        self.hold.keep()
    }

    /// The mode in which the game goes on after a hold of the tool's own, while the mode
    /// Hold of the frame's read is such a hold, as outside a level in advanced mode: the
    /// top bar then has no `Held`, and the Frame control panel has this mode.
    pub fn goes_on(&self) -> Option<Mode> {
        self.hold.own()
    }

    /// Whether the tool moves the game to a row or has asked for a hold of its own, as of
    /// its last exchange. Slow motion then sends no step: a move runs at its own pace, and
    /// a step would end a hold of the tool.
    pub fn busy(&self) -> bool {
        self.moving || self.hold.asked()
    }

    /// Nothing is wanted of the game while recording is off.
    fn want(&mut self, wanted: Option<Wanted>) {
        self.wanted = wanted.filter(|_| self.on);
        self.hold.wait_no_more();
        self.notice.clear();
    }

    /// What was wanted is over, as at a level start. A notice stays.
    fn want_nothing(&mut self) {
        self.wanted = None;
        self.hold.wait_no_more();
    }

    /// Makes a recording that of the window, in the place of the one that it has, which it
    /// keeps as the recording before if it has rows. The game is not on it. The backup of
    /// the one that it closes stays where it is. Recording is on from here: a user who
    /// opens a recording has asked for the tool.
    pub fn open(&mut self, recording: Recording, name: String) {
        self.on = true;
        let file = recording.rows.clone();
        let closed = Closed {
            name: mem::replace(&mut self.name, name),
            recording: mem::replace(&mut self.recording, recording),
            marked: self.marked.take(),
            file: mem::replace(&mut self.file, file),
        };
        if !closed.recording.rows.is_empty() {
            self.before = Some(closed);
        }
        (self.undone, self.redone) = Default::default();
        (self.filed, self.backed, self.no_backup) = Default::default();
        if self.state != State::Off {
            let unrecorded = "another recording was opened".into();
            (self.state, self.unrecorded) = (State::Off, unrecorded);
        }
        self.note(Stamp::Changed(0));
        self.want(None);
    }

    /// The recording that was closed last, with its name.
    pub fn before(&self) -> Option<(&str, &Recording)> {
        let before = self.before.as_ref()?;
        Some((&before.name, &before.recording))
    }

    /// Makes the recording that was closed last that of the window again.
    pub fn reopen(&mut self) {
        if let Some(closed) = self.before.take() {
            self.open(closed.recording, closed.name);
            (self.marked, self.file) = (closed.marked, closed.file);
        }
    }

    pub fn recording(&self) -> &Recording {
        &self.recording
    }

    /// Whether the input of the rows is another than that of the recording's file: of the
    /// rows that `Save` writes, without their check values.
    pub fn unsaved(&self) -> bool {
        let input = |row: &Row| Row {
            checks: None,
            ..*row
        };
        let rows = &self.recording.rows[..self.valid().0];
        !rows.iter().map(input).eq(self.file.iter().map(input))
    }

    /// The row that the game plays next, while the game is on the recording.
    pub fn place(&self) -> Option<usize> {
        (self.state != State::Off).then_some(self.place)
    }

    /// How many rows of the recording a replay can repeat, and why no more.
    pub fn valid(&self) -> (usize, Option<&str>) {
        let rows = self.recording.rows.len();
        match &self.marked {
            Some((row, reason)) => (rows.min(*row), Some(reason)),
            None => (rows, None),
        }
    }

    /// The rows that led to a save state, or why a replay cannot bring that state back.
    pub fn rows_of(&self, slot: u8) -> Result<&[Row], String> {
        self.led_to(slot).map(|led| led.rows.as_slice())
    }

    fn led_to(&self, slot: u8) -> Result<&Led, String> {
        match self.states.get(&slot) {
            Some(Led {
                off: Some(mark), ..
            }) => Err(told(mark)),
            Some(led) => Ok(led),
            None => Err(format!("no recorded visit led to save state {slot}")),
        }
    }

    /// The first row that the game's next update replaces: the place, while the recording
    /// has rows from the place on and the tool records, or a replay has ended before them.
    pub fn replaced(&self) -> Option<usize> {
        let ahead = self.state == State::Recording && self.place < self.recording.rows.len();
        ahead.then_some(self.place)
    }

    /// The save states of the user that the recording leads to: the slot, and the row that
    /// the game plays first after a restore of it.
    pub fn save_states(&self) -> Vec<(u8, usize)> {
        let recording = &self.recording;
        let leads = |(slot, led): (&u8, &Led)| {
            let leads = led.off.is_none()
                && same_start(&led.header, &recording.header)
                && recording.rows.starts_with(&led.rows);
            (leads && !OWN.contains(slot)).then_some((*slot, led.rows.len()))
        };
        self.states.iter().filter_map(leads).collect()
    }

    /// The row that the game has read for its next update: in a hold at the end of the
    /// rows, while the tool records and where a replay has ended.
    pub fn next(&self) -> Option<Row> {
        self.next
    }

    /// Whether the game is where a replay has ended, and has played no row by itself since.
    fn ended(&self) -> bool {
        self.state == State::Recording && self.ended == Some(self.place)
    }

    /// Writes the valid rows of the recording to a file, or with a slot the rows that led
    /// to that save state. Returns how many rows it wrote, and how many it left out.
    pub fn save(&mut self, path: &Path, slot: Option<u8>) -> Result<(usize, usize), String> {
        let (valid, rows) = (self.valid().0, &self.recording.rows);
        let (header, rows, left_out) = match slot {
            Some(slot) => {
                let led = self.led_to(slot)?;
                (&led.header, led.rows.as_slice(), 0)
            }
            None if rows.is_empty() => return Err(format!("this visit is not recorded: {UNSEEN}")),
            None => (&self.recording.header, &rows[..valid], rows.len() - valid),
        };
        let (header, rows) = (header.clone(), rows.to_vec());
        let written = Recording { header, rows };
        let failed = |error| format!("cannot write {}: {error}", path.display());
        fs::write(path, written.write()).map_err(failed)?;
        let rows = written.rows.len();
        // A kept state has a file of its own, and the recording's file is as it was.
        if slot.is_none() {
            self.file = written.rows;
        }
        Ok((rows, left_out))
    }

    /// Once per frame, after its read, in three steps: the tool asks the game for the hold
    /// that it needs, takes what the game has played since the frame before, and does in a
    /// hold what the hold is for. Then `prepare` writes what a level's load reads, for a
    /// replay or a move that waits for that level. It uses the link, because it needs the
    /// replies in the same frame. In advanced mode the tool holds every level start and
    /// saves its state. While recording is off it does none of this.
    pub fn exchange(
        &mut self,
        link: &mut dyn Link,
        memory: &Memory,
        states: &SaveStates,
        frames: &FrameControl,
        advanced: bool,
    ) -> io::Result<()> {
        let hooked = |status: &Status| status.hooked && self.disabled.is_none();
        let Some(status) = memory.status.filter(hooked) else {
            return Ok(());
        };
        let frame = &mut Frame {
            link,
            memory,
            states,
            frames,
        };
        if !self.on {
            return self.end(frame, status);
        }
        // Asked for on every frame, so that the read has them when the tool needs them:
        // what a save names, and the code that tells whether ToyStory2Fix is loaded.
        let _ = states.save_into(memory, LEVEL_START);
        let _ = frames.toystory2fix(memory);
        if !self.recorder {
            let ranges = self.record.clone();
            self.recorder = frame.send(Request::Record { ranges })?.is_some();
        }
        let (left, paused) = self.seen(memory, status);
        let status = self.ask(frame, status, left, paused, advanced)?;
        if let Some(playing) = self.catch_up(frame, left)? {
            self.work(frame, status, playing, paused)?;
            self.prepare(frame)?;
        }
        self.status = self.line();
        Ok(())
    }

    /// Recording is off: the tool ends what it had asked of the game, which are the
    /// recorder, the player with the fast-forward of a move, its own save states and a
    /// hold of its own. The game goes on with the keyboard and the controller, and the
    /// recording stays as it is. A later frame finds nothing left to end.
    fn end(&mut self, frame: &mut Frame<'_>, status: Status) -> io::Result<()> {
        let recorder = mem::take(&mut self.recorder);
        if recorder {
            frame.send(Request::Record { ranges: Vec::new() })?;
        }
        self.clear(frame, recorder)?;
        self.leave(frame)?;
        // A hold of the tool's own stands while the game's mode is Hold.
        if let (Some(mode), Mode::Hold) = (self.hold.onward(), status.mode) {
            frame.send(Request::SetMode(mode))?;
        }
        (self.wanted, self.hold, self.off) = Default::default();
        (self.next, self.frozen_before) = Default::default();
        self.notice.clear();
        self.status.clear();
        Ok(())
    }

    /// Of the frame's read: whether the game has left the loop of a level's updates, and
    /// whether it is in its pause menu.
    fn seen(&self, memory: &Memory, status: Status) -> (bool, bool) {
        let [transition, timer, paused] = self.level.map(|(address, length)| {
            let bytes = memory.get(address, length);
            bytes.map_or(0, |bytes| integer(bytes, true))
        });
        // The game leaves the loop with a level transition whose timer has run out. In a
        // respawn it enters the loop again at once, so that no request finds that moment
        // without an update to wait for.
        let left = transition != 0 && timer == 0 && !status.synced;
        (left, paused != 0)
    }

    /// The first step of a frame: the hold that the tool needs where the game is. The tool
    /// asks the game for it once: outside a level in advanced mode and for what is wanted,
    /// where it comes before the first update of the level that the game enters, and in a
    /// level for what is wanted. A hold of the tool's own that something else has ended is
    /// asked for again. Returns the game's status after that.
    fn ask(
        &mut self,
        frame: &mut Frame<'_>,
        status: Status,
        left: bool,
        paused: bool,
        advanced: bool,
    ) -> io::Result<Status> {
        self.hold.look(status.synced, left, paused);
        if !self.hold.ask(status, advanced, self.wanted.is_some()) {
            return Ok(status);
        }
        let held = frame.send(Request::SetMode(Mode::Hold))?;
        Ok(held.unwrap_or(status))
    }

    /// The second step: takes the records out of the agent's tape, and follows them with
    /// what the tools have sent, in the order of the updates. Returns whether the agent's
    /// player has rows left, or nothing where the agent had no memory for its reply.
    fn catch_up(&mut self, frame: &mut Frame<'_>, left: bool) -> io::Result<Option<bool>> {
        let Reply::Tape {
            first,
            playing,
            records,
            ..
        } = frame.link.request(&Request::Tape)?
        else {
            // The records that the agent took out for its reply are lost: the game is off
            // the recording, and a replay ends.
            if self.state != State::Off {
                (self.state, self.unrecorded) = (State::Off, NO_MEMORY.into());
            }
            return Ok(None);
        };
        let memory = frame.memory;
        let frozen = self.frozen(memory);
        self.follow(frame, memory.sent(), frozen, first, &records)?;
        self.frozen_before = frozen;
        if left {
            self.leave(frame)?;
        }
        // What needs the game on the recording has ended when the game has left it, and
        // the rows of a recording that the game is not on change at once.
        if self.state == State::Off {
            if let Some(Wanted::Turn(redo)) = self.wanted {
                self.turn(redo);
            }
            if !matches!(self.wanted, Some(Wanted::New | Wanted::Go { .. })) {
                self.wanted = None;
            }
        }
        Ok(Some(playing.is_some()))
    }

    /// The third step: in a hold, the tool does what the hold is for. Then it lets go of a
    /// hold of its own that nothing needs any more, and the game runs again, or steps.
    fn work(
        &mut self,
        frame: &mut Frame<'_>,
        status: Status,
        playing: bool,
        paused: bool,
    ) -> io::Result<()> {
        let held = status.synced && status.mode == Mode::Hold;
        if held {
            // A hold that the tool asked for outside a level lies before a first update,
            // and so can any hold in which something waits for a level start, as one that
            // a user asked for in the menus.
            if self.hold.for_first_update() || self.hold.for_level_start() {
                self.enter(frame)?;
            } else if self.state == State::Replaying && !playing {
                // The player has played its last row and holds the game.
                self.arrive(frame)?;
            }
            self.act(frame)?;
        } else if self.hold.asked() && paused {
            // In the game's pause menu no update runs, so the hold cannot come.
            (self.wanted, self.notice) = (None, "the game runs no update".into());
        }
        if self.state != State::Replaying {
            self.clear(frame, playing)?;
        }
        let after = self.hold.let_go(self.wanted.is_some());
        if let Some(mode) = after {
            frame.send(Request::SetMode(mode))?;
        }
        let stays = held && after.is_none_or(|mode| mode == Mode::Hold);
        self.next = if stays { self.ahead(frame)? } else { None };
        Ok(())
    }

    /// In a hold at the end of the rows, in `record` and where a replay has ended: what the
    /// game has read for its next update, which is a row of the recording once that update
    /// has run.
    fn ahead(&mut self, frame: &mut Frame<'_>) -> io::Result<Option<Row>> {
        if self.state != State::Recording || self.place != self.recording.rows.len() {
            return Ok(None);
        }
        let Some(record) = frame.read(&self.record)? else {
            return Ok(None);
        };
        self.recording.push(&record, self.table);
        Ok(self.recording.rows.pop())
    }

    /// Takes back what a replay leaves that has not ended in its own hold: the
    /// fast-forward of a move, the player, and the stick, whose count the game's read of
    /// the keyboard never writes.
    fn clear(&mut self, frame: &mut Frame<'_>, playing: bool) -> io::Result<()> {
        if mem::take(&mut self.moving) {
            frame.fast(None)?;
        }
        if playing {
            let (ranges, records) = (self.places(), Vec::new());
            frame.send(Request::Play { ranges, records })?;
        }
        if let Some(stick) = self.stick.take() {
            let ranges = self.record[2..5].iter().zip(stick.chunks(4));
            let ranges = ranges.map(|(range, bytes)| (range.0, bytes.to_vec()));
            let (ranges, freeze) = (ranges.collect(), false);
            frame.send(Request::Write { ranges, freeze })?;
        }
        Ok(())
    }

    /// The places of the input, which a `Play` writes.
    fn places(&self) -> Vec<(u32, u32)> {
        self.record[..INPUT.len()].to_vec()
    }

    /// Whether a value is frozen that no row has, or the game's code is patched. The frame
    /// control freezes the frame delta, which is on the tape.
    fn frozen(&self, memory: &Memory) -> bool {
        let frame_delta = self.record[5].0;
        !memory.patch.is_empty() || memory.frozen.keys().any(|address| *address != frame_delta)
    }

    /// Follows what a frame brought, in the order of the updates: the requests that the
    /// tools sent, each of which lies before the record whose number follows its count of
    /// updates, and the records, of which `first` is the number of the first.
    fn follow(
        &mut self,
        frame: &mut Frame<'_>,
        sent: &[(Sent, Result<Status, String>)],
        frozen: bool,
        mut first: u32,
        mut records: &[u8],
    ) -> io::Result<()> {
        self.number = first;
        for (sent, status) in sent {
            let Ok(status) = status else { continue };
            let before = (status.updates + 1).saturating_sub(first) as usize;
            let before = before.min(records.len() / RECORD_LENGTH);
            let (run, rest) = records.split_at(before * RECORD_LENGTH);
            self.take(frame, run)?;
            (first, records) = (first + before as u32, rest);
            if frozen {
                self.wrote(FROZEN);
            }
            match *sent {
                Sent::Save(slot) if self.state == State::Off => drop(self.states.remove(&slot)),
                Sent::Save(slot) => drop(self.states.insert(slot, self.so_far())),
                Sent::Restore(slot) => {
                    self.note(Stamp::Restored(status.updates + 1));
                    self.restored(slot);
                }
                // As `Delete` of the line of the save states sends it.
                Sent::Drop(slot) => drop(self.states.remove(&slot)),
                Sent::Write => self.wrote("the tool wrote a value of the game"),
                _ => {}
            }
        }
        if frozen {
            self.wrote(FROZEN);
        }
        self.take(frame, records)?;
        // Until the hold of an edit the game plays the rows of before the edit: the rows
        // from the edit on get no check values of it, and no lines of the random reads.
        if let Some(Wanted::Again(row)) = self.wanted {
            self.recording.uncheck(row);
            self.note(Stamp::Changed(row));
        }
        Ok(())
    }

    /// The tool has written to the game before the row at the place, or the game plays
    /// that row with a frozen value: a replay of the rows does not give what follows.
    fn wrote(&mut self, reason: &str) {
        if self.state != State::Off {
            self.off.get_or_insert((self.place, reason.into()));
        }
    }

    /// What has led to the state that the game is in, on the recording at the place.
    fn so_far(&self) -> Led {
        let rows = self.recording.rows.iter().take(self.place);
        Led {
            header: self.recording.header.clone(),
            rows: rows.copied().collect(),
            off: self.off.clone(),
        }
    }

    /// A tool has restored a save state: the game is where the rows of that state lead.
    /// The mode stays, and so does whether the game is held.
    fn restored(&mut self, slot: u8) {
        let Some(Led { header, rows, off }) = self.states.get(&slot).cloned() else {
            if self.state != State::Off {
                let unrecorded = "a save state of another visit was restored".into();
                (self.state, self.unrecorded) = (State::Off, unrecorded);
            }
            return;
        };
        // A save state without rows is of a level start.
        self.hold.at_start(rows.is_empty());
        let same = same_start(&header, &self.recording.header);
        let leads = same && self.recording.rows.starts_with(&rows);
        if self.state == State::Recording && !self.ended() && same {
            // In `record` the game is before a row of the recording, which keeps its rows
            // from there on until the game plays one by itself. What is marked of the
            // state says where the game left what its rows give.
            (self.place, self.ended, self.off) = (rows.len(), None, off.clone());
            (self.out, self.unchecked) = (None, None);
            if !leads {
                // The recording does not lead to the state: the rows that led to it take
                // the place of the recording's, as a change that `Undo` takes back, and
                // what was wanted of the rows before is over.
                let same = rows.iter().zip(&self.recording.rows);
                let first = same.take_while(|(state, row)| state == row).count();
                self.note(Stamp::Changed(first));
                let marked = off.filter(|(row, _)| *row < rows.len());
                let (marked, replaced) = (
                    mem::replace(&mut self.marked, marked),
                    self.recording.rows.split_off(first),
                );
                self.did(Step {
                    first,
                    rows: replaced,
                    marked,
                    ended: false,
                });
                self.recording.rows.extend_from_slice(&rows[first..]);
                self.recording.header.rerecords += 1;
                self.want(None);
            }
        } else if leads && off.is_none() {
            // In `replay`, also where a replay has ended, and where the game is not on the
            // recording: the recording stays as it is, and the game is on it at the save
            // state, in `replay`. In a hold, the tool restores the state once more and has
            // the rows from there for the agent. A move that is under way ends at the save
            // state: in its mode, and with the game held as at its row.
            let moving = self.state == State::Replaying && self.moving;
            let (input, hold) = match moving {
                true if self.keys => (Input::Keys, Some(true)),
                true => (Input::Rows, Some(true)),
                false => (Input::Rows, None),
            };
            let row = rows.len();
            self.state = State::Off;
            self.want(Some(Wanted::Go { row, input, hold }));
        } else if self.state != State::Off {
            (self.state, self.unrecorded) = (State::Off, NOT_LED.into());
        }
    }

    /// Takes records as rows. One with the marks of a level start begins a visit, unless
    /// it is the first of the visit that the game is in.
    fn take(&mut self, frame: &mut Frame<'_>, mut records: &[u8]) -> io::Result<()> {
        let start = |record: &[u8; RECORD_LENGTH]| Recording::start(record, "", false).is_some();
        while !records.is_empty() {
            let own = usize::from(self.hold.first_record());
            let (rows, _) = records.as_chunks();
            let next = rows.iter().skip(own).position(start);
            let run = next.map_or(rows.len(), |next| next + own) * RECORD_LENGTH;
            self.rows(&records[..run]);
            records = &records[run..];
            if !records.is_empty() {
                self.begin(frame, &records[..RECORD_LENGTH])?;
                self.hold.at_start(true);
            }
        }
        Ok(())
    }

    /// Takes the records of one visit as the rows that the game has played.
    fn rows(&mut self, mut records: &[u8]) {
        // The numbers of these records: the tape's next one is behind them.
        let first = self.number;
        self.number += (records.len() / RECORD_LENGTH) as u32;
        match self.state {
            _ if records.is_empty() => {}
            State::Off if self.unrecorded.is_empty() => self.unrecorded = UNSEEN.into(),
            State::Off => {}
            _ => self.notice.clear(),
        }
        if self.state == State::Replaying {
            let rows = self.until.saturating_sub(self.place) * RECORD_LENGTH;
            let (replayed, live) = records.split_at(rows.min(records.len()));
            let count = replayed.len() / RECORD_LENGTH;
            let rows = self.recording.rows.iter().skip(self.place).take(count);
            let unchecked = rows.enumerate().find(|(_, row)| row.checks.is_none());
            let unchecked = unchecked.map(|(at, _)| self.place + at);
            self.unchecked = self.unchecked.or(unchecked);
            if self.out.is_none() {
                // A row without check values gets those of the game while the game is what
                // its rows give.
                let (recording, fill) = (&mut self.recording, self.off.is_none());
                self.out = recording.compare(self.place, replayed, self.table, fill);
            }
            self.stamp(first, count);
            self.place += count;
            records = live;
            // An update for which the player had no row: the replay has ended.
            if !records.is_empty() {
                self.resume();
            }
        }
        if self.state == State::Recording && !records.is_empty() {
            // The first row that the game plays by itself takes the place of the rows from
            // the place on, and of their mark: a rerecord, which `Undo` takes back. So it
            // takes back the rows that the game plays behind the last row of a replay: there
            // the tool records without `record` having been chosen.
            let (first, replaces) = (self.place, self.place < self.recording.rows.len());
            let ended = self.ended();
            if replaces || ended {
                let marked = self.marked.clone().filter(|(row, _)| *row < first);
                let marked = mem::replace(&mut self.marked, marked);
                let rows = self.recording.rows.split_off(first);
                self.did(Step {
                    first,
                    rows,
                    marked,
                    ended,
                });
                self.recording.header.rerecords += u32::from(replaces);
            }
            // What a replay found is of the replay that the game is in, or that ended where
            // the game is.
            (self.out, self.unchecked) = (None, None);
            self.recording.push(records, self.table);
            // A row that no replay can play: one with Menu, which opens the pause menu.
            let mut rows = self.recording.rows.iter().enumerate().skip(self.place);
            let unplayable = |(row, input)| Some((row, test(input).err()?));
            if let Some(unplayable) = rows.find_map(unplayable) {
                self.off.get_or_insert(unplayable);
            }
            // The rows that the game plays where it is not what its rows give are not
            // valid. A mark that is there is of an earlier row.
            if let (None, Some((row, reason))) = (&self.marked, &self.off) {
                self.marked = Some(((*row).max(self.place), reason.clone()));
            }
            let count = self.recording.rows.len() - self.place;
            self.stamp(self.number - count as u32, count);
            self.place = self.recording.rows.len();
        }
    }

    /// Notes the records from `number` on that the tool has taken as the rows from the place
    /// on, for the log of the random reads.
    fn stamp(&mut self, number: u32, count: usize) {
        let Some(stamps) = &mut self.stamps else {
            return;
        };
        let rows = self.recording.rows.iter().enumerate().skip(self.place);
        let played = rows.take(count).zip(number..);
        stamps.extend(played.map(|((row, played), number)| Stamp::Played(number, row, *played)));
    }

    /// Notes something for the log of the random reads.
    fn note(&mut self, stamp: Stamp) {
        if let Some(stamps) = &mut self.stamps {
            stamps.push(stamp);
        }
    }

    /// For the log of the random reads, behind an exchange: a number that no record to come
    /// is below, and what the tool has told since the call before.
    pub fn stamps(&mut self) -> (u32, Vec<Stamp>) {
        let stamps = self.stamps.replace(Vec::new());
        (self.number, stamps.unwrap_or_default())
    }

    /// A level start among the records, which the tool has not held: the visit before it
    /// has ended, and what waited for a level start waits no more.
    fn begin(&mut self, frame: &mut Frame<'_>, record: &[u8]) -> io::Result<()> {
        self.leave(frame)?;
        self.want_nothing();
        let fix = frame.frames.toystory2fix(frame.memory);
        match fix.and_then(|fix| Recording::start(record, &self.executable, fix)) {
            Some(header) => {
                self.visit(header);
                // With a value that was frozen before the level start, no row of the
                // visit is what a replay gives.
                if self.frozen_before {
                    self.wrote(FROZEN);
                }
            }
            None if frame.frames.untested(frame.memory).is_some() => {
                self.unrecorded = NO_FIX.into();
            }
            None => self.unrecorded = UNSEEN.into(),
        }
        Ok(())
    }

    /// In a hold that can lie before the first update of what the game has entered. At a
    /// level start the visit before has ended, and the tool saves the state into its slot
    /// 0. What waited for the start of this level begins there, and any other wait is over.
    fn enter(&mut self, frame: &mut Frame<'_>) -> io::Result<()> {
        let save = frame.states.save_into(frame.memory, LEVEL_START);
        let fix = frame.frames.toystory2fix(frame.memory);
        let (false, Some(fix)) = (save.is_err_and(|reason| reason.is_empty()), fix) else {
            // The read of a later frame has what is on its way. Without the frame control's
            // test of the game's code none has it: the level start passes as one that the
            // tool has not held.
            if let Some(reason) = frame.frames.untested(frame.memory) {
                self.hold.entered();
                if self.wanted.is_some() {
                    self.notice = format!("{NO_FIX}: {reason}");
                }
                self.want_nothing();
            }
            return Ok(());
        };
        let record = frame.read(&self.record)?;
        let header = record.and_then(|record| Recording::start(&record, &self.executable, fix));
        self.hold.entered();
        let Some(header) = header else {
            // An attract demo, or a level that is under way: what is wanted is done there or
            // waits on, and the game runs on.
            return Ok(());
        };
        self.leave(frame)?;
        let (rows, off) = (Vec::new(), None);
        let start = Led {
            header: header.clone(),
            rows,
            off,
        };
        self.save_state(frame, LEVEL_START, start)?;
        self.hold.at_start(true);
        match self.wanted {
            Some(Wanted::Go { row, input, hold })
                if header.level_file == self.recording.header.level_file =>
            {
                (self.place, self.out, self.unchecked) = (0, None, None);
                if self.start(frame)? {
                    self.go(frame, row, input, hold)?;
                }
            }
            _ => self.visit(header),
        }
        self.want_nothing();
        Ok(())
    }

    /// A level start: the visit is recorded in the place of a recording without a name, or
    /// of one without rows, whose name it gets. One with a name and rows stays, and the
    /// visit is not recorded.
    fn visit(&mut self, header: Header) {
        if self.stays() {
            self.unrecorded = format!("{} is open", self.name.trim());
        } else {
            self.begun(header);
        }
    }

    /// Whether the window's recording stays at a level start: it has a name and rows.
    fn stays(&self) -> bool {
        !self.name.trim().is_empty() && !self.recording.rows.is_empty()
    }

    /// The game is before the first update of a visit that the tool records: its recording
    /// takes the place of the window's, under the name that the field has.
    fn begun(&mut self, header: Header) {
        let (rows, name) = (Vec::new(), self.name.clone());
        self.open(Recording { header, rows }, name);
        (self.state, self.place, self.ended) = (State::Recording, 0, None);
        (self.off, self.unrecorded) = (None, String::new());
    }

    /// The game has left the level: the visit has ended, and with it the save states of
    /// its level load.
    fn leave(&mut self, frame: &mut Frame<'_>) -> io::Result<()> {
        let left = self.valid().0.saturating_sub(self.place);
        if self.state == State::Replaying && left > 0 {
            self.notice = format!("the level ended with {left} rows left");
        }
        for slot in OWN {
            if self.states.contains_key(&slot) {
                frame.send(Request::Drop { slot })?;
            }
        }
        self.states.clear();
        self.state = State::Off;
        self.hold.at_start(false);
        self.unrecorded.clear();
        Ok(())
    }
}

/// Whether two first lines are of one level start as their rows were played from it: they
/// differ in the count of rerecords at most.
fn same_start(one: &Header, other: &Header) -> bool {
    let rerecords = one.rerecords;
    *one == Header {
        rerecords,
        ..other.clone()
    }
}
