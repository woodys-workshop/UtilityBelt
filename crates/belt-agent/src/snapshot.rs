//! The snapshot of game memory, taken and restored on the game thread between two updates.

use std::ptr::null_mut;

use belt_protocol::NO_MEMORY;
use windows_sys::Win32::Foundation::{ERROR_NO_MORE_ITEMS, GetLastError, HANDLE};
use windows_sys::Win32::System::Memory::{GetProcessHeaps, HeapWalk, PROCESS_HEAP_ENTRY};
use windows_sys::Win32::System::SystemServices::PROCESS_HEAP_ENTRY_BUSY;

use crate::code::GAP;
use crate::memory;

pub struct Snapshot {
    /// By address, the bytes of the ranges, of the heap's blocks and, last, of the gap
    /// below the game's stack pointer at the hooked call.
    memory: Vec<(u32, Vec<u8>)>,
    heap: u32,
    /// The address and the length of every allocated block of the heap.
    blocks: Vec<(u32, u32)>,
    /// Bytes that the game overwrites when the snapshot stops being valid.
    mark: (u32, Vec<u8>),
}

impl Snapshot {
    /// Copies the ranges, every allocated block of the heap and the gap below `stack`, the
    /// game's stack pointer at the hooked call, then writes the mark.
    pub fn take(
        ranges: &[(u32, u32)],
        heap: u32,
        mark: (u32, Vec<u8>),
        stack: u32,
    ) -> Result<Self, String> {
        let blocks = blocks(heap).ok_or_else(|| format!("cannot walk the heap {heap:#010X}"))?;
        // The game reads stack bytes that it has not written: what the update before left
        // in the gap, where no part of a handler runs.
        let gap = gap(stack);
        // A save must not take the game's last memory: it leaves room for the largest
        // message in one piece, so that the requests after it find memory too. The room is
        // held while the copies are made, so that none of them takes its piece.
        let mut room = Vec::<u8>::new();
        if room
            .try_reserve_exact(belt_protocol::MAX_MESSAGE_SIZE)
            .is_err()
        {
            return Err(NO_MEMORY.into());
        }
        let mut memory = Vec::new();
        for &(address, length) in ranges.iter().chain(&blocks).chain([&gap]) {
            let Some(bytes) = memory::read(address, length) else {
                // Memory that is there has found no room for its copy. The save is refused,
                // and the game runs on.
                return Err(if memory::readable(address, length as usize) {
                    NO_MEMORY.into()
                } else {
                    format!("cannot read {length} bytes at {address:#010X}")
                });
            };
            memory.push((address, bytes));
        }
        drop(room);
        if !memory::write(mark.0, &mark.1) {
            return Err(format!("cannot write the mark at {:#010X}", mark.0));
        }
        Ok(Self {
            memory,
            heap,
            blocks,
            mark,
        })
    }

    /// False when the game has overwritten the mark: the snapshot can never be restored again.
    pub fn marked(&self) -> bool {
        memory::holds(self.mark.0, &self.mark.1)
    }

    /// Writes the copies back. Refused when the mark is gone, and when the heap has other
    /// blocks than it had: the heap's own records of its blocks are not in the snapshot.
    /// The copy of the gap goes back only below the stack pointer of its save, `stack`.
    pub fn restore(&self, stack: u32) -> Result<(), String> {
        let (address, mark) = &self.mark;
        if !self.marked() {
            return Err("the save state is stale: the game has overwritten its mark".into());
        }
        if blocks(self.heap).as_ref() != Some(&self.blocks) {
            return Err("the save state is stale: the heap has other blocks".into());
        }
        let copies = match self.memory.split_last() {
            Some(((below, _), others)) if *below != gap(stack).0 => others,
            _ => &self.memory,
        };
        // Checked for every copy before the first is written: a restore is whole or not at all.
        for (address, bytes) in copies {
            if !memory::writable(*address, bytes.len()) {
                let length = bytes.len();
                return Err(format!("cannot write {length} bytes at {address:#010X}"));
            }
        }
        // A write fails only if the memory went away after the check. The copies hold what
        // was there before the mark, which is written in any case: the restore can be repeated.
        let lost = copies
            .iter()
            .find(|(address, bytes)| !memory::write(*address, bytes));
        memory::write(*address, mark);
        match lost {
            Some((address, _)) => Err(format!("restored in part: cannot write at {address:#010X}")),
            None => Ok(()),
        }
    }
}

/// The address and the length of the gap below a stack pointer of the hooked call.
fn gap(stack: u32) -> (u32, u32) {
    (stack.wrapping_sub(GAP as u32), GAP as u32)
}

/// The address and the length of every allocated block of a heap, or nothing if the process
/// has no heap with this handle or the walk does not reach the heap's end.
fn blocks(heap: u32) -> Option<Vec<(u32, u32)>> {
    let heap = heap as HANDLE;
    let mut heaps = [null_mut(); 256];
    // SAFETY: `heaps` is valid for its length. With more heaps the call fills in nothing.
    let count = unsafe { GetProcessHeaps(heaps.len() as u32, heaps.as_mut_ptr()) };
    if !heaps.get(..count as usize)?.contains(&heap) {
        return None;
    }
    let mut blocks = Vec::new();
    let mut entry = PROCESS_HEAP_ENTRY::default();
    // SAFETY: `heap` is a heap of the process and `entry` is valid. The caller is the game
    // thread between two updates, so nothing else uses the game's heap, which has no lock.
    while unsafe { HeapWalk(heap, &mut entry) } != 0 {
        if u32::from(entry.wFlags) & PROCESS_HEAP_ENTRY_BUSY != 0 {
            blocks.push((entry.lpData as u32, entry.cbData));
        }
    }
    // SAFETY: the call has no preconditions. It tells the heap's end from a walk that failed.
    (unsafe { GetLastError() } == ERROR_NO_MORE_ITEMS).then_some(blocks)
}
