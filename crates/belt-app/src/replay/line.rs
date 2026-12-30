//! The status line of the recording tool, and with it every text that the tool shows of
//! the game and of the recording.

use super::{Mark, Replay, State, UNSEEN, Wanted};
use crate::world::LEVELS;

/// What an update takes of the game's address space, in KiB.
const UPDATE_KIB: usize = 16;
/// What the status line begins with and the control of recording reads while recording is
/// on and the game is not on the recording: where the tool waits for a level start, and
/// elsewhere.
const NOT_YET: &str = "Not recording yet";
const NOT: &str = "Not recording";

impl Replay {
    /// The first sentence of the status line as of the last frame of a game, for the top
    /// bar.
    pub fn headline(&self) -> &str {
        self.status.split(". ").next().unwrap_or_default()
    }

    /// The row at which the replay that the status line is about went out of step.
    pub fn out_of_step(&self) -> Option<usize> {
        let replayed = self.state == State::Replaying || self.ended();
        let (row, _) = self.out.filter(|_| replayed && self.notice.is_empty())?;
        Some(row)
    }

    /// Whether the status line has the color of a warning, and the top bar with it: a
    /// replay is out of step, or recording is on and the game is not on the recording.
    pub fn warns(&self) -> bool {
        self.out_of_step().is_some() || self.on && self.input().is_none()
    }

    /// What the control of recording reads while recording is on, and whether in the
    /// color of a warning, which it has while the game is not on the recording.
    pub(super) fn caption(&self) -> (&'static str, bool) {
        match self.input() {
            Some(_) => ("Recording is on", false),
            None if self.waiting().is_some() || self.waits_for_a_level_start() => (NOT_YET, true),
            None => (NOT, true),
        }
    }

    /// While recording is on and waits for a level start, whose visit it then records:
    /// what the user does for that. The game is on no recording, the window's does not
    /// stay at a level start, and no replay or move waits.
    pub(super) fn waiting(&self) -> Option<&'static str> {
        let waits = self.on && self.state == State::Off && self.wanted.is_none();
        match self.unrecorded.as_str() {
            _ if !waits || self.stays() => None,
            // A level that is played has passed its start.
            UNSEEN => Some("leave the level and enter it again"),
            "" if self.hold.inside() => Some("leave the level and enter it again"),
            "" => Some("enter a level"),
            _ => None,
        }
    }

    /// The status line.
    pub(super) fn line(&self) -> String {
        if !self.notice.is_empty() {
            return capital(&self.notice);
        }
        let level = level(self.recording.header.level_file);
        let (place, rows, valid) = (self.place, self.recording.rows.len(), self.valid().0);
        // Where a replay of the recording ends, and where the game left what its rows give.
        let ends = |mark: Option<&Mark>| match mark {
            Some((row, reason)) => format!(". A replay ends before update {}: {reason}", row + 1),
            None => String::new(),
        };
        let left = |mark: Option<&Mark>| match mark {
            Some(mark) => format!(". {}", capital(&told(mark))),
            None => String::new(),
        };
        let (marked, off) = (self.marked.as_ref(), self.off.as_ref());
        // Why the visit that the game is in is not recorded, which a wait has behind it.
        let unrecorded = format!("This visit is not recorded: {}", self.unrecorded);
        let visit = match self.unrecorded.as_str() {
            "" => String::new(),
            _ => format!(". {unrecorded}"),
        };
        // The rows from the place on, which the next update of a game that records replaces.
        let (of, replaces) = match rows.saturating_sub(place) {
            0 => (String::new(), String::new()),
            1 => (format!(" of {rows}"), "the row".into()),
            ahead => (format!(" of {rows}"), format!("the {ahead} rows")),
        };
        let replaces = match replaces.as_str() {
            "" => replaces,
            rows => format!(". The next update replaces {rows} after it"),
        };
        match (self.state, self.wanted) {
            // Without a save state to begin at, also in a visit that is under way.
            (state, Some(Wanted::Go { row, hold, .. }))
                if state == State::Off || self.hold.for_level_start() =>
            {
                if hold == Some(true) && row < valid {
                    format!("Enter {level} to go to update {}{visit}", row + 1)
                } else {
                    format!("Enter {level} to replay{visit}")
                }
            }
            (State::Recording, _) if !self.ended() => {
                let rerecords = match self.recording.header.rerecords {
                    0 => String::new(),
                    1 => ", 1 rerecord".into(),
                    count => format!(", {count} rerecords"),
                };
                // The way back to before a marked row that the game has played.
                let mark = marked.or(off);
                let back = match mark {
                    Some((row, _)) if *row < place => {
                        ". Go to end brings the game back to before it"
                    }
                    _ => "",
                };
                let mark = ends(mark);
                format!("Recording {level}: update {place}{of}{rerecords}{replaces}{mark}{back}")
            }
            // A replay, and one that has ended where the game is, until the game plays on.
            (State::Recording | State::Replaying, _) => {
                let step = match (self.out, self.unchecked) {
                    (Some((row, value)), _) => {
                        format!("out of step since update {}: {value}", row + 1)
                    }
                    (None, Some(row)) => format!("not checked from update {} on", row + 1),
                    (None, None) => "in step".into(),
                };
                if self.state == State::Replaying {
                    // A move ends at its row, and a replay with the valid rows.
                    let (what, end) = if self.moving {
                        ("Moving", self.to)
                    } else {
                        ("Replaying", valid)
                    };
                    format!("{what}: update {place} of {end}, {step}{}", left(off))
                } else {
                    let mark = if off.is_some() {
                        left(off)
                    } else {
                        ends(marked)
                    };
                    // What the next update does: its row goes behind the last row that the
                    // replay played, in the place of the rows that a mark has left there.
                    let next = match replaces.as_str() {
                        "" => ". The game records from here",
                        replaces => replaces,
                    };
                    format!("Replay ended at update {place} of {valid}, {step}{next}{mark}")
                }
            }
            // That recording is off, waits for a level start or is not on the recording,
            // the recording of the window, and why the visit that the game is in is not
            // recorded.
            (State::Off, _) => {
                let waiting = self.waiting();
                let mut lines = vec![match waiting {
                    Some(what) => format!("{NOT_YET}: {what}"),
                    None if self.on => NOT.into(),
                    None => "Recording is off".into(),
                }];
                if rows > 0 {
                    let name = match self.name.as_str() {
                        "" => String::new(),
                        name => format!("{name}: "),
                    };
                    let (memory, marked) = (valid * UPDATE_KIB / 1024, ends(marked));
                    lines.push(format!(
                        "{name}{level}, {rows} updates, about {memory} MiB to replay{marked}"
                    ));
                }
                if waiting.is_none() && !self.unrecorded.is_empty() {
                    lines.push(unrecorded);
                }
                lines.join(". ")
            }
        }
    }
}

/// What a mark says of the states behind it.
pub(super) fn told((row, reason): &Mark) -> String {
    format!("not a valid state from update {} on: {reason}", row + 1)
}

/// A message as a line of the window, which begins with a capital.
pub fn capital(message: &str) -> String {
    let mut letters = message.chars();
    let first = letters.next().map(|first| first.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}

/// The name of the level with a level file.
pub(super) fn level(file: i32) -> &'static str {
    let level = LEVELS.iter().find(|level| level.1 == file);
    level.map_or("the level", |level| level.0)
}
