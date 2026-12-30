//! The All values panel: the groups of the values files as headers, and in an open group each
//! value under its label, drawn with the tree of the struct inspector in its dense form.

use std::collections::BTreeSet;

use belt_data::Readout;
use eframe::egui;
use serde::{Deserialize, Serialize};

use crate::common::{Readouts, show_readout};
use crate::inspector::{Edit, Tree, toggle};
use crate::model::Value;
use crate::shell::Shared;

/// What a values panel says when the text in its field finds nothing.
pub const NO_MATCH: &str = "No value has this text in its label or symbol";
/// The width of the button that empties a search field, which holds its `x`, and what the
/// pointer shows on it.
const X_WIDTH: f32 = 24.0;
const EMPTIES: &str = "Empties the field";

/// What the panel keeps between runs. A panel has it as `shared.kept.values`.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// Text that the label or the place of a value has to contain for the value to be listed.
    filter: String,
    /// The names of the groups that are open.
    groups: BTreeSet<String>,
    /// The places of the lines that are open.
    open: BTreeSet<String>,
}

#[derive(Default)]
pub struct Values {
    /// The scalar that the user is typing a new value for.
    edit: Option<Edit>,
    /// The readouts that a group lists behind its values.
    readouts: Readouts,
}

impl Values {
    pub fn ui(&mut self, ui: &mut egui::Ui, shared: &mut Shared<'_>) {
        let (model, memory, level) = (shared.model, shared.memory, shared.level);
        let Kept {
            filter,
            groups,
            open,
        } = &mut shared.kept.values;
        search(ui, filter, "filter by label or symbol");
        let filter = filter.trim().to_lowercase();
        let Self { edit, readouts } = self;
        Tree::dense(ui, model, memory, edit, open, |ui, tree| {
            let mut empty = true;
            for (name, values) in &model.groups {
                let mut values = values.iter().filter(|value| has(value, &filter)).peekable();
                let listed = |readout: &&Readout| readout.label.to_lowercase().contains(&filter);
                let mut computed = model.readouts(name).filter(listed).peekable();
                if values.peek().is_none() && computed.peek().is_none() {
                    continue;
                }
                empty = false;
                // A filter lists its groups open. They are other headers than the groups
                // without a filter, which are open while the user has them so.
                let filtered = !filter.is_empty();
                let header = egui::CollapsingHeader::new(name).id_salt((name, filtered));
                let header = if filtered {
                    header.default_open(true)
                } else {
                    header.open(Some(groups.contains(name)))
                };
                let group = header.show(ui, |ui| {
                    for value in values {
                        show(ui, tree, value);
                    }
                    for readout in computed {
                        show_readout(ui, tree, readouts, level, &mut None, readout);
                    }
                });
                if !filtered && group.header_response.clicked() {
                    toggle(groups, name);
                }
            }
            if empty {
                ui.weak(NO_MATCH);
            }
        });
    }
}

/// Shows a field for the text that values are searched by, as wide as the room that is left,
/// with `hint` in grey while it is empty. While it holds text, an `x` at its right end
/// empties it. Returns the field.
pub fn search(ui: &mut egui::Ui, text: &mut String, hint: &'static str) -> egui::Response {
    ui.horizontal(|ui| {
        // While the field holds text, it leaves the room of the button.
        let button = !text.is_empty();
        let mut width = ui.available_width();
        if button {
            width -= X_WIDTH + ui.spacing().item_spacing.x;
        }
        let field = egui::TextEdit::singleline(text).desired_width(width);
        let field = ui.add(field.hint_text(hint));
        let x = egui::Button::new("x").min_size(egui::vec2(X_WIDTH, 0.0));
        if button && ui.add(x).on_hover_text(EMPTIES).clicked() {
            text.clear();
            // The user types on.
            field.request_focus();
        }
        field
    })
    .inner
}

/// Whether the label or the place of a value has a text, which is in lower case, whatever
/// the case of their letters.
pub fn has(value: &Value, text: &str) -> bool {
    let has = |words: &str| words.to_lowercase().contains(text);
    has(&value.known.label) || has(&value.known.place)
}

/// Shows a value of a group with the tree, or as its label and the symbol that the build
/// lacks. Returns its line.
pub fn show(ui: &mut egui::Ui, tree: &mut Tree<'_>, value: &Value) -> egui::Response {
    let (known, about) = (&value.known, value.about());
    match &value.at {
        Ok((address, ty)) => tree.show(ui, &known.label, &known.place, *address, ty, about),
        Err(missing) => {
            let label = format!("{}{}", known.label, about.mark());
            tree.missing(ui, &label, missing)
        }
    }
}
