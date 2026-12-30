//! Game memory for the window. The panels ask for ranges while they draw and get the bytes
//! of the last read. What they asked for is read once per frame, with one request. The
//! requests that the tools made while they drew are sent before it.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io;

use belt_protocol::{Macros, Reply, Request, Status};

use crate::cli;
use crate::collision_view::View;
use crate::link::{Link, failure, unreadable};
use crate::world::READING;

/// An address and a length.
type Range = (u32, u32);

/// A request of the tools, as far as the recording tool tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    /// A save into a slot, a restore of one, and the drop of one.
    Save(u8),
    Restore(u8),
    Drop(u8),
    /// A write that freezes nothing, and a patch of the game's code. A frozen value is in
    /// `Memory::frozen` while it lasts, and the places of a patch are in `Memory::patch`.
    Write,
    Other,
}

#[derive(Default)]
pub struct Memory {
    /// The ranges asked for since the last read.
    wanted: RefCell<BTreeSet<Range>>,
    /// The ranges of the last read, each with its bytes or the reason why it has none.
    ranges: BTreeMap<Range, Result<Vec<u8>, String>>,
    /// The requests of the tools since the last read.
    requests: RefCell<Vec<Request>>,
    /// The requests that the last read sent, each with what the game answered.
    sent: Vec<(Sent, Result<Status, String>)>,
    /// The status in the reply to the last read that had one.
    pub status: Option<Status>,
    /// The frozen values that the game holds for this connection: by address, their bytes.
    pub frozen: BTreeMap<u32, Vec<u8>>,
    /// The places of the game's code that the game patches for this connection, each with
    /// its bytes: those of the last `Patch` that it accepted.
    pub patch: Vec<(u32, Vec<u8>)>,
    /// The clearance of the shadow boxes that the game marks for this connection, whether
    /// it leaves out the corners that Buzz cannot use, and whether it lets go of Jump after
    /// a hit: those of the last `ShadowBoxes` that it accepted, or nothing while it marks
    /// none.
    pub shadow_boxes: Option<(u32, bool, bool)>,
    /// The parts of the collision view that the game draws for this connection: those of
    /// the last `CollisionView` that it accepted, or nothing while it draws none.
    pub collision_view: Option<View>,
    /// The macros that the game has on for this connection: the last `Macros` that it
    /// accepted, or nothing while it has none on.
    pub macros: Option<Macros>,
    /// Why the game refused a request of the tools, until it accepts later ones.
    pub refused: Option<String>,
}

impl Memory {
    /// The bytes of a range as of the last read, or why there are none. The range becomes
    /// part of the next read. The reason is empty for a range that the last read did not
    /// hold: its bytes arrive with the next frame.
    pub fn get(&self, address: u32, length: u32) -> Result<&[u8], &str> {
        self.want(address, length);
        self.last(address, length)
    }

    /// Asks for a range once: it is part of the next read and of none after it.
    pub fn want(&self, address: u32, length: u32) {
        self.wanted.borrow_mut().insert((address, length));
    }

    /// The bytes of a range as of the last read, or why there are none, without asking for
    /// the range again. The reason is empty for a range that the last read did not hold.
    pub fn last(&self, address: u32, length: u32) -> Result<&[u8], &str> {
        match self.ranges.get(&(address, length)) {
            Some(bytes) => bytes.as_deref().map_err(String::as_str),
            None => Err(""),
        }
    }

    /// Sends a request other than a read to the game, before the next read. What it changes
    /// shows in `status` and `frozen`, and `refused` says why the game refused it.
    pub fn send(&self, request: Request) {
        self.requests.borrow_mut().push(request);
    }

    /// Sends a write that freezes nothing.
    pub fn write(&self, ranges: Vec<(u32, Vec<u8>)>) {
        let freeze = false;
        self.send(Request::Write { ranges, freeze });
    }

    /// The places that the game patches once it has the requests that wait for the next
    /// read: those of the last `Patch` among them, or else those of `patch`.
    pub fn patched(&self) -> Vec<(u32, Vec<u8>)> {
        let requests = self.requests.borrow();
        let waiting = requests.iter().rev().find_map(|request| match request {
            Request::Patch { places } => Some(places.clone()),
            _ => None,
        });
        waiting.unwrap_or_else(|| self.patch.clone())
    }

    /// The parts of the collision view that the game draws once it has the requests that
    /// wait for the next read: those of the last `CollisionView` among them, or else
    /// those of `collision_view`.
    pub fn viewed(&self) -> Option<View> {
        let requests = self.requests.borrow();
        let waiting = requests.iter().rev().find_map(|request| match request {
            Request::CollisionView(request) => Some(request.map(|request| request.parts)),
            _ => None,
        });
        waiting.unwrap_or(self.collision_view)
    }

    /// The macros that the game has on once it has the requests that wait for the next
    /// read: those of the last `Macros` among them, or else those of `macros`.
    pub fn asked_macros(&self) -> Option<Macros> {
        let requests = self.requests.borrow();
        let waiting = requests.iter().rev().find_map(|request| match request {
            Request::Macros(request) => Some(*request),
            _ => None,
        });
        waiting.unwrap_or(self.macros)
    }

    /// Whether a write that waits for the next read has a range at an address: what the
    /// game holds there once it has the write is on its way.
    pub fn writing(&self, address: u32) -> bool {
        let begins = |request: &Request| match request {
            Request::Write { ranges, .. } => ranges.iter().any(|range| range.0 == address),
            _ => false,
        };
        self.requests.borrow().iter().any(begins)
    }

    /// The requests of the tools that the last read sent, in their order, each with the
    /// status of its reply or with the agent's refusal.
    pub fn sent(&self) -> &[(Sent, Result<Status, String>)] {
        &self.sent
    }

    /// The game has accepted a request: `frozen`, `patch`, `shadow_boxes`, `collision_view`
    /// and `macros` are what it does for this connection from that request on. `read` calls
    /// this for the requests of the tools, and the connection of the command line for
    /// those of its commands.
    pub fn accepted(&mut self, request: &Request) {
        match request {
            Request::Write {
                ranges,
                freeze: true,
            } => self.frozen.extend(ranges.iter().cloned()),
            Request::Unfreeze { address } => drop(self.frozen.remove(address)),
            Request::Patch { places } => self.patch.clone_from(places),
            Request::ShadowBoxes(request) => {
                self.shadow_boxes =
                    request.map(|request| (request.clearance, request.hide, request.buffer_jump));
            }
            Request::CollisionView(request) => {
                self.collision_view = request.map(|request| request.parts);
            }
            Request::Macros(request) => self.macros = *request,
            _ => {}
        }
    }

    /// Sends the requests of the tools and reads the ranges asked for, both since the last
    /// call. An error means that the link is broken.
    pub fn read(&mut self, link: &mut dyn Link) -> io::Result<()> {
        let mut requests = self.requests.take();
        if !requests.is_empty() {
            self.refused = None;
        }
        // A tool makes a write from the bytes of the last read, so the game has to get it
        // before a change of mode lets an update run.
        requests.sort_by_key(|request| matches!(request, Request::SetMode(_)));
        self.sent.clear();
        for request in requests {
            let sent = match request {
                Request::Save { slot, .. } => Sent::Save(slot),
                Request::Restore { slot } => Sent::Restore(slot),
                Request::Drop { slot } => Sent::Drop(slot),
                Request::Write { freeze: false, .. } | Request::Patch { .. } => Sent::Write,
                _ => Sent::Other,
            };
            let status = match link.request(&request)? {
                Reply::Done(status) => {
                    self.accepted(&request);
                    Ok(status)
                }
                reply => Err(failure(reply).to_string()),
            };
            if let Err(reason) = &status {
                self.refused = Some(reason.clone());
            }
            self.sent.push((sent, status));
        }

        let wanted = Vec::from_iter(self.wanted.take());
        let ranges = wanted.clone();
        self.ranges = match link.request(&Request::Read { ranges })? {
            Reply::Data { status, ranges } => {
                self.status = Some(status);
                let ranges = wanted.into_iter().zip(ranges);
                ranges
                    .map(|(range, bytes)| (range, bytes.ok_or_else(|| unreadable(range))))
                    .collect()
            }
            // The game refuses a read as a whole, as it does when the reply would be too long.
            reply => {
                let reason = failure(reply).to_string();
                let ranges = wanted.into_iter();
                ranges.map(|range| (range, Err(reason.clone()))).collect()
            }
        };
        Ok(())
    }

    /// Asks a tool for what it makes of the last read, and reads again while its reason
    /// is that bytes are on their way: the empty reason of `get`, or that of the level
    /// state. A command has its answer this way, where the window has its frames.
    pub fn until<T>(
        &mut self,
        link: &mut dyn Link,
        mut ask: impl FnMut(&Self) -> Result<T, String>,
    ) -> cli::Result<T> {
        loop {
            match ask(self) {
                Err(reason) if reason.is_empty() || reason == READING => self.read(link)?,
                answer => return Ok(answer?),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use belt_protocol::{Mode, Part};

    use super::*;
    use crate::link::tests::status;
    use crate::model::tests::us;

    /// A game that refuses writes at address 0 and keeps the requests that it gets.
    #[derive(Default)]
    struct Game(Vec<Request>);

    impl Link for Game {
        fn request(&mut self, request: &Request) -> io::Result<Reply> {
            self.0.push(request.clone());
            let status = Status {
                mode: Mode::Hold,
                ..status(7)
            };
            Ok(match request {
                Request::Write { ranges, .. } if ranges.iter().any(|range| range.0 == 0) => {
                    Reply::Error("cannot write".into())
                }
                // Every range reads as zeros.
                Request::Read { ranges } => Reply::Data {
                    status,
                    ranges: Vec::from_iter(
                        ranges.iter().map(|range| Some(vec![0; range.1 as usize])),
                    ),
                },
                _ => Reply::Done(status),
            })
        }
    }

    /// A write of one byte at each address.
    fn write(addresses: &[u32], freeze: bool) -> Request {
        let ranges = addresses.iter().map(|&address| (address, vec![1]));
        Request::Write {
            ranges: ranges.collect(),
            freeze,
        }
    }

    #[test]
    fn frozen_values_follow_the_replies() {
        let (mut memory, mut game) = (Memory::default(), Game::default());
        memory.send(write(&[8, 12], true));
        memory.send(write(&[16, 0], true));
        memory.send(write(&[4], false));
        memory.read(&mut game).unwrap();
        assert_eq!(memory.frozen, BTreeMap::from([(8, vec![1]), (12, vec![1])]));
        assert_eq!(memory.refused.as_deref(), Some("cannot write"));
        assert_eq!(memory.status.map(|status| status.updates), Some(7));

        // The reason stays until the game accepts later requests.
        memory.read(&mut game).unwrap();
        assert!(memory.refused.is_some());
        memory.send(Request::Unfreeze { address: 8 });
        memory.read(&mut game).unwrap();
        assert_eq!(memory.frozen, BTreeMap::from([(12, vec![1])]));
        assert!(memory.refused.is_none());
    }

    #[test]
    fn the_requests_that_a_read_sent() {
        let (mut memory, mut game) = (Memory::default(), Game::default());
        memory.send(Request::SetMode(Mode::Hold));
        memory.send(Request::Restore { slot: 3 });
        memory.send(write(&[8], false));
        memory.send(write(&[8], true));
        memory.send(write(&[0], false));
        let places = vec![(20, vec![1])];
        memory.send(Request::Patch {
            places: places.clone(),
        });
        memory.send(Request::Drop { slot: 3 });
        let boxes = crate::shadow_boxes::request(&us(), 2000, true, true).ok();
        memory.send(Request::ShadowBoxes(boxes));
        let view = [
            Part::InPlace,
            Part::Off,
            Part::Off,
            Part::Over,
            Part::InPlace,
            Part::Over,
        ];
        let request = crate::collision_view::request(&us(), view).ok();
        memory.send(Request::CollisionView(request));
        // A patch that waits for the read is what the game patches next, and a collision
        // view that waits is what it draws next.
        assert!(memory.patch.is_empty() && memory.collision_view.is_none());
        assert_eq!(
            (memory.patched(), memory.viewed()),
            (places.clone(), Some(view))
        );
        memory.read(&mut game).unwrap();
        assert_eq!(
            (memory.patched(), memory.viewed()),
            (places.clone(), Some(view))
        );
        let status = memory.status.unwrap();
        // A write that freezes is none of the writes: its value shows in `frozen`. A patch
        // is one, and its places show in `patch`. The shadow boxes are none, and their
        // clearance, their `hide` and their `buffer_jump` show in `shadow_boxes`. The
        // collision view is none, and its parts show in `collision_view`.
        let sent = [
            (Sent::Restore(3), Ok(status)),
            (Sent::Write, Ok(status)),
            (Sent::Other, Ok(status)),
            (Sent::Write, Err("cannot write".into())),
            (Sent::Write, Ok(status)),
            (Sent::Drop(3), Ok(status)),
            (Sent::Other, Ok(status)),
            (Sent::Other, Ok(status)),
            (Sent::Other, Ok(status)),
        ];
        assert_eq!(memory.sent(), sent);
        assert_eq!(memory.patch, places);
        assert_eq!(memory.shadow_boxes, Some((2000, true, true)));
        assert_eq!(memory.collision_view, Some(view));
        // They are those of the last read alone.
        memory.read(&mut game).unwrap();
        assert!(memory.sent().is_empty());
        // A view that ends is no view from the request on.
        memory.send(Request::CollisionView(None));
        assert_eq!((memory.viewed(), memory.collision_view), (None, Some(view)));
        memory.read(&mut game).unwrap();
        assert_eq!(memory.collision_view, None);
    }

    #[test]
    fn a_range_asked_for_once() {
        let (mut memory, mut game) = (Memory::default(), Game::default());
        memory.want(8, 2);
        assert_eq!(memory.get(16, 1), Err(""));
        memory.read(&mut game).unwrap();
        // Its bytes are there with the next frame, and looking at them does not ask again.
        assert_eq!(memory.last(8, 2), Ok(&[0, 0][..]));
        assert_eq!(memory.get(16, 1), Ok(&[0][..]));
        memory.read(&mut game).unwrap();
        assert_eq!(memory.last(8, 2), Err(""));
        let read = |ranges| Request::Read { ranges };
        assert_eq!(game.0, [read(vec![(8, 2), (16, 1)]), read(vec![(16, 1)])]);
    }

    #[test]
    fn modes_are_set_after_the_writes() {
        let (mut memory, mut game) = (Memory::default(), Game::default());
        let (step, run) = (Mode::Step(1), Mode::Run);
        memory.send(Request::SetMode(step));
        memory.send(write(&[8], true));
        memory.send(Request::SetMode(run));
        memory.send(write(&[4], false));
        memory.read(&mut game).unwrap();
        let sent = [
            write(&[8], true),
            write(&[4], false),
            Request::SetMode(step),
            Request::SetMode(run),
            Request::Read { ranges: vec![] },
        ];
        assert_eq!(game.0, sent);
    }
}
