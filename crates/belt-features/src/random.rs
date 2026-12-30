//! The log of the writes of one global of the game: the code of the probes that the agent
//! puts at the instructions that write it, the reader of the ring that this code appends
//! to, the test of a request's numbers, and the changes of the game's code that switch the
//! log. The agent has the memory, the addresses and the writes.
//!
//! A probe is a jump of five bytes in the place of the start of one instruction. It goes to
//! the instruction's trampoline, which notes the global before the instruction, runs a copy
//! of the instruction, notes the global after it and goes on to the stub that all
//! trampolines share. The stub appends an event to the ring and jumps behind the
//! instruction. Every instruction of this code is a `mov`, a `movzx`, a `lea` or a `jmp`: it
//! changes no flag, writes nothing to the stack and leaves every register as it found it.
//! It keeps what it notes in one set of variables, so one thread runs the instructions
//! that have a probe.

use std::array;

/// The events that the ring holds: the count that makes the low word of the count of all
/// events the index of the next one.
pub const EVENTS: u32 = 0x1_0000;

/// The words of four bytes of an event in the ring, and what each holds: the update under
/// way, the address behind the instruction, the global before and after it, the stack word
/// of the caller, the three stack words of the request, the actor, and the ID of the
/// thread that ran the instruction. The length of an event is a product of the scales of
/// `lea`.
pub const WORDS: usize = 10;
pub const UPDATE: usize = 0;
pub const RESUME: usize = 1;
pub const BEFORE: usize = 2;
pub const AFTER: usize = 3;
pub const CALLER: usize = 4;
pub const SLOTS: usize = 5;
pub const ACTOR: usize = 8;
pub const THREAD: usize = 9;

/// What the mark of an update has in the place of the address behind an instruction, which
/// no address of code is: before the update, with the global in `BEFORE`, and when it has
/// run, with the global in `AFTER`. A mark has the update and the thread as a write has.
pub const STARTS: u32 = 0;
pub const ENDS: u32 = 1;

/// The length of the stub, and that of the longest trampoline.
pub const STUB: usize = 153;
pub const TRAMPOLINE: usize = 77;

/// The most instructions of a request, and the deepest stack word of a caller: the
/// deepest that the game's code has at an instruction that writes its random cursor.
pub const MOST: usize = 1024;
pub const DEEPEST: u32 = 1156;

/// The words of zeros that the agent keeps below the address that the offsets of the
/// three stack words count from while no update runs: an offset reaches no further.
pub const ZEROS: usize = 256;

/// `mov eax, [address]`, `mov [address], eax` and `mov [ecx + offset], eax`, each before
/// its address or its offset.
const LOAD: &[u8] = &[0xA1];
const STORE: &[u8] = &[0xA3];
const KEEP: [u8; 2] = [0x89, 0x41];

/// The addresses that the code of the probes names, each of four bytes of memory: the
/// global of the game, and in the agent the two registers that the code keeps, what a
/// trampoline notes for the stub (the global before and after the instruction, the address
/// behind it and the stack word of the caller), the count of all events, the update under
/// way, the actor, the address that the offsets of the three stack words count from, and
/// the ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Addresses {
    pub cursor: u32,
    pub saved_eax: u32,
    pub saved_ecx: u32,
    pub before: u32,
    pub after: u32,
    pub resume: u32,
    pub caller: u32,
    pub head: u32,
    pub update: u32,
    pub actor: u32,
    pub slots: u32,
    pub ring: u32,
}

/// True for an instruction that writes the four bytes at `global` by their address, in one
/// of the four forms that the game's code has for its random cursor: `mov [global], eax`,
/// `mov [global], register`, `inc dword [global]` and `mov dword [global], number`.
pub fn writes(instruction: &[u8], global: u32) -> bool {
    let global = global.to_le_bytes();
    match instruction {
        [0xA3, address @ ..] => address == global,
        [0x89, register, address @ ..] if register & 0xC7 == 0x05 => address == global,
        [0xFF, 0x05, address @ ..] => address == global,
        [0xC7, 0x05, address @ .., _, _, _, _] => address == global,
        _ => false,
    }
}

/// True where two ranges of bytes, each an address and a length, share a byte.
pub fn shares(one: (u32, u32), other: (u32, u32)) -> bool {
    let end = |(at, length): (u32, u32)| u64::from(at) + u64::from(length);
    let empty = one.1 == 0 || other.1 == 0;
    !empty && u64::from(one.0) < end(other) && u64::from(other.0) < end(one)
}

/// Fails for a request whose numbers the log cannot take, with what is wrong. `writes` are
/// the instructions, each with its address, its length and the depth of its caller's
/// stack word, `call` is the call that names the actor, and `slots` are the offsets of the
/// three stack words. The agent holds the bytes of the instructions and of the call
/// against the game's code.
pub fn check(writes: &[(u32, u8, Option<u32>)], call: u32, slots: [i32; 3]) -> Result<(), String> {
    if writes.is_empty() || writes.len() > MOST {
        return Err(format!("not 1 to {MOST} instructions"));
    }
    let lowest = -4 * ZEROS as i32;
    if let Some(offset) = slots.iter().find(|&&offset| offset < lowest || offset > -4) {
        return Err(format!(
            "the offset {offset} of a stack word is not from {lowest} to -4"
        ));
    }
    if let Some(offset) = slots.iter().find(|&&offset| offset % 4 != 0) {
        return Err(format!(
            "the offset {offset} of a stack word is no multiple of 4"
        ));
    }
    let deep = |depth: u32| depth > DEEPEST || !depth.is_multiple_of(4);
    if let Some((at, ..)) = writes.iter().find(|(.., depth)| depth.is_some_and(deep)) {
        return Err(format!(
            "the depth of {at:#010X} is no stack word up to {DEEPEST}"
        ));
    }
    // No two share a byte: each jump has a whole instruction for itself.
    let ranges = writes.iter().map(|&(at, length, _)| (at, length.into()));
    let ranges = ranges.chain([(call, 5)]);
    for (index, one) in ranges.clone().enumerate() {
        let mut rest = ranges.clone().skip(index + 1);
        if let Some(other) = rest.find(|&other| shares(one, other)) {
            let (one, other) = (one.0, other.0);
            return Err(format!("{one:#010X} and {other:#010X} share a byte"));
        }
    }
    Ok(())
}

/// The jump of five bytes at `at` that goes to `to`.
pub fn jump(at: u32, to: u32) -> [u8; 5] {
    let [a, b, c, d] = to.wrapping_sub(at.wrapping_add(5)).to_le_bytes();
    [0xE9, a, b, c, d]
}

/// Appends an instruction: its bytes before an address or a number of four bytes.
fn put(code: &mut Vec<u8>, instruction: &[u8], number: u32) {
    code.extend_from_slice(instruction);
    code.extend_from_slice(&number.to_le_bytes());
}

/// Appends `mov [ecx + 4 * word], eax`: the stub has the address of its event in `ecx`.
fn keep(code: &mut Vec<u8>, word: usize) {
    code.extend_from_slice(&KEEP);
    code.push(4 * word as u8);
}

/// Appends the stub, `STUB` bytes: it appends the event of the trampoline that jumped to
/// it to the ring, counts it when it is whole, and jumps behind the instruction of that
/// trampoline. The trampoline has kept `eax` in `saved_eax`. `slots` are the offsets of the
/// event's three stack words from the address that `addresses.slots` holds.
pub fn stub(code: &mut Vec<u8>, addresses: &Addresses, slots: [i32; 3]) {
    // mov [saved_ecx], ecx
    put(code, &[0x89, 0x0D], addresses.saved_ecx);
    // The address of the event: the ring, and 40 bytes for each event before it. The index
    // is the low word of the count: movzx ecx, ax; lea ecx, [ecx + ecx * 4];
    // lea ecx, [ecx * 8 + ring].
    put(code, LOAD, addresses.head);
    code.extend_from_slice(&[0x0F, 0xB7, 0xC8]);
    code.extend_from_slice(&[0x8D, 0x0C, 0x89]);
    put(code, &[0x8D, 0x0C, 0xCD], addresses.ring);
    let noted = [
        (UPDATE, addresses.update),
        (RESUME, addresses.resume),
        (BEFORE, addresses.before),
        (AFTER, addresses.after),
        (CALLER, addresses.caller),
    ];
    for (word, from) in noted {
        put(code, LOAD, from);
        keep(code, word);
    }
    for (word, offset) in (SLOTS..).zip(slots) {
        put(code, LOAD, addresses.slots);
        // mov eax, [eax + offset]
        put(code, &[0x8B, 0x80], offset as u32);
        keep(code, word);
    }
    put(code, LOAD, addresses.actor);
    keep(code, ACTOR);
    // mov eax, fs:[0x24]: the ID of the thread, in its environment block.
    put(code, &[0x64, 0xA1], 0x24);
    keep(code, THREAD);
    // The count goes up when the event is whole: lea eax, [eax + 1] between the two moves.
    put(code, LOAD, addresses.head);
    code.extend_from_slice(&[0x8D, 0x40, 0x01]);
    put(code, STORE, addresses.head);
    // mov ecx, [saved_ecx]
    put(code, &[0x8B, 0x0D], addresses.saved_ecx);
    put(code, LOAD, addresses.saved_eax);
    // jmp [resume]
    put(code, &[0xFF, 0x25], addresses.resume);
}

/// Appends the trampoline of the instruction `own` at `site`, `TRAMPOLINE` bytes at the
/// most. `at` is the address that the trampoline's first byte gets and `stub` that of the
/// stub. `depth` is the count of bytes from the stack pointer at the instruction to the
/// stack word that the event has as its caller, and without one that word is 0. The
/// instruction runs from the trampoline as it runs at its site, which holds for the
/// instructions that `writes` accepts: they name their memory by its address.
pub fn trampoline(
    code: &mut Vec<u8>,
    at: u32,
    addresses: &Addresses,
    stub: u32,
    site: u32,
    own: &[u8],
    depth: Option<u32>,
) {
    let start = code.len();
    put(code, STORE, addresses.saved_eax);
    put(code, LOAD, addresses.cursor);
    put(code, STORE, addresses.before);
    match depth {
        // mov eax, [esp + depth]
        Some(depth) => put(code, &[0x8B, 0x84, 0x24], depth),
        // mov eax, 0
        None => put(code, &[0xB8], 0),
    }
    put(code, STORE, addresses.caller);
    put(code, LOAD, addresses.saved_eax);
    code.extend_from_slice(own);
    put(code, STORE, addresses.saved_eax);
    put(code, LOAD, addresses.cursor);
    put(code, STORE, addresses.after);
    put(code, LOAD, addresses.saved_eax);
    // mov dword [resume], the address behind the instruction
    put(code, &[0xC7, 0x05], addresses.resume);
    code.extend_from_slice(&site.wrapping_add(own.len() as u32).to_le_bytes());
    let end = at.wrapping_add((code.len() - start) as u32);
    code.extend_from_slice(&jump(end, stub));
}

/// For the reader of the ring: of the events from `first` to below `head`, how many of the
/// oldest the writer can have overwritten when its count of all events is `now`. The
/// writer fills the place of the event with the number `now` before it counts it, and that
/// place is the one of the event `EVENTS` before it. The counts wrap around.
pub fn overwritten(first: u32, head: u32, now: u32) -> u32 {
    let behind = now.wrapping_sub(first);
    behind
        .saturating_sub(EVENTS - 1)
        .min(head.wrapping_sub(first))
}

/// Takes the events out of the ring: how many are lost since the reader took the last
/// out, and behind them those that the ring has, the oldest first, each as `event` makes
/// it of its words. `taken` is the count of the events that the reader has taken out or
/// given up, `head` loads the writer's count of all events, and `word` loads a word of the
/// ring by its index. The writer never waits, so the reader counts before it copies and
/// again behind the copy, and gives up what the writer can have overwritten meanwhile.
/// Events that find no memory are lost too.
pub fn take<E>(
    taken: &mut u32,
    mut head: impl FnMut() -> u32,
    mut word: impl FnMut(usize) -> u32,
    event: impl Fn([u32; WORDS]) -> E,
) -> (u32, Vec<E>) {
    let count = head();
    let lost = overwritten(*taken, count, count);
    let first = taken.wrapping_add(lost);
    let left = count.wrapping_sub(first);
    *taken = count;
    let mut events = Vec::new();
    if events.try_reserve_exact(left as usize).is_err() {
        return (lost.wrapping_add(left), events);
    }
    for number in (0..left).map(|index| first.wrapping_add(index)) {
        let start = (number % EVENTS) as usize * WORDS;
        events.push(event(array::from_fn(|index| word(start + index))));
    }
    let stale = overwritten(first, count, head());
    events.drain(..(stale as usize).min(events.len()));
    (lost.wrapping_add(stale), events)
}

/// A place of the game's code that the log changes: the address of an instruction, its
/// length, its bytes as the game has them, and as they are while the log is on, with other
/// bytes in the place of the first five. Behind the instruction both have zeros.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub at: u32,
    pub length: u8,
    pub game: [u8; 10],
    pub probed: [u8; 10],
}

/// The address of the instruction that an event of the ring is of: the one of these
/// places that ends at `behind`, where the game goes on behind its probe. An address
/// that no place ends at stays as it is.
pub fn instruction(places: &[Place], behind: u32) -> u32 {
    let ends = |place: &&Place| place.at.wrapping_add(place.length.into()) == behind;
    places.iter().find(ends).map_or(behind, |place| place.at)
}

/// A change of bytes of the game's code: the address, the bytes that the place holds and
/// the bytes that it gets.
pub type Change<const N: usize> = (u32, [u8; N], [u8; N]);

/// The changes that switch the log on, or off: for each place that holds what it is to
/// lose, its first five bytes. A place that holds what it is to get stays as it is. Fails
/// where a place that is to get its jump is neither the game's own nor that jump: other
/// code has changed it. One that is to go back and is not the log's stays. `read` copies
/// bytes of the game's code and is false where it cannot.
pub fn plan<'a>(
    places: impl Iterator<Item = &'a Place> + Clone,
    on: bool,
    mut read: impl FnMut(u32, &mut [u8]) -> bool,
) -> Result<Vec<Change<5>>, String> {
    let start = |bytes: [u8; 10]| {
        let [a, b, c, d, e, ..] = bytes;
        [a, b, c, d, e]
    };
    let mut changes = Vec::new();
    changes
        .try_reserve_exact(places.clone().count())
        .map_err(|_| "no memory for the changes of the code".to_owned())?;
    for place in places {
        let (from, to) = if on {
            (place.game, place.probed)
        } else {
            (place.probed, place.game)
        };
        let mut now = [0; 10];
        let read = now
            .get_mut(..usize::from(place.length))
            .is_some_and(|now| read(place.at, now));
        if read && now == from {
            changes.push((place.at, start(from), start(to)));
        } else if on && !(read && now == to) {
            return Err(format!(
                "the code at {:#010X} is not the game's own",
                place.at
            ));
        }
    }
    Ok(changes)
}

/// Writes the changes in their order, all of them or none. A place that cannot be written
/// gets its bytes of before back, since its write can have stopped inside it, and so do
/// those before it, the last first. `write` is false where it could not write, and the
/// error is the address of the place that could not be written. Nothing here allocates:
/// the agent calls this while the game thread is suspended.
pub fn write_all<const N: usize>(
    changes: &[Change<N>],
    mut write: impl FnMut(u32, &[u8; N]) -> bool,
) -> Result<(), u32> {
    for (index, (at, _, to)) in changes.iter().enumerate() {
        if !write(*at, to) {
            for (back, from, _) in changes.iter().take(index + 1).rev() {
                write(*back, from);
            }
            return Err(*at);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;
    use crate::collision_view::tests::random;

    const ADDRESSES: Addresses = Addresses {
        cursor: 0x0052_ADAC,
        saved_eax: 0x1002_0000,
        saved_ecx: 0x1002_0004,
        before: 0x1002_0008,
        after: 0x1002_000C,
        resume: 0x1002_0010,
        caller: 0x1002_0014,
        head: 0x1002_0018,
        update: 0x1002_001C,
        actor: 0x1002_0020,
        slots: 0x1002_0024,
        ring: 0x1005_0000,
    };

    /// The four forms of a write of the cursor, the second with each register.
    const FORMS: [&str; 11] = [
        "A3 AC AD 52 00",
        "89 05 AC AD 52 00",
        "89 0D AC AD 52 00",
        "89 15 AC AD 52 00",
        "89 1D AC AD 52 00",
        "89 25 AC AD 52 00",
        "89 2D AC AD 52 00",
        "89 35 AC AD 52 00",
        "89 3D AC AD 52 00",
        "FF 05 AC AD 52 00",
        "C7 05 AC AD 52 00 E0 C3 84 00",
    ];

    /// The bytes of a listing: hexadecimal pairs, with a comment behind `;` in each line.
    fn hex(listing: &str) -> Vec<u8> {
        let lines = listing.lines().map(|line| line.split(';').next().unwrap());
        let pairs = lines.flat_map(str::split_whitespace);
        pairs
            .map(|pair| u8::from_str_radix(pair, 16).unwrap())
            .collect()
    }

    #[test]
    fn the_four_forms_of_a_write() {
        let cursor = 0x0052_ADAC;
        for own in FORMS {
            assert!(writes(&hex(own), cursor), "{own}");
            assert!(!writes(&hex(own), cursor + 1), "{own}");
        }
        for other in [
            // Loads, stores through a register, a decrement, and each form a byte short
            // and a byte long.
            "A1 AC AD 52 00",
            "8B 0D AC AD 52 00",
            "89 08 AC AD 52 00",
            "89 4D AC AD 52 00",
            "89 8D AC AD 52 00",
            "FF 0D AC AD 52 00",
            "C7 45 AC AD 52 00 E0 C3 84 00",
            "A3 AC AD 52",
            "A3 AC AD 52 00 90",
            "89 0D AC AD 52",
            "89 0D AC AD 52 00 90",
            "FF 05 AC AD 52",
            "FF 05 AC AD 52 00 90",
            "C7 05 AC AD 52 00 E0 C3 84",
            "C7 05 AC AD 52 00 E0 C3 84 00 90",
            "",
        ] {
            assert!(!writes(&hex(other), cursor), "{other}");
        }
    }

    #[test]
    fn ranges_that_share_a_byte() {
        assert!(shares((100, 5), (104, 6)));
        assert!(shares((104, 6), (100, 5)));
        assert!(shares((100, 10), (103, 1)));
        assert!(!shares((100, 5), (105, 6)));
        assert!(!shares((105, 6), (100, 5)));
        // A range without a byte shares none, and a range can end with the last address.
        assert!(!shares((102, 0), (100, 5)));
        assert!(!shares((100, 5), (102, 0)));
        assert!(shares((u32::MAX - 4, 5), (u32::MAX, 1)));
        assert!(!shares((u32::MAX - 4, 4), (u32::MAX, 1)));
    }

    #[test]
    fn the_numbers_of_a_request() {
        let (call, slots) = (0x0040_891B, [-16, -20, -24]);
        let writes = [(0x0040_13F0, 5, Some(36)), (0x0040_5F40, 6, None)];
        assert_eq!(check(&writes, call, slots), Ok(()));
        let refused = |writes: &[(u32, u8, Option<u32>)], call, slots, words: &str| {
            let error = check(writes, call, slots).unwrap_err();
            assert!(error.contains(words), "{error}");
        };
        // The depth of a caller: a stack word, no deeper than the deepest of the game.
        assert_eq!(check(&[(0x0040_13F0, 5, Some(0))], call, slots), Ok(()));
        assert_eq!(
            check(&[(0x0040_13F0, 5, Some(DEEPEST))], call, slots),
            Ok(())
        );
        for depth in [1, 2, 6, DEEPEST - 2, DEEPEST + 4, 0x1000, u32::MAX - 3] {
            let writes = [(0x0040_13F0, 5, Some(36)), (0x0040_5F40, 6, Some(depth))];
            refused(&writes, call, slots, "the depth of 0x00405F40");
        }
        // The offsets of the stack words stay inside the agent's zeros.
        assert_eq!(check(&writes, call, [-4, -1024, -512]), Ok(()));
        for slots in [[-16, -20, 0], [-16, 4, -24], [-1028, -20, -24]] {
            refused(
                &writes,
                call,
                slots,
                "of a stack word is not from -1024 to -4",
            );
        }
        // And each is that of a word of the stack.
        for slots in [[-16, -18, -24], [-5, -20, -24], [-16, -20, -1023]] {
            refused(&writes, call, slots, "of a stack word is no multiple of 4");
        }
        // No two instructions share a byte, nor an instruction and the call.
        let twice = [writes[0], writes[1], writes[0]];
        refused(
            &twice,
            call,
            slots,
            "0x004013F0 and 0x004013F0 share a byte",
        );
        let inside = [writes[0], (0x0040_13F4, 6, None)];
        refused(
            &inside,
            call,
            slots,
            "0x004013F0 and 0x004013F4 share a byte",
        );
        refused(&writes, 0x0040_5F45, slots, "0x00405F40 and 0x00405F45");
        assert_eq!(check(&writes, 0x0040_5F46, slots), Ok(()));
        assert_eq!(check(&writes, 0x0040_5F3B, slots), Ok(()));
        // As many instructions as the agent's memory for the code has room for.
        let many =
            |count: u32| -> Vec<_> { (0..count).map(|index| (16 * index, 5, None)).collect() };
        assert_eq!(check(&many(MOST as u32), u32::MAX - 4, slots), Ok(()));
        refused(&many(MOST as u32 + 1), call, slots, "not 1 to 1024");
        refused(&[], call, slots, "not 1 to 1024");
    }

    #[test]
    fn the_jump_of_a_site() {
        // Forward, from a store of the US game to code of the agent.
        assert_eq!(
            jump(0x0040_13F0, 0x1004_0000),
            [0xE9, 0x0B, 0xEC, 0xC3, 0x0F]
        );
        // Backward, and across the end of the address space.
        assert_eq!(
            jump(0x1004_0037, 0x1000_1200),
            [0xE9, 0xC4, 0x11, 0xFC, 0xFF]
        );
        assert_eq!(
            jump(0x0040_13F0, 0xE012_0099),
            [0xE9, 0xA4, 0xEC, 0xD1, 0xDF]
        );
    }

    #[test]
    fn the_stub() {
        let mut code = Vec::new();
        stub(&mut code, &ADDRESSES, [-16, -20, -24]);
        let expected = hex("89 0D 04 00 02 10       ; mov [saved_ecx], ecx
             A1 18 00 02 10          ; mov eax, [head]
             0F B7 C8                ; movzx ecx, ax
             8D 0C 89                ; lea ecx, [ecx + ecx * 4]
             8D 0C CD 00 00 05 10    ; lea ecx, [ecx * 8 + ring]
             A1 1C 00 02 10          ; mov eax, [update]
             89 41 00                ; mov [ecx], eax
             A1 10 00 02 10          ; mov eax, [resume]
             89 41 04                ; mov [ecx + 4], eax
             A1 08 00 02 10          ; mov eax, [before]
             89 41 08                ; mov [ecx + 8], eax
             A1 0C 00 02 10          ; mov eax, [after]
             89 41 0C                ; mov [ecx + 12], eax
             A1 14 00 02 10          ; mov eax, [caller]
             89 41 10                ; mov [ecx + 16], eax
             A1 24 00 02 10          ; mov eax, [slots]
             8B 80 F0 FF FF FF       ; mov eax, [eax - 16]
             89 41 14                ; mov [ecx + 20], eax
             A1 24 00 02 10          ; mov eax, [slots]
             8B 80 EC FF FF FF       ; mov eax, [eax - 20]
             89 41 18                ; mov [ecx + 24], eax
             A1 24 00 02 10          ; mov eax, [slots]
             8B 80 E8 FF FF FF       ; mov eax, [eax - 24]
             89 41 1C                ; mov [ecx + 28], eax
             A1 20 00 02 10          ; mov eax, [actor]
             89 41 20                ; mov [ecx + 32], eax
             64 A1 24 00 00 00       ; mov eax, fs:[0x24]
             89 41 24                ; mov [ecx + 36], eax
             A1 18 00 02 10          ; mov eax, [head]
             8D 40 01                ; lea eax, [eax + 1]
             A3 18 00 02 10          ; mov [head], eax
             8B 0D 04 00 02 10       ; mov ecx, [saved_ecx]
             A1 00 00 02 10          ; mov eax, [saved_eax]
             FF 25 10 00 02 10       ; jmp [resume]");
        assert_eq!(code, expected);
        assert_eq!(code.len(), STUB);
        // The two scales of the stub make the length of an event.
        assert_eq!(5 * 8, 4 * WORDS);
    }

    #[test]
    fn the_trampolines() {
        // A store of ecx with a depth, at 0x00405F40 of the US game.
        let (at, stub) = (0x1004_003C, 0x1000_1200);
        let mut code = vec![0x90];
        let own = hex("89 0D AC AD 52 00");
        trampoline(
            &mut code,
            at,
            &ADDRESSES,
            stub,
            0x0040_5F40,
            &own,
            Some(0x54),
        );
        let expected = hex("90
             A3 00 00 02 10                  ; mov [saved_eax], eax
             A1 AC AD 52 00                  ; mov eax, [cursor]
             A3 08 00 02 10                  ; mov [before], eax
             8B 84 24 54 00 00 00            ; mov eax, [esp + 0x54]
             A3 14 00 02 10                  ; mov [caller], eax
             A1 00 00 02 10                  ; mov eax, [saved_eax]
             89 0D AC AD 52 00               ; the game's: mov [cursor], ecx
             A3 00 00 02 10                  ; mov [saved_eax], eax
             A1 AC AD 52 00                  ; mov eax, [cursor]
             A3 0C 00 02 10                  ; mov [after], eax
             A1 00 00 02 10                  ; mov eax, [saved_eax]
             C7 05 10 00 02 10 46 5F 40 00   ; mov dword [resume], 0x00405F46
             E9 7B 11 FC FF                  ; jmp stub");
        assert_eq!(code, expected);

        // Each form and each register, with a depth and without one: the game's
        // instruction between the same bytes, the address behind it, and the jump to the
        // stub from the trampoline's own end.
        let (before, behind) = (&expected[1..33], &expected[39..65]);
        for form in FORMS {
            let own = hex(form);
            let site = 0x0048_E965;
            let mut code = Vec::new();
            trampoline(&mut code, at, &ADDRESSES, stub, site, &own, Some(0x54));
            let length = 67 + own.len();
            assert_eq!(code.len(), length, "{form}");
            assert!(code.len() <= TRAMPOLINE, "{form}");
            let resume = (site + own.len() as u32).to_le_bytes();
            let end = jump(at + length as u32 - 5, stub);
            assert_eq!(
                code,
                [before, &own, behind, &resume, &end].concat(),
                "{form}"
            );

            // Without a depth the caller is 0: mov eax, 0 in the place of the stack word.
            let mut shorter = Vec::new();
            trampoline(&mut shorter, at, &ADDRESSES, stub, site, &own, None);
            let end = jump(at + length as u32 - 7, stub);
            let start = [&before[..15], &[0xB8, 0, 0, 0, 0], &before[22..]].concat();
            assert_eq!(
                shorter,
                [&start, &own, behind, &resume, &end].concat(),
                "{form}"
            );
        }
    }

    const EAX: usize = 0;
    const ESP: usize = 4;

    /// The flags that an instruction of arithmetic changes: carry, parity, adjust, zero,
    /// sign and overflow. And the direction flag.
    const CARRY: u32 = 0x001;
    const ARITHMETIC: u32 = 0x8D5;
    const DIRECTION: u32 = 0x400;

    /// What a part of the machine's memory is for.
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        /// Instructions: run, and neither read nor written.
        Code,
        /// What the code may read and write.
        Data,
        /// What it may read alone: the stack and the block of the thread.
        Fixed,
    }

    /// A machine that runs the forms of instructions that the probes are made of, and
    /// fails for any other: `mov` between `eax` and an address, also through `fs`, `mov`
    /// between a register and memory, `mov` of a number to `eax` or to memory, `movzx` of a
    /// register, `lea`, `inc` of memory, and `jmp` to a distance or through memory. It
    /// fails for a read or a write outside its memory, for a write of what is fixed, and
    /// keeps the address of every word that the code reads or writes.
    #[derive(Clone)]
    struct Machine {
        registers: [u32; 8],
        flags: u32,
        eip: u32,
        memory: Vec<(u32, Vec<u8>, Kind)>,
        fs: u32,
        reads: Vec<u32>,
        writes: Vec<u32>,
    }

    /// What an instruction names beside a register: a register, or memory by its address.
    enum Operand {
        Register(usize),
        Memory(u32),
    }

    impl Machine {
        /// The bytes of a word of memory of one of these kinds.
        fn bytes(&mut self, address: u32, kinds: &[Kind]) -> Result<&mut [u8], String> {
            let found = self.memory.iter_mut().find(|(start, bytes, kind)| {
                let end = u64::from(*start) + bytes.len() as u64;
                address >= *start && u64::from(address) + 4 <= end && kinds.contains(kind)
            });
            let (start, bytes, _) = found.ok_or(format!("no such memory at {address:#010X}"))?;
            let offset = (address - *start) as usize;
            Ok(&mut bytes[offset..offset + 4])
        }

        fn load(&mut self, address: u32) -> Result<u32, String> {
            self.reads.push(address);
            let bytes = self.bytes(address, &[Kind::Data, Kind::Fixed])?;
            Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
        }

        fn store(&mut self, address: u32, value: u32) -> Result<(), String> {
            self.writes.push(address);
            let bytes = self.bytes(address, &[Kind::Data])?;
            bytes.copy_from_slice(&value.to_le_bytes());
            Ok(())
        }

        /// A word of memory as it is, for the test itself.
        fn peek(&mut self, address: u32) -> u32 {
            let bytes = self.bytes(address, &[Kind::Data, Kind::Fixed]).unwrap();
            u32::from_le_bytes(bytes.try_into().unwrap())
        }

        /// A number of the instruction at the instruction pointer, of one byte or of four.
        fn code(&mut self, at: u32, length: usize) -> Result<u32, String> {
            let found = self.memory.iter().find(|(start, bytes, kind)| {
                let end = u64::from(*start) + bytes.len() as u64;
                at >= *start && u64::from(at) + length as u64 <= end && *kind == Kind::Code
            });
            let (start, bytes, _) = found.ok_or(format!("no code at {at:#010X}"))?;
            let mut number = [0; 4];
            let offset = (at - *start) as usize;
            number[..length].copy_from_slice(&bytes[offset..offset + length]);
            Ok(u32::from_le_bytes(number))
        }

        /// The register and the operand that the bytes at `at` name, and their length.
        fn operands(&mut self, at: u32) -> Result<(usize, Operand, u32), String> {
            let byte = self.code(at, 1)?;
            let (mode, register, rm) = (byte >> 6, (byte >> 3 & 7) as usize, byte & 7);
            if mode == 3 {
                return Ok((register, Operand::Register(rm as usize), 1));
            }
            let mut length = 1;
            let mut address = self.registers[rm as usize];
            if rm == 4 {
                // A scaled index and a base, which is a number in the place of ebp.
                let sib = self.code(at + 1, 1)?;
                let (scale, index, base) = (sib >> 6, (sib >> 3 & 7) as usize, sib & 7);
                length += 1;
                address = if base == 5 && mode == 0 {
                    length += 4;
                    self.code(at + 2, 4)?
                } else {
                    self.registers[base as usize]
                };
                if index != ESP {
                    address = address.wrapping_add(self.registers[index] << scale);
                }
            } else if rm == 5 && mode == 0 {
                address = self.code(at + 1, 4)?;
                length += 4;
            }
            if mode == 1 {
                let offset = self.code(at + length, 1)? as u8 as i8;
                address = address.wrapping_add(offset as u32);
                length += 1;
            } else if mode == 2 {
                address = address.wrapping_add(self.code(at + length, 4)?);
                length += 4;
            }
            Ok((register, Operand::Memory(address), length))
        }

        /// Runs the instruction at the instruction pointer.
        fn step(&mut self) -> Result<(), String> {
            let start = self.eip;
            let unknown = |what: &str| Err(format!("{what} at {start:#010X}"));
            let through_fs = self.code(start, 1)? == 0x64;
            let at = start + u32::from(through_fs) + 1;
            let opcode = self.code(at - 1, 1)?;
            if through_fs && opcode != 0xA1 {
                return unknown("fs before another instruction than a load of eax");
            }
            self.eip = match opcode {
                0xA1 => {
                    let address = self.code(at, 4)?;
                    let base = if through_fs { self.fs } else { 0 };
                    self.registers[EAX] = self.load(base.wrapping_add(address))?;
                    at + 4
                }
                0xA3 => {
                    let address = self.code(at, 4)?;
                    self.store(address, self.registers[EAX])?;
                    at + 4
                }
                0x89 | 0x8B | 0x8D => {
                    let (register, operand, length) = self.operands(at)?;
                    match (opcode, operand) {
                        (0x89, Operand::Memory(address)) => {
                            self.store(address, self.registers[register])?
                        }
                        (0x8B, Operand::Memory(address)) => {
                            self.registers[register] = self.load(address)?
                        }
                        (0x8D, Operand::Memory(address)) => self.registers[register] = address,
                        _ => return unknown("a move between registers"),
                    }
                    at + length
                }
                0xB8 => {
                    self.registers[EAX] = self.code(at, 4)?;
                    at + 4
                }
                0xC7 => {
                    let (0, Operand::Memory(address), length) = self.operands(at)? else {
                        return unknown("another instruction of C7");
                    };
                    let number = self.code(at + length, 4)?;
                    self.store(address, number)?;
                    at + length + 4
                }
                0xFF => match self.operands(at)? {
                    (0, Operand::Memory(address), length) => {
                        let value = self.load(address)?;
                        let result = value.wrapping_add(1);
                        // Every flag of arithmetic but the carry is the result's.
                        let mut flags = self.flags & !(ARITHMETIC & !CARRY);
                        flags |= u32::from(value == 0x7FFF_FFFF) << 11;
                        flags |= u32::from(result >> 31 != 0) << 7;
                        flags |= u32::from(result == 0) << 6;
                        flags |= u32::from(value & 0xF == 0xF) << 4;
                        let even = (result as u8).count_ones().is_multiple_of(2);
                        flags |= u32::from(even) << 2;
                        self.flags = flags;
                        self.store(address, result)?;
                        at + length
                    }
                    (4, Operand::Memory(address), _) => self.load(address)?,
                    _ => return unknown("another instruction of FF"),
                },
                0xE9 => (at + 4).wrapping_add(self.code(at, 4)?),
                0x0F => {
                    let (0xB7, Ok((register, Operand::Register(from), length))) =
                        (self.code(at, 1)?, self.operands(at + 1))
                    else {
                        return unknown("another instruction of 0F");
                    };
                    self.registers[register] = self.registers[from] & 0xFFFF;
                    at + 1 + length
                }
                _ => return unknown("another instruction"),
            };
            Ok(())
        }

        /// Runs until the instruction pointer is `end`. Returns how many instructions ran.
        fn run(&mut self, end: u32) -> Result<usize, String> {
            for ran in 0..100 {
                if self.eip == end {
                    return Ok(ran);
                }
                self.step()?;
            }
            Err("the code does not end".into())
        }
    }

    /// Where the test has the game's instruction, the code of the probes, the variables
    /// behind those that `ADDRESSES` names, the stack and the block of the thread.
    const SITE: u32 = 0x0040_5F40;
    const PROBES: u32 = 0x0A3C_0000;
    const ZEROS_END: u32 = ADDRESSES.slots + 4 + 4 * ZEROS as u32;
    const STACK: u32 = 0x0019_E000;
    const THREAD_BLOCK: u32 = 0x7FFD_E000;
    const OFFSETS: [i32; 3] = [-16, -20, -24];

    /// A state of the game at an instruction that writes the cursor.
    struct Case<'a> {
        own: &'a [u8],
        depth: Option<u32>,
        /// Whether an update of the log is under way: the stack words are then the
        /// game's, and the agent's zeros otherwise.
        updating: bool,
        /// The count of all events, and the flags.
        head: u32,
        flags: u32,
    }

    /// Runs the game's instruction of a case by itself and through its probe, and fails
    /// unless the probe leaves the registers, the flags, the stack and the cursor as the
    /// instruction does, goes on behind it, appends the event and reads and writes nothing
    /// else. `random` gives every other number of the case. Returns how many instructions
    /// the probe ran.
    fn probe(case: &Case, random: &impl Fn(usize) -> usize) -> Result<usize, String> {
        let word = || random(usize::MAX) as u32;
        let own = case.own;
        let end = SITE + own.len() as u32;
        let mut code = Vec::new();
        stub(&mut code, &ADDRESSES, OFFSETS);
        let at = PROBES + code.len() as u32;
        trampoline(&mut code, at, &ADDRESSES, PROBES, SITE, own, case.depth);
        // The game's code around the instruction, which nothing runs.
        let mut game = vec![0xCC; 64];
        game[16..16 + own.len()].copy_from_slice(own);
        let mut probed = game.clone();
        probed[16..21].copy_from_slice(&jump(SITE, at));

        let mut variables = vec![0; (ZEROS_END - ADDRESSES.saved_eax) as usize];
        // What the variables have of the probe before: nothing that the event may keep.
        for stale in variables.as_chunks_mut::<4>().0.iter_mut().take(6) {
            stale.copy_from_slice(&word().to_le_bytes());
        }
        let (update, actor, thread) = (word(), word(), word());
        let stack: Vec<u8> = (0..0x2000).map(|_| random(256) as u8).collect();
        // The stack pointer is no multiple of 4 in a part of the cases. The words of the
        // update are above it, where the game has the frame of its update function.
        let esp = STACK + 0x100 + random(0x400) as u32;
        let base = if case.updating {
            STACK + 0x1800 + 4 * random(0x100) as u32
        } else {
            ZEROS_END
        };
        let set = |variables: &mut [u8], address: u32, value: u32| {
            let offset = (address - ADDRESSES.saved_eax) as usize;
            variables[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        };
        set(&mut variables, ADDRESSES.head, case.head);
        set(&mut variables, ADDRESSES.update, update);
        set(&mut variables, ADDRESSES.actor, actor);
        set(&mut variables, ADDRESSES.slots, base);
        let event = ADDRESSES.ring + 4 * WORDS as u32 * (case.head & 0xFFFF);
        let mut block = vec![0; 0x40];
        block[0x24..0x28].copy_from_slice(&thread.to_le_bytes());
        let mut registers: [u32; 8] = array::from_fn(|_| word());
        registers[ESP] = esp;
        // The carry and the cursor of an increment that would carry, in some cases.
        let cursor = match random(4) {
            0 => 0xFFFF_FFFF,
            1 => 0x7FFF_FFFF,
            _ => 0x0084_C3E0 + random(2048) as u32,
        };
        let machine = |game: Vec<u8>| Machine {
            registers,
            flags: case.flags,
            eip: SITE,
            memory: vec![
                (SITE - 16, game, Kind::Code),
                (PROBES, code.clone(), Kind::Code),
                (ADDRESSES.cursor, cursor.to_le_bytes().to_vec(), Kind::Data),
                (ADDRESSES.saved_eax, variables.clone(), Kind::Data),
                // The ring has no other place than that of the event.
                (event, vec![0x55; 4 * WORDS], Kind::Data),
                (STACK, stack.clone(), Kind::Fixed),
                (THREAD_BLOCK, block.clone(), Kind::Fixed),
            ],
            fs: THREAD_BLOCK,
            reads: Vec::new(),
            writes: Vec::new(),
        };

        // The instruction by itself.
        let mut alone = machine(game);
        alone.step()?;
        assert_eq!(alone.eip, end);
        assert_eq!(alone.writes, [ADDRESSES.cursor]);
        // And through its probe.
        let mut through = machine(probed);
        let ran = through.run(end)?;
        let differs = |what: &str| Err(format!("{what} differ"));
        if through.registers != alone.registers {
            return differs("the registers");
        }
        if through.flags != alone.flags {
            return differs("the flags");
        }
        let after = alone.peek(ADDRESSES.cursor);
        if through.peek(ADDRESSES.cursor) != after {
            return differs("the cursors");
        }
        // The event with its ten numbers, at the place that the count names.
        let caller = case.depth.map_or(0, |depth| alone.peek(esp + depth));
        let slots = OFFSETS.map(|offset| alone.peek(base.wrapping_add(offset as u32)));
        let mut expected = [0; WORDS];
        expected[UPDATE] = update;
        expected[RESUME] = end;
        expected[BEFORE] = cursor;
        expected[AFTER] = after;
        expected[CALLER] = caller;
        expected[SLOTS..SLOTS + 3].copy_from_slice(&slots);
        expected[ACTOR] = actor;
        expected[THREAD] = thread;
        let words: [u32; WORDS] = array::from_fn(|word| through.peek(event + 4 * word as u32));
        if words != expected {
            return Err(format!("the event is {words:X?}, not {expected:X?}"));
        }
        if through.peek(ADDRESSES.head) != case.head.wrapping_add(1) {
            return differs("the counts of the events");
        }
        // What the probe wrote: the cursor, as the instruction does, seven variables and
        // the event. And what it read: the cursor, the variables, the stack word of the
        // caller, the three stack words and the ID of the thread.
        let written = [
            ADDRESSES.cursor,
            ADDRESSES.saved_eax,
            ADDRESSES.saved_ecx,
            ADDRESSES.before,
            ADDRESSES.after,
            ADDRESSES.resume,
            ADDRESSES.caller,
            ADDRESSES.head,
        ];
        let event = (0..WORDS as u32).map(|word| event + 4 * word);
        let written: BTreeSet<u32> = written.into_iter().chain(event).collect();
        if BTreeSet::from_iter(through.writes.iter().copied()) != written {
            return differs("the places that the probe wrote and those of its event");
        }
        let cursor_writes = through.writes.iter().filter(|&&at| at == ADDRESSES.cursor);
        if cursor_writes.count() != 1 {
            return differs("the writes of the cursor");
        }
        let read = [
            ADDRESSES.cursor,
            ADDRESSES.saved_eax,
            ADDRESSES.saved_ecx,
            ADDRESSES.before,
            ADDRESSES.after,
            ADDRESSES.resume,
            ADDRESSES.caller,
            ADDRESSES.head,
            ADDRESSES.update,
            ADDRESSES.actor,
            ADDRESSES.slots,
            THREAD_BLOCK + 0x24,
        ];
        let slots = OFFSETS.map(|offset| base.wrapping_add(offset as u32));
        let caller = case.depth.map(|depth| esp + depth);
        let read: BTreeSet<u32> = read.into_iter().chain(slots).chain(caller).collect();
        if BTreeSet::from_iter(through.reads.iter().copied()) != read {
            return differs("the places that the probe read and those that it may read");
        }
        Ok(ran)
    }

    #[test]
    fn the_code_of_a_probe_runs_as_its_instruction() {
        let random = random();
        let word = || random(usize::MAX) as u32;
        let mut most = 0;
        for own in FORMS.map(hex) {
            for depth in [None, Some(0), Some(84), Some(DEEPEST)] {
                for head in [0, 1, 0xFFFF, 0x1_0000, 0x7FFF_FFFF, u32::MAX, word()] {
                    // No flag set, each one set, and some of them.
                    let all = ARITHMETIC | DIRECTION;
                    for flags in [0, all, word() & all, word() & all] {
                        for updating in [false, true] {
                            let case = Case {
                                own: &own,
                                depth,
                                updating,
                                head,
                                flags,
                            };
                            let ran = probe(&case, &random);
                            let ran = ran.unwrap_or_else(|error| {
                                panic!("{own:02X?} {depth:?} {head:#X} {flags:#X}: {error}")
                            });
                            most = most.max(ran);
                        }
                    }
                }
            }
        }
        // The jump, the trampoline with the game's instruction, and the stub.
        assert_eq!(most, 1 + 13 + 34);
    }

    #[test]
    fn what_the_writer_overwrites() {
        let full = EVENTS - 1;
        // Before the copy: the ring holds one event less than it has places.
        assert_eq!(overwritten(0, 0, 0), 0);
        assert_eq!(overwritten(10, 10 + full, 10 + full), 0);
        assert_eq!(overwritten(10, 11 + full, 11 + full), 1);
        assert_eq!(
            overwritten(10, 10 + 3 * EVENTS, 10 + 3 * EVENTS),
            2 * EVENTS + 1
        );
        // After the copy: the writer has gone on by some events.
        assert_eq!(overwritten(10, 110, 110), 0);
        assert_eq!(overwritten(10, 110, 10 + full), 0);
        assert_eq!(overwritten(10, 110, 11 + full), 1);
        assert_eq!(overwritten(10, 110, 60 + full), 50);
        // No more than were copied.
        assert_eq!(overwritten(10, 110, 110 + full), 100);
        assert_eq!(overwritten(10, 110, 10 + 5 * EVENTS), 100);
        // The counts wrap around.
        let first = u32::MAX - 5;
        assert_eq!(overwritten(first, first.wrapping_add(20), 14), 0);
        assert_eq!(
            overwritten(first, first.wrapping_add(20), full.wrapping_add(4)),
            10
        );
    }

    /// What the word `word` of the event with this number holds.
    fn content(number: u32, word: usize) -> u32 {
        number.wrapping_mul(0x9E37_79B1) ^ (word as u32).wrapping_mul(0x85EB_CA6B)
    }

    /// The ring and its one writer, which fills an event word by word and counts it last.
    struct Ring {
        words: Vec<u32>,
        head: u32,
        /// The words of the event in flight that are written.
        written: usize,
    }

    impl Ring {
        fn new(head: u32) -> Self {
            Self {
                words: vec![0; EVENTS as usize * WORDS],
                head,
                written: 0,
            }
        }

        /// So many stores of the writer, of which the count of an event is one.
        fn steps(&mut self, count: usize) {
            for _ in 0..count {
                if self.written == WORDS {
                    self.head = self.head.wrapping_add(1);
                    self.written = 0;
                } else {
                    let first = (self.head % EVENTS) as usize * WORDS;
                    self.words[first + self.written] = content(self.head, self.written);
                    self.written += 1;
                }
            }
        }
    }

    #[test]
    fn the_reader_beside_the_writer() {
        let random = random();
        let (mut replies, mut delivered, mut lost_events) = (0, 0u64, 0u64);
        let (mut full, mut laps, mut partly, mut wrapped) = (0, 0, 0, 0);
        let (stores, places) = (WORDS + 1, EVENTS as usize);
        for round in 0..9 {
            // The count starts anywhere, also right below its wrap-around.
            let start = match round % 3 {
                0 => 0,
                1 => u32::MAX - random(3 * places) as u32,
                _ => random(usize::MAX) as u32,
            };
            let ring = RefCell::new(Ring::new(start));
            let mut taken = start;
            for _ in 0..12 {
                // Between two replies: nothing, a few events, most of a ring, a ring but
                // for an event or two, or more than a ring.
                let between = match random(6) {
                    0 => 0,
                    1 => random(40),
                    2 => random(stores * 70_000),
                    3 => stores * (places - 3) + random(60),
                    4 => random(stores * 150_000),
                    _ => random(stores * 3_000),
                };
                ring.borrow_mut().steps(between);
                // During the copy the writer rests, crawls or laps the reader: it goes on
                // before a load of the reader, by one store or by many, at the two
                // counts and at about eight words of the copy.
                let pace = [0, 3, 300, 30_000, 1_000_000][random(5)];
                let writer_goes_on = || {
                    if pace != 0 {
                        ring.borrow_mut().steps(1 + random(pace));
                    }
                };
                let (before, counts) = (taken, RefCell::new(Vec::new()));
                let head = || {
                    writer_goes_on();
                    counts.borrow_mut().push(ring.borrow().head);
                    ring.borrow().head
                };
                let word = |index: usize| {
                    let left = counts.borrow()[0].wrapping_sub(before).min(EVENTS);
                    if random(left as usize * WORDS) < 8 {
                        writer_goes_on();
                    }
                    ring.borrow().words[index]
                };
                let (lost, events) = take(&mut taken, head, word, |words| words);
                let (count, now) = (counts.borrow()[0], counts.borrow()[1]);
                // The reply ends at the count that the reader read first. What it lacks of
                // the events since the reply before is lost.
                assert_eq!(taken, count);
                assert!(events.len() < places);
                let since = count.wrapping_sub(before);
                assert_eq!(lost + events.len() as u32, since);
                // Each event is whole, and they are in their order.
                let first = count.wrapping_sub(events.len() as u32);
                for (number, event) in (0..).map(|index| first.wrapping_add(index)).zip(&events) {
                    let whole = array::from_fn(|word| content(number, word));
                    assert_eq!(*event, whole, "event {number:#X} of {count:#X}, {now:#X}");
                }
                replies += 1;
                delivered += events.len() as u64;
                lost_events += u64::from(lost);
                full += u32::from(events.len() == places - 1);
                laps += u32::from(lost >= EVENTS);
                partly += u32::from(lost != 0 && !events.is_empty());
                wrapped += u32::from(count < before);
            }
        }
        // What the replies had among them: a ring that is full, a lap of the writer and
        // more, events lost beside events delivered, and a count that wrapped around.
        assert_eq!(replies, 108);
        assert!(delivered > 1_000_000 && lost_events > 1_000_000);
        assert!(full > 0 && laps > 0 && partly > 10 && wrapped > 0);
    }

    /// A reader that takes the ring to hold as many events as it has places delivers an
    /// event that the writer is filling.
    #[test]
    fn the_ring_holds_one_event_less_than_it_has_places() {
        let mut ring = Ring::new(0);
        // The writer has counted as many events as the ring has places, and has stored
        // three words of the next, in the place of the oldest.
        ring.steps((WORDS + 1) * EVENTS as usize + 3);
        let mut taken = 0;
        let (lost, events) = take(
            &mut taken,
            || ring.head,
            |index| ring.words[index],
            |words| words,
        );
        assert_eq!((lost, events.len()), (1, EVENTS as usize - 1));
        assert_eq!(events[0][AFTER], content(1, AFTER));
        assert_eq!(ring.words[AFTER], content(0, AFTER));
        assert_eq!(ring.words[BEFORE], content(EVENTS, BEFORE));
    }

    /// The game's code of a test, by address.
    type Code = BTreeMap<u32, u8>;

    fn code(places: &[Place], probed: &[bool]) -> Code {
        let mut code = Code::new();
        for (place, probed) in places.iter().zip(probed) {
            let bytes = if *probed { place.probed } else { place.game };
            let bytes = &bytes[..usize::from(place.length)];
            code.extend((place.at..).zip(bytes.iter().copied()));
        }
        code
    }

    fn reader(code: &Code) -> impl Fn(u32, &mut [u8]) -> bool {
        |at, bytes| {
            let mut read = (at..).zip(bytes.iter_mut());
            read.all(|(at, byte)| code.get(&at).map(|held| *byte = *held).is_some())
        }
    }

    /// The place of an instruction, with a jump to its trampoline, or of a call.
    fn place(at: u32, own: &str, to: u32) -> Place {
        let own = hex(own);
        let mut game = [0; 10];
        game[..own.len()].copy_from_slice(&own);
        let mut probed = game;
        probed[..5].copy_from_slice(&jump(at, to));
        if own[0] == 0xE8 {
            probed[0] = 0xE8;
        }
        Place {
            at,
            length: own.len() as u8,
            game,
            probed,
        }
    }

    fn places() -> [Place; 4] {
        [
            place(0x0040_13F0, "A3 AC AD 52 00", 0x0A3C_0099),
            place(0x0040_5F40, "89 0D AC AD 52 00", 0x0A3C_00E1),
            place(0x0048_E965, "C7 05 AC AD 52 00 E0 C3 84 00", 0x0A3C_012A),
            place(0x0040_891B, "E8 60 E8 FF FF", 0x7975_D700),
        ]
    }

    #[test]
    fn the_instruction_of_an_event() {
        let places = places();
        // The address behind an instruction names it, of five, six and ten bytes.
        assert_eq!(instruction(&places, 0x0040_13F5), 0x0040_13F0);
        assert_eq!(instruction(&places, 0x0040_5F46), 0x0040_5F40);
        assert_eq!(instruction(&places, 0x0048_E96F), 0x0048_E965);
        // An address that no place ends at stays as it is.
        for behind in [0x0040_5F40, 0x0040_5F45, 0x0040_5F47, 0] {
            assert_eq!(instruction(&places, behind), behind);
        }
        assert_eq!(instruction(&[], 0x0040_13F5), 0x0040_13F5);
    }

    #[test]
    fn the_changes_of_a_switch() {
        let places = places();
        let start = |bytes: [u8; 10]| <[u8; 5]>::try_from(&bytes[..5]).unwrap();
        let on = |place: &Place| (place.at, start(place.game), start(place.probed));
        let off = |place: &Place| (place.at, start(place.probed), start(place.game));
        // On: every place that holds the game's bytes gets its jump, and one that has
        // the jump stays as it is.
        let game = code(&places, &[false; 4]);
        let changes = plan(places.iter(), true, reader(&game)).unwrap();
        assert_eq!(changes, places.each_ref().map(on));
        let mixed = code(&places, &[false, true, false, true]);
        let changes = plan(places.iter(), true, reader(&mixed)).unwrap();
        assert_eq!(changes, [on(&places[0]), on(&places[2])]);
        assert_eq!(
            plan(places.iter(), true, reader(&code(&places, &[true; 4]))),
            Ok(vec![])
        );
        // Off: every place that holds its jump gets the game's bytes, and the others stay.
        let probed = code(&places, &[true; 4]);
        let changes = plan(places.iter(), false, reader(&probed)).unwrap();
        assert_eq!(changes, places.each_ref().map(off));
        let changes = plan(places.iter(), false, reader(&mixed)).unwrap();
        assert_eq!(changes, [off(&places[1]), off(&places[3])]);
        assert_eq!(plan(places.iter(), false, reader(&game)), Ok(vec![]));
        assert_eq!(plan([].iter(), true, reader(&game)), Ok(vec![]));

        // Other code at a place: in its first bytes or behind them.
        for (at, byte) in [
            (0x0040_5F41_u32, 0x15),
            (0x0048_E96E, 0x01),
            (0x0040_891B, 0xE9),
        ] {
            let place = places.iter().find(|place| at.wrapping_sub(place.at) < 10);
            let place = place.unwrap();
            let refused = format!("the code at {:#010X} is not the game's own", place.at);
            let others = places.iter().filter(|other| other.at != place.at);
            for (mut other, back) in [
                (game.clone(), vec![]),
                (probed.clone(), others.map(off).collect()),
            ] {
                other.insert(at, byte);
                assert_eq!(
                    plan(places.iter(), true, reader(&other)),
                    Err(refused.clone())
                );
                // Off leaves such a place as it is.
                assert_eq!(plan(places.iter(), false, reader(&other)), Ok(back));
            }
        }
        // And code that cannot be read.
        let mut short = game.clone();
        short.remove(&0x0048_E96E);
        assert!(plan(places.iter(), true, reader(&short)).is_err());
        assert_eq!(plan(places.iter(), false, reader(&short)), Ok(vec![]));
    }

    /// The writes of a switch in their order, each an address and its bytes.
    type Writes = Vec<(u32, [u8; 5])>;

    /// Writes changes to the code of a test. The write with the number `fails.0` of all
    /// writes stops when it has written `fails.1` bytes. Returns the result and the
    /// writes in their order.
    fn switch(
        code: &mut Code,
        changes: &[Change<5>],
        fails: Option<(usize, usize)>,
    ) -> (Result<(), u32>, Writes) {
        let mut writes = Vec::new();
        let write = |at: u32, bytes: &[u8; 5]| {
            let written = match fails {
                Some((failing, part)) if writes.len() == failing => part,
                _ => 5,
            };
            writes.push((at, *bytes));
            code.extend((at..).zip(bytes.iter().copied()).take(written));
            written == 5
        };
        let result = write_all(changes, write);
        (result, writes)
    }

    #[test]
    fn a_write_that_fails_takes_the_others_back() {
        let places = places();
        let game = code(&places, &[false; 4]);
        let probed = code(&places, &[true; 4]);
        for (from, to, on) in [(&game, &probed, true), (&probed, &game, false)] {
            let changes = plan(places.iter(), on, reader(from)).unwrap();
            // Every write succeeds: the places have their new bytes.
            let mut now = from.clone();
            let (result, writes) = switch(&mut now, &changes, None);
            assert_eq!((result, &now), (Ok(()), to));
            assert_eq!(writes.len(), 4);

            // A write fails, at each place, with nothing written and with a part: the
            // place and those before it have their bytes of before again, the last
            // first, and those behind it were never written.
            for (failing, part) in [(0, 0), (0, 2), (1, 0), (2, 4), (3, 0), (3, 1)] {
                let mut now = from.clone();
                let (result, writes) = switch(&mut now, &changes, Some((failing, part)));
                let failed = Err(changes[failing].0);
                assert_eq!((result, &now), (failed, from), "{failing} {part}");
                let forth = changes
                    .iter()
                    .take(failing + 1)
                    .map(|&(at, _, to)| (at, to));
                let back = changes.iter().take(failing + 1).rev();
                let back = back.map(|&(at, from, _)| (at, from));
                assert_eq!(writes, forth.chain(back).collect::<Vec<_>>());
            }

            // A place that cannot be written at all is not written back either: those
            // before it get their bytes of before all the same.
            let (mut now, stuck, mut count) = (from.clone(), changes[2].0, 0);
            let result = write_all(&changes, |at, bytes: &[u8; 5]| {
                count += 1;
                if at != stuck {
                    now.extend((at..).zip(*bytes));
                }
                at != stuck
            });
            assert_eq!((result, count, &now), (Err(stuck), 6, from));
        }
        let mut now = game.clone();
        assert_eq!(switch(&mut now, &[], None), (Ok(()), vec![]));
    }
}
