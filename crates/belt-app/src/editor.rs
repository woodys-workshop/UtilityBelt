//! The input editor: the rows of the window's recording as a table, in the lower part of
//! the Recording panel. A click and a drag switch an action of its rows, a field has the
//! frame delta, and a double click on the number of a row moves the game to that row. A
//! circle above the table shows the stick of the selected rows and sets it. The table marks
//! the rows that save states lead to, the rows that the game's next update replaces, and
//! the row at which a replay went out of step. Below the rows it has what the game has read
//! for its next update.

use std::ops::RangeInclusive;

use eframe::egui;
use egui_extras::{Column, TableBuilder};

use crate::actors;
use crate::recording::{ACTIONS, Axes, DEAD_ZONE, Recording, Row};
use crate::replay::{Replay, capital};
use crate::shell;
use crate::tables::{self, NUMBER, PLACE};

/// The twelve actions of a row that the table shows, in the order of their letters in a
/// file. No row has Menu, and Exit, the last letter, changes nothing in a level.
const SHOWN: [(char, u16, &str); 12] = *ACTIONS.first_chunk().unwrap();
/// The heights of the line with the titles and of a row, without the space below them.
const HEADER: f32 = 20.0;
const ROW: f32 = 20.0;
/// The widths of the columns of an action and of the stick, which follows the four
/// directions.
const ACTION: f32 = 16.0;
const STICK_WIDTH: f32 = 20.0;
const DIRECTIONS: usize = 4;
/// The columns of the table: the number, the actions, the stick and the frame delta.
const COLUMNS: usize = SHOWN.len() + 3;
/// The radius of the ring of a stick in a row, and the size of the circle that sets one.
const RING: f32 = 8.0;
const CIRCLE_SIZE: f32 = 88.0;
/// Full tilt of an axis, and the step of one: the game reads a byte of each from the device.
const FULL: f32 = 32768.0;
const STEP: f32 = 256.0;
/// How much is left of the color of a stick in its ring and in the square of the dead zone.
const FAINT: f32 = 0.4;
/// The stick in the title of its column: full tilt, halfway between Up and Right.
const SAMPLE: (i32, i32) = (23170, 23170);
/// The most rows that `Insert` adds at once.
const MOST: usize = 1000;
/// How much is left of the rows that a replay does not play, and of those that the next
/// update replaces.
const GRAY: f32 = 0.4;

// What the pointer shows on the titles and on a button.
const UPDATE: &str = "The number of the update that a row is the input of. A click selects the \
    row, and a drag a run of rows. A double click moves the game to the state before that update \
    and holds it there: the rows up to it are replayed without showing them, from where a replay \
    has the game or from a save state before the row, whichever is nearer";
const SWITCH: &str = "A click switches the action for a row, and a drag for a run of rows";
const DELTA: &str = "The frame delta: the ticks that the update advances the game by, 1 to 4";
const CHANGE: &str = "A change drops the check values from its row on, so a replay is not \
    checked from there on until it has played those rows once. A change of a row that the game \
    has played moves the game back to that row";
const INSERT: &str = "Adds rows without an action before the selected rows, or after the last \
    row while none is selected: as many as the number beside it says";
const UNDO: &str = "Takes back the last change of the rows: one made in this table, the rows \
    that the game replaced when it recorded again, the rows that a restored save state brought, \
    or the rows that the game recorded behind the end of a replay. The game goes back to the \
    first of them if it has played it. Ctrl+Z does the same while this panel is shown, unless a \
    text field has the keyboard";
const REDO: &str = "Makes the change again that Undo took back last. Ctrl+Y and Ctrl+Shift+Z do \
    the same while this panel is shown, unless a text field has the keyboard";
/// Why `Undo` or `Redo` is grey, as the top bar says it after the name of the action.
const NO_STEP: &str = "no change of the rows is left";
const REPLACED: &str = "The game's next update takes the place of this row and of those after \
    it. Undo brings them back";
const NEXT: &str = "The game has read this input for its next update: a step plays it. A click \
    on an action makes it a row of the recording, with that action switched";
const OUT_OF_STEP: &str = "From this update on the game did not do what it did when the rows \
    were recorded. Replay from start tells whether it does so again. The rows before it lead to \
    the state that they led to: a double click on the row before holds the game there, and what \
    it plays from there in record takes the place of the rows after it";
const STICK: &str = "The stick of a controller, in a row in which it is tilted: a line from the \
    middle of the ring to where the stick is, with the ring as full tilt. A click selects the \
    row, and the circle above the table sets the stick of the selected rows";
const CIRCLE: &str = "A press or a drag gives every selected row a stick at that place: not \
    tilted in the middle, at full tilt on the ring. Within the square the game reads no tilt. A \
    row gets the directions that the game reads from its stick";
const AXIS: &str = "An axis of the stick as the game reads it, in steps of 256: X from -32768 at \
    the left to 32512, Y from -32512 at the bottom to 32768. The arrow keys up and down change \
    it by a step. With both axes within 11200 the game reads no tilt";
const REMOVE: &str = "Takes the stick from the selected rows: they become rows of the keyboard and \
    keep their directions, which the game then reads as keys";
const AT_REST: &str = "The game reads no stick in a row without a direction";

/// The input editor. The window keeps it through its connections, as it keeps the recording.
#[derive(Default)]
pub struct Editor {
    /// The selected rows: the row of the press, and the row that its drag has reached.
    selected: Option<(usize, usize)>,
    /// What the pointer does while it is held down on the table.
    drag: Option<Drag>,
    /// The place that the table last scrolled into view.
    followed: Option<usize>,
    /// A row for the table to show: the first one that `Insert` added.
    show: Option<usize>,
    /// A row for the table to bring into view: the one that an arrow key selected.
    reveal: Option<usize>,
    /// How many rows `Insert` adds.
    count: usize,
    /// Whether the press of the pointer that lasts has changed a row: what it changes from
    /// then on belongs to the same step of `Undo`.
    edited: bool,
    /// Why the last change was refused.
    refused: String,
}

/// What the pointer does in the table in a frame.
#[derive(Default)]
struct Pointed {
    /// The row under the pointer.
    row: Option<usize>,
    /// The row of a press, and what the press begins.
    press: Option<(usize, Drag)>,
    /// The row with a double click on its number.
    double: Option<usize>,
    /// A row, and the frame delta that its field got.
    delta: Option<(usize, u32)>,
}

/// A press on the table, until the pointer is let go.
#[derive(Clone, Copy)]
enum Drag {
    /// On the number of a row: the rows that the pointer reaches are selected.
    Select,
    /// On an action of a row, which it switched on or off: so it does in the rows that the
    /// pointer reaches. `last` is the row that it reached last.
    Switch { action: u16, on: bool, last: usize },
}

impl Editor {
    /// Draws the editor in the room that the Recording panel leaves below its controls.
    /// `run` takes the names of actions for the shell to run.
    pub fn ui(&mut self, ui: &mut egui::Ui, replay: &mut Replay, run: &mut Vec<String>) {
        let rows = replay.recording().rows.len();
        if rows == 0 && replay.place().is_none() {
            return;
        }
        // A selection ends when the recording no longer has its rows, as after a new visit
        // has begun.
        self.selected = self.selected.filter(|(from, to)| from.max(to) < &rows);
        // The arrow keys up and down select the row before and after the one that the
        // selection reached, and with Shift the rows up to it.
        if let (Some(keys), Some(selected)) = (tables::keys(ui, self.selected), self.selected) {
            let selected = keys.moved(selected, rows);
            (self.selected, self.reveal) = (Some(selected), Some(selected.1));
        }
        // Ctrl with Z and with Y are the buttons `Undo` and `Redo` while the panel is shown. A
        // text field with the keyboard has an undo of its own.
        if !ui.ctx().text_edit_focused() {
            run.extend(ui.input(|input| Vec::from_iter(input.events.iter().filter_map(typed))));
        }
        let down = ui.input(|input| input.pointer.primary_down());
        // The changes of one press of the pointer are one step of `Undo`.
        self.edited &= down && !ui.input(|input| input.pointer.primary_pressed());
        // The circle is at the right, beside the buttons and the lines of the stick.
        ui.horizontal(|ui| {
            let lines = ui.vertical(|ui| {
                ui.set_width(ui.available_width() - CIRCLE_SIZE - ui.spacing().item_spacing.x);
                ui.horizontal(|ui| self.buttons(ui, replay, run));
                self.stick(ui, replay)
            });
            self.circle(ui, replay, lines.inner);
        });

        if !down {
            self.drag = None;
        }
        let pointed = self.table(ui, replay);
        self.act(replay, pointed);
    }

    /// Draws the buttons `Insert`, with the number of its rows, `Delete`, `Undo` and `Redo`.
    /// The last two are the actions `undo` and `redo`, which the shell runs.
    fn buttons(&mut self, ui: &mut egui::Ui, replay: &mut Replay, run: &mut Vec<String>) {
        let insert = ui.button("Insert").on_hover_text(INSERT);
        let count = egui::DragValue::new(&mut self.count).range(1..=MOST);
        ui.add(count).on_hover_text(INSERT);
        if insert.clicked() {
            self.insert(replay);
        }
        let rows = self
            .selected()
            .ok_or_else(|| "no row is selected".to_owned());
        if let Some(rows) = actors::button(ui, "Delete", rows) {
            self.change(replay, |recording| {
                recording.delete(*rows.start()..rows.end() + 1);
                Ok(())
            });
            self.selected = None;
        }
        // Grey without a change to take back or to make again, as the buttons of the panel
        // are where they do not apply. The pointer shows how many changes there are.
        let (undo, redo) = replay.steps();
        let buttons = [
            ("Undo", "undo", UNDO, undo, "can be taken back"),
            ("Redo", "redo", REDO, redo, "can be made again"),
        ];
        for (label, action, about, steps, can) in buttons {
            let about = |ui: &mut egui::Ui| {
                shell::about(ui, about, (steps == 0).then_some(NO_STEP));
                if steps > 0 {
                    let changes = if steps == 1 { "change" } else { "changes" };
                    ui.label(format!("{steps} {changes} {can}"));
                }
            };
            let button = ui.add_enabled(steps > 0, egui::Button::new(label));
            if button
                .on_hover_ui(about)
                .on_disabled_hover_ui(about)
                .clicked()
            {
                run.push(action.into());
            }
        }
    }

    /// Adds rows without an action before the selected rows, or after the last row while
    /// none is selected. The new rows are selected, and the table shows the first of them.
    fn insert(&mut self, replay: &mut Replay) {
        let (count, rows) = (self.count.max(1), replay.recording().rows.len());
        let row = self.selected().map_or(rows, |rows| *rows.start());
        self.change(replay, |recording| {
            (0..count).for_each(|_| recording.insert(row));
            Ok(())
        });
        (self.selected, self.show) = (Some((row, row + count - 1)), Some(row));
    }

    /// Draws the lines beside the circle: the rows whose stick it sets, or why the last
    /// change was refused, the two axes as fields, and the button that makes rows of the
    /// keyboard of them. Returns the stick that the circle shows, which is that of the
    /// first selected row.
    fn stick(&mut self, ui: &mut egui::Ui, replay: &mut Replay) -> Option<(i32, i32)> {
        let (rows, recording) = (self.selected(), &replay.recording().rows);
        let has = |row: usize| matches!(recording[row].axes, Axes::Stick(..));
        // A controller's row without a direction has its stick at rest.
        let first = rows.as_ref().map(|rows| *rows.start());
        let first = first.filter(|row| has(*row));
        let shown = first.map(|row| stick_of(&recording[row]).unwrap_or_default());
        // Why the button does not apply.
        let reason = match rows.clone().map(|mut rows| rows.any(has)) {
            None => "no row is selected",
            Some(false) => "the selected rows have no stick",
            Some(true) => "",
        };
        let of = match &rows {
            None => "Stick: no row is selected".to_owned(),
            Some(rows) if rows.start() == rows.end() => {
                format!("Stick of update {}", rows.start() + 1)
            }
            Some(rows) => format!(
                "Stick of updates {} to {}",
                rows.start() + 1,
                rows.end() + 1
            ),
        };
        if self.refused.is_empty() {
            ui.label(of);
        } else {
            // In the place of that line and cut short where the circle begins, so that it
            // moves no row of the table.
            let refused = egui::RichText::new(&self.refused).color(ui.visuals().warn_fg_color);
            let refused = ui.add(egui::Label::new(refused).truncate());
            refused.on_hover_text(&self.refused);
        }
        ui.add_enabled_ui(rows.is_some(), |ui| {
            ui.horizontal(|ui| {
                let (mut x, mut y) = shown.unwrap_or_default();
                let mut field = |axis, name| {
                    let field = egui::DragValue::new(axis).range(-FULL..=FULL).speed(STEP);
                    let field = field.prefix(name).update_while_editing(false);
                    ui.add(field).on_hover_text(AXIS).changed()
                };
                if field(&mut x, "X ") | field(&mut y, "Y ") {
                    self.set_stick(replay, Some(read(x as f32, y as f32)));
                }
            });
        });
        let remove = ui.add_enabled(reason.is_empty(), egui::Button::new("Remove stick"));
        let remove = remove.on_hover_text(REMOVE);
        if remove.on_disabled_hover_text(reason).clicked() {
            self.set_stick(replay, None);
        }
        shown
    }

    /// Draws the circle with the stick that it shows. A press or a drag in it gives the
    /// selected rows the stick that the game reads at that place.
    fn circle(&mut self, ui: &mut egui::Ui, replay: &mut Replay, shown: Option<(i32, i32)>) {
        let sense = egui::Sense::click_and_drag();
        let (rect, circle) = ui.allocate_exact_size(egui::Vec2::splat(CIRCLE_SIZE), sense);
        let (middle, radius) = (rect.center(), CIRCLE_SIZE / 2.0 - 3.0);
        let color = match self.selected {
            Some(_) => ui.visuals().strong_text_color(),
            None => ui.visuals().weak_text_color(),
        };
        // The dead zone.
        let zone = egui::Vec2::splat(2.0 * radius * DEAD_ZONE as f32 / FULL);
        let zone = egui::Rect::from_center_size(middle, zone);
        let faint = (1.0, color.gamma_multiply(FAINT));
        ui.painter()
            .rect_stroke(zone, 0.0, faint, egui::StrokeKind::Middle);
        draw(ui.painter(), middle, radius, shown, color);
        if let Some(pointer) = circle.interact_pointer_pos() {
            // Beyond the ring the stick is at full tilt.
            let tilt = (pointer - middle) / radius;
            let tilt = FULL * tilt / tilt.length().max(1.0);
            self.set_stick(replay, Some(read(tilt.x, -tilt.y)));
        }
        circle.on_hover_text(CIRCLE);
    }

    /// Gives the selected rows a stick, or makes rows of the keyboard of them, as one edit
    /// of the recording. Rows that are what they are to be make no edit.
    fn set_stick(&mut self, replay: &mut Replay, stick: Option<(i32, i32)>) {
        let (Some(rows), recording) = (self.selected(), &replay.recording().rows) else {
            return;
        };
        let same = |row: &Row| match stick {
            Some((x, y)) => row.axes == Axes::Stick(x, y),
            None => !matches!(row.axes, Axes::Stick(..)),
        };
        if rows.clone().all(|row| same(&recording[row])) {
            return;
        }
        let rows = *rows.start()..rows.end() + 1;
        self.change(replay, |recording| recording.set_stick(rows, stick));
    }

    /// Does what the pointer asks for in the table: a move of the game, a frame delta,
    /// and what a press and its drag do with the row that the pointer is on.
    fn act(&mut self, replay: &mut Replay, pointed: Pointed) {
        if let Some(row) = pointed.double {
            self.selected = Some((row, row));
            replay.go_to(row);
        }
        if let Some((row, delta)) = pointed.delta {
            self.change(replay, |recording| recording.set_delta(row, delta));
        }
        if let Some((row, press)) = pointed.press {
            // Below the rows is the one that the game has read for its next update. A press on
            // an action makes it a row of the recording first, and nothing else reaches it.
            if row == replay.recording().rows.len() {
                let (Drag::Switch { .. }, Some(next)) = (press, replay.next()) else {
                    return;
                };
                self.change(replay, |recording| {
                    recording.rows.push(next);
                    Ok(())
                });
            }
            if let Drag::Select = press {
                // A click on the one selected row takes the selection away, unless it is the
                // second click of a double click.
                let only = self.selected == Some((row, row)) && pointed.double.is_none();
                self.selected = (!only).then_some((row, row));
            }
            self.drag = Some(press);
        }
        // The drag reaches the row under the pointer, which can be another row in the frame
        // of the press already. A press counts in its own row wherever the pointer is then.
        let rows = replay.recording().rows.len();
        let pressed = pointed.press.map(|(row, _)| row);
        let Some(row) = pointed.row.filter(|row| *row < rows).or(pressed) else {
            return;
        };
        match self.drag {
            None => {}
            Some(Drag::Select) => {
                if let Some((_, reached)) = &mut self.selected {
                    *reached = row;
                }
            }
            Some(Drag::Switch { action, on, last }) => {
                let reached = last.min(row)..=last.max(row);
                let last = row;
                self.drag = Some(Drag::Switch { action, on, last });
                let rows = &replay.recording().rows;
                let pressed = |row: &usize| rows.get(*row).map(|row| row.actions & action != 0);
                // The rows that the pointer has passed since, the first of them last: the
                // game moves to the row of the last change.
                let other = reached.rev().filter(|row| pressed(row) == Some(!on));
                for row in Vec::from_iter(other) {
                    self.change(replay, |recording| recording.switch(row, action));
                }
            }
        }
    }

    /// Draws the table, and returns what the pointer does in it.
    fn table(&mut self, ui: &mut egui::Ui, replay: &Replay) -> Pointed {
        let (rows, selected) = (&replay.recording().rows, self.selected());
        let (place, (valid, reason)) = (replay.place(), replay.valid());
        // What the table marks: the save states that the recording leads to, the first row
        // that the game's next update replaces, and the row at which a replay went out of
        // step.
        let states = replay.save_states();
        let (replaced, out) = (replay.replaced(), replay.out_of_step());
        // Below the last row: the row that the game has read for its next update.
        let next = replay.next();
        let over = ui.rect_contains_pointer(ui.available_rect_before_wrap());
        let mut pointed = Pointed::default();
        let press = tables::Press::new(ui);

        // Without this the text of a cell takes the click on the cell.
        ui.style_mut().interaction.selectable_labels = false;
        // The field of a frame delta looks like a number until the pointer is on it.
        ui.visuals_mut().widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
        // The rows get the height of those that fit whole, so that the panel's edge cuts
        // no row, and of one row where the area leaves less: the panel then scrolls. By
        // itself the table keeps them at least 200 points high.
        let spacing = ui.spacing().item_spacing.y;
        let fit = ((ui.available_height() - HEADER - spacing) / (ROW + spacing)).floor();
        let mut table = TableBuilder::new(ui)
            .striped(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .sense(egui::Sense::click())
            .animate_scrolling(false)
            .min_scrolled_height(ROW + spacing)
            .max_scroll_height(fit.max(1.0) * (ROW + spacing))
            .column(Column::exact(NUMBER))
            .columns(Column::exact(ACTION), DIRECTIONS)
            .column(Column::exact(STICK_WIDTH))
            .columns(Column::exact(ACTION), SHOWN.len() - DIRECTIONS)
            .column(Column::remainder().clip(true));
        // The table follows the place while the pointer is elsewhere. Under the pointer
        // the rows stay where they are, also while the game moves to one of them.
        let mut middle = self.show.take();
        if place != self.followed && !over && self.drag.is_none() {
            self.followed = place;
            middle = middle.or(place);
        }
        if let Some(row) = middle {
            // The row in the middle, below whole rows: half of the rows that fit.
            let first = row.saturating_sub(fit as usize / 2);
            table = table.scroll_to_row(first, Some(egui::Align::Min));
        }
        if let Some(row) = self.reveal.take() {
            table = table.scroll_to_row(row, None);
        }
        let selecting = matches!(self.drag, Some(Drag::Select));
        let about = |ui: &mut egui::Ui, text: &str| {
            ui.set_max_width(ui.spacing().tooltip_width);
            ui.label(text);
            ui.label(CHANGE);
        };
        let table = table.header(HEADER, |mut header| {
            let (_, title) = header.col(|ui| {
                ui.strong("Update");
            });
            title.on_hover_text(UPDATE);
            for (at, (letter, _, name)) in SHOWN.into_iter().enumerate() {
                if at == DIRECTIONS {
                    let (_, title) = header.col(|ui| glyph(ui, SAMPLE));
                    title.on_hover_ui(|ui| about(ui, STICK));
                }
                let (_, title) = header.col(|ui| {
                    ui.strong(letter.to_string());
                });
                title.on_hover_ui(|ui| about(ui, &format!("{name}. {SWITCH}")));
            }
            let (_, title) = header.col(|ui| {
                ui.strong("Frame delta");
            });
            title.on_hover_ui(|ui| about(ui, DELTA));
        });
        table.body(|mut body| {
            // A drag that selects rows scrolls them while it holds the pointer above or
            // below them, and reaches the row at that edge. One that switches an action
            // stays with the rows in view: each row that it reaches is a change.
            if selecting {
                pointed.row = tables::dragged(body.ui_mut(), ROW + spacing, rows.len());
            }
            // Below the rows is the one that the game has read for its next update. The
            // table has its line also while there is none, so that no row moves when it
            // comes and goes: a row has its height from its cells.
            body.rows(ROW, rows.len() + 1, |mut row| {
                let index = row.index();
                let Some(input) = rows.get(index).copied().or(next) else {
                    (0..COLUMNS).for_each(|_| drop(row.col(|_| {})));
                    return;
                };
                let recorded = index < rows.len();
                row.set_selected(selected.as_ref().is_some_and(|rows| rows.contains(&index)));
                let struck = replaced.is_some_and(|first| index >= first);
                // The rows that a replay does not play are gray, as the one below them is, and so
                // are those that the next update replaces: a letter's stroke can hide their line.
                let opacity = if index < valid && !struck { 1.0 } else { GRAY };
                let here = states.iter().filter(|(_, row)| *row == index);
                let here = Vec::from_iter(here.map(|(slot, _)| slot.to_string()));
                let (_, cell) = row.col(|ui| {
                    if place == Some(index) {
                        ui.painter().rect_filled(ui.max_rect(), 0.0, PLACE);
                    } else {
                        ui.set_opacity(opacity);
                    }
                    let number = if recorded {
                        (index + 1).to_string()
                    } else {
                        "next".into()
                    };
                    let mut number = egui::RichText::new(number);
                    if out == Some(index) {
                        number = number.color(ui.visuals().warn_fg_color);
                    }
                    if struck {
                        number = number.strikethrough();
                    }
                    tables::number(ui, number, !recorded, &here);
                });
                if cell.double_clicked() && recorded {
                    pointed.double = Some(index);
                }
                if press.on(&cell) {
                    pointed.press = Some((index, Drag::Select));
                }
                // What the pointer shows on the number, for each mark of the row.
                let mut about = Vec::new();
                if out == Some(index) {
                    about.push(OUT_OF_STEP.to_owned());
                }
                if struck {
                    about.push(REPLACED.to_owned());
                }
                if !recorded {
                    about.push(NEXT.to_owned());
                }
                if let (Some(reason), true) = (reason, index >= valid) {
                    let update = valid + 1;
                    about.push(format!("A replay ends before update {update}: {reason}"));
                }
                tables::marks(cell, &here, &about);
                for (at, (letter, action, _)) in SHOWN.into_iter().enumerate() {
                    if at == DIRECTIONS {
                        let stick = stick_of(&input);
                        let (_, cell) = row.col(|ui| {
                            ui.set_opacity(opacity);
                            if let Some(stick) = stick {
                                glyph(ui, stick);
                            }
                        });
                        if press.on(&cell) {
                            pointed.press = Some((index, Drag::Select));
                        }
                        // The axes as the row has them, which a row without a direction
                        // has from the rows before it.
                        if let Axes::Stick(x, y) = input.axes {
                            cell.on_hover_ui(|ui| {
                                ui.label(format!("Stick: X {x}, Y {y}"));
                                if stick.is_none() {
                                    ui.label(AT_REST);
                                }
                            });
                        }
                    }
                    let on = input.actions & action != 0;
                    let (_, cell) = row.col(|ui| {
                        ui.set_opacity(opacity);
                        if on {
                            let letter = egui::RichText::new(letter.to_string()).strong();
                            ui.label(if struck {
                                letter.strikethrough()
                            } else {
                                letter
                            });
                        }
                    });
                    if press.on(&cell) {
                        let (on, last) = (!on, index);
                        pointed.press = Some((index, Drag::Switch { action, on, last }));
                    }
                }
                let (_, cell) = row.col(|ui| {
                    ui.set_opacity(opacity);
                    let mut delta = input.delta;
                    let field = egui::DragValue::new(&mut delta).update_while_editing(false);
                    let field = ui.add_enabled(recorded, field);
                    if field.changed() {
                        pointed.delta = Some((index, delta));
                    }
                    if struck {
                        let (line, stroke) =
                            (field.rect.x_range(), (1.0, ui.visuals().text_color()));
                        ui.painter().hline(line, field.rect.center().y, stroke);
                    }
                });
                // The middle of the space before this cell is its own, and no action's.
                if press.on(&cell) {
                    pointed.press = None;
                }
                if row.response().contains_pointer() {
                    pointed.row = Some(index);
                }
            });
        });
        pointed
    }

    /// The selected rows, from the first to the last.
    fn selected(&self) -> Option<RangeInclusive<usize>> {
        let (from, to) = self.selected?;
        Some(from.min(to)..=from.max(to))
    }

    /// Makes a change of the recording. A refused change leaves the recording as it is, and
    /// the editor says why until the next change.
    fn change(
        &mut self,
        replay: &mut Replay,
        change: impl FnOnce(&mut Recording) -> Result<(), String>,
    ) {
        let changed = replay.edit(change, self.edited);
        self.edited |= changed.is_ok();
        let refused = changed.err().map(|reason| capital(&reason));
        self.refused = refused.unwrap_or_default();
    }
}

/// The stick that the game reads in a row: the two axes of a controller's row with a
/// direction. Without a direction it reads none, whatever axes the row has from the rows
/// before it, and in a row of the keyboard it reads the directions.
fn stick_of(row: &Row) -> Option<(i32, i32)> {
    let [up, down, left, right, ..] = SHOWN.map(|(_, bit, _)| bit);
    match row.axes {
        Axes::Stick(x, y) if row.actions & (up | down | left | right) != 0 => Some((x, y)),
        _ => None,
    }
}

/// What the game's read of a stick gives for a stick at a place: each axis in steps of 256
/// within what a byte of the device gives, and no tilt within the dead zone on both axes.
fn read(x: f32, y: f32) -> (i32, i32) {
    let step = |axis: f32| ((axis / STEP).round() * STEP) as i32;
    let (x, y) = (step(x).clamp(-32768, 32512), step(y).clamp(-32512, 32768));
    if x.abs().max(y.abs()) > DEAD_ZONE {
        (x, y)
    } else {
        (0, 0)
    }
}

/// Draws a stick in a cell of the table, at the left of the cell as a letter is.
fn glyph(ui: &egui::Ui, stick: (i32, i32)) {
    let middle = ui.max_rect().left_center() + egui::vec2(RING + 0.5, 0.0);
    let color = ui.visuals().strong_text_color();
    draw(ui.painter(), middle, RING, Some(stick), color);
}

/// The action that a key of the window runs in the editor: `undo` for Ctrl with Z, and `redo`
/// for Ctrl with Y and for Ctrl with Shift and Z. A key that is held is one press.
fn typed(event: &egui::Event) -> Option<String> {
    let egui::Event::Key {
        key,
        pressed: true,
        repeat: false,
        modifiers,
        ..
    } = event
    else {
        return None;
    };
    let action = match (key, modifiers.shift) {
        (egui::Key::Z, false) => "undo",
        (egui::Key::Y, false) | (egui::Key::Z, true) => "redo",
        _ => return None,
    };
    (modifiers.ctrl && !modifiers.alt).then(|| action.into())
}

/// Draws the ring of a stick, which is full tilt, and for a stick the line from its middle
/// to where the stick is.
fn draw(
    painter: &egui::Painter,
    middle: egui::Pos2,
    radius: f32,
    stick: Option<(i32, i32)>,
    color: egui::Color32,
) {
    painter.circle_stroke(middle, radius, (1.0, color.gamma_multiply(FAINT)));
    if let Some((x, y)) = stick {
        // An axis at full tilt can be beyond the ring with the other.
        let tilt = egui::vec2(x as f32, -y as f32) / FULL;
        let end = middle + radius * tilt / tilt.length().max(1.0);
        painter.line_segment([middle, end], (1.5, color));
        painter.circle_filled(end, (radius / 8.0).max(1.5), color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tables::tests::{button, context, key, released};

    const JUMP: u16 = ACTIONS[4].1;

    /// The pointer is let go.
    fn release(editor: &mut Editor) {
        (editor.drag, editor.edited) = (None, false);
    }

    /// A frame in which the pointer is on a row, with what a press there begins.
    fn frame(editor: &mut Editor, replay: &mut Replay, row: usize, press: Option<Drag>) {
        quick(editor, replay, Some(row), press.map(|press| (row, press)));
    }

    /// A frame at whose end the pointer is on a row or on none, with a press in a row.
    fn quick(
        editor: &mut Editor,
        replay: &mut Replay,
        row: Option<usize>,
        press: Option<(usize, Drag)>,
    ) {
        let pointed = Pointed {
            row,
            press,
            ..Pointed::default()
        };
        editor.act(replay, pointed);
    }

    #[test]
    fn what_the_pointer_does_in_the_table() {
        let rows = "............. 1\n".repeat(8);
        let recording = Recording::parse(&(Recording::default().write() + &rows)).unwrap();
        let (editor, replay) = (&mut Editor::default(), &mut Replay::default());
        replay.open(recording, String::new());
        assert_eq!(replay.steps(), (0, 0));
        // The rows that have Jump.
        let jumps = |replay: &Replay| {
            let rows = replay.recording().rows.iter();
            String::from_iter(rows.map(|row| if row.actions == JUMP { 'J' } else { '.' }))
        };
        let jump = |on, last| {
            let action = JUMP;
            Some(Drag::Switch { action, on, last })
        };

        // A press on Jump switches it on in its row, and the drag in every row that the
        // pointer has passed, also between two frames. A row that has it keeps it.
        frame(editor, replay, 1, jump(true, 1));
        assert_eq!(jumps(replay), ".J......");
        frame(editor, replay, 5, None);
        frame(editor, replay, 3, None);
        assert_eq!(jumps(replay), ".JJJJJ..");
        // A press on a row that has Jump switches it off, and so does its drag upward.
        release(editor);
        frame(editor, replay, 4, jump(false, 4));
        frame(editor, replay, 2, None);
        assert_eq!(jumps(replay), ".J...J..");
        // Without a press the pointer changes nothing.
        release(editor);
        frame(editor, replay, 6, None);
        assert_eq!(jumps(replay), ".J...J..");
        // The rows of one press are one step of `Undo`, which the buttons count.
        assert_eq!(replay.steps(), (2, 0));
        for (redo, jumps_then) in [(false, ".JJJJJ.."), (false, "........"), (true, ".JJJJJ..")] {
            assert!(if redo { replay.redo() } else { replay.undo() });
            assert_eq!(jumps(replay), jumps_then);
        }
        assert_eq!(replay.steps(), (1, 1));
        assert!(replay.redo());
        assert_eq!(replay.steps(), (2, 0));
        // A press counts in its row when the pointer is on another row at the end of the
        // same frame, which the drag has then reached, and when it is on no row.
        release(editor);
        quick(editor, replay, Some(7), Some((6, jump(true, 6).unwrap())));
        assert_eq!(jumps(replay), ".J...JJJ");
        release(editor);
        quick(editor, replay, None, Some((7, jump(false, 7).unwrap())));
        quick(editor, replay, Some(8), None);
        assert_eq!(jumps(replay), ".J...JJ.");
        release(editor);
        quick(editor, replay, Some(8), Some((6, jump(false, 6).unwrap())));
        assert_eq!(jumps(replay), ".J...J..");

        // A press on a number selects its row, and the drag the rows up to the pointer.
        frame(editor, replay, 6, Some(Drag::Select));
        frame(editor, replay, 3, None);
        assert_eq!(editor.selected(), Some(3..=6));
        // So it does when the pointer has reached another row in the frame of the press.
        release(editor);
        quick(editor, replay, Some(5), Some((1, Drag::Select)));
        assert_eq!(editor.selected(), Some(1..=5));
        release(editor);
        quick(editor, replay, None, Some((6, Drag::Select)));
        frame(editor, replay, 3, None);
        assert_eq!(editor.selected(), Some(3..=6));
        // Below the rows is the one that the game has read for its next update, which is
        // none to select: a drag that reaches it and a press on it change nothing.
        frame(editor, replay, 8, None);
        release(editor);
        frame(editor, replay, 8, Some(Drag::Select));
        assert_eq!(editor.selected(), Some(3..=6));
        // A press on the one selected row takes the selection away.
        release(editor);
        frame(editor, replay, 2, Some(Drag::Select));
        assert_eq!(editor.selected(), Some(2..=2));
        frame(editor, replay, 2, Some(Drag::Select));
        assert_eq!(editor.selected(), None);
        // A double click selects its row, also in the frame of its second press.
        let (row, press, double) = (Some(2), Some((2, Drag::Select)), Some(2));
        for press in [press, None, press] {
            let pointed = Pointed {
                row,
                press,
                double,
                ..Pointed::default()
            };
            editor.act(replay, pointed);
            assert_eq!(editor.selected(), Some(2..=2));
        }

        // A frame delta that the test of a row refuses leaves the row as it is.
        let mut delta = |delta| {
            let delta = Some((7, delta));
            let pointed = Pointed {
                delta,
                ..Pointed::default()
            };
            editor.act(replay, pointed);
            (replay.recording().rows[7].delta, editor.refused.clone())
        };
        let refused = "Update 8: a frame delta of 5, which must be 1 to 4";
        assert_eq!(delta(5), (1, refused.into()));
        assert_eq!(delta(4), (4, String::new()));

        // `Insert` adds its number of rows before the first selected row, or after the last
        // row without a selection. They are selected, and the table shows the first.
        (editor.count, editor.selected) = (3, Some((6, 2)));
        editor.insert(replay);
        assert_eq!(jumps(replay), ".J......J..");
        assert_eq!((editor.selected(), editor.show), (Some(2..=4), Some(2)));
        (editor.count, editor.selected) = (2, None);
        editor.insert(replay);
        assert_eq!(replay.recording().rows.len(), 13);
        assert_eq!((editor.selected(), editor.show), (Some(11..=12), Some(11)));
    }

    /// A frame of a window of 460 by 400 points that draws the editor, with these events.
    /// Returns the numbers of the rows that the table shows, each with its place.
    fn drawn(
        ctx: &egui::Context,
        editor: &mut Editor,
        replay: &mut Replay,
        events: Vec<egui::Event>,
    ) -> Vec<(usize, egui::Pos2)> {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(460.0, 400.0));
        let input = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| editor.ui(ui, replay, &mut Vec::new()));
        // A number is the first text of its row, which ends where its column ends. The
        // rows are cut where the table ends, and not where the window does.
        let mut numbers = Vec::new();
        for clipped in &output.shapes {
            if let egui::Shape::Text(text) = &clipped.shape
                && let Ok(number) = text.galley.text().parse::<usize>()
                && clipped.clip_rect != screen
            {
                let at = egui::Rect::from_min_size(text.pos, text.galley.size());
                if at.right() < NUMBER + 10.0 && clipped.clip_rect.contains(at.center()) {
                    numbers.push((number, at.center()));
                }
            }
        }
        output.drop_without_applying_deltas();
        numbers
    }

    #[test]
    fn the_arrow_keys_and_a_drag_beyond_the_rows_in_the_drawn_table() {
        let rows = "............. 1\n".repeat(300);
        let recording = Recording::parse(&(Recording::default().write() + &rows)).unwrap();
        let (editor, replay) = (&mut Editor::default(), &mut Replay::default());
        replay.open(recording, String::new());
        let ctx = context();
        let mut frame = |editor: &mut Editor, events| drawn(&ctx, editor, replay, events);
        let down = key(egui::Key::ArrowDown, egui::Modifiers::NONE);
        // Where the number of an update is in a frame, and the first and the last number
        // that the frame shows.
        let at = |shown: &[(usize, egui::Pos2)], update| {
            let found = shown.iter().find(|(number, _)| *number == update);
            found.unwrap_or_else(|| panic!("no update {update}")).1
        };
        let ends = |shown: &[(usize, egui::Pos2)]| {
            let numbers = shown.iter().map(|(number, _)| *number);
            (numbers.clone().min().unwrap(), numbers.max().unwrap())
        };

        // The table shows its first rows. A click on a number selects its row, and the
        // down arrow the row after it.
        frame(editor, Vec::new());
        let shown = frame(editor, Vec::new());
        let (first, last) = ends(&shown);
        assert!(first == 1 && (10..20).contains(&last), "{first} to {last}");
        let five = at(&shown, 5);
        // Each half of the gap between two numbers belongs to the nearer row.
        let middle = five.lerp(at(&shown, 6), 0.5);
        for (dy, row) in [(-1.0, 4), (1.0, 5)] {
            let pos = middle + egui::vec2(0.0, dy);
            frame(editor, vec![button(pos, true)]);
            frame(editor, vec![button(pos, false)]);
            assert_eq!(editor.selected(), Some(row..=row));
        }
        frame(editor, vec![button(five, true)]);
        frame(editor, vec![button(five, false)]);
        frame(editor, vec![down.clone()]);
        assert_eq!(editor.selected(), Some(5..=5));
        // A key that takes the selection out of view scrolls the table by as much as
        // brings the row back: it is the last one in view.
        frame(editor, vec![down; last - 5]);
        assert_eq!(editor.selected(), Some(last..=last));
        let shown = frame(editor, Vec::new());
        assert_eq!(ends(&shown), (first + 1, last + 1));

        // A drag from a number selects the rows up to the pointer. Held below the rows,
        // the pointer scrolls them, and the selection reaches the last row in view.
        let (three, below) = (at(&shown, 3), egui::pos2(200.0, 450.0));
        frame(editor, vec![button(three, true)]);
        frame(editor, vec![egui::Event::PointerMoved(below)]);
        (0..30).for_each(|_| drop(frame(editor, Vec::new())));
        let (from, reached) = editor.selected.unwrap();
        let shown = frame(editor, Vec::new());
        let (top, bottom) = ends(&shown);
        assert!(top > 20 && bottom - top >= last - 2, "{top} to {bottom}");
        // The next frame has the row that the drag reached at its end, whole or in part.
        assert!(
            from == 2 && [bottom - 1, bottom].contains(&reached),
            "{reached}"
        );
        frame(editor, vec![button(below, false)]);
        // A drag that switches an action scrolls nothing there, and changes no row.
        let shown = frame(editor, Vec::new());
        let top = ends(&shown).0;
        frame(editor, vec![button(at(&shown, top + 3), true)]);
        let (action, on) = (JUMP, true);
        editor.drag = Some(Drag::Switch {
            action,
            on,
            last: top + 2,
        });
        frame(editor, vec![egui::Event::PointerMoved(below)]);
        let still = (0..5).fold(Vec::new(), |_, _| frame(editor, Vec::new()));
        assert_eq!(ends(&still), ends(&shown));
        frame(editor, vec![button(below, false)]);
        assert_eq!(replay.steps(), (0, 0));
    }

    #[test]
    fn the_keys_of_undo_and_redo() {
        use egui::Key::{A, Y, Z};
        let key = |key, modifiers, repeat| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers,
        };
        let (ctrl, shift) = (egui::Modifiers::CTRL, egui::Modifiers::SHIFT);
        let (alt, none) = (egui::Modifiers::ALT, egui::Modifiers::NONE);
        assert_eq!(typed(&key(Z, ctrl, false)).as_deref(), Some("undo"));
        assert_eq!(typed(&key(Y, ctrl, false)).as_deref(), Some("redo"));
        assert_eq!(typed(&key(Z, ctrl | shift, false)).as_deref(), Some("redo"));
        // A key that is held is one press. The two letters alone, with Alt, and another
        // letter with Ctrl are no keys of the editor.
        let others = [
            key(Z, ctrl, true),
            key(Z, none, false),
            key(Y, shift, false),
            key(Z, ctrl | alt, false),
            key(Y, ctrl | shift, false),
            key(A, ctrl, false),
        ];
        assert!(others.iter().all(|event| typed(event).is_none()));
        assert_eq!(typed(&released(Z, ctrl)), None);
    }

    #[test]
    fn the_stick_that_the_game_reads_at_a_place() {
        // Each axis in steps of 256, within what a byte gives it.
        assert_eq!(read(12900.0, -20000.0), (12800, -19968));
        assert_eq!(read(40000.0, -40000.0), (32512, -32512));
        assert_eq!(read(-40000.0, 40000.0), (-32768, 32768));
        // No tilt within the dead zone on both axes, which ends between two steps.
        assert_eq!(read(11100.0, -11100.0), (0, 0));
        assert_eq!(read(11200.0, 5000.0), (11264, 5120));
        assert_eq!(read(0.0, -11264.0), (0, -11264));
    }

    #[test]
    fn the_stick_that_the_game_reads_in_a_row() {
        // Rows as a controller gave them: the stick tilted while the D-pad adds Up, the
        // D-pad alone, the row after it was let go, which keeps its axes, and a row of
        // the keyboard.
        let rows = [
            "U..R.F.....C. 1 s11520,-1792",
            "...R......... 1 s32768,0",
            "............. 1 s32768,0",
            "U..R......... 2",
        ];
        let text = Recording::default().write() + &rows.join("\n");
        let recording = Recording::parse(&text).unwrap();
        let read = Vec::from_iter(recording.rows.iter().map(stick_of));
        assert_eq!(read, [Some((11520, -1792)), Some((32768, 0)), None, None]);
    }

    #[test]
    fn the_stick_of_the_selected_rows() {
        let row = "............. 1 =1,2,3,4\n";
        let rows = row.repeat(2) + "U............ 1 s0,32768 =1,2,3,4\n" + &row.repeat(3);
        let mut recording = Recording::parse(&(Recording::default().write() + &rows)).unwrap();
        // The action Menu, which a row of a recorded visit can have.
        recording.rows[5].actions = 0x0008;
        let (editor, replay) = (&mut Editor::default(), &mut Replay::default());
        replay.open(recording, String::new());
        let rows = |replay: &Replay| {
            let rows = replay.recording().rows.iter();
            Vec::from_iter(rows.map(|row| (row.actions, row.axes, row.checks.is_some())))
        };
        let (up, left) = (ACTIONS[0].1, ACTIONS[2].1);

        // Without a selection nothing changes, and neither do rows that are what they are
        // to be: they keep their check values.
        let before = rows(replay);
        editor.set_stick(replay, Some((0, 32768)));
        editor.selected = Some((2, 2));
        editor.set_stick(replay, Some((0, 32768)));
        editor.selected = Some((0, 1));
        editor.set_stick(replay, None);
        assert_eq!(rows(replay), before);
        // Every selected row gets the stick, with the directions of the game's read.
        editor.selected = Some((3, 1));
        editor.set_stick(replay, Some((-32768, 12800)));
        let stick = (up | left, Axes::Stick(-32768, 12800), false);
        assert_eq!(rows(replay)[..4], [before[0], stick, stick, stick]);
        // The game reads the stick of a row with a direction, and none at rest.
        assert_eq!(stick_of(&replay.recording().rows[1]), Some((-32768, 12800)));
        editor.set_stick(replay, Some((0, 0)));
        assert_eq!(rows(replay)[1], (0, Axes::Stick(0, 0), false));
        assert_eq!(stick_of(&replay.recording().rows[1]), None);
        // Rows of the keyboard keep the directions that their stick gave.
        editor.set_stick(replay, Some((-32768, 12800)));
        editor.set_stick(replay, None);
        assert_eq!(rows(replay)[1..4], [(up | left, Axes::Rule, false); 3]);
        assert_eq!(stick_of(&replay.recording().rows[1]), None);

        // A row that the test refuses keeps the change from every row of the run.
        let before = rows(replay);
        editor.selected = Some((4, 5));
        editor.set_stick(replay, Some((0, 32768)));
        assert_eq!(rows(replay), before);
        let refused = "Update 6: the action Menu, which opens the game's pause menu";
        assert_eq!(editor.refused, refused);
    }
}
