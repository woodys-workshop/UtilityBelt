//! The RNG panel: the box that turns the log on, the filter, the list with a line for each
//! update that the game played with the log on, and below it the detail of a line, or the
//! totals of the selected lines. The list has the line of the place as its last line, and
//! keeps that line at its bottom edge unless it is scrolled away from there.

use std::ops::Range;

use belt_data::WriteKind;
use eframe::egui;
use egui_extras::{Column, TableBuilder};

use super::log::{Detail, Key, Kind, Line, Log, Marks, Total, Totals, Value, What};
use super::names::Move;
use super::{Game, Rng};
use crate::model::integer;
use crate::replay::Replay;
use crate::shell::{self, Shared};
use crate::tables::{self, ABOUT, NUMBER, PLACE};
use crate::values::search;

/// The heights of the line with the titles and of a row of the two tables, without the
/// space below them, and of the line above the detail.
const HEADER: f32 = 20.0;
const ROW: f32 = 18.0;
const LINE: f32 = 20.0;
/// How many lines of the detail show at once: 19 of 20 updates have no more.
const DETAIL: usize = 9;
/// The least widths of the columns of the list between the number of an update and the
/// readers: the frame delta, the position and the movement with a wrap. A column of
/// numbers is wider while a line in view has a number that needs more room, and that of
/// the updates for a recording of a million rows and more.
const DELTA: f32 = 32.0;
const POSITION: f32 = 48.0;
const MOVED: f32 = 62.0;
/// Those of the detail before the reader: a position, the bytes, the movement and four
/// values of a read. The column of the values is wider while a line in view says where
/// the cursor went and needs more room, as a wrap behind a long pause of the game.
const AT: f32 = 38.0;
const BYTES: f32 = 34.0;
const MOVEMENT: f32 = 40.0;
const VALUES: f32 = 84.0;
/// Those of the totals that the detail has not: the updates, and the bytes in one.
const UPDATES: f32 = 50.0;
const IN_ONE: f32 = 82.0;
/// The most values that a line of the detail lays out, and that the pointer shows on it.
const LAID_OUT: usize = 32;
const UNDER_POINTER: usize = 256;
/// The most lines that `Copy` takes at once: about 5 MB of text in a level with rain.
const COPIED: usize = 10_000;

// What the pointer shows on the controls and on the titles.
const LOG: &str = "Has the game log every read of its random table while recording is on: \
    the list then has, for each update that the game plays on the recording, which code read \
    how many bytes for which object, and how far that moved the random cursor. While the \
    game logs, its code has a jump at each instruction that writes the random cursor, which \
    the hex view and a dump show. The box is unticked at every start of the app";
const FILTER: &str = "filter by reader, phase, function or object";
const COPY: &str = "Puts the listed updates on the clipboard, or the selected ones: a line \
    for each, and below it the lines of its detail, as text with tabs between the columns";
const NO_LINES: &str = "the list has no lines";
const UPDATE: &str = "The number of the update, as in the Recording panel, with the card of a \
    save state. The list has the updates that the game played with the log on, up to the one \
    that it plays next: when the game goes back or rows change, the lines from there on \
    leave. The number has the color of a warning where the update is out of step, not \
    accounted for or incomplete. A click selects the line, and a drag a run of lines, whose \
    totals the detail then shows. A click on the one selected line takes the selection away: \
    the detail is then that of the last update of the list";
const FRAME_DELTA: &str = "The frame delta of the row: the ticks that the update advances \
    the game by";
const BEFORE: &str = "The position of the random cursor in the random table before the update";
const MOVE: &str = "How far the reads of the update moved the random cursor. +wrap marks a \
    wrap, which takes the cursor back by 1500";
const READ_BY: &str = "Who read the random table in the update, in the order of their first \
    read, each with the bytes that it read";
const AT_POSITION: &str = "The position of the random cursor before the line";
const BYTES_READ: &str = "How many bytes the reader read there";
const MOVED_BY: &str = "How far the line moved the random cursor: a read can pass bytes over";
const GOT: &str = "The bytes of the random table that the reader got. A gray one was passed \
    over: its read moved the cursor by more than 1";
const READER: &str = "The code that read, in brackets the object that it read for, and \
    behind them the call that led to it. A click puts the reader into the filter field";
const TOTAL_BYTES: &str = "The bytes that the reader read in the selected updates";
const TOTAL_MOVED: &str = "How far its reads moved the random cursor";
const IN_UPDATES: &str = "In how many of the selected updates it read";
const IN_ONE_UPDATE: &str = "The least and the most bytes that it read in one of them";
const TOTAL_READER: &str = "The reader, with the object that it read for. A click puts it \
    into the filter field";
const ABOVE: &str = "What the detail is of: the selected line, the totals of the selected \
    lines, or with no line selected the last update of the list";
// What the pointer shows on the number of a line, for each mark that the line has.
const LOAD: &str = "What the game read between the reset of the random cursor at the level \
    entry and the update below";
const OUTSIDE: &str = "What the game read outside its updates before the update below, as \
    its pause menu does";
const SINCE: &str = "What the game has read outside its updates since its last update";
const NEXT: &str = "The position of the random cursor before the game's next update";
const OUT_OF_STEP: &str = "Out of step: the update began at another position of the random \
    cursor than the row has as its check value";
const UNACCOUNTED: &str = "Not accounted for: a read of the update does not begin where the \
    one before it left the random cursor, or the update did not end where its last read left \
    it. The detail has a line there";
const INCOMPLETE: &str = "Incomplete: the log has no end of this update, the game lost \
    events of it or before it, or the line has more writes outside updates than the log \
    keeps";

/// What the panel keeps from frame to frame. The window keeps it through its connections,
/// as it keeps the log.
#[derive(Default)]
pub struct View {
    /// The selected lines: that of the press, and the one that its drag has reached.
    selected: Option<(Key, Key)>,
    /// Whether the pointer is held down since a press on a line of the list.
    drag: bool,
    /// Whether the list is scrolled away from its end, where it stays until it is
    /// scrolled back. Where its end was when it last went with it: it holds still while
    /// the pointer is held down on a line, and the wheel takes it back from the page
    /// that it left. And where the frame before left it.
    away: bool,
    end: f32,
    at: f32,
    /// The first line in view behind the frame before, with its place in the list.
    first: Option<(Key, usize)>,
    /// A line for the list to bring into view: the one that an arrow key selected.
    reveal: Option<usize>,
    /// The entries that the detail last showed.
    detailed: Option<Range<usize>>,
}

/// What the pointer does in the panel in a frame.
#[derive(Default)]
struct Pointed {
    /// The line of the list that the pointer is on.
    line: Option<Key>,
    /// The line that the pointer was pressed on.
    press: Option<Key>,
    /// The reader of the detail that was clicked.
    reader: Option<String>,
}

/// What the part below the list shows.
enum Shown {
    /// The lines of an update.
    Lines(Vec<Detail>),
    /// The totals of the selected lines.
    Totals(Totals),
}

impl Rng {
    /// Draws the RNG panel: the box that turns the log on with its status line and `Copy`,
    /// the filter, the list, and the detail in the room of nine lines.
    pub fn ui(&mut self, ui: &mut egui::Ui, shared: &mut Shared<'_>, replay: &Replay) {
        let hooked = shared.memory.status.is_some_and(|status| status.hooked);
        let (status, warns) = self.line(replay, hooked);
        let Some(Game { names, .. }) = &self.game else {
            let missing = self.disabled.as_deref().unwrap_or_default();
            ui.label(format!("Disabled: {missing}"));
            return;
        };
        // The line of the place has the position of the random cursor.
        let cursor = shared.memory.get(names.places().cursor, 4);
        let position = cursor.ok().map(|bytes| integer(bytes, false) as u32);
        let position = position.map(|cursor| names.position(cursor));
        let (log, view, filter) = (&mut self.log, &mut self.view, &mut shared.kept.rng.filter);
        // The list has the line of the place while the game is on the recording.
        let next = replay.place().map(|_| log.next(position));
        if !ui.input(|input| input.pointer.primary_down()) {
            view.drag = false;
        }

        // The box, what the game does about it, and `Copy` at the right. The line is cut
        // short where it is too long, and whole under the pointer.
        let state = |ui: &mut egui::Ui| {
            ui.checkbox(&mut self.on, "Log random reads")
                .on_hover_text(LOG);
            if warns {
                ui.colored_label(ui.visuals().warn_fg_color, &status);
            } else {
                ui.label(&status);
            }
        };
        let empty = log.entries() == 0 && next.is_none();
        // The entries of the selected lines, where the log has them.
        let found = |log: &Log, (from, to): (Key, Key)| {
            let (from, to) = (log.find(from)?, log.find(to)?);
            Some(from.min(to)..from.max(to) + 1)
        };
        // How many lines a click on `Copy` takes, the selected ones or all, as the list
        // of the frame before had them: the filter is held against the log further down.
        let taken = view.selected.and_then(|selected| found(log, selected));
        let listed = |taken: Range<usize>| log.line_of(taken.end) - log.line_of(taken.start);
        let taken = taken.map_or(log.lines(), listed);
        let copy = |ui: &mut egui::Ui| {
            let about = |ui: &mut egui::Ui| {
                shell::about(ui, COPY, empty.then_some(NO_LINES));
                if !empty && taken > COPIED {
                    ui.label(format!("It takes the first {COPIED} of {taken} lines"));
                }
            };
            let button = ui.add_enabled(!empty, egui::Button::new("Copy"));
            button
                .on_hover_ui(about)
                .on_disabled_hover_ui(about)
                .clicked()
        };
        let sides = egui::Sides::new().shrink_left().truncate();
        let ((), copy) = sides.show(ui, state, copy);
        search(ui, filter, FILTER);

        log.sift(filter);
        // The selection is of rows: it shows while the list has their lines, and ends
        // when the recording no longer has the rows.
        let recorded = replay.recording().rows.len() as u32;
        let within = |(from, to): &(Key, Key)| from.0.max(to.0) < recorded;
        view.selected = view.selected.filter(within);
        // The arrow keys up and down select the line before and after the one that the
        // selection reached, and with Shift the lines up to it, while the list shows the
        // selection. The lines of the place are none to select. The keys are the list's
        // by its selection, also while its lines are not listed: it is the same selection
        // when they are back.
        let lines = log.lines();
        let key_of = |line: usize| log.key(log.entry_of(line));
        let rows = lines - usize::from(lines > 0 && key_of(lines - 1).is_none());
        let shown = view.selected;
        let shown = shown.and_then(|(from, to)| Some((log.listed(from)?, log.listed(to)?)));
        if let (Some(keys), Some(shown)) = (tables::keys(ui, view.selected), shown) {
            let (from, to) = keys.moved(shown, rows);
            (view.selected, view.reveal) = (key_of(from).zip(key_of(to)), Some(to));
        }
        let selected = view.selected.and_then(|selected| found(log, selected));
        if copy {
            // The selected lines, or all with the line of the place behind the last one.
            let (lines, next) = match &selected {
                Some(lines) => (lines.clone(), None),
                None => (0..log.entries(), next.flatten()),
            };
            ui.ctx().copy_text(log.copy(lines, next, COPIED));
        }
        let mut pointed = view.table(ui, log, replay, next, selected.as_ref(), rows);

        // The detail: the totals of several selected lines, one selected line, and with
        // none the last update of the list, with what the game has read outside updates
        // since its last update.
        let last = log.entries().checked_sub(1);
        let detailed = selected.clone().or(last.map(|last| last..last + 1));
        let top = (detailed != view.detailed).then_some(0.0);
        view.detailed = detailed;
        let (title, shown) = match (selected, last) {
            (Some(several), _) if several.len() > 1 => {
                let totals = log.totals(several);
                (totals.title(), Shown::Totals(totals))
            }
            (Some(one), _) => {
                let title = heading(&log.line(one.start));
                (title, Shown::Lines(log.detail(one.start)))
            }
            (None, Some(last)) => {
                // The last line is of that update, or of what the game has read since.
                let since = log.key(last).is_none();
                let played = last.checked_sub(usize::from(since));
                let mut lines = played.map_or_else(Vec::new, |played| log.detail(played));
                if since {
                    lines.extend(log.detail(last));
                }
                let title = heading(&log.line(played.unwrap_or(last)));
                (title, Shown::Lines(lines))
            }
            (None, None) => (String::new(), Shown::Lines(Vec::new())),
        };
        let size = egui::vec2(ui.available_width(), LINE);
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(size, layout, |ui| {
            ui.set_height(LINE);
            let line = ui.add(egui::Label::new(title).truncate());
            line.on_hover_text(ABOVE);
        });
        pointed.reader = match shown {
            Shown::Lines(lines) => detail(ui, log, &lines, top),
            Shown::Totals(totals) => sums(ui, &totals, top),
        };
        view.act(pointed, filter);
    }
}

impl View {
    /// Does what the pointer asks for: a press on a line of the list selects it, its
    /// drag the lines up to the one that the pointer is on, and a click on a reader of
    /// the detail puts the reader into the filter field.
    fn act(&mut self, pointed: Pointed, filter: &mut String) {
        if let Some(reader) = pointed.reader {
            *filter = reader;
        }
        if let Some(line) = pointed.press {
            // A click on the one selected line takes the selection away.
            let only = self.selected == Some((line, line));
            self.selected = (!only).then_some((line, line));
            self.drag = true;
        }
        // The drag reaches the line under the pointer, which can be another line in the
        // frame of the press already. A press counts in its own line wherever the pointer
        // is then.
        let reached = pointed.line.or(pointed.press);
        if let (true, Some((_, to)), Some(line)) = (self.drag, &mut self.selected, reached) {
            *to = line;
        }
    }

    /// Draws the list, and returns what the pointer does in it. While the list has the
    /// line of the place, `next` is the position of the random cursor before the game's
    /// next update. `selected` are the selected entries, and the first `rows` lines stand
    /// for a row and can be selected: all but those of the place.
    fn table(
        &mut self,
        ui: &mut egui::Ui,
        log: &Log,
        replay: &Replay,
        next: Option<Option<u32>>,
        selected: Option<&Range<usize>>,
        rows: usize,
    ) -> Pointed {
        let (place, states) = (replay.place(), replay.save_states());
        let (lines, spacing) = (log.lines(), ui.spacing().item_spacing.y);
        let count = lines + usize::from(next.is_some());
        // The list has the rows that fit whole above the detail, and one row where the
        // area leaves less: the panel then scrolls. Below it are the line above the
        // detail, the titles of the detail and its lines.
        let below = LINE + HEADER + 3.0 * spacing + DETAIL as f32 * (ROW + spacing);
        let fit = (ui.available_height() - HEADER - spacing - below) / (ROW + spacing);
        let fit = fit.floor().max(1.0);
        let height = fit * (ROW + spacing);
        let mut pointed = Pointed::default();
        let press = tables::Press::new(ui);

        // Without this the text of a cell takes the press on its line.
        ui.style_mut().interaction.selectable_labels = false;
        // The list is put where the lines of this frame end, which is past the end of the
        // lines of the frame before: without this a spring pulls it back from there.
        ui.spacing_mut().scroll.kinetic.rubber_band = false;
        // Whether the wheel turns down in this frame.
        let wheel = ui.input(|input| input.smooth_scroll_delta.y < 0.0);
        // The number of an update has the room of six digits, and of each digit that
        // the number of the recording's last row has beyond them.
        let font = egui::TextStyle::Body.resolve(ui.style());
        let digit = ui.fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
        let digits = replay.recording().rows.len().max(1).ilog10();
        let widest = NUMBER + digits.saturating_sub(5) as f32 * digit;
        let mut table = TableBuilder::new(ui)
            .id_salt("list")
            .striped(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .sense(egui::Sense::click())
            .animate_scrolling(false)
            // The detail below the list keeps its place, whatever lines the list has.
            .auto_shrink([true, false])
            .min_scrolled_height(ROW + spacing)
            .max_scroll_height(height)
            .column(Column::exact(widest))
            .column(Column::exact(DELTA))
            .column(number(POSITION))
            .column(number(MOVED))
            .column(Column::remainder().clip(true));
        // The last line ends where the list ends, in the frame that adds lines too: the
        // list is put there unless it is scrolled away from its end. It holds still in
        // the frame of a press and while the pointer is held down on a line: a press is
        // on the line that the frame before had there, and its drag reaches the lines
        // that the pointer is on.
        let held = self.drag || press.at.is_some();
        // Where the list is in this frame before a scroll.
        let mut start = self.at;
        if !self.away && !held {
            start = ((count as f32 - fit) * (ROW + spacing) - spacing).max(0.0);
            table = table.vertical_scroll_offset(start);
        } else if let Some((key, line)) = self.first
            && let Some(now) = log.listed(key).filter(|now| *now != line)
        {
            // Lines above the first one in view have left, as the oldest do at the log's
            // cap: the list stays on its lines, and so does the page that it left.
            let shift = (now as f32 - line as f32) * (ROW + spacing);
            (start, self.end) = (start + shift, self.end + shift);
            table = table.vertical_scroll_offset(start);
        }
        // The line that a key selected comes into view, which scrolls the list no further
        // than that: away from its end, or with the last such line to its end.
        if let Some(line) = self.reveal.take() {
            let line = if line + 1 == rows { count - 1 } else { line };
            table = table.scroll_to_row(line, None);
        }
        let dragging = self.drag;
        let columns = [
            ("Update", UPDATE),
            ("Delta", FRAME_DELTA),
            ("Position", BEFORE),
            ("Moved", MOVE),
            ("Read by", READ_BY),
        ];
        let table = table.header(HEADER, |header| titles(header, &columns));
        let list = table.body(|mut body| {
            // A drag that holds the pointer above or below the lines scrolls them, and
            // reaches the line at that edge.
            if dragging {
                let edge = tables::dragged(body.ui_mut(), ROW + spacing, rows);
                pointed.line = edge.and_then(|line| log.key(log.entry_of(line)));
            }
            body.rows(ROW, count, |mut row| {
                // The last line is that of the place.
                let entry = Some(row.index()).filter(|line| *line < lines);
                let entry = entry.map(|line| log.entry_of(line));
                let line = entry.map(|entry| log.line(entry));
                let key = entry.and_then(|entry| log.key(entry));
                let chosen = |lines: &Range<usize>| entry.is_some_and(|at| lines.contains(&at));
                row.set_selected(selected.is_some_and(chosen));
                let warns = line
                    .as_ref()
                    .is_some_and(|line| line.marks != Marks::default());
                // The save states that have the game as it was before the update of the
                // line: for the line of the place, the update that the game plays next.
                let before = match line.as_ref().map(|line| line.what) {
                    Some(What::Row(row)) => Some(row),
                    Some(_) => None,
                    None => place,
                };
                let here = states.iter().filter(|(_, row)| Some(*row) == before);
                let here = Vec::from_iter(here.map(|(slot, _)| slot.to_string()));
                let word = !matches!(line.as_ref().map(|line| line.what), Some(What::Row(_)));
                let (_, cell) = row.col(|ui| {
                    if line.is_none() {
                        ui.painter().rect_filled(ui.max_rect(), 0.0, PLACE);
                    }
                    let number = line.as_ref().map_or_else(|| "next".into(), Line::update);
                    let mut number = egui::RichText::new(number);
                    if warns {
                        number = number.color(ui.visuals().warn_fg_color);
                    }
                    tables::number(ui, number, word, &here);
                });
                let number = |number: Option<u32>| number.map(|number| number.to_string());
                let cells = match &line {
                    Some(line) => [
                        number(line.delta),
                        number(line.position),
                        Some(line.movement()),
                        Some(line.read_by.clone()),
                    ],
                    None => [None, number(next.flatten()), None, None],
                };
                for cell in cells {
                    row.col(|ui| drop(ui.label(cell.unwrap_or_default())));
                }
                let whole = row.response();
                if press.on(&whole) {
                    pointed.press = key;
                }
                if whole.contains_pointer() {
                    pointed.line = key;
                }
                // What the pointer shows on the number, for each mark of the line.
                tables::marks(cell, &here, &about(line.as_ref(), key.is_some()));
            });
        });
        // The list stays where it is from when it is scrolled away from its end. It goes
        // with its end again from when it is scrolled there, or from when the wheel takes
        // it down until a line of the page that it left is in view: the end of a game that
        // plays runs ahead of the wheel. Lines that come while the list holds still under
        // the pointer do not scroll it away.
        let (offset, page) = (list.state.clamped_offset().y, list.inner_rect.height());
        let end = (list.content_size.y - page).max(0.0);
        let back = wheel && offset > start + 0.5 && offset > self.end - page;
        self.away = match (self.away, held) {
            (false, true) => offset < self.end - 0.5,
            _ => offset < end - 0.5 && !back,
        };
        if !self.away && !held {
            self.end = end;
        }
        self.at = offset;
        let first = Some((offset / (ROW + spacing)) as usize).filter(|first| *first < lines);
        self.first = first.and_then(|first| Some((log.key(log.entry_of(first))?, first)));
        // A press on the bar that scrolls the list is on no line.
        let (inner, height) = (list.inner_rect, list.content_size.y);
        let bar = |at| on_bar(&ui.spacing().scroll, inner, height, at);
        if press.at.is_some_and(bar) {
            pointed.press = None;
        }
        pointed
    }
}

/// Whether a place is on the bar of a scroll area whose content shows in `inner` and has
/// a height. The area has its bar at its right end while the content does not fit, over
/// the content unless the style gives the bar room of its own.
fn on_bar(
    scroll: &egui::style::ScrollStyle,
    inner: egui::Rect,
    height: f32,
    at: egui::Pos2,
) -> bool {
    let right = inner.right() + scroll.allocated_width() - scroll.bar_outer_margin;
    inner.height().ceil() < height && at.x >= right - scroll.bar_width
}

/// What the pointer shows on the number of a line of the list, beside the save states that
/// lead to it: a text for each of its marks. Without a line it is the line of the place.
/// `rows` says that the line has its row.
fn about(line: Option<&Line>, rows: bool) -> Vec<String> {
    let Some(line) = line else {
        return vec![NEXT.into()];
    };
    let mut about = Vec::from_iter(match (line.what, rows) {
        (What::Row(_), _) => None,
        (What::Load, _) => Some(LOAD.to_owned()),
        (What::Outside, true) => Some(OUTSIDE.to_owned()),
        (What::Outside, false) => Some(SINCE.to_owned()),
    });
    let marks = [
        (line.marks.out_of_step, OUT_OF_STEP),
        (line.marks.unaccounted, UNACCOUNTED),
        (line.marks.incomplete, INCOMPLETE),
    ];
    let marks = marks.iter().filter(|(marked, _)| *marked);
    about.extend(marks.map(|(_, text)| (*text).to_owned()));
    about
}

/// The line above the detail of a line of the list: what it is, the position before it,
/// how far its reads moved the cursor, and its marks in words.
fn heading(line: &Line) -> String {
    let what = match line.what {
        What::Row(row) => format!("Update {}", row + 1),
        What::Load => "Load".into(),
        What::Outside => "Outside updates".into(),
    };
    let mut parts = Vec::new();
    parts.extend(line.position.map(|position| format!("position {position}")));
    parts.push(format!("moved {}", line.movement()));
    parts.extend(Some(line.marked()).filter(|marks| !marks.is_empty()));
    format!("{what}: {}", parts.join(", "))
}

/// A column of numbers: of a least width, and wider while a line in view has a number that
/// needs more room, as behind a long pause of the game.
fn number(least: f32) -> Column {
    Column::auto().at_least(least)
}

/// A text of parts, each in the color of a text or in that of a weak one.
fn parts(ui: &egui::Ui, parts: &[(&str, bool)]) -> egui::text::LayoutJob {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let mut job = egui::text::LayoutJob::default();
    for (text, weak) in parts {
        let color = match weak {
            true => ui.visuals().weak_text_color(),
            false => egui::Color32::PLACEHOLDER,
        };
        job.append(text, 0.0, egui::TextFormat::simple(font.clone(), color));
    }
    job
}

/// Lets what a cell of a table draws go on over the cells behind it, up to the right edge
/// of the table's rows, which are in `body`: for a line that is one text and no row of
/// columns.
fn spread(ui: &mut egui::Ui, body: egui::Rect) {
    ui.set_clip_rect(body);
    ui.set_max_width(body.right() - ui.max_rect().left());
}

/// A table of the part below the list, with these columns before its last one. It has the
/// room of the detail's lines whatever it holds, so that the list above it keeps its
/// height. `top` puts its first line at its top.
fn block<'a>(ui: &'a mut egui::Ui, columns: &[Column], top: Option<f32>) -> TableBuilder<'a> {
    let spacing = ui.spacing().item_spacing.y;
    let height = DETAIL as f32 * (ROW + spacing);
    ui.style_mut().interaction.selectable_labels = false;
    let mut table = TableBuilder::new(ui)
        .striped(true)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .auto_shrink([true, false])
        .min_scrolled_height(height)
        .max_scroll_height(height);
    for column in columns {
        table = table.column(*column);
    }
    if let Some(offset) = top {
        table = table.vertical_scroll_offset(offset);
    }
    table.column(Column::remainder().clip(true))
}

/// Draws the titles of a table, each with what the pointer shows on it.
fn titles(mut header: egui_extras::TableRow<'_, '_>, titles: &[(&str, &str)]) {
    for (title, about) in titles {
        let (_, title) = header.col(|ui| drop(ui.strong(*title)));
        title.on_hover_text(*about);
    }
}

/// Draws a reader of the part below the list, which is cut short at the panel's edge: a
/// click on it is a click on the reader. Returns its line.
fn reader(ui: &mut egui::Ui, text: egui::text::LayoutJob) -> egui::Response {
    let reader = egui::Label::new(text).truncate();
    let reader = reader.show_tooltip_when_elided(false);
    let reader = ui.add(reader.sense(egui::Sense::click()));
    reader.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Draws the detail of a line of the list: a line for each run of reads by one reader and
/// for each other write of the cursor, under a caption for each phase of the update, and a
/// line where the log does not connect or lacks events. Returns the reader that was
/// clicked.
fn detail(ui: &mut egui::Ui, log: &Log, lines: &[Detail], top: Option<f32>) -> Option<String> {
    let titled = [
        ("At", AT_POSITION),
        ("Bytes", BYTES_READ),
        ("Moved", MOVED_BY),
        ("Values", GOT),
        ("Reader", READER),
    ];
    let numbers = [AT, BYTES, MOVEMENT].map(number);
    // As a column of numbers, but with its least width in a first frame too: the title
    // of the reader keeps its room there.
    let values = Column::auto_with_initial_suggestion(VALUES).at_least(VALUES);
    let columns = [numbers.as_slice(), &[values]].concat();
    let table = block(ui, &columns, top).id_salt("detail");
    let table = table.header(HEADER, |header| titles(header, &titled));
    let mut clicked = None;
    table.body(|mut body| {
        let clip = body.ui_mut().clip_rect();
        body.rows(ROW, lines.len(), |mut row| {
            let line = &lines[row.index()];
            // A line that is one text: the phase, and what the log lacks of the update.
            if let Kind::Caption | Kind::Incomplete = line.kind {
                row.col(|ui| {
                    spread(ui, clip);
                    let text = egui::RichText::new(&line.text);
                    ui.add(egui::Label::new(match line.kind {
                        Kind::Caption => text.strong(),
                        _ => text,
                    }));
                });
                (1..titled.len()).for_each(|_| drop(row.col(|_| {})));
                return;
            }
            let position = line.position.map(|position| position.to_string());
            let moved = line.position.zip(line.to).map(|_| line.moved().to_string());
            for cell in [position, Some(line.read()), moved] {
                row.col(|ui| drop(ui.label(cell.unwrap_or_default())));
            }
            let (_, values) = row.col(|ui| match line.kind {
                // The bytes that a read passed over are gray. The values are cut at the
                // least width of their column, which they do not widen.
                Kind::Write(Move::Read) => {
                    let values = line.values.iter().take(LAID_OUT);
                    let text = |value: &Value| (format!("{} ", value.byte), value.skipped);
                    let values = Vec::from_iter(values.map(text));
                    let values = values.iter().map(|(text, weak)| (text.as_str(), *weak));
                    let values = egui::Label::new(parts(ui, &Vec::from_iter(values)));
                    ui.set_max_width(VALUES);
                    ui.add(values.truncate().show_tooltip_when_elided(false));
                }
                _ => drop(ui.label(line.got())),
            });
            if line.values.len() > 1 {
                values.on_hover_ui(|ui| {
                    ui.set_max_width(ABOUT);
                    let values = line.values.iter().take(UNDER_POINTER);
                    let values = Vec::from_iter(values.map(|value| match value.skipped {
                        true => format!("[{}]", value.byte),
                        false => value.byte.to_string(),
                    }));
                    ui.label(values.join(" "));
                    if line.values.len() > UNDER_POINTER {
                        ui.label(format!("and {} more", line.values.len() - UNDER_POINTER));
                    }
                });
            }
            row.col(|ui| {
                let Some(number) = line.reader else {
                    // Where the log does not connect.
                    let text = egui::RichText::new(&line.text);
                    ui.label(match line.kind {
                        Kind::Unaccounted => text.color(ui.visuals().warn_fg_color),
                        _ => text,
                    });
                    return;
                };
                let object = match line.object.as_str() {
                    "" => String::new(),
                    object => format!(" ({object})"),
                };
                let (name, caller) = (line.text.as_str(), format!("  {}", line.caller));
                let text = parts(ui, &[(name, false), (&object, false), (&caller, true)]);
                let reader = reader(ui, text);
                if reader.clicked() {
                    clicked = Some(line.text.clone());
                }
                reader.on_hover_ui(|ui| {
                    ui.set_max_width(ABOUT);
                    ui.strong(&line.text);
                    if !line.object.is_empty() {
                        ui.label(format!("For {}", line.object));
                    }
                    if !line.caller.is_empty() {
                        ui.label(format!("Called from {}", line.caller));
                    }
                    // What the readers data says of its instructions: what each does to
                    // the cursor, what its byte decides, and what else decides whether it
                    // reads.
                    for site in log.sites(number) {
                        let Some(write) = site.write else {
                            ui.label(site.place());
                            continue;
                        };
                        let does = match write.kind {
                            WriteKind::Read => format!("moves {}", write.advance.unwrap_or(1)),
                            WriteKind::Wrap => "wrap".into(),
                            WriteKind::Reset => "reset".into(),
                        };
                        ui.label(format!("{}, {does}: {}", site.place(), write.label));
                        if !write.depends.is_empty() {
                            let depends = write.depends.join(", ");
                            ui.weak(format!("Whether it reads depends on: {depends}"));
                        }
                    }
                });
            });
        });
    });
    clicked
}

/// Draws the totals of the selected lines: a line for each reader, the one with the most
/// bytes first. Returns the reader that was clicked.
fn sums(ui: &mut egui::Ui, totals: &Totals, top: Option<f32>) -> Option<String> {
    let columns = [
        ("Bytes", TOTAL_BYTES),
        ("Moved", TOTAL_MOVED),
        ("Updates", IN_UPDATES),
        ("In one update", IN_ONE_UPDATE),
        ("Read by", TOTAL_READER),
    ];
    let numbers = [BYTES, MOVEMENT, UPDATES, IN_ONE].map(number);
    let table = block(ui, &numbers, top).id_salt("totals");
    let table = table.header(HEADER, |header| titles(header, &columns));
    let mut clicked = None;
    table.body(|body| {
        body.rows(ROW, totals.readers.len(), |mut row| {
            let total: &Total = &totals.readers[row.index()];
            let cells = [
                total.bytes.to_string(),
                total.moved.to_string(),
                total.updates.to_string(),
                total.in_one_update(),
            ];
            for cell in cells {
                row.col(|ui| drop(ui.label(cell)));
            }
            row.col(|ui| {
                let text = parts(ui, &[(total.read_by.as_str(), false)]);
                let reader = reader(ui, text);
                if reader.clicked() {
                    clicked = Some(total.read_by.clone());
                }
                reader.on_hover_ui(|ui| {
                    ui.set_max_width(ABOUT);
                    ui.label(&total.read_by);
                    if !total.object.is_empty() {
                        ui.label(format!("For {}", total.object));
                    }
                });
            });
        });
    });
    clicked
}

#[cfg(test)]
mod tests {
    use belt_protocol::Request;

    use super::super::tests::Played;
    use super::*;
    use crate::link::tests::identity;
    use crate::shell::Kept;
    use crate::shell::tests::Rest;
    use crate::tables::tests::{button, context, key};

    /// The room of the panel in the first layout of a first window and of a high one,
    /// to the point: its tile without the tabs and the margins.
    const WIDE: egui::Vec2 = egui::vec2(464.0, 793.0);
    const HIGH: egui::Vec2 = egui::vec2(442.0, 585.0);

    /// A window of a size, whose one panel is the RNG panel, beside a game.
    struct Window {
        played: Played,
        kept: Kept,
        ctx: egui::Context,
        size: egui::Vec2,
        /// The row that another table of the window has selected, where a test has one.
        other: Option<u32>,
    }

    /// What a frame of that window shows: each text that is in view, and how much of
    /// the window's height the panel takes.
    struct Frame {
        texts: Vec<Text>,
        height: f32,
        /// Whether the other table got arrow keys.
        other: bool,
        /// The text that the frame puts on the clipboard.
        copied: Option<String>,
    }

    /// A text in view: where it is, whether it is cut short, and its color where it has
    /// one of its own.
    struct Text {
        text: String,
        at: egui::Rect,
        cut: bool,
        color: Option<egui::Color32>,
    }

    impl Frame {
        /// Where a text is.
        fn at(&self, text: &str) -> Option<egui::Pos2> {
            let found = self.texts.iter().find(|shown| shown.text == text);
            found.map(|shown| shown.at.center())
        }

        fn has(&self, text: &str) -> bool {
            self.at(text).is_some()
        }

        /// The texts that begin with a text.
        fn beginning(&self, start: &str) -> Vec<&str> {
            let texts = self.texts.iter().map(|shown| shown.text.as_str());
            texts.filter(|text| text.starts_with(start)).collect()
        }

        /// The numbers of the updates of the list's lines in view, from the top: the
        /// numbers of its first column, at the right of the card of a save state and
        /// above the titles of the detail or of the totals.
        fn updates(&self) -> Vec<u32> {
            let detail = self.at("Bytes").map_or(f32::INFINITY, |at| at.y);
            let first = |shown: &&Text| {
                (12.0..NUMBER).contains(&shown.at.left()) && shown.at.center().y < detail
            };
            let numbers = self.texts.iter().filter(first);
            let mut numbers = Vec::from_iter(numbers.filter_map(|shown| shown.text.parse().ok()));
            numbers.sort_unstable();
            numbers
        }

        /// The numbers that are cut short.
        fn cut(&self) -> Vec<&str> {
            let number = |text: &str| text.trim_start_matches('-').parse::<u64>().is_ok();
            let cut = self.texts.iter().filter(|shown| shown.cut);
            let cut = cut.map(|shown| shown.text.as_str());
            cut.filter(|text| number(text)).collect()
        }
    }

    impl Window {
        fn new(played: Played, size: egui::Vec2) -> Self {
            Self {
                played,
                kept: Kept::default(),
                ctx: context(),
                size,
                other: None,
            }
        }

        /// A frame of the window, with the events of its pointer.
        fn frame(&mut self, events: Vec<egui::Event>) -> Frame {
            let Played {
                model,
                tool,
                replay,
                memory,
                ..
            } = &mut self.played;
            let (mut rest, level, mut run) = (Rest::default(), Err(String::new()), Vec::new());
            let mut shared = rest.shared(model, memory, &level, &mut run, &mut self.kept);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                events,
                ..Default::default()
            };
            let (mut height, mut other) = (0.0, false);
            let output = self.ctx.run_ui(input, |ui| {
                // The other table is drawn first, where no pointer of a test is.
                let nowhere = egui::Rect::from_min_size(egui::pos2(0.0, 2000.0), egui::Vec2::ZERO);
                let scope = egui::UiBuilder::new().scope_id(egui::Id::unique("other"));
                let mut table = ui.new_child(scope.max_rect(nowhere));
                table.set_clip_rect(nowhere);
                other = tables::keys(&table, self.other).is_some();
                tool.ui(ui, &mut shared, replay);
                height = ui.min_rect().height();
            });
            let mut texts = Vec::new();
            for shape in &output.shapes {
                collect(&shape.shape, shape.clip_rect, &mut texts);
            }
            let commands = output.platform_output.commands.iter();
            let copied = commands.rev().find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            });
            output.drop_without_applying_deltas();
            Frame {
                texts,
                height,
                other,
                copied,
            }
        }

        /// The game runs updates, between two frames of the window: the second has what
        /// the first asked the frame's read for.
        fn play(&mut self, updates: u32) -> Frame {
            self.played.frame(updates);
            self.frame(Vec::new());
            self.played.frame(0);
            self.frame(Vec::new())
        }

        /// A frame in which the pointer moves to a place, and one in which its button
        /// goes down or up there.
        fn button(&mut self, pos: egui::Pos2, pressed: bool) -> Frame {
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            self.frame(vec![button(pos, pressed)])
        }

        /// A click on a text of the frame before.
        fn click(&mut self, frame: &Frame, text: &str) -> Frame {
            let pos = frame.at(text).unwrap_or_else(|| panic!("no text {text}"));
            self.button(pos, true);
            self.button(pos, false)
        }
    }

    /// The texts that a shape draws inside its clip.
    fn collect(shape: &egui::Shape, clip: egui::Rect, texts: &mut Vec<Text>) {
        match shape {
            egui::Shape::Vec(shapes) => {
                shapes.iter().for_each(|shape| collect(shape, clip, texts));
            }
            egui::Shape::Text(text) => {
                let at = egui::Rect::from_min_size(text.pos, text.galley.size());
                let color = text.galley.job.sections.first();
                let color = color.map(|section| section.format.color);
                if clip.contains(at.center()) {
                    texts.push(Text {
                        text: text.galley.text().to_owned(),
                        at,
                        cut: text.galley.elided,
                        color: color.filter(|color| *color != egui::Color32::PLACEHOLDER),
                    });
                }
            }
            _ => {}
        }
    }

    /// The wheel over the list, by so many lines: up with a positive number.
    fn wheel(lines: f32) -> Vec<egui::Event> {
        wheel_at(egui::pos2(200.0, 300.0), lines)
    }

    /// The wheel with the pointer at a place.
    fn wheel_at(pos: egui::Pos2, lines: f32) -> Vec<egui::Event> {
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, lines),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        };
        vec![egui::Event::PointerMoved(pos), wheel]
    }

    #[test]
    fn the_panel_without_rows_and_with_many() {
        // A window whose game is held before the first update of a level: the list has
        // the line of the place alone, at its top, and the detail no line.
        let mut window = Window::new(Played::new(), WIDE);
        let frame = window.play(0);
        let titles = [
            "Log random reads",
            "Logging",
            "Copy",
            "Update",
            "Delta",
            "Position",
            "Read by",
            "At",
            "Bytes",
            "Values",
            "Reader",
            "next",
        ];
        for title in titles {
            assert!(frame.has(title), "{title}");
        }
        assert_eq!(frame.beginning("Update "), Vec::<&str>::new());
        // The titles `Moved` of the list and of the detail.
        assert_eq!(frame.beginning("Moved").len(), 2);
        let top = frame.at("next").unwrap().y - frame.at("Update").unwrap().y;
        assert!(
            (top - (HEADER + 3.0 + ROW) / 2.0 - 1.0).abs() < 3.0,
            "{top}"
        );
        // Each update that the game plays adds a line above it.
        let frame = window.play(2);
        let (first, next) = (frame.at("1").unwrap().y, frame.at("next").unwrap().y);
        assert!(frame.has("2") && (next - first - 2.0 * (ROW + 3.0)).abs() < 1.0);

        // The game plays 500 updates of three bytes each. The list is longer than its
        // area: its last lines are the last rows and the line of the place, which has
        // the position of the random cursor and nothing else.
        let frame = window.play(498);
        for number in 479..=500 {
            assert!(frame.has(&number.to_string()), "{number}");
        }
        assert!(!frame.has("478") && frame.has("next") && frame.has("1503"));
        assert!(frame.has("sound effect 44 pitch variation x3"));
        let next = frame
            .texts
            .iter()
            .find(|shown| shown.text == "next")
            .unwrap();
        let beside = |shown: &&Text| shown.at.y_range().contains(next.at.center().y);
        let beside = frame
            .texts
            .iter()
            .filter(beside)
            .map(|shown| shown.text.as_str());
        let beside = Vec::from_iter(beside.filter(|text| !text.is_empty()));
        assert_eq!(beside, ["next", "1503"]);
        // With no line selected the detail is that of the update that the game played
        // last: a run of three bytes at the position 1500.
        assert!(frame.has("Update 500: position 1500, moved 3"));
        let reader =
            "sound effect pitch variation (sound effect 44)  CreatureBehaviour::Zurg3+0x51";
        let run = ["1500", "3", "0 0 0 ", reader].map(|text| frame.has(text));
        assert_eq!(run, [true; 4]);
        // The frame that gets new rows has them in view, with the line of the place at
        // the list's bottom edge, and the list stays there in the frames behind it.
        let bottom = next.at.center().y;
        window.played.frame(30);
        for _ in 0..40 {
            let frame = window.frame(Vec::new());
            assert!(frame.has("530") && !frame.has("508"));
            assert_eq!(frame.at("next").map(|at| at.y), Some(bottom));
        }

        // Recording goes off: the game is on no recording. The list has its lines
        // without the line of the place, and the detail is that of its last update.
        window.played.replay.turn_off();
        let frame = window.play(0);
        assert!(frame.has("530") && !frame.has("next"));
        assert!(frame.has("Update 530: position 1590, moved 3"));

        // A window without a game's level and without a recording has the titles alone.
        let mut played = Played::new();
        played.replay = Replay::default();
        let mut window = Window::new(played, HIGH);
        let frame = window.frame(Vec::new());
        assert!(frame.has("Read by") && frame.has("Reader") && !frame.has("next"));
        // And one whose build lacks a name of the tool says which.
        window.played.tool.game = None;
        window.played.tool.disabled = Some("no symbol g_randDatBufferPtr".into());
        let frame = window.frame(Vec::new());
        assert!(frame.has("Disabled: no symbol g_randDatBufferPtr"));
        assert_eq!(frame.texts.len(), 1);
    }

    #[test]
    fn the_list_stays_where_it_is_scrolled_and_goes_with_its_end_again() {
        let mut window = Window::new(Played::new(), WIDE);
        let frame = window.play(500);
        assert!(frame.has("500") && frame.has("next") && !window.played.tool.view.away);
        // A turn of the wheel, and the frames in which the list comes to rest.
        let turn = |window: &mut Window, events| {
            window.frame(events);
            let frames = (0..30).map(|_| window.frame(Vec::new()));
            frames.last().unwrap()
        };
        // The wheel takes the list up by some lines: it stays there while the game
        // plays on, and has no line of the place.
        let frame = turn(&mut window, wheel(4.0));
        assert!(window.played.tool.view.away && !frame.has("next"));
        let stays = frame.updates();
        assert!(stays.len() == 23 && stays[22] < 500, "{stays:?}");
        for _ in 0..5 {
            let frame = window.play(10);
            assert_eq!(frame.updates(), stays);
        }
        // The end is two pages ahead by then. A turn of the wheel over the detail leaves
        // the list there. One over the list, down by a line, brings a line of the page
        // that the list left into view: it goes with its end and the lines that come
        // again.
        let frame = turn(&mut window, wheel_at(frame.at("Bytes").unwrap(), -1.0));
        assert!(window.played.tool.view.away && frame.updates() == stays);
        let frame = turn(&mut window, wheel(-1.0));
        assert!(!window.played.tool.view.away);
        assert!(frame.has("550") && frame.has("next"));
        let frame = window.play(10);
        assert!(frame.has("560") && frame.has("next") && !frame.has("538"));
        // From three pages up, a turn down that ends above that page leaves the list
        // where the wheel puts it, and one that reaches the page takes it to its end.
        let above = turn(&mut window, wheel(40.0)).updates();
        window.play(50);
        let frame = turn(&mut window, wheel(-10.0));
        let lower = frame.updates();
        assert!(window.played.tool.view.away && !frame.has("next"));
        assert!(
            above[0] < lower[0] && lower[22] < 560,
            "{above:?} {lower:?}"
        );
        let frame = turn(&mut window, wheel(-20.0));
        assert!(!window.played.tool.view.away);
        assert!(frame.has("610") && frame.has("next"));

        // The game goes back while the list is scrolled away from its end: the lines
        // from the place on leave, and the list has its end in view.
        window.played.save(1);
        window.play(100);
        turn(&mut window, wheel(40.0));
        assert!(window.played.tool.view.away);
        window.played.memory.send(Request::Restore { slot: 1 });
        let frame = window.play(0);
        assert_eq!(window.played.replay.place(), Some(610));
        assert!(frame.has("next") && frame.updates().last() == Some(&610));
        let frame = window.play(0);
        assert!(!window.played.tool.view.away && frame.has("next"));
    }

    #[test]
    fn the_list_stays_on_its_lines_when_the_oldest_leave() {
        // The wheel takes the list up by some lines, and the log comes to its cap: the
        // oldest lines leave. The list is on the lines that it was on, away from its end.
        let mut window = Window::new(Played::new(), WIDE);
        window.play(500);
        let turn = |window: &mut Window, lines| {
            window.frame(wheel(lines));
            let frames = (0..30).map(|_| window.frame(Vec::new()));
            frames.last().unwrap()
        };
        let stays = turn(&mut window, 4.0).updates();
        window.played.tool.log.cap(400);
        assert_eq!(window.played.tool.log.lines(), 350);
        let frame = window.frame(Vec::new());
        assert!(window.played.tool.view.away && !frame.has("next"));
        assert_eq!(frame.updates(), stays);
        // The page that it left is where it was among the lines: the wheel takes the
        // list back from there.
        let frame = turn(&mut window, -1.0);
        assert!(!window.played.tool.view.away && frame.has("next"));
        // A list that goes with its end does so when the oldest lines leave.
        window.played.tool.log.cap(300);
        let frame = window.frame(Vec::new());
        assert!(!window.played.tool.view.away && frame.has("next"));
        assert_eq!(frame.updates().last(), Some(&500));
    }

    #[test]
    fn the_list_of_a_million_updates() {
        // 798,915 lines are 16,777,215 points high, and a float has every whole number
        // up to 16,777,216: a list of fewer lines is placed exactly. The list goes with
        // its end while the game plays nearly a million updates, also when the oldest
        // lines leave, and has the newest that the log keeps.
        let mut window = Window::new(Played::new(), HIGH);
        for _ in 0..10 {
            window.played.frame(99_990);
            let frame = window.frame(Vec::new());
            assert!(!window.played.tool.view.away && frame.has("next"));
        }
        // The numbers of the updates in view, from the top: those of six and seven
        // digits begin further left than `Frame::updates` looks.
        let updates = |frame: &Frame| {
            let detail = frame.at("Bytes").map_or(f32::INFINITY, |at| at.y);
            let first = |shown: &&Text| shown.at.left() < NUMBER && shown.at.top() < detail;
            let numbers = frame.texts.iter().filter(first);
            let numbers = numbers.filter_map(|shown| shown.text.parse::<usize>().ok());
            let mut numbers = Vec::from_iter(numbers);
            numbers.sort_unstable();
            numbers
        };
        let frame = window.frame(Vec::new());
        let log = &window.played.tool.log;
        let oldest = log.line(log.entry_of(0)).update().parse::<usize>();
        assert!(log.lines() < 798_915);
        assert_eq!(oldest.map(|oldest| oldest + log.lines() - 1), Ok(999_900));
        assert_eq!(updates(&frame).last(), Some(&999_900));
        // The numbers of six digits have the room that those of a short list have. With
        // a million rows in the recording that column is wider by a digit, and no number
        // of seven digits is cut short.
        let deltas = |frame: &Frame| {
            let title = frame.texts.iter().find(|shown| shown.text == "Delta");
            title.map(|shown| shown.at.left()).unwrap()
        };
        let six = NUMBER + window.ctx.global_style().spacing.item_spacing.x;
        assert_eq!(deltas(&frame), six);
        window.played.frame(176);
        let frame = window.frame(Vec::new());
        assert!(!window.played.tool.view.away && frame.has("next"));
        assert_eq!(updates(&frame).last(), Some(&1_000_076));
        assert!(frame.cut().is_empty() && (7.0..8.0).contains(&(deltas(&frame) - six)));
    }

    #[test]
    fn the_list_holds_still_under_a_press() {
        // The game plays on while the pointer presses a line and lets it go: the list
        // holds still, the press selects the one line that it was made on, and the list
        // goes with its end again.
        let mut window = Window::new(Played::new(), WIDE);
        let frame = window.play(500);
        let pos = frame.at("495").unwrap();
        window.frame(vec![egui::Event::PointerMoved(pos)]);
        window.played.frame(2);
        let pressed = window.frame(vec![button(pos, true)]);
        assert_eq!(selected(&window), Some((494, 494)));
        assert_eq!(pressed.at("495"), Some(pos));
        for _ in 0..3 {
            window.played.frame(2);
            let held = window.frame(Vec::new());
            assert_eq!(held.at("495"), Some(pos));
        }
        assert_eq!(selected(&window), Some((494, 494)));
        window.played.frame(2);
        window.frame(vec![button(pos, false)]);
        let frame = window.frame(Vec::new());
        assert_eq!(selected(&window), Some((494, 494)));
        assert!(frame.has("next") && frame.updates().last() == Some(&510));
        assert!(frame.has("Update 495: position 1485, moved 3"));
        // A press elsewhere in the window holds the list for its frame alone.
        window.played.frame(2);
        window.button(egui::pos2(300.0, 10.0), true);
        window.played.frame(2);
        let frame = window.frame(Vec::new());
        assert!(frame.has("next") && frame.updates().last() == Some(&514));
    }

    #[test]
    fn a_line_with_a_mark_has_the_color_of_a_warning() {
        // A frame of the window comes inside the third update of the game: the log has
        // the reads of that update, and its end with the events of the next frame.
        let mut window = Window::new(Played::new(), WIDE);
        window.played.inside = true;
        window.played.frame(3);
        let frame = window.frame(Vec::new());
        assert!(frame.has("Update 3: position 9, moved 3"));
        assert_eq!(frame.beginning("incomplete"), Vec::<&str>::new());
        // The line of the place has the position behind the last of those reads, which
        // the frame's read is too old for: this frame is the first to ask it for the
        // random cursor.
        assert!(frame.has("next") && frame.has("12"));
        let warn = window.ctx.global_style().visuals.warn_fg_color;
        let warns = |frame: &Frame| {
            let number = |shown: &&Text| shown.text == "3" && shown.at.left() < NUMBER;
            let number = frame.texts.iter().find(number);
            number.and_then(|shown| shown.color) == Some(warn)
        };
        assert!(!warns(&frame));
        // A window that has lost its game there has no end of the update: the line
        // above the detail and the detail say so, and the number of the line warns.
        let Played { model, tool, .. } = &mut window.played;
        tool.connect(model, &identity());
        let frame = window.frame(Vec::new());
        assert!(frame.has("Update 3: position 9, moved 3, incomplete"));
        let lacks = "incomplete: the log has no end of the update";
        assert_eq!(frame.beginning("incomplete"), [lacks]);
        assert!(warns(&frame));
    }

    #[test]
    fn the_panel_fills_its_area_of_a_first_layout() {
        for (size, rows) in [(WIDE, 23), (HIGH, 13)] {
            let mut window = Window::new(Played::new(), size);
            let frame = window.play(600);
            // The list has the rows that fit whole above the nine lines of the detail,
            // and the panel ends less than a row above the end of its area.
            let spare = size.y - frame.height;
            assert!((0.0..ROW + 3.0).contains(&spare), "{size}: {spare}");
            // Its last line is that of the place, below the last rows.
            let listed = (501..=600).filter(|number| frame.has(&number.to_string()));
            assert_eq!(listed.count(), rows - 1, "{size}");
            assert!(frame.has("600") && frame.has("next"));
        }
    }

    #[test]
    fn what_the_pointer_does_in_the_panel() {
        let (mut view, mut filter) = (View::default(), String::new());
        let update = |row: u32| Some((row, true));
        // A frame in which the pointer is on a line, with a press there.
        let mut frame = |view: &mut View, line: Option<Key>, press: Option<Key>| {
            let pointed = Pointed {
                line,
                press,
                reader: None,
            };
            view.act(pointed, &mut filter);
            view.selected.map(|(from, to)| (from.0, to.0))
        };
        // A press counts in its line when the pointer is on another one at the end of
        // the same frame, which the drag has then reached. The line of the place is none
        // to select: it leaves the drag where it was.
        assert_eq!(frame(&mut view, update(7), update(5)), Some((5, 7)));
        assert_eq!(frame(&mut view, None, None), Some((5, 7)));
        // When the pointer is let go, it selects no more.
        view.drag = false;
        assert_eq!(frame(&mut view, update(1), None), Some((5, 7)));
        // A press counts in its line when the pointer is on none at the end of its frame.
        assert_eq!(frame(&mut view, None, update(2)), Some((2, 2)));
        // A press on the one selected line takes the selection away, and a drag from
        // there selects nothing.
        view.drag = false;
        assert_eq!(frame(&mut view, update(2), update(2)), None);
        assert_eq!(frame(&mut view, update(4), None), None);
    }

    /// The rows of the selected lines.
    fn selected(window: &Window) -> Option<(u32, u32)> {
        let selected = window.played.tool.view.selected;
        selected.map(|(from, to)| (from.0.min(to.0), from.0.max(to.0)))
    }

    #[test]
    fn the_pointer_in_the_drawn_panel() {
        let mut window = Window::new(Played::new(), WIDE);
        let frame = window.play(500);
        // A click on a line selects it: the detail is that of its update, and the list
        // goes on with its end.
        let frame = window.click(&frame, "490");
        assert_eq!(selected(&window), Some((489, 489)));
        assert!(frame.has("Update 490: position 1470, moved 3"));
        let frame = window.play(40);
        assert!(frame.has("540") && frame.has("next") && !frame.has("490"));
        assert!(frame.has("Update 490: position 1470, moved 3"));
        // A press and a drag select a run of lines, whose totals the detail then has.
        let (from, to) = (frame.at("532").unwrap(), frame.at("536").unwrap());
        window.button(from, true);
        window.frame(vec![egui::Event::PointerMoved(to)]);
        let frame = window.button(to, false);
        assert_eq!(selected(&window), Some((531, 535)));
        let totals = "Totals of updates 532 to 536: position 1596 to 1611, 15 bytes read, 0 wraps";
        assert!(frame.has(totals), "{:?}", frame.beginning("Totals"));
        assert!(frame.has("In one update") && frame.has("15") && frame.has("5"));
        // A click on the reader of the totals puts it into the filter field.
        let reader = "sound effect 44 pitch variation";
        window.click(&frame, reader);
        assert_eq!(window.kept.rng.filter, reader);
        // A click on a selected line selects that line alone, and a second one takes
        // the selection away: the detail is that of the last line again.
        window.kept.rng.filter.clear();
        let frame = window.frame(Vec::new());
        let frame = window.click(&frame, "534");
        assert_eq!(selected(&window), Some((533, 533)));
        let frame = window.click(&frame, "534");
        assert_eq!(selected(&window), None);
        assert!(frame.has("Update 540: position 1620, moved 3"));
        // The game goes back before a selected line: the detail is that of the update
        // played last, until the game has played the row of the selection again.
        window.played.save(1);
        let frame = window.play(4);
        window.click(&frame, "543");
        assert_eq!(selected(&window), Some((542, 542)));
        window.played.memory.send(Request::Restore { slot: 1 });
        let frame = window.play(0);
        assert!(frame.has("Update 540: position 1620, moved 3") && !frame.has("541"));
        let frame = window.play(3);
        assert!(frame.has("Update 543: position 1629, moved 3"));
        // A selection ends when the recording no longer has its rows.
        assert_eq!(selected(&window), Some((542, 542)));
        window.played.memory.send(Request::Restore { slot: 1 });
        window.play(0);
        let frame = window.play(1);
        assert_eq!(selected(&window), None);
        assert!(frame.has("Update 541: position 1623, moved 3"));
    }

    #[test]
    fn a_pause_and_a_filter_in_the_drawn_panel() {
        // Four updates, which leave the random cursor at 15, and two reads of the game's
        // pause menu at the position 100.
        let mut window = Window::new(Played::new(), WIDE);
        window.play(4);
        window.played.pause(100, 2);
        let frame = window.play(0);
        // The list has a line for those reads above the line of the place. The detail
        // has them below the update that the game played last, behind a line for the
        // way from 15 to 100, which no read went.
        let pause = [
            "sound effect 44 pitch variation x2",
            "85",
            "to 100",
            "written from outside the game's code",
            "next",
            "Update 4: position 12, moved 3",
        ];
        assert_eq!(pause.map(|text| frame.has(text)), [true; 6]);
        assert_eq!(frame.beginning("outside"), ["outside"; 2]);
        // The next update begins at 15 again: its detail has the way back.
        let frame = window.play(1);
        assert!(frame.has("Update 5: position 15, moved 3"));
        assert!(frame.has("-87") && frame.has("to 15") && !frame.has("to 100"));
        // A filter that names a reader of every line leaves the list as it is. One that
        // names no reader leaves the line of the place, and no read in the detail.
        window.kept.rng.filter = "sound".into();
        let frame = window.frame(Vec::new());
        let lines = ["1", "4", "outside", "5", "next"];
        assert_eq!(lines.map(|text| frame.has(text)), [true; 5]);
        window.kept.rng.filter = "no reader".into();
        let frame = window.frame(Vec::new());
        let left = lines.map(|text| frame.has(text));
        assert_eq!(left, [false, false, false, false, true]);
        assert!(frame.has("Update 5: position 15, moved 0"));
        assert!(frame.beginning("sound effect").is_empty());
    }

    #[test]
    fn a_click_on_copy_puts_the_text_on_the_clipboard() {
        let mut window = Window::new(Played::new(), WIDE);
        let frame = window.play(4);
        // The numbers of the updates of a text of `Copy`, behind the two lines that name
        // the columns.
        let updates = |frame: &Frame| {
            let text = frame.copied.as_deref().unwrap_or_default();
            let lines = Vec::from_iter(text.lines());
            assert!(lines[0].starts_with("Update\t") && lines[1].starts_with("\tAt\t"));
            let rows = lines[2..].iter().filter(|line| !line.starts_with('\t'));
            let update = |line: &&str| line.split('\t').next().unwrap_or_default().to_owned();
            Vec::from_iter(rows.map(update))
        };
        // Without a selection the text has every line of the list.
        assert_eq!(frame.copied, None);
        let frame = window.click(&frame, "Copy");
        assert_eq!(updates(&frame), ["1", "2", "3", "4", "next"]);
        let text = frame.copied.as_deref().unwrap_or_default();
        // The line of the third update, and below it the line of its detail.
        let third = "3\t1\t9\t3\t\tsound effect 44 pitch variation x3";
        assert_eq!(text.lines().nth(6), Some(third));
        let detail = text.lines().nth(7).unwrap_or_default();
        assert!(detail.starts_with("\t9\t3\t3\t"), "{detail}");
        assert_eq!(text.lines().last(), Some("next\t\t15\t\t\t"));
        // With one it has the selected lines.
        window.played.tool.view.selected = Some(((1, true), (2, true)));
        let frame = window.frame(Vec::new());
        assert_eq!(frame.copied, None);
        let frame = window.click(&frame, "Copy");
        assert_eq!(updates(&frame), ["2", "3"]);
        // It takes 10,000 lines at the most, and the line of the place behind the last
        // line alone.
        window.played.tool.view.selected = None;
        let frame = window.play(COPIED as u32);
        let frame = window.click(&frame, "Copy");
        let updates = updates(&frame);
        assert_eq!((updates.len(), &*updates[COPIED - 1]), (COPIED, "10000"));
        // What the pointer shows on the button says so, and nothing of it where the
        // text has every line.
        window.frame(vec![egui::Event::PointerMoved(egui::pos2(200.0, 300.0))]);
        window.frame(vec![egui::Event::PointerMoved(frame.at("Copy").unwrap())]);
        let frame = (0..60).map(|_| window.frame(Vec::new())).last().unwrap();
        let cut = ["It takes the first 10000 of 10004 lines"];
        assert!(frame.has(COPY) && frame.beginning("It takes") == cut);
        window.played.tool.view.selected = Some(((1, true), (2, true)));
        let frame = window.frame(Vec::new());
        assert!(frame.has(COPY) && frame.beginning("It takes").is_empty());
    }

    #[test]
    fn the_pointer_on_a_number_has_a_text_for_each_mark_of_its_line() {
        let line = |what, marks| Line {
            what,
            delta: None,
            position: None,
            moved: 0,
            wraps: 0,
            read_by: String::new(),
            marks,
        };
        // A row with every mark: its texts are in the order of the marks.
        let marks = Marks {
            out_of_step: true,
            unaccounted: true,
            incomplete: true,
        };
        let row = line(What::Row(4), marks);
        let texts = about(Some(&row), true);
        assert_eq!(texts, [OUT_OF_STEP, UNACCOUNTED, INCOMPLETE]);
        // A line that is no row says what it is.
        let others = [
            (Some(What::Load), true, LOAD),
            (Some(What::Outside), true, OUTSIDE),
            (Some(What::Outside), false, SINCE),
            (None, false, NEXT),
        ];
        for (what, rows, text) in others {
            let line = what.map(|what| line(what, Marks::default()));
            assert_eq!(about(line.as_ref(), rows), [text]);
        }
        // A row without a mark has no text.
        let plain = line(What::Row(4), Marks::default());
        assert!(about(Some(&plain), true).is_empty());
    }

    #[test]
    fn the_columns_of_numbers_have_room_for_their_numbers() {
        let mut window = Window::new(Played::new(), WIDE);
        window.play(4);
        // A long pause of the game: 11,325 reads from a position of seven digits on,
        // and an update behind it. The list has the line of the pause, and the detail
        // of the update the way back from it: no number of either is cut short.
        window.played.pause(2_000_000, 11_325);
        window.play(1);
        let frame = window.frame(Vec::new());
        for number in ["2000000", "11325", "2011325", "-2011310"] {
            assert!(frame.has(number), "{number}");
        }
        assert_eq!(frame.cut(), [""; 0]);
        // Each column of numbers is behind the one before it.
        let line = frame
            .texts
            .iter()
            .find(|shown| shown.text == "2000000")
            .unwrap();
        let moved = frame
            .texts
            .iter()
            .find(|shown| shown.text == "11325")
            .unwrap();
        assert!(line.at.right() < moved.at.left());
        // Nor is one of the totals of many lines.
        window.play(3400);
        window.played.tool.view.selected = Some(((5, true), (3404, true)));
        window.frame(Vec::new());
        let frame = window.frame(Vec::new());
        assert!(frame.has("10200") && frame.has("3400"));
        assert_eq!(frame.cut(), [""; 0]);
    }

    #[test]
    fn the_detail_has_room_for_where_a_line_left_the_cursor() {
        // The lines of a detail that are no reads, at the largest position: a write from
        // outside the game's code, a wrap and a reset. Below them a read of more values
        // than their column shows.
        let line = |kind, position: u32, to: u32, text: &str| Detail {
            kind,
            position: Some(position),
            to: Some(to),
            text: text.into(),
            ..Detail::default()
        };
        let far = u32::MAX;
        let value = Value {
            byte: 200,
            skipped: false,
        };
        let read = Detail {
            bytes: 32,
            values: vec![value; 32],
            ..line(Kind::Write(Move::Read), 0, 32, "read")
        };
        let lines = [
            line(Kind::Written, 15, far, "written"),
            line(Kind::Write(Move::Wrap), far, far - 1500, "wrapped"),
            line(Kind::Write(Move::Reset), far - 1500, 0, "reset to"),
            read.clone(),
        ];
        // The second frame of a detail, which has the widths that the first one found.
        let (ctx, log) = (context(), Log::default());
        let draw = |lines: &[Detail]| {
            let frame = || {
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, HIGH);
                let input = egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                let output = ctx.run_ui(input, |ui| drop(detail(ui, &log, lines, None)));
                let mut texts = Vec::new();
                for shape in &output.shapes {
                    collect(&shape.shape, shape.clip_rect, &mut texts);
                }
                output.drop_without_applying_deltas();
                texts
            };
            frame();
            frame()
        };
        let found = |texts: &[Text], text: &str| {
            let shown = texts.iter().find(|shown| shown.text.starts_with(text));
            shown.map(|shown| (shown.at, shown.cut)).unwrap()
        };
        // Each line says in full where it left the cursor, and the readers begin behind
        // the longest of these texts, one below the other.
        let texts = draw(&lines);
        let left = ["to 4294967295", "-1500, to 4294965795", "to 0"];
        let left = left.map(|text| found(&texts, text));
        assert_eq!(left.map(|(_, cut)| cut), [false; 3]);
        let readers = ["written", "wrapped", "reset to", "read"];
        let readers = readers.map(|text| found(&texts, text).0.left());
        assert!(left[1].0.right() < readers[0] && readers == [readers[0]; 4]);
        // The values of the read are cut at the least width of their column there. With
        // reads alone the column has that width.
        let (values, cut) = found(&texts, "200 ");
        assert!(cut && values.width() <= VALUES);
        let texts = draw(&[read]);
        let (values, reader) = (found(&texts, "200 "), found(&texts, "read").0);
        let room = reader.left() - values.0.left() - ctx.global_style().spacing.item_spacing.x;
        assert!(values.1 && (room - VALUES).abs() < 0.01);
    }

    #[test]
    fn the_card_of_a_save_state_at_its_row() {
        let mut window = Window::new(Played::new(), WIDE);
        window.play(4);
        window.played.save(1);
        window.play(2);
        // The save state is restored: the game is before the fifth update again, whose
        // line and the one behind it have left. The card of the save state is at the
        // line of the place.
        window.played.memory.send(Request::Restore { slot: 1 });
        let frame = window.play(0);
        assert_eq!(frame.updates(), [1, 2, 3, 4]);
        let card = |frame: &Frame| {
            let card = |shown: &&Text| shown.text == "1" && shown.at.left() < 10.0;
            frame
                .texts
                .iter()
                .find(card)
                .map(|shown| shown.at.center().y)
        };
        assert_eq!(card(&frame), frame.at("next").map(|at| at.y));
        // The frame in which the pointer has come to rest on a number: it shows the texts
        // of that number.
        let pointed = |window: &mut Window, frame: &Frame, number: &str| {
            window.frame(vec![egui::Event::PointerMoved(frame.at(number).unwrap())]);
            (0..60).map(|_| window.frame(Vec::new())).last().unwrap()
        };
        // On the line of the place it shows what the card is of, above what the line is.
        let state = "Save state 1 has the game as it was before this update";
        let shown = pointed(&mut window, &frame, "next");
        let at = |text: &str| shown.at(text).unwrap().y;
        assert!(at(state) < at(NEXT));
        // The game plays on: the card is at the line of the fifth update, and the pointer
        // on that number shows what the card is of.
        let frame = window.play(2);
        let fifth = frame.at("5").map(|at| at.y);
        assert!(card(&frame).is_some() && card(&frame) == fifth);
        assert!(pointed(&mut window, &frame, "5").has(state));
    }

    #[test]
    fn the_arrow_keys_and_a_drag_beyond_the_lines() {
        let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
        let (up, down) = (egui::Key::ArrowUp, egui::Key::ArrowDown);
        let selected = |window: &Window| window.played.tool.view.selected;
        let one = |row: u32, update: bool| Some(((row, update), (row, update)));
        // Four updates, two reads of the game's pause menu, and two updates behind them.
        let mut window = Window::new(Played::new(), WIDE);
        window.play(4);
        window.played.pause(100, 2);
        let frame = window.play(2);
        // A click on a line selects it, and the keys the line after it and the line
        // before it, the line of the pause among them. With Shift they select a run of
        // lines from the selected one on.
        window.click(&frame, "4");
        window.frame(vec![key(down, none)]);
        assert_eq!(selected(&window), one(4, false));
        window.frame(vec![key(down, none)]);
        assert_eq!(selected(&window), one(4, true));
        window.frame(vec![key(up, shift), key(up, shift)]);
        assert_eq!(selected(&window), Some(((4, true), (3, true))));
        // The last update is the last line that they select: the line of the place is
        // none to select.
        window.frame(vec![key(down, none); 5]);
        assert_eq!(selected(&window), one(5, true));

        // The game plays on, and the list goes with its end. A key brings its line into
        // view, which takes the list off its end as a scroll does: it stays there while
        // the game plays.
        window.play(500);
        window.frame(vec![key(up, none)]);
        assert_eq!(selected(&window), one(4, true));
        let frame = window.frame(Vec::new());
        let stays = frame.updates();
        assert!(window.played.tool.view.away && stays[0] == 5, "{stays:?}");
        assert_eq!(window.play(10).updates(), stays);
        // A key whose line is in view scrolls nothing.
        let frame = window.frame(vec![key(down, none), key(down, none)]);
        assert_eq!((selected(&window), frame.updates()), (one(6, true), stays));
        // Down at the last update brings the end of the list into view, and the list
        // goes with it again.
        window.frame(vec![key(down, none); 600]);
        assert_eq!(selected(&window), one(515, true));
        window.frame(Vec::new());
        let frame = window.play(3);
        assert!(!window.played.tool.view.away);
        assert!(frame.has("next") && frame.updates().last() == Some(&519));
        // A key that scrolls the list down to the page that it left leaves it there: the
        // wheel alone takes it back from that page.
        window.click(&frame, "500");
        window.frame(vec![key(up, none); 6]);
        window.frame(vec![key(down, none); 23]);
        let frame = window.frame(Vec::new());
        assert_eq!(selected(&window), one(516, true));
        assert!(window.played.tool.view.away && frame.updates().last() == Some(&517));
        window.frame(vec![key(down, none); 2]);
        let frame = window.play(0);
        assert!(!window.played.tool.view.away && frame.has("next"));

        // A drag that selects lines scrolls the list while it holds the pointer above
        // the lines, on the line of the titles: the selection reaches the first line in
        // view, and the list is away from its end.
        let (from, above) = (frame.at("510").unwrap(), frame.at("Update").unwrap());
        let below = frame.at("Bytes").unwrap();
        window.button(from, true);
        window.frame(vec![egui::Event::PointerMoved(above)]);
        (0..30).for_each(|_| drop(window.frame(Vec::new())));
        let reached = selected(&window).unwrap().1;
        // The next frame has the line that the drag reached at its top, whole or in part.
        let first = window.frame(Vec::new()).updates()[0];
        assert!(window.played.tool.view.away && first < 490, "{first}");
        assert!(
            [first - 1, first].contains(&(reached.0 + 1)),
            "{reached:?} {first}"
        );
        // Held below the lines it scrolls them to the end of the list, which the list
        // goes with again when the pointer lets go.
        window.frame(vec![egui::Event::PointerMoved(below)]);
        (0..60).for_each(|_| drop(window.frame(Vec::new())));
        assert_eq!(selected(&window), Some(((509, true), (518, true))));
        window.button(below, false);
        let frame = window.play(2);
        assert!(!window.played.tool.view.away);
        assert!(frame.has("next") && frame.updates().last() == Some(&521));
    }

    #[test]
    fn the_keys_stay_with_another_table_when_the_selected_lines_come_back() {
        let down = || vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)];
        // Ten updates with a save state behind the fourth, and a click on the line of
        // the eighth. Then another table of the window is used: its selection changes,
        // and the arrow keys are its own.
        let mut window = Window::new(Played::new(), WIDE);
        window.play(4);
        window.played.save(1);
        let frame = window.play(6);
        window.click(&frame, "8");
        window.other = Some(1);
        window.frame(Vec::new());
        assert!(window.frame(down()).other);
        // The save state is restored, which takes the selected line out of the list, and
        // the game plays its rows again: the line is back, and the keys stay where
        // they are.
        window.played.memory.send(Request::Restore { slot: 1 });
        window.play(0);
        assert!(window.frame(down()).other);
        window.play(6);
        assert!(window.frame(down()).other);
        assert_eq!(selected(&window), Some((7, 7)));
    }

    #[test]
    fn the_scroll_bar_of_the_list_selects_nothing() {
        let mut window = Window::new(Played::new(), WIDE);
        let frame = window.play(500);
        // A click at the right end of a line selects it, and a second one takes the
        // selection away.
        let row = frame.at("490").unwrap();
        let (end, bar) = (
            egui::pos2(WIDE.x - 13.0, row.y),
            egui::pos2(WIDE.x - 3.0, row.y),
        );
        window.button(end, true);
        window.button(end, false);
        assert_eq!(selected(&window), Some((489, 489)));
        window.button(end, true);
        window.button(end, false);
        assert_eq!(selected(&window), None);
        // The bar that scrolls the list lies over the last points of its lines. A press
        // on it and a drag scroll the list, and select no line: the detail stays that of
        // the update that the game played last.
        window.button(bar, true);
        let up = egui::pos2(bar.x, bar.y - 100.0);
        window.frame(vec![egui::Event::PointerMoved(up)]);
        let frame = window.button(up, false);
        assert_eq!(selected(&window), None);
        assert!(!frame.has("490") && !frame.has("next"));
        assert!(frame.has("Update 500: position 1500, moved 3"));
        // So does a click on the bar where its handle is not.
        window.button(bar, true);
        let frame = window.button(bar, false);
        assert_eq!(selected(&window), None);
        assert!(frame.has("Update 500: position 1500, moved 3"));
        // The list stays where the bar has put it while the game plays, and goes with
        // its end again once the handle is at the lower end of the bar.
        let stays = frame.updates();
        let frame = window.play(20);
        assert!(window.played.tool.view.away && frame.updates() == stays);
        let down = egui::pos2(up.x, up.y + 400.0);
        window.button(up, true);
        window.frame(vec![egui::Event::PointerMoved(down)]);
        window.button(down, false);
        let frame = window.play(10);
        assert!(!window.played.tool.view.away && frame.updates().last() == Some(&530));

        // The bar is there while the list has more lines than fit, at the right end of
        // the lines, which it lies over.
        let scroll = egui::style::ScrollStyle::default();
        let inner = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(464.0, 483.0));
        let on = |x: f32, height: f32| on_bar(&scroll, inner, height, egui::pos2(x, 100.0));
        assert_eq!(
            [on(453.0, 600.0), on(454.0, 600.0), on(464.0, 600.0)],
            [false, true, true]
        );
        assert_eq!([on(460.0, 483.0), on(460.0, 400.0)], [false, false]);
        // A bar with room of its own lies behind the lines.
        let scroll = egui::style::ScrollStyle::solid();
        assert!(!on_bar(&scroll, inner, 600.0, egui::pos2(464.0, 100.0)));
        assert!(on_bar(&scroll, inner, 600.0, egui::pos2(468.0, 100.0)));
    }
}
