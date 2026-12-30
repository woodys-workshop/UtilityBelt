//! The log of the game's random reads: the tool behind the RNG panel of the window, and the
//! command `rng` of the command line.
//!
//! The window has the tool for as long as it runs, as it has the recording tool, so the
//! log outlives a connection. While its box is ticked, the mode is advanced, recording is
//! on and the hook is installed, the game logs every write of its random cursor, and each
//! frame of the window takes the events of that log out of the game. The recording tool
//! says which update of the game played which row of the recording, and the panel lists
//! the updates that the game played, each with its reads. While the log is not wanted the
//! tool asks the game for nothing, but for the end of a log that is on. Its parts are in
//! the files of `rng/`:
//!
//! - `capture.rs`: the places of the game's code that write the random cursor, the request
//!   that turns the agent's log on, and the events that the app takes from the agent.
//! - `cli.rs`: the command `rng` of the command line.
//! - `log.rs`: the updates of the log with their reads, as the panel lists them, the
//!   detail of a line, the totals, the filter and the text of `Copy`.
//! - `names.rs`: who wrote the random cursor at an event, in the words of the list and of
//!   the detail.
//! - `panel.rs`: the RNG panel of the window.

mod capture;
mod cli;
mod log;
mod names;
mod panel;

pub use cli::{Logged, command};

use std::io;

use belt_protocol::Identity;
use serde::{Deserialize, Serialize};

use crate::actions::NO_HOOK;
use crate::link::Link;
use crate::memory::Memory;
use crate::model::Model;
use crate::replay::Replay;
use capture::Capture;
use log::Log;
use names::Names;
use panel::View;

/// What the panel keeps between runs. A panel has it as `shared.kept.rng`.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// The text of the filter field: the list has the reads of the readers that have it.
    filter: String,
}

/// The tool of the RNG panel. The window keeps it through its connections, as it keeps the
/// recording tool.
#[derive(Default)]
pub struct Rng {
    /// The box `Log random reads`, which no window starts with ticked.
    on: bool,
    log: Log,
    /// Why the tool is disabled for the connected game: the name that its build lacks.
    disabled: Option<String>,
    /// What the tool has of the connection.
    game: Option<Game>,
    /// What the panel keeps from frame to frame.
    view: View,
}

/// The capture of a connection, and what names its events.
struct Game {
    capture: Capture,
    names: Names,
}

impl Rng {
    /// Resolves the names that the tool needs, for a game that the app has connected to.
    /// The game's log of the connection before has ended with it, and with it the stream
    /// of the window's log: what that log still waited for does not come. Its rows stay.
    pub fn connect(&mut self, model: &Model, identity: &Identity) {
        let image = identity.image_base..identity.image_base.saturating_add(identity.image_size);
        let game = Capture::new(model, identity.image_base).and_then(|capture| {
            let names = Names::new(model, capture.places().clone(), image)?;
            Ok(Game { capture, names })
        });
        self.disabled = game.as_ref().err().cloned();
        self.game = game.ok();
        // The numbers of a game that has started anew begin again: no entry of the
        // connection before may wait for a stamp of this one.
        self.log.begin();
    }

    /// Once per frame of a connection to a game, behind the exchange of the recording
    /// tool, also for a frame that is not drawn. The game logs while the box is ticked,
    /// the mode is advanced, recording is on and the hook is installed: the tool asks for
    /// the log when that begins and has the game end it when it ends. It takes the events
    /// of the frame out of the game and gives them to the log, and then what the recording
    /// tool made of the frame's records, which those events are never behind. It uses the
    /// link, because the game keeps a bounded number of events.
    pub fn exchange(
        &mut self,
        link: &mut dyn Link,
        memory: &Memory,
        replay: &mut Replay,
        advanced: bool,
    ) -> io::Result<()> {
        let taken = self.take(link, memory, replay, advanced);
        // Which update played which row, and where the game is: also while the box is
        // unticked, when the game goes back before rows that the log has.
        self.log.follow(replay);
        taken
    }

    /// Asks the game for the log or has the game end it, and takes the events of the
    /// frame out of the game.
    fn take(
        &mut self,
        link: &mut dyn Link,
        memory: &Memory,
        replay: &Replay,
        advanced: bool,
    ) -> io::Result<()> {
        let Some(Game { capture, names }) = &mut self.game else {
            return Ok(());
        };
        let hooked = memory.status.is_some_and(|status| status.hooked);
        let wanted = self.on && advanced && replay.on() && hooked;
        // The names of the actors and the values of the reads come from the frame's read.
        let read = |(address, length)| match wanted {
            true => memory.get(address, length),
            false => memory.last(address, length),
        };
        let [actors, table] = [names.actors(), names.table()].map(read);
        let events = match wanted {
            // The read has a range a frame after it was first asked for: the log goes on
            // then, so that its first events have their actors.
            true if actors == Err("") || table == Err("") => Vec::new(),
            true => {
                let off = capture.armed().is_none();
                capture.arm(link)?;
                // The game's log has gone on: its events follow nothing that the log has.
                if off && capture.armed().is_some() {
                    self.log.begin();
                }
                capture.take(link)?
            }
            false => capture.disarm(link)?,
        };
        self.log.take(names, &events, actors.ok(), table.ok());
        // A log that is not on has no more events for an update that was under way.
        if capture.armed().is_none() {
            self.log.end();
        }
        Ok(())
    }

    /// What the line beside the box says, and whether in the color of a warning: that the
    /// game logs, or why it does not while the box is ticked. `hooked` is whether the
    /// hook is installed.
    fn line(&self, replay: &Replay, hooked: bool) -> (String, bool) {
        let Some(Game { capture, .. }) = &self.game else {
            return Default::default();
        };
        if capture.armed().is_some() {
            // The updates of a game that is not on the recording are no rows.
            let rows = replay.place().is_some();
            let state = match rows {
                true => "Logging",
                false => "Waiting: the game is not on the recording",
            };
            return (state.into(), !rows);
        }
        let reason = match capture.refused() {
            _ if !self.on => return Default::default(),
            _ if !replay.on() => "recording is off",
            _ if !hooked => NO_HOOK,
            Some(refused) => refused,
            // The next frame asks the game for the log.
            None => return Default::default(),
        };
        (format!("Not logging: {reason}"), true)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use belt_protocol::{Mode, RandomEvent, RandomWrite, Reply, Request};

    use super::capture::tests::{CODE, CURSOR, Game as Logs, IMAGE, SOUND, TABLE, THREAD};
    use super::log::What;
    use super::*;
    use crate::frames::FrameControl;
    use crate::link::tests::identity;
    use crate::model::tests::us;
    use crate::recording::{RECORD_LENGTH, Recording};
    use crate::replay::tests::{Level, level};
    use crate::states::SaveStates;

    /// A frame of a window beside a game: the read, and the exchange of the tool. Returns
    /// the requests that the game got in it, without its reads.
    fn frame(
        tool: &mut Rng,
        game: &mut Logs,
        memory: &mut Memory,
        replay: &mut Replay,
        advanced: bool,
    ) -> Vec<Request> {
        memory.read(game).unwrap();
        tool.exchange(game, memory, replay, advanced).unwrap();
        game.asked()
    }

    #[test]
    fn the_exchange_beside_a_game() {
        let (model, mut game, mut tool) = (us(), Logs::new(), Rng::default());
        let (mut memory, mut replay) = (Memory::default(), Replay::default());
        tool.connect(&model, &identity());
        // What a frame asks while the log is on, and what the frame that ends it asks.
        let taken = [Request::RandomEvents];
        let ended = [Request::RandomLog(None), Request::RandomEvents];
        let on = |request: &Request| matches!(request, Request::RandomLog(Some(_)));
        let frame = |tool: &mut Rng, game: &mut Logs, memory: &mut Memory, replay: &mut Replay| {
            frame(tool, game, memory, replay, true)
        };

        // While the box is unticked the tool sends nothing, in simple mode and in
        // advanced mode, also with recording on and with the hook: the frames have
        // their reads alone, and the recording tool notes no stamp.
        assert_eq!(frame(&mut tool, &mut game, &mut memory, &mut replay), []);
        replay.turn_on(false);
        for advanced in [true, false, true] {
            let asked =
                super::tests::frame(&mut tool, &mut game, &mut memory, &mut replay, advanced);
            assert_eq!(asked, []);
        }
        assert_eq!(game.reads, 4);
        assert_eq!(tool.line(&replay, true), (String::new(), false));

        // The box is ticked: the frame's read gets the actors and the random table, and
        // with them the tool asks for the log, once: the end of a log that the game
        // still has, and the request. Each frame takes the events.
        tool.on = true;
        assert_eq!(frame(&mut tool, &mut game, &mut memory, &mut replay), []);
        let asked = frame(&mut tool, &mut game, &mut memory, &mut replay);
        assert!(asked[0] == ended[0] && on(&asked[1]) && asked[2..] == taken);
        for _ in 0..3 {
            assert_eq!(frame(&mut tool, &mut game, &mut memory, &mut replay), taken);
        }
        assert!(game.probed);
        // The game is on no recording, so its updates are no rows.
        let waits = "Waiting: the game is not on the recording";
        assert_eq!(tool.line(&replay, true), (waits.into(), true));

        // Recording goes off: the tool ends the log once, with a last take.
        replay.turn_off();
        assert_eq!(frame(&mut tool, &mut game, &mut memory, &mut replay), ended);
        for _ in 0..2 {
            assert_eq!(frame(&mut tool, &mut game, &mut memory, &mut replay), []);
        }
        let no_recording = "Not logging: recording is off";
        assert_eq!(tool.line(&replay, true), (no_recording.into(), true));
        assert_eq!(
            tool.line(&replay, false),
            (no_recording.into(), true),
            "recording comes first"
        );
        // It comes back: the log goes on again, without a second read of the game's code.
        replay.turn_on(false);
        let reads = game.reads;
        assert_eq!(frame(&mut tool, &mut game, &mut memory, &mut replay), []);
        let asked = frame(&mut tool, &mut game, &mut memory, &mut replay);
        assert!(on(&asked[1]) && asked[2..] == taken, "{asked:?}");
        assert_eq!(game.reads, reads + 2);

        // Simple mode ends the log too, and advanced mode has it again.
        let simple = super::tests::frame(&mut tool, &mut game, &mut memory, &mut replay, false);
        assert_eq!(simple, ended);
        let simple = super::tests::frame(&mut tool, &mut game, &mut memory, &mut replay, false);
        assert_eq!(simple, []);
        frame(&mut tool, &mut game, &mut memory, &mut replay);
        let asked = frame(&mut tool, &mut game, &mut memory, &mut replay);
        assert!(on(&asked[1]) && asked[2..] == taken, "{asked:?}");
        // So does an unticked box.
        tool.on = false;
        assert_eq!(frame(&mut tool, &mut game, &mut memory, &mut replay), ended);
        assert_eq!(frame(&mut tool, &mut game, &mut memory, &mut replay), []);
        assert_eq!(tool.line(&replay, true), (String::new(), false));

        // A new connection, whose game could not take the jumps of the log before out
        // of its code: they stay while the box is unticked. When it is ticked, the tool
        // has the game take them out, reads the game's code and asks for the log again.
        tool.on = true;
        frame(&mut tool, &mut game, &mut memory, &mut replay);
        frame(&mut tool, &mut game, &mut memory, &mut replay);
        tool.on = false;
        tool.connect(&model, &identity());
        let (mut memory, reads) = (Memory::default(), game.reads);
        for _ in 0..2 {
            assert_eq!(frame(&mut tool, &mut game, &mut memory, &mut replay), []);
        }
        assert!(game.probed);
        tool.on = true;
        assert_eq!(frame(&mut tool, &mut game, &mut memory, &mut replay), []);
        let asked = frame(&mut tool, &mut game, &mut memory, &mut replay);
        assert!(asked[0] == ended[0] && on(&asked[1]) && asked[2..] == taken);
        assert_eq!(game.reads, reads + 6);
        assert_eq!(tool.line(&replay, true), (waits.into(), true));

        // A game that refuses the log: the line has its reason, and the tool does not ask
        // again in every frame.
        tool.on = false;
        frame(&mut tool, &mut game, &mut memory, &mut replay);
        let reason = "the place at 0x00407811 of the patch shares a byte with an instruction";
        game.refuses[0] = Some(reason);
        tool.on = true;
        frame(&mut tool, &mut game, &mut memory, &mut replay);
        let asked = frame(&mut tool, &mut game, &mut memory, &mut replay);
        assert_eq!(asked.len(), 2, "{asked:?}");
        assert_eq!(frame(&mut tool, &mut game, &mut memory, &mut replay), []);
        let refused = format!("Not logging: {reason}");
        assert_eq!(tool.line(&replay, true), (refused, true));
    }

    #[test]
    fn no_log_without_the_hook() {
        let (model, mut game, mut tool) = (us(), Logs::new(), Rng::default());
        let (mut memory, mut replay) = (Memory::default(), Replay::default());
        tool.connect(&model, &identity());
        (game.hooked, tool.on, _) = (false, true, replay.turn_on(false));
        for _ in 0..3 {
            let asked = frame(&mut tool, &mut game, &mut memory, &mut replay, true);
            assert_eq!(asked, []);
        }
        let unhooked = "Not logging: the hook is not installed";
        assert_eq!(tool.line(&replay, false), (unhooked.into(), true));
    }

    /// A game beside the window: the level of the recording tool's tests, and for the
    /// requests of the log the game of the capture's tests. Every update of the level
    /// moves Buzz's X by one, and begins with the random cursor at three times that X.
    struct Both {
        level: Level,
        logs: Logs,
    }

    impl Link for Both {
        fn request(&mut self, request: &Request) -> io::Result<Reply> {
            let logs = match request {
                Request::RandomEvents | Request::RandomLog(_) => true,
                // The capture reads the executable's header and its code, each alone.
                Request::Read { ranges } => matches!(ranges[..], [(IMAGE | CODE, _)]),
                _ => false,
            };
            if logs {
                return self.logs.request(request);
            }
            // The level reads zeros for the random cursor: a read and a record have it
            // by Buzz's X, which a record has in its bytes from 24 on.
            let cursor = |x: u32| (TABLE + 3 * x).to_le_bytes();
            let mut reply = self.level.request(request)?;
            match (request, &mut reply) {
                (Request::Read { ranges }, Reply::Data { ranges: read, .. }) => {
                    let places = ranges.iter().zip(read);
                    for (_, bytes) in places.filter(|(range, _)| **range == (CURSOR, 4)) {
                        *bytes = Some(cursor(self.level.x).to_vec());
                    }
                }
                (_, Reply::Tape { records, .. }) => {
                    for record in records.as_chunks_mut::<RECORD_LENGTH>().0 {
                        let x = u32::from_le_bytes(*record[24..].first_chunk().unwrap());
                        record[36..40].copy_from_slice(&cursor(x));
                    }
                }
                _ => {}
            }
            Ok(reply)
        }
    }

    /// A read of the byte at a position of the random table as the game logs it, in an
    /// update or with 0 outside one.
    fn read(update: u32, position: u32) -> RandomEvent {
        RandomEvent::Write(RandomWrite {
            update,
            at: SOUND,
            before: TABLE + position,
            after: TABLE + position + 1,
            caller: 0x0040_6276,
            slots: [0; 3],
            actor: 0,
            thread: THREAD,
        })
    }

    /// The events of an update of that level as the game logs them: three reads of a
    /// byte, from the position that the record of the update has.
    fn events(number: u32, x: u32) -> Vec<RandomEvent> {
        let (thread, start) = (THREAD, TABLE + 3 * x);
        let mut events = vec![RandomEvent::Update {
            number,
            cursor: start,
            thread,
        }];
        events.extend((0..3).map(|at| read(number, 3 * x + at)));
        events.push(RandomEvent::Updated {
            number,
            cursor: start + 3,
            thread,
        });
        events
    }

    /// A window in advanced mode beside a game that plays a level: the tool with its
    /// box ticked, the recording tool with recording on, the frame's read, and the game.
    pub struct Played {
        pub model: Model,
        pub tool: Rng,
        pub replay: Replay,
        pub memory: Memory,
        /// Whether a frame of the window comes inside the last update that the game runs
        /// before it: the game then logs the end of that update before the events of the
        /// next frame.
        pub inside: bool,
        end: Option<RandomEvent>,
        game: Both,
        states: SaveStates,
        frames: FrameControl,
    }

    impl Played {
        /// The game has entered a level, where the recording tool holds it before its
        /// first update and begins a recording, and the game's log is on.
        pub fn new() -> Self {
            let (model, mut tool, mut replay) = (us(), Rng::default(), Replay::default());
            tool.connect(&model, &identity());
            replay.connect(&model, &identity());
            (tool.on, _) = (true, replay.turn_on(false));
            let mut played = Self {
                states: SaveStates::new(&model, IMAGE).unwrap(),
                frames: FrameControl::new(&model).unwrap(),
                game: Both {
                    level: level(Some(1)),
                    logs: Logs::new(),
                },
                memory: Memory::default(),
                inside: false,
                end: None,
                model,
                tool,
                replay,
            };
            played.enter();
            played
        }

        /// The game enters the level: the frames in which the recording tool holds its
        /// start and begins a recording.
        fn enter(&mut self) {
            for synced in [false, false, true] {
                self.game.level.synced = synced;
                self.frame(0);
            }
        }

        /// The window loses the game, which starts anew, connects to it and enters the
        /// level again. Its updates have the numbers of the game before from 1 on.
        fn restart(&mut self) {
            let (level, logs) = (level(Some(1)), Logs::new());
            (self.game, self.memory) = (Both { level, logs }, Memory::default());
            (self.inside, self.end) = (false, None);
            self.tool.connect(&self.model, &identity());
            self.replay.connect(&self.model, &identity());
            self.enter();
        }

        /// The game runs updates, which it logs while its log is on, and a frame of the
        /// window follows: the read, and the exchanges of the two tools. Returns the time
        /// of the tool's exchange.
        pub fn frame(&mut self, updates: u32) -> Duration {
            let Self {
                tool,
                replay,
                memory,
                game,
                states,
                frames,
                ..
            } = self;
            // The updates that the game runs, each with its number and Buzz's X.
            let (first, x) = (game.level.updates + 1, game.level.x);
            game.level.run(updates);
            let ran = first..game.level.updates + 1;
            let mut logged = Vec::from_iter(self.end.take());
            logged.extend(
                ran.clone()
                    .flat_map(|number| events(number, x + number - first)),
            );
            if self.inside && !ran.is_empty() {
                self.end = logged.pop();
            }
            let logged = logged.into_iter().filter(|_| game.logs.probed);
            game.logs.events.extend(logged);
            memory.read(game).unwrap();
            replay.exchange(game, memory, states, frames, true).unwrap();
            let start = Instant::now();
            tool.exchange(game, memory, replay, true).unwrap();
            start.elapsed()
        }

        /// What the list has: for each line of an update its row, and how far the reads
        /// of the update moved the cursor.
        pub fn rows(&self) -> Vec<(usize, u32)> {
            let log = &self.tool.log;
            let lines = (0..log.lines()).map(|line| log.line(log.entry_of(line)));
            let rows = lines.filter_map(|line| match line.what {
                What::Row(row) => Some((row, line.moved)),
                What::Load | What::Outside => None,
            });
            rows.collect()
        }

        /// The first column of each line of the list: the number of an update, or what
        /// else the line is.
        fn listed(&self) -> Vec<String> {
            let log = &self.tool.log;
            let lines = (0..log.lines()).map(|line| log.line(log.entry_of(line)));
            lines.map(|line| line.update()).collect()
        }

        /// The marks of the line of a row, in words.
        fn marked(&self, row: usize) -> String {
            let log = &self.tool.log;
            log.line(log.find((row as u32, true)).unwrap()).marked()
        }

        /// The game reads the random table outside its updates, as its pause menu does:
        /// so many bytes from a position on. A frame of the window follows.
        pub fn pause(&mut self, position: u32, reads: u32) {
            let reads = (0..reads).map(|at| read(0, position + at));
            self.game.logs.events.extend(reads);
            self.frame(0);
        }

        /// The window saves the state of the game into a slot.
        pub fn save(&mut self, slot: u8) {
            let (ranges, heap, mark) = Default::default();
            self.memory.send(Request::Save {
                slot,
                ranges,
                heap,
                mark,
            });
            self.frame(0);
        }
    }

    /// The lines of a visit of four updates, of which each read three bytes.
    const FOUR: [(usize, u32); 4] = [(0, 3), (1, 3), (2, 3), (3, 3)];

    #[test]
    fn the_updates_of_a_recorded_visit_are_the_lines_of_their_rows() {
        let mut played = Played::new();
        let armed = |played: &Played| {
            let game = played.tool.game.as_ref().unwrap();
            game.capture.armed().is_some()
        };
        assert!(armed(&played) && played.replay.place() == Some(0));
        // The game plays four updates: each is the line of its row.
        played.frame(4);
        assert_eq!(played.rows(), FOUR);
        let line = played.tool.line(&played.replay, true);
        assert_eq!(line, ("Logging".into(), false));
        // The box is unticked: the tool ends the game's log and takes what the game has
        // logged until then. The rows that the game plays from there on have no line.
        played.tool.on = false;
        played.game.level.mode = Mode::Run;
        played.frame(1);
        let logged = [&FOUR[..], &[(4, 3)]].concat();
        assert_eq!(played.rows(), logged);
        assert!(!armed(&played) && played.game.logs.events.is_empty());
        played.frame(2);
        assert_eq!((played.rows(), played.replay.place()), (logged, Some(7)));
    }

    #[test]
    fn a_move_takes_the_lines_from_its_row_on() {
        // A visit of four updates behind a save state of the level start.
        let mut played = Played::new();
        played.save(1);
        played.frame(4);
        assert_eq!(played.rows(), FOUR);
        // `Replay from start`: the tool takes the game back to the level start, where
        // the list has no line, and each row that the replay plays has its line again.
        assert_eq!(played.replay.replay(), Ok(()));
        played.frame(0);
        assert_eq!(
            (played.rows(), played.replay.place()),
            (Vec::new(), Some(0))
        );
        played.frame(2);
        assert_eq!(played.rows(), FOUR[..2]);
        played.save(2);
        played.frame(2);
        assert_eq!(played.rows(), FOUR);
        // `Step back`: the tool replays the rows from the save state up to the row before
        // the place, which the list then ends with.
        assert_eq!(played.replay.step_back(), Ok(()));
        for _ in 0..4 {
            played.frame(4);
        }
        assert_eq!(
            (played.rows(), played.replay.place()),
            (FOUR[..3].to_vec(), Some(3))
        );
        // A save state that is restored in `replay`: the tool moves the game onto the
        // recording at that save state, where the list ends.
        played.memory.send(Request::Restore { slot: 2 });
        played.frame(0);
        played.frame(0);
        assert_eq!(
            (played.rows(), played.replay.place()),
            (FOUR[..2].to_vec(), Some(2))
        );
    }

    #[test]
    fn a_replay_logs_the_rows_behind_an_edit_again() {
        // A visit of four updates with a save state behind its second update. The third
        // row is edited: the tool takes the game back to that save state, and the lines
        // from the edited row on leave. With a value frozen that no row has, the replay
        // that follows gives the rows no check values, and their lines all the same.
        for frozen in [false, true] {
            let mut played = Played::new();
            played.frame(2);
            played.save(1);
            played.frame(2);
            if frozen {
                played.memory.frozen.insert(0x0052_0000, vec![1]);
            }
            let delta = |recording: &mut Recording| recording.set_delta(2, 2);
            assert_eq!(played.replay.edit(delta, false), Ok(()));
            for _ in 0..6 {
                played.frame(0);
            }
            assert_eq!(
                (played.rows(), played.replay.place()),
                (FOUR[..2].to_vec(), Some(2))
            );
            // A move replays the rows up to the end.
            played.replay.go_to(4);
            for _ in 0..6 {
                played.frame(4);
            }
            assert_eq!(played.rows(), FOUR);
            let checked = played.replay.recording().rows[3].checks.is_some();
            assert_eq!((checked, &*played.marked(3)), (!frozen, ""));
        }
    }

    #[test]
    fn an_update_between_an_edit_and_its_hold_has_no_line() {
        // A visit of four updates, which no save state leads into. The second row is
        // edited while the game runs: the game plays a fifth update, with the rows of
        // before the edit, until the next frame asks for the hold of the edit.
        let mut played = Played::new();
        played.frame(4);
        let delta = |recording: &mut Recording| recording.set_delta(1, 2);
        assert_eq!(played.replay.edit(delta, false), Ok(()));
        played.frame(1);
        // The move to the edited row waits for a level start, and the list has no line
        // from that row on.
        assert!(played.replay.waits_for_a_level_start());
        assert_eq!(
            (played.rows(), played.replay.place()),
            (FOUR[..1].to_vec(), None)
        );
    }

    #[test]
    fn the_lines_from_the_place_on_leave_at_a_restore() {
        let mut played = Played::new();
        played.frame(2);
        played.save(1);
        played.frame(2);
        assert_eq!(played.rows(), FOUR);
        // The save state is restored: the game is before the third row again, which the
        // recording keeps with the fourth until the game plays an update by itself.
        played.memory.send(Request::Restore { slot: 1 });
        played.frame(0);
        assert_eq!(
            (played.rows(), played.replay.place()),
            (FOUR[..2].to_vec(), Some(2))
        );
        assert_eq!(played.replay.recording().rows.len(), 4);
        played.frame(1);
        assert_eq!(played.rows(), FOUR[..3]);
        // `Undo` brings the two rows back, and the tool takes the game back before them:
        // the list has no line of either.
        assert!(played.replay.undo());
        for _ in 0..6 {
            played.frame(0);
        }
        assert_eq!(
            (played.rows(), played.replay.place()),
            (FOUR[..2].to_vec(), Some(2))
        );
        // `Redo` has the row that the game recorded in their place, without its line.
        assert!(played.replay.redo());
        played.frame(0);
        played.frame(0);
        assert_eq!(
            (played.rows(), played.replay.place()),
            (FOUR[..2].to_vec(), Some(2))
        );
        assert_eq!(played.replay.recording().rows.len(), 3);
    }

    #[test]
    fn the_writes_outside_updates_that_wait_leave_at_a_restore() {
        // A visit of four updates with a save state behind the second, and two reads of
        // the game's pause menu behind the fourth: their line waits for its update.
        let paused = || {
            let mut played = Played::new();
            played.frame(2);
            played.save(1);
            played.frame(2);
            played.pause(100, 2);
            assert_eq!(played.listed(), ["1", "2", "3", "4", "outside"]);
            played
        };
        // The save state is restored before an update has followed: the game is before
        // its third row again, and the update that it plays there did not follow those
        // reads.
        let mut played = paused();
        played.memory.send(Request::Restore { slot: 1 });
        played.frame(0);
        assert_eq!(played.listed(), ["1", "2"]);
        played.frame(1);
        assert_eq!(played.listed(), ["1", "2", "3"]);
        // So it is with the restore of a move of the tool, as that of `Step back`.
        let mut played = paused();
        assert_eq!(played.replay.step_back(), Ok(()));
        for updates in [0, 4, 4, 4] {
            played.frame(updates);
        }
        assert_eq!(played.replay.place(), Some(3));
        assert_eq!(played.listed(), ["1", "2", "3"]);
        // The box is unticked, and the game plays on: no update that the log has follows
        // those reads.
        let mut played = paused();
        played.tool.on = false;
        played.frame(0);
        played.game.level.mode = Mode::Run;
        played.frame(2);
        assert_eq!(played.replay.place(), Some(6));
        assert_eq!(played.listed(), ["1", "2", "3", "4"]);
    }

    #[test]
    fn a_save_state_of_another_run_brings_rows_without_lines() {
        // A visit of four updates, with a save state behind the second and one behind the
        // fourth. The fourth row is edited, and a move replays the rows up to the end.
        let mut played = Played::new();
        played.frame(2);
        played.save(1);
        played.frame(2);
        played.save(2);
        let delta = |recording: &mut Recording| recording.set_delta(3, 2);
        assert_eq!(played.replay.edit(delta, false), Ok(()));
        for _ in 0..6 {
            played.frame(0);
        }
        played.replay.go_to(4);
        for _ in 0..6 {
            played.frame(4);
        }
        assert_eq!(
            (played.rows(), played.replay.place()),
            (FOUR.to_vec(), Some(4))
        );
        // In `record`, the second save state is restored, which the rows before the edit
        // led to: they take the place of the recording's rows from the fourth on, and the
        // game is where it was. The line of the fourth row, which the game played as
        // edited, leaves the list.
        assert_eq!(played.replay.record(), Ok(()));
        played.memory.send(Request::Restore { slot: 2 });
        played.frame(0);
        let delta = played.replay.recording().rows[3].delta;
        assert_eq!((delta, played.replay.place()), (1, Some(4)));
        assert_eq!(played.rows(), FOUR[..3]);
    }

    #[test]
    fn rows_that_change_while_the_game_is_on_no_recording_have_no_lines() {
        // A visit of four updates with a save state behind the second. The save state is
        // restored, and the game records a third row in the place of the two.
        let mut played = Played::new();
        played.frame(2);
        played.save(1);
        played.frame(2);
        played.memory.send(Request::Restore { slot: 1 });
        played.frame(0);
        played.frame(1);
        assert_eq!(played.rows(), FOUR[..3]);
        // Recording goes off: the game is on no recording, whose rows change at once,
        // and the lines stay.
        played.replay.turn_off();
        played.frame(0);
        assert_eq!(
            (played.rows(), played.replay.place()),
            (FOUR[..3].to_vec(), None)
        );
        // `Undo` brings the third and the fourth row back, which the list has no line of:
        // its third line is of the row that the game recorded in their place.
        assert!(played.replay.undo());
        played.frame(0);
        assert_eq!(played.rows(), FOUR[..2]);
        // An edit of the second row takes the line of that row.
        let delta = |recording: &mut Recording| recording.set_delta(1, 2);
        assert_eq!(played.replay.edit(delta, false), Ok(()));
        played.frame(0);
        assert_eq!(played.rows(), FOUR[..1]);
        // Another recording has no row of the list, also where it has the same rows.
        let recording = played.replay.recording().clone();
        played.replay.open(recording, "other".into());
        played.frame(0);
        assert_eq!(played.rows(), []);
    }

    #[test]
    fn a_level_left_and_entered_in_one_connection() {
        // The game leaves the level of a visit of four updates: it is on no recording,
        // and the lines stay.
        let mut played = Played::new();
        played.frame(4);
        played.game.level.leave();
        for _ in 0..3 {
            played.frame(0);
        }
        assert_eq!(
            (played.rows(), played.replay.place()),
            (FOUR.to_vec(), None)
        );
        // It enters the level again: the tool records the visit as another recording,
        // whose rows have their lines as the game plays them.
        played.game.level.enter(Some(1));
        played.frame(0);
        assert_eq!(
            (played.rows(), played.replay.place()),
            (Vec::new(), Some(0))
        );
        played.frame(2);
        assert_eq!(played.rows(), FOUR[..2]);
    }

    #[test]
    fn the_log_ends_with_a_connection() {
        let mut played = Played::new();
        played.frame(4);
        // The game logs its fifth update, and the window loses the game before the tape
        // has the record of that update: the entry of the update waits for its stamp.
        played.game.logs.events.extend(events(5, 5));
        played.frame(0);
        assert_eq!(played.rows().len(), 4);
        // The game starts anew, and the window records its visit as a new recording:
        // the list has no line. It logs nothing while the box is unticked.
        played.tool.on = false;
        played.restart();
        played.frame(6);
        assert_eq!(
            (played.rows(), played.replay.place()),
            (Vec::new(), Some(6))
        );

        // A frame of the window comes inside the third update of a game: the events
        // that come next have the end of that update, which is not incomplete. The
        // window loses the game there: the update is under way no more.
        let mut played = Played::new();
        played.inside = true;
        played.frame(3);
        assert_eq!((played.rows()[2], &*played.marked(2)), ((2, 3), ""));
        let Played { model, tool, .. } = &mut played;
        tool.connect(model, &identity());
        assert_eq!(
            (played.rows()[2], &*played.marked(2)),
            ((2, 3), "incomplete")
        );
        // So it is when the box is unticked there, and the game's log goes off inside
        // the update.
        let mut played = Played::new();
        played.inside = true;
        played.frame(3);
        (played.tool.on, played.end) = (false, None);
        played.frame(0);
        assert_eq!(played.marked(2), "incomplete");
    }
}
