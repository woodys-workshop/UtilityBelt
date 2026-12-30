//! The Actors panel: the actors of the level in a table, the selection, and the buttons that
//! act on an actor.

use eframe::egui;
use egui_extras::{Column, TableBuilder};
use serde::{Deserialize, Serialize};

use crate::actions::{self, Ranges};
use crate::memory::Memory;
use crate::shell::{Panel, Shared};
use crate::tables;
use crate::world::{Actor, Level, Selection, creature_name};

const ACTORS: &str = "Toy2::g_levelActors";
/// The titles of the columns. Simple mode has the first four. The flags are last, because
/// their names make the widest column.
const TITLES: [&str; 8] = [
    "Slot", "Creature", "Phase", "Distance", "X", "Y", "Z", "Flags",
];
/// The heights of the line with the titles and of a row, without the space below them.
const HEADER: f32 = 20.0;
const ROW: f32 = 18.0;

/// What the panel keeps between runs. A panel has it as `shared.kept.actors`.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// Whether `Show inactive` is ticked in simple and in advanced mode, each `None` until
    /// the user changes the box.
    show_inactive: [Option<bool>; 2],
}

#[derive(Default)]
pub struct ActorTable {
    /// The row of the selected actor in the last frame.
    row: Option<usize>,
}

impl ActorTable {
    pub fn ui(&mut self, ui: &mut egui::Ui, shared: &mut Shared<'_>) {
        let level = match shared.level {
            Ok(level) => level,
            Err(reason) => {
                ui.label(reason);
                return;
            }
        };
        let (model, advanced, selection) = (shared.model, shared.advanced, *shared.selection);
        let selected = |actor: &Actor| selection == Selection::Actor(actor.slot);
        let actor = level.actors.iter().find(|actor| selected(actor));
        // The user's choice for the mode, or else what the mode starts with.
        let mode = usize::from(advanced);
        let mut inactive = shared.kept.actors.show_inactive[mode].unwrap_or(advanced);
        ui.horizontal_wrapped(|ui| {
            buttons(ui, shared, level, actor);
            if ui.checkbox(&mut inactive, "Show inactive").changed() {
                shared.kept.actors.show_inactive[mode] = Some(inactive);
            }
        });
        let (active, visible) = level.counts();
        ui.label(format!("{active} active, {visible} visible"));
        let actors = listed(level, inactive, selection);
        let mut row = actors.iter().position(|actor| selected(actor));
        // The arrow keys up and down select the actor of the row before and after.
        let keys = tables::keys(ui, actor.map(|actor| actor.slot));
        if let (Some(keys), Some(from)) = (keys, row) {
            let (_, to) = keys.moved((from, from), actors.len());
            (*shared.selection, row) = (Selection::Actor(actors[to].slot), Some(to));
        }
        let selection = *shared.selection;
        let selected = |actor: &Actor| selection == Selection::Actor(actor.slot);

        // Without these a cell wraps its text at the 100 points that a column starts with,
        // and the text of a row takes the click that selects the row.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        ui.style_mut().interaction.selectable_labels = false;
        let titles = &TITLES[..if advanced { 8 } else { 4 }];
        // The type of an actor's flags, which names their bits.
        let flags = model.typed(&format!("{ACTORS}[0].actorFlags"), None);
        // The rows get the height of those that fit whole, so that the panel's edge cuts
        // no row, and of one row where the area leaves less: the panel then scrolls. By
        // itself the table keeps them at least 200 points high.
        let spacing = ui.spacing().item_spacing.y;
        let rows = ((ui.available_height() - HEADER - spacing) / (ROW + spacing)).floor();
        // The last column has the rest of the width and is cut short there, so that the
        // table does not scroll sideways.
        let mut table = TableBuilder::new(ui)
            .striped(true)
            .sense(egui::Sense::click())
            .min_scrolled_height(ROW + spacing)
            .max_scroll_height(rows.max(1.0) * (ROW + spacing))
            .columns(Column::auto(), titles.len() - 1)
            .column(Column::remainder().clip(true));
        // An actor that was selected in another list or by another panel comes into view.
        if let Some(row) = row.filter(|_| row != self.row) {
            table = table.scroll_to_row(row, None);
        }
        self.row = row;
        let table = table.header(HEADER, |mut header| {
            for title in titles {
                header.col(|ui| {
                    ui.strong(*title);
                });
            }
        });
        table.body(|body| {
            body.rows(ROW, actors.len(), |mut row| {
                let actor = actors[row.index()];
                row.set_selected(selected(actor));
                let mut cell = |text: String| {
                    let text = egui::RichText::new(text);
                    row.col(|ui| {
                        // An actor that the game does not update is grey.
                        ui.label(if actor.active { text } else { text.weak() });
                    });
                };
                cell(actor.slot.to_string());
                cell(creature_name(model, actor.creature));
                cell(actor.phase.to_string());
                cell(distance(level.buzz.position, actor.position).to_string());
                if advanced {
                    for coordinate in actor.position {
                        cell(coordinate.to_string());
                    }
                    if let Ok((_, flags)) = &flags {
                        cell(model.value(flags, &actor.flags.to_le_bytes()));
                    }
                }
                if row.response().clicked() {
                    *shared.selection = if selected(actor) {
                        Selection::Nothing
                    } else {
                        Selection::Actor(actor.slot)
                    };
                }
            });
        });
    }
}

/// The actors that the panel lists: every slot in use if the inactive ones are shown, and
/// else the actors that the game updates and the selected one.
fn listed(level: &Level, inactive: bool, selection: Selection) -> Vec<&Actor> {
    let selected = |actor: &Actor| selection == Selection::Actor(actor.slot);
    let actors = level.actors.iter();
    let listed = actors.filter(|actor| inactive || actor.active || selected(actor));
    listed.collect()
}

/// Draws the buttons that act on an actor of the level: `Teleport here`, `Kill`, `Remove` or
/// `Bring back`, and in advanced mode `Inspect`. A button whose action does not apply is
/// grey, with the reason under the pointer, as each of them is without an actor. The panel
/// draws them for the selected actor, and so can any panel that shows one.
pub fn buttons(ui: &mut egui::Ui, shared: &mut Shared<'_>, level: &Level, actor: Option<&Actor>) {
    // What a button acts on, or why it is grey.
    let chosen = || actor.ok_or_else(|| "no actor is selected".to_owned());
    let act = |ui: &mut egui::Ui, label, action: fn(&Level, &Actor) -> Ranges| {
        let ranges = chosen().and_then(|actor| action(level, actor));
        if let Some(ranges) = button(ui, label, ranges) {
            shared.memory.write(ranges);
        }
    };
    let there = chosen().and_then(|actor| actions::teleport_to_actor(level, actor));
    let to = match actor.is_some_and(actions::collectible) {
        true => "Buzz goes to this collectible",
        false => "Buzz goes in front of this actor",
    };
    teleport(ui, shared.memory, to, there);
    act(ui, "Kill", actions::kill);
    if actor.is_some_and(Actor::removed) {
        act(ui, "Bring back", actions::bring_back);
    } else {
        act(ui, "Remove", actions::remove);
    }
    if shared.advanced
        && let Some(actor) = button(ui, "Inspect", chosen())
    {
        shared.kept.inspector.place = format!("{ACTORS}[{}]", actor.slot);
        *shared.front = Some(Panel::Inspector);
    }
}

/// The distance between two places in world units, of which each is 32 units.
fn distance(from: [i32; 3], to: [i32; 3]) -> i64 {
    let [x, y, z] = [0, 1, 2].map(|axis| f64::from(to[axis]) - f64::from(from[axis]));
    (x.hypot(y).hypot(z) / 32.0).round() as i64
}

/// The button `Teleport here`, under that name in every panel. It sends Buzz to an actor, a
/// pickup or a place, with the ranges of its action as one write, and the pointer on it
/// shows `to`, which says where he goes. It is grey as any `button` while the action does
/// not apply.
pub fn teleport(ui: &mut egui::Ui, memory: &Memory, to: &str, action: Ranges) {
    let response = ui.add_enabled(action.is_ok(), egui::Button::new("Teleport here"));
    match action {
        Ok(ranges) => {
            if response.on_hover_text(to).clicked() {
                memory.write(ranges);
            }
        }
        Err(reason) => {
            response.on_disabled_hover_text(reason);
        }
    }
}

/// A button that is grey while its action does not apply, with the reason under the
/// pointer. Returns what the action gave when the button is clicked.
pub fn button<T>(ui: &mut egui::Ui, label: &str, action: Result<T, String>) -> Option<T> {
    let response = ui.add_enabled(action.is_ok(), egui::Button::new(label));
    match action {
        Ok(value) => response.clicked().then_some(value),
        Err(reason) => {
            response.on_disabled_hover_text(reason);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::us;
    use crate::shell;
    use crate::shell::tests::Rest;
    use crate::tables::tests::{context, frame, key};
    use crate::world::tests::level;

    #[test]
    fn rows_and_counts() {
        // A sheep in slot 0, a robot that the game updates in slot 2, the boss in slot 5
        // and a removed robot in slot 63.
        let level = level();
        let slots = |inactive, selection| {
            let actors = listed(&level, inactive, selection);
            Vec::from_iter(actors.iter().map(|actor| actor.slot))
        };
        assert_eq!(slots(false, Selection::Nothing), [2]);
        assert_eq!(slots(false, Selection::Actor(63)), [2, 63]);
        assert_eq!(slots(false, Selection::Pickup(0)), [2]);
        assert_eq!(slots(true, Selection::Nothing), [0, 2, 5, 63]);

        assert_eq!(level.counts(), (1, 1));
        // An actor that the camera does not see is updated all the same, and one that the
        // game does not update can have kept `visible`.
        let mut unseen = level;
        unseen.actors[1].flags &= !1;
        unseen.actors[0].flags |= 1;
        assert_eq!(unseen.counts(), (1, 0));
    }

    #[test]
    fn a_row_of_advanced_mode_has_the_flags_of_its_actor() {
        let (model, level, memory) = (us(), Ok(level()), Memory::default());
        let (mut rest, mut kept, mut run) = (Rest::default(), shell::Kept::default(), Vec::new());
        let mut shared = rest.shared(&model, &memory, &level, &mut run, &mut kept);
        shared.advanced = true;
        // The texts of a frame of the panel.
        let draw = |ui: &mut egui::Ui| ActorTable::default().ui(ui, &mut shared);
        let output = context().run_ui(egui::RawInput::default(), draw);
        let texts = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        });
        let texts = Vec::from_iter(texts);
        output.drop_without_applying_deltas();
        // The last cell of a row has the flags of its actor with the names of their bits:
        // those of the boss in slot 5.
        let boss = "0x0180 touchable contact_damage";
        assert!(texts.iter().any(|text| text == boss), "{texts:?}");
    }

    #[test]
    fn the_arrow_keys_select_the_actor_of_the_row_before_and_after() {
        use egui::Key::{ArrowDown, ArrowUp};
        let (model, level, memory) = (us(), Ok(level()), Memory::default());
        let (mut rest, mut kept, mut run) = (Rest::default(), shell::Kept::default(), Vec::new());
        // The panel lists every slot in use: 0, 2, 5 and 63.
        kept.actors.show_inactive[0] = Some(true);
        let mut shared = rest.shared(&model, &memory, &level, &mut run, &mut kept);
        let (mut table, ctx) = (ActorTable::default(), context());
        // A frame of the panel in which these keys are pressed. Returns what is selected.
        let mut frame = |shared: &mut Shared<'_>, keys: &[egui::Key]| {
            let events = keys.iter().map(|&down| key(down, egui::Modifiers::NONE));
            frame(&ctx, events.collect(), |ui| table.ui(ui, shared));
            *shared.selection
        };
        // Without a selected actor a key selects none. The table has the keys from the
        // frame after the one in which an actor is selected.
        assert_eq!(frame(&mut shared, &[ArrowDown]), Selection::Nothing);
        *shared.selection = Selection::Actor(2);
        assert_eq!(frame(&mut shared, &[]), Selection::Actor(2));
        assert_eq!(frame(&mut shared, &[ArrowDown]), Selection::Actor(5));
        assert_eq!(
            frame(&mut shared, &[ArrowDown, ArrowDown]),
            Selection::Actor(63)
        );
        assert_eq!(frame(&mut shared, &[ArrowUp; 2]), Selection::Actor(2));
        assert_eq!(frame(&mut shared, &[ArrowUp; 2]), Selection::Actor(0));
        // A selected pickup is no row of the table.
        *shared.selection = Selection::Pickup(0);
        assert_eq!(frame(&mut shared, &[ArrowDown]), Selection::Pickup(0));
        // Without the inactive actors the table has the robot that the game updates, and
        // the sheep while it is selected: the robot is then the only row.
        shared.kept.actors.show_inactive[0] = Some(false);
        *shared.selection = Selection::Actor(0);
        assert_eq!(frame(&mut shared, &[]), Selection::Actor(0));
        assert_eq!(frame(&mut shared, &[ArrowDown]), Selection::Actor(2));
        assert_eq!(frame(&mut shared, &[ArrowUp]), Selection::Actor(2));
    }

    #[test]
    fn distances_in_world_units() {
        assert_eq!(distance([0; 3], [0; 3]), 0);
        // 3, 4 and 12 world units along the three axes.
        assert_eq!(distance([96, -128, 0], [0, 0, 384]), 13);
        // Places at the two ends of the numbers.
        assert_eq!(distance([i32::MIN; 3], [i32::MAX; 3]), 232_471_924);
    }
}
