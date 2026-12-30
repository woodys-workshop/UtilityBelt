//! The executable's code: where it is, the direct calls to a function in it, the writes to
//! it, which `memory::write` refuses, and the entry of a call that goes to a handler.

use std::ffi::c_void;
use std::ptr::null;
use std::sync::atomic::Ordering;

use belt_features::random::{Change, write_all};
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Diagnostics::Debug::{
    CONTEXT, CONTEXT_CONTROL_X86, FlushInstructionCache, GetThreadContext,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThreadId, OpenThread, ResumeThread, SuspendThread,
    THREAD_GET_CONTEXT, THREAD_SUSPEND_RESUME,
};

use crate::hook::MAIN_THREAD;
use crate::memory;

/// Places in the code, each an address with bytes.
pub type Places = Vec<(u32, Vec<u8>)>;

/// The address and the size of the code, which the executable's header locates.
pub fn range() -> Option<(u32, u32)> {
    // SAFETY: a null name selects the executable's module.
    let base = unsafe { GetModuleHandleW(null()) } as u32;
    let field = |address| memory::number(address).map(u32::from_le_bytes);
    // PE format: `e_lfanew` locates the PE header, which holds `SizeOfCode` and `BaseOfCode`.
    let header = base + field(base + 0x3C)?;
    let (size, start) = (field(header + 0x1C)?, base + field(header + 0x2C)?);
    Some((start, size))
}

/// Fails for bytes that are not inside the code, with their address.
pub fn inside(address: u32, length: usize) -> Result<(), String> {
    let (start, size) = range().ok_or("cannot read the executable's header")?;
    let end = u64::from(start) + u64::from(size);
    if address < start || u64::from(address) + length as u64 > end {
        return Err(format!("{address:#010X} is outside the executable's code"));
    }
    Ok(())
}

/// The addresses of the direct calls to a function.
pub fn calls(function: u32) -> Result<Vec<u32>, String> {
    let code = range().and_then(|(start, size)| Some((start, memory::read(start, size)?)));
    let (start, code) = code.ok_or("cannot read the executable's code")?;
    // A direct call is the byte E8 and the distance from the next instruction to the target.
    let calls = (start..).zip(code.windows(5)).filter(|&(call, bytes)| {
        bytes[0] == 0xE8 && bytes[1..] == function.wrapping_sub(call + 5).to_le_bytes()
    });
    Ok(calls.map(|(call, _)| call).collect())
}

/// The address that an instruction of the code loads a register from, for the place of
/// that address in the instruction. Fails where the code has no such load there: other
/// code has changed it.
pub fn loaded(operand: u32) -> Result<u32, String> {
    let instruction = operand.wrapping_sub(2);
    inside(instruction, 6)?;
    // `mov eax, [address]` is the byte A1 before the address. With another register it
    // is the byte 8B and a byte for the register, whose other bits are 05.
    let mut bytes = [0; 6];
    let read = memory::read_into(instruction, &mut bytes);
    let [first, second, address @ ..] = bytes;
    if read && (second == 0xA1 || first == 0x8B && second & 0xC7 == 0x05) {
        Ok(u32::from_le_bytes(address))
    } else {
        Err(format!("the code at {operand:#010X} loads no address"))
    }
}

/// Redirects direct calls, all of them or none. Each is the address of a call instruction,
/// the function that it goes to, and the function that it is to go to. A call that goes
/// there already stays as it is. Fails, and writes nothing, where an instruction is no
/// direct call to its first function: other code has changed it.
pub fn redirect(calls: &[(u32, u32, u32)]) -> Result<(), String> {
    // The operands that change, each with the bytes that it has and those to come.
    let mut changes = Vec::new();
    for &(call, from, to) in calls {
        inside(call, 5)?;
        // As in `calls`: the byte E8 and the distance from the next instruction.
        let distance = |function: u32| function.wrapping_sub(call + 5).to_le_bytes();
        let mut now = [0; 5];
        let direct = memory::read_into(call, &mut now) && now[0] == 0xE8;
        if direct && now[1..] == distance(to) {
            continue;
        }
        if !direct || now[1..] != distance(from) {
            return Err(format!(
                "the call at {call:#010X} does not go to {from:#010X}"
            ));
        }
        changes.push((call + 1, distance(from), distance(to)));
    }
    // The error names the call of the operand that could not be written.
    swap(&changes).map_err(|operand| format!("cannot rewrite the call at {:#010X}", operand - 1))
}

/// Writes changes of one length, all of them or none. Each is an address, the bytes that
/// the place holds and the bytes that it gets: the caller has read the first. The bytes
/// of a change lie in one instruction that the game thread alone runs, and that thread
/// is between two instructions while they change. The error is the address of a change
/// that cannot be written.
pub fn swap<const N: usize>(changes: &[Change<N>]) -> Result<(), u32> {
    let Some(&(first, ..)) = changes.first() else {
        return Ok(());
    };
    let write_all = || write_all(changes, |at, bytes| write(at, bytes));
    let thread = MAIN_THREAD.load(Ordering::Relaxed);
    // The game thread writes for itself: it is between two instructions of the game, and
    // it cannot suspend itself. Any other thread suspends it once for all the writes, and
    // where it cannot, no place has changed: the error is the first.
    // SAFETY: the call has no preconditions.
    if unsafe { GetCurrentThreadId() } == thread {
        write_all()
    } else {
        suspended(thread, write_all).unwrap_or(Err(first))
    }
}

/// How far below the game's stack pointer the two parts of a handler run: a quarter of the
/// game thread's stack, which the header of each of the 14 executables reserves as 1 MiB.
/// The game's functions stay above it: they write about 3 KiB below a redirected call, and
/// about 46 KiB below the hooked one, whose gap a snapshot holds.
pub const GAP: usize = 0x4_0000;

/// Makes the function `$entry`, which returns the address of the entry of a redirected
/// call, for `redirect`. The entry runs `$before` with the address of the first argument
/// of the game's call, then the game's function, then `$after` with that address and the
/// function's result, which the game gets as the function returned it. The atomic `$game`
/// holds the address of the function from before the call is redirected on, for good: a
/// thread can be inside an entry whose call is the game's own again.
///
/// The function is cdecl: it takes its arguments on the stack and nothing in eax, ecx and
/// edx, which the entry uses. It runs where the game called it. Both parts run `GAP` below
/// the game's stack pointer and the entry writes nothing above that, so the game finds the
/// stack bytes that it has without the handler, except the function's own return address
/// while the function runs. ebx, esi, edi and ebp are not touched. While `$before` runs,
/// the slot below the first argument has the game's return address, which tells calls
/// apart that share an entry.
///
/// The function may write to its arguments: a handler keeps what `$after` needs of them in
/// `$before`. An entry keeps one return address, so its call must not be reached again
/// before it returns, and one thread runs it: the game thread.
macro_rules! entry {
    ($entry:ident, $game:ident, $before:ident, $after:ident) => {
        fn $entry() -> u32 {
            use ::std::sync::atomic::AtomicU32;

            /// The game's return address while the call is under way.
            static BACK: AtomicU32 = AtomicU32::new(0);
            // The types that the assembly takes for granted.
            let _: &AtomicU32 = &$game;
            let _: (extern "C" fn(*const u32), extern "C" fn(*const u32, u32)) = ($before, $after);

            #[unsafe(naked)]
            extern "C" fn entry() {
                ::std::arch::naked_asm!(
                    // The game's return address, and the address of its arguments.
                    "mov eax, [esp]",
                    "mov [{back}], eax",
                    "lea eax, [esp + 4]",
                    // Down by the gap. Where the stack has not grown that far, a read of
                    // each page on the way lets the system grow it: fs:[8] is its limit.
                    "lea ecx, [esp - {gap}]",
                    "cmp ecx, fs:[8]",
                    "jae 3f",
                    "mov edx, esp",
                    "2:",
                    "sub edx, 4096",
                    "test [edx], edx",
                    "cmp edx, ecx",
                    "ja 2b",
                    "3:",
                    "mov esp, ecx",
                    "push eax",
                    "call {before}",
                    // The game's function where the game called it. Its return address
                    // takes the slot of the game's, which gets the game's back afterwards.
                    "lea esp, [esp + {gap} + 8]",
                    "call dword ptr [{game}]",
                    "mov ecx, [{back}]",
                    "mov [esp - 4], ecx",
                    // Below the gap again, with the result kept for the game.
                    "mov ecx, esp",
                    "lea esp, [esp - {gap} - 4]",
                    "push edx",
                    "push eax",
                    "push eax",
                    "push ecx",
                    "call {after}",
                    "add esp, 8",
                    "pop eax",
                    "pop edx",
                    // Back to the game through the slot of its return address.
                    "lea esp, [esp + {gap}]",
                    "ret",
                    back = sym BACK,
                    gap = const $crate::code::GAP,
                    before = sym $before,
                    game = sym $game,
                    after = sym $after,
                )
            }
            entry as *const () as u32
        }
    };
}
pub(crate) use entry;

/// Runs `work` while a thread is suspended, or not at all where the thread cannot be
/// suspended. Reading the thread's context waits until it has stopped, which is between
/// two instructions. `work` must not allocate: the thread may hold the heap's lock.
fn suspended<T>(thread: u32, work: impl FnOnce() -> T) -> Option<T> {
    let mut context = CONTEXT {
        ContextFlags: CONTEXT_CONTROL_X86,
        ..Default::default()
    };
    let access = THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT;
    // SAFETY: `context` is valid.
    unsafe {
        let thread = OpenThread(access, 0, thread);
        let suspended = SuspendThread(thread) != u32::MAX;
        let stopped = suspended && GetThreadContext(thread, &mut context) != 0;
        let done = stopped.then(work);
        if suspended {
            ResumeThread(thread);
        }
        CloseHandle(thread);
        done
    }
}

/// Writes the bytes of the places, on the thread that runs the code. Returns what the
/// places held, for `restore`, or nothing when one of them cannot be read or written: the
/// places before it then hold what they held again.
pub fn change(places: &[(u32, Vec<u8>)]) -> Option<Places> {
    let mut own = Vec::new();
    own.try_reserve_exact(places.len()).ok()?;
    for (address, bytes) in places {
        match memory::read(*address, bytes.len() as u32) {
            Some(read) if write(*address, bytes) => own.push((*address, read)),
            _ => {
                restore(&own);
                return None;
            }
        }
    }
    Some(own)
}

/// Writes back what `change` returned, the last place first: where two places share a byte,
/// the first has read what the code had there.
pub fn restore(own: &[(u32, Vec<u8>)]) {
    for (address, bytes) in own.iter().rev() {
        write(*address, bytes);
    }
}

/// Writes to code pages, which are writable only for the time of the copy.
fn write(address: u32, bytes: &[u8]) -> bool {
    let (start, size) = (address as *const c_void, bytes.len());
    let mut protection = 0;
    // SAFETY: the calls check the range themselves.
    unsafe {
        if VirtualProtect(start, size, PAGE_EXECUTE_READWRITE, &mut protection) == 0 {
            return false;
        }
        let written = memory::write(address, bytes);
        VirtualProtect(start, size, protection, &mut protection);
        FlushInstructionCache(GetCurrentProcess(), start, size);
        written
    }
}

/// Fails for a function that the game's code does not call, with its address. The agent
/// cannot tell what is at an address: one that the code calls is at least the start of a
/// function.
pub fn called(functions: &[u32]) -> Result<(), String> {
    for &function in functions {
        if calls(function)?.is_empty() {
            return Err(format!("found no call to {function:#010X}"));
        }
    }
    Ok(())
}

/// The first arguments of the game's call that an entry stands in for, from the address
/// that the entry passes to both parts of its handler.
pub fn arguments<const N: usize>(arguments: *const u32) -> [u32; N] {
    // SAFETY: an entry passes the address of its call's arguments on the game's stack, and
    // no handler takes more of them than its call has.
    unsafe { arguments.cast::<[u32; N]>().read() }
}
