//! The game's hold as the recording tool uses it. The tool does its work on the game between
//! two updates, in a hold: one that it finds, as a user's, or one that it asks the game for
//! and lets go of when the work is done. A hold that is asked for in a level comes before
//! the next update, and the tool asks for one when something is wanted. A hold that is
//! asked for outside a level comes before the first update of the level that the game
//! enters: the tool asks for that one in advanced mode, where it saves the state of every
//! level start, and for what is wanted. Every change of what the tool waits for is in this
//! file.

use std::mem;

use belt_protocol::{Mode, Status};

/// What the tool waits for.
#[derive(Clone, Copy, Default)]
enum Waits {
    /// Nothing. A hold of the game is not the tool's.
    #[default]
    Nothing,
    /// The start of the recording's level, with the game running: what is wanted begins
    /// there, because no save state leads to its row. With a mode, the game has a hold of
    /// the tool's own until the end of the frame, and then gets that mode.
    LevelStart(Option<Mode>),
    /// A hold that the tool has asked for where no update runs: it comes before the first
    /// update of the level, or of the attract demo, that the game enters. The game gets
    /// the mode when the tool lets go.
    FirstUpdate(Mode),
    /// A hold in a level for what is wanted, until that is done: one that the tool has
    /// asked for, which comes before the next update, or one that the tool found and ends.
    /// The game gets the mode when the tool lets go.
    NextUpdate(Mode),
}

/// Where the game is, by the frames' reads.
#[derive(Clone, Copy)]
enum Game {
    /// Outside the loop of a level's updates, where no update runs, for this many frames in
    /// a row that found it outside its pause menu too: two at most. A connection that has
    /// had no update yet takes the game for outside the loop, and the second such frame
    /// tells that from the moment in which the game's pause menu has closed.
    Outside(u8),
    /// Inside the loop: from a synchronised reply on, until a level transition whose timer
    /// has run out. A reply inside the loop can lack an update to wait for: one can take
    /// longer than the agent waits, as the first one after a hold of some seconds does.
    Inside,
}

impl Default for Game {
    fn default() -> Self {
        Self::Outside(0)
    }
}

/// The game's hold as the tool has it: what the tool waits for, where the game is, and
/// what the tool has seen of the start of the visit.
#[derive(Default)]
pub(super) struct Hold {
    waits: Waits,
    game: Game,
    /// The mode in which the game goes on after a hold of the tool's own, if the mode Hold
    /// of the frame's read was such a hold.
    own: Option<Mode>,
    /// Whether the game is before the first update of a visit, as the tool has seen it in a
    /// hold or by a restore: the record of that update has the marks of a level start and
    /// begins no visit.
    first: bool,
}

impl Hold {
    /// The mode in which the game goes on after a hold of the tool's own, if the mode Hold
    /// of the frame's read was such a hold, which ends with the tool's work: the top bar
    /// then has no `Held`, and the Frame control panel has this mode.
    pub(super) fn own(&self) -> Option<Mode> {
        self.own
    }

    /// Whether the game is inside the loop of a level's updates, by the frames' reads.
    pub(super) fn inside(&self) -> bool {
        matches!(self.game, Game::Inside)
    }

    /// Whether the tool has a hold of the game, or has asked for one, and has not let go.
    pub(super) fn asked(&self) -> bool {
        self.after().is_some()
    }

    /// Whether the tool waits for the hold before a first update.
    pub(super) fn for_first_update(&self) -> bool {
        matches!(self.waits, Waits::FirstUpdate(_))
    }

    /// Whether what is wanted waits for the start of its level.
    pub(super) fn for_level_start(&self) -> bool {
        matches!(self.waits, Waits::LevelStart(_))
    }

    /// The mode in which the game goes on after a hold of the tool's own. Nothing where the
    /// game stays held then, or the hold is not the tool's.
    pub(super) fn onward(&self) -> Option<Mode> {
        self.after().filter(|after| *after != Mode::Hold)
    }

    /// The mode that the game gets after a hold of the tool's own.
    fn after(&self) -> Option<Mode> {
        match self.waits {
            Waits::FirstUpdate(after) | Waits::NextUpdate(after) => Some(after),
            _ => None,
        }
    }

    /// The frame's read: where the game is. `left` says that the game has left the loop of
    /// a level's updates, and `paused` that it is in its pause menu.
    pub(super) fn look(&mut self, synced: bool, left: bool, paused: bool) {
        self.game = match self.game {
            _ if synced => Game::Inside,
            Game::Inside if !left => Game::Inside,
            _ if paused => Game::Outside(0),
            Game::Inside => Game::Outside(1),
            Game::Outside(frames) => Game::Outside((frames + 1).min(2)),
        };
    }

    /// Once per frame, after `look`: the hold that the tool needs, by the status of the
    /// frame's read, the mode of the app, and whether something is wanted. True where the
    /// tool has to ask the game for a hold now, which it does once for each one that it
    /// needs. The game gets the mode of that status back when the tool lets go.
    pub(super) fn ask(&mut self, status: Status, advanced: bool, wanted: bool) -> bool {
        self.own = self.onward();
        let (idle, outside) = match self.game {
            Game::Outside(frames) => (frames > 0, frames == 2),
            Game::Inside => (false, false),
        };
        // A hold of the tool's own stands while the game's mode is Hold. One that something
        // else has ended is asked for again.
        let after = self.after().filter(|_| status.mode == Mode::Hold);
        // Outside a level a hold comes before the first update of the level that the game
        // enters. The tool needs that one in advanced mode, and for what is wanted.
        let first = match self.waits {
            _ if outside => advanced || wanted,
            Waits::FirstUpdate(_) => true,
            _ => false,
        };
        // In a level it needs one for what is wanted, unless that waits for a level start.
        let needed = first || (wanted && !self.for_level_start());
        let held = status.synced && status.mode == Mode::Hold;
        let ask = needed && after.is_none() && !held;
        self.waits = match after.or(ask.then_some(status.mode)) {
            // A hold that is asked for where no update runs comes before a first update.
            Some(after) if first || (ask && idle) => Waits::FirstUpdate(after),
            Some(after) => Waits::NextUpdate(after),
            None if wanted && self.for_level_start() => Waits::LevelStart(None),
            None => Waits::Nothing,
        };
        ask
    }

    /// The action `hold` while the game's hold is the tool's own: the game then stays held
    /// when the tool lets go. False otherwise.
    pub(super) fn keep(&mut self) -> bool {
        let own = self.onward().is_some();
        if own {
            self.then(Some(Mode::Hold));
        }
        own
    }

    /// The hold before a first update has come, and the tool has seen what the game has
    /// entered: from here on the hold is one in a level.
    pub(super) fn entered(&mut self) {
        if let Waits::FirstUpdate(after) = self.waits {
            self.waits = Waits::NextUpdate(after);
        }
    }

    /// In a hold: what the game does when the tool lets go. With a mode it gets that mode,
    /// also where the tool found the hold. Without one it stays held, and the hold is not
    /// the tool's.
    pub(super) fn then(&mut self, mode: Option<Mode>) {
        self.waits = match (self.waits, mode) {
            (Waits::FirstUpdate(_), Some(mode)) => Waits::FirstUpdate(mode),
            (_, Some(mode)) => Waits::NextUpdate(mode),
            (_, None) => Waits::Nothing,
        };
    }

    /// In a hold: what is wanted needs the start of its level, which no save state leads
    /// to. The game runs on until then: a hold of the tool's own in a level ends with the
    /// frame.
    pub(super) fn wait_for_level_start(&mut self) {
        self.waits = match self.waits {
            Waits::Nothing => Waits::LevelStart(None),
            Waits::NextUpdate(after) => Waits::LevelStart(Some(after)),
            waits => waits,
        };
    }

    /// What is wanted is another thing, or nothing: it does not wait for a level start.
    pub(super) fn wait_no_more(&mut self) {
        self.waits = match self.waits {
            Waits::LevelStart(None) => Waits::Nothing,
            Waits::LevelStart(Some(after)) => Waits::NextUpdate(after),
            waits => waits,
        };
    }

    /// At the end of a frame: the tool lets go of a hold of its own that nothing needs any
    /// more. What is wanted needs it until it is done or waits for a level start, and a
    /// hold before a first update is needed until it has come. Returns the mode that the
    /// game gets.
    pub(super) fn let_go(&mut self, wanted: bool) -> Option<Mode> {
        let (waits, after) = match self.waits {
            Waits::NextUpdate(after) if !wanted => (Waits::Nothing, after),
            Waits::LevelStart(Some(after)) => (Waits::LevelStart(None), after),
            _ => return None,
        };
        self.waits = waits;
        Some(after)
    }

    /// Whether the game is before the first update of a visit, as the tool has seen it in
    /// a hold or by a restore. It is not after a restore of a later state, or once the game
    /// has left the level.
    pub(super) fn at_start(&mut self, first: bool) {
        self.first = first;
    }

    /// Whether the next record is that of the first update of a visit whose start the tool
    /// has seen. True once: the records after it are of later updates.
    pub(super) fn first_record(&mut self) -> bool {
        mem::take(&mut self.first)
    }
}
