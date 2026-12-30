//! The log of the random reads, as the panel lists it.
//!
//! The log is the window's, as the recording is. It has an entry for each update that the
//! game played with the log on, in the order played, and one for each stretch of writes of
//! the random cursor outside updates, as in the game's pause menu. An entry has its writes
//! as runs: reads by one reader that follow each other. The lines of the list and of the
//! detail are made of the runs when the panel draws them.
//!
//! A frame of a connection brings the log two things, in this order. `Log::take` has the
//! events that the capture took from the agent. `Log::follow` has what the recording tool
//! made of the frame's records: which update played which row, from which row on the
//! rows are other rows, and where a save state was restored. An entry is a line of the
//! list from the stamp of its record on, until the game is before its row again or its
//! row is another row: the list has the rows before the place alone, each as the game
//! played it last.

use std::cmp::Reverse;
use std::mem;
use std::ops::Range;

use belt_protocol::{MAX_RANDOM_EVENTS, RandomEvent};

use super::capture::Event;
use super::names::{Move, Names, Readers, Site};
use crate::replay::{Replay, Stamp};

/// The most entries that the log keeps: with more, the oldest lines leave the list. The
/// list is placed with 32 bit floats, which hold its offsets exactly up to 16,777,216
/// points, the height of 798,915 lines: the list stays well below that.
const ENTRIES: usize = 500_000;
/// The most runs that a stretch of writes outside updates keeps: it has no end while no
/// update follows, as in the menus. The longest such stretch of the game, the load of a
/// level, has fewer than 200, and a pause of the game is one run.
const RUNS: usize = 4096;
/// What a line says of an update that read nothing.
const NOTHING: &str = "nothing";
/// The first lines of the text of `Copy`: the columns of a line of the list, and of a line
/// of the detail, which begins with a tab.
const COLUMNS: &str = "Update\tDelta\tPosition\tMoved\tMarks\tRead by";
const DETAIL_COLUMNS: &str = "\tAt\tBytes\tMoved\tValues\tPhase\tObject\tReader\tCaller";

/// What a line of the list stands for: the row of its update, and whether it is the update
/// or the writes outside updates before it. The lines are in the order of these.
pub type Key = (u32, bool);

/// Writes of the cursor that follow each other: reads by one reader that move it alike,
/// or one other write.
#[derive(Clone, Copy)]
struct Run {
    reader: u32,
    before: u32,
    after: u32,
    writes: u32,
}

/// The row that an update played, with its frame delta and its check cursor as the
/// recording tool had them then.
#[derive(Clone, Copy)]
struct Played {
    row: u32,
    delta: u32,
    cursor: Option<u16>,
}

/// An update of the game that the agent logged, or a stretch of writes outside updates.
#[derive(Clone, Copy)]
struct Entry {
    /// The agent's number of the update, or 0 for writes outside updates.
    number: u32,
    /// The row that the update played, from the stamp of its record on. Writes outside
    /// updates have that of the update behind them.
    stamp: Option<Played>,
    /// The position before the update and the one behind it, or before the writes, and
    /// behind them where a stretch has its most runs. Nothing where the log lacks the
    /// start or the end of an update.
    start: Option<u32>,
    stop: Option<u32>,
    /// Where its runs end among those of the log: they begin where those of the entry
    /// before it end.
    end: u32,
    /// The writes begin with a reset of the cursor: their line is `load`.
    load: bool,
    /// Events of it can be lost, or events before it. A stretch that has its most runs
    /// lacks writes too.
    lost: bool,
    /// The agent's log began anew behind it: what the game did between it and the next
    /// entry is not logged.
    last: bool,
}

/// The filter as the list last had it.
#[derive(Default)]
struct Filter {
    /// Its text, trimmed and in lower case.
    text: String,
    /// Which readers have the text, and the version of the readers that this is of.
    readers: Vec<bool>,
    version: u32,
    /// The lines that have a write of such a reader, among the first `sifted` ones.
    shown: Vec<u32>,
    sifted: usize,
}

impl Filter {
    /// The entries from this one on are other entries, or have other writes.
    fn cut(&mut self, from: usize) {
        if from < self.sifted {
            self.sifted = from;
            let kept = self.shown.partition_point(|entry| (*entry as usize) < from);
            self.shown.truncate(kept);
        }
    }
}

/// The log of the random reads. The window keeps it through its connections.
#[derive(Default)]
pub struct Log {
    readers: Readers,
    /// The entries in the order of their events, and their runs. The first `rows` entries
    /// have their rows and are the lines of the list. The others wait for the stamps of
    /// their records.
    entries: Vec<Entry>,
    runs: Vec<Run>,
    rows: usize,
    /// Whether the last entry is an update that gets more events.
    open: bool,
    /// The position that the events have reached, whether the last take had events,
    /// which are newer than the frame's read, and whether events were lost before the
    /// next entry.
    reached: Option<u32>,
    newer: bool,
    lost: bool,
    /// The row that the game plays next, while the game is on the recording.
    place: Option<usize>,
    /// The random table as a take last had it.
    table: Vec<u8>,
    filter: Filter,
}

impl Log {
    /// The agent's log has gone on, or the connection that it was on in has ended: the
    /// events from here on follow nothing that the log has, and an entry without a stamp
    /// gets none.
    pub fn begin(&mut self) {
        self.cut(self.rows..self.entries.len());
        if let Some(entry) = self.entries.last_mut() {
            entry.last = true;
        }
        (self.open, self.reached, self.lost) = (false, None, false);
    }

    /// The agent's log has gone off: an update that is under way gets no more events, and
    /// writes outside updates that no update has followed get no update.
    pub fn end(&mut self) {
        self.open = false;
        if self.entries.last().is_some_and(|entry| entry.number == 0) {
            self.cut(self.entries.len() - 1..self.entries.len());
        }
    }

    /// Takes the events of a frame, as the capture has taken them from the agent. `actors`
    /// are the bytes of the actors and `table` those of the random table, as the frame's
    /// read has them at the ranges that `names` gives.
    pub fn take(
        &mut self,
        names: &Names,
        events: &[Event],
        actors: Option<&[u8]>,
        table: Option<&[u8]>,
    ) {
        // The agent has 0 for a cursor that it could not read.
        let position = |cursor: u32| (cursor != 0).then(|| names.position(cursor));
        self.newer = !events.is_empty();
        for event in events {
            match *event {
                // The entry that still gets events can lack some, and so can the next one.
                Event::Lost(_) => {
                    let open = self.open;
                    let goes_on = |entry: &&mut Entry| open || entry.number == 0;
                    if let Some(entry) = self.entries.last_mut().filter(goes_on) {
                        entry.lost = true;
                    }
                    self.lost = true;
                }
                Event::Game(RandomEvent::Update { number, cursor, .. }) => {
                    self.entry(number, position(cursor))
                }
                Event::Game(RandomEvent::Updated { number, cursor, .. }) => {
                    let (open, stop) = (self.open, position(cursor));
                    let own = |entry: &&mut Entry| open && entry.number == number;
                    if let Some(entry) = self.entries.last_mut().filter(own) {
                        entry.stop = stop;
                    }
                    (self.open, self.reached) = (false, stop);
                }
                Event::Game(RandomEvent::Write(write)) => {
                    let (reader, before, after) = self.readers.of(names, actors, &write);
                    let run = Run {
                        reader,
                        before,
                        after,
                        writes: 1,
                    };
                    self.write(write.update, run);
                }
            }
        }
        if let Some(table) = table.filter(|table| *table != self.table) {
            self.table.clear();
            self.table.extend_from_slice(table);
        }
        self.cap(ENTRIES);
    }

    /// Takes what the recording tool tells of a frame, behind its exchange and behind the
    /// take of the frame. The agent notes the start of an update where it makes the
    /// update's record, and the tool asks for the tape before the capture takes the
    /// events: the log has the entry of every update whose record the tool has had.
    pub fn follow(&mut self, replay: &mut Replay) {
        let (passed, stamps) = replay.stamps();
        self.stamped(passed, &stamps, replay.place());
    }

    /// Takes the stamps of a frame in their order, with a number that no record to come
    /// is below and the row that the game plays next.
    fn stamped(&mut self, passed: u32, stamps: &[Stamp], place: Option<usize>) {
        for stamp in stamps {
            let (number, row, played) = match *stamp {
                // The lines from this row on are of rows that the recording has no more.
                Stamp::Changed(row) => {
                    self.cut(self.before(row)..self.rows);
                    continue;
                }
                // What waits from before a restore gets no row: the game reads nothing
                // between a restore and its next update. The load of a level stays: a
                // save state from before the first update is of the level's start.
                Stamp::Restored(next) => {
                    let before = |entry: &&Entry| entry.number < next && !entry.load;
                    let gone = self.entries[self.rows..].iter().take_while(before).count();
                    self.cut(self.rows..self.rows + gone);
                    continue;
                }
                Stamp::Played(number, row, played) => (number, row, played),
            };
            // The game has played this row: the lines from it on are of an earlier time.
            let keep = self.before(row);
            let waiting = self.entries[self.rows..].iter();
            let own = { waiting }.position(|entry| entry.number == number);
            let Some(own) = own.map(|own| self.rows + own) else {
                self.cut(keep..self.rows);
                continue;
            };
            // The writes outside updates before it are its own. What else waits before
            // it gets no stamp.
            let outside = own > self.rows && self.entries[own - 1].number == 0;
            let first = own - usize::from(outside);
            self.cut(keep..first);
            self.rows = keep + own - first + 1;
            let played = Played {
                row: row as u32,
                delta: played.delta,
                cursor: played.checks.map(|checks| checks.cursor),
            };
            for entry in &mut self.entries[keep..self.rows] {
                entry.stamp = Some(played);
            }
        }
        // An update whose record the tape has passed played no row.
        let waiting = self.entries[self.rows..].iter();
        let gone = |entry: &Entry| entry.number != 0 && entry.number < passed;
        if let Some(last) = { waiting }.rposition(gone) {
            self.cut(self.rows..self.rows + last + 1);
        }
        // No more entries wait than a take has events at the most.
        let waiting = self.entries.len() - self.rows;
        self.cut(self.rows..self.rows + waiting.saturating_sub(MAX_RANDOM_EVENTS));
        // No line is of a row at or behind the place.
        if let Some(place) = place {
            self.cut(self.before(place)..self.rows);
        }
        self.place = place;
    }

    /// How many lines are of rows before a row.
    fn before(&self, row: usize) -> usize {
        let before = |entry: &Entry| entry.stamp.is_some_and(|of| (of.row as usize) < row);
        self.entries[..self.rows].partition_point(before)
    }

    /// An update begins, or a stretch of writes outside updates.
    fn entry(&mut self, number: u32, start: Option<u32>) {
        self.entries.push(Entry {
            number,
            stamp: None,
            start,
            stop: None,
            end: self.runs.len() as u32,
            load: false,
            lost: mem::take(&mut self.lost),
            last: false,
        });
        self.open = number != 0;
        if self.open && start.is_some() {
            self.reached = start;
        }
    }

    /// A write of the cursor, in the update with a number or with 0 outside an update.
    fn write(&mut self, update: u32, run: Run) {
        let kind = self.readers.list[run.reader as usize].kind;
        let last = self.entries.last().map(|entry| entry.number);
        if update == 0 {
            if kind == Move::Reset {
                // What was read before a reset is of no update: the menus read it. The
                // line of what follows has the position that the reset leaves.
                if last == Some(0) {
                    self.cut(self.entries.len() - 1..self.entries.len());
                }
                self.entry(0, Some(run.after));
                self.entries.last_mut().expect("the entry").load = true;
            } else if last != Some(0) {
                self.entry(0, Some(run.before));
            }
        } else if !self.open || last != Some(update) {
            // The start of its update was lost.
            self.lost = true;
            self.entry(update, None);
        }
        let entries = self.entries.len();
        let first = self.first(entries - 1);
        let moved = run.after.wrapping_sub(run.before);
        let full = update == 0 && self.runs.len() - first >= RUNS;
        match self.runs[first..].last_mut() {
            Some(last)
                if kind == Move::Read
                    && last.reader == run.reader
                    && last.after == run.before
                    && last.after - last.before == last.writes * moved =>
            {
                (last.after, last.writes) = (run.after, last.writes + 1);
            }
            // A stretch that has its most runs lacks the writes behind them.
            _ if full => self.entries[entries - 1].lost = true,
            _ => self.runs.push(run),
        }
        // It keeps where its last write left the cursor, which its runs do not tell.
        if full {
            self.entries[entries - 1].stop = Some(run.after);
        }
        self.entries[entries - 1].end = self.runs.len() as u32;
        self.filter.cut(entries - 1);
        self.reached = Some(run.after);
    }

    /// Where the runs of an entry begin among those of the log: where those of the entry
    /// before it end.
    fn first(&self, entry: usize) -> usize {
        let before = entry.checked_sub(1);
        before.map_or(0, |before| self.entries[before].end as usize)
    }

    /// Takes entries out of the log, with their runs.
    fn cut(&mut self, entries: Range<usize>) {
        if entries.is_empty() {
            return;
        }
        let (first, last) = (self.first(entries.start), self.first(entries.end));
        self.runs.drain(first..last);
        self.open &= entries.end < self.entries.len();
        self.rows -= entries.end.min(self.rows).saturating_sub(entries.start);
        self.entries.drain(entries.clone());
        for entry in &mut self.entries[entries.start..] {
            entry.end -= (last - first) as u32;
        }
        self.filter.cut(entries.start);
    }

    /// Keeps no more entries than these: the oldest lines leave, down to seven eighths
    /// of the most at once, because what stays moves up.
    pub(super) fn cap(&mut self, entries: usize) {
        if self.entries.len() > entries {
            self.cut(0..self.entries.len() - (entries - entries / 8));
        }
    }

    /// The position of the random cursor before the game's next update. `read` is that
    /// of the frame's read, which is older than the events of the frame's take.
    pub fn next(&self, read: Option<u32>) -> Option<u32> {
        // An update that has begun and has no row yet plays the row of the place.
        let begun = self.entries[self.rows..]
            .iter()
            .find(|entry| entry.number != 0);
        match begun {
            Some(entry) => entry.start,
            None => self.reached.filter(|_| self.newer).or(read),
        }
    }
}

/// What a line of the list stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// The update of a row of the recording.
    Row(usize),
    /// What was read between the last reset of the cursor and the update below.
    Load,
    /// The writes outside updates before the update below, or those that no update has
    /// followed.
    Outside,
}

/// The marks of a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// The update began at another position than the row's check cursor.
    pub out_of_step: bool,
    /// A write of the update does not begin where the one before it left the cursor, or
    /// the update does not end where its last write left it.
    pub unaccounted: bool,
    /// The log lacks the update's end and gets none, or the agent lost events of the
    /// update or before it, or the line is of a stretch with more runs than the log
    /// keeps of one.
    pub incomplete: bool,
}

/// A line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub what: What,
    /// The frame delta of the row as the game played it.
    pub delta: Option<u32>,
    /// The position before the update, or before the writes of the line.
    pub position: Option<u32>,
    /// How far the reads moved the cursor, and how many wraps took it back.
    pub moved: u32,
    pub wraps: u32,
    /// The readers in the order of their first read, each with its bytes.
    pub read_by: String,
    pub marks: Marks,
}

impl Line {
    /// The first column: the number of the update, or what the line is.
    pub fn update(&self) -> String {
        match self.what {
            What::Row(row) => (row + 1).to_string(),
            What::Load => "load".into(),
            What::Outside => "outside".into(),
        }
    }

    /// The column `Moved`: how far the reads moved the cursor, with a mark for each wrap.
    pub fn movement(&self) -> String {
        self.moved.to_string() + &" +wrap".repeat(self.wraps as usize)
    }

    /// The marks in words.
    pub fn marked(&self) -> String {
        let marks = [
            (self.marks.out_of_step, "out of step"),
            (self.marks.unaccounted, "not accounted for"),
            (self.marks.incomplete, "incomplete"),
        ];
        let marks = marks.iter().filter(|(marked, _)| *marked);
        Vec::from_iter(marks.map(|(_, mark)| *mark)).join(", ")
    }
}

/// A byte of the random table in a line of the detail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Value {
    pub byte: u8,
    /// No read took it: the read before it moved the cursor by more than 1.
    pub skipped: bool,
}

/// What a line of the detail is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// The phase of the lines below it, or `load` or `outside`.
    #[default]
    Caption,
    /// A write of the game's code: a run of reads by one reader, or one other write.
    Write(Move),
    /// Something else than the game's code wrote the cursor: the tool, or the restore
    /// of a save state.
    Written,
    /// A write of the update does not begin where the one before it left the cursor.
    Unaccounted,
    /// The log lacks the update's end and gets none, or the agent lost events.
    Incomplete,
}

/// A line of the detail.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Detail {
    pub kind: Kind,
    /// The positions before the line and behind it.
    pub position: Option<u32>,
    pub to: Option<u32>,
    /// How many bytes the reader read.
    pub bytes: u32,
    /// The table's bytes that its reads passed, where the table has them.
    pub values: Vec<Value>,
    /// The phase of the update in which it wrote.
    pub phase: String,
    /// The short name of the reader, or what the line says.
    pub text: String,
    pub object: String,
    pub caller: String,
    /// The number of the reader, for `Log::sites`.
    pub reader: Option<usize>,
}

impl Detail {
    fn new(kind: Kind, text: &str) -> Self {
        Self {
            kind,
            text: text.into(),
            ..Self::default()
        }
    }

    /// A line for a move of the cursor that the log has no write for.
    fn jump(kind: Kind, from: u32, to: u32) -> Self {
        let text = match kind {
            Kind::Written => "written from outside the game's code",
            _ => "not accounted for",
        };
        Self {
            position: Some(from),
            to: Some(to),
            ..Self::new(kind, text)
        }
    }

    /// How far the line moved the cursor.
    pub fn moved(&self) -> i64 {
        let moved = |(from, to): (u32, u32)| i64::from(to) - i64::from(from);
        self.position.zip(self.to).map_or(0, moved)
    }

    /// The column of the bytes: how many the reader read, or what else the line is.
    pub fn read(&self) -> String {
        match self.kind {
            Kind::Write(Move::Read) => self.bytes.to_string(),
            Kind::Write(Move::Wrap) => "wrap".into(),
            Kind::Write(Move::Reset) => "reset".into(),
            _ => String::new(),
        }
    }

    /// The column of the values: the bytes that the reads got, with those that a read
    /// passed over in brackets, or where a line that is no read left the cursor.
    pub fn got(&self) -> String {
        let to = self.to.map_or_else(String::new, |to| format!("to {to}"));
        match self.kind {
            Kind::Write(Move::Read) => {
                let mut text = String::new();
                for (index, value) in self.values.iter().enumerate() {
                    // A bracket opens before the first skipped byte of a read and closes
                    // behind the last one.
                    let before = index > 0 && self.values[index - 1].skipped;
                    text += match (index, before, value.skipped) {
                        (0, ..) => "",
                        (_, true, false) => "] ",
                        (_, false, true) => " [",
                        _ => " ",
                    };
                    text += &value.byte.to_string();
                }
                let open = self.values.last().is_some_and(|value| value.skipped);
                text + if open { "]" } else { "" }
            }
            Kind::Write(Move::Wrap) => format!("{}, {to}", self.moved()),
            Kind::Write(Move::Reset | Move::Other) | Kind::Written | Kind::Unaccounted => to,
            Kind::Caption | Kind::Incomplete => String::new(),
        }
    }

    /// The line as text, with tabs between its columns.
    fn tabbed(&self) -> String {
        let position = self.position.map(|position| position.to_string());
        let moved = self.position.zip(self.to).map(|_| self.moved().to_string());
        let columns = [
            "",
            &position.unwrap_or_default(),
            &self.read(),
            &moved.unwrap_or_default(),
            &self.got(),
            &self.phase,
            &self.object,
            &self.text,
            &self.caller,
        ];
        columns.join("\t")
    }
}

/// The reads of one reader in a range of lines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Total {
    /// The reader as the list has it, and its object.
    pub read_by: String,
    pub object: String,
    /// How many bytes it read, and how far that moved the cursor.
    pub bytes: u32,
    pub moved: u32,
    /// In how many updates it read, and the least and the most bytes in one of them.
    pub updates: u32,
    pub least: u32,
    pub most: u32,
}

impl Total {
    /// The bytes in one update: `2`, or `1 to 2`.
    pub fn in_one_update(&self) -> String {
        match self.least == self.most {
            true => self.least.to_string(),
            false => format!("{} to {}", self.least, self.most),
        }
    }
}

/// The totals of a range of lines: what their updates read, by reader.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    /// The rows of the first and of the last update among the lines.
    pub rows: Option<(usize, usize)>,
    /// The positions before the first of those updates and behind the last.
    pub from: Option<u32>,
    pub to: Option<u32>,
    /// The bytes that the updates read, their wraps, and the bytes that were read outside
    /// updates.
    pub bytes: u32,
    pub wraps: u32,
    pub outside: u32,
    /// The readers, the one with the most bytes first.
    pub readers: Vec<Total>,
}

impl Totals {
    /// The line above the readers.
    pub fn title(&self) -> String {
        let counted = |count: u32, one: &str| match count {
            1 => format!("1 {one}"),
            _ => format!("{count} {one}s"),
        };
        let mut title = match self.rows {
            Some((first, last)) => format!("Totals of updates {} to {}: ", first + 1, last + 1),
            None => "Totals: ".into(),
        };
        if let (Some(from), Some(to)) = (self.from, self.to) {
            title += &format!("position {from} to {to}, ");
        }
        title += &format!("{} read, ", counted(self.bytes, "byte"));
        title += &counted(self.wraps, "wrap");
        if self.outside > 0 {
            let outside = counted(self.outside, "byte");
            title += &format!(", {outside} read outside updates");
        }
        title
    }
}

/// What an entry stands for.
fn key(entry: &Entry) -> Option<Key> {
    Some((entry.stamp?.row, entry.number != 0))
}

// What the panel shows of the log. The functions take the index of an entry, which
// `entry_of` gives for a line of the list.
impl Log {
    /// Holds the lines against the text of the filter field: once in a frame, before the
    /// frame asks for a line.
    pub fn sift(&mut self, text: &str) {
        let (text, version) = (text.trim().to_lowercase(), self.readers.version);
        // A reader that is new, or that the log has met at one more instruction, can have
        // the text where none had it.
        if text != self.filter.text || version != self.filter.version {
            let readers = self.readers.list.iter().map(|reader| reader.has(&text));
            self.filter = Filter {
                readers: readers.collect(),
                text,
                version,
                ..Filter::default()
            };
        }
        if self.filter.text.is_empty() {
            return;
        }
        // The writes outside updates behind which an update waits are no line any more.
        let listed = self.entries();
        self.filter.cut(listed);
        for entry in self.filter.sifted..listed {
            if self.runs_of(entry).iter().any(|run| self.reads(run.reader)) {
                self.filter.shown.push(entry as u32);
            }
        }
        self.filter.sifted = listed;
    }

    /// Whether the filter keeps the writes of a reader: of none that the log has met
    /// since the filter was last held against the readers.
    fn reads(&self, reader: u32) -> bool {
        let named = self.filter.readers.get(reader as usize);
        self.filter.text.is_empty() || named.is_some_and(|named| *named)
    }

    /// How many entries are lines without a filter: those with their rows, and while the
    /// game is on the recording the writes outside updates that no update has followed.
    pub fn entries(&self) -> usize {
        let waiting = &self.entries[self.rows..];
        let on = self.place.is_some();
        self.rows + usize::from(on && matches!(waiting, [entry] if entry.number == 0))
    }

    /// How many lines the list has above the line of the place.
    pub fn lines(&self) -> usize {
        match self.filter.text.is_empty() {
            true => self.entries(),
            false => self.filter.shown.len(),
        }
    }

    /// The entry of a line of the list.
    pub fn entry_of(&self, line: usize) -> usize {
        match self.filter.text.is_empty() {
            true => line,
            false => self.filter.shown[line] as usize,
        }
    }

    /// The line of an entry, or the next line where the filter leaves the entry out.
    pub fn line_of(&self, entry: usize) -> usize {
        let before = |shown: &u32| (*shown as usize) < entry;
        match self.filter.text.is_empty() {
            true => entry,
            false => self.filter.shown.partition_point(before),
        }
    }

    /// What an entry stands for, which it has from the stamp of its record on.
    pub fn key(&self, entry: usize) -> Option<Key> {
        self.entries.get(entry).and_then(key)
    }

    /// The entry that stands for this.
    pub fn find(&self, of: Key) -> Option<usize> {
        let lines = &self.entries[..self.rows];
        lines.binary_search_by_key(&Some(of), key).ok()
    }

    /// The line of the list that stands for this, where the filter keeps it.
    pub fn listed(&self, of: Key) -> Option<usize> {
        let entry = self.find(of)?;
        let line = self.line_of(entry);
        (line < self.lines() && self.entry_of(line) == entry).then_some(line)
    }

    /// The runs of an entry.
    fn runs_of(&self, entry: usize) -> &[Run] {
        &self.runs[self.first(entry)..self.entries[entry].end as usize]
    }

    /// The line of an entry: of the writes that the filter keeps.
    pub fn line(&self, index: usize) -> Line {
        let entry = &self.entries[index];
        let (mut moved, mut wraps, mut found) = (0, 0, Vec::<(&str, u32)>::new());
        let kept = |run: &&Run| self.reads(run.reader);
        for run in self.runs_of(index).iter().filter(kept) {
            let reader = &self.readers.list[run.reader as usize];
            match reader.kind {
                Move::Read => {
                    moved += run.after - run.before;
                    match found.iter_mut().find(|(name, _)| *name == reader.listed) {
                        Some((_, bytes)) => *bytes += run.writes,
                        None => found.push((&reader.listed, run.writes)),
                    }
                }
                Move::Wrap => wraps += 1,
                Move::Reset | Move::Other => {}
            }
        }
        let found = found.iter().map(|(name, bytes)| format!("{name} x{bytes}"));
        let read_by = Vec::from_iter(found).join(", ");
        let played = entry.stamp.filter(|_| entry.number != 0);
        Line {
            what: match (played, entry.load) {
                (Some(played), _) => What::Row(played.row as usize),
                (None, true) => What::Load,
                (None, false) => What::Outside,
            },
            delta: played.map(|played| played.delta),
            position: entry.start,
            moved,
            wraps,
            read_by: if read_by.is_empty() {
                NOTHING.into()
            } else {
                read_by
            },
            marks: self.marks(index),
        }
    }

    /// The marks of an entry.
    fn marks(&self, index: usize) -> Marks {
        let entry = &self.entries[index];
        if entry.number == 0 {
            return Marks {
                incomplete: entry.lost,
                ..Marks::default()
            };
        }
        // Whether each write begins where the one before it left the cursor.
        let (mut at, mut broken) = (entry.start, false);
        for run in self.runs_of(index) {
            broken |= at.is_some_and(|at| at != run.before);
            at = Some(run.after);
        }
        broken |= at.zip(entry.stop).is_some_and(|(at, stop)| at != stop);
        let cursor = entry.stamp.and_then(|played| played.cursor);
        // A check cursor is 16 bits of a position.
        let differs = |start: u32| cursor.is_some_and(|at| at != start as u16);
        // The events that come next have the end of an update under way.
        let under_way = self.open && index + 1 == self.entries.len();
        Marks {
            out_of_step: entry.start.is_some_and(differs),
            // Where events can be lost, they can be why the others do not follow each
            // other.
            unaccounted: broken && !entry.lost,
            incomplete: entry.lost || entry.stop.is_none() && !under_way,
        }
    }

    /// Where the line above an entry left the cursor, if the entry follows it: the update
    /// of the row before, or the writes outside updates before the entry's own update.
    /// The writes that no update has followed are behind the row before the place, and
    /// nothing follows a line behind which the agent's log began anew.
    fn left(&self, index: usize) -> Option<u32> {
        let (above, entry) = (&self.entries[index.checked_sub(1)?], &self.entries[index]);
        let follows = match (above.stamp, entry.stamp) {
            (Some(above), Some(own)) => above.row == own.row || above.row + 1 == own.row,
            (Some(above), None) => self.place == Some(above.row as usize + 1),
            _ => true,
        };
        let last = self.runs_of(index - 1).last();
        let end = last.map_or(above.start, |run| Some(run.after));
        above.stop.or(end).filter(|_| follows && !above.last)
    }

    /// The detail of an entry: under a caption for each phase, a line for each run of
    /// reads by one reader and for each other write, in the game's order, and a line
    /// where the cursor moved without a write or the log lacks events. A filter keeps the
    /// lines of the readers that it names.
    pub fn detail(&self, index: usize) -> Vec<Detail> {
        let (entry, mut lines) = (&self.entries[index], Vec::new());
        let (update, start) = (entry.number != 0, entry.start);
        // Where events can be lost, they can be why the others do not follow each other.
        let jump = |kind: Kind, from: Option<u32>, to: Option<u32>| {
            let ends = from.zip(to).filter(|(from, to)| from != to && !entry.lost);
            ends.map(|(from, to)| Detail::jump(kind, from, to))
        };
        let mut at = self.left(index).filter(|_| !entry.load);
        let between = match update {
            true => {
                lines.extend(jump(Kind::Written, at, start));
                at = start;
                Kind::Unaccounted
            }
            false => {
                let caption = if entry.load { "load" } else { "outside" };
                lines.push(Detail::new(Kind::Caption, caption));
                Kind::Written
            }
        };
        let (runs, mut phase) = (self.runs_of(index), None);
        for run in runs {
            let reader = &self.readers.list[run.reader as usize];
            lines.extend(jump(between, at, Some(run.before)));
            at = Some(run.after);
            if !self.reads(run.reader) {
                continue;
            }
            if update && phase != Some(&reader.phase) {
                phase = Some(&reader.phase);
                let caption = Some(&*reader.phase).filter(|phase| !phase.is_empty());
                lines.push(Detail::new(Kind::Caption, caption.unwrap_or("no phase")));
            }
            let (read, number) = (reader.kind == Move::Read, Some(run.reader as usize));
            match lines.last_mut() {
                Some(line) if read && line.reader == number && line.to == Some(run.before) => {
                    (line.to, line.bytes) = (Some(run.after), line.bytes + run.writes);
                }
                _ => lines.push(Detail {
                    position: Some(run.before),
                    to: Some(run.after),
                    bytes: if read { run.writes } else { 0 },
                    phase: reader.phase.clone(),
                    object: reader.object.clone(),
                    caller: reader.caller.clone(),
                    reader: number,
                    ..Detail::new(Kind::Write(reader.kind), &reader.name)
                }),
            }
            if let (true, Some(line)) = (read, lines.last_mut()) {
                // A read gets the byte at the cursor, and moves the cursor past it and at
                // some instructions past the bytes behind it. The table ends before a
                // pause of the game does.
                let step = (run.after - run.before) / run.writes;
                let end = run.after.min(self.table.len() as u32);
                let values = (run.before..end).map(|position| Value {
                    byte: self.table[position as usize],
                    skipped: !(position - run.before).is_multiple_of(step),
                });
                line.values.extend(values);
            }
        }
        if update {
            lines.extend(jump(Kind::Unaccounted, at, entry.stop));
            let lacks = match (entry.lost, self.marks(index).incomplete) {
                (true, _) => Some("incomplete: events were lost"),
                (false, true) => Some("incomplete: the log has no end of the update"),
                (false, false) => None,
            };
            lines.extend(lacks.map(|text| Detail::new(Kind::Incomplete, text)));
        }
        // A filter that names no reader of a stretch leaves its caption alone.
        if let [caption] = &lines[..]
            && caption.kind == Kind::Caption
        {
            lines.clear();
        }
        lines
    }

    /// The instructions of a reader that the log has met, each with its entry of the
    /// readers data where it has one.
    pub fn sites(&self, reader: usize) -> &[Site] {
        let reader = self.readers.list.get(reader);
        reader.map_or(&[], |reader| &reader.sites)
    }

    /// The totals of a range of entries: for each reader the bytes that it read in their
    /// updates, how far that moved the cursor, in how many updates it read, and the least
    /// and the most bytes in one of them. A filter counts the readers that it names.
    pub fn totals(&self, entries: Range<usize>) -> Totals {
        let readers = &self.readers.list;
        let mut totals = Totals::default();
        // The place of a reader's total, and what the readers read in the update at hand.
        let mut places = vec![None; readers.len()];
        let mut update = Vec::<(usize, u32)>::new();
        for index in entries {
            let entry = &self.entries[index];
            let runs = self.runs_of(index).iter();
            let runs = runs.filter(|run| self.reads(run.reader));
            let Some(played) = entry.stamp.filter(|_| entry.number != 0) else {
                let read = |run: &&Run| readers[run.reader as usize].kind == Move::Read;
                totals.outside += runs.filter(read).map(|run| run.writes).sum::<u32>();
                continue;
            };
            let row = played.row as usize;
            totals.rows = Some((totals.rows.map_or(row, |(first, _)| first), row));
            (totals.from, totals.to) = (totals.from.or(entry.start), entry.stop);
            update.clear();
            for run in runs {
                let reader = &readers[run.reader as usize];
                totals.wraps += u32::from(reader.kind == Move::Wrap);
                if reader.kind != Move::Read {
                    continue;
                }
                let place = *places[reader.counts_as as usize].get_or_insert_with(|| {
                    totals.readers.push(Total {
                        read_by: reader.listed.clone(),
                        object: reader.object.clone(),
                        least: u32::MAX,
                        ..Total::default()
                    });
                    totals.readers.len() - 1
                });
                let (total, moved) = (&mut totals.readers[place], run.after - run.before);
                (total.bytes, total.moved) = (total.bytes + run.writes, total.moved + moved);
                totals.bytes += run.writes;
                match update.iter_mut().find(|(reader, _)| *reader == place) {
                    Some((_, bytes)) => *bytes += run.writes,
                    None => update.push((place, run.writes)),
                }
            }
            for &(place, bytes) in &update {
                let total = &mut totals.readers[place];
                total.updates += 1;
                (total.least, total.most) = (total.least.min(bytes), total.most.max(bytes));
            }
        }
        totals.readers.sort_by_key(|total| Reverse(total.bytes));
        totals
    }

    /// The text of `Copy`: the first `most` lines of a range of entries that the filter
    /// keeps, each followed by every line of its detail, with tabs between the columns,
    /// and with a position the line of the place, which a text that is cut does not have.
    /// The first two lines name the columns.
    pub fn copy(&self, entries: Range<usize>, next: Option<u32>, most: usize) -> String {
        let mut text = format!("{COLUMNS}\n{DETAIL_COLUMNS}\n");
        let lines = self.line_of(entries.start)..self.line_of(entries.end);
        let next = next.filter(|_| lines.len() <= most);
        for index in lines.take(most).map(|line| self.entry_of(line)) {
            let line = self.line(index);
            let number = |number: Option<u32>| number.map(|number| number.to_string());
            let columns = [
                line.update(),
                number(line.delta).unwrap_or_default(),
                number(line.position).unwrap_or_default(),
                line.movement(),
                line.marked(),
                line.read_by,
            ];
            text += &columns.join("\t");
            text.push('\n');
            // Every line of the detail has its phase: the captions are left out.
            let detail = self.detail(index);
            for detail in detail.iter().filter(|line| line.kind != Kind::Caption) {
                text += &detail.tabbed();
                text.push('\n');
            }
        }
        if let Some(position) = next {
            text += &format!("next\t\t{position}\t\t\t\n");
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use belt_data::WriteKind;
    use belt_protocol::RandomWrite;

    use super::*;
    use crate::model::Model;
    use crate::model::tests::us;
    use crate::recording::{Checks, Row};
    use crate::rng::capture::Places;
    use crate::rng::names::{self, TABLE};
    use crate::world::{Fields, creature_name};

    /// The game's code in the US executable.
    const CODE: Range<u32> = 0x0040_1000..0x004D_C000;
    /// The thread of the tests' events.
    const THREAD: u32 = 0x14C;
    /// What a line of the list says of the reads of `Game::quiet`.
    const QUIET: &str = "sound effect 44 pitch variation x1, Buzz contact effects x2";

    /// The US game as the tests' events name it: its model, the names of its log, and the
    /// size of an actor.
    struct Game {
        model: Model,
        names: Names,
        actor: u32,
    }

    impl Game {
        fn new() -> Self {
            let model = us();
            let names = Names::new(&model, places(&model), CODE).unwrap();
            let actor = Fields::new(&model, "Toy2::CreatureActor", [".creatureId"]).unwrap();
            Self {
                actor: actor.size as u32,
                model,
                names,
            }
        }

        fn address(&self, function: &str, offset: u32) -> u32 {
            self.model.place(function).unwrap().0 + offset
        }

        /// The start or the end of an update, at a position.
        fn mark(&self, number: u32, position: u32, end: bool) -> Event {
            let (cursor, thread) = (self.names.places().table + position, THREAD);
            Event::Game(match end {
                false => RandomEvent::Update {
                    number,
                    cursor,
                    thread,
                },
                true => RandomEvent::Updated {
                    number,
                    cursor,
                    thread,
                },
            })
        }

        /// A write of the cursor in an update, or with 0 outside one, between two positions:
        /// by an instruction at an offset in a function, behind a call that returns to an
        /// offset in a function, in a phase, for the actor of a slot.
        fn write(
            &self,
            update: u32,
            positions: (u32, u32),
            site: (&str, u32),
            caller: (&str, u32),
            phase: &str,
            actor: Option<u32>,
        ) -> Event {
            let places = self.names.places();
            let named = |entry: &names::Phase| entry.1 == phase && update != 0;
            let phase = names::PHASES.into_iter().find(named);
            let phase = phase.map(|phase| self.address(names::UPDATE, phase.0));
            let actors = self.names.actors().0;
            Event::Game(RandomEvent::Write(RandomWrite {
                update,
                at: self.address(site.0, site.1),
                before: places.table + positions.0,
                after: places.table + positions.1,
                caller: self.address(caller.0, caller.1),
                slots: [phase.unwrap_or_default(), 0, 0],
                actor: actor.map_or(0, |slot| actors + slot * self.actor),
                thread: THREAD,
            }))
        }

        /// A read of the view sway: one byte, in an update or outside one.
        fn sway(&self, update: u32, at: u32) -> Event {
            let site = ("Nu3D::Camera::SetupViewMatrix", 0x449);
            let caller = ("Nu3D::Camera::ApplyTransformToCamera", 0x251);
            self.write(update, (at, at + 1), site, caller, "Camera apply", None)
        }

        /// A read of the pitch of sound effect 44 for the actor of slot 28: one byte.
        fn sound(&self, update: u32, at: u32) -> Event {
            let site = ("AudioManager::PlaySoundEffect", 0x16C);
            let caller = ("Toy2::CreatureBehaviour::Zurg3", 0x56);
            self.write(update, (at, at + 1), site, caller, "Actors", Some(28))
        }

        /// The two reads of Buzz's contact effects: a byte each, at two instructions.
        fn contact(&self, update: u32, at: u32) -> [Event; 2] {
            let caller = ("Toy2::Game::MainLoop", 0x1C4);
            [(0x245, at), (0x256, at + 1)].map(|(offset, at)| {
                let site = ("Toy2::Buzz::UpdateContactEffects", offset);
                self.write(update, (at, at + 1), site, caller, "Contact effects", None)
            })
        }

        /// A read of the rain of Slime Time, which passes a byte over.
        fn rain(&self, update: u32, at: u32) -> Event {
            let site = ("Toy2::BombsAway::Interactions", 0xC1C);
            let caller = ("Toy2::Game::MainLoop", 0x1A6);
            self.write(update, (at, at + 2), site, caller, "Level script", None)
        }

        /// The wrap near the end of an update.
        fn wrap(&self, update: u32, at: u32) -> Event {
            let site = ("Toy2::UpdateFrameTimers", 0x248);
            let caller = ("Toy2::Game::MainLoop", 0x32C);
            self.write(update, (at, at - 1500), site, caller, "Timers", None)
        }

        /// The reset of the cursor when a level is entered.
        fn reset(&self, at: u32) -> Event {
            let (site, caller) = (("Toy2::EnterLevel", 0x188), ("Toy2::Run", 0x2BB));
            self.write(0, (at, 0), site, caller, "", None)
        }

        /// The events of an update that reads as most updates of Andy's House do: the sound
        /// of an actor and Buzz's contact effects, three bytes from `start` on.
        fn quiet(&self, number: u32, start: u32) -> Vec<Event> {
            let [x, z] = self.contact(number, start + 1);
            let (first, end) = (
                self.mark(number, start, false),
                self.mark(number, start + 3, true),
            );
            vec![first, self.sound(number, start), x, z, end]
        }

        /// A log that has taken events, with a table whose byte at a position is the
        /// position's last eight bits.
        fn log(&self, events: &[Event]) -> Log {
            let mut log = Log::default();
            self.take(&mut log, events);
            log
        }

        fn take(&self, log: &mut Log, events: &[Event]) {
            let table = Vec::from_iter((0..TABLE).map(|position| position as u8));
            log.take(&self.names, events, None, Some(&table));
        }
    }

    /// A write as it is this many positions later.
    fn later(mut event: Event, positions: u32) -> Event {
        if let Event::Game(RandomEvent::Write(write)) = &mut event {
            (write.before, write.after) = (write.before + positions, write.after + positions);
        }
        event
    }

    /// The places of the readers data in a build.
    fn places(model: &Model) -> Places {
        Places::new(model).unwrap()
    }

    /// A row of a recording with a frame delta, and with a check cursor or without check
    /// values.
    fn row(delta: u32, cursor: Option<u16>) -> Row {
        let position = [0; 3];
        Row {
            checks: cursor.map(|cursor| Checks { position, cursor }),
            ..Row::new(0, delta)
        }
    }

    /// Rows with a frame delta of 1 and these check cursors.
    fn rows(cursors: &[u16]) -> Vec<Row> {
        Vec::from_iter(cursors.iter().map(|cursor| row(1, Some(*cursor))))
    }

    /// The stamp of a record whose row has a frame delta of 1 and this check cursor.
    fn stamp(number: u32, row: usize, cursor: u16) -> Stamp {
        Stamp::Played(number, row, self::row(1, Some(cursor)))
    }

    /// The game plays the rows of a recording from a row on, in the updates from `first` on:
    /// the log gets the stamps of their records, and the game is then behind the last row.
    fn play(log: &mut Log, first: u32, recording: &[Row], from: usize) {
        let played = recording.iter().enumerate().skip(from).zip(first..);
        let stamps = played.map(|((row, played), number)| Stamp::Played(number, row, *played));
        let stamps = Vec::from_iter(stamps);
        let passed = first + stamps.len() as u32;
        log.stamped(passed, &stamps, Some(recording.len()));
    }

    /// A line of the list as text: its columns with bars between them.
    fn shown(line: &Line) -> String {
        let number =
            |number: Option<u32>| number.map_or_else(String::new, |number| number.to_string());
        let (delta, position) = (number(line.delta), number(line.position));
        let columns = [
            line.update(),
            delta,
            position,
            line.movement(),
            line.marked(),
            line.read_by.clone(),
        ];
        columns.join(" | ")
    }

    /// The lines of the list as text.
    fn lines(log: &Log) -> Vec<String> {
        let lines = (0..log.lines()).map(|line| log.line(log.entry_of(line)));
        Vec::from_iter(lines.map(|line| shown(&line)))
    }

    /// The updates of the lines of the list.
    fn updates(log: &Log) -> Vec<String> {
        let lines = (0..log.lines()).map(|line| log.line(log.entry_of(line)));
        Vec::from_iter(lines.map(|line| line.update()))
    }

    /// The detail of an entry as text: each line with bars between its columns.
    fn detail(log: &Log, entry: usize) -> Vec<String> {
        let text = |line: Detail| {
            let position = line
                .position
                .map_or_else(String::new, |position| position.to_string());
            let columns = [
                position,
                line.read(),
                line.got(),
                line.text.clone(),
                line.object.clone(),
                line.caller.clone(),
            ];
            match line.kind {
                Kind::Caption => format!("[{}]", line.text),
                _ => columns.join(" | "),
            }
        };
        log.detail(entry).into_iter().map(text).collect()
    }

    /// Whether the log's entries, runs and lines fit each other: what holds behind every take
    /// and every stamp. The error says what does not.
    fn sound(log: &Log) -> Result<(), String> {
        let ends = log.entries.iter().map(|entry| entry.end);
        if !{ ends }.is_sorted()
            || log.entries.last().map_or(0, |entry| entry.end) != log.runs.len() as u32
        {
            return Err("the runs of the entries do not follow each other".into());
        }
        let (lines, waiting) = log.entries.split_at(log.rows);
        let keys = lines
            .iter()
            .map(|entry| entry.stamp.map(|played| (played.row, entry.number != 0)));
        let keys = Vec::from_iter(keys);
        if keys.contains(&None) || !keys.is_sorted_by(|one, other| one < other) {
            return Err(format!(
                "the lines are not in the order of their rows: {keys:?}"
            ));
        }
        if waiting.iter().any(|entry| entry.stamp.is_some()) {
            return Err("an entry that waits has a row".into());
        }
        // The writes outside updates of a line are those before the update of its row.
        let pairs = lines
            .windows(2)
            .all(|pair| pair[0].number != 0 || pair[1].number != 0);
        if !pairs || lines.last().is_some_and(|entry| entry.number == 0) {
            return Err("a line of writes outside updates has no update behind it".into());
        }
        if log.open && log.entries.last().is_none_or(|entry| entry.number == 0) {
            return Err("no update is under way".into());
        }
        Ok(())
    }

    /// What the test fixture has: an excerpt of the events of a replay of Andy's House.
    struct Fixture {
        code: Range<u32>,
        table: Vec<u8>,
        /// The frame deltas of the rows from an update on.
        deltas: Vec<(usize, Vec<u32>)>,
        events: Vec<Event>,
    }

    fn fixture() -> Fixture {
        let hex = |text: &str| u32::from_str_radix(text.trim_start_matches("0x"), 16).unwrap();
        let numbers =
            |text: &str| Vec::from_iter(text.split(' ').map(|number| number.parse().unwrap()));
        let mut fixture = Fixture {
            code: 0..0,
            table: vec![0; TABLE],
            deltas: Vec::new(),
            events: Vec::new(),
        };
        let text = include_str!("../../testdata/rng/andys-house.tsv");
        for line in text.lines().filter(|line| !line.starts_with('#')) {
            let fields = Vec::from_iter(line.split('\t'));
            let (number, thread) = (fields[1].parse().unwrap_or_default(), THREAD);
            match fields[0] {
                "code" => fixture.code = hex(fields[1])..hex(fields[2]),
                "table" => {
                    let (first, bytes) = (number as usize, numbers(fields[2]));
                    let bytes = Vec::from_iter(bytes.iter().map(|byte| *byte as u8));
                    fixture.table[first..first + bytes.len()].copy_from_slice(&bytes);
                }
                "delta" => fixture.deltas.push((number as usize, numbers(fields[2]))),
                "U" => fixture.events.push(Event::Game(RandomEvent::Update {
                    number,
                    cursor: hex(fields[2]),
                    thread,
                })),
                "D" => fixture.events.push(Event::Game(RandomEvent::Updated {
                    number,
                    cursor: hex(fields[2]),
                    thread,
                })),
                _ => fixture
                    .events
                    .push(Event::Game(RandomEvent::Write(RandomWrite {
                        update: number,
                        at: hex(fields[2]),
                        before: hex(fields[3]),
                        after: hex(fields[4]),
                        caller: hex(fields[5]),
                        slots: [hex(fields[6]), hex(fields[7]), hex(fields[8])],
                        actor: hex(fields[9]),
                        thread,
                    }))),
            }
        }
        fixture
    }

    #[test]
    fn a_real_log_gives_its_text_of_copy() {
        let (model, fixture) = (us(), fixture());
        let names = Names::new(&model, places(&model), fixture.code.clone()).unwrap();
        // The recording of the replay: its rows have the frame deltas of the replay, and the
        // check cursors that the updates of the log began at.
        let starts = fixture.events.iter().filter_map(|event| match event {
            Event::Game(RandomEvent::Update { number, cursor, .. }) => {
                Some((*number, names.position(*cursor)))
            }
            _ => None,
        });
        let starts = Vec::from_iter(starts);
        let (last, wrapped) = (starts.len() - 1, starts[starts.len() - 1].0 as usize);
        let mut recording = vec![row(1, None); wrapped];
        for (first, deltas) in &fixture.deltas {
            for (row, delta) in recording[first - 1..].iter_mut().zip(deltas) {
                row.delta = *delta;
            }
        }
        for (number, start) in &starts {
            recording[*number as usize - 1].checks = Some(Checks {
                position: [0; 3],
                cursor: *start as u16,
            });
        }
        let stamps = starts.iter().map(|(number, _)| {
            let row = *number as usize - 1;
            Stamp::Played(*number, row, recording[row])
        });
        let stamps = Vec::from_iter(stamps);
        // The log of the first updates, and behind a new start of the agent's log that of
        // the update with the first wrap of the recording.
        let split = fixture.events.len() - 6;
        let (mut log, table) = (Log::default(), Some(&fixture.table[..]));
        log.take(&names, &fixture.events[..split], None, table);
        log.stamped(last as u32 + 1, &stamps[..last], Some(last));
        log.begin();
        log.take(&names, &fixture.events[split..], None, table);
        log.stamped(wrapped as u32 + 1, &stamps[last..], Some(wrapped));
        sound(&log).unwrap();
        // The file has the text of `Copy` of every line: the line `load`, the first
        // updates, the update with the wrap, and the line of the place.
        let text = log.copy(0..log.entries(), log.next(None), usize::MAX);
        let expected = include_str!("../../testdata/rng/andys-house.txt");
        for (line, (ours, theirs)) in text.lines().zip(expected.lines()).enumerate() {
            assert_eq!(ours, theirs, "line {}", line + 1);
        }
        assert_eq!(text.lines().count(), expected.lines().count());

        // With the actors of the frame's read, an actor has its creature, as on the map.
        let actor = Fields::new(&model, "Toy2::CreatureActor", [".creatureId"]).unwrap();
        let creature = |name: &str| (0..=255).find(|number| creature_name(&model, *number) == name);
        let mut actors = vec![0; names.actors().1 as usize];
        for (slot, name) in [(27, "ZURG1"), (28, "ZURG3")] {
            let number = creature(name).unwrap().to_le_bytes();
            actors[slot * actor.size..][actor.ranges[0].clone()].copy_from_slice(&number);
        }
        let mut log = Log::default();
        log.take(&names, &fixture.events[..split], Some(&actors), None);
        log.stamped(last as u32 + 1, &stamps[..last], Some(last));
        let first = "view sway spring x1, Actor 28: ZURG3 movement script op 5 x2, \
            Actor 28: ZURG3 movement script op 2 x1, sound effect 44 pitch variation x1, \
            Buzz contact effects x2";
        assert_eq!(log.line(1).read_by, first);
        let objects = log
            .detail(1)
            .into_iter()
            .filter(|line| line.kind == Kind::Write(Move::Read));
        let objects = Vec::from_iter(objects.map(|line| line.object));
        let (actor, sound) = ("Actor 28: ZURG3", "Actor 28: ZURG3, sound effect 44");
        assert_eq!(objects, ["", actor, actor, sound, ""]);
        // Without the table's bytes a line has no values, and with those of a later take it
        // has them.
        assert!(log.detail(1).iter().all(|line| line.values.is_empty()));
        log.take(&names, &[], None, Some(&[7; TABLE]));
        let values = log.detail(1).into_iter().flat_map(|line| line.values);
        assert_eq!(Vec::from_iter(values.map(|value| value.byte)), [7; 7]);
    }

    #[test]
    fn a_take_can_end_inside_an_update() {
        let game = Game::new();
        let update = game.quiet(7, 20);
        let mut log = game.log(&update[..2]);
        play(&mut log, 7, &rows(&[20]), 0);
        // The update is under way: its line has what the log has of it so far, and the
        // events that come next have its end.
        let sound = "sound effect 44 pitch variation x1";
        assert_eq!(lines(&log), [format!("1 | 1 | 20 | 1 |  | {sound}")]);
        game.take(&mut log, &[]);
        game.take(&mut log, &update[2..3]);
        game.take(&mut log, &update[3..]);
        assert_eq!(lines(&log), [format!("1 | 1 | 20 | 3 |  | {QUIET}")]);
        // A run of reads is one line, also where a take ended inside it.
        let lines = [
            "[Actors]",
            "20 | 1 | 20 | sound effect pitch variation | Actor 28, sound effect 44 | \
                CreatureBehaviour::Zurg3+0x51",
            "[Contact effects]",
            "21 | 2 | 21 22 | Buzz contact effects |  | Game::MainLoop+0x1bf",
        ];
        assert_eq!(detail(&log, 0), lines);

        // The agent's log goes off inside an update: the line, the detail and the text of
        // `Copy` say that the update is incomplete.
        let mut log = game.log(&[game.quiet(7, 20), game.quiet(8, 23)[..4].to_vec()].concat());
        play(&mut log, 7, &rows(&[20, 23]), 0);
        let said = |log: &Log| {
            let lacks = |line: &Detail| line.kind == Kind::Incomplete;
            let copy = log.copy(1..2, None, usize::MAX);
            let copied = copy.lines().filter(|line| line.contains("incomplete"));
            let copied = Vec::from_iter(copied.map(str::to_owned));
            (
                log.line(1).marked(),
                log.detail(1).iter().any(lacks),
                copied,
            )
        };
        assert_eq!(said(&log), (String::new(), false, Vec::new()));
        log.end();
        let copied = vec![
            format!("2\t1\t23\t3\tincomplete\t{QUIET}"),
            "\t\t\t\t\t\t\tincomplete: the log has no end of the update\t".to_owned(),
        ];
        assert_eq!(said(&log), ("incomplete".into(), true, copied));
    }

    #[test]
    fn an_update_is_a_line_from_the_stamp_of_its_record_on() {
        let game = Game::new();
        // The events of two updates, of which the tape has the record of the first: the
        // second waits for its stamp, and is the update that plays the row of the place.
        let mut log = game.log(&[game.quiet(7, 20), game.quiet(8, 23)].concat());
        log.stamped(8, &[stamp(7, 0, 20)], Some(1));
        assert_eq!(lines(&log), [format!("1 | 1 | 20 | 3 |  | {QUIET}")]);
        assert_eq!((log.entries.len(), log.next(Some(0))), (2, Some(23)));
        log.stamped(9, &[stamp(8, 1, 23)], Some(2));
        assert_eq!(updates(&log), ["1", "2"]);
        // The game played update 9 without the log: its row has no line.
        game.take(&mut log, &game.quiet(10, 29));
        let stamps = [stamp(9, 2, 26), stamp(10, 3, 29)];
        log.stamped(11, &stamps, Some(4));
        assert_eq!(updates(&log), ["1", "2", "4"]);
        // The recording tool made no row of the records of the updates 11 and 13: an entry
        // without a stamp goes once a stamp or the tape has passed its number.
        let three = [game.quiet(11, 32), game.quiet(12, 35), game.quiet(13, 38)].concat();
        game.take(&mut log, &three);
        log.stamped(14, &[stamp(12, 4, 35)], Some(5));
        let numbers = |log: &Log| Vec::from_iter(log.entries.iter().map(|entry| entry.number));
        assert_eq!((numbers(&log), log.rows), (vec![7, 8, 10, 12], 4));
        // A frame without records has an earlier number than the frame before it: it passes
        // no entry that waits for its stamp.
        game.take(&mut log, &game.quiet(14, 44));
        log.stamped(13, &[], Some(5));
        assert_eq!((numbers(&log), log.rows), (vec![7, 8, 10, 12, 14], 4));
        // So an entry goes when the agent's log goes on anew, or the connection ends: its
        // number is of another log then. The writes outside updates that no update had
        // followed are of the log before too.
        game.take(&mut log, &[game.sway(0, 47)]);
        assert_eq!(log.entries.len(), 6);
        log.begin();
        assert_eq!(
            (numbers(&log), log.next(Some(5))),
            (vec![7, 8, 10, 12], Some(5))
        );
        game.take(&mut log, &game.quiet(14, 44));
        log.stamped(15, &[stamp(14, 5, 44)], Some(6));
        assert_eq!(updates(&log), ["1", "2", "4", "5", "6"]);
        sound(&log).unwrap();
        // Updates whose records the log gets no stamps of, as while recording is off: no
        // more of them wait than a take has events at the most.
        let more = MAX_RANDOM_EVENTS as u32 + 10;
        let marks = |number| [game.mark(number, 0, false), game.mark(number, 0, true)];
        game.take(&mut log, &Vec::from_iter((20..20 + more).flat_map(marks)));
        log.stamped(15, &[], Some(6));
        assert_eq!((log.rows, log.entries.len()), (5, 5 + MAX_RANDOM_EVENTS));
        assert_eq!(log.entries[5].number, 30);
    }

    #[test]
    fn the_lines_from_the_place_on_leave() {
        let game = Game::new();
        let events = (0..5).flat_map(|row| game.quiet(101 + row, 3 * row));
        let mut log = game.log(&Vec::from_iter(events));
        play(&mut log, 101, &rows(&[0, 3, 6, 9, 12]), 0);
        assert_eq!(updates(&log), ["1", "2", "3", "4", "5"]);
        // A restore has the game before the third row again, where the game is held: the
        // lines from that row on leave, with their runs.
        log.stamped(106, &[], Some(2));
        assert_eq!(
            (updates(&log), log.runs.len()),
            (vec!["1".into(), "2".into()], 4)
        );
        assert_eq!(log.find((1, true)), Some(1));
        assert_eq!(log.find((2, true)), None);
        // The game plays on by itself: the row that it records is the next line. It began
        // where the line above it left the cursor, so its detail has no line for the restore.
        let other = [
            game.mark(106, 6, false),
            game.sway(106, 6),
            game.mark(106, 7, true),
        ];
        game.take(&mut log, &other);
        play(&mut log, 106, &rows(&[0, 3, 6]), 2);
        let after = [
            format!("1 | 1 | 0 | 3 |  | {QUIET}"),
            format!("2 | 1 | 3 | 3 |  | {QUIET}"),
            "3 | 1 | 6 | 1 |  | view sway spring x1".to_owned(),
        ];
        assert_eq!(lines(&log), after);
        assert_eq!(detail(&log, 2)[0], "[Camera apply]");
        // The game plays the second row again while its log is off: the lines from that row
        // on are of an earlier time, and the row has none.
        log.stamped(108, &[stamp(107, 1, 3)], Some(2));
        assert_eq!(updates(&log), ["1"]);
        // A replay from the start, whose first row the game has played when the frame comes.
        let again = [
            game.mark(108, 0, false),
            game.rain(108, 0),
            game.mark(108, 2, true),
        ];
        game.take(&mut log, &again);
        log.stamped(109, &[stamp(108, 0, 0)], Some(1));
        assert_eq!(lines(&log), ["1 | 1 | 0 | 2 |  | Slime Time rain x1"]);
        // The game is on no row of the recording: the lines stay.
        log.stamped(109, &[], None);
        assert_eq!(log.lines(), 1);
        // A game that goes onto the recording at its first row has no line.
        log.stamped(109, &[], Some(0));
        assert_eq!((log.lines(), log.entries.len(), log.runs.len()), (0, 0, 0));
        sound(&log).unwrap();
    }

    #[test]
    fn what_waits_from_before_a_restore_leaves() {
        let game = Game::new();
        // A frame with an update, two reads of the game's pause menu, the restore of a
        // save state, the update that the game played behind it, and a read behind that
        // update. The record of the second update comes with the next frame.
        let events = [
            game.quiet(41, 0),
            vec![game.sway(0, 3), game.sway(0, 4)],
            game.quiet(42, 3),
            vec![game.sway(0, 6)],
        ]
        .concat();
        let mut log = game.log(&events);
        log.stamped(42, &[stamp(41, 0, 0), Stamp::Restored(42)], Some(1));
        assert_eq!(
            (updates(&log), log.entries.len()),
            (vec!["1".to_owned()], 3)
        );
        // The reads of the pause are of before the restore: the second update has no
        // line of them before its own, and the read behind it waits for the next one.
        log.stamped(43, &[stamp(42, 1, 3)], Some(2));
        assert_eq!(updates(&log), ["1", "2", "outside"]);
        // A level's load is where a restore of the level's start takes the game.
        let mut log = game.log(&[game.reset(6), game.sway(0, 0)]);
        log.stamped(31, &[Stamp::Restored(31)], Some(0));
        assert_eq!(updates(&log), ["load"]);
        // The agent's log goes off: no update follows the writes that wait.
        log.end();
        assert_eq!((log.lines(), log.entries.len()), (0, 0));
        sound(&log).unwrap();
    }

    #[test]
    fn the_lines_from_a_changed_row_on_leave() {
        let game = Game::new();
        let logged = || {
            let events = (0..5).flat_map(|row| game.quiet(101 + row, 3 * row));
            let mut log = game.log(&Vec::from_iter(events));
            play(&mut log, 101, &rows(&[0, 3, 6, 9, 12]), 0);
            log
        };
        // A restored save state brings other rows from the third on, and has the game where
        // it was: the lines from the third row on are of updates that played other rows.
        let mut log = logged();
        log.stamped(106, &[Stamp::Changed(2)], Some(5));
        assert_eq!(updates(&log), ["1", "2"]);
        // A frame can have the record of an update before such a restore and that of one
        // behind it: the game played a sixth row, and from the save state the fifth. The
        // line of the update that it played behind the restore stays.
        let mut log = logged();
        game.take(
            &mut log,
            &[game.quiet(106, 15), game.quiet(107, 12)].concat(),
        );
        let stamps = [stamp(106, 5, 15), Stamp::Changed(2), stamp(107, 4, 12)];
        log.stamped(108, &stamps, Some(5));
        assert_eq!(updates(&log), ["1", "2", "5"]);
        // While the game is on no row the lines stay. An edit changes the rows at once: the
        // lines from its row on leave. A change behind the lines takes none.
        let mut log = logged();
        log.stamped(106, &[], None);
        assert_eq!(log.lines(), 5);
        log.stamped(106, &[Stamp::Changed(3)], None);
        assert_eq!(updates(&log), ["1", "2", "3"]);
        log.stamped(106, &[Stamp::Changed(7)], None);
        assert_eq!(log.lines(), 3);
        // And all leave with another recording.
        log.stamped(106, &[Stamp::Changed(0)], None);
        assert_eq!((log.lines(), log.entries.len(), log.runs.len()), (0, 0, 0));
        sound(&log).unwrap();
    }

    #[test]
    fn lost_events_leave_incomplete_updates() {
        let game = Game::new();
        let lost = vec![Event::Lost(4)];
        // The agent lost events: the end of update 21 and the start of update 22.
        let mut log = game.log(&game.quiet(21, 0)[..3]);
        game.take(&mut log, &[&lost, &game.quiet(22, 3)[2..]].concat());
        game.take(&mut log, &game.quiet(23, 6));
        play(&mut log, 21, &rows(&[0, 3, 6]), 0);
        let sound = "sound effect 44 pitch variation x1";
        let listed = [
            &*format!("1 | 1 | 0 | 2 | incomplete | {sound}, Buzz contact effects x1"),
            "2 | 1 |  | 2 | incomplete | Buzz contact effects x2",
            &*format!("3 | 1 | 6 | 3 |  | {QUIET}"),
        ];
        assert_eq!(lines(&log), listed);
        for entry in [0, 1] {
            let last = detail(&log, entry).pop();
            assert_eq!(last.unwrap(), " |  |  | incomplete: events were lost |  | ");
        }
        // An update whose end the log lacks is incomplete too: the log went off inside it,
        // and the write that follows is outside an update.
        let mut log = game.log(&game.quiet(31, 0)[..4]);
        game.take(&mut log, &[game.sway(0, 3)]);
        assert!(!log.open);
        play(&mut log, 31, &rows(&[0]), 0);
        assert_eq!(log.line(0).marked(), "incomplete");
        let last = detail(&log, 0).pop();
        let no_end = " |  |  | incomplete: the log has no end of the update |  | ";
        assert_eq!(last.unwrap(), no_end);

        // Events that were lost inside an update can be why the writes that the log has of
        // it do not follow each other: it says nothing else of that.
        let kinds = |lines: Vec<Detail>| Vec::from_iter(lines.iter().map(|line| line.kind));
        let (caption, reads) = (Kind::Caption, Kind::Write(Move::Read));
        let [x, z] = game.contact(51, 1);
        let mut log = game.log(&[game.mark(51, 0, false), game.sound(51, 0), x]);
        game.take(&mut log, &[lost[0], later(z, 1), game.mark(51, 5, true)]);
        play(&mut log, 51, &rows(&[0]), 0);
        assert_eq!(log.line(0).marked(), "incomplete");
        let inside = [caption, reads, caption, reads, reads, Kind::Incomplete];
        assert_eq!(kinds(log.detail(0)), inside);
        // So can events that were lost before writes outside updates, and while such writes
        // go on.
        let mut log = game.log(&game.quiet(41, 0));
        game.take(&mut log, &[lost[0], game.sway(0, 4)]);
        game.take(&mut log, &game.quiet(42, 5));
        game.take(&mut log, &[game.sway(0, 8)]);
        game.take(&mut log, &[lost[0], game.sway(0, 10)]);
        play(&mut log, 41, &rows(&[0, 5]), 0);
        let around = [
            &*format!("1 | 1 | 0 | 3 |  | {QUIET}"),
            "outside |  | 4 | 1 | incomplete | view sway spring x1",
            &*format!("2 | 1 | 5 | 3 |  | {QUIET}"),
            "outside |  | 8 | 2 | incomplete | view sway spring x2",
        ];
        assert_eq!(lines(&log), around);
        assert_eq!(kinds(log.detail(1)), [caption, reads]);
        assert_eq!(kinds(log.detail(3)), [caption, reads, reads]);
        // A new log of the agent has nothing of the loss.
        log.begin();
        game.take(&mut log, &game.quiet(52, 8));
        play(&mut log, 52, &rows(&[0, 5, 8]), 2);
        assert_eq!(log.line(3).marked(), "");
    }

    #[test]
    fn the_lines_of_a_wrap_a_reset_and_a_write_from_outside() {
        let game = Game::new();
        // What the menus read, the level's reset, and a read of the level's load. While
        // no update has followed, the line of the load stands above the line of the place.
        let mut log = game.log(&[game.sway(0, 5), game.reset(6), game.sway(0, 0)]);
        log.stamped(31, &[], Some(0));
        let load = "load |  | 0 | 1 |  | view sway spring x1";
        assert_eq!(lines(&log), [load]);
        // A write of the tool, and an update that passes position 1500.
        let [x, z] = game.contact(31, 1499);
        let events = [
            game.mark(31, 1498, false),
            game.sound(31, 1498),
            x,
            z,
            game.wrap(31, 1501),
            game.sway(31, 1),
            game.mark(31, 2, true),
        ];
        game.take(&mut log, &events);
        play(&mut log, 31, &rows(&[1498]), 0);
        let listed = [
            load,
            "1 | 1 | 1498 | 4 +wrap |  | sound effect 44 pitch variation x1, \
                Buzz contact effects x2, view sway spring x1",
        ];
        assert_eq!(lines(&log), listed);
        // What the menus read before the reset is of no update.
        let load = [
            "[load]",
            "6 | reset | to 0 | cursor reset at level entry |  | Run+0x2b6",
            "0 | 1 | 0 | view sway spring |  | Camera::ApplyTransformToCamera+0x24c",
        ];
        assert_eq!(detail(&log, 0), load);
        // A line that is no read has no values of the table.
        let update = [
            "1 |  | to 1498 | written from outside the game's code |  | ",
            "[Actors]",
            "1498 | 1 | 218 | sound effect pitch variation | Actor 28, sound effect 44 | \
                CreatureBehaviour::Zurg3+0x51",
            "[Contact effects]",
            "1499 | 2 | 219 220 | Buzz contact effects |  | Game::MainLoop+0x1bf",
            "[Timers]",
            "1501 | wrap | -1500, to 1 | per-update wrap |  | Game::MainLoop+0x327",
            "[Camera apply]",
            "1 | 1 | 1 | view sway spring |  | Camera::ApplyTransformToCamera+0x24c",
        ];
        assert_eq!(detail(&log, 1), update);
        let mut valued = log
            .detail(1)
            .into_iter()
            .filter(|line| !line.values.is_empty());
        assert!(valued.all(|line| line.kind == Kind::Write(Move::Read)));
        // The instruction of the wrap and that of a read, each with its entry of the
        // readers data.
        let wrap = log.sites(log.detail(1)[6].reader.unwrap())[0];
        let said = (wrap.place(), wrap.write.unwrap().kind);
        assert_eq!(said, ("UpdateFrameTimers+0x248".into(), WriteKind::Wrap));
        let sway = log.sites(log.detail(1)[8].reader.unwrap())[0].write;
        let sway = sway.unwrap();
        assert_eq!((sway.kind, sway.advance), (WriteKind::Read, None));
        assert!(sway.label.starts_with("view sway spring: new target"));
    }

    #[test]
    fn writes_outside_updates_on_both_sides_of_a_row() {
        let game = Game::new();
        // The game's pause menu, in which a press of Menu runs one update, and the pause
        // goes on behind it.
        let paused = [game.sway(0, 3), game.sway(0, 4)];
        let still = [game.sway(0, 8), game.sway(0, 9), game.sway(0, 10)];
        let events = [
            &game.quiet(41, 0),
            &paused[..],
            &game.quiet(42, 5),
            &still[..],
        ]
        .concat();
        let mut log = game.log(&events);
        play(&mut log, 41, &rows(&[0, 5]), 0);
        let listed = [
            &*format!("1 | 1 | 0 | 3 |  | {QUIET}"),
            "outside |  | 3 | 2 |  | view sway spring x2",
            &*format!("2 | 1 | 5 | 3 |  | {QUIET}"),
            "outside |  | 8 | 3 |  | view sway spring x3",
        ];
        assert_eq!(lines(&log), listed);
        // The events of the take are newer than the frame's read: the place is behind them.
        assert_eq!(log.next(Some(8)), Some(11));
        game.take(&mut log, &[]);
        assert_eq!(log.next(Some(11)), Some(11));
        // The writes behind the last update wait for the update that follows them: their
        // line stands for no row yet, and it is no line while the game is on no row.
        let keys = [1, 2, 3].map(|entry| log.key(entry));
        assert_eq!(keys, [Some((1, false)), Some((1, true)), None]);
        let sway = "view sway spring |  | Camera::ApplyTransformToCamera+0x24c";
        assert_eq!(
            detail(&log, 1),
            ["[outside]", &*format!("3 | 2 | 3 4 | {sway}")]
        );
        assert_eq!(
            detail(&log, 3),
            ["[outside]", &*format!("8 | 3 | 8 9 10 | {sway}")]
        );
        log.stamped(43, &[], None);
        assert_eq!(log.lines(), 3);

        // A long pause takes the cursor behind the table, where a read has no value: in
        // the line of the pause and in the update behind it.
        let long = (2046..2050).map(|at| game.sway(0, at));
        let behind = [
            game.mark(43, 2050, false),
            game.sound(43, 2050),
            game.wrap(43, 2051),
            game.mark(43, 551, true),
        ];
        game.take(&mut log, &[Vec::from_iter(long), behind.to_vec()].concat());
        play(&mut log, 43, &rows(&[0, 5, 2050]), 2);
        let past = [
            "outside |  | 8 | 7 |  | view sway spring x7",
            "3 | 1 | 2050 | 1 +wrap |  | sound effect 44 pitch variation x1",
        ];
        assert_eq!(lines(&log)[3..], past);
        let values = |line: &Detail| (line.position, line.bytes, line.got());
        let pause = log.detail(3);
        assert_eq!(values(&pause[1]), (Some(8), 3, "8 9 10".into()));
        // The cursor went on behind the events that the log has of the pause.
        assert_eq!((pause[2].kind, pause[2].to), (Kind::Written, Some(2046)));
        assert_eq!(values(&pause[3]), (Some(2046), 4, "254 255".into()));
        assert_eq!(values(&log.detail(4)[1]), (Some(2050), 1, String::new()));
        sound(&log).unwrap();
    }

    #[test]
    fn what_the_log_does_not_account_for() {
        let game = Game::new();
        // An update whose second read does not begin where the first one ended, and one
        // that ended where no write of it had left the cursor.
        let [x, z] = game.contact(51, 2);
        let gap = [
            game.mark(51, 0, false),
            game.sound(51, 0),
            x,
            z,
            game.mark(51, 4, true),
        ];
        let end = [
            game.mark(52, 4, false),
            game.sound(52, 4),
            game.mark(52, 6, true),
        ];
        let mut log = game.log(&[&gap[..], &end[..]].concat());
        play(&mut log, 51, &rows(&[0, 4]), 0);
        let marks = [log.line(0).marked(), log.line(1).marked()];
        assert_eq!(marks, ["not accounted for", "not accounted for"]);
        assert_eq!(detail(&log, 0)[2], "1 |  | to 2 | not accounted for |  | ");
        assert_eq!(detail(&log, 1)[2], "5 |  | to 6 | not accounted for |  | ");

        // Where the tool wrote the cursor between two updates that the list has one below
        // the other, the second one says so, and both are accounted for.
        let mut log = game.log(&[game.quiet(81, 0), game.quiet(82, 100)].concat());
        play(&mut log, 81, &rows(&[0, 100]), 0);
        assert_eq!([log.line(0).marked(), log.line(1).marked()], ["", ""]);
        let written = "3 |  | to 100 | written from outside the game's code |  | ";
        assert_eq!(detail(&log, 1)[0], written);
        // So does a pause that began where the tool had put the cursor.
        game.take(
            &mut log,
            &[vec![game.sway(0, 200)], game.quiet(83, 201)].concat(),
        );
        play(&mut log, 83, &rows(&[0, 100, 201]), 2);
        let written = "103 |  | to 200 | written from outside the game's code |  | ";
        assert_eq!(detail(&log, 2)[..2], ["[outside]", written]);
        assert_eq!(detail(&log, 3)[0], "[Actors]");
        // An update that is no row behind the line above it says nothing of the way between
        // the two: the list has no line of the rows between them.
        let mut log = game.log(&[game.quiet(91, 0), game.quiet(95, 50)].concat());
        log.stamped(96, &[stamp(91, 0, 0), stamp(95, 4, 50)], Some(5));
        assert_eq!(updates(&log), ["1", "5"]);
        assert_eq!(detail(&log, 1)[0], "[Actors]");
        // The writes that no update has followed say it where the game is behind the row
        // of the last line, and not where it has played rows without the log since.
        game.take(&mut log, &[game.sway(0, 70)]);
        log.stamped(96, &[], Some(5));
        let written = "53 |  | to 70 | written from outside the game's code |  | ";
        assert_eq!(detail(&log, 2)[..2], ["[outside]", written]);
        log.stamped(99, &[], Some(8));
        assert_eq!(detail(&log, 2).len(), 2);
        // Nor does what the log has behind a new start of the agent's log: the pause in
        // which the log went off and on read on meanwhile, without the log.
        let mut log = game.log(&[game.quiet(101, 0), vec![game.sway(0, 3)]].concat());
        play(&mut log, 101, &rows(&[0]), 0);
        log.end();
        log.begin();
        game.take(&mut log, &[game.sway(0, 10)]);
        log.stamped(102, &[], Some(1));
        assert_eq!(detail(&log, 1).len(), 2);
        game.take(&mut log, &game.quiet(102, 11));
        play(&mut log, 102, &rows(&[0, 11]), 1);
        assert_eq!(
            (detail(&log, 1).len(), &*detail(&log, 2)[0]),
            (2, "[Actors]")
        );

        // An update that began at another position than its row's check cursor is out of
        // step. A check cursor is 16 bits of a position, which a long pause takes past them.
        let mut log = game.log(&[game.quiet(11, 0), game.quiet(12, 4)].concat());
        play(&mut log, 11, &rows(&[0, 3]), 0);
        assert_eq!(
            [log.line(0).marked(), log.line(1).marked()],
            ["", "out of step"]
        );
        let mut log = game.log(&game.quiet(95, 70_000));
        play(&mut log, 95, &rows(&[4464]), 0);
        assert_eq!(
            shown(&log.line(0)),
            format!("1 | 1 | 70000 | 3 |  | {QUIET}")
        );
        // A row without check values is held against nothing.
        let mut log = game.log(&game.quiet(96, 7));
        play(&mut log, 96, &[row(2, None)], 0);
        assert_eq!(shown(&log.line(0)), format!("1 | 2 | 7 | 3 |  | {QUIET}"));
    }

    #[test]
    fn a_write_whose_place_or_caller_the_readers_data_does_not_name() {
        let game = Game::new();
        // A read of the movement script of the actor of slot 28, with a caller.
        let site = ("Toy2::Actor::UpdateAIMovement", 0x121);
        let behind = ("Toy2::Game::UpdateActors", 0x230);
        let read = |position: u32, caller: Option<u32>| {
            let mut event = game.write(
                1,
                (position, position + 1),
                site,
                behind,
                "Actors",
                Some(28),
            );
            if let Event::Game(RandomEvent::Write(write)) = &mut event {
                write.caller = caller.unwrap_or_default();
            }
            event
        };
        // A write at an address where the readers data has no instruction.
        let unnamed = |positions: (u32, u32)| {
            let mut event = game.write(1, positions, site, behind, "Actors", Some(28));
            if let Event::Game(RandomEvent::Write(write)) = &mut event {
                (write.at, write.caller) = (CODE.start + 0x100, 0);
            }
            event
        };
        let events = [
            game.mark(1, 0, false),
            // The return address behind the actor's call, and while the log has redirected
            // that call an address of the agent's entry, which is outside the game's code.
            read(0, Some(game.address(behind.0, behind.1))),
            read(1, Some(0x79A6_D1FF)),
            // None: the place has no depth, or its stack word did not pass the test.
            read(2, None),
            // A return address for which the data has no call.
            read(3, Some(CODE.start + 1)),
            // What a write without an entry did is told by how it moved the cursor.
            unnamed((4, 6)),
            unnamed((6, 2)),
            unnamed((2, 0)),
            unnamed((0, 1600)),
            unnamed((1600, 100)),
            game.mark(1, 100, true),
        ];
        let mut log = game.log(&events);
        play(&mut log, 1, &rows(&[0]), 0);
        let read_by = "Actor 28 movement script op 2 x4, 0x00401100 (Actor 28) x1";
        assert_eq!(lines(&log), [format!("1 | 1 | 0 | 6 +wrap |  | {read_by}")]);
        let script = "actor movement script op 2 | Actor 28";
        let lines = [
            "[Actors]",
            &*format!("0 | 2 | 0 1 | {script} | Game::UpdateActors+0x22b"),
            &*format!("2 | 1 | 2 | {script} | "),
            &*format!("3 | 1 | 3 | {script} | 0x00401001"),
            "4 | 1 | 4 [5] | 0x00401100 | Actor 28 | ",
            "6 |  | to 2 | 0x00401100 | Actor 28 | ",
            "2 | reset | to 0 | 0x00401100 | Actor 28 | ",
            "0 |  | to 1600 | 0x00401100 | Actor 28 | ",
            "1600 | wrap | -1500, to 100 | 0x00401100 | Actor 28 | ",
        ];
        assert_eq!(detail(&log, 0), lines);
        // The readers data has no entry of such an instruction.
        let sites = log.sites(log.detail(0)[4].reader.unwrap());
        let said = (sites.len(), sites[0].place(), sites[0].write.is_none());
        assert_eq!(said, (1, "0x00401100".into(), true));
    }

    #[test]
    fn reads_that_follow_each_other_are_one_run() {
        let game = Game::new();
        // The rain's two reads, of which each passes a byte over, are one run. Reads of one
        // reader that move the cursor otherwise are runs of their own, and one line.
        let rain = game.rain(7, 0);
        let (site, caller) = (
            ("Toy2::BombsAway::Interactions", 0xC1C),
            ("Toy2::Game::MainLoop", 0x1A6),
        );
        let one = game.write(7, (4, 5), site, caller, "Level script", None);
        let events = [
            game.mark(7, 0, false),
            rain,
            later(rain, 2),
            one,
            later(rain, 5),
            game.mark(7, 7, true),
        ];
        let mut log = game.log(&events);
        play(&mut log, 7, &rows(&[0]), 0);
        let runs = log.runs.iter();
        let runs = Vec::from_iter(runs.map(|run| (run.before, run.after, run.writes)));
        assert_eq!(runs, [(0, 4, 2), (4, 5, 1), (5, 7, 1)]);
        assert_eq!(lines(&log), ["1 | 1 | 0 | 7 |  | Slime Time rain x4"]);
        let line = "0 | 4 | 0 [1] 2 [3] 4 5 [6] | Slime Time rain |  | Game::MainLoop+0x1a1";
        assert_eq!(detail(&log, 0), ["[Level script]", line]);

        // A pause of the game is one run, however long it reads on. Its line of the detail
        // has the values that the table has.
        let pause = Vec::from_iter((7..40_007).map(|at| game.sway(0, at)));
        for reads in pause.chunks(1000) {
            game.take(&mut log, reads);
        }
        log.stamped(8, &[], Some(1));
        assert_eq!((log.runs.len(), log.lines()), (4, 2));
        assert_eq!(log.line(1).read_by, "view sway spring x40000");
        let lines = log.detail(1);
        let line = (lines[1].position, lines[1].to, lines[1].bytes);
        assert_eq!(line, (Some(7), Some(40_007), 40_000));
        assert_eq!(lines[1].values.len(), TABLE - 7);
        // Writes outside updates by two readers in turn are a run each. Such a stretch
        // keeps its first 4,096 runs: its line is incomplete, and the line of the place
        // has the position behind its last write all the same.
        log.begin();
        let turns = |update, from: u32| {
            let turn = |at| {
                [
                    game.sway(update, from + 2 * at),
                    game.sound(update, from + 1 + 2 * at),
                ]
            };
            Vec::from_iter((0..RUNS as u32).flat_map(turn))
        };
        game.take(&mut log, &turns(0, 7));
        log.stamped(8, &[], Some(1));
        let line = log.line(1);
        let halves = "view sway spring x2048, sound effect 44 pitch variation x2048";
        assert_eq!((&*line.read_by, &*line.marked()), (halves, "incomplete"));
        assert_eq!((log.detail(1).len(), log.runs.len()), (1 + RUNS, 3 + RUNS));
        let behind = 7 + 2 * RUNS as u32;
        assert_eq!(log.next(None), Some(behind));
        // An update has an end, and keeps every run. The one behind the stretch begins
        // where the last write of the stretch left the cursor: nothing wrote the cursor
        // between the two.
        let update = [vec![game.mark(8, behind, false)], turns(8, behind)].concat();
        game.take(&mut log, &update);
        assert_eq!(log.runs.len(), 3 + 3 * RUNS);
        assert_eq!(detail(&log, 2)[0], "[Camera apply]");
    }

    #[test]
    fn the_filter_keeps_the_reads_that_it_names() {
        let game = Game::new();
        let only = [
            game.mark(102, 3, false),
            game.sway(102, 3),
            game.mark(102, 4, true),
        ];
        let mut rain = game.quiet(103, 4);
        rain.splice(4.., [game.rain(103, 7), game.mark(103, 9, true)]);
        let events = [
            game.quiet(101, 0),
            only.to_vec(),
            rain,
            vec![game.sway(0, 9)],
        ]
        .concat();
        let mut log = game.log(&events);
        play(&mut log, 101, &rows(&[0, 3, 4]), 0);
        let mut filtered = |filter| {
            log.sift(filter);
            lines(&log)
        };
        // The name of a reader, whatever the case of the letters: the list has the lines
        // with such a read, and counts those reads alone.
        let sound = [
            "1 | 1 | 0 | 1 |  | sound effect 44 pitch variation x1",
            "3 | 1 | 4 | 1 |  | sound effect 44 pitch variation x1",
        ];
        assert_eq!(filtered(" Sound Effect "), sound);
        // Its object, its function, its label, and what its read depends on.
        assert_eq!(filtered("actor 28"), sound);
        let contact = [
            "1 | 1 | 0 | 2 |  | Buzz contact effects x2",
            "3 | 1 | 4 | 2 |  | Buzz contact effects x2",
        ];
        assert_eq!(filtered("UpdateContactEffects"), contact);
        let rain = ["3 | 1 | 4 | 2 |  | Slime Time rain x1"];
        assert_eq!(filtered("ripple spawned ahead"), rain);
        assert_eq!(filtered("tick pulse"), rain);
        // The view sway is of a function of the camera, and the rain depends on the camera.
        let camera = [
            "2 | 1 | 3 | 1 |  | view sway spring x1",
            rain[0],
            "outside |  | 9 | 1 |  | view sway spring x1",
        ];
        assert_eq!(filtered("camera"), camera);
        // What its caller asked for.
        assert_eq!(filtered("zurg3+0x51"), sound);
        // The phase of the update in which it read, as a caption of the detail has it. A
        // read outside an update has none.
        assert_eq!(filtered("actors"), sound);
        assert_eq!(filtered("Camera apply"), camera[..1]);
        assert_eq!(filtered("level script"), rain);
        assert_eq!(filtered("no reader has this"), [""; 0]);
        assert_eq!(filtered("  ").len(), 4);

        // The detail and the totals have the reads of those readers alone, and a line of
        // the list is at its entry, or where the filter leaves it out at the next line.
        log.sift("contact");
        let lines = [
            "[Contact effects]",
            "5 | 2 | 5 6 | Buzz contact effects |  | Game::MainLoop+0x1bf",
        ];
        assert_eq!(detail(&log, 2), lines);
        assert_eq!(detail(&log, 1), [""; 0]);
        assert_eq!(detail(&log, 3), [""; 0]);
        let places = [0, 1, 2, 3].map(|entry| log.line_of(entry));
        assert_eq!((places, log.entry_of(1)), ([0, 1, 1, 2], 2));
        let listed = [0, 1, 2].map(|row| log.listed((row, true)));
        assert_eq!(listed, [Some(0), None, Some(1)]);
        let totals = log.totals(0..3);
        assert_eq!(
            totals.title(),
            "Totals of updates 1 to 3: position 0 to 9, 4 bytes read, 0 wraps"
        );
        assert_eq!(totals.readers.len(), 1);
        // The lines that the game plays behind a filter are held against it as they come.
        // The writes outside updates are no line while an update waits behind them.
        log.sift("sway");
        assert_eq!(updates(&log), ["2", "outside"]);
        game.take(&mut log, &game.quiet(104, 10)[..2]);
        log.sift("sway");
        assert_eq!(updates(&log), ["2"]);
        play(&mut log, 104, &rows(&[0, 3, 4, 10]), 3);
        log.sift("sway");
        assert_eq!(updates(&log), ["2", "outside"]);
        // An update that is under way gets a read that the filter names while two more
        // come.
        let more = [
            vec![game.sway(104, 11), game.mark(104, 12, true)],
            game.quiet(105, 12),
            game.quiet(106, 15),
        ]
        .concat();
        game.take(&mut log, &more);
        play(&mut log, 105, &rows(&[0, 3, 4, 10, 12, 15]), 4);
        log.sift("sway");
        assert_eq!(updates(&log), ["2", "outside", "4"]);
        // The game plays the second and the third row again, and reads otherwise: their
        // lines are of those updates. A line that leaves the list leaves the filtered one.
        game.take(&mut log, &[game.quiet(107, 3), game.quiet(108, 6)].concat());
        log.stamped(109, &[stamp(107, 1, 3), stamp(108, 2, 6)], Some(3));
        log.sift("sway");
        assert_eq!(updates(&log), [""; 0]);
        log.sift("contact");
        assert_eq!(updates(&log), ["1", "2", "3"]);
        log.stamped(109, &[], Some(1));
        log.sift("contact");
        assert_eq!(updates(&log), ["1"]);
        // A reader that the log meets behind the filter's text can have the text.
        log.sift("per-update wrap");
        assert_eq!(updates(&log), [""; 0]);
        let wrapped = [
            game.mark(109, 1501, false),
            game.wrap(109, 1501),
            game.mark(109, 1, true),
        ];
        game.take(&mut log, &wrapped);
        play(&mut log, 109, &rows(&[0, 1501]), 1);
        log.sift("per-update wrap");
        assert_eq!(updates(&log), ["2"]);
    }

    #[test]
    fn the_totals_of_a_range() {
        let game = Game::new();
        // Three updates: the second one reads the view sway twice, and wraps.
        let twice = [
            game.mark(102, 1503, false),
            game.sway(102, 1503),
            game.sound(102, 1504),
            game.wrap(102, 1505),
            game.sway(102, 5),
            game.mark(102, 6, true),
        ];
        let pause = vec![game.sway(0, 6), game.sway(0, 7)];
        let events = [
            game.quiet(101, 1500),
            twice.to_vec(),
            pause,
            game.quiet(103, 8),
        ]
        .concat();
        let mut log = game.log(&events);
        play(&mut log, 101, &rows(&[1500, 1503, 8]), 0);
        let totals = log.totals(0..4);
        let title = "Totals of updates 1 to 3: position 1500 to 11, 9 bytes read, 1 wrap, \
            2 bytes read outside updates";
        assert_eq!(totals.title(), title);
        let readers = totals.readers.iter().map(|total| {
            let numbers = [total.bytes, total.moved, total.updates];
            (
                &*total.read_by,
                &*total.object,
                numbers,
                total.in_one_update(),
            )
        });
        let sound = (
            "sound effect 44 pitch variation",
            "Actor 28, sound effect 44",
        );
        let expected = [
            ("Buzz contact effects", "", [4, 4, 2], "2".to_owned()),
            (sound.0, sound.1, [3, 3, 3], "1".to_owned()),
            ("view sway spring", "", [2, 2, 1], "2".to_owned()),
        ];
        assert_eq!(Vec::from_iter(readers), expected);
        // One update, and the lines of the pause and the update behind it.
        let one = log.totals(1..2);
        assert_eq!(
            one.title(),
            "Totals of updates 2 to 2: position 1503 to 6, 3 bytes read, 1 wrap"
        );
        let last = log.totals(2..4);
        let title = "Totals of updates 3 to 3: position 8 to 11, 3 bytes read, 0 wraps, \
            2 bytes read outside updates";
        assert_eq!(last.title(), title);
        // Two actors that make the same sound are two readers.
        let (site, caller) = (
            ("AudioManager::PlaySoundEffect", 0x16C),
            ("Toy2::CreatureBehaviour::Zurg3", 0x56),
        );
        let other = game.write(104, (12, 13), site, caller, "Actors", Some(27));
        let both = [
            game.mark(104, 11, false),
            game.sound(104, 11),
            other,
            game.mark(104, 13, true),
        ];
        game.take(&mut log, &both);
        play(&mut log, 104, &rows(&[1500, 1503, 8, 11]), 3);
        let objects = log.totals(4..5).readers.into_iter();
        let actors = ["Actor 28, sound effect 44", "Actor 27, sound effect 44"];
        assert_eq!(Vec::from_iter(objects.map(|total| total.object)), actors);
    }

    #[test]
    fn the_text_of_copy() {
        let game = Game::new();
        let mut rain = game.quiet(102, 4);
        rain.splice(4.., [game.rain(102, 7), game.mark(102, 9, true)]);
        let events = [game.quiet(101, 0), vec![game.sway(0, 3)], rain].concat();
        let mut log = game.log(&events);
        play(&mut log, 101, &rows(&[0, 4]), 0);
        let sound = "Actors\tActor 28, sound effect 44\tsound effect pitch variation\t\
            CreatureBehaviour::Zurg3+0x51";
        let contact = "Contact effects\t\tBuzz contact effects\tGame::MainLoop+0x1bf";
        // The line of the place has its position, and no value of the table.
        let text = [
            "Update\tDelta\tPosition\tMoved\tMarks\tRead by".to_owned(),
            "\tAt\tBytes\tMoved\tValues\tPhase\tObject\tReader\tCaller".to_owned(),
            format!("1\t1\t0\t3\t\t{QUIET}"),
            format!("\t0\t1\t1\t0\t{sound}"),
            format!("\t1\t2\t2\t1 2\t{contact}"),
            "outside\t\t3\t1\t\tview sway spring x1".to_owned(),
            "\t3\t1\t1\t3\t\t\tview sway spring\tCamera::ApplyTransformToCamera+0x24c".to_owned(),
            format!("2\t1\t4\t5\t\t{QUIET}, Slime Time rain x1"),
            format!("\t4\t1\t1\t4\t{sound}"),
            format!("\t5\t2\t2\t5 6\t{contact}"),
            "\t7\t1\t2\t7 [8]\tLevel script\t\tSlime Time rain\tGame::MainLoop+0x1a1".to_owned(),
            "next\t\t9\t\t\t".to_owned(),
        ];
        let all = log.copy(0..log.entries(), log.next(None), usize::MAX);
        assert_eq!(Vec::from_iter(all.lines()), text);
        // Some of the lines, and under the filter.
        let second = log.copy(1..3, None, usize::MAX);
        let lines = [&text[..2], &text[5..11]].concat();
        assert_eq!(Vec::from_iter(second.lines()), lines);
        log.sift("rain");
        let rain = log.copy(0..3, None, usize::MAX);
        let only = [
            &*text[0],
            &*text[1],
            "2\t1\t4\t2\t\tSlime Time rain x1",
            &*text[10],
        ];
        assert_eq!(Vec::from_iter(rain.lines()), only);
        // No more lines than asked for: the first ones that the filter keeps, without
        // the line of the place where the text leaves lines out.
        log.sift("contact");
        let updates = |most| {
            let text = log.copy(0..3, Some(9), most);
            let lines = text.lines().skip(2).filter(|line| !line.starts_with('\t'));
            let update = |line: &str| line.split('\t').next().unwrap_or_default().to_owned();
            Vec::from_iter(lines.map(update))
        };
        assert_eq!(updates(2), ["1", "2", "next"]);
        assert_eq!(updates(1), ["1"]);
    }

    #[test]
    fn the_oldest_lines_leave_at_the_cap() {
        let game = Game::new();
        // Twenty updates of two runs each, with a pause before the eleventh.
        let recording = rows(&Vec::from_iter((0..20).map(|row| 3 * row)));
        let mut log = Log::default();
        for row in 0..20 {
            if row == 10 {
                game.take(&mut log, &[game.sway(0, 500)]);
            }
            game.take(&mut log, &game.quiet(101 + row, 3 * row));
        }
        play(&mut log, 101, &recording, 0);
        log.sift("sway");
        assert_eq!(
            (log.entries.len(), log.runs.len(), log.lines()),
            (21, 41, 1)
        );
        // No more than eight entries: the lines of the first updates leave, down to seven
        // eighths of that, and a selection by what a line stands for finds the lines that
        // stay.
        log.cap(8);
        log.sift("sway");
        assert_eq!((log.entries.len(), log.runs.len(), log.lines()), (7, 14, 0));
        log.sift("");
        assert_eq!(updates(&log)[..2], ["14", "15"]);
        assert_eq!(
            [log.find((12, true)), log.find((19, true))],
            [None, Some(6)]
        );
        log.cap(4);
        assert_eq!(updates(&log), ["17", "18", "19", "20"]);
        sound(&log).unwrap();
        // The log keeps `ENTRIES` entries by itself: the take that brings one more takes
        // the oldest eighth out.
        let mut log = game.log(&game.quiet(1, 0));
        log.entries.resize(ENTRIES, log.entries[0]);
        game.take(&mut log, &game.quiet(2, 3));
        assert_eq!(log.entries.len(), ENTRIES - ENTRIES / 8);
        sound(&log).unwrap();
    }
}
