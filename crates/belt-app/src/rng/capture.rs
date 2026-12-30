//! The capture of the random log: the places of the game's code that write the random
//! cursor, the request that turns the agent's log on, and the events taken from the agent.
//!
//! The game has no random function: its code reads the byte at the random cursor in place
//! and writes the cursor back. The capture finds the instructions that write the cursor in
//! the code of the connected game, has the agent put a probe on each of them, and takes
//! the events of the probes out of the game. `data/readers.json` has the stack depth of
//! each instruction and the calls that lead to it.

use std::collections::BTreeMap;
use std::io;

use belt_data::{Call, CursorWrite, readers};
use belt_protocol::{RandomEvent, RandomLog, RandomWrite, Reply, Request, Status};

use crate::link::{self, Link, failure};
use crate::model::Model;

/// How many instructions of the game's code name the random cursor, in every executable:
/// those that load it, that store a register in it, that add one to it, that store the
/// start of the random table in it, and those of another form.
const NAMED: [usize; 5] = [300, 244, 2, 4, 0];

/// The globals that hold the random cursor and the random table.
const RANDOM_CURSOR: &str = "g_randDatBufferPtr";
const RANDOM_TABLE: &str = "g_randDatBuffer";
/// The call whose first argument is the actor that the game updates: the function that
/// holds it, and the offset of the call instruction there.
const ACTOR_CALL: (&str, u32) = ("Toy2::Game::UpdateActors", 0x22B);
/// Where three words of the update function's frame are, from the game's stack pointer at
/// the hooked call. `Names::phase` reads the phase of a write from them.
const SLOTS: [i32; 3] = [-16, -20, -24];

/// The bytes of the executable's header that the capture reads: its first page.
const HEADER: u32 = 0x1000;

/// An event of the log, as the capture hands it on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The game could not deliver so many events before the one that follows. 0 where it
    /// could not say how many: it had no memory for a reply.
    Lost(u32),
    /// An event of the game's log. The number of an update is that of its record on the
    /// tape, and a write is of the random cursor.
    Game(RandomEvent),
}

/// What the log needs of a build, at its addresses there. An entry of the readers file
/// whose function the build's table lacks has no place.
#[derive(Clone)]
pub struct Places {
    pub cursor: u32,
    pub table: u32,
    /// The call instruction of `ACTOR_CALL`.
    pub actor_call: u32,
    /// The writes of the readers file, by the address of the instruction.
    pub writes: BTreeMap<u32, &'static CursorWrite>,
    /// Its calls, by their return address.
    pub calls: BTreeMap<u32, &'static Call>,
}

impl Places {
    /// The places in a build, or the name that its table lacks and a log needs.
    pub fn new(model: &Model) -> Result<Self, String> {
        let place = |function: &str, offset: u32| Some(model.address(function).ok()? + offset);
        let write =
            |write: &'static CursorWrite| Some((place(&write.function, write.offset)?, write));
        let call = |call: &'static Call| Some((place(&call.function, call.returns)?, call));
        Ok(Self {
            cursor: model.address(RANDOM_CURSOR)?,
            table: model.address(RANDOM_TABLE)?,
            actor_call: model.address(ACTOR_CALL.0)? + ACTOR_CALL.1,
            writes: readers().writes.iter().filter_map(write).collect(),
            calls: readers().calls.iter().filter_map(call).collect(),
        })
    }
}

/// The capture of one connection.
pub struct Capture {
    /// The entries of the readers file at their addresses in the game's build.
    places: Places,
    /// Where the game's executable is loaded.
    image: u32,
    /// The request of the log, once the scan of the game's code has passed.
    scanned: Option<RandomLog>,
    state: State,
    /// The game's status when it last switched the log on or off, and none behind an end
    /// that it refused.
    switched: Option<Status>,
}

enum State {
    /// Nothing is asked of the game.
    Off,
    /// The game logs.
    On(Armed),
    /// The log is not on, and why: the game refused it or its end, or the scan did not
    /// pass. `disarm` lets `arm` ask again.
    Refused(String),
    /// The connection has no log from here on, and why.
    Ended(String),
}

/// A log that is on.
pub struct Armed {
    /// How many instructions of the game's code have a probe.
    pub places: usize,
    /// The address and the length of the code that the agent made for the probes, of the
    /// variables of that code and of the ring of the events.
    pub code: (u32, u32),
    pub variables: (u32, u32),
    pub ring: (u32, u32),
    /// The thread of the log's first event.
    thread: Option<u32>,
}

/// Why the capture does not go on: the link is broken, or a reason for the status text,
/// as the game's refusal of a request.
enum Stop {
    Broken(io::Error),
    Refused(String),
}

impl From<io::Error> for Stop {
    fn from(error: io::Error) -> Self {
        Self::Broken(error)
    }
}

impl From<String> for Stop {
    fn from(reason: String) -> Self {
        Self::Refused(reason)
    }
}

/// Sends a request. A refusal of the game is its reason.
fn ask(link: &mut dyn Link, request: &Request) -> Result<Reply, Stop> {
    match link.request(request)? {
        Reply::Error(reason) => Err(Stop::Refused(reason)),
        reply => Ok(reply),
    }
}

/// Has the game end its log and take the jumps of a log out of its code. Returns its
/// status, or why its code keeps the jumps: it then logs on, and nothing takes its events.
fn end(link: &mut dyn Link) -> Result<Option<Status>, Stop> {
    match ask(link, &Request::RandomLog(None)) {
        Ok(Reply::Done(status)) => Ok(Some(status)),
        Ok(_) => Ok(None),
        Err(Stop::Refused(reason)) => Err(Stop::Refused(format!(
            "the game's code keeps the jumps of a log: {reason}"
        ))),
        Err(broken) => Err(broken),
    }
}

/// Where the header of an executable has its code: the offset from the start of the
/// image, and the size. The agent takes the same two numbers for the code.
fn code_of(header: &[u8]) -> Option<(u32, u32)> {
    let field = |at: usize| Some(u32::from_le_bytes(*header.get(at..)?.first_chunk()?));
    // PE format: `e_lfanew` locates the PE header, which holds `SizeOfCode` and `BaseOfCode`.
    let pe = field(0x3C)? as usize;
    Some((field(pe.checked_add(0x2C)?)?, field(pe.checked_add(0x1C)?)?))
}

/// The instructions of the game's code that write the random cursor, each with its
/// length, in the order of their addresses. `code` is the code as it lies at `start`. The
/// game's code names the cursor by its address wherever it loads or writes it. An
/// instruction of another form could be a write that the log would miss, and where
/// another tool has put its own code over an instruction, that one is missing. So the
/// scan fails unless the instructions are as many of each kind as every executable has.
/// In the 14 executables each of them is a whole instruction, which a jump of the agent
/// needs at a write.
fn scan(code: &[u8], start: u32, cursor: u32, table: u32) -> Result<Vec<(u32, u8)>, String> {
    let (needle, mut counts, mut writes) = (cursor.to_le_bytes(), [0; 5], Vec::new());
    let named = code.windows(4).enumerate();
    for (operand, _) in named.filter(|(_, bytes)| *bytes == needle) {
        // The bytes of an instruction in front of the address: two, or one with `eax`.
        let front = |count: usize| code.get(operand.checked_sub(count)?..operand);
        let reset = code.get(operand + 4..operand + 8) == Some(&table.to_le_bytes()[..]);
        // What the instruction does, as its place in `NAMED`, how many bytes it has in
        // front of the address, and its length.
        let (kind, back, length) = match (front(2), front(1)) {
            (Some([0x8B, register]), _) if register & 0xC7 == 0x05 => (0, 2, 6),
            (Some([0x89, register]), _) if register & 0xC7 == 0x05 => (1, 2, 6),
            (Some([0xFF, 0x05]), _) => (2, 2, 6),
            (Some([0xC7, 0x05]), _) if reset => (3, 2, 10),
            (_, Some([0xA1])) => (0, 1, 5),
            (_, Some([0xA3])) => (1, 1, 5),
            _ => (4, 0, 0),
        };
        counts[kind] += 1;
        // A store, an increment and a reset write.
        if (1..4).contains(&kind) {
            writes.push((start.wrapping_add((operand - back) as u32), length));
        }
    }
    if counts != NAMED {
        let [loads, stores, increments, resets, others] = counts;
        return Err(format!(
            "the game's code names the random cursor in {loads} loads, {stores} stores, \
             {increments} increments, {resets} resets and {others} other instructions, where \
             the log knows 300, 244, 2, 4 and 0: another tool has changed the game's code, or \
             the log does not know this executable"
        ));
    }
    Ok(writes)
}

/// Reads the code of the game whose executable is loaded at `image`, finds the
/// instructions that write the random cursor and makes the request of the log. An
/// instruction has the depth that the readers file has for it: none where its function
/// runs before a log can be on, and none where the build's table does not name its
/// function.
fn scan_game(link: &mut dyn Link, places: &Places, image: u32) -> Result<RandomLog, Stop> {
    let (_, header) = link::read(link, image, HEADER)??;
    let Some((offset, size)) = code_of(&header) else {
        return Err(Stop::Refused("cannot read the executable's header".into()));
    };
    let start = image.wrapping_add(offset);
    let (_, code) = link::read(link, start, size)??;
    let writes = scan(&code, start, places.cursor, places.table)?;
    let depth = |at: u32| places.writes.get(&at).and_then(|write| write.depth);
    let writes = writes.iter().map(|&(at, length)| (at, length, depth(at)));
    Ok(RandomLog {
        cursor: places.cursor,
        writes: writes.collect(),
        actor_call: places.actor_call,
        phase_slots: SLOTS,
    })
}

impl Capture {
    /// Resolves the names that the capture needs, for a game whose executable is loaded
    /// at `image`. The error names the one that the build's table lacks.
    pub fn new(model: &Model, image: u32) -> Result<Self, String> {
        Ok(Self {
            places: Places::new(model)?,
            image,
            scanned: None,
            state: State::Off,
            switched: None,
        })
    }

    /// The entries of the readers file at their addresses in the game's build, by which
    /// an event gets its reader and its caller.
    pub fn places(&self) -> &Places {
        &self.places
    }

    /// The log, while it is on.
    pub fn armed(&self) -> Option<&Armed> {
        match &self.state {
            State::On(armed) => Some(armed),
            _ => None,
        }
    }

    /// The game's status when it last switched the log on or off, for the command line.
    pub fn switched(&self) -> Option<Status> {
        self.switched
    }

    /// Why the game does not log though `arm` has asked it to: its refusal or that of
    /// the scan, until `disarm`, or why the connection has no log from here on.
    pub fn refused(&self) -> Option<&str> {
        match &self.state {
            State::Refused(reason) | State::Ended(reason) => Some(reason),
            _ => None,
        }
    }

    /// Has the game log the writes of the random cursor, where it does not log them
    /// and has not refused to. The first call of a connection reads the game's code and
    /// finds the instructions. `refused` has a refusal, and `disarm` lets the next call
    /// ask again.
    pub fn arm(&mut self, link: &mut dyn Link) -> io::Result<()> {
        if let State::Off = self.state {
            self.state = match self.switch_on(link) {
                Ok(armed) => State::On(armed),
                Err(Stop::Refused(reason)) => State::Refused(reason),
                Err(Stop::Broken(error)) => return Err(error),
            };
        }
        Ok(())
    }

    /// Takes the events of a log that is on out of the game, the oldest first. A write
    /// of another thread than that of the events before it ends the log with the event
    /// before it: one set of variables serves every probe, so the game thread alone may
    /// run the instructions.
    pub fn take(&mut self, link: &mut dyn Link) -> io::Result<Vec<Event>> {
        if self.armed().is_none() {
            return Ok(Vec::new());
        }
        let (events, other) = self.events(link)?;
        if let Some(reason) = other {
            if let Err(Stop::Broken(error)) = end(link) {
                return Err(error);
            }
            self.state = State::Ended(reason);
        }
        Ok(events)
    }

    /// Has the game end a log that is on, and returns the events that the game had left
    /// of it. Where the game cannot, `refused` says why until the next call, and the
    /// next `arm` has the game try again. A refusal of `arm` stands no more. Without a
    /// log that is on it sends nothing.
    pub fn disarm(&mut self, link: &mut dyn Link) -> io::Result<Vec<Event>> {
        if let State::Refused(_) = self.state {
            self.state = State::Off;
        }
        if self.armed().is_none() {
            return Ok(Vec::new());
        }
        let (status, kept) = match end(link) {
            Ok(status) => (status, None),
            Err(Stop::Refused(reason)) => (None, Some(reason)),
            Err(Stop::Broken(error)) => return Err(error),
        };
        self.switched = status;
        // The game keeps the events of a log that has ended for one last take.
        let (events, other) = self.events(link)?;
        self.state = match (other, kept) {
            (Some(reason), _) => State::Ended(reason),
            (None, Some(reason)) => State::Refused(reason),
            (None, None) => State::Off,
        };
        Ok(events)
    }

    /// Switches the log on in the game.
    fn switch_on(&mut self, link: &mut dyn Link) -> Result<Armed, Stop> {
        // First the game ends a log that it could not end before, and takes the jumps
        // out of its code that such a log or an earlier connection left: the scan
        // cannot read a jump as a write.
        end(link)?;
        let request = match &mut self.scanned {
            Some(request) => request,
            none => none.insert(scan_game(link, &self.places, self.image)?),
        };
        let request = request.clone();
        let places = request.writes.len();
        let reply = ask(link, &Request::RandomLog(Some(request)))?;
        let Reply::RandomLog {
            status,
            code,
            variables,
            ring,
        } = reply
        else {
            return Err(Stop::Refused(failure(reply).to_string()));
        };
        self.switched = Some(status);
        Ok(Armed {
            places,
            code,
            variables,
            ring,
            thread: None,
        })
    }

    /// Takes the events out of the game. Where another thread than that of the events
    /// before it ran an event, the events up to it and why the log ends.
    fn events(&mut self, link: &mut dyn Link) -> io::Result<(Vec<Event>, Option<String>)> {
        let (lost, taken) = match link.request(&Request::RandomEvents)? {
            Reply::Random { lost, events } => (lost, events),
            // The game had no memory for its reply: the events of the reply are lost.
            _ => return Ok((vec![Event::Lost(0)], None)),
        };
        let mut events = Vec::from_iter((lost != 0).then_some(Event::Lost(lost)));
        for event in taken {
            let thread = match event {
                RandomEvent::Update { thread, .. }
                | RandomEvent::Updated { thread, .. }
                | RandomEvent::Write(RandomWrite { thread, .. }) => thread,
            };
            let first = match &mut self.state {
                State::On(armed) => *armed.thread.get_or_insert(thread),
                _ => thread,
            };
            if thread != first {
                let reason = format!(
                    "the log has ended: the threads {first:#X} and {thread:#X} both wrote \
                     the random cursor, which the log's code in the game is not made for, \
                     so the game can have gone wrong: start it anew"
                );
                return Ok((events, Some(reason)));
            }
            events.push(Event::Game(event));
        }
        Ok((events, None))
    }
}

#[cfg(test)]
pub mod tests {
    use std::mem;

    use belt_data::{Symbol, WriteKind, symbol_tables};
    use belt_features::random::{self, DEEPEST};

    use super::*;
    use crate::link::tests::status;
    use crate::model::tests::us;

    /// Where the US executable is loaded and has its code, its random cursor and its
    /// random table.
    pub const IMAGE: u32 = 0x0040_0000;
    pub const CODE: u32 = 0x0040_1000;
    pub const CURSOR: u32 = 0x0052_ADAC;
    pub const TABLE: u32 = 0x0084_C3E0;
    /// In the US executable: the store of the cursor in the function of an actor's
    /// movement script, which `executable` gives six bytes, the one in the function of
    /// the sound effects, which it gives five, and the reset at the program's start,
    /// whose function runs before a log can be on.
    pub const MOVEMENT: u32 = 0x0040_7811;
    pub const SOUND: u32 = 0x0049_E7CC;
    const START: u32 = 0x0048_E965;
    /// The thread of a game's updates, and where the function of the actor's call
    /// returns to in the agent while a log has that call.
    pub const THREAD: u32 = 0x0124;
    pub const ENTRY: u32 = 0x79A6_D1FF;
    /// What a game answers when it switches a log on: where the agent has its code for
    /// the probes, its variables and its ring.
    pub const MADE: [(u32, u32); 3] = [
        (0x0C07_0000, 18_310),
        (0x79AC_F8CC, 1_064),
        (0x0BDF_0000, 2_621_440),
    ];
    pub const STATUS: Status = status(7);

    /// The first bytes of an instruction that names an address: one byte with `eax`, and
    /// two with each of the six other registers of the game's code, by a number.
    fn first(eax: u8, other: u8, number: usize) -> Vec<u8> {
        match number % 7 {
            0 => vec![eax],
            // `ecx`, `edx` and `ebx`, then `ebp`, `esi` and `edi`.
            register => vec![other, 0x05 | ((register + register / 4) << 3) as u8],
        }
    }

    fn load(number: usize, cursor: u32) -> Vec<u8> {
        [first(0xA1, 0x8B, number), cursor.to_le_bytes().to_vec()].concat()
    }

    fn store(number: usize, cursor: u32) -> Vec<u8> {
        [first(0xA3, 0x89, number), cursor.to_le_bytes().to_vec()].concat()
    }

    fn increment(cursor: u32) -> Vec<u8> {
        [&[0xFF, 0x05][..], &cursor.to_le_bytes()].concat()
    }

    fn reset(cursor: u32, table: u32) -> Vec<u8> {
        [
            &[0xC7, 0x05][..],
            &cursor.to_le_bytes(),
            &table.to_le_bytes(),
        ]
        .concat()
    }

    /// Code that names the US cursor so many times, 16 bytes apart from `CODE + 16` on:
    /// in loads, in stores, in increments and in resets.
    fn code(counts: [usize; 4]) -> Vec<u8> {
        let [loads, stores, increments, resets] = counts;
        let loads = (0..loads).map(|index| load(index, CURSOR));
        let stores = (0..stores).map(|index| store(index, CURSOR));
        let increments = (0..increments).map(|_| increment(CURSOR));
        let resets = (0..resets).map(|_| reset(CURSOR, TABLE));
        let mut code = vec![0x90; 16];
        for bytes in loads.chain(stores).chain(increments).chain(resets) {
            code.extend(bytes);
            code.resize(code.len().next_multiple_of(16), 0x90);
        }
        code
    }

    /// The code of an executable as far as the capture looks at it, as it lies at `CODE`.
    /// At each place of the readers file that the symbols name, it has an instruction
    /// that writes the cursor: a reset, or else a store of the register that the address
    /// gives. Behind the last of them, 16 bytes apart: the instructions that make up
    /// the 250, which stand in functions without a name, with the two increments and
    /// the resets that are left of the four, and the 300 loads.
    pub fn executable(symbols: &BTreeMap<String, Symbol>) -> Vec<u8> {
        let address = |name: &str| symbols[name].address;
        let (cursor, table) = (address("g_randDatBufferPtr"), address("g_randDatBuffer"));
        let named = readers().writes.iter().filter_map(|write| {
            let at = symbols.get(&write.function)?.address + write.offset;
            let bytes = match write.kind {
                WriteKind::Reset => reset(cursor, table),
                _ => store(at as usize, cursor),
            };
            Some((at, bytes))
        });
        let mut placed: Vec<(u32, Vec<u8>)> = named.collect();
        let last = placed.iter().map(|(at, _)| *at).max().unwrap();
        let resets = placed.iter().filter(|(_, bytes)| bytes.len() == 10).count();
        let unnamed = (0..250 - placed.len()).map(|index| match index {
            0 | 1 => increment(cursor),
            index if index < 6 - resets => reset(cursor, table),
            index => store(index, cursor),
        });
        let loads = (0..300).map(|index| load(index, cursor));
        let made_up = (0..).map(|index| last + 0x100 + 16 * index);
        placed.extend(made_up.zip(unnamed.chain(loads)));
        let end = placed.last().unwrap().0 + 16;
        let mut code = vec![0x90; (end - CODE) as usize];
        for (at, bytes) in placed {
            let first = (at - CODE) as usize;
            code[first..first + bytes.len()].copy_from_slice(&bytes);
        }
        code
    }

    /// A game with the hook, as far as a capture talks to it: it has the code of
    /// `executable` for the US symbols and keeps the requests that it gets.
    pub struct Game {
        pub code: Vec<u8>,
        /// The requests that it got, without its reads, and the count of its reads.
        pub asked: Vec<Request>,
        pub reads: usize,
        /// What the next `RandomEvents` brings: the events, and how many were lost
        /// before them.
        pub events: Vec<RandomEvent>,
        pub lost: u32,
        /// Whether its hook is installed, and whether its code holds jumps of a log.
        pub hooked: bool,
        pub probed: bool,
        /// Why it refuses a log, and the end of a log.
        pub refuses: [Option<&'static str>; 2],
        /// Whether it has no memory for the reply to a `RandomEvents`, and whether its
        /// link breaks at one.
        pub no_memory: bool,
        pub broken: bool,
    }

    impl Game {
        pub fn new() -> Self {
            Self {
                code: executable(&symbol_tables()[0].symbols),
                asked: Vec::new(),
                reads: 0,
                events: Vec::new(),
                lost: 0,
                hooked: true,
                probed: false,
                refuses: [None; 2],
                no_memory: false,
                broken: false,
            }
        }

        /// The requests that it got since the call before, without its reads.
        pub fn asked(&mut self) -> Vec<Request> {
            mem::take(&mut self.asked)
        }

        /// The header of its executable, which has the code at `CODE`.
        fn header(&self) -> Vec<u8> {
            let mut header = vec![0; HEADER as usize];
            header[0x3C] = 0x80;
            header[0x9C..0xA0].copy_from_slice(&(self.code.len() as u32).to_le_bytes());
            header[0xAC..0xB0].copy_from_slice(&(CODE - IMAGE).to_le_bytes());
            header
        }
    }

    impl Link for Game {
        fn request(&mut self, request: &Request) -> io::Result<Reply> {
            let status = Status {
                hooked: self.hooked,
                ..STATUS
            };
            if let Request::Read { ranges } = request {
                self.reads += 1;
                let header = self.header();
                let read = |&(address, length): &(u32, u32)| {
                    let (memory, start) = match address < CODE {
                        true => (&header, IMAGE),
                        false => (&self.code, CODE),
                    };
                    let first = address.checked_sub(start)? as usize;
                    Some(memory.get(first..first + length as usize)?.to_vec())
                };
                let ranges = ranges.iter().map(read).collect();
                return Ok(Reply::Data { status, ranges });
            }
            self.asked.push(request.clone());
            let refused = |reason: Option<&str>| reason.map(|reason| Reply::Error(reason.into()));
            let [code, variables, ring] = MADE;
            Ok(match request {
                Request::RandomEvents if self.broken => return Err(io::Error::other("broken")),
                Request::RandomEvents if self.no_memory => {
                    Reply::Error("no memory for the reply".into())
                }
                Request::RandomEvents => Reply::Random {
                    lost: mem::take(&mut self.lost),
                    events: mem::take(&mut self.events),
                },
                Request::RandomLog(Some(_)) => refused(self.refuses[0]).unwrap_or_else(|| {
                    self.probed = true;
                    Reply::RandomLog {
                        status,
                        code,
                        variables,
                        ring,
                    }
                }),
                Request::RandomLog(None) => refused(self.refuses[1]).unwrap_or_else(|| {
                    self.probed = false;
                    Reply::Done(status)
                }),
                _ => Reply::Done(status),
            })
        }
    }

    /// A write of the cursor in the first update, as a game logs it: by the instruction
    /// at `at`, with a stack word and a thread.
    pub fn write(at: u32, caller: u32, thread: u32) -> RandomEvent {
        RandomEvent::Write(RandomWrite {
            update: 1,
            at,
            before: TABLE + 5,
            after: TABLE + 6,
            caller,
            slots: [0x0049_E158, 0, 0x0049_E150],
            actor: 0x0052_DC40,
            thread,
        })
    }

    /// The capture of a connection to a game of the US executable.
    fn capture() -> Capture {
        Capture::new(&us(), IMAGE).unwrap()
    }

    #[test]
    fn code_of_an_executable() {
        let mut header = vec![0; 0xB0];
        header[0x3C] = 0x80;
        header[0x9C..0xA0].copy_from_slice(&0x000D_B000_u32.to_le_bytes());
        header[0xAC..0xB0].copy_from_slice(&0x1000_u32.to_le_bytes());
        assert_eq!(code_of(&header), Some((0x1000, 0x000D_B000)));
        // A header that ends inside its numbers, one whose PE header lies behind it, and
        // none.
        assert_eq!(code_of(&header[..0xAF]), None);
        header[0x3C..0x40].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(code_of(&header), None);
        assert_eq!(code_of(&[]), None);
    }

    #[test]
    fn scan_of_hand_made_code() {
        let whole = code([300, 244, 2, 4]);
        let scan = |code: &[u8]| scan(code, CODE, CURSOR, TABLE);
        let writes = scan(&whole).unwrap();
        // The 250 writes in the order of their addresses, each a whole instruction that
        // the agent takes for a write of the cursor.
        assert!(writes.is_sorted() && writes.len() == 250);
        for &(at, length) in &writes {
            let first = (at - CODE) as usize;
            let instruction = &whole[first..first + usize::from(length)];
            assert!(random::writes(instruction, CURSOR), "{at:#010X}");
        }
        // Behind the 300 loads: the stores, of `eax` in five bytes and of another
        // register in six, the increments and the resets.
        let place = |index: u32| CODE + 16 * (301 + index);
        assert_eq!(writes[..2], [(place(0), 5), (place(1), 6)]);
        let last = [(place(243), 6), (place(244), 6), (place(245), 6)];
        assert_eq!(writes[243..247], [&last[..], &[(place(246), 10)]].concat());
        let count = |length: u8| writes.iter().filter(|write| write.1 == length).count();
        assert_eq!([count(5), count(6), count(10)], [35, 211, 4]);

        // Other counts than those of every executable.
        let found = |[loads, stores, increments, resets, others]: [usize; 5]| {
            format!(
                "the game's code names the random cursor in {loads} loads, {stores} stores, \
                 {increments} increments, {resets} resets and {others} other instructions, "
            )
        };
        for counts in [
            [299, 244, 2, 4],
            [300, 243, 2, 4],
            [300, 245, 2, 4],
            [300, 244, 3, 4],
            [300, 244, 2, 3],
        ] {
            let [loads, stores, increments, resets] = counts;
            let found = found([loads, stores, increments, resets, 0]);
            let error = scan(&code(counts)).unwrap_err();
            assert!(error.starts_with(&found), "{error}");
        }
        // The jump of a log over the start of a store, which a connection before left
        // in the code: the scan finds one store less.
        let mut probed = whole.clone();
        let store = 16 * 302;
        let jump = random::jump(CODE + store as u32, MADE[0].0 + 0x99);
        probed[store..store + 5].copy_from_slice(&jump);
        let error = scan(&probed).unwrap_err();
        assert!(error.starts_with(&found([300, 243, 2, 4, 0])), "{error}");

        // Instructions that name the cursor in another form: a push of its address, a
        // store of another number than the table's start, and a compare. And the
        // address at the start of the code, with no byte in front of it.
        let cursor = CURSOR.to_le_bytes();
        for bytes in [
            &[&[0x68][..], &cursor].concat(),
            &[&[0xC7, 0x05][..], &cursor, &[1, 0, 0, 0]].concat(),
            &[&[0x39, 0x05][..], &cursor].concat(),
            &cursor[..],
        ] {
            let mut code = whole.clone();
            code[..bytes.len()].copy_from_slice(bytes);
            let error = scan(&code).unwrap_err();
            assert!(error.starts_with(&found([300, 244, 2, 4, 1])), "{error}");
        }
    }

    #[test]
    fn exchange_with_a_game() {
        let (mut capture, mut game) = (capture(), Game::new());
        let (off, take) = (Request::RandomLog(None), Request::RandomEvents);
        // A connection without a log asks the game for nothing.
        assert_eq!(capture.take(&mut game).unwrap(), []);
        assert_eq!(capture.disarm(&mut game).unwrap(), []);
        assert_eq!((game.asked(), game.reads), (vec![], 0));
        assert!(capture.armed().is_none() && capture.refused().is_none());

        // The first log of a connection: the end of a log that the game still has,
        // the read of the header and of the code, and the request.
        capture.arm(&mut game).unwrap();
        let with = capture.scanned.clone().unwrap();
        let on = Request::RandomLog(Some(with.clone()));
        assert_eq!(
            (game.asked(), game.reads),
            (vec![off.clone(), on.clone()], 2)
        );
        let armed = capture.armed().unwrap();
        assert_eq!(armed.places, 250);
        assert_eq!([armed.code, armed.variables, armed.ring], MADE);
        assert_eq!(
            (capture.switched(), capture.refused()),
            (Some(STATUS), None)
        );
        // The request: the instructions in the order of their addresses, the actor's
        // call and the three words of the update function's frame, in numbers that the
        // agent takes.
        assert!(with.writes.is_sorted() && with.writes.len() == 250);
        assert_eq!((with.cursor, with.actor_call), (CURSOR, 0x0040_891B));
        assert_eq!(with.phase_slots, [-16, -20, -24]);
        let checked = random::check(&with.writes, with.actor_call, with.phase_slots);
        assert_eq!(checked, Ok(()));
        // Each has the depth of the readers file, where the file has one: the deepest
        // stack word is that of the results screen, and the reset at the program's
        // start has none.
        for write in [
            (MOVEMENT, 6, Some(80)),
            (SOUND, 5, Some(16)),
            (START, 10, None),
        ] {
            assert!(with.writes.contains(&write), "{write:?}");
        }
        let depths = with.writes.iter().filter_map(|write| write.2);
        assert_eq!((depths.clone().count(), depths.max()), (237, Some(DEEPEST)));
        // It arms once.
        capture.arm(&mut game).unwrap();
        assert_eq!(game.asked(), []);

        // A take: the lost events first, and the events as the game has them.
        let update = RandomEvent::Update {
            number: 1,
            cursor: TABLE + 5,
            thread: THREAD,
        };
        let events = [
            update,
            write(MOVEMENT, ENTRY, THREAD),
            write(START, 0, THREAD),
        ];
        (game.events, game.lost) = (events.to_vec(), 3);
        let taken = capture.take(&mut game).unwrap();
        let expected = [Event::Lost(3)].into_iter().chain(events.map(Event::Game));
        assert_eq!(taken, Vec::from_iter(expected));
        assert_eq!(game.asked(), [Request::RandomEvents]);
        // A game without memory for its reply has lost the events of the reply.
        game.no_memory = true;
        assert_eq!(capture.take(&mut game).unwrap(), [Event::Lost(0)]);
        game.no_memory = false;
        assert_eq!((game.asked().len(), capture.refused()), (1, None));

        // The end: the game keeps its events for one last take.
        let updated = RandomEvent::Updated {
            number: 1,
            cursor: TABLE + 6,
            thread: THREAD,
        };
        game.events = vec![updated];
        let last = capture.disarm(&mut game).unwrap();
        assert_eq!(last, [Event::Game(updated)]);
        assert_eq!(game.asked(), [off.clone(), take.clone()]);
        assert!(capture.armed().is_none() && capture.refused().is_none());
        // It ends once, and takes nothing more.
        assert_eq!(capture.disarm(&mut game).unwrap(), []);
        assert_eq!(capture.take(&mut game).unwrap(), []);
        assert_eq!(game.asked(), []);

        // A second log of the connection reads no code, and a new connection to the
        // game scans again and sends the same request.
        capture.arm(&mut game).unwrap();
        assert_eq!(
            (game.asked(), game.reads),
            (vec![off.clone(), on.clone()], 2)
        );
        let mut capture = self::capture();
        capture.arm(&mut game).unwrap();
        assert_eq!((game.asked(), game.reads), (vec![off, on], 4));
    }

    #[test]
    fn refusals_of_a_game() {
        let failed = "cannot write the code at 0x00407811";
        let kept = "the game's code keeps the jumps of a log: cannot write the code at 0x00407811";
        let (off, take) = (Request::RandomLog(None), Request::RandomEvents);

        // A game that refuses the log: its reason, until `disarm` lets `arm` ask again.
        let (mut capture, mut game) = (capture(), Game::new());
        game.refuses[0] = Some("the hook is not installed");
        capture.arm(&mut game).unwrap();
        let on = Request::RandomLog(capture.scanned.clone());
        assert_eq!(game.asked(), [off.clone(), on.clone()]);
        assert!(capture.armed().is_none());
        assert_eq!(capture.refused(), Some("the hook is not installed"));
        capture.arm(&mut game).unwrap();
        assert_eq!(capture.take(&mut game).unwrap(), []);
        assert_eq!(game.asked(), []);
        assert_eq!(capture.disarm(&mut game).unwrap(), []);
        assert_eq!((game.asked(), capture.refused()), (vec![], None));
        game.refuses[0] = None;
        capture.arm(&mut game).unwrap();
        assert_eq!(game.asked(), [off.clone(), on.clone()]);
        assert!(capture.armed().is_some() && capture.refused().is_none());

        // A game that cannot end the log: the capture takes what the game has and
        // has no log from there on. The next log begins with the end of that one.
        game.refuses[1] = Some(failed);
        game.events = vec![write(START, 0, THREAD)];
        let taken = capture.disarm(&mut game).unwrap();
        assert_eq!(taken, [Event::Game(write(START, 0, THREAD))]);
        assert_eq!(game.asked(), [off.clone(), take]);
        assert!(capture.armed().is_none() && capture.refused() == Some(kept));
        assert_eq!(capture.switched(), None);
        assert_eq!(capture.take(&mut game).unwrap(), []);
        assert_eq!(capture.disarm(&mut game).unwrap(), []);
        assert_eq!((game.asked(), capture.refused()), (vec![], None));
        // While the game cannot end it, it has no new log, and no code is read.
        capture.arm(&mut game).unwrap();
        assert_eq!(game.asked(), [Request::RandomLog(None)]);
        assert!(capture.armed().is_none() && capture.refused() == Some(kept));
        game.refuses[1] = None;
        capture.disarm(&mut game).unwrap();
        capture.arm(&mut game).unwrap();
        assert_eq!(game.asked(), [off, on]);
        assert!(capture.armed().is_some() && capture.refused().is_none());
    }

    #[test]
    fn jumps_that_a_connection_left() {
        let off = Request::RandomLog(None);
        // A game that cannot take them back before the scan of the first log: its
        // reason, and no scan.
        let kept = "the game's code keeps the jumps of a log: cannot write the code at 0x00407811";
        let (mut capture, mut game) = (capture(), Game::new());
        (game.probed, game.refuses[1]) = (true, Some("cannot write the code at 0x00407811"));
        capture.arm(&mut game).unwrap();
        assert_eq!((game.asked(), game.reads), (vec![off.clone()], 0));
        assert_eq!(capture.refused(), Some(kept));
        assert!(capture.armed().is_none() && capture.scanned.is_none());

        // Jumps that the scan meets are no writes: the counts are not those of an
        // executable, and nothing is asked of the game's code.
        let (mut capture, mut game) = (self::capture(), Game::new());
        let store = (MOVEMENT - CODE) as usize;
        let jump = random::jump(MOVEMENT, MADE[0].0 + 0x99);
        game.code[store..store + 5].copy_from_slice(&jump);
        capture.arm(&mut game).unwrap();
        assert_eq!((game.asked(), game.reads), (vec![off], 2));
        let status = capture.refused().unwrap();
        assert!(
            status.contains("300 loads, 243 stores, 2 increments, 4 resets and 0 other"),
            "{status}"
        );
        assert!(capture.armed().is_none() && capture.scanned.is_none());
    }

    #[test]
    fn a_write_of_another_thread() {
        let (mut capture, mut game) = (capture(), Game::new());
        capture.arm(&mut game).unwrap();
        game.asked();
        // The log ends with the event before it, and the game takes its jumps back.
        let first = write(SOUND, 0x0040_6276, THREAD);
        game.events = vec![first, write(START, 0, 0x0200), write(START, 0, THREAD)];
        let taken = capture.take(&mut game).unwrap();
        assert_eq!(taken, [Event::Game(first)]);
        assert_eq!(
            game.asked(),
            [Request::RandomEvents, Request::RandomLog(None)]
        );
        let ended = "the log has ended: the threads 0x124 and 0x200 both wrote the random \
            cursor, which the log's code in the game is not made for, so the game can \
            have gone wrong: start it anew";
        assert_eq!(
            (capture.armed().is_none(), capture.refused()),
            (true, Some(ended))
        );
        // The connection has no log again.
        capture.disarm(&mut game).unwrap();
        capture.arm(&mut game).unwrap();
        assert_eq!(capture.take(&mut game).unwrap(), []);
        assert_eq!((game.asked(), capture.refused()), (vec![], Some(ended)));

        // In the last take of a log that ends, and with jumps that the game keeps.
        let (mut capture, mut game) = (self::capture(), Game::new());
        capture.arm(&mut game).unwrap();
        game.events = vec![write(START, 0, THREAD), write(START, 0, 0x0200)];
        let taken = capture.disarm(&mut game).unwrap();
        assert_eq!(taken, [Event::Game(write(START, 0, THREAD))]);
        assert!(capture.armed().is_none() && capture.refused() == Some(ended));
        let (mut capture, mut game) = (self::capture(), Game::new());
        capture.arm(&mut game).unwrap();
        game.refuses[1] = Some("cannot write the code at 0x00407811");
        game.events = vec![write(START, 0, THREAD), write(START, 0, 0x0200)];
        capture.take(&mut game).unwrap();
        assert!(capture.armed().is_none() && capture.refused() == Some(ended));
    }
}
