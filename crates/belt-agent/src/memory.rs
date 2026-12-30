//! Reads and writes of the game's memory. A bad address gives an error, not a fault.

use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE,
    PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY,
    VirtualQuery,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// The page protections that allow a write, and those that allow a read. Under Proton the
/// game's `.data` section is `PAGE_WRITECOPY`.
const WRITABLE: u32 =
    PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
const READABLE: u32 = WRITABLE | PAGE_READONLY | PAGE_EXECUTE_READ;

/// The bytes of a range, or nothing when any part of it cannot be read or the copy finds no
/// memory. The check comes first, so that nothing is allocated for a length that is not
/// there to read.
pub fn read(address: u32, length: u32) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    if !readable(address, length as usize) || bytes.try_reserve_exact(length as usize).is_err() {
        return None;
    }
    bytes.resize(length as usize, 0);
    copy(address as *const u8, bytes.as_mut_ptr(), bytes.len()).then_some(bytes)
}

/// Copies a range into `bytes`, for a caller with a buffer of its own. False when any part
/// of the range cannot be read.
pub fn read_into(address: u32, bytes: &mut [u8]) -> bool {
    readable(address, bytes.len()) && copy(address as *const u8, bytes.as_mut_ptr(), bytes.len())
}

/// The bytes of a number of the game, or nothing where they cannot be read.
pub fn number<const N: usize>(address: u32) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    read_into(address, &mut bytes).then_some(bytes)
}

/// Copies a range into `bytes` without the walk of its pages, for what the arguments of a
/// redirected call point to: frames of the game thread's own stack, where no guard page
/// is. False when the copy fails, which is where a plain read would fault.
pub fn read_frame(address: u32, bytes: &mut [u8]) -> bool {
    copy(address as *const u8, bytes.as_mut_ptr(), bytes.len())
}

/// True when a range holds these bytes. The comparison allocates nothing.
pub fn holds(address: u32, bytes: &[u8]) -> bool {
    let mut now = [0; 64];
    bytes
        .chunks(64)
        .zip((0..).step_by(64))
        .all(|(chunk, offset)| {
            let now = &mut now[..chunk.len()];
            read_into(address.wrapping_add(offset), now) && now == chunk
        })
}

/// True when every page of the range can be read.
pub fn readable(address: u32, length: usize) -> bool {
    check(address, length, READABLE)
}

/// False when any part of the range cannot be written. The check refuses such a range
/// before anything is written.
pub fn write(address: u32, bytes: &[u8]) -> bool {
    writable(address, bytes.len()) && copy(bytes.as_ptr(), address as *mut u8, bytes.len())
}

/// True when every page of the range can be written.
pub fn writable(address: u32, length: usize) -> bool {
    check(address, length, WRITABLE)
}

/// True when every page of the range is committed, has one of the `allowed` protections and
/// is not a guard page. The copy would remove the guard flag of a guard page it touches.
fn check(address: u32, length: usize, allowed: u32) -> bool {
    let mut at = address as usize;
    let Some(end) = at.checked_add(length) else {
        return false;
    };
    while at < end {
        let mut region = MEMORY_BASIC_INFORMATION::default();
        let size = size_of::<MEMORY_BASIC_INFORMATION>();
        // SAFETY: `region` is valid for `size` bytes.
        if unsafe { VirtualQuery(at as *const c_void, &mut region, size) } == 0 {
            return false;
        }
        let protection = region.Protect;
        if region.State != MEM_COMMIT || protection & allowed == 0 || protection & PAGE_GUARD != 0 {
            return false;
        }
        at = region.BaseAddress as usize + region.RegionSize;
    }
    true
}

/// Copies inside the game's process with `ReadProcessMemory`, also for a write. It fails where
/// a plain copy would fault, which happens when the game frees the range after the check.
/// `WriteProcessMemory` is not used, because under Proton wineserver performs it.
fn copy(from: *const u8, to: *mut u8, length: usize) -> bool {
    // SAFETY: the call checks both ranges itself.
    unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            from.cast(),
            to.cast(),
            length,
            null_mut(),
        ) != 0
    }
}
