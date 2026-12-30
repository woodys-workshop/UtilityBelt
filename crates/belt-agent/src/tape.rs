//! The tape: a player that writes a record to ranges of game memory before every update, and
//! a recorder that reads one from ranges before every update. A record is the bytes of all
//! ranges of its request, one after the other. What they hold is the app's knowledge.

use std::mem;

use belt_protocol::MAX_TAPE_SIZE;

use crate::memory;

/// What the recorder's buffer holds at most: the records of one `Tape` reply.
const LIMIT: u64 = MAX_TAPE_SIZE as u64;

/// The length of a record of these ranges.
fn length(ranges: &[(u32, u32)]) -> u64 {
    ranges.iter().map(|&(_, length)| u64::from(length)).sum()
}

pub struct Player {
    ranges: Vec<(u32, u32)>,
    records: Vec<u8>,
    /// The length of a record.
    length: usize,
    /// The index of the record that the next update gets.
    pub next: usize,
}

impl Player {
    /// The player of these records, or none for no records.
    pub fn new(ranges: Vec<(u32, u32)>, records: Vec<u8>) -> Result<Option<Self>, String> {
        let (length, bytes) = (length(&ranges), records.len());
        if !(bytes as u64).is_multiple_of(length) {
            return Err(format!("{bytes} bytes are no records of {length} bytes"));
        }
        let unwritable = |range: &&(u32, u32)| !memory::writable(range.0, range.1 as usize);
        if let Some((address, length)) = ranges.iter().find(unwritable) {
            return Err(format!("cannot write {length} bytes at {address:#010X}"));
        }
        // A record is no longer than the records, so its length fits.
        Ok((bytes != 0).then_some(Self {
            ranges,
            records,
            length: length as usize,
            next: 0,
        }))
    }

    /// How many records are left for the updates to come.
    pub fn left(&self) -> usize {
        self.records.len() / self.length - self.next
    }

    /// Writes the next record, of which one is left. False when a range cannot be written.
    pub fn play(&mut self) -> bool {
        let mut record = &self.records[self.next * self.length..];
        self.next += 1;
        self.ranges.iter().all(|&(address, length)| {
            let (bytes, rest) = record.split_at(length as usize);
            record = rest;
            memory::write(address, bytes)
        })
    }
}

pub struct Recorder {
    /// What a record holds. Empty once the recorder has ended by itself.
    ranges: Vec<(u32, u32)>,
    /// The number of the first record in `records`.
    first: u32,
    records: Vec<u8>,
}

impl Recorder {
    /// A recorder of these ranges with an empty buffer, or none for no ranges.
    pub fn new(ranges: Vec<(u32, u32)>) -> Result<Option<Self>, String> {
        if length(&ranges) > LIMIT {
            return Err("the ranges exceed the message size limit".into());
        }
        let unreadable = |range: &&(u32, u32)| !memory::readable(range.0, range.1 as usize);
        if let Some((address, length)) = ranges.iter().find(unreadable) {
            return Err(format!("cannot read {length} bytes at {address:#010X}"));
        }
        Ok((!ranges.is_empty()).then_some(Self {
            ranges,
            first: 0,
            records: Vec::new(),
        }))
    }

    /// Appends the record with this number: what the ranges hold now, copied straight into
    /// the buffer. The recorder ends when the buffer is full, because nobody is taking its
    /// records out, when it finds no memory to grow, and when a range cannot be read.
    pub fn record(&mut self, number: u32) {
        let (start, length) = (self.records.len(), length(&self.ranges) as usize);
        if (start + length) as u64 > LIMIT || self.records.try_reserve(length).is_err() {
            return self.ranges.clear();
        }
        if start == 0 {
            self.first = number;
        }
        self.records.resize(start + length, 0);
        let mut at = start;
        let read = self.ranges.iter().all(|&(address, length)| {
            let bytes = &mut self.records[at..at + length as usize];
            at += length as usize;
            memory::read_into(address, bytes)
        });
        if !read {
            self.records.truncate(start);
            self.ranges.clear();
        }
    }

    /// Takes the records out: the number of the first of them, and their bytes.
    pub fn take(&mut self) -> (u32, Vec<u8>) {
        (self.first, mem::take(&mut self.records))
    }
}
