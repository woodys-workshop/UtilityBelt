//! What the tables of the window share: the arrow keys up and down, which select the row
//! before and after the selected one, the scroll of a table while a drag holds the pointer
//! above or below its rows, and the cell that a press is on. The tables with a row for each
//! update of a recording share the cell of the update's number.

use std::hash::Hash;
use std::mem;

use eframe::egui;

/// How fast a drag scrolls a table, in points a second: with the pointer at the edge of the
/// rows, and how much faster for each point that it is beyond the edge, up to a distance.
const SLOWEST: f32 = 100.0;
const FASTER: f32 = 40.0;
const FARTHEST: f32 = 100.0;
/// The width of the column with the numbers of the updates.
pub const NUMBER: f32 = 46.0;
/// The color behind the number of the row at the place.
pub const PLACE: egui::Color32 = egui::Color32::from_rgb(0, 110, 40);
/// The size of the number of a save state, on its card at the left of the number of its row.
const SLOT: f32 = 10.0;
/// What a word in the place of a number, as `next`, keeps from the right edge of its field:
/// the room that the last digit of a number has there.
const WORD_MARGIN: f32 = 1.0;
/// The width of what the pointer shows on a row: it then has room beside the pointer, in
/// the 442 pixels of the panel.
pub const ABOUT: f32 = 400.0;

/// Tables leave the item spacing between cells, with no extra space at the outer edges.
/// Scroll offsets and drag hit tests use these same gaps.
pub fn style(style: &mut egui::Style) {
    style.spacing.item_spacing.y = 3.0;
    let gap = style.spacing.item_spacing;
    let table = &mut style.visuals.table;
    table.cell_margin = egui::Margin::ZERO;
    table.row_stroke = egui::Stroke::new(gap.y, egui::Color32::TRANSPARENT);
    table.header_stroke = table.row_stroke;
    table.column_stroke = egui::Stroke::new(gap.x, egui::Color32::TRANSPARENT);
}

/// What the window keeps of the arrow keys of its tables from frame to frame. It is a
/// plugin of egui, which hands it each frame before a panel draws.
#[derive(Default)]
struct Arrows {
    /// The table that has the keys, and the frame in which it last had a selected row.
    holder: Option<(egui::Id, u64)>,
    /// What each table had when it was last drawn.
    drawn: egui::IdMap<Drawn>,
    /// The frame in which another part of the window last took the keys.
    taken: Option<u64>,
    /// The presses of the frame's arrow keys, until the table with the keys takes them.
    presses: Vec<(bool, bool)>,
}

/// What a table had when it was last drawn: the hash of what it had selected, the frame
/// of the window, and whether it got arrow keys then, which moved its selection.
#[derive(Clone, Copy)]
struct Drawn {
    selected: u64,
    frame: u64,
    keys: bool,
}

impl egui::Plugin for Arrows {
    fn debug_name(&self) -> &'static str {
        "the arrow keys of the tables"
    }

    /// Takes the presses of the arrow keys out of the frame's events for the table that
    /// has the keys, before a panel draws: a text with a selection of its own moves that
    /// by the arrow keys which it finds. The keys stay where they are while no table had
    /// them in the frame before, and while they are another's: a widget has the keyboard,
    /// a menu is open, the pointer is held down, or a part of the window took them.
    fn on_begin_pass(&mut self, ui: &mut egui::Ui) {
        let (ctx, frame) = (ui.ctx(), ui.ctx().cumulative_frame_nr());
        self.presses.clear();
        let held = self.holder.is_some_and(|(_, last)| last + 1 >= frame);
        let taken = self.taken.is_some_and(|taken| taken + 1 >= frame);
        let down = ui.input(|input| input.pointer.any_down());
        let typing = ctx.egui_wants_keyboard_input() || egui::Popup::is_any_open(ctx);
        if held && !(taken || down || typing) {
            let other = |event: &egui::Event| match press(event) {
                Some(press) => {
                    self.presses.push(press);
                    false
                }
                None => true,
            };
            ui.input_mut(|input| input.events.retain(other));
        }
    }
}

/// The presses of the arrow keys that a table gets in a frame, in their order: whether a
/// press is of the down arrow, and whether Shift is held with it.
pub struct Keys(Vec<(bool, bool)>);

impl Keys {
    /// The selection that the keys make of one, which has the row where it began and the
    /// row that it reached, in a table of `rows` rows. A key takes the row that it reached
    /// to the one before or after it, and no further than the first and the last row. That
    /// row is then selected alone. With Shift the selection keeps the row where it began.
    pub fn moved(&self, selected: (usize, usize), rows: usize) -> (usize, usize) {
        let last = rows.saturating_sub(1);
        let selected = (selected.0.min(last), selected.1.min(last));
        self.0.iter().fold(selected, |(from, to), &(down, extend)| {
            let to = match down {
                true => (to + 1).min(last),
                false => to.saturating_sub(1),
            };
            (if extend { from } else { to }, to)
        })
    }
}

/// The arrow keys of the frame for the table of a panel, or nothing while they are not the
/// table's. `ui` is the `Ui` of the panel, and `selected` is what the table has selected, in
/// a form that stays the same while the selection does. A panel with two such tables gives
/// each a `Ui` with an ID of its own.
///
/// The keys are of the table that was used last: of the one in whose panel the pointer was
/// pressed last, or whose selection changed last, as that of the actors does at a click on
/// the map. That table needs a selected row and has to be in view: else the first table
/// that is drawn with a selected row takes its place. A table gets the keys from the frame
/// after the one in which they become its own. No table gets them while a widget has the
/// keyboard, as a text field does, while a menu is open, while the pointer is held down,
/// and while they are `taken`. An arrow key with Ctrl or Alt is no key of a table.
pub fn keys(ui: &egui::Ui, selected: Option<impl Hash>) -> Option<Keys> {
    let (table, frame) = (ui.scope_id().with("keys"), ui.ctx().cumulative_frame_nr());
    let press = Press::new(ui).at;
    let pressed = press.is_some_and(|at| ui.clip_rect().contains(at));
    let arrows = ui.ctx().plugin_or_default::<Arrows>();
    let mut arrows = arrows.lock();
    let now = Drawn {
        selected: egui::util::hash(&selected),
        frame,
        keys: false,
    };
    let before = arrows.drawn.insert(table, now);
    selected?;
    // The selection changed while the table was in view, and not by the table's own keys.
    let changed = |before: Drawn| {
        before.selected != now.selected && before.frame + 1 >= frame && !before.keys
    };
    let used = pressed || before.is_some_and(changed);
    // The presses of the frame are for the table that had the keys when it began.
    let had = arrows.holder.is_some_and(|(holder, _)| holder == table);
    if !(holds(&mut arrows.holder, table, frame, used) && had) || arrows.presses.is_empty() {
        return None;
    }
    arrows.drawn.insert(table, Drawn { keys: true, ..now });
    Some(Keys(mem::take(&mut arrows.presses)))
}

/// Says that the keys are for another part of the window, as for a button of the Hotkeys
/// panel that waits for a key: no table gets the arrow keys of the window's next frame.
pub fn taken(ctx: &egui::Context) {
    let frame = ctx.cumulative_frame_nr();
    ctx.plugin_or_default::<Arrows>().lock().taken = Some(frame);
}

/// The press of the pointer's first button in a frame, for a table that finds the cell of a
/// press by its place. The pointer may be elsewhere at the frame's end, which is the one
/// place that egui tells a widget of.
#[derive(Clone, Copy)]
pub struct Press {
    /// Where the pointer was pressed, if it was in this frame and in the layer of the table.
    pub at: Option<egui::Pos2>,
    /// Half of the space between two cells.
    half: egui::Vec2,
}

impl Press {
    /// The press of the frame for the table of a `Ui`.
    pub fn new(ui: &egui::Ui) -> Self {
        let at = ui.input(|input| input.events.iter().find_map(pressed_at));
        Self {
            at: at.filter(|at| ui.ctx().layer_id_at(*at) == Some(ui.layer_id())),
            half: 0.5 * ui.spacing().item_spacing,
        }
    }

    /// Whether the press is on a cell or on a row: on its part of the row's stripe, which
    /// is the cell with half of the space to the next ones, as egui gives a press there to
    /// the nearest.
    pub fn on(&self, cell: &egui::Response) -> bool {
        let stripe = cell.interact_rect.expand2(self.half);
        cell.interact_rect.is_positive() && self.at.is_some_and(|at| stripe.contains(at))
    }
}

/// Where an event presses the pointer's first button, if it does.
fn pressed_at(event: &egui::Event) -> Option<egui::Pos2> {
    match event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            ..
        } => Some(*pos),
        _ => None,
    }
}

/// Scrolls the rows of a table in a frame of a drag that holds the pointer above or below
/// them: the further beyond their edge, the faster. Returns the row that the drag has then
/// reached, which is the first one in view after a scroll up and the last one after a
/// scroll down, or nothing while the pointer is at the height of the rows. `ui` is the
/// `Ui` of the table's body before its rows are added, `row` is the height of a row with
/// the space below it, and the drag reaches the first `rows` rows.
pub fn dragged(ui: &egui::Ui, row: f32, rows: usize) -> Option<usize> {
    let pointer = ui.ctx().pointer_latest_pos()?;
    let (view, dt) = (ui.clip_rect(), ui.input(|input| input.stable_dt).min(0.1));
    let step = step(pointer.y, view.y_range(), dt);
    if step == 0.0 || rows == 0 {
        return None;
    }
    // What egui scrolls by is how far the rows move, which is the other way.
    let (delta, at_once) = (egui::vec2(0.0, -step), egui::style::ScrollAnimation::none());
    ui.scroll_with_delta_animation(delta, at_once);
    let offset = view.top() - ui.max_rect().top() + step;
    Some(edge(offset, view.height(), row, rows, step > 0.0))
}

/// Draws the number of an update in the first cell of its row, at the right of the cell,
/// and at the left the mark of the first save state that leads to the row: `here` has the
/// number of each. A `word` stands in the place of a number, as `next` does.
pub fn number(ui: &mut egui::Ui, text: egui::RichText, word: bool, here: &[String]) {
    // Laid out from the left as every label is: one that is aligned to the right has its
    // letters on whole pixels, and so other shapes.
    let number = egui::Label::new(text).halign(egui::Align::LEFT);
    let right = egui::Layout::right_to_left(egui::Align::Center);
    let number = ui.with_layout(right, |ui| {
        // The last letter of a word has no room at its right, as a digit has.
        if word {
            ui.add_space(WORD_MARGIN);
        }
        ui.add(number)
    });
    if let Some(slot) = here.first() {
        card(ui, slot, number.inner.rect.left() - ui.max_rect().left());
    }
}

/// Shows under the pointer on the number of an update what marks its row: a text for each
/// save state that leads to the row, and the texts of its other marks.
pub fn marks(cell: egui::Response, here: &[String], texts: &[String]) {
    let state = |slot| format!("Save state {slot} has the game as it was before this update");
    let texts = Vec::from_iter(here.iter().map(state).chain(texts.iter().cloned()));
    if !texts.is_empty() {
        cell.on_hover_ui(|ui| {
            ui.set_max_width(ABOUT);
            texts.iter().for_each(|text| drop(ui.label(text)));
        });
    }
}

/// Draws the mark of a save state at the left of the cell of a row's number: a card with
/// the number of the save state where the cell has that much room, and a bar where the
/// number of the row leaves less.
fn card(ui: &egui::Ui, slot: &str, room: f32) {
    let (visuals, font) = (ui.visuals(), egui::FontId::proportional(SLOT));
    let painter = ui.painter();
    let digits = painter.layout_no_wrap(slot.to_owned(), font, visuals.panel_fill);
    let fits = digits.size().x + 2.0 <= room;
    let size = egui::vec2(if fits { digits.size().x + 2.0 } else { 3.0 }, SLOT + 2.0);
    let middle = ui.max_rect().left_center() + egui::vec2(size.x / 2.0, 0.0);
    let card = egui::Rect::from_center_size(middle, size);
    painter.rect_filled(card, 2.0, visuals.strong_text_color());
    if fits {
        painter.galley(
            card.center() - digits.size() / 2.0,
            digits,
            visuals.panel_fill,
        );
    }
}

/// Whether a table with a selected row has the arrow keys in a frame of the window. A
/// table that was `used` takes them. Else the table that had them keeps them, and any
/// table takes them that finds them free: no table has had them since the frame before.
fn holds(holder: &mut Option<(egui::Id, u64)>, table: egui::Id, frame: u64, used: bool) -> bool {
    let free = holder.is_none_or(|(_, last)| last + 1 < frame);
    let own = holder.is_some_and(|(holder, _)| holder == table);
    let holds = used || free || own;
    if holds {
        *holder = Some((table, frame));
    }
    holds
}

/// The press of an arrow key that an event is: whether it is of the down arrow, and
/// whether Shift is held with it. A key that is held is a press at each of its repeats. A
/// key with Ctrl or Alt is the window's own.
fn press(event: &egui::Event) -> Option<(bool, bool)> {
    let egui::Event::Key {
        key,
        pressed: true,
        modifiers,
        ..
    } = event
    else {
        return None;
    };
    let down = match key {
        egui::Key::ArrowUp => false,
        egui::Key::ArrowDown => true,
        _ => return None,
    };
    (!(modifiers.ctrl || modifiers.alt)).then_some((down, modifiers.shift))
}

/// How far a table scrolls in a frame of `dt` seconds for a pointer at a height, with its
/// rows in view between two heights, in points: up, which is below 0, for a pointer above
/// the rows, down for one below them, and not at all for one at their height.
fn step(pointer: f32, view: egui::Rangef, dt: f32) -> f32 {
    if view.span() <= 0.0 || view.contains(pointer) {
        return 0.0;
    }
    let beyond = pointer - view.clamp(pointer);
    beyond.signum() * (SLOWEST + FASTER * beyond.abs().min(FARTHEST)) * dt
}

/// The row at an edge of what a table shows of its rows: the first row in view where the
/// table is scrolled `offset` points into its rows, or with `down` the last row in view,
/// `height` points further. A row is `row` points high, and the first `rows` rows count.
fn edge(offset: f32, height: f32, row: f32, rows: usize, down: bool) -> usize {
    let at = if down {
        ((offset + height) / row).ceil() - 1.0
    } else {
        (offset / row).floor()
    };
    (at.max(0.0) as usize).min(rows.saturating_sub(1))
}

#[cfg(test)]
pub mod tests {
    use egui_extras::{Column, TableBuilder};

    use super::*;

    pub fn context() -> egui::Context {
        let ctx = egui::Context::default();
        ctx.all_styles_mut(style);
        ctx
    }

    /// The presses of the two arrow keys, and of each with Shift.
    const UP: (bool, bool) = (false, false);
    const DOWN: (bool, bool) = (true, false);
    const SHIFT_UP: (bool, bool) = (false, true);
    const SHIFT_DOWN: (bool, bool) = (true, true);

    #[test]
    fn the_rows_that_the_arrow_keys_select() {
        // A table of ten rows.
        let moved = |selected, presses: &[(bool, bool)]| Keys(presses.to_vec()).moved(selected, 10);
        // The row before or after the one selected row, and no further than the first and
        // the last row.
        assert_eq!(moved((4, 4), &[DOWN]), (5, 5));
        assert_eq!(moved((4, 4), &[UP]), (3, 3));
        assert_eq!(moved((0, 0), &[UP]), (0, 0));
        assert_eq!(moved((9, 9), &[DOWN]), (9, 9));
        // A key that is held is a press at each repeat, and a frame can have several.
        assert_eq!(moved((4, 4), &[DOWN, DOWN, DOWN]), (7, 7));
        assert_eq!(moved((8, 8), &[DOWN, DOWN, DOWN]), (9, 9));
        assert_eq!(moved((4, 4), &[DOWN, UP, UP]), (3, 3));
        // Of several rows the selection began at one and reached another: the row before
        // or after that one is selected alone, whichever way the selection went.
        assert_eq!(moved((2, 6), &[DOWN]), (7, 7));
        assert_eq!(moved((2, 6), &[UP]), (5, 5));
        assert_eq!(moved((6, 2), &[UP]), (1, 1));
        assert_eq!(moved((6, 2), &[DOWN]), (3, 3));
        // With Shift the selection keeps the row where it began: it grows, shrinks, and
        // goes on to the other side of that row.
        assert_eq!(moved((4, 4), &[SHIFT_DOWN, SHIFT_DOWN]), (4, 6));
        assert_eq!(moved((4, 6), &[SHIFT_UP]), (4, 5));
        assert_eq!(moved((4, 5), &[SHIFT_UP, SHIFT_UP]), (4, 3));
        assert_eq!(moved((4, 8), &[SHIFT_DOWN, SHIFT_DOWN]), (4, 9));
        assert_eq!(moved((2, 6), &[SHIFT_DOWN, DOWN]), (8, 8));
        // A selection beyond the rows of the table, and a table of one row.
        assert_eq!(moved((12, 15), &[UP]), (8, 8));
        assert_eq!(moved((12, 15), &[SHIFT_UP]), (9, 8));
        assert_eq!(Keys(vec![DOWN, UP]).moved((0, 0), 1), (0, 0));
    }

    /// A key that goes down in the app's window.
    pub fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// A key that comes up in the app's window.
    pub fn released(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn the_presses_of_the_arrow_keys() {
        use egui::Key::{ArrowDown, ArrowLeft, ArrowUp, PageDown};
        let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
        let (ctrl, alt) = (egui::Modifiers::CTRL, egui::Modifiers::ALT);
        assert_eq!(press(&key(ArrowUp, none)), Some(UP));
        assert_eq!(press(&key(ArrowDown, none)), Some(DOWN));
        assert_eq!(press(&key(ArrowUp, shift)), Some(SHIFT_UP));
        assert_eq!(press(&key(ArrowDown, shift)), Some(SHIFT_DOWN));
        // A key that is held is a press at each repeat.
        let repeat = egui::Event::Key {
            key: ArrowDown,
            physical_key: None,
            pressed: true,
            repeat: true,
            modifiers: none,
        };
        assert_eq!(press(&repeat), Some(DOWN));
        // A key with Ctrl or with Alt, another key, and a key that comes up are none.
        let others = [
            key(ArrowDown, ctrl),
            key(ArrowUp, alt),
            key(ArrowDown, ctrl | shift),
            key(ArrowLeft, none),
            key(PageDown, none),
            released(ArrowDown, none),
        ];
        assert!(others.iter().all(|event| press(event).is_none()));
    }

    #[test]
    fn the_table_that_has_the_keys() {
        let (actors, editor) = (egui::Id::unique("actors"), egui::Id::unique("editor"));
        let holder = &mut None;
        // Two tables with a selected row, neither of them used: the one that is drawn
        // first has the keys, and keeps them.
        assert!(holds(holder, actors, 1, false) && !holds(holder, editor, 1, false));
        assert!(holds(holder, actors, 2, false) && !holds(holder, editor, 2, false));
        // A table that is used takes them, whether it is drawn before the other or after.
        assert!(holds(holder, actors, 3, false) && holds(holder, editor, 3, true));
        assert!(!holds(holder, actors, 4, false) && holds(holder, editor, 4, false));
        assert!(holds(holder, actors, 5, true) && !holds(holder, editor, 5, false));
        // The table that has them is out of view, or without a selected row: in the next
        // frame but one the other table finds them free.
        assert!(!holds(holder, editor, 6, false));
        assert!(holds(holder, editor, 7, false));
        // Back in view, the first one gets them only when it is used.
        assert!(!holds(holder, actors, 8, false) && holds(holder, editor, 8, false));
        assert!(holds(holder, actors, 9, true) && !holds(holder, editor, 9, false));
        // Both were out of view for a while: the one that is drawn first has them.
        assert!(holds(holder, editor, 30, false) && !holds(holder, actors, 30, false));
    }

    #[test]
    fn the_scroll_of_a_drag_beyond_an_edge() {
        // The rows of a table are in view from 100 to 400 points down the window.
        let view = egui::Rangef::new(100.0, 400.0);
        for pointer in [100.0, 250.0, 400.0] {
            assert_eq!(step(pointer, view, 1.0), 0.0);
        }
        // Beyond an edge: 100 points a second, and 40 more for each point of distance.
        assert_eq!(step(401.0, view, 1.0), 140.0);
        assert_eq!(step(99.0, view, 1.0), -140.0);
        assert_eq!(step(420.0, view, 0.5), 450.0);
        assert_eq!(step(80.0, view, 0.5), -450.0);
        // No faster than at 100 points beyond it.
        assert_eq!(step(500.0, view, 1.0), 4100.0);
        assert_eq!(step(5000.0, view, 1.0), 4100.0);
        assert_eq!(step(-5000.0, view, 1.0), -4100.0);
        // A table whose rows are out of view scrolls nothing.
        assert_eq!(step(0.0, egui::Rangef::new(100.0, 100.0), 1.0), 0.0);
        assert_eq!(step(70.0, egui::Rangef::new(100.0, 50.0), 1.0), 0.0);
    }

    #[test]
    fn the_row_at_an_edge_of_the_rows_in_view() {
        // A table of 100 rows of 23 points, which shows ten of them.
        let edge = |offset, down| super::edge(offset, 230.0, 23.0, 100, down);
        assert_eq!((edge(0.0, false), edge(0.0, true)), (0, 9));
        assert_eq!((edge(46.0, false), edge(46.0, true)), (2, 11));
        // A row that shows in part is in view.
        assert_eq!((edge(50.0, false), edge(50.0, true)), (2, 12));
        assert_eq!((edge(68.9, false), edge(69.1, true)), (2, 13));
        // A scroll beyond the first and the last row ends there.
        assert_eq!((edge(-30.0, false), edge(-30.0, true)), (0, 8));
        assert_eq!((edge(5000.0, false), edge(5000.0, true)), (99, 99));
        // A table whose last line is none for a drag to reach.
        assert_eq!(super::edge(2070.0, 230.0, 23.0, 99, true), 98);
    }

    /// A window of 800 by 600 points with the panels of two tables of ten rows side by
    /// side: what each table has selected, and whether its panel is in view.
    struct Window {
        ctx: egui::Context,
        selected: [Option<usize>; 2],
        shown: [bool; 2],
    }

    impl Window {
        fn new() -> Self {
            Self {
                ctx: egui::Context::default(),
                selected: [None; 2],
                shown: [true; 2],
            }
        }

        /// A frame of the window with these events, in which each table selects what the
        /// keys that it gets make of its selection. Returns the table that got keys.
        fn frame(&mut self, events: Vec<egui::Event>) -> Option<usize> {
            let Self {
                ctx,
                selected,
                shown,
            } = self;
            let size = egui::vec2(400.0, 600.0);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, 2.0 * size)),
                events,
                ..Default::default()
            };
            let mut got = None;
            let output = ctx.run_ui(input, |ui| {
                for (table, name) in ["left", "right"].into_iter().enumerate() {
                    if !shown[table] {
                        continue;
                    }
                    let panel =
                        egui::Rect::from_min_size(egui::pos2(400.0 * table as f32, 0.0), size);
                    let scope = egui::UiBuilder::new().scope_id(egui::Id::unique(name));
                    ui.scope_builder(scope.max_rect(panel), |ui| {
                        ui.set_clip_rect(panel);
                        if let (Some(keys), Some(row)) =
                            (keys(ui, selected[table]), selected[table])
                        {
                            selected[table] = Some(keys.moved((row, row), 10).1);
                            got = Some(table);
                        }
                    });
                }
            });
            output.drop_without_applying_deltas();
            got
        }

        /// A frame in which the down arrow is pressed.
        fn down(&mut self) -> Option<usize> {
            self.frame(vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)])
        }

        /// A click of the pointer at a place: a frame for its press and one for its release.
        fn click(&mut self, x: f32, y: f32) {
            for pressed in [true, false] {
                self.frame(vec![button(egui::pos2(x, y), pressed)]);
            }
        }
    }

    /// The pointer's first button going down or up at a place.
    pub fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn the_arrow_keys_go_to_the_table_that_was_used_last() {
        let mut window = Window::new();
        // Without a selected row no table gets a key.
        assert_eq!(window.down(), None);
        // A table that gets a selected row has the keys from the next frame on.
        window.selected[1] = Some(2);
        assert_eq!(window.down(), None);
        assert_eq!((window.down(), window.selected), (Some(1), [None, Some(3)]));
        // The other table gets one too, as by a click elsewhere in the window: its
        // selection changed last.
        window.selected[0] = Some(5);
        assert_eq!([window.down(), window.down()], [None, Some(0)]);
        assert_eq!(
            (window.down(), window.selected),
            (Some(0), [Some(7), Some(3)])
        );
        // A press of the pointer in the panel of a table gives that table the keys, and
        // one outside the panels changes nothing. While the pointer is held down, no
        // table gets a key.
        window.frame(vec![button(egui::pos2(600.0, 300.0), true)]);
        assert_eq!(window.down(), None);
        window.frame(vec![button(egui::pos2(600.0, 300.0), false)]);
        assert_eq!(window.down(), Some(1));
        window.click(100.0, 700.0);
        assert_eq!(window.down(), Some(1));
        window.click(100.0, 300.0);
        assert_eq!(
            (window.down(), window.selected),
            (Some(0), [Some(8), Some(5)])
        );
        // The table with the keys goes out of view: the other one finds them free in the
        // next frame but one, and keeps them when the first one is back.
        window.shown[0] = false;
        assert_eq!([window.down(), window.down()], [None; 2]);
        assert_eq!(window.down(), Some(1));
        window.shown[0] = true;
        assert_eq!(window.down(), Some(1));
        // So it is with a table that has no selected row any more. A press in its panel
        // then gives it nothing.
        window.selected[1] = None;
        assert_eq!([window.down(), window.down()], [None; 2]);
        assert_eq!(window.down(), Some(0));
        window.click(600.0, 300.0);
        assert_eq!((window.down(), window.selected), (Some(0), [Some(9), None]));
    }

    /// A frame of a window of 800 by 600 points with these events, which `draw` draws.
    pub fn frame(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        mut draw: impl FnMut(&mut egui::Ui),
    ) {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let input = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| draw(ui))
            .drop_without_applying_deltas();
    }

    #[test]
    fn no_table_gets_the_keys_of_another_part_of_the_window() {
        use egui::Key::{ArrowDown, ArrowUp};
        let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
        let ctx = egui::Context::default();
        let (mut text, mut selected) = (String::new(), (4, 4));
        // What a frame does beside its events: the text field takes or gives up the
        // keyboard, a menu is open, or a part of the window takes the keys.
        #[derive(Clone, Copy, PartialEq)]
        enum Also {
            Nothing,
            Focus,
            Blur,
            Menu,
            Taken,
        }
        // A frame of a window with a text field and a table of ten rows. Returns what the
        // table has selected then, and how many presses of arrow keys the frame has left
        // for the text field.
        let mut frame = |events: Vec<egui::Event>, also: Also| {
            let mut left = 0;
            frame(&ctx, events, |ui| {
                left = ui.input(|input| input.events.iter().filter_map(press).count());
                let field = ui.text_edit_singleline(&mut text);
                match also {
                    Also::Focus => field.request_focus(),
                    Also::Blur => field.surrender_focus(),
                    Also::Menu => egui::Popup::open_id(ui.ctx(), egui::Id::unique("menu")),
                    Also::Taken => taken(ui.ctx()),
                    Also::Nothing => {}
                }
                if let Some(keys) = keys(ui, Some(selected)) {
                    selected = keys.moved(selected, 10);
                }
            });
            (selected, left)
        };
        let down = || vec![key(ArrowDown, none)];
        // The table has the keys from its second frame on. They are out of the frame's
        // events before the window draws, and the other keys stay.
        assert_eq!(frame(down(), Also::Nothing), ((4, 4), 1));
        assert_eq!(frame(down(), Also::Nothing), ((5, 5), 0));
        let keys = vec![
            key(ArrowDown, shift),
            key(ArrowDown, egui::Modifiers::CTRL),
            key(egui::Key::F8, none),
            key(ArrowDown, shift),
        ];
        assert_eq!(frame(keys, Also::Nothing), ((5, 7), 0));
        assert_eq!(frame(vec![key(ArrowUp, none)], Also::Nothing), ((6, 6), 0));
        // A text field has the keyboard: the arrow keys are its own.
        frame(Vec::new(), Also::Focus);
        assert_eq!(frame(down(), Also::Nothing), ((6, 6), 1));
        frame(Vec::new(), Also::Blur);
        assert_eq!(frame(down(), Also::Nothing), ((7, 7), 0));
        // A menu is open, and counts as open in the frame after its last one.
        frame(Vec::new(), Also::Menu);
        assert_eq!(frame(down(), Also::Menu), ((7, 7), 1));
        assert_eq!(frame(down(), Also::Nothing), ((7, 7), 1));
        assert_eq!(frame(down(), Also::Nothing), ((8, 8), 0));
        // A part of the window takes the keys, as a button of the Hotkeys panel that
        // waits for one does in each of its frames: the keys of the next frame stay.
        frame(Vec::new(), Also::Taken);
        assert_eq!(frame(down(), Also::Taken), ((8, 8), 1));
        assert_eq!(frame(down(), Also::Nothing), ((8, 8), 1));
        assert_eq!(frame(down(), Also::Nothing), ((9, 9), 0));
    }

    #[test]
    fn a_drag_beyond_the_rows_scrolls_the_drawn_table() {
        let ctx = context();
        // A frame of a table of 100 rows of 23 points, which shows ten of them, with the
        // pointer at a place. Returns the row that the frame's drag reached, how far the
        // table is scrolled then, and where its rows are in view.
        let drag = |x: f32, y: f32| {
            let (mut reached, mut offset, mut view) = (None, 0.0, egui::Rect::NOTHING);
            let pointer = vec![egui::Event::PointerMoved(egui::pos2(x, y))];
            frame(&ctx, pointer, |ui| {
                let row = 20.0 + ui.spacing().item_spacing.y;
                let table = TableBuilder::new(ui).animate_scrolling(false);
                let table = table.max_scroll_height(10.0 * row);
                let body = table.column(Column::remainder()).body(|mut body| {
                    reached = dragged(body.ui_mut(), row, 100);
                    body.rows(20.0, 100, |mut row| {
                        let number = row.index().to_string();
                        row.col(|ui| drop(ui.label(number)));
                    });
                });
                (offset, view) = (body.state.clamped_offset().y, body.inner_rect);
            });
            (reached, offset, view)
        };
        // The pointer on the rows scrolls nothing.
        let (reached, scrolled, view) = drag(50.0, 100.0);
        assert_eq!((reached, scrolled, view.height()), (None, 0.0, 230.0));
        let (top, bottom) = (view.top(), view.bottom());
        // Below them, by 10 points: 500 points a second, in a frame of a sixtieth of one,
        // and the drag reaches the last row in view.
        let (reached, scrolled, _) = drag(50.0, bottom + 10.0);
        assert_eq!(reached, Some(10));
        assert!((scrolled - 500.0 / 60.0).abs() < 0.01, "{scrolled}");
        let (reached, scrolled, _) = drag(700.0, bottom + 10.0);
        assert_eq!(reached, Some(10));
        assert!((scrolled - 1000.0 / 60.0).abs() < 0.01, "{scrolled}");
        // Back on the rows the table stays where it is.
        assert_eq!(drag(50.0, bottom - 1.0), (None, scrolled, view));
        // Far below them the table scrolls to its end, and no further.
        let end = (0..40).fold(None, |_, _| Some(drag(50.0, bottom + 500.0)));
        assert_eq!(end, Some((Some(99), 100.0 * 23.0 - 3.0 - 230.0, view)));
        // Above them it scrolls up, to the first row.
        let (reached, scrolled, _) = drag(50.0, top - 1.0);
        assert_eq!(reached, Some(89));
        assert!(
            (2067.0 - 140.0 / 60.0 - scrolled).abs() < 0.01,
            "{scrolled}"
        );
        let start = (0..40).fold(None, |_, _| Some(drag(50.0, top - 500.0)));
        assert_eq!(start, Some((Some(0), 0.0, view)));
    }
}
