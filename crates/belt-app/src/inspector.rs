//! The struct inspector: shows the value at a symbol or an address as a tree of named parts,
//! and writes and freezes the scalars in it. The two values panels draw their values with the
//! same tree, in its dense form.

use std::collections::BTreeSet;

use belt_data::{BitKind, BitStatus, FlagSet, TypeRef};
use belt_protocol::Request;
use eframe::egui;
use eframe::egui::collapsing_header::CollapsingState;
use serde::{Deserialize, Serialize};

use crate::cli::held;
use crate::memory::Memory;
use crate::model::{About, Model, integer, names, store};
use crate::shell::{self, Panel, Shared};

/// A longer array shows its first elements. Laying out all of a long one stalls the window.
const MAX_ELEMENTS: usize = 1000;
const EDIT_WIDTH: f32 = 100.0;
/// The least width of a column of numbers in the dense form.
const COLUMN: f32 = 200.0;
/// What the pointer on a bit line adds while a write of the value would not be exact.
const HOLD_HINT: &str =
    "\nTo change it, freeze the value with the box in front of its name, or hold the game";
/// What the pointer adds on a line that takes no change because of its hazard.
const READ_ONLY_HINT: &str =
    "Read-only in this panel: the struct inspector and the write command take every place";
/// The button that shows the bytes of a value in the hex view.
const VIEW: &str = "View in hex";

/// What the struct inspector keeps between runs. A panel has it as `shared.kept.inspector`.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// What to show, as typed: the arguments of the `read` command that prints values.
    pub place: String,
    /// The places of the lines that are open.
    open: BTreeSet<String>,
}

#[derive(Default)]
pub struct Inspector {
    /// The scalar that the user is typing a new value for.
    edit: Option<Edit>,
}

/// A new value that the user is typing for a scalar. Its panel keeps it between frames.
pub struct Edit {
    /// The line of the scalar. A place that is shown twice has two.
    line: egui::Id,
    text: String,
}

/// What the tree is drawn from.
pub struct Tree<'a> {
    pub model: &'a Model,
    pub memory: &'a Memory,
    /// The edit as the last frame left it, until the line of its scalar takes it.
    edit: Option<Edit>,
    /// The edit as this frame leaves it.
    next: Option<Edit>,
    /// The places of the lines that are open, which its panel keeps between runs.
    open: &'a mut BTreeSet<String>,
    /// What `View in hex` was clicked for: the address and the size of a value.
    hex: Option<(u32, u32)>,
    /// Whether the tree has the dense form of the values panels: a number stands in a
    /// column, without the word of its unit, every other line is cut at the panel's edge,
    /// and a value with a hazard has no freeze box and takes no change.
    dense: bool,
    /// In the dense form: where the lines of the list end, the columns that the last row of
    /// numbers has left, the last one first, and where the cursor of its `ui` was after its
    /// last number.
    right: f32,
    free: Vec<egui::Rect>,
    end: egui::Pos2,
}

/// A value of the tree.
#[derive(Clone, Copy)]
struct Item<'a> {
    label: &'a str,
    /// Its path, as the command line takes it.
    place: &'a str,
    ty: &'a TypeRef,
    address: u32,
    /// As of the last read, if that has them.
    bytes: Option<&'a [u8]>,
    about: About<'a>,
}

impl Inspector {
    pub fn ui(&mut self, ui: &mut egui::Ui, shared: &mut Shared<'_>) {
        let (model, memory) = (shared.model, shared.memory);
        let Kept { place, open } = &mut shared.kept.inspector;
        // The button is drawn before the field. It is grey unless the field names a value.
        let mut words = place.split_whitespace();
        let first = words.next();
        let names = first.is_some_and(|name| model.typed(name, words.next()).is_ok());
        let field = |ui: &mut egui::Ui| {
            let field = egui::TextEdit::singleline(place).desired_width(f32::INFINITY);
            ui.add(field.hint_text("symbol, or address and type"));
        };
        let button = |ui: &mut egui::Ui| ui.add_enabled(names, egui::Button::new(VIEW)).clicked();
        let (_, view) = egui::Sides::new().shrink_left().show(ui, field, button);
        // An edit ends when no line takes it, because its scalar is not shown.
        let mut tree = Tree::new(model, memory, self.edit.take(), open);
        let mut words = place.split_whitespace();
        let Some(name) = words.next() else { return };
        let (address, ty) = match model.typed(name, words.next()) {
            Ok(value) => value,
            Err(error) => {
                ui.label(error);
                return;
            }
        };
        if view {
            tree.hex = Some((address, model.size(&ty)));
        }
        let list = shell::scroll().hscroll(true).auto_shrink(false);
        list.show(ui, |ui| {
            let about = model.about(name);
            // An array starts with its header, which has the text of a `char` array.
            if let TypeRef::Array { .. } = ty {
                tree.show(ui, name, name, address, &ty, about);
            } else {
                let item = Item {
                    label: name,
                    place: name,
                    ty: &ty,
                    address,
                    bytes: tree.read(ui, address, &ty),
                    about,
                };
                tree.content(ui, item);
            }
        });
        self.edit = tree.next;
        if let Some((address, size)) = tree.hex {
            shared.kept.hex.show(address, size);
            *shared.front = Some(Panel::Hex);
        }
    }
}

impl<'a> Tree<'a> {
    /// The tree of one frame of the struct inspector, with the edit of its panel as the last
    /// frame left it and the open lines that the panel keeps.
    fn new(
        model: &'a Model,
        memory: &'a Memory,
        edit: Option<Edit>,
        open: &'a mut BTreeSet<String>,
    ) -> Self {
        Self {
            model,
            memory,
            edit,
            next: None,
            open,
            hex: None,
            dense: false,
            right: 0.0,
            free: Vec::new(),
            end: egui::Pos2::ZERO,
        }
    }

    /// Draws the list of a values panel, which scrolls up and down: `add` shows its lines
    /// with the tree in its dense form. A line takes 20 pixels and is cut at the panel's
    /// edge. `edit` is the edit of the panel, and `open` has the open lines that it keeps.
    pub fn dense(
        ui: &mut egui::Ui,
        model: &'a Model,
        memory: &'a Memory,
        edit: &mut Option<Edit>,
        open: &'a mut BTreeSet<String>,
        add: impl FnOnce(&mut egui::Ui, &mut Self),
    ) {
        let list = shell::scroll().auto_shrink(false);
        list.show(ui, |ui| {
            let style = ui.style_mut();
            style.wrap_mode = Some(egui::TextWrapMode::Truncate);
            style.spacing.interact_size.y = 18.0;
            style.spacing.item_spacing = egui::vec2(6.0, 2.0);
            style.spacing.button_padding = egui::vec2(4.0, 1.0);
            // An edit ends when no line takes it, because its scalar is not shown.
            let mut tree = Self::new(model, memory, edit.take(), open);
            // The text of a header is not cut, and a longer one makes the list wider.
            (tree.dense, tree.right) = (true, ui.max_rect().right());
            add(ui, &mut tree);
            *edit = tree.next;
        });
    }

    /// Shows the value at a place under a label: a scalar as a line, anything else as a
    /// header that opens. Returns the line or the header.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        label: &str,
        place: &str,
        address: u32,
        ty: &TypeRef,
        about: About<'_>,
    ) -> egui::Response {
        let item = Item {
            label,
            place,
            ty,
            address,
            bytes: self.read(ui, address, ty),
            about,
        };
        self.node(ui, item)
    }

    /// Shows a number that its panel computed, where the dense form has the number of a
    /// value. It has no freeze box and takes no change.
    pub fn number(&mut self, ui: &mut egui::Ui, label: &str, number: &str) -> egui::Response {
        let head = |ui: &mut egui::Ui| name(ui, label);
        let tail = |_: &mut Self, ui: &mut egui::Ui| {
            let color = ui.visuals().widgets.inactive.text_color();
            fixed(ui, egui::RichText::new(number).color(color));
        };
        self.cell(ui, head, tail).response
    }

    /// Shows a number that its panel computed from the value at an address, where the dense
    /// form has the number of a value. Its box freezes the value at these bytes, or is grey
    /// with the reason why the value cannot be frozen as it is, and its edit writes there
    /// what `encode` makes of the typed text.
    pub fn derived(
        &mut self,
        ui: &mut egui::Ui,
        label: &str,
        number: &str,
        address: u32,
        bytes: Result<&[u8], &str>,
        encode: impl Fn(&str) -> Result<Vec<u8>, String>,
    ) -> egui::Response {
        let memory = self.memory;
        let head = |ui: &mut egui::Ui| freeze_box(ui, memory, address, bytes, label);
        let tail =
            |tree: &mut Self, ui: &mut egui::Ui| tree.edit(ui, label, address, number, encode);
        self.cell(ui, head, tail).response
    }

    /// Shows a line for what has no value: its label, and in grey why. The pointer on it shows
    /// the whole line, which the panel's edge can cut.
    pub fn missing(&mut self, ui: &mut egui::Ui, label: &str, reason: &str) -> egui::Response {
        let line = |ui: &mut egui::Ui| {
            name(ui, label);
            text(ui, egui::RichText::new(reason).weak());
        };
        let line = ui.horizontal(line).response;
        line.on_hover_text(format!("{label} {reason}"))
    }

    /// The bytes of a value as of the last read. Says why if they cannot be read.
    fn read(&self, ui: &mut egui::Ui, address: u32, ty: &TypeRef) -> Option<&'a [u8]> {
        let bytes = self.memory.get(address, self.model.size(ty));
        // The reason is empty while the bytes are on their way.
        if let Err(reason) = bytes
            && !reason.is_empty()
        {
            ui.label(reason);
        }
        bytes.ok()
    }

    /// Whether a value takes no change because of its hazard, as in the values panels.
    fn read_only(&self, about: About<'_>) -> bool {
        self.dense && about.hazard.is_some()
    }

    /// Shows the parts of a value, or the value itself if it has none.
    fn content(&mut self, ui: &mut egui::Ui, item: Item<'_>) {
        let model = self.model;
        let mut parts = model.parts(item.ty).peekable();
        if parts.peek().is_none() {
            self.node(ui, item);
            return;
        }
        for (step, range, part) in parts.take(MAX_ELEMENTS) {
            let place = format!("{}{step}", item.place);
            let part = Item {
                label: step.trim_start_matches('.'),
                place: &place,
                ty: part,
                // A typed address or a stale pointer can lie at the end of the address space.
                address: item.address.wrapping_add(range.start as u32),
                bytes: item.bytes.and_then(|bytes| bytes.get(range)),
                about: model.part(item.about, item.ty, &step),
            };
            self.node(ui, part);
        }
        if let TypeRef::Array { length, .. } = item.ty
            && *length as usize > MAX_ELEMENTS
        {
            ui.label(format!("{MAX_ELEMENTS} of {length} elements"));
        }
    }

    /// Shows one value: a scalar as a line, anything else as a header that opens. A struct or
    /// an array opens to its parts, and a pointer to what it points at. The line of a flag
    /// value has an arrow that opens its bits. What opens is open while its place is among
    /// the open lines of the panel. The pointer on the line or the header shows the place of
    /// the value and what the values files say about it, and in the struct inspector a
    /// click with the secondary button has `View in hex`.
    fn node(&mut self, ui: &mut egui::Ui, item: Item<'_>) -> egui::Response {
        let (model, memory) = (self.model, self.memory);
        let Item {
            label,
            ty,
            bytes,
            about,
            ..
        } = item;
        let value = bytes.map(|bytes| model.value(ty, bytes));
        let value = value.filter(|value| !value.is_empty());
        let mut named = format!("{label}{}", about.mark());
        let mut whole = named.clone();
        if let Some(value) = &value {
            // The dense form has no equals sign: a number is at the other end of its column.
            if !self.dense {
                named += " =";
            }
            whole = format!("{named} {value}");
        }
        let open = self.open.contains(item.place);
        // Whether the arrow of a flag value was clicked. A header takes its click itself.
        let mut arrow = false;
        // The label identifies the header, because the text changes with the value.
        let header = || {
            egui::CollapsingHeader::new(&whole)
                .id_salt(label)
                .open(Some(open))
        };
        let response = match (ty, bytes) {
            (TypeRef::Pointer { pointer }, Some(bytes))
                if integer(bytes, false) != 0 && model.size(pointer) != 0 =>
            {
                let address = integer(bytes, false) as u32;
                let pointee = |ui: &mut egui::Ui| {
                    let target = Item {
                        label: "*",
                        place: &format!("{address:#010X}"),
                        ty: pointer,
                        address,
                        bytes: self.read(ui, address, pointer),
                        about: About::default(),
                    };
                    self.content(ui, target);
                };
                header().show(ui, pointee).header_response
            }
            _ if model.parts(ty).next().is_some() => {
                let parts = |ui: &mut egui::Ui| self.content(ui, item);
                header().show(ui, parts).header_response
            }
            _ => {
                let read_only = self.read_only(about);
                // The bytes of a value that takes a change.
                let change = bytes.filter(|_| value.is_some() && !read_only);
                let head = |ui: &mut egui::Ui| match change {
                    Some(bytes) => freeze_box(ui, memory, item.address, Ok(bytes), &named),
                    None => name(ui, &named),
                };
                let flags = model.flags(ty).zip(bytes);
                // In the dense form a number is in a column, and any other line is whole.
                let number = self.dense && flags.is_none();
                let encode = |text: &str| model.encode(ty, text);
                let tail = |tree: &mut Self, ui: &mut egui::Ui| match &value {
                    Some(value) if change.is_some() => {
                        tree.edit(ui, label, item.address, value, encode);
                    }
                    Some(value) if number => fixed(ui, value.into()),
                    Some(value) => text(ui, value),
                    None => {}
                };
                if number {
                    self.cell(ui, head, tail).response
                } else {
                    let line = |ui: &mut egui::Ui| {
                        head(ui);
                        tail(self, ui);
                        if let (Some(unit), Some(_), false) = (about.unit, &value, self.dense) {
                            ui.weak(unit.name());
                        }
                        if read_only {
                            text(ui, egui::RichText::new("read-only").weak());
                        }
                    };
                    match flags {
                        Some((set, bytes)) => {
                            let id = ui.make_persistent_id(label);
                            let mut state =
                                CollapsingState::load_with_default_open(ui.ctx(), id, open);
                            state.set_open(open);
                            let shown = state.show_header(ui, line);
                            arrow = shown.is_open() != open;
                            let (_, line, _) = shown.body(|ui| self.bits(ui, set, item, bytes));
                            line.response
                        }
                        None => ui.horizontal(line).response,
                    }
                }
            }
        };
        if arrow || response.clicked() {
            toggle(self.open, item.place);
        }
        if !self.dense {
            response.container_context_menu(|ui| {
                if ui.button(VIEW).clicked() {
                    self.hex = Some((item.address, model.size(ty)));
                }
            });
        }
        response.on_hover_ui(|ui| {
            ui.set_max_width(ui.spacing().tooltip_width);
            // The panel's edge can cut a line of the dense form.
            if self.dense {
                ui.label(&whole);
            }
            ui.label(item.place);
            if let Some(unit) = about.unit {
                ui.label(format!("{}: {}", unit.name(), unit.description()));
            }
            if let Some(note) = about.note {
                ui.label(note);
            }
            if !about.mark().is_empty() {
                ui.label("?: no run and no other tool has confirmed this note");
            }
            if let Some(hazard) = about.hazard {
                ui.colored_label(ui.visuals().warn_fg_color, hazard);
            }
            if self.read_only(about) {
                ui.label(READ_ONLY_HINT);
            }
        })
    }

    /// Shows the value of a scalar. A click on it puts a text field in its place, and Enter
    /// writes to the address what `encode` makes of the text that was typed there.
    fn edit(
        &mut self,
        ui: &mut egui::Ui,
        label: &str,
        address: u32,
        value: &str,
        encode: impl Fn(&str) -> Result<Vec<u8>, String>,
    ) {
        let line = ui.make_persistent_id(label);
        let Some(mut edit) = self.edit.take_if(|edit| edit.line == line) else {
            if ui.selectable_label(false, value).clicked() {
                let text = String::new();
                self.next = Some(Edit { line, text });
            }
            return;
        };
        let field = egui::TextEdit::singleline(&mut edit.text).desired_width(EDIT_WIDTH);
        let field = ui.add(field.hint_text(value.to_owned()));
        let typed = encode(&edit.text);
        // The reason is shown under the field: a column of the dense form has no room for it.
        if let Err(error) = &typed
            && !edit.text.is_empty()
        {
            field.show_tooltip_text(error);
        }
        if !field.lost_focus() {
            field.request_focus();
            self.next = Some(edit);
        } else if let Ok(bytes) = typed
            && ui.input(|input| input.key_pressed(egui::Key::Enter))
        {
            // A frozen value stays frozen, at what was typed.
            let freeze = self.memory.frozen.contains_key(&address);
            let ranges = vec![(address, bytes)];
            self.memory.send(Request::Write { ranges, freeze });
        }
    }

    /// Shows the bits of a flag value: a box for each named bit, a number for each name of
    /// several bits, and a line for the bits without a name. A change writes the whole
    /// value, so the boxes and numbers take one only while that write is exact: while the
    /// game is held, when the last read is what memory holds, and while the value is
    /// frozen, when they show the frozen bytes.
    fn bits(&mut self, ui: &mut egui::Ui, set: &FlagSet, item: Item<'_>, bytes: &[u8]) {
        let memory = self.memory;
        let frozen = memory.frozen.get(&item.address);
        let frozen = frozen.filter(|frozen| frozen.len() == bytes.len());
        let read_only = self.read_only(item.about);
        let enabled = !read_only && (frozen.is_some() || memory.status.is_some_and(held));
        let hint = if enabled || read_only { "" } else { HOLD_HINT };
        let bytes = frozen.map_or(bytes, Vec::as_slice);
        let (value, digits) = (integer(bytes, false) as u32, 2 + 2 * bytes.len());
        // The bits of the value that the set has no name for.
        let mut unnamed = u32::MAX >> (32 - 8 * bytes.len());
        for (entry, label, mut number) in names(set, value) {
            unnamed &= !entry.mask;
            let limit = entry.mask >> entry.mask.trailing_zeros();
            let response = self.bit(ui, |ui| {
                if limit == 1 {
                    let mut ticked = number == 1;
                    let named = egui::Checkbox::new(&mut ticked, label.as_str());
                    let response = ui.add_enabled(enabled, named);
                    number = ticked.into();
                    response
                } else {
                    let field = egui::DragValue::new(&mut number).range(0..=limit);
                    let field = field.prefix(format!("{label}="));
                    ui.add_enabled(enabled, field.update_while_editing(false))
                }
            });
            if response.changed() {
                memory.send(Request::Write {
                    ranges: vec![(item.address, store(bytes, entry, number))],
                    freeze: frozen.is_some(),
                });
            }
            let kind = match entry.kind {
                Some(BitKind::Stored) => "The game keeps this bit until its code changes it",
                Some(BitKind::Recomputed) => "The game works this bit out again in every update",
                Some(BitKind::Input) => "The game reads this bit from the keys and buttons",
                Some(BitKind::Data) => "Loaded with the level or copied from a table",
                None => "",
            };
            let mut tip = format!("{:#0digits$X}: {kind}", entry.mask);
            if let Some(note) = &entry.note {
                tip += &format!("\n{note}");
            }
            if !entry.observed() {
                tip += "\n?: not observed in a run";
            }
            tip += hint;
            response.on_hover_text(&tip).on_disabled_hover_text(&tip);
        }
        if unnamed != 0 {
            let other = format!("other = {:#0digits$X}", value & unnamed);
            let other = self.bit(ui, |ui| ui.label(other));
            let entries = set.bits.iter().filter(|entry| entry.name.is_none());
            let notes = entries.map(|entry| {
                let status = match entry.status {
                    BitStatus::Unknown => "No meaning is known",
                    BitStatus::Unmasked => "No code uses these bits by themselves",
                    // The other statuses are those of names.
                    _ => "Nothing can set these bits",
                };
                let note = entry.note.as_deref().unwrap_or_default();
                format!("{:#0digits$X}: {status}. {note}", entry.mask)
            });
            other.on_hover_text(Vec::from_iter(notes).join("\n"));
        }
    }

    /// Shows a line of the bits of a flag value, which the dense form puts into a column.
    fn bit(
        &mut self,
        ui: &mut egui::Ui,
        add: impl FnOnce(&mut egui::Ui) -> egui::Response,
    ) -> egui::Response {
        if self.dense {
            self.cell(ui, add, |_, _| {}).inner
        } else {
            add(ui)
        }
    }

    /// Shows a number of the dense form in the next column of its row: `head` from the left,
    /// cut short where the column is too narrow for both, and `tail` whole at the right. A
    /// row has as many columns as it is wide.
    fn cell<R>(
        &mut self,
        ui: &mut egui::Ui,
        head: impl FnOnce(&mut egui::Ui) -> R,
        tail: impl FnOnce(&mut Self, &mut egui::Ui),
    ) -> egui::InnerResponse<R> {
        // A row goes on while nothing has followed its last number.
        let rect = match self.free.pop().filter(|_| ui.cursor().min == self.end) {
            Some(rect) => rect,
            None => {
                let mut first = ui.available_rect_before_wrap();
                first.max.x = self.right;
                let columns = (first.width() / COLUMN).floor().max(1.0);
                let width = first.width() / columns;
                // A column ends a little before the next one starts.
                first.set_width(width - 2.0 * ui.spacing().item_spacing.x);
                first.set_height(ui.spacing().interact_size.y);
                let column = |at: usize| first.translate(egui::vec2(at as f32 * width, 0.0));
                self.free = (1..columns as usize).rev().map(column).collect();
                first
            }
        };
        let cell = ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.set_min_size(rect.size());
            let sides = egui::Sides::new().shrink_left();
            sides.show(ui, head, |ui| tail(self, ui)).0
        });
        self.end = ui.cursor().min;
        cell
    }
}

/// Puts a name into a set, or takes it out if it is there: a click opens and closes what
/// the set has as open.
pub fn toggle(open: &mut BTreeSet<String>, name: &str) {
    if !open.remove(name) {
        open.insert(name.to_owned());
    }
}

/// Starts the line of a value that takes a change: with its freeze box, which is ticked
/// while the value is frozen, and with its name. The box freezes the value at these bytes.
/// With a reason in their place it is grey unless the value is frozen, and the pointer on
/// it shows the reason.
fn freeze_box(
    ui: &mut egui::Ui,
    memory: &Memory,
    address: u32,
    bytes: Result<&[u8], &str>,
    named: &str,
) {
    let mut frozen = memory.frozen.contains_key(&address);
    let enabled = frozen || bytes.is_ok();
    let frozen_box = ui.add_enabled(enabled, egui::Checkbox::new(&mut frozen, ""));
    let frozen_box = frozen_box.on_hover_text("Frozen");
    let frozen_box = frozen_box.on_disabled_hover_text(bytes.err().unwrap_or_default());
    if frozen_box.changed() {
        memory.send(match bytes {
            Ok(bytes) if frozen => Request::Write {
                ranges: vec![(address, bytes.to_vec())],
                freeze: true,
            },
            _ => Request::Unfreeze { address },
        });
    }
    // The name starts where the text of a header starts, an indent from the left.
    let spacing = ui.spacing();
    ui.add_space(spacing.indent - frozen_box.rect.width() - spacing.item_spacing.x);
    text(ui, named);
}

/// Starts a line that has no freeze box with its name, an indent from the left.
fn name(ui: &mut egui::Ui, named: &str) {
    ui.add_space(ui.spacing().indent);
    text(ui, named);
}

/// Shows a text of a line. Where the dense form cuts it short, the pointer shows the whole
/// line, and not this text alone.
fn text(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>) {
    ui.add(egui::Label::new(text).show_tooltip_when_elided(false));
}

/// Shows a number that takes no change, where the dense form has the number of a value:
/// as far from the end of its column as the text of a button.
fn fixed(ui: &mut egui::Ui, number: egui::RichText) {
    ui.add_space(ui.spacing().button_padding.x);
    text(ui, number);
}
