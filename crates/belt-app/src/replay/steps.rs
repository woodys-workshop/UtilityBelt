//! The edits of the rows of a recording, with `Undo` and `Redo`.

use std::mem;

use super::{Replay, Stamp, State, Step, Wanted};
use crate::recording::{Recording, test};

impl Replay {
    /// An edit of the recording, which `Undo` takes back. The tool then moves the game to
    /// the first row that has changed, if the game has played it, or has the rows ahead for
    /// the agent again: the game is in `replay`. `Undo` and `Redo` keep the mode. With `on`
    /// the edit belongs to the step of the edit before it, as the later rows of a drag:
    /// `Undo` takes both back at once. The edit before it is one that changed a row.
    pub fn edit(
        &mut self,
        change: impl FnOnce(&mut Recording) -> Result<(), String>,
        on: bool,
    ) -> Result<(), String> {
        let mut before = self.recording.rows.clone();
        change(&mut self.recording)?;
        let rows = &self.recording.rows;
        let same = before.iter().zip(rows).take_while(|(old, new)| old == new);
        let first = same.count();
        if first == before.len().max(rows.len()) {
            return Ok(());
        }
        // The rows from the edit on are no record of a visit any more. What ends the
        // valid rows there is a row that no replay can play.
        let unplayable = |(row, input)| Some((row, test(input).err()?));
        let unplayable = rows.iter().enumerate().find_map(unplayable);
        self.note(Stamp::Changed(first));
        let marked = self.marked.clone().filter(|(row, _)| *row < first);
        let marked = mem::replace(&mut self.marked, marked.or(unplayable));
        match self.undone.last_mut().filter(|_| on) {
            // The step of the edit before has the rows from its row on as they were.
            Some(step) if first < step.first => {
                let earlier = before.drain(first..step.first.min(before.len()));
                step.rows.splice(..0, earlier);
                step.first = first;
            }
            Some(_) => {}
            None => {
                let rows = before.split_off(first.min(before.len()));
                self.did(Step {
                    first,
                    rows,
                    marked,
                    ended: false,
                });
            }
        }
        if self.state != State::Off {
            // An edit that still waits for its hold can have changed an earlier row.
            let first = match self.wanted {
                Some(Wanted::Again(row)) => row.min(first),
                _ => first,
            };
            self.want(Some(Wanted::Again(first)));
        }
        Ok(())
    }

    /// Keeps a change of the rows for `Undo`, and the newest changes of a million rows in
    /// all. What `Redo` had is of rows that are no more.
    pub(super) fn did(&mut self, step: Step) {
        self.undone.push(step);
        self.redone.clear();
        let mut rows = 0;
        let kept = |step: &&Step| {
            rows += step.rows.len();
            rows <= 1_000_000
        };
        let kept = self.undone.iter().rev().take_while(kept).count();
        self.undone.drain(..self.undone.len() - kept);
    }

    /// Takes back the last change of the rows: a change of the editor, the rows that a
    /// rerecord replaced, the rows that a save state brought, and the rows that the game
    /// recorded where a replay had ended. False without one.
    pub fn undo(&mut self) -> bool {
        self.turned(false)
    }

    /// Makes the change again that `Undo` took back last. False without one.
    pub fn redo(&mut self) -> bool {
        self.turned(true)
    }

    /// How many changes of the rows `Undo` can take back, and how many `Redo` can make again.
    pub fn steps(&self) -> (usize, usize) {
        (self.undone.len(), self.redone.len())
    }

    fn turned(&mut self, redo: bool) -> bool {
        let steps = if redo { &self.redone } else { &self.undone };
        let step = !steps.is_empty();
        if step && self.state == State::Off {
            self.turn(redo);
        } else if step {
            // The rows change in a hold: a game that runs would play the rows of before
            // against the check values of after.
            self.want(Some(Wanted::Turn(redo)));
        }
        step
    }

    /// Swaps the rows of the last step with those of the recording, from the first changed
    /// row on. Returns that row, and whether `Undo` has taken back what the game recorded
    /// where a replay had ended.
    pub(super) fn turn(&mut self, redo: bool) -> Option<(usize, bool)> {
        let (from, to) = match redo {
            true => (&mut self.redone, &mut self.undone),
            false => (&mut self.undone, &mut self.redone),
        };
        let Step {
            first,
            rows,
            marked,
            ended,
        } = from.pop()?;
        let first = first.min(self.recording.rows.len());
        to.push(Step {
            first,
            rows: self.recording.rows.split_off(first),
            marked: mem::replace(&mut self.marked, marked),
            ended,
        });
        self.recording.rows.extend(rows);
        self.note(Stamp::Changed(first));
        Some((first, ended && !redo))
    }
}
