//! The unit tests of the recording tool.

use std::ops::Range;
use std::{env, process};

use super::*;
use crate::frames::tests::CODE;
use crate::link::tests::{identity, status};
use crate::model::tests::us;

const MENU: u16 = 0x0008;
const JUMP: u16 = 0x4000;
const WROTE: &str = "the tool wrote a value of the game";
/// The address of `Toy2::g_levelTransition` in the US executable.
const TRANSITION: u32 = 0x0052_B7DC;

/// A game with the hook and the code of the US executable. It reads zeros but for that
/// code, for the record of its next update, which with a level file is that of the
/// level's start while Buzz's X is 1, for the level transition, which is 1 once the
/// game has left a level, and for what was written to it. It keeps the modes that it is
/// asked for, and while it runs no update, its replies are not synchronised. `run` lets
/// it play.
pub struct Level {
    pub synced: bool,
    pub mode: Mode,
    start: Option<i32>,
    pub left: bool,
    modes: Vec<Mode>,
    /// How many requests other than reads it has got, and whether its recorder runs.
    asked: usize,
    recorder: bool,
    /// The actions that the keyboard gives.
    keys: u16,
    /// The count of the hook's updates, and Buzz's X, which every update moves by one
    /// and a restore brings back.
    pub updates: u32,
    pub x: u32,
    /// The records that the recorder has, the rows that the player has left, and by
    /// slot Buzz's X in each save state.
    records: Vec<u8>,
    player: Vec<u8>,
    states: BTreeMap<u8, u32>,
    /// The ranges of the writes that freeze nothing, in their order. A read of a range has
    /// the bytes that were written to it last.
    written: Vec<(u32, Vec<u8>)>,
    /// With a text, it refuses a restore with that text and has no memory for the reply
    /// to `Tape`.
    refusal: &'static str,
}

impl Level {
    /// The record of the next update, with the input of the player's next row.
    fn record(&self) -> [u8; RECORD_LENGTH] {
        let mut record = match self.start {
            Some(file) if self.x == 1 => start(file),
            _ => record(self.x, 0),
        };
        record[..2].copy_from_slice(&self.keys.to_le_bytes());
        if let Some(row) = self.player.first_chunk::<24>() {
            record[..24].copy_from_slice(row);
        }
        record
    }

    /// Runs up to this many updates. The recorder has a record of each, and the player
    /// holds the game after its last row.
    pub fn run(&mut self, updates: u32) {
        for _ in 0..updates {
            if self.mode == Mode::Hold {
                return;
            }
            if self.recorder {
                self.records.extend(self.record());
            }
            (self.updates, self.x) = (self.updates + 1, self.x + 1);
            let rows = self.player.len() / 24;
            self.player.drain(..24 * rows.min(1));
            if rows == 1 {
                self.mode = Mode::Hold;
            }
        }
    }

    /// The game leaves its level and runs no update.
    pub fn leave(&mut self) {
        (self.mode, self.synced, self.left) = (Mode::Run, false, true);
    }

    /// The game is before the first update of what it has entered: a level with its level
    /// file, or an attract demo without one.
    pub fn enter(&mut self, start: Option<i32>) {
        (self.synced, self.left, self.x, self.start) = (true, false, 1, start);
    }
}

impl Link for Level {
    fn request(&mut self, request: &Request) -> io::Result<Reply> {
        let refused = matches!(request, Request::Restore { .. } | Request::Tape);
        if refused && !self.refusal.is_empty() {
            return Ok(Reply::Error(self.refusal.into()));
        }
        let mut records = Vec::new();
        self.asked += usize::from(!matches!(request, Request::Read { .. }));
        match request {
            Request::SetMode(mode) => {
                self.mode = *mode;
                self.modes.push(*mode);
            }
            Request::Record { ranges } => self.recorder = !ranges.is_empty(),
            Request::Play { records, .. } => self.player.clone_from(records),
            Request::Write { ranges, freeze } if !freeze => self.written.extend_from_slice(ranges),
            Request::Save { slot, .. } => drop(self.states.insert(*slot, self.x)),
            Request::Restore { slot } => self.x = *self.states.get(slot).unwrap_or(&self.x),
            Request::Drop { slot } => drop(self.states.remove(slot)),
            Request::Tape => records = mem::take(&mut self.records),
            _ => {}
        }
        let status = Status {
            synced: self.synced,
            mode: self.mode,
            ..status(self.updates)
        };
        Ok(match request {
            Request::Read { ranges } => {
                let mut record = self.record().to_vec();
                let whole = ranges.len() == RECORD.len();
                let bytes = |&(address, length): &(u32, u32)| {
                    let game = match (whole, length) {
                        (true, _) => record.drain(..length as usize).collect(),
                        (false, 19) => CODE.to_vec(),
                        (false, 2) if address == TRANSITION => vec![self.left.into(), 0],
                        _ => vec![0; length as usize],
                    };
                    let mut written = self.written.iter().rev();
                    let range = (address, game.len());
                    let last = written.find(|written| (written.0, written.1.len()) == range);
                    Some(last.map_or(game, |written| written.1.clone()))
                };
                let ranges = ranges.iter().map(bytes).collect();
                Reply::Data { status, ranges }
            }
            Request::Tape => Reply::Tape {
                first: self.updates + 1 - (records.len() / RECORD_LENGTH) as u32,
                playing: (!self.player.is_empty()).then_some(0),
                records,
            },
            _ => Reply::Done(status),
        })
    }
}

/// A window beside a game: the game, and what a frame of the window hands the recording
/// tool.
struct Window {
    game: Level,
    memory: Memory,
    states: SaveStates,
    frames: FrameControl,
}

impl Window {
    /// A window beside a game in a level, or with a level file before the first update
    /// of that level, and the window's tool, which has recording on. The game is on no
    /// recording.
    fn new(start: Option<i32>) -> (Self, Replay) {
        let model = us();
        let window = Self {
            game: level(start),
            memory: Memory::default(),
            states: SaveStates::new(&model, 0x0040_0000).unwrap(),
            frames: FrameControl::new(&model).unwrap(),
        };
        (window, tool(&model))
    }

    /// A window whose tool records a visit that has no rows yet: `follow` brings them.
    fn recording() -> (Self, Replay) {
        let (window, mut tool) = Self::new(None);
        tool.state = State::Recording;
        (window, tool)
    }

    /// A frame: the read and the tool's exchange. Returns the modes that it asked the
    /// game for.
    fn frame(&mut self, tool: &mut Replay, advanced: bool) -> Vec<Mode> {
        let (game, memory) = (&mut self.game, &mut self.memory);
        memory.read(game).unwrap();
        let exchange = tool.exchange(game, memory, &self.states, &self.frames, advanced);
        exchange.unwrap();
        mem::take(&mut game.modes)
    }

    /// The game runs up to this many updates, and a frame in advanced mode follows.
    fn play(&mut self, tool: &mut Replay, updates: u32) -> Vec<Mode> {
        self.game.run(updates);
        self.frame(tool, true)
    }

    /// A save into a slot or the restore of one, as the save states send it with the
    /// next frame's read.
    fn state(&self, slot: u8, save: bool) {
        let (ranges, heap, mark) = Default::default();
        self.memory.send(match save {
            true => Request::Save {
                slot,
                ranges,
                heap,
                mark,
            },
            false => Request::Restore { slot },
        });
    }

    /// Runs a part of the tool with what a frame hands it, after a read that has what
    /// the tool asks every read for.
    fn part<T>(&mut self, run: impl FnOnce(&mut Frame<'_>) -> T) -> T {
        let (states, frames) = (&self.states, &self.frames);
        let _ = (
            states.save_into(&self.memory, LEVEL_START),
            frames.toystory2fix(&self.memory),
        );
        self.memory.read(&mut self.game).unwrap();
        let (link, memory) = (&mut self.game, &self.memory);
        run(&mut Frame {
            link,
            memory,
            states,
            frames,
        })
    }

    /// The game enters a level: the tool holds its start, as in advanced mode, or finds
    /// it among the records. Then the game plays three updates.
    fn enter(&mut self, tool: &mut Replay, file: i32, held: bool) {
        self.game.enter(Some(file));
        if held {
            outside(tool);
            self.part(|frame| tool.enter(frame)).unwrap();
            tool.hold.let_go(tool.wanted.is_some());
        }
        let records = [start(file), record(2, 0), record(3, 0)].concat();
        self.part(|frame| tool.take(frame, &records)).unwrap();
    }

    /// What a frame brings the tool: the requests that the tools sent, each with what the
    /// game answered, whether a value is frozen, and the records of updates. No record is
    /// a level start. In each, Buzz's X is the number of its update, and the update with
    /// the number `menu` has the action Menu.
    fn follow(
        &mut self,
        tool: &mut Replay,
        sent: &[(Sent, Result<u32, &str>)],
        frozen: bool,
        updates: Range<u32>,
        menu: u32,
    ) {
        let reply = |(sent, updates): &(Sent, Result<u32, &str>)| {
            (*sent, updates.map(status).map_err(String::from))
        };
        let sent = Vec::from_iter(sent.iter().map(reply));
        let record = |number: u32| record(number, if number == menu { MENU } else { 0 });
        let (first, records) = (updates.start, Vec::from_iter(updates.flat_map(record)));
        let follow = |frame: &mut Frame<'_>| tool.follow(frame, &sent, frozen, first, &records);
        self.part(follow).unwrap();
    }

    /// Whether the game is held, the mode and the status line, as in `held, replay:
    /// Replaying: update 4 of 10, in step`.
    fn now(&self, tool: &Replay) -> String {
        let held = if self.game.mode == Mode::Hold {
            "held"
        } else {
            "runs"
        };
        let mode = match tool.input() {
            Some(Input::Keys) => "record",
            Some(Input::Rows) => "replay",
            None => "no mode",
        };
        format!("{held}, {mode}: {}", tool.line())
    }
}

/// A game in a level, or with a level file before the first update of that level.
pub fn level(start: Option<i32>) -> Level {
    Level {
        synced: true,
        mode: Mode::Run,
        start,
        left: false,
        modes: Vec::new(),
        asked: 0,
        recorder: false,
        keys: 0,
        updates: 0,
        x: 1,
        records: Vec::new(),
        player: Vec::new(),
        states: BTreeMap::new(),
        written: Vec::new(),
        refusal: "",
    }
}

/// A window in advanced mode beside a game that enters Andy's House, where the tool
/// holds the level start, and plays ten updates by the keyboard, with save state 1
/// before the fifth of them and save state 2 before the ninth.
fn visit() -> (Window, Replay) {
    let (mut window, mut tool) = Window::new(Some(1));
    for synced in [false, false, true] {
        window.game.synced = synced;
        window.frame(&mut tool, true);
    }
    // This game has no memory that a save of the tool's own could name: the save state
    // of the level start, by hand.
    let (header, rows, off) = (tool.recording.header.clone(), Vec::new(), None);
    tool.states.insert(LEVEL_START, Led { header, rows, off });
    window.game.states.insert(LEVEL_START, 1);
    for slot in [1, 2] {
        window.play(&mut tool, 4);
        window.state(slot, true);
        window.play(&mut tool, 0);
    }
    window.play(&mut tool, 2);
    (window, tool)
}

/// The rows of the tool's recording: a J for one with Jump, and a dot for any other.
fn jumps(tool: &Replay) -> String {
    let jump = |row: &Row| if row.actions == JUMP { 'J' } else { '.' };
    tool.recording.rows.iter().map(jump).collect()
}

/// The edit that switches Jump in a row.
fn jump(row: usize) -> impl FnOnce(&mut Recording) -> Result<(), String> {
    move |recording| recording.switch(row, JUMP)
}

/// The record of an update with actions: Buzz's X is the number of the update.
fn record(number: u32, actions: u16) -> [u8; RECORD_LENGTH] {
    let mut record = [0; RECORD_LENGTH];
    record[..2].copy_from_slice(&actions.to_le_bytes());
    // A frame delta of 1.
    record[16] = 1;
    record[24..28].copy_from_slice(&number.to_le_bytes());
    record
}

/// The record of the first update of the level with a level file, with the marks of a
/// level start: no level transition, and its timer at 90.
fn start(file: i32) -> [u8; RECORD_LENGTH] {
    let mut record = record(1, 0);
    record[42..44].copy_from_slice(&90_i16.to_le_bytes());
    record[73..].copy_from_slice(&file.to_le_bytes());
    record
}

/// A tool whose recording is on, connected to a game of an executable.
fn tool(model: &Model) -> Replay {
    let mut tool = Replay::default();
    tool.connect(model, &identity());
    tool.on = true;
    tool
}

/// The tool asks for a hold outside a level, as in advanced mode: one before the first
/// update of what the game enters.
fn outside(tool: &mut Replay) {
    let menus = Status {
        synced: false,
        ..status(0)
    };
    tool.hold.look(false, false, false);
    tool.hold.look(false, false, false);
    assert!(tool.hold.ask(menus, true, false) && tool.hold.for_first_update());
}

/// The numbers of the updates of rows.
fn updates(rows: &[Row]) -> Vec<i32> {
    let update = |row: &Row| row.checks.unwrap().position[0];
    rows.iter().map(update).collect()
}

#[test]
fn tools_of_every_executable() {
    for table in belt_data::symbol_tables() {
        let model = Model::new(&table.symbols);
        let tool = tool(&model);
        assert_eq!(tool.disabled, None, "{}", table.build.label);
        let length = tool.record.iter().map(|range| range.1 as usize);
        assert_eq!(length.sum::<usize>(), RECORD_LENGTH);
        // The token byte of a level, by the number of its level file, and the number of
        // the level that the level select was on last.
        let last = model.range("SaveManager::g_save0Data.tokens[15]");
        assert_eq!(last, Ok((tool.tokens + 15, 1)));
        assert_eq!(model.range("Toy2::g_levelIndex"), Ok(tool.selected));
    }
}

#[test]
fn the_rows_of_a_save_state_and_the_place_after_a_restore() {
    let (window, tool) = &mut Window::recording();
    // The level's first update is the 101st. A save whose reply has a count of 104 lies
    // before the record of update 105, with the game running.
    window.follow(tool, &[(Sent::Save(3), Ok(104))], false, 101..111, 0);
    assert_eq!(updates(tool.rows_of(3).unwrap()), [101, 102, 103, 104]);
    assert_eq!((tool.place(), tool.recording.rows.len()), (Some(10), 10));
    // A restore puts the place behind those rows. The recording keeps its rows from
    // there on until the game plays one by itself: then the rows of the updates up to
    // the count of the restore are dropped, and those after it follow.
    window.follow(tool, &[(Sent::Restore(3), Ok(112))], false, 111..116, 0);
    let rows = [101, 102, 103, 104, 113, 114, 115];
    assert_eq!(updates(&tool.recording.rows), rows);
    assert_eq!(
        (tool.place(), tool.recording.header.rerecords),
        (Some(7), 1)
    );
    // A save after that restore, in a frame without a record of a later update.
    window.follow(tool, &[(Sent::Save(4), Ok(116))], false, 116..119, 0);
    let later = [101, 102, 103, 104, 113, 114, 115, 116];
    assert_eq!(updates(tool.rows_of(4).unwrap()), later);
    // Both save states restored one after the other, in a hold: the place moves, and
    // no row is dropped before the game plays one from there.
    let sent = [(Sent::Restore(3), Ok(118)), (Sent::Restore(4), Ok(118))];
    window.follow(tool, &sent, false, 119..119, 0);
    assert_eq!((tool.place(), tool.recording.rows.len()), (Some(8), 10));
    window.follow(tool, &[], false, 119..120, 0);
    assert_eq!(updates(&tool.recording.rows), [&later[..], &[119]].concat());
    assert_eq!(
        (tool.place(), tool.recording.header.rerecords),
        (Some(9), 2)
    );
    // A restore that the game refused changes nothing.
    let stale = [(Sent::Restore(3), Err("the save state is stale"))];
    window.follow(tool, &stale, false, 120..121, 0);
    assert_eq!(tool.place(), Some(10));

    // A change of a row that led to save state 4. A restore of that state while the
    // tool records brings the rows that led to it, in the place of the changed ones, and
    // counts as a rerecord.
    tool.edit(jump(5), false).unwrap();
    let restore = |slot, updates| [(Sent::Restore(slot), Ok(updates))];
    window.follow(tool, &restore(4, 120), false, 121..121, 0);
    assert_eq!(updates(&tool.recording.rows), later);
    assert_eq!(
        (tool.place(), tool.recording.header.rerecords),
        (Some(8), 3)
    );
    // A save state of another first line, as of other lives: the game is off the
    // recording, which stays.
    tool.states.get_mut(&3).unwrap().header.lives += 1;
    window.follow(tool, &restore(3, 120), false, 121..121, 0);
    assert_eq!((tool.place(), tool.recording.rows.len()), (None, 8));
    assert_eq!(tool.unrecorded, NOT_LED);
    tool.state = State::Recording;
    // With a restore of a save state whose rows the tool does not have, the game has
    // left the recording.
    let unknown = "no recorded visit led to save state 7";
    assert_eq!(tool.rows_of(7), Err(unknown.into()));
    window.follow(tool, &restore(7, 122), false, 123..124, 0);
    assert_eq!(tool.place(), None);
}

#[test]
fn the_valid_rows_end_where_a_replay_cannot_repeat() {
    let (window, tool) = &mut Window::recording();
    // A save, then a write of the tool before the update 106, and a save after it.
    let sent = [
        (Sent::Save(1), Ok(103)),
        (Sent::Write, Ok(105)),
        (Sent::Save(2), Ok(107)),
    ];
    window.follow(tool, &sent, false, 101..111, 0);
    assert_eq!(tool.valid(), (5, Some(WROTE)));
    assert_eq!(tool.recording.rows.len(), 10);
    let told = format!("not a valid state from update 6 on: {WROTE}");
    assert_eq!(tool.rows_of(2), Err(told));
    // A restore of the save state from before it: the recording is whole again.
    window.follow(tool, &[(Sent::Restore(1), Ok(110))], false, 111..113, 0);
    assert_eq!(tool.valid(), (5, None));
    // The state after the write is not, and a restore of it brings the mark back.
    window.follow(tool, &[(Sent::Restore(2), Ok(113))], false, 114..116, 0);
    assert_eq!(tool.valid(), (5, Some(WROTE)));
    assert_eq!(tool.recording.rows.len(), 9);

    // A frozen value: the rows end with the update before the request that froze it.
    let (window, tool) = &mut Window::recording();
    window.follow(tool, &[(Sent::Other, Ok(102))], true, 101..106, 0);
    assert_eq!(tool.valid(), (2, Some("a value was frozen")));
    // The frame delta that the frame control freezes is on the tape.
    let mut memory = Memory::default();
    memory.frozen.insert(tool.record[5].0, vec![1, 0, 0, 0]);
    assert!(!tool.frozen(&memory));
    memory.frozen.insert(tool.record[14].0, vec![14, 0]);
    assert!(tool.frozen(&memory));
    // Patched code counts as a frozen value, whatever is frozen with it.
    let mut memory = Memory::default();
    memory.patch.push((0x0048_5269, vec![0xEB, 0x10]));
    assert!(tool.frozen(&memory));

    // A row with Menu, which opens the game's pause menu.
    let (window, tool) = &mut Window::recording();
    window.follow(tool, &[], false, 101..109, 104);
    let menu = "the action Menu, which opens the game's pause menu";
    assert_eq!(tool.valid(), (3, Some(menu)));
    assert_eq!(tool.recording.rows.len(), 8);

    // A replay of ten rows. The tool writes before the fourth, a save follows the
    // sixth, and the replay ends there.
    let (window, tool) = &mut Window::recording();
    window.follow(tool, &[], false, 101..111, 0);
    (tool.state, tool.place, tool.until) = (State::Replaying, 0, 10);
    let sent = [(Sent::Write, Ok(113)), (Sent::Save(5), Ok(116))];
    window.follow(tool, &sent, false, 111..117, 0);
    tool.resume();
    // The game has left what the rows give, and its save state with it. The rows of
    // the recording are still those of a visit.
    let told = format!("not a valid state from update 4 on: {WROTE}");
    assert_eq!(tool.rows_of(5), Err(told));
    assert_eq!((tool.place(), tool.valid()), (Some(6), (10, None)));
    // What the game plays from there takes the place of the rows behind it, and is
    // not valid.
    window.follow(tool, &[], false, 117..120, 0);
    assert_eq!(tool.valid(), (6, Some(WROTE)));
    let recording = &tool.recording;
    assert_eq!((recording.rows.len(), recording.header.rerecords), (9, 1));

    // A replay of rows without check values, as an edit leaves them: they get those of
    // the game up to where the tool writes, before the update 114.
    let (window, tool) = &mut Window::recording();
    window.follow(tool, &[], false, 101..111, 0);
    tool.recording.uncheck(0);
    (tool.state, tool.place, tool.until) = (State::Replaying, 0, 10);
    window.follow(tool, &[(Sent::Write, Ok(113))], false, 111..117, 0);
    let checked = |row: &&Row| row.checks.is_some();
    let checked = tool.recording.rows.iter().filter(checked).count();
    assert_eq!((tool.place, checked, tool.out), (6, 3, None));
}

/// A connection of the command line has the places of the last patch that the game
/// accepted.
#[test]
fn the_patch_of_a_connection() {
    let mut connection = Connection::new(Box::new(level(None)));
    let places = vec![(0x0048_33C3, vec![0x8B]), (0x0048_85B1, vec![0x85])];
    let patch = |places: &Vec<_>| Request::Patch {
        places: places.clone(),
    };
    connection.request(&patch(&places)).unwrap();
    assert_eq!(connection.memory.patch, places);
    connection.request(&Request::Drop { slot: 1 }).unwrap();
    assert_eq!(connection.memory.patch, places);
    connection.request(&patch(&Vec::new())).unwrap();
    assert!(connection.memory.patch.is_empty());
}

#[test]
fn records_that_the_agent_could_not_send() {
    let (window, tool) = &mut Window::recording();
    window.follow(tool, &[], false, 101..104, 0);
    window.game.refusal = "no memory for the reply";
    window.frame(tool, false);
    // The game is off the recording, which keeps its rows, and the status line says why.
    assert_eq!((tool.place(), tool.recording.rows.len()), (None, 3));
    assert!(tool.status.ends_with(NO_MEMORY), "{}", tool.status);
}

#[test]
fn a_level_start_without_the_test_of_the_frame_control() {
    let (window, tool) = &mut Window::recording();
    // The game has zeros where the frame control tests its code. Before the read that
    // has them, the hold of a level start waits. After it the tool lets go, and says
    // why the replay that waited for the level start does not begin.
    window.game.written.push((0x0044_18FF, vec![0; 19]));
    for read in [false, true] {
        if read {
            window.memory.read(&mut window.game).unwrap();
        }
        tool.go_to(0);
        outside(tool);
        let frame = &mut Frame {
            link: &mut window.game,
            memory: &window.memory,
            states: &window.states,
            frames: &window.frames,
        };
        tool.enter(frame).unwrap();
        let waits = tool.hold.for_first_update();
        assert_eq!((waits, tool.wanted.is_some()), (!read, !read));
    }
    assert!(tool.notice.starts_with(NO_FIX), "{}", tool.notice);
}

#[test]
fn what_the_tool_waits_for() {
    let status = |synced, mode| Status {
        synced,
        mode,
        ..status(0)
    };
    let (runs, held) = (status(true, Mode::Run), status(true, Mode::Hold));
    let menus = status(false, Mode::Run);
    let mut hold = Hold::default();
    // In a level the tool asks for no hold while nothing is wanted.
    hold.look(true, false, false);
    assert!(!hold.ask(runs, true, false) && !hold.asked());
    // For what is wanted it asks once, for a hold before the next update. It lets go
    // when that is done, and the game gets its mode back.
    assert!(hold.ask(runs, true, true) && hold.asked());
    assert!(!hold.for_first_update() && hold.own().is_none());
    assert!(!hold.ask(held, true, true) && hold.own() == Some(Mode::Run));
    assert_eq!(hold.let_go(true), None);
    assert_eq!(hold.let_go(false), Some(Mode::Run));
    assert!(!hold.asked());
    // A hold that something else has ended is asked for again.
    assert!(hold.ask(runs, true, true) && hold.ask(runs, true, true));
    // The action `hold` during it: the game stays held when the tool lets go, and the
    // hold is the user's.
    assert!(hold.keep() && !hold.keep());
    assert!(!hold.ask(held, true, true) && hold.own().is_none());
    assert_eq!(hold.let_go(false), Some(Mode::Hold));
    // In a hold that the tool finds it asks for none. The game stays held, unless the
    // work gives it a mode.
    assert!(!hold.ask(held, true, true) && !hold.asked());
    assert_eq!(hold.let_go(false), None);
    hold.then(Some(Mode::Run));
    assert_eq!(hold.onward(), Some(Mode::Run));
    assert_eq!(hold.let_go(false), Some(Mode::Run));
    // A hold of the tool's own is the user's where the work leaves the game held.
    assert!(hold.ask(runs, true, true));
    hold.then(None);
    assert!(!hold.asked());
    assert_eq!(hold.let_go(false), None);

    // What is wanted needs the start of its level: the tool lets go with the frame, and
    // asks for no hold in the level. Another thing that is wanted gets its hold.
    assert!(hold.ask(runs, false, true));
    hold.wait_for_level_start();
    assert_eq!(hold.let_go(true), Some(Mode::Run));
    assert!(hold.for_level_start() && !hold.ask(runs, false, true));
    hold.wait_no_more();
    assert!(!hold.for_level_start() && hold.ask(runs, false, true));
    assert_eq!(hold.let_go(false), Some(Mode::Run));
    // The record of the first update of a visit whose start the tool has seen.
    hold.at_start(true);
    assert!(hold.first_record() && !hold.first_record());

    // A connection that finds the game in its pause menu counts the frames outside a
    // level from the end of that menu.
    let mut hold = Hold::default();
    hold.look(false, false, true);
    hold.look(false, false, false);
    assert!(!hold.ask(menus, true, false));
    hold.look(false, false, false);
    assert!(hold.ask(menus, true, false));
}

#[test]
fn the_hold_of_a_level_start() {
    let (window, tool) = &mut Window::new(None);
    // A connection that has had no update asks for nothing in its one frame without
    // an update that the end of the game's pause menu can give.
    for synced in [false, true] {
        window.game.synced = synced;
        assert_eq!(window.frame(tool, true), []);
    }
    // In a level the tool asks for nothing, also during an update that takes longer
    // than the agent waits for one.
    for synced in [false, false, false, true] {
        window.game.synced = synced;
        assert_eq!(window.frame(tool, true), []);
    }
    // Outside a level, in advanced mode: a hold of the tool's own, from the second
    // frame on, in which the tool is busy. Simple mode has none.
    let outside = |window: &mut Window, tool: &mut Replay| {
        window.game.leave();
        let asked = [true, true, true].map(|advanced| window.frame(tool, advanced));
        assert_eq!(asked, [vec![], vec![Mode::Hold], vec![]]);
        assert_eq!((tool.goes_on(), tool.busy()), (Some(Mode::Run), true));
    };
    outside(window, tool);
    assert_eq!(window.frame(tool, false), [Mode::Run]);
    assert_eq!(window.frame(tool, false), []);
    assert_eq!((tool.goes_on(), tool.busy()), (None, false));
    assert_eq!(window.frame(tool, true), [Mode::Hold]);
    // Before the first update of an attract demo the tool lets go, and waits on for a
    // level start. The demo is a level that is played.
    window.game.enter(None);
    assert_eq!(window.frame(tool, true), [Mode::Run]);
    let leave = "Not recording yet: leave the level and enter it again";
    assert_eq!(tool.line(), leave);
    // Before that of a level it begins the recording of the visit and lets go.
    outside(window, tool);
    window.game.enter(Some(1));
    assert_eq!(window.frame(tool, true), [Mode::Run]);
    assert_eq!(tool.line(), "Recording Andy's House: update 0");
    // The hold that this frame's read had was the tool's, and the next has none.
    assert_eq!(tool.goes_on(), Some(Mode::Run));
    assert_eq!(window.frame(tool, true), []);
    assert_eq!(tool.goes_on(), None);
    // The action `hold` during the wait: the game stays held at the level start, and
    // the hold is the user's.
    outside(window, tool);
    assert!(tool.hold() && !tool.hold());
    assert_eq!(window.frame(tool, true), []);
    assert_eq!(tool.goes_on(), None);
    window.game.enter(Some(2));
    assert_eq!(window.frame(tool, true), [Mode::Hold]);
    assert_eq!(tool.line(), "Recording Andy's Neighborhood: update 0");
}

#[test]
fn recording_is_off_until_it_is_turned_on() {
    // The game leaves its level and enters it again, with three frames of the window
    // outside it. Returns the modes that the frames asked for.
    let enter_again = |window: &mut Window, tool: &mut Replay| {
        window.game.leave();
        let outside = [0; 3].map(|_| window.frame(tool, true));
        window.game.enter(Some(1));
        [outside.concat(), window.frame(tool, true)].concat()
    };
    let off = "Recording is off";
    let leave = "Not recording yet: leave the level and enter it again";
    let visit = "Andy's House, 4 updates, about 0 MiB to replay";
    let (window, tool) = &mut Window::new(Some(1));
    tool.turn_off();
    // A window whose recording is off, beside a level that is entered and played: the
    // tool asks the game for nothing, so no recorder runs and no level start is held.
    assert_eq!(enter_again(window, tool), []);
    assert_eq!(window.play(tool, 5), []);
    assert_eq!((window.game.asked, window.game.recorder), (0, false));
    assert_eq!((tool.line().as_str(), tool.warns()), (off, false));
    // No action of the tool applies, and a double click on a row moves nothing.
    let refused = [
        (tool.replay(), "Replay from start"),
        (tool.record(), "Record or replay"),
        (tool.go_to_end(), "Go to end"),
        (tool.step_back(), "Step back"),
        (tool.new_recording(), "New"),
    ];
    for (refused, label) in refused {
        assert_eq!(refused, Err(format!("{label}: recording is off")));
    }
    tool.go_to(3);
    assert!(tool.wanted.is_none());

    // Turned on in the level: the recorder runs, the visit that is under way is not
    // recorded, and the line says what to do.
    tool.turn_on(true);
    assert_eq!((tool.line().as_str(), tool.warns()), (leave, true));
    assert_eq!(window.play(tool, 5), []);
    assert!(window.game.recorder && tool.recording.rows.is_empty());
    assert_eq!(window.now(tool), format!("runs, no mode: {leave}"));
    // `New` begins nothing there, without a save state of the level start: the level is
    // to be left, which the line says also while the held game plays no update.
    window.game.mode = Mode::Hold;
    window.frame(tool, true);
    tool.new_recording().unwrap();
    assert_eq!(window.frame(tool, true), []);
    assert_eq!((tool.line().as_str(), tool.headline()), (leave, leave));
    // The level is left and entered again: the tool holds its start, as in advanced mode,
    // and records the visit from its first update.
    assert_eq!(enter_again(window, tool), [Mode::Hold, Mode::Run]);
    window.play(tool, 4);
    let recording = "runs, record: Recording Andy's House: update 4";
    assert_eq!(
        (window.now(tool).as_str(), tool.warns()),
        (recording, false)
    );

    // Turned off in that visit: the recorder ends, the game runs on, and the rows stay.
    tool.turn_off();
    assert_eq!(window.play(tool, 3), []);
    assert_eq!((window.game.recorder, tool.headline()), (false, ""));
    assert_eq!(window.now(tool), format!("runs, no mode: {off}. {visit}"));
    let asked = window.game.asked;
    window.play(tool, 3);
    assert_eq!((window.game.asked, tool.recording.rows.len()), (asked, 4));
    // On again in the same visit: it is not recorded, and the rows stay until a level
    // start.
    tool.turn_on(true);
    window.play(tool, 3);
    assert_eq!(window.now(tool), format!("runs, no mode: {leave}. {visit}"));
    enter_again(window, tool);
    assert_eq!(tool.line(), "Recording Andy's House: update 0");
    assert_eq!(tool.before().map(|(_, before)| before.rows.len()), Some(4));

    // Turned on outside a level: the line says so, and the level that is entered is
    // recorded.
    let (window, tool) = &mut Window::new(Some(1));
    tool.turn_off();
    tool.turn_on(false);
    let enter = "Not recording yet: enter a level";
    assert_eq!((tool.line().as_str(), tool.warns()), (enter, true));
    assert_eq!(enter_again(window, tool), [Mode::Hold, Mode::Run]);
    assert_eq!(tool.line(), "Recording Andy's House: update 0");
    // A recording that is opened turns recording on. The game is not on it.
    let (mut tool, opened) = (Replay::default(), tool.recording.clone());
    tool.open(opened, "walk1".into());
    assert!(tool.on && tool.input().is_none());
}

#[test]
fn what_ends_when_recording_goes_off() {
    // During a replay: the player ends with the recorder, the tool frees the save state
    // of the level start, and the game runs on with the keyboard.
    let (window, tool) = &mut visit();
    tool.replay().unwrap();
    window.play(tool, 0);
    window.play(tool, 3);
    assert!(!window.game.player.is_empty() && window.game.states.contains_key(&LEVEL_START));
    tool.turn_off();
    assert_eq!(window.play(tool, 3), []);
    assert!(window.game.player.is_empty() && !window.game.recorder);
    assert_eq!(Vec::from_iter(window.game.states.keys()), [&1, &2]);
    let stays = "Recording is off. Andy's House, 10 updates, about 0 MiB to replay";
    assert_eq!(window.now(tool), format!("runs, no mode: {stays}"));
    // A save state of before is none that a recorded visit led to.
    tool.turn_on(true);
    let unknown = "no recorded visit led to save state 1";
    assert_eq!(tool.rows_of(1), Err(unknown.into()));

    // During a hold of the tool's own, as outside a level in advanced mode: the game
    // gets its mode back.
    let (window, tool) = &mut Window::new(None);
    window.game.leave();
    let asked = [0; 2].map(|_| window.frame(tool, true));
    assert_eq!(asked, [vec![], vec![Mode::Hold]]);
    tool.turn_off();
    assert_eq!(window.frame(tool, true), [Mode::Run]);
    assert_eq!((tool.goes_on(), tool.hold()), (None, false));
    // A hold that the user asked for stays.
    window.game.mode = Mode::Hold;
    assert_eq!(window.frame(tool, true), []);
}

#[test]
fn a_level_start_beside_a_recording() {
    let before = |tool: &Replay| {
        let (name, before) = tool.before()?;
        Some((name.to_owned(), before.header.level_file, before.rows.len()))
    };
    // The tool holds the level start, as in advanced mode, or finds it among the
    // records, as in simple mode.
    for held in [true, false] {
        let (window, tool) = &mut Window::new(None);
        // Beside no recording: the visit is recorded.
        window.enter(tool, 1, held);
        assert_eq!(tool.line(), "Recording Andy's House: update 3");
        assert_eq!(before(tool), None);
        // Beside a recording without a name: the visit takes its place, and the tool
        // keeps the one that it closed.
        window.enter(tool, 2, held);
        assert_eq!(tool.line(), "Recording Andy's Neighborhood: update 3");
        assert_eq!(before(tool), Some((String::new(), 1, 3)));
        // Beside a recording with a name and rows: it stays, and the visit is not
        // recorded.
        tool.name = "walk1".into();
        window.enter(tool, 1, held);
        let open = "Not recording. walk1: Andy's Neighborhood, 3 updates, about 0 MiB to replay";
        let unrecorded = "This visit is not recorded: walk1 is open";
        assert_eq!(tool.line(), format!("{open}. {unrecorded}"));
        assert_eq!(before(tool), Some((String::new(), 1, 3)));

        // The recording before is the window's again, and the one that it closed is
        // the one before.
        tool.reopen();
        let (name, recording) = (&tool.name, &tool.recording);
        assert_eq!((name.as_str(), recording.rows.len()), ("", 3));
        assert_eq!(before(tool), Some(("walk1".into(), 2, 3)));
        // `New` closes the recording. Without the save state of the level start, the
        // next level that is entered is recorded.
        tool.new_recording().unwrap();
        let wait = "Not recording yet: enter a level";
        assert_eq!((tool.line().as_str(), tool.wanted.is_none()), (wait, true));
        assert_eq!(before(tool), Some((String::new(), 1, 3)));
        // A name that is typed before any row: the visit is recorded under it, and the
        // recording then stays as one with a name does.
        tool.name = "walk2".into();
        assert_eq!(tool.line(), wait);
        window.enter(tool, 1, held);
        assert_eq!(tool.line(), "Recording Andy's House: update 3");
        assert_eq!(
            (tool.name.as_str(), before(tool)),
            ("walk2", Some((String::new(), 1, 3)))
        );
        window.enter(tool, 2, held);
        let open = "Not recording. walk2: Andy's House, 3 updates, about 0 MiB to replay";
        let unrecorded = "This visit is not recorded: walk2 is open";
        assert_eq!(tool.line(), format!("{open}. {unrecorded}"));
        tool.new_recording().unwrap();
        assert_eq!(before(tool), Some(("walk2".into(), 1, 3)));
        // With it, the game goes back to the level start and is held there, and the
        // record of the first update begins no visit.
        window.enter(tool, 2, held);
        let (header, rows, off) = (tool.recording.header.clone(), Vec::new(), None);
        tool.states.insert(LEVEL_START, Led { header, rows, off });
        tool.new_recording().unwrap();
        window.part(|frame| tool.act(frame)).unwrap();
        assert_eq!(tool.line(), "Recording Andy's Neighborhood: update 0");
        assert_eq!(before(tool), Some((String::new(), 2, 3)));
        window.part(|frame| tool.take(frame, &start(2))).unwrap();
        assert_eq!(tool.line(), "Recording Andy's Neighborhood: update 1");
        assert!(tool.states.contains_key(&LEVEL_START));
    }
}

#[test]
fn a_wait_ends_at_the_next_level_start() {
    // A replay of a recording of Andy's House, which waits for a level start.
    let waiting = |name: &str| {
        let (mut window, mut tool) = Window::new(None);
        window.enter(&mut tool, 1, true);
        window.part(|frame| tool.leave(frame)).unwrap();
        tool.name = name.into();
        tool.replay().unwrap();
        assert_eq!(tool.line(), "Enter Andy's House to replay");
        (window, tool)
    };
    // At the start of another level the wait is over. The visit is recorded in the
    // place of a recording without a name, and one with a name stays.
    let (window, tool) = &mut waiting("");
    window.enter(tool, 2, true);
    assert_eq!(tool.line(), "Recording Andy's Neighborhood: update 3");
    let (window, tool) = &mut waiting("walk1");
    window.enter(tool, 2, true);
    let open = "Not recording. walk1: Andy's House, 3 updates, about 0 MiB to replay";
    let unrecorded = "This visit is not recorded: walk1 is open";
    assert_eq!(tool.line(), format!("{open}. {unrecorded}"));
    // A later entry of its level starts no replay.
    window.enter(tool, 1, true);
    assert_eq!(tool.line(), format!("{open}. {unrecorded}"));
    // At the start of its level the replay begins, in the frame that finds the game
    // held there, and the game runs. The tool asks for that hold in simple mode too.
    let (window, tool) = &mut waiting("walk1");
    window.game.synced = false;
    assert_eq!(window.frame(tool, false), [Mode::Hold]);
    window.game.enter(Some(1));
    assert_eq!(window.frame(tool, false), [Mode::Run]);
    assert_eq!(tool.line(), "Replaying: update 0 of 3, in step");
    // A move that waits runs to its row there, and no rows are for the agent twice.
    let (window, tool) = &mut waiting("walk1");
    tool.go_to(2);
    window.game.synced = false;
    assert_eq!(window.frame(tool, false), [Mode::Hold]);
    window.game.enter(Some(1));
    assert_eq!(window.frame(tool, false), [Mode::Run]);
    assert_eq!(tool.line(), "Moving: update 0 of 2, in step");
    // A replay that is asked for while the game is held before the first update of its
    // level, as by a hold that a user asked for in the menus, begins there.
    let (window, tool) = &mut waiting("walk1");
    window.game.mode = Mode::Hold;
    assert_eq!(window.frame(tool, false), []);
    assert_eq!(tool.line(), "Enter Andy's House to replay");
    assert_eq!(window.frame(tool, false), [Mode::Run]);
    assert_eq!(tool.line(), "Replaying: update 0 of 3, in step");
}

#[test]
fn a_wait_gives_the_game_what_the_load_of_its_level_reads() {
    // A recording of Andy's House that was made with two powerups, a token of the level
    // and the active camera.
    let recorded = || {
        let (mut window, mut tool) = Window::new(None);
        window.enter(&mut tool, 1, true);
        window.part(|frame| tool.leave(frame)).unwrap();
        tool.name = "walk1".into();
        let header = &mut tool.recording.header;
        (header.unlocks, header.level_tokens, header.options) = (3, 0x02, 0x40);
        (window, tool)
    };
    let (window, tool) = &mut recorded();
    let (unlocks, tokens, copy) = (tool.record[15].0, tool.tokens + 1, tool.record[16].0);
    let (file, selected) = (tool.record[19].0, tool.selected.0);
    let both = [(unlocks, vec![3, 0]), (tokens, vec![0x02])];
    let all = [both.to_vec(), vec![(copy, vec![0x02, 0, 0, 0])]].concat();
    // A game with five powerups and four other tokens, in a level whose start the tool has
    // not saved: the replay waits for a level start, and the game keeps what it has.
    let held = [(unlocks, vec![0x1F, 0]), (tokens, vec![0x9D])];
    window.game.written = held.to_vec();
    window.play(tool, 5);
    tool.replay().unwrap();
    assert_eq!(window.play(tool, 0), [Mode::Hold, Mode::Run]);
    window.play(tool, 3);
    assert!(tool.waits_for_a_level_start());
    assert_eq!(window.game.written, held);
    // On the results screen it gets the unlocks and the token byte of the recording, once.
    // The level select was on this level last, so the copy that the game keeps of that
    // byte gets the same.
    window.game.leave();
    for _ in 0..3 {
        window.frame(tool, true);
        assert_eq!(window.game.written[2..], all);
    }
    // At the level start the tool finds the game as the recording has it, and writes the
    // control scheme and the camera mode.
    window.game.enter(Some(1));
    assert_eq!(window.frame(tool, true), [Mode::Run]);
    assert_eq!(tool.line(), "Replaying: update 0 of 3, in step");
    let options = (tool.record[17].0, vec![0x40]);
    assert!(window.game.written.contains(&options));

    // What a game that holds this gets: nothing while no replay and no move waits.
    let gets = |window: &mut Window, tool: &Replay, held: &[(u32, Vec<u8>)]| {
        window.game.written = held.to_vec();
        window.part(|frame| tool.prepare(frame)).unwrap();
        window.game.written.split_off(held.len())
    };
    let (window, tool) = &mut recorded();
    assert_eq!(gets(window, tool, &[]), []);
    tool.go_to(0);
    assert_eq!(gets(window, tool, &[]), all);
    // Where the level select was on another level last, the copy stays.
    assert_eq!(gets(window, tool, &[(selected, vec![1, 0])]), both);
    // A byte with the token of the recording stays, whatever its other bits. One with
    // other tokens becomes the recording's, or `cleared` alone where that is 0.
    assert_eq!(gets(window, tool, &[(tokens, vec![0x82])]), both[..1]);
    tool.recording.header.level_tokens = 0;
    let cleared = [
        both[0].clone(),
        (tokens, vec![0x80]),
        (copy, vec![0x80, 0, 0, 0]),
    ];
    assert_eq!(gets(window, tool, &[(tokens, vec![0x1F])]), cleared);
    tool.recording.header.level_tokens = 0x02;
    // With the file of a level the game plays that level, loads it or shows a movie, and
    // keeps what it has. In its level select and on the screen of a passed act it has
    // another number.
    for (number, written) in [
        (1, vec![]),
        (15, vec![]),
        (16, all.clone()),
        (35, all.clone()),
    ] {
        let held = [(file, vec![number, 0, 0, 0])];
        assert_eq!(gets(window, tool, &held), written);
    }
    // The game has a token byte for each of the level files 1 to 15. Bombs Away, the
    // third level of the level select, has the file 6.
    let byte = |file: u32| vec![(unlocks, vec![3, 0]), (tool.tokens + file, vec![0x02])];
    let bombs_away = [byte(6), vec![(copy, vec![0x02, 0, 0, 0])]].concat();
    for (level_file, written) in [(0, vec![]), (16, vec![]), (15, byte(15)), (6, bombs_away)] {
        tool.recording.header.level_file = level_file;
        assert_eq!(gets(window, tool, &[(selected, vec![2, 0])]), written);
    }
    // A game of another executable keeps what it has.
    tool.recording.header.executable = "uk".into();
    assert_eq!(gets(window, tool, &[]), []);

    // The first frame of a connection has not read whether ToyStory2Fix is loaded. The
    // game keeps what it has until the tool knows, and beside a recording that was made
    // with ToyStory2Fix it does so after that.
    for (toystory2fix, written) in [(false, all), (true, vec![])] {
        let (window, tool) = &mut (Window::new(None).0, recorded().1);
        (window.game.synced, tool.recording.header.toystory2fix) = (false, toystory2fix);
        tool.go_to(0);
        window.frame(tool, false);
        assert_eq!(window.game.written, []);
        window.frame(tool, false);
        assert_eq!(window.game.written, written);
    }

    // A replay that begins at the save state of a level start gets no such write: the
    // game goes back to that start, and the replay is refused.
    let (window, tool) = &mut visit();
    let mut recording = tool.recording().clone();
    recording.header.unlocks = 3;
    tool.open(recording, "walk1".into());
    tool.replay().unwrap();
    window.play(tool, 0);
    let refused = "runs, no mode: The recording and the game differ in the unlocks";
    assert_eq!((window.now(tool).as_str(), window.game.x), (refused, 1));
    assert_eq!(window.game.written, []);
}

#[test]
fn whether_a_recording_has_changes() {
    let (window, tool) = &mut Window::new(None);
    window.enter(tool, 1, false);
    let recording = tool.recording.clone();
    // The rows of a visit are in no file. A recording has no changes as it was opened.
    assert!(tool.unsaved());
    tool.open(recording, "walk1".into());
    assert!(!tool.unsaved());
    // A click on an action is a change, and the click that undoes it leaves none: the
    // input is that of the file again, without the check values that the edit dropped.
    for unsaved in [true, false] {
        tool.edit(jump(1), false).unwrap();
        assert_eq!(tool.unsaved(), unsaved);
    }
    // `Save` writes the rows that a replay can repeat: with those in the file, the
    // rows after them are no change.
    tool.marked = Some((2, WROTE.into()));
    assert!(tool.unsaved());
    let file = env::temp_dir().join(format!("utilitybelt-{}.toy2rec", process::id()));
    assert_eq!(tool.save(&file, None), Ok((2, 1)));
    fs::remove_file(file).unwrap();
    assert!(!tool.unsaved());
}

#[test]
fn what_an_edit_and_a_move_need_in_a_hold() {
    let (window, tool) = &mut Window::recording();
    window.follow(tool, &[(Sent::Save(3), Ok(104))], false, 101..111, 0);
    let act = |window: &mut Window, tool: &mut Replay, wanted| {
        tool.wanted = Some(wanted);
        window.part(|frame| tool.act(frame)).unwrap();
        (tool.place, tool.until, tool.moving)
    };
    // A replay that is held before its seventh row. An edit of a row ahead: the agent
    // gets the rows from the place on again, in a move up to the row of the move.
    (tool.state, tool.place, tool.until) = (State::Replaying, 6, 10);
    assert_eq!(act(window, tool, Wanted::Again(8)), (6, 10, false));
    (tool.until, tool.moving) = (7, true);
    assert_eq!(act(window, tool, Wanted::Again(8)), (6, 7, true));
    // An edit of a row that the game has played by then: the game goes back to it, by
    // a move from the save state before it.
    assert_eq!(act(window, tool, Wanted::Again(5)), (4, 5, true));
    // Of two edits that wait for one hold, as the frames of a drag make them, the
    // earlier row counts.
    tool.edit(jump(5), false).unwrap();
    tool.edit(jump(8), false).unwrap();
    assert!(tool.wanted == Some(Wanted::Again(5)));
    // What the game plays until the hold leaves no check values from that row on.
    tool.until = 10;
    window.follow(tool, &[], false, 105..109, 0);
    let checked = |row: &&Row| row.checks.is_some();
    let checked = tool.recording.rows.iter().filter(checked).count();
    assert_eq!((tool.place, checked), (8, 5));
    tool.wanted = None;

    // A move to a row ahead of a replay starts where the game is, also while a move
    // is under way, and goes on with what the replay has found.
    let (input, hold) = (Input::Rows, Some(true));
    let go = |row| Wanted::Go { row, input, hold };
    (tool.place, tool.unchecked) = (6, Some(5));
    assert_eq!(act(window, tool, go(9)), (6, 9, true));
    assert_eq!(act(window, tool, go(6)), (6, 10, false));
    assert_eq!(tool.unchecked, Some(5));
    // One to a row behind it starts at the save state before that row, and so does
    // one from where the game is not what its rows give.
    assert_eq!(act(window, tool, go(5)), (4, 5, true));
    assert_eq!(tool.unchecked, None);
    (tool.place, tool.off) = (6, Some((5, WROTE.into())));
    assert_eq!(act(window, tool, go(9)), (4, 9, true));

    // A restore that the game cannot run between two updates is asked for again. One
    // of a save state that the game no longer has is not.
    tool.place = 6;
    let refused = |window: &mut Window, tool: &mut Replay, refusal| {
        window.game.refusal = refusal;
        let anchored = window.part(|frame| tool.anchor(frame, 5));
        assert!(!anchored.unwrap());
        tool.rows_of(3).is_ok()
    };
    assert!(refused(window, tool, NOT_SYNCED));
    assert!(!refused(window, tool, "there is no save state in slot 3"));

    // An edit of a row that the game has played, in a visit without a save state before
    // that row: the move waits for a level start. The game is off the changed recording,
    // so the rows that it plays on take no place in it.
    let (window, tool) = &mut Window::recording();
    window.follow(tool, &[], false, 101..111, 0);
    tool.edit(jump(5), false).unwrap();
    window.part(|frame| tool.act(frame)).unwrap();
    assert!(tool.wanted == Some(go(5)) && tool.state == State::Off);
    window.follow(tool, &[], false, 111..113, 0);
    assert_eq!(
        (tool.recording.rows.len(), tool.unrecorded.as_str()),
        (10, PLAYED)
    );
    let unrecorded = format!("This visit is not recorded: {PLAYED}");
    assert_eq!(
        tool.line(),
        format!("Enter the level to go to update 6. {unrecorded}")
    );

    // The edits of a drag are one step of `Undo`, from the earliest of their rows on,
    // with the check values that the rows had. The game is not on this recording, so
    // its rows change at once.
    let (window, tool) = &mut Window::recording();
    window.follow(tool, &[], false, 101..111, 0);
    tool.state = State::Off;
    tool.edit(jump(5), false).unwrap();
    tool.edit(jump(6), true).unwrap();
    tool.edit(jump(3), true).unwrap();
    assert_eq!(jumps(tool), "...J.JJ...");
    assert!(tool.undo() && !tool.undo());
    assert_eq!(updates(&tool.recording.rows), Vec::from_iter(101..111));
    assert!(tool.redo() && !tool.redo());
    assert_eq!(jumps(tool), "...J.JJ...");
}

#[test]
fn what_changes_the_mode_and_what_a_move_keeps() {
    let (window, tool) = &mut visit();
    assert_eq!(
        window.now(tool),
        "runs, record: Recording Andy's House: update 10"
    );
    // `Replay from start`: in a hold of its own the tool restores the level start, and
    // the game runs on the rows.
    tool.replay().unwrap();
    assert_eq!(window.play(tool, 0), [Mode::Hold, Mode::Run]);
    assert_eq!(
        window.now(tool),
        "runs, replay: Replaying: update 0 of 10, in step"
    );
    assert_eq!(window.play(tool, 3), []);
    // The switch beside a game that runs: the game takes the keys from its next update
    // on, and what it plays there takes the place of the rows from the place on.
    tool.record().unwrap();
    window.game.keys = JUMP;
    assert_eq!(window.play(tool, 2), [Mode::Hold, Mode::Run]);
    let recording = "runs, record: Recording Andy's House: update 5 of 10";
    let replaces = "The next update replaces the 5 rows after it";
    assert_eq!(window.now(tool), format!("{recording}. {replaces}"));
    window.play(tool, 2);
    let recording = "runs, record: Recording Andy's House: update 7, 1 rerecord";
    assert_eq!(
        (window.now(tool).as_str(), jumps(tool).as_str()),
        (recording, ".....JJ")
    );
    // `Undo` beside the running game keeps the mode: in a hold of the tool's own the rows
    // that the rerecord replaced are back, and the game moves to the first of them, where
    // it is held in `record`, as it was there before the rerecord.
    assert!(tool.undo());
    assert_eq!(window.play(tool, 1), [Mode::Hold, Mode::Run]);
    assert_eq!(
        window.now(tool),
        "runs, record: Moving: update 4 of 5, in step"
    );
    assert_eq!(window.play(tool, 3), []);
    let recording = "held, record: Recording Andy's House: update 5 of 10, 1 rerecord";
    assert_eq!(
        (window.now(tool), jumps(tool).as_str()),
        (format!("{recording}. {replaces}"), "..........")
    );
    // `Redo`: the rows of the rerecord, with the one that the game played before the
    // tool's hold, are ahead of the place again, in `record` too.
    assert!(tool.redo());
    assert_eq!(window.play(tool, 0), []);
    let recording = "held, record: Recording Andy's House: update 5 of 8, 1 rerecord";
    let replaces = "The next update replaces the 3 rows after it";
    assert_eq!(
        (window.now(tool), jumps(tool).as_str()),
        (format!("{recording}. {replaces}"), ".....JJJ")
    );
    assert!(!tool.redo());

    // The switch in a hold changes the mode alone, both ways.
    tool.record().unwrap();
    assert_eq!(window.play(tool, 0), []);
    let replaying = "held, replay: Replaying: update 5 of 8, in step";
    assert_eq!(window.now(tool), replaying);
    tool.record().unwrap();
    assert_eq!(window.play(tool, 0), []);
    assert_eq!(window.now(tool), format!("{recording}. {replaces}"));
    // A change of a row ahead of the place, in `record`: the game is in `replay`.
    tool.edit(jump(6), false).unwrap();
    assert_eq!(window.play(tool, 0), []);
    assert_eq!(window.now(tool), replaying);
    // The last row of a replay: the game is held behind it and the mode stays `replay`,
    // with the row that the game has read for its next update. What it plays there goes
    // on behind the rows, in `record`.
    window.game.mode = Mode::Run;
    assert_eq!(window.play(tool, 9), []);
    let ended = "Replay ended at update 8 of 8, not checked from update 7 on";
    let ended = format!("held, replay: {ended}. The game records from here");
    assert_eq!(window.now(tool), ended);
    assert_eq!(tool.next().map(|row| row.actions), Some(JUMP));
    let end = "the game is at the end of the recording";
    assert_eq!(tool.go_to_end(), Err(format!("Go to end: {end}")));
    window.game.mode = Mode::Run;
    window.play(tool, 2);
    let recording = "runs, record: Recording Andy's House: update 10, 1 rerecord";
    assert_eq!((window.now(tool).as_str(), tool.next()), (recording, None));

    // A move keeps the mode. In `record` the game is held before the row of the move,
    // and the rows from there on stay until it plays one.
    tool.go_to(3);
    assert_eq!(window.play(tool, 0), [Mode::Hold, Mode::Run]);
    assert_eq!(
        window.now(tool),
        "runs, record: Moving: update 0 of 3, in step"
    );
    assert_eq!(window.play(tool, 9), []);
    let recording = "held, record: Recording Andy's House: update 3 of 10, 1 rerecord";
    let replaces = "The next update replaces the 7 rows after it";
    assert_eq!(window.now(tool), format!("{recording}. {replaces}"));
    // In `replay`, from the nearest save state before its row.
    tool.record().unwrap();
    window.play(tool, 0);
    tool.go_to(6);
    assert_eq!(window.play(tool, 0), [Mode::Run]);
    assert_eq!(
        window.now(tool),
        "runs, replay: Moving: update 4 of 6, in step"
    );
    // The switch during a move changes the mode in which the move ends, both ways.
    tool.record().unwrap();
    assert_eq!(
        window.now(tool),
        "runs, record: Moving: update 4 of 6, in step"
    );
    tool.record().unwrap();
    assert_eq!(window.play(tool, 9), []);
    assert_eq!(
        window.now(tool),
        "held, replay: Replaying: update 6 of 10, in step"
    );
    // A restore during a move ends the move at the save state, in the mode of the move
    // and with the game held, as the move would have left it at its row.
    let record = "held, record: Recording Andy's House: update 4 of 10, 1 rerecord";
    let replaces = "The next update replaces the 6 rows after it";
    for (keys, there) in [
        (
            false,
            "held, replay: Replaying: update 4 of 10, in step".to_owned(),
        ),
        (true, format!("{record}. {replaces}")),
    ] {
        if keys {
            tool.record().unwrap();
            window.play(tool, 0);
        }
        tool.go_to(3);
        window.play(tool, 0);
        window.play(tool, 1);
        assert_eq!(tool.line(), "Moving: update 1 of 3, in step");
        window.state(1, false);
        window.play(tool, 0);
        window.play(tool, 0);
        assert_eq!(window.now(tool), there);
        assert_eq!(window.play(tool, 3), []);
        assert_eq!(window.now(tool), there);
    }
    tool.record().unwrap();
    window.play(tool, 0);
    tool.go_to(6);
    window.play(tool, 0);
    window.play(tool, 9);
    // A move in `record` that goes out of step ends in `replay`, whose line says so.
    tool.record().unwrap();
    window.play(tool, 0);
    tool.recording.rows[5].checks.as_mut().unwrap().position[0] += 1;
    tool.go_to(7);
    window.play(tool, 0);
    window.play(tool, 9);
    let replaying = "held, replay: Replaying: update 7 of 10";
    let out = "out of step since update 6: Buzz's position";
    assert_eq!(window.now(tool), format!("{replaying}, {out}"));
    assert_eq!(tool.out_of_step(), Some(5));
    // What a replay found is of the state that it left the game in. A restore while the
    // tool records ends it,
    tool.record().unwrap();
    window.play(tool, 0);
    window.state(1, false);
    window.play(tool, 0);
    tool.record().unwrap();
    window.play(tool, 0);
    assert_eq!(
        window.now(tool),
        "held, replay: Replaying: update 4 of 10, in step"
    );
    // and so does a row that the game plays by itself.
    window.game.mode = Mode::Run;
    window.play(tool, 9);
    let ended = format!("held, replay: Replay ended at update 10 of 10, {out}");
    assert_eq!(
        window.now(tool),
        format!("{ended}. The game records from here")
    );
    window.game.mode = Mode::Run;
    window.play(tool, 1);
    window.game.mode = Mode::Hold;
    let insert = |recording: &mut Recording| {
        recording.insert(11);
        Ok(())
    };
    tool.edit(insert, false).unwrap();
    window.play(tool, 0);
    assert_eq!(
        window.now(tool),
        "held, replay: Replaying: update 11 of 12, in step"
    );
}

#[test]
fn the_end_of_a_replay() {
    let (window, tool) = &mut visit();
    // A replay to its last row, where the game is held.
    let end = |window: &mut Window, tool: &mut Replay| {
        window.game.mode = Mode::Run;
        window.play(tool, 20);
        window.now(tool)
    };
    let records = "The game records from here";
    let ended = format!("held, replay: Replay ended at update 10 of 10, in step. {records}");
    tool.replay().unwrap();
    window.play(tool, 0);
    assert_eq!(end(window, tool), ended);
    // The mode stays `replay` there. A move keeps it: no row is replaced, and the game
    // replays on from the row of the move.
    tool.go_to(6);
    window.play(tool, 0);
    window.play(tool, 9);
    let replaying = "held, replay: Replaying: update 6 of 10, in step";
    assert_eq!(
        (window.now(tool).as_str(), tool.replaced()),
        (replaying, None)
    );
    assert_eq!(end(window, tool), ended);
    // The restore of a save state keeps it too.
    window.state(1, false);
    window.play(tool, 0);
    window.play(tool, 0);
    let replaying = "held, replay: Replaying: update 4 of 10, in step";
    assert_eq!(
        (window.now(tool).as_str(), tool.replaced()),
        (replaying, None)
    );
    assert_eq!(end(window, tool), ended);
    // The switch there has `record`, in which it applies no more.
    tool.record().unwrap();
    let recording = "held, record: Recording Andy's House: update 10";
    assert_eq!(window.now(tool), recording);
    let refused = "Record or replay: the game is at the end of the recording";
    assert_eq!(tool.record(), Err(refused.into()));
    // A move in `record` keeps `record`, also one to the end.
    tool.go_to(6);
    window.play(tool, 0);
    window.play(tool, 9);
    let replaces = "The next update replaces the 4 rows after it";
    let at = "held, record: Recording Andy's House: update 6 of 10";
    assert_eq!(window.now(tool), format!("{at}. {replaces}"));
    tool.go_to_end().unwrap();
    window.play(tool, 0);
    window.play(tool, 9);
    assert_eq!(window.now(tool), recording);

    // In `replay` at the end, an update takes the keys and is recorded behind the last
    // row: the game is in `record` from then on.
    tool.go_to(6);
    window.play(tool, 0);
    window.play(tool, 9);
    tool.record().unwrap();
    window.play(tool, 0);
    assert_eq!(end(window, tool), ended);
    (window.game.mode, window.game.keys) = (Mode::Run, JUMP);
    window.play(tool, 2);
    let recording = "runs, record: Recording Andy's House: update 12";
    assert_eq!(
        (window.now(tool).as_str(), jumps(tool).as_str()),
        (recording, "..........JJ")
    );
    // `Undo` takes those rows back and holds the game at the end again, in `replay`.
    // `Redo` has them again.
    assert!(tool.undo());
    assert_eq!(window.play(tool, 1), [Mode::Hold, Mode::Run]);
    window.play(tool, 20);
    assert_eq!(
        (window.now(tool).as_str(), jumps(tool).as_str()),
        (ended.as_str(), "..........")
    );
    assert!(tool.redo());
    window.play(tool, 0);
    let replaying = "held, replay: Replaying: update 10 of 13, in step";
    assert_eq!(
        (window.now(tool).as_str(), jumps(tool).as_str()),
        (replaying, "..........JJJ")
    );
    // A second try from there is a step again.
    assert!(tool.undo());
    window.play(tool, 0);
    assert_eq!(window.now(tool), ended);
    window.game.mode = Mode::Run;
    window.play(tool, 1);
    window.game.mode = Mode::Hold;
    let recording = "held, record: Recording Andy's House: update 11";
    assert_eq!(window.now(tool), recording);
    assert!(tool.undo());
    window.play(tool, 0);
    assert_eq!(end(window, tool), ended);
    // `Undo` of what the game recorded there keeps `record` where the game is before
    // the end of that replay.
    window.game.mode = Mode::Run;
    window.play(tool, 1);
    tool.go_to(6);
    window.play(tool, 0);
    window.play(tool, 9);
    let at = "held, record: Recording Andy's House: update 6 of 11";
    let more = "The next update replaces the 5 rows after it";
    assert_eq!(window.now(tool), format!("{at}. {more}"));
    assert!(tool.undo());
    window.play(tool, 0);
    let at = "held, record: Recording Andy's House: update 6 of 10";
    assert_eq!(window.now(tool), format!("{at}. {replaces}"));
    tool.record().unwrap();
    window.play(tool, 0);

    // A replay ends before a marked row, with rows behind it: the update that takes
    // over replaces them, as a rerecord, and the line says so before.
    tool.marked = Some((6, WROTE.into()));
    tool.replay().unwrap();
    window.play(tool, 0);
    let ended = "held, replay: Replay ended at update 6 of 6, in step";
    let marked = "A replay ends before update 7: the tool wrote a value of the game";
    let ended = format!("{ended}. {replaces}. {marked}");
    assert_eq!(
        (end(window, tool), tool.replaced()),
        (ended.clone(), Some(6))
    );
    window.game.mode = Mode::Run;
    window.play(tool, 1);
    let recording = "runs, record: Recording Andy's House: update 7, 1 rerecord";
    assert_eq!(
        (window.now(tool).as_str(), jumps(tool).as_str()),
        (recording, "......J")
    );
    assert!(tool.undo());
    window.play(tool, 0);
    assert_eq!(
        (end(window, tool), jumps(tool).as_str()),
        (ended, "..........")
    );

    // A replay that runs, and an edit that takes the rows ahead of it away: the game is
    // held where the replay has no row left.
    tool.replay().unwrap();
    window.play(tool, 0);
    window.play(tool, 3);
    let rest = |recording: &mut Recording| {
        recording.delete(3..recording.rows.len());
        Ok(())
    };
    tool.edit(rest, false).unwrap();
    assert_eq!(window.play(tool, 0), [Mode::Hold]);
    assert_eq!(window.play(tool, 0), []);
    let ended = "held, replay: Replay ended at update 3 of 3, in step";
    assert_eq!(window.now(tool), format!("{ended}. {records}"));
}

#[test]
fn undo_and_redo_keep_the_mode() {
    let (window, tool) = &mut visit();
    // An update of the game by the keyboard, in a hold before it and after it.
    let step = |window: &mut Window, tool: &mut Replay| {
        window.game.mode = Mode::Run;
        window.play(tool, 1);
        window.game.mode = Mode::Hold;
    };
    // The loop of recording again: a restore, a step, and `Undo` of it. The game is held
    // before the first row that came back, in `record`, as the restore left it.
    window.game.mode = Mode::Hold;
    window.state(1, false);
    window.play(tool, 0);
    let replaces = "The next update replaces the 6 rows after it";
    let restored = "held, record: Recording Andy's House: update 4 of 10";
    assert_eq!(window.now(tool), format!("{restored}. {replaces}"));
    window.game.keys = JUMP;
    step(window, tool);
    let recording = "held, record: Recording Andy's House: update 5, 1 rerecord";
    assert_eq!(window.now(tool), recording);
    assert!(tool.undo());
    window.play(tool, 0);
    let again = "held, record: Recording Andy's House: update 4 of 10, 1 rerecord";
    assert_eq!(
        (window.now(tool), jumps(tool).as_str(), tool.replaced()),
        (format!("{again}. {replaces}"), "..........", Some(4))
    );
    // So the next step records again, with no switch before it.
    step(window, tool);
    let recording = "held, record: Recording Andy's House: update 5, 2 rerecords";
    assert_eq!(
        (window.now(tool).as_str(), jumps(tool).as_str()),
        (recording, "....J")
    );
    // `Undo` and `Redo` of rows ahead of the place change those rows, and the game stays
    // where it is, in `record`.
    assert!(tool.undo());
    window.play(tool, 0);
    let again = "held, record: Recording Andy's House: update 4 of 10, 2 rerecords";
    assert_eq!(window.now(tool), format!("{again}. {replaces}"));
    assert!(tool.redo());
    window.play(tool, 0);
    let redone = "held, record: Recording Andy's House: update 4 of 5, 2 rerecords";
    let row = "The next update replaces the row after it";
    assert_eq!(
        (window.now(tool), jumps(tool).as_str()),
        (format!("{redone}. {row}"), "....J")
    );

    // In `replay` they keep `replay`: the rows ahead of the place are the agent's.
    tool.record().unwrap();
    window.play(tool, 0);
    let replaying = "held, replay: Replaying: update 4 of 5, in step";
    assert_eq!(window.now(tool), replaying);
    assert!(tool.undo());
    window.play(tool, 0);
    let replaying = "held, replay: Replaying: update 4 of 10, in step";
    assert_eq!(
        (window.now(tool).as_str(), jumps(tool).as_str()),
        (replaying, "..........")
    );
    // And the game goes back to a changed row that it has played.
    window.game.mode = Mode::Run;
    window.play(tool, 3);
    assert!(tool.redo());
    assert_eq!(window.play(tool, 1), [Mode::Hold]);
    let replaying = "held, replay: Replaying: update 4 of 5, in step";
    assert_eq!(
        (window.now(tool).as_str(), jumps(tool).as_str()),
        (replaying, "....J")
    );

    // A change of a row in `record` leaves the game in `replay`, and `Undo` of it keeps
    // that mode.
    tool.record().unwrap();
    window.play(tool, 0);
    tool.edit(jump(4), false).unwrap();
    window.play(tool, 0);
    assert_eq!(
        (window.now(tool).as_str(), jumps(tool).as_str()),
        (replaying, "....."),
    );
    assert!(tool.undo());
    window.play(tool, 0);
    assert_eq!(
        (window.now(tool).as_str(), jumps(tool).as_str()),
        (replaying, "....J"),
    );
}

#[test]
fn a_step_back_and_the_stop_of_a_long_move() {
    let (window, tool) = &mut visit();
    // A step back is a move to the row before the place, from the nearest save state
    // before that row, in the mode that the game has. The tool is busy until the game is
    // held there.
    tool.step_back().unwrap();
    assert_eq!(window.play(tool, 0), [Mode::Hold, Mode::Run]);
    assert_eq!(
        (window.now(tool).as_str(), tool.busy()),
        ("runs, record: Moving: update 8 of 9, in step", true)
    );
    assert_eq!(window.play(tool, 9), []);
    let recording = "held, record: Recording Andy's House: update 9 of 10";
    let replaces = "The next update replaces the row after it";
    assert_eq!(
        (window.now(tool), tool.busy()),
        (format!("{recording}. {replaces}"), false)
    );
    // Two presses before the tool's hold, and one during the move that they ask for:
    // each counts from the row of the press before it.
    tool.step_back().unwrap();
    tool.step_back().unwrap();
    assert_eq!(window.play(tool, 0), [Mode::Run]);
    assert_eq!(
        window.now(tool),
        "runs, record: Moving: update 4 of 7, in step"
    );
    tool.step_back().unwrap();
    window.play(tool, 1);
    window.play(tool, 9);
    let recording = "held, record: Recording Andy's House: update 6 of 10";
    let replaces = "The next update replaces the 4 rows after it";
    assert_eq!(window.now(tool), format!("{recording}. {replaces}"));
    // At the level start there is no row before the place.
    tool.go_to(0);
    window.play(tool, 0);
    let start = "the game is at the level start";
    assert_eq!(tool.step_back(), Err(format!("Step back: {start}")));
    tool.state = State::Off;
    let off = "the game is not on the recording";
    assert_eq!(tool.step_back(), Err(format!("Step back: {off}")));

    // A move of more than a hundred rows stops a hundred rows before its row, where
    // the tool saves the state, and goes on.
    let (window, tool) = &mut visit();
    window.play(tool, 120);
    tool.go_to(125);
    assert_eq!(window.play(tool, 0), [Mode::Hold, Mode::Run]);
    assert_eq!(
        window.now(tool),
        "runs, record: Moving: update 8 of 125, in step"
    );
    assert_eq!(window.play(tool, 200), [Mode::Run]);
    assert_eq!(
        window.now(tool),
        "runs, record: Moving: update 25 of 125, in step"
    );
    assert_eq!(window.play(tool, 200), []);
    let recording = "held, record: Recording Andy's House: update 125 of 130";
    let replaces = "The next update replaces the 5 rows after it";
    assert_eq!(window.now(tool), format!("{recording}. {replaces}"));
    // One of a hundred rows does not stop.
    tool.go_to(108);
    assert_eq!(window.play(tool, 0), [Mode::Run]);
    assert_eq!(window.play(tool, 200), []);
    let recording = "held, record: Recording Andy's House: update 108 of 130";
    let replaces = "The next update replaces the 22 rows after it";
    assert_eq!(window.now(tool), format!("{recording}. {replaces}"));
}

#[test]
fn a_restore_while_the_tool_records() {
    let (window, tool) = &mut visit();
    // Save state 1, which the recording leads to: the game is before the fifth row, and
    // the rows from there on stay until its next update, which takes their place and
    // counts a rerecord.
    window.state(1, false);
    assert_eq!(window.play(tool, 0), []);
    let recording = "runs, record: Recording Andy's House: update 4 of 10";
    let replaces = "The next update replaces the 6 rows after it";
    assert_eq!(window.now(tool), format!("{recording}. {replaces}"));
    assert_eq!(tool.replaced(), Some(4));
    window.game.keys = JUMP;
    window.play(tool, 1);
    let recording = "runs, record: Recording Andy's House: update 5, 1 rerecord";
    assert_eq!(
        (window.now(tool).as_str(), jumps(tool).as_str()),
        (recording, "....J")
    );
    assert_eq!(tool.replaced(), None);
    assert_eq!(tool.save_states(), [(1, 4)]);

    // Save state 2 is of before the rerecord, and the recording does not lead to it:
    // the rows that led to it take the place of the recording's, as a rerecord.
    window.state(2, false);
    assert_eq!(window.play(tool, 0), []);
    let recording = "runs, record: Recording Andy's House: update 8, 2 rerecords";
    assert_eq!(
        (window.now(tool).as_str(), jumps(tool).as_str()),
        (recording, "........")
    );
    assert_eq!(tool.save_states(), [(1, 4), (2, 8)]);
    // `Undo` of that beside the running game: the rows of the rerecord are back, and the
    // game is held before the first of them that differs, in `record`. `Redo` has the
    // rows of the save state again. The count of the rerecords stays.
    assert!(tool.undo());
    assert_eq!(window.play(tool, 0), [Mode::Hold]);
    let recording = "held, record: Recording Andy's House: update 4 of 5, 2 rerecords";
    let replaces = "The next update replaces the row after it";
    assert_eq!(
        (window.now(tool), jumps(tool).as_str()),
        (format!("{recording}. {replaces}"), "....J")
    );
    assert!(tool.redo());
    assert_eq!(window.play(tool, 0), []);
    let recording = "held, record: Recording Andy's House: update 4 of 8, 2 rerecords";
    let replaces = "The next update replaces the 4 rows after it";
    assert_eq!(
        (window.now(tool), jumps(tool).as_str()),
        (format!("{recording}. {replaces}"), "........")
    );
    // A save state that the user deletes is none of the tool's from the next frame on.
    window.memory.send(Request::Drop { slot: 1 });
    window.play(tool, 0);
    assert_eq!(tool.save_states(), [(2, 8)]);
}

#[test]
fn a_restore_while_the_tool_replays() {
    let (window, tool) = &mut visit();
    window.state(3, true);
    window.play(tool, 0);
    tool.replay().unwrap();
    window.play(tool, 0);
    window.play(tool, 6);
    let sixth = "runs, replay: Replaying: update 6 of 10, in step";
    assert_eq!(window.now(tool), sixth);
    // Save state 1, which the recording leads to, beside a replay that runs: the replay
    // goes on from it. The game has run on when the tool's hold comes, so the tool
    // restores the state once more there.
    window.state(1, false);
    assert_eq!(window.play(tool, 0), []);
    assert_eq!(window.play(tool, 1), [Mode::Hold, Mode::Run]);
    assert_eq!(
        window.now(tool),
        "runs, replay: Replaying: update 4 of 10, in step"
    );
    window.play(tool, 2);
    assert_eq!(window.now(tool), sixth);
    // Save state 3 is at the end of the rows, where a replay has no row left to give:
    // the game is held there, as at the end of any replay.
    window.state(3, false);
    assert_eq!(window.play(tool, 0), []);
    assert_eq!(window.play(tool, 1), [Mode::Hold]);
    let ended = "held, replay: Replay ended at update 10 of 10, in step";
    assert_eq!(
        (window.now(tool), tool.undone.len()),
        (format!("{ended}. The game records from here"), 0)
    );
    // Beside a replay that is held, the game is held at the save state.
    window.state(1, false);
    assert_eq!(window.play(tool, 0), []);
    let held = "held, replay: Replaying: update 4 of 10, in step";
    assert_eq!(window.now(tool), held);

    // After a change of a row before it, the recording does not lead to save state 2:
    // the game is off the recording, which stays as it is.
    tool.edit(jump(6), false).unwrap();
    window.play(tool, 0);
    window.state(2, false);
    assert_eq!(window.play(tool, 0), []);
    let stays = "held, no mode: Not recording. Andy's House, 10 updates, about 0 MiB to replay";
    let off = format!("{stays}. This visit is not recorded: {NOT_LED}");
    assert_eq!(
        (window.now(tool), jumps(tool).as_str()),
        (off.clone(), "......J...")
    );
    let not_on = "Record or replay: the game is not on the recording";
    assert_eq!(tool.record(), Err(not_on.into()));
    // While the game is not on the recording, such a restore changes nothing, and one of
    // a save state that the recording leads to puts the game on it, in `replay`.
    window.state(2, false);
    window.play(tool, 0);
    assert_eq!(window.now(tool), off);
    window.state(1, false);
    assert_eq!(window.play(tool, 0), []);
    assert_eq!(window.now(tool), held);
    // `Replay from start` puts the game on the recording wherever it is.
    window.state(2, false);
    window.play(tool, 0);
    assert_eq!(window.now(tool), off);
    tool.replay().unwrap();
    assert_eq!(window.play(tool, 0), [Mode::Run]);
    assert_eq!(
        window.now(tool),
        "runs, replay: Replaying: update 0 of 10, in step"
    );
    assert_eq!(
        (jumps(tool).as_str(), tool.recording.header.rerecords),
        ("......J...", 0)
    );
}

#[test]
fn the_status_line_and_the_control_of_recording() {
    let on = ("Recording is on", false);
    let (yet, not) = (("Not recording yet", true), ("Not recording", true));
    let (window, tool) = &mut Window::recording();
    tool.recording.header.level_file = 1;
    window.follow(tool, &[(Sent::Write, Ok(105))], false, 101..111, 0);
    // A recorded visit in which the game has played a row that no replay repeats: the
    // line has the way back. The game is on the recording, and nothing warns.
    let told = "A replay ends before update 6: the tool wrote a value of the game";
    let back = "Go to end brings the game back to before it";
    let recording = "Recording Andy's House: update 10";
    assert_eq!(tool.line(), format!("{recording}. {told}. {back}"));
    assert_eq!((tool.caption(), tool.warns()), (on, false));
    // The game before that row, as after a restore: the top bar has the first sentence.
    // The rows from there on are none that a replay repeats, so the switch does not
    // apply.
    tool.place = 5;
    let recording = "Recording Andy's House: update 5 of 10";
    let replaces = "The next update replaces the 5 rows after it";
    assert_eq!(tool.line(), format!("{recording}. {replaces}. {told}"));
    tool.status = tool.line();
    assert_eq!(tool.headline(), recording);
    let ends = "Record or replay: a replay ends before update 6";
    assert_eq!(tool.record(), Err(ends.into()));

    // A replay during which the tool wrote: the line says from where on the game is not
    // what the rows give.
    (tool.state, tool.place) = (State::Replaying, 3);
    let left = "Not a valid state from update 6 on: the tool wrote a value of the game";
    assert_eq!(
        tool.line(),
        format!("Replaying: update 3 of 5, in step. {left}")
    );
    assert_eq!((tool.caption(), tool.warns()), (on, false));
    // A replay that is out of step warns, and so does its end, until the game plays on.
    (tool.off, tool.out) = (None, Some((1, "Buzz's position")));
    assert_eq!((tool.out_of_step(), tool.warns()), (Some(1), true));
    tool.resume();
    assert_eq!(
        (tool.out_of_step(), tool.caption(), tool.warns()),
        (Some(1), on, true)
    );
    window.follow(tool, &[], false, 111..112, 0);
    assert_eq!((tool.out_of_step(), tool.warns()), (None, false));

    // The recording of the window while the game is not on it, behind what the tool
    // does then: it waits for a level start, whose visit takes the place of a recording
    // without a name. One with a name and rows stays, and beside it the line has why
    // the visit that the game is in is not recorded.
    tool.state = State::Off;
    let draft = "Andy's House, 4 updates, about 0 MiB to replay";
    assert_eq!(
        tool.line(),
        format!("Not recording yet: enter a level. {draft}")
    );
    assert_eq!((tool.caption(), tool.warns()), (yet, true));
    (tool.name, tool.unrecorded) = ("kept".into(), UNSEEN.into());
    let file = "Not recording. kept: Andy's House, 4 updates, about 0 MiB to replay";
    let unrecorded = "This visit is not recorded: its level start was not recorded";
    assert_eq!(tool.line(), format!("{file}. {unrecorded}"));
    assert_eq!((tool.caption(), tool.warns()), (not, true));
    // A move that waits for the level start names its row, and the control waits with it.
    // One to the end of the rows reads as a replay.
    tool.go_to(2);
    let wait = "Enter Andy's House to go to update 3";
    assert_eq!(tool.line(), format!("{wait}. {unrecorded}"));
    assert_eq!(tool.caption(), yet);
    tool.go_to(4);
    let wait = "Enter Andy's House to replay";
    assert_eq!(tool.line(), format!("{wait}. {unrecorded}"));
    // The line has where the valid rows of that recording end.
    tool.wanted = None;
    tool.marked = Some((2, WROTE.into()));
    let marked = "A replay ends before update 3: the tool wrote a value of the game";
    assert_eq!(tool.line(), format!("{file}. {marked}. {unrecorded}"));
    // Beside a recording without a name the control waits where the level start was not
    // seen, and not where the game is off the recording for another reason.
    (tool.name, tool.unrecorded) = (String::new(), NOT_LED.into());
    assert_eq!(tool.caption(), not);
    tool.unrecorded = UNSEEN.into();
    assert_eq!(tool.caption(), yet);
}
