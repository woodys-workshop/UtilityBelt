//! The mode and the moves of the recording tool, as they are asked for and as the tool
//! does them in a hold: the switch between `record` and `replay`, a replay from the first
//! row, a move to a row, and a step back. A replay or a move that waits for its level
//! gives the game what the load of that level reads.

use std::{io, mem};

use belt_protocol::{Mode, Reply, Request};

use super::{
    Frame, Input, Led, NO_FIX, NOT_SYNCED, PLAYED, Replay, Stamp, State, Wanted, same_start,
};
use crate::states::{BEHIND, LAST_MOVE, LEVEL_START};
use crate::world::LEVELS;

/// A move of more rows than this stops this many rows before its row, where the tool saves
/// the state: a step back from that row then replays fewer rows than this.
const BACK: usize = 100;

impl Replay {
    /// The action `record`: switches the mode at the place. The game is not moved, and is
    /// held or runs as before. The error is the line of the top bar for an action that
    /// does not apply.
    pub fn record(&mut self) -> Result<(), String> {
        self.applies("Record or replay")?;
        let valid = self.valid().0;
        match self.state {
            State::Off => Err("Record or replay: the game is not on the recording".into()),
            // Where a replay has ended, `record` is the mode from here on: a move keeps it.
            State::Recording if self.ended() => {
                self.ended = None;
                Ok(())
            }
            State::Recording if self.replaced().is_none() => {
                Err("Record or replay: the game is at the end of the recording".into())
            }
            State::Recording if self.place >= valid => Err(format!(
                "Record or replay: a replay ends before update {}",
                valid + 1
            )),
            // A move ends in the other mode.
            State::Replaying if self.moving => {
                self.keys = !self.keys;
                Ok(())
            }
            _ => {
                self.want(Some(Wanted::Switch));
                Ok(())
            }
        }
    }

    /// The action `replay`, `Replay from start`: begins a replay at the first row, or ends
    /// its wait for a level start. It does not end a replay that runs. The error is the
    /// line of the top bar.
    pub fn replay(&mut self) -> Result<(), String> {
        self.applies("Replay from start")?;
        if self.recording.rows.is_empty() {
            return Err("Replay from start: there is no recording".into());
        }
        let (row, input, hold) = (0, Input::Rows, Some(false));
        let waits = self.waits_for_a_level_start();
        self.want((!waits).then_some(Wanted::Go { row, input, hold }));
        Ok(())
    }

    /// The action `go-to-end`: moves the game to the end of the rows that a replay can
    /// repeat. The error is the line of the top bar.
    pub fn go_to_end(&mut self) -> Result<(), String> {
        self.applies("Go to end")?;
        if self.recording.rows.is_empty() {
            return Err("Go to end: there is no recording".into());
        }
        if self.place() == Some(self.valid().0) {
            return Err("Go to end: the game is at the end of the recording".into());
        }
        self.go_to(usize::MAX);
        Ok(())
    }

    /// Moves the game to the state before a row and holds it there, in the mode that it
    /// has: `replay` for a game that is not on the recording.
    pub fn go_to(&mut self, row: usize) {
        let (input, hold) = (self.input().unwrap_or(Input::Rows), Some(true));
        self.want(Some(Wanted::Go { row, input, hold }));
    }

    /// The action `step-back`: a move to the row before the place, or before the row of a
    /// move that is asked for or under way. The error is the line of the top bar.
    pub fn step_back(&mut self) -> Result<(), String> {
        self.applies("Step back")?;
        let row = match self.wanted {
            Some(Wanted::Go { row, .. }) => Some(row.min(self.valid().0)),
            _ if self.moving => Some(self.to),
            _ => self.place(),
        };
        match row {
            None => Err("Step back: the game is not on the recording".into()),
            Some(0) => Err("Step back: the game is at the level start".into()),
            Some(row) => {
                self.go_to(row - 1);
                Ok(())
            }
        }
    }

    /// In a hold: does what is wanted, or leaves it for a later frame.
    pub(super) fn act(&mut self, frame: &mut Frame<'_>) -> io::Result<()> {
        // An edit leaves the game in `replay`. `Undo` and `Redo` keep the mode, but for the
        // `Undo` that takes the game back to the end of a replay behind which it had recorded.
        let mut input = Input::Rows;
        if let Some(Wanted::Turn(redo)) = self.wanted {
            let turned = self.turn(redo);
            if !matches!(turned, Some((row, true)) if row < self.place) {
                input = self.input().unwrap_or(Input::Rows);
            }
            self.wanted = turned.map(|(row, _)| Wanted::Again(row));
        }
        // The game has played the first row that has changed: it goes back to that row, and
        // is off the changed recording until a move has brought it there.
        if let Some(Wanted::Again(row)) = self.wanted
            && row < self.place
        {
            let hold = Some(true);
            self.wanted = Some(Wanted::Go { row, input, hold });
            (self.state, self.unrecorded) = (State::Off, PLAYED.into());
        }
        match self.wanted {
            None | Some(Wanted::Turn(_)) => return Ok(()),
            // The keyboard and the controller from the next update on, with the rows from
            // the place on left until that update. Or those rows for the agent, where a
            // replay can repeat one.
            Some(Wanted::Switch) if self.state == State::Replaying => {
                (self.state, self.ended) = (State::Recording, None);
            }
            Some(Wanted::Switch) if self.place >= self.valid().0 => {}
            // In `record` the rows from the place on stay until the game's next update.
            Some(Wanted::Again(_)) if input == Input::Keys && self.state == State::Recording => {}
            Some(Wanted::Switch | Wanted::Again(_)) => self.onward(frame)?,
            Some(Wanted::New) => {
                // Without the save state, the next level that is entered is recorded.
                if let Some(start) = self.states.get(&LEVEL_START) {
                    let header = start.header.clone();
                    if !self.restore(frame, LEVEL_START)? {
                        return Ok(());
                    }
                    self.begun(header);
                    self.hold.at_start(true);
                    self.hold.then(None);
                }
            }
            Some(Wanted::Go { row, input, hold }) => {
                if !self.anchor(frame, row)? {
                    return Ok(());
                }
                self.go(frame, row, input, hold)?;
            }
        }
        self.wanted = None;
        Ok(())
    }

    /// In a hold: has the game in a state from which the recording goes on to a row, which
    /// is the place of a replay or a save state that the recording leads to. False while
    /// there is none: what is wanted then waits, for a later frame or for a level start.
    pub(super) fn anchor(&mut self, frame: &mut Frame<'_>, row: usize) -> io::Result<bool> {
        // The nearest save state at or before the row that the recording leads to, one of
        // the user's or one of the tool's own: its rows are the first rows of the recording,
        // under the same first line. One without rows is of a level start, which serves
        // every recording of its level.
        let recording = &self.recording;
        let serves = |(slot, led): (&u8, &Led)| {
            let leads = match led.rows.is_empty() {
                true => led.header.level_file == recording.header.level_file,
                false => same_start(&led.header, &recording.header),
            };
            let leads = leads && led.off.is_none() && recording.rows.starts_with(&led.rows);
            (leads && led.rows.len() <= row).then_some((led.rows.len(), *slot))
        };
        let state = self.states.iter().filter_map(serves).max();
        // The game itself serves where a replay has it, as its rows give it, at or
        // before the row and no further from it than that save state.
        let here = self.state == State::Replaying || self.ended();
        let here = here && self.off.is_none() && self.place <= row.min(self.valid().0);
        if here && state.is_none_or(|(place, _)| place <= self.place) {
            return Ok(true);
        }
        let Some((place, slot)) = state else {
            // The game has to enter the recording's level.
            self.hold.wait_for_level_start();
            return Ok(false);
        };
        if !self.restore(frame, slot)? {
            return Ok(false);
        }
        (self.place, self.out, self.unchecked) = (place, None, None);
        Ok(place > 0 || self.start(frame)?)
    }

    /// In a hold: restores a save state. False where the game refuses, after which a later
    /// frame asks again or finds the tool without that save state.
    fn restore(&mut self, frame: &mut Frame<'_>, slot: u8) -> io::Result<bool> {
        match frame.link.request(&Request::Restore { slot })? {
            Reply::Done(status) => {
                self.note(Stamp::Restored(status.updates + 1));
                return Ok(true);
            }
            // Refused for the moment.
            Reply::Error(reason) if reason == NOT_SYNCED => {}
            // The game has no such snapshot any more.
            _ => drop(self.states.remove(&slot)),
        }
        Ok(false)
    }

    /// While a replay or a move waits for the start of the recording's level, and the game
    /// is in a menu, on its results screen or in its level select: gives the game the
    /// unlocks and the tokens of that level as the recording has them, which the load of
    /// the level reads.
    pub(super) fn prepare(&self, frame: &mut Frame<'_>) -> io::Result<()> {
        let header = &self.recording.header;
        // With another executable, or with ToyStory2Fix the other way, no replay begins.
        let fix = frame.frames.toystory2fix(frame.memory);
        let replays = header.executable == self.executable && fix == Some(header.toystory2fix);
        if !replays || !self.waits_for_a_level_start() || self.hold.inside() {
            return Ok(());
        }
        // The game has a token byte for each of the level files 1 to 15.
        let Ok(file @ 1..=15) = u32::try_from(header.level_file) else {
            return Ok(());
        };
        let (unlocks, byte) = (self.record[15], (self.tokens + file, 1));
        let places = [self.record[19], self.selected, unlocks, byte];
        let Some(&[f0, f1, f2, f3, l0, l1, u0, u1, tokens]) = frame.read(&places)?.as_deref()
        else {
            return Ok(());
        };
        // With the file of a level the game plays that level, loads it or shows a movie.
        // A connection can find it there before a reply has told the tool so.
        if (1..=15).contains(&i32::from_le_bytes([f0, f1, f2, f3])) {
            return Ok(());
        }
        let mut ranges = Vec::new();
        if header.unlocks != u16::from_le_bytes([u0, u1]) {
            ranges.push((unlocks.0, header.unlocks.to_le_bytes().to_vec()));
        }
        let needed = header.token_byte(tokens);
        if needed != tokens {
            ranges.push((byte.0, vec![needed]));
            // The game holds the byte of the level that the level select was on last against
            // a copy. With the byte in both, the results screen has no new token, and the
            // level select stays on that level.
            let selected = LEVELS.get(usize::from(u16::from_le_bytes([l0, l1])));
            if selected.is_some_and(|level| level.1 == header.level_file) {
                ranges.push((self.record[16].0, u32::from(needed).to_le_bytes().to_vec()));
            }
        }
        if !ranges.is_empty() {
            let freeze = false;
            frame.send(Request::Write { ranges, freeze })?;
        }
        Ok(())
    }

    /// In a hold with the game before the first update of the recording's level: holds the
    /// first line of the recording against the game, and writes what the game does not set
    /// at a level start. False for a recording that the game cannot repeat: what was wanted
    /// is over, and the visit is not recorded.
    pub(super) fn start(&mut self, frame: &mut Frame<'_>) -> io::Result<bool> {
        self.hold.at_start(true);
        let fix = frame.frames.toystory2fix(frame.memory);
        let fits = match (frame.read(&self.record)?, fix) {
            (Some(record), Some(fix)) => self.recording.fits(&record, &self.executable, fix),
            _ => Err(NO_FIX.into()),
        };
        if let Err(reason) = fits {
            (self.state, self.wanted) = (State::Off, None);
            (self.unrecorded, self.notice) = (reason.clone(), reason);
            return Ok(false);
        }
        // Buzz's lives and health, the control scheme and the camera mode, which every
        // update reads, and the timer that turns the coins.
        let header = &self.recording.header;
        let numbers = [
            (13, header.lives.to_le_bytes().to_vec()),
            (14, header.health.to_le_bytes().to_vec()),
            (17, vec![header.options]),
            (18, header.pickup_timer.to_le_bytes().to_vec()),
        ];
        let ranges = numbers.map(|(place, bytes)| (self.record[place].0, bytes));
        let (ranges, freeze) = (ranges.to_vec(), false);
        frame.send(Request::Write { ranges, freeze })?;
        Ok(true)
    }

    /// Saves the state of the held game into a slot of the tool's own.
    pub(super) fn save_state(
        &mut self,
        frame: &mut Frame<'_>,
        slot: u8,
        led: Led,
    ) -> io::Result<()> {
        if let Ok(request) = frame.states.save_into(frame.memory, slot)
            && frame.send(request)?.is_some()
        {
            self.states.insert(slot, led);
        }
        Ok(())
    }

    /// In a hold with the game on the recording before the row at the place: the mode
    /// from there on, after a move if the game is to be before a later row. With `hold` the
    /// game is then held or runs, and without it the game does what it did.
    pub(super) fn go(
        &mut self,
        frame: &mut Frame<'_>,
        row: usize,
        input: Input,
        hold: Option<bool>,
    ) -> io::Result<()> {
        (self.state, self.off) = (State::Replaying, None);
        self.unrecorded.clear();
        if self.stick.is_none() {
            self.stick = frame.read(&self.record[2..5])?;
        }
        let after = match hold {
            Some(hold) => (!hold).then_some(Mode::Run),
            None => self.hold.onward(),
        };
        // A move: the rows up to its row, skipped by a fast-forward of the tool's own.
        let row = row.min(self.valid().0);
        self.moving = self.place < row;
        frame.fast(self.moving.then_some(self.every))?;
        if self.moving {
            (self.keys, self.after, self.to) = (input == Input::Keys, after, row);
            self.hold.then(Some(Mode::Run));
            let long = row - self.place > BACK;
            self.play(frame, if long { row - BACK } else { row })
        } else {
            self.hold.then(after);
            self.arrived(frame, input)
        }
    }

    /// In the hold of a player that has played its last row: a move has arrived, where the
    /// tool saves the state for its next move, or a replay has played its last row, where
    /// the game stays held.
    pub(super) fn arrive(&mut self, frame: &mut Frame<'_>) -> io::Result<()> {
        // A long move has stopped before its row: the tool saves the state for the steps
        // back from that row, and the move goes on.
        let to = self.to.min(self.valid().0);
        if self.moving && self.place < to {
            self.save_state(frame, BEHIND, self.so_far())?;
            self.hold.then(Some(Mode::Run));
            return self.play(frame, to);
        }
        let (input, after) = match mem::take(&mut self.moving) {
            true => {
                frame.fast(None)?;
                self.save_state(frame, LAST_MOVE, self.so_far())?;
                let input = if self.keys { Input::Keys } else { Input::Rows };
                (input, self.after)
            }
            false => (Input::Rows, None),
        };
        self.hold.then(after);
        self.arrived(frame, input)
    }

    /// In a hold with the game before the row of the place: the game is in a mode from
    /// there on. In `record` the rows from the place on stay until the game plays one. In
    /// `replay` the agent has them, and where none is left the replay has ended: the mode
    /// stays, and the next update is recorded. A move that went out of step ends in
    /// `replay`, whose line says so: the game is then not where the rows before the place
    /// lead.
    fn arrived(&mut self, frame: &mut Frame<'_>, input: Input) -> io::Result<()> {
        if input == Input::Keys && self.out.is_none() {
            (self.state, self.ended) = (State::Recording, None);
            return Ok(());
        }
        self.onward(frame)
    }

    /// In a hold: has the valid rows from the place on for the agent, up to the row of a
    /// move that is under way, or ends the replay where none is left.
    fn onward(&mut self, frame: &mut Frame<'_>) -> io::Result<()> {
        // A move that is under way goes on to its row.
        let end = if self.moving { self.until } else { usize::MAX };
        let until = self.valid().0.min(end);
        if self.place < until {
            return self.play(frame, until);
        }
        // A replay holds the game where it has no row left to give.
        self.hold.then(None);
        self.resume();
        Ok(())
    }

    /// Has the rows from the place up to a row for the agent's player, which holds the
    /// game after the last of them.
    fn play(&mut self, frame: &mut Frame<'_>, until: usize) -> io::Result<()> {
        let ranges = self.places();
        let records = self.recording.tape(self.place, until);
        let records = records.expect("the valid rows pass the test of a row");
        frame.send(Request::Play { ranges, records })?;
        (self.state, self.until) = (State::Replaying, until);
        Ok(())
    }

    /// The replay has ended at the place. The mode stays `replay` until the game plays an
    /// update, which takes the keyboard's input and is recorded.
    pub(super) fn resume(&mut self) {
        (self.state, self.ended) = (State::Recording, Some(self.place));
    }
}
