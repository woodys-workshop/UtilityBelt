//! The log of the writes of one global of the game, which the app knows as the random
//! cursor: probes at the instructions that write it, the ring of their events, and the
//! marks of the updates. The app sends every address. `belt_features::random` has the code
//! of a probe, which keeps the game's registers, flags and stack as they are, and what the
//! log decides from bytes and numbers.
//!
//! A probe reads with plain instructions, not through the checked copy: the global, which
//! the game's own instruction writes there, the stack word of the caller at the depth that
//! the app has for the instruction, the three stack words of the update, and the ID of its
//! thread. One set of variables serves every probe, so the game thread alone may run the
//! instructions of a request.

#![deny(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)]

use std::ffi::c_void;
use std::mem;
use std::ptr::null;
use std::slice;
use std::sync::atomic::{AtomicU32, Ordering};

use belt_features::random::{
    self as probe, ACTOR, AFTER, Addresses, BEFORE, CALLER, ENDS, EVENTS, MOST, Place, RESUME,
    SLOTS, STARTS, STUB, THREAD, TRAMPOLINE, UPDATE, WORDS, ZEROS,
};
use belt_protocol::{RandomEvent, RandomLog, RandomWrite};
use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READWRITE, VirtualAlloc, VirtualProtect,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentThreadId};

use crate::{code, memory};

/// The bytes of the agent's memory for the code: the stub, and a trampoline for each of
/// the most instructions of a request.
const ROOM: usize = STUB + MOST * TRAMPOLINE;

// A reply has room for what the reader can take out of the ring at once.
const _: () = assert!(EVENTS as usize - 1 == belt_protocol::MAX_RANDOM_EVENTS);

/// What the code of the probes reads and writes beside the ring, as `Addresses` names it.
/// `slots` has the game's stack pointer at the hooked call while an update of the log
/// runs, and the address of the end of `zeros` otherwise, from the first request on: the
/// stub reads through it. Nothing frees the variables, as nothing frees the code.
#[repr(C)]
struct Variables {
    saved_eax: AtomicU32,
    saved_ecx: AtomicU32,
    before: AtomicU32,
    after: AtomicU32,
    resume: AtomicU32,
    caller: AtomicU32,
    head: AtomicU32,
    update: AtomicU32,
    actor: AtomicU32,
    slots: AtomicU32,
    zeros: [AtomicU32; ZEROS],
}

static VARIABLES: Variables = Variables {
    saved_eax: AtomicU32::new(0),
    saved_ecx: AtomicU32::new(0),
    before: AtomicU32::new(0),
    after: AtomicU32::new(0),
    resume: AtomicU32::new(0),
    caller: AtomicU32::new(0),
    head: AtomicU32::new(0),
    update: AtomicU32::new(0),
    actor: AtomicU32::new(0),
    slots: AtomicU32::new(0),
    zeros: [const { AtomicU32::new(0) }; ZEROS],
};

/// The game's function at the call that names the actor, for the entry of that call. The
/// first request stores it before the call is redirected, and nothing clears it or
/// stores another: a thread can be inside the entry when the log goes off.
static ACTOR_GAME: AtomicU32 = AtomicU32::new(0);

code::entry!(actor_entry, ACTOR_GAME, before_actor, after_actor);

/// Runs on the game thread before the game's call whose first argument is the actor that
/// the game updates: the events from here on name it.
extern "C" fn before_actor(arguments: *const u32) {
    // SAFETY: an entry passes the address of its call's arguments on the game's stack, and
    // the call has one.
    let actor = unsafe { arguments.read() };
    VARIABLES.actor.store(actor, Ordering::Relaxed);
}

/// Nothing follows the call: what the game does with the actor behind it is the actor's.
extern "C" fn after_actor(_arguments: *const u32, _result: u32) {}

fn address<T>(place: &T) -> u32 {
    place as *const T as u32
}

/// What `slots` has while no update of the log runs.
fn idle() -> u32 {
    address(&VARIABLES.zeros).wrapping_add(size_of_val(&VARIABLES.zeros) as u32)
}

/// Lets the events from here on say that no update runs.
fn no_update() {
    VARIABLES.update.store(0, Ordering::Relaxed);
    VARIABLES.slots.store(idle(), Ordering::Relaxed);
    VARIABLES.actor.store(0, Ordering::Relaxed);
}

/// The global, or 0 where it cannot be read.
fn global(cursor: u32) -> u32 {
    memory::number(cursor).map_or(0, u32::from_le_bytes)
}

/// The event that the ring has as these words. A write names its instruction, which is
/// the one of the log's `places` that ends where the write goes on.
fn event(words: [u32; WORDS], places: &[Place]) -> RandomEvent {
    let word = |word: usize| words.get(word).copied().unwrap_or_default();
    let (update, thread) = (word(UPDATE), word(THREAD));
    match word(RESUME) {
        STARTS => RandomEvent::Update {
            number: update,
            cursor: word(BEFORE),
            thread,
        },
        ENDS => RandomEvent::Updated {
            number: update,
            cursor: word(AFTER),
            thread,
        },
        behind => RandomEvent::Write(RandomWrite {
            update,
            at: probe::instruction(places, behind),
            before: word(BEFORE),
            after: word(AFTER),
            caller: word(CALLER),
            slots: [word(SLOTS), word(SLOTS + 1), word(SLOTS + 2)],
            actor: word(ACTOR),
            thread,
        }),
    }
}

/// The log, as a part of the hook's state: its lock guards it.
#[derive(Default)]
pub struct Log {
    /// The global of the log while it is on.
    cursor: Option<u32>,
    /// The code of this process, from the first request on.
    code: Option<Code>,
    /// The agent's memory for the code, from the first attempt to make the code on.
    memory: u32,
    /// The ring of the events, which has no words before the first request. One thread
    /// appends to it, the game thread: in the stub of the probes, and in the hook's two
    /// parts for the marks of an update.
    ring: &'static [AtomicU32],
    /// The count of the events that the reader has taken out or given up.
    taken: u32,
    /// The update under way whose start the log has marked, or 0.
    marked: u32,
    /// Whether the game's code can hold jumps of the log or its redirected call: while
    /// the log is on, and behind a switch that failed.
    probed: bool,
}

/// The code of the probes, with the entry of the call that names the actor. It is made
/// once in the life of the process and never freed, and the process has no other: a game
/// thread can be inside a trampoline or the entry when the log goes off, and when the
/// next connection asks for it.
struct Code {
    /// The request that the code is made for.
    request: RandomLog,
    /// The address and the length: the stub, and behind it the trampolines.
    range: (u32, u32),
    /// What the log changes of the game's code: the instructions in the order of their
    /// request, and behind them the call, which goes to the entry.
    places: Vec<Place>,
}

/// The memory of the code, for the life of the process: it can be written and not run.
fn allocate() -> Option<u32> {
    // SAFETY: the call takes memory of its own choosing.
    let memory = unsafe { VirtualAlloc(null(), ROOM, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) };
    (!memory.is_null()).then_some(memory as u32)
}

/// Copies code to the start of the memory of `allocate` and lets it run: the memory can
/// be read and executed from here on, and not written. Where that fails, the memory can
/// take the code of the next attempt.
fn seal(at: u32, bytes: &[u8]) -> bool {
    let (start, mut protection) = (at as *const c_void, 0);
    // SAFETY: the calls check the range themselves, and no jump leads to the memory yet.
    unsafe {
        let written = VirtualProtect(start, ROOM, PAGE_READWRITE, &mut protection) != 0
            && memory::write(at, bytes);
        let sealed =
            written && VirtualProtect(start, ROOM, PAGE_EXECUTE_READ, &mut protection) != 0;
        FlushInstructionCache(GetCurrentProcess(), start, ROOM);
        sealed
    }
}

/// The address of the first of the places of a patch or of a fast-forward, each an
/// address with its bytes, that shares a byte with one of these ranges, each an address
/// and a length.
fn meeting<'a>(
    mut places: impl Iterator<Item = &'a (u32, Vec<u8>)>,
    ranges: impl Iterator<Item = (u32, u32)> + Clone,
) -> Option<u32> {
    let meets = |(at, bytes): &&(u32, Vec<u8>)| {
        let place = (*at, bytes.len() as u32);
        ranges.clone().any(|range| probe::shares(place, range))
    };
    places.find(meets).map(|(at, _)| *at)
}

/// The place of a call that can name the actor, and the game's function there: a direct
/// call of the game's own code to a function of that code. As the log has it, the call
/// goes to the entry.
fn call(call: u32) -> Result<(Place, u32), String> {
    let bytes = memory::number::<5>(call).filter(|_| code::inside(call, 5).is_ok());
    let Some([0xE8, distance @ ..]) = bytes else {
        return Err(format!("the code at {call:#010X} is no direct call"));
    };
    let function = call
        .wrapping_add(5)
        .wrapping_add(u32::from_le_bytes(distance));
    if code::inside(function, 1).is_err() {
        return Err(format!("the call at {call:#010X} leaves the game's code"));
    }
    // A call has the distance of a jump: from the next instruction to where it goes.
    let [a, b, c, d] = distance;
    let [_, e, f, g, h] = probe::jump(call, actor_entry());
    let place = Place {
        at: call,
        length: 5,
        game: [0xE8, a, b, c, d, 0, 0, 0, 0, 0],
        probed: [0xE8, e, f, g, h, 0, 0, 0, 0, 0],
    };
    Ok((place, function))
}

impl Log {
    /// The address and the length of the variables, and of the ring.
    pub fn variables(&self) -> (u32, u32) {
        (address(&VARIABLES), size_of::<Variables>() as u32)
    }

    pub fn ring(&self) -> (u32, u32) {
        (self.ring.as_ptr() as u32, size_of_val(self.ring) as u32)
    }

    /// Takes the memory of the ring, where the log has none yet, and writes each of its
    /// pages once. The I/O thread calls this before a request for the log reaches the
    /// game thread: no write of the game thread is then the first to touch a page. The
    /// memory is never freed: a probe whose jump is still in the code appends to it.
    pub fn reserve(&mut self) -> Result<(), String> {
        if !self.ring.is_empty() {
            return Ok(());
        }
        let words = EVENTS as usize * WORDS;
        let room = words * size_of::<AtomicU32>();
        // SAFETY: the call takes memory of its own choosing.
        let memory =
            unsafe { VirtualAlloc(null(), room, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) };
        if memory.is_null() {
            return Err("no memory for the events of the log".into());
        }
        // SAFETY: the memory is the agent's own for the life of the process, is that of
        // so many words, which are zeros, and starts at a page.
        self.ring = unsafe { slice::from_raw_parts(memory.cast(), words) };
        for page in self.ring.iter().step_by(4096 / size_of::<AtomicU32>()) {
            page.store(0, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Fails for places of a patch or of a fast-forward of which one shares a byte with
    /// an instruction of the log or with its call, while the game's code can hold what
    /// the log wrote there: such a place would hide a write from the log, or leave a
    /// part of a jump in the code.
    pub fn apart(&self, places: &[(u32, Vec<u8>)]) -> Result<(), String> {
        let changed = self.code.iter().flat_map(|code| &code.places);
        let ranges = changed.map(|place| (place.at, u32::from(place.length)));
        match meeting(places.iter(), ranges) {
            Some(at) if self.probed => Err(format!(
                "the place at {at:#010X} shares a byte with an instruction or with the \
                call of the log of the writes, whose jumps the game's code can hold"
            )),
            _ => Ok(()),
        }
    }

    /// Switches the log on, which fails while it is on. Returns the address and the
    /// length of the code of the probes. `places` are those that a patch and a
    /// fast-forward have, or have in the code for the update under way: a request whose
    /// instructions or call share a byte with one fails. The caller holds the hook's
    /// lock.
    pub fn on<'a>(
        &mut self,
        request: RandomLog,
        places: impl Iterator<Item = &'a (u32, Vec<u8>)>,
    ) -> Result<(u32, u32), String> {
        if self.cursor.is_some() {
            return Err("the log is on".into());
        }
        let cursor = request.cursor;
        probe::check(&request.writes, request.actor_call, request.phase_slots)?;
        // Before the code is made: it copies the game's instructions as the code has them.
        let instructions = request.writes.iter();
        let ranges = instructions.map(|&(at, length, _)| (at, u32::from(length)));
        if let Some(at) = meeting(places, ranges.chain([(request.actor_call, 5)])) {
            return Err(format!(
                "the place at {at:#010X} of the patch or of the fast-forward shares a \
                byte with an instruction or with the call of the request"
            ));
        }
        if self.ring.is_empty() {
            return Err("no memory for the events of the log".into());
        }
        // The code of the process is that of its first request: a thread can be inside.
        match &self.code {
            Some(code) if code.request == request => {}
            Some(_) => {
                return Err("this game has the code of a log with another request, \
                    which is made once: the game has to start anew for another"
                    .into());
            }
            None => self.code = Some(self.make(request)?),
        }
        // Before the first jump is written: the stub reads through `slots`, and what the
        // ring has from before is not this log's.
        no_update();
        self.marked = 0;
        self.taken = VARIABLES.head.load(Ordering::Acquire);
        self.switch(true)?;
        self.cursor = Some(cursor);
        Ok(self.code.as_ref().map_or((0, 0), |code| code.range))
    }

    /// Switches the log off: the instructions and the call are the game's own again, and
    /// the events that the reader has not taken out stay for it. Where a place cannot be
    /// given back, the log stays on. The caller holds the hook's lock.
    pub fn off(&mut self) -> Result<(), String> {
        if self.probed {
            self.switch(false)?;
        }
        self.cursor = None;
        Ok(())
    }

    /// For when the connection closes: off, and nobody is left to take events out.
    pub fn end(&mut self) {
        // Off also where a place cannot be given back: its trampoline stays, its events
        // go nowhere, and the next `off` tries again.
        if self.off().is_err() {
            crate::log("the log of the writes: its jumps stay in the game's code");
        }
        self.cursor = None;
        self.taken = VARIABLES.head.load(Ordering::Acquire);
    }

    /// Tests every instruction of a request and its call and makes the code of the
    /// process. Nothing of the game's code is written.
    fn make(&mut self, request: RandomLog) -> Result<Code, String> {
        let no_memory = || "no memory for the code of the log".to_owned();
        let cursor = request.cursor;
        let (actor, function) = call(request.actor_call)?;
        let (start, size) = code::range().ok_or("cannot read the executable's header")?;
        let end = u64::from(start) + u64::from(size);
        let count = request.writes.len();
        let (mut places, mut bytes) = (Vec::new(), Vec::new());
        let reserved = places.try_reserve_exact(count + 1).is_ok()
            && bytes.try_reserve_exact(STUB + count * TRAMPOLINE).is_ok();
        // The memory of an attempt that failed is that of the next one.
        if reserved && self.memory == 0 {
            self.memory = allocate().unwrap_or_default();
        }
        let base = self.memory;
        if !reserved || base == 0 {
            return Err(no_memory());
        }
        let addresses = Addresses {
            cursor,
            saved_eax: address(&VARIABLES.saved_eax),
            saved_ecx: address(&VARIABLES.saved_ecx),
            before: address(&VARIABLES.before),
            after: address(&VARIABLES.after),
            resume: address(&VARIABLES.resume),
            caller: address(&VARIABLES.caller),
            head: address(&VARIABLES.head),
            update: address(&VARIABLES.update),
            actor: address(&VARIABLES.actor),
            slots: address(&VARIABLES.slots),
            ring: self.ring.as_ptr() as u32,
        };
        // The stub at the start, and the trampolines in the order of the request.
        probe::stub(&mut bytes, &addresses, request.phase_slots);
        for &(at, length, depth) in &request.writes {
            // One of the four forms, with the global as its operand, inside the code.
            let mut game = [0; 10];
            let inside = at >= start && u64::from(at) + u64::from(length) <= end;
            let tested = game.get_mut(..usize::from(length)).is_some_and(|own| {
                inside && memory::read_into(at, own) && probe::writes(own, cursor)
            });
            if !tested {
                return Err(format!(
                    "the code at {at:#010X} has no instruction of {length} bytes that \
                    writes {cursor:#010X}"
                ));
            }
            let own = game.get(..usize::from(length)).unwrap_or_default();
            let to = base.wrapping_add(bytes.len() as u32);
            probe::trampoline(&mut bytes, to, &addresses, base, at, own, depth);
            let mut probed = game;
            if let Some(start) = probed.first_chunk_mut() {
                *start = probe::jump(at, to);
            }
            places.push(Place {
                at,
                length,
                game,
                probed,
            });
        }
        places.push(actor);
        if !seal(base, &bytes) {
            return Err("cannot make the code of the log".into());
        }
        // Before the call is redirected: the entry can run at once.
        ACTOR_GAME.store(function, Ordering::Relaxed);
        Ok(Code {
            request,
            range: (base, bytes.len() as u32),
            places,
        })
    }

    /// Writes the jumps over the starts of the instructions and redirects the call that
    /// names the actor, or gives them back: at all these places or at none. The agent's
    /// log names a write that failed.
    fn switch(&mut self, on: bool) -> Result<(), String> {
        let places = self.code.iter().flat_map(|code| &code.places);
        let changes = probe::plan(places, on, memory::read_into)?;
        let written = code::swap(&changes);
        // Behind a write that failed, the code can hold a part of the switch: where a
        // place could not get its bytes of before back.
        self.probed = on || written.is_err();
        written.map_err(|at| {
            let error = format!("cannot write the code at {at:#010X}");
            crate::log(&format!("the log of the writes: {error}"));
            error
        })
    }

    /// Appends the mark of an update to the ring, with the global in the word `holds`, on
    /// the game thread: no probe runs meanwhile.
    fn mark(&self, number: u32, kind: u32, holds: usize, cursor: u32) {
        let head = VARIABLES.head.load(Ordering::Relaxed);
        let first = (head % EVENTS) as usize * WORDS;
        // SAFETY: the call has no preconditions.
        let thread = unsafe { GetCurrentThreadId() };
        let words = [
            (UPDATE, number),
            (RESUME, kind),
            (holds, cursor),
            (THREAD, thread),
        ];
        for (word, value) in words {
            if let Some(place) = self.ring.get(first + word) {
                place.store(value, Ordering::Relaxed);
            }
        }
        // As in the stub: the count goes up when the event is whole.
        VARIABLES
            .head
            .store(head.wrapping_add(1), Ordering::Release);
    }

    /// Runs on the game thread before an update, with the count of updates that it makes
    /// and the game's stack pointer at the hooked call: marks the start of the update.
    pub fn before_update(&mut self, number: u32, stack: u32) {
        let Some(cursor) = self.cursor else {
            return;
        };
        VARIABLES.actor.store(0, Ordering::Relaxed);
        VARIABLES.slots.store(stack, Ordering::Relaxed);
        VARIABLES.update.store(number, Ordering::Relaxed);
        self.mark(number, STARTS, BEFORE, global(cursor));
        self.marked = number;
    }

    /// Runs on the game thread when the update has run: marks its end, where the log has
    /// marked its start and is still on. The events from here on name no update and no
    /// actor, also behind an update that the log went on in.
    pub fn after_update(&mut self) {
        let number = mem::take(&mut self.marked);
        if number == 0 && self.cursor.is_none() {
            return;
        }
        no_update();
        if let Some(cursor) = self.cursor
            && number != 0
        {
            self.mark(number, ENDS, AFTER, global(cursor));
        }
    }

    /// Takes the events out: how many are lost since the reader took the last out, and
    /// behind them those that the ring has, the oldest first.
    pub fn take(&mut self) -> (u32, Vec<RandomEvent>) {
        let ring = self.ring;
        let places = self.code.as_ref().map_or(&[][..], |code| &code.places);
        let head = || VARIABLES.head.load(Ordering::Acquire);
        let word = |index: usize| {
            let word = ring.get(index);
            word.map_or(0, |word| word.load(Ordering::Relaxed))
        };
        probe::take(&mut self.taken, head, word, |words| event(words, places))
    }
}
