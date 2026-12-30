//! The Cheats panel, the Practice panel and the Collision panel: the buttons and the boxes
//! of the cheats, the saved positions, and the controls of the shadow boxes and of the
//! collision view.

use std::collections::BTreeMap;

use belt_protocol::{Part, Request};
use eframe::egui;

use super::{
    Cheat, Kept, Kind, Positions, State, TABS, TO_VOID, VIEW_ALL, VIEW_BOXES, find, grey_for, of,
    state,
};
use crate::hotkeys;
use crate::inspector::toggle;
use crate::map;
use crate::shadow_boxes;
use crate::shell::{self, Shared, clicked};
use crate::states::SaveStates;
use crate::world::LEVELS;

/// Tooltips for the shadow box floor clearance slider and Hide impossible checkbox.
const FLOOR_CLEARANCE: &str = "Hides shadow boxes which are this distance or closer to a \
    normal walkable surface. A higher number filters out more. Primarily filters \
    \"uninteresting\" shadow boxes which are already flush or near normal ground/surface.";
const HIDE_IMPOSSIBLE: &str = "Hide shadow boxes which are calculated to be impossible for \
    Buzz to jump on under normal circumstances due to being too far inside a corner, wall, \
    object, floor, etc. This calculation is imperfect, and a very small percentage of shadow \
    boxes may be incorrectly filtered or unfiltered even when enabled.";
/// Tooltip for Auto buffer jump on contact, with an extra line when shadow boxes are off.
const BUFFER_JUMP: &str = "Automatically releases jump for 1 frame when colliding with a \
    shadow box, causing Buzz to automatically jump as soon as possible when hitting a shadow \
    box while holding jump.";
const BOXES_OFF: &str = "Shadow boxes is off";
/// The two buttons beside the box: the label, what the pointer shows, and the floor
/// clearance and the state of the box that a click sets.
pub(super) const FILTERS: [(&str, &str, (u32, bool)); 2] = [
    (
        "Default filters",
        "Sets the floor clearance to 3,300 units and ticks Hide impossible",
        (shadow_boxes::CLEARANCE, true),
    ),
    (
        "No filters",
        "Sets the floor clearance to 0 and unticks Hide impossible",
        (0, false),
    ),
];
/// The two buttons above the boxes of the collision view: the label, and what the
/// pointer shows.
const ALL_ON: (&str, &str) = (
    "All on",
    "Draws the whole collision view: ticks Level, Actors, Buzz, Pickups, Particles and Scenery",
);
const ALL_OFF: (&str, &str) = (
    "All off",
    "Ends the collision view: unticks Level, Actors, Buzz, Pickups, Particles and Scenery",
);
/// The box in the menu behind the box of each part but the level: its caption, and what
/// the pointer shows on that of the actors, of Buzz, of the pickups, of the particles
/// and of the scenery.
const HIDE: &str = "Hide original models/sprites";
const HIDE_ABOUT: [&str; 5] = [
    "Hides the model of every actor: the bodies are in their place. Unticked, Actors draws \
     the bodies over the models, which stay in the picture",
    "Hides Buzz's model, and his arm in the visor view: his sphere and the two crosses are in \
     their place. Unticked, Buzz draws them over his model, which stays in the picture",
    "Hides every pickup, the sprite of a coin and the model of any other: the spheres are in \
     their place. Unticked, Pickups draws the spheres over the pickups, which stay in the \
     picture",
    "Hides the sprite of every particle that has a volume, and the model of the missile of \
     the buggy boss of Al's Space Land: the volumes are in their place. Unticked, Particles \
     draws the volumes over the sprites, which stay in the picture. A particle without a \
     volume keeps its sprite either way",
    "Hides the models of the scenery: the train and the cannons of Al's Penthouse, the \
     wheels of the airplane of Tarmac Trouble and the lid of the garbage can of the boss of \
     Slime Time. The spheres are in their place. Unticked, Scenery draws the spheres over \
     the models, which stay in the picture. The sparks, the lasers and the beams of \
     enemies are no models: they stay either way",
];
/// The two cheats of the saved positions, whose buttons are above the line of the positions.
const POSITIONS: [&str; 2] = ["save-position", "teleport"];
/// The room that a line of the Cheats panel takes, in pixels: two less than a separator of
/// `egui` has. With it the first layouts hold the rows of every tab at a first start.
const LINE: f32 = 4.0;
/// The two tool actions that have a button in the panel, by name and label, and what the
/// pointer shows on both.
const SAVE_STATES: [(&str, &str); 2] = [
    ("save-state", "Save state"),
    ("restore-state", "Restore state"),
];
const SAVE_STATE: &str = "Experimental. Save state saves the state of the game as the \
    selected save state of this level, or as its first. Restore state brings the selected one \
    back. Both need the hook and running gameplay. A save state lasts until the game leaves the \
    level or loads it again, and sound and music are not rewound";

/// Draws the button of `to-void`, for the Void panel.
pub fn to_void_button(ui: &mut egui::Ui, shared: &mut Shared<'_>) {
    if let Ok(cheat) = find(TO_VOID) {
        button(ui, cheat, &state(shared), shared);
    }
}

/// Draws the Cheats panel. A click puts the name of its action into `shared.run`, and
/// the line of the save states is that of `states`.
pub fn ui(ui: &mut egui::Ui, shared: &mut Shared<'_>, states: &mut SaveStates) {
    let state = state(shared);
    // Why a save and why a restore of a save state cannot work now.
    let unable = states.cannot(shared.memory, shared.level);
    let no_save = unable[0].clone();
    // Movement, below a line the saved positions and below another the save states,
    // each with its two buttons in a row above its line.
    let (saved, movement): (Vec<_>, Vec<_>) =
        of(Kind::Movement).partition(|cheat| POSITIONS.contains(&cheat.name));
    ui.horizontal_wrapped(|ui| {
        for cheat in movement {
            button(ui, cheat, &state, shared);
        }
    });
    ui.add(egui::Separator::default().spacing(LINE));
    ui.horizontal_wrapped(|ui| {
        for cheat in saved {
            button(ui, cheat, &state, shared);
        }
    });
    let saves = find("save-position").and_then(|cheat| cheat.requests(&state, true));
    positions(ui, &state, saves.err(), &mut shared.kept.cheats.positions);
    ui.add(egui::Separator::default().spacing(LINE));
    ui.horizontal_wrapped(|ui| {
        for ((name, label), reason) in SAVE_STATES.into_iter().zip(unable) {
            let label = shared.kept.hotkeys.label(name, label);
            let button = hotkeys::grey(ui, egui::Button::new(label), reason);
            if button.on_hover_text(SAVE_STATE).clicked() {
                shared.run.push(name.into());
            }
        }
    });
    states.ui(ui, shared.memory, shared.run, no_save);
    ui.add(egui::Separator::default().spacing(LINE));
    // A tab for each kind of `TABS`, with the number of its toggles that are on. In a panel
    // that is too narrow for the tabs, the last ones have a second row. The first tab
    // is in front for a title that none of them has.
    let tab = &mut shared.kept.cheats.tab;
    if !TABS.iter().any(|kind| format!("{kind:?}") == *tab) {
        *tab = format!("{:?}", TABS[0]);
    }
    let mut front = TABS[0];
    ui.horizontal_wrapped(|ui| {
        for kind in TABS {
            let name = format!("{kind:?}");
            let on = of(kind).filter(|cheat| cheat.is_on(&state)).count();
            ui.selectable_value(tab, name.clone(), hotkeys::counted(&name, on));
            if *tab == name {
                front = kind;
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        for cheat in of(front) {
            // `level` begins a row with its button and the list of its levels.
            let level = cheat.name == "level";
            if level {
                ui.end_row();
            }
            button(ui, cheat, &state, shared);
            if level {
                levels(ui, &state, &mut shared.kept.cheats.level);
            }
        }
    });
    // Unlocks has the powerups below a line: the two buttons of all five, and below
    // them the toggle of each.
    if front == Kind::Unlocks {
        ui.add(egui::Separator::default().spacing(LINE));
        ui.strong("Powerups");
        let (toggles, buttons): (Vec<_>, Vec<_>) =
            of(Kind::Powerups).partition(|cheat| cheat.form.toggle());
        for row in [buttons, toggles] {
            ui.horizontal_wrapped(|ui| {
                for cheat in row {
                    button(ui, cheat, &state, shared);
                }
            });
        }
    }
}

/// Draws the Practice panel: the setups of each level, under the level's heading.
pub fn practice(ui: &mut egui::Ui, shared: &mut Shared<'_>) {
    let state = state(shared);
    ui.strong("Al's Toy Barn");
    ui.horizontal_wrapped(|ui| {
        for cheat in of(Kind::Practice) {
            button(ui, cheat, &state, shared);
        }
    });
}

/// Draws the Collision panel: the shadow boxes and the collision view, each a section
/// under its heading, with a line between the two. The toggle of the shadow boxes has
/// the box of the jump behind its button, and its slider, the box of the filter and the
/// two buttons of the filters in the rows below.
pub fn collision(ui: &mut egui::Ui, shared: &mut Shared<'_>) {
    let state = state(shared);
    shell::scroll().show(ui, |ui| {
        ui.strong("Shadow boxes");
        ui.horizontal_wrapped(|ui| {
            if let Ok(cheat) = find("shadow-boxes") {
                button(ui, cheat, &state, shared);
            }
            corners(ui, &state, &mut shared.kept.cheats);
        });
        ui.separator();
        ui.strong("Collision view");
        view(ui, &state, shared);
    });
}

/// Draws the controls of the collision view: the two buttons that switch all six
/// parts, and below them the parts in two columns, each with its box and, behind
/// that of every part but the level, a menu with the box of its option. The box of a
/// part shows whether the game draws it, is grey while its toggle does not apply, and
/// names its toggle for the shell to run. The box of an option is a setting while
/// its part is off. While the part is on it shows what the game has, and a click
/// sends the part with the other option.
pub(super) fn view(ui: &mut egui::Ui, state: &State<'_>, shared: &mut Shared<'_>) {
    let game = state.memory.collision_view;
    let parts = game.unwrap_or([Part::Off; 6]);
    ui.horizontal(|ui| {
        // `All on` is the toggle of all six parts while they are not all on, and
        // `All off` needs nothing of the game.
        let all = find(VIEW_ALL).and_then(|cheat| cheat.requests(state, true));
        let all = grey_for(all);
        let on = clicked(ui, egui::Button::new(ALL_ON.0), ALL_ON.1, all.as_deref());
        if on && parts.contains(&Part::Off) {
            shared.run.push(VIEW_ALL.into());
        }
        if ui.button(ALL_OFF.0).on_hover_text(ALL_OFF.1).clicked() && game.is_some() {
            state.memory.send(Request::CollisionView(None));
        }
    });
    // The level has no option.
    let hides = &mut shared.kept.cheats.hide_original;
    let options = [None].into_iter().chain(HIDE_ABOUT.map(Some));
    let boxes = VIEW_BOXES.into_iter().zip(parts).zip(options);
    egui::Grid::new("collision-view").show(ui, |ui| {
        for (place, (((name, caption), part), option)) in boxes.enumerate() {
            let Ok(cheat) = find(name) else { continue };
            ui.horizontal(|ui| {
                let mut on = cheat.is_on(state);
                let applies = cheat.requests(state, !on);
                let label = shared.kept.hotkeys.label(name, caption);
                let checkbox = egui::Checkbox::new(&mut on, label);
                if clicked(ui, checkbox, cheat.about, grey_for(applies).as_deref()) {
                    shared.run.push(name.into());
                }
                let Some(text) = option else { return };
                let mut hide = match part {
                    Part::Off => hides.contains(name),
                    on => on == Part::InPlace,
                };
                map::menu(ui, |ui| {
                    let option = egui::Checkbox::new(&mut hide, HIDE);
                    if clicked(ui, option, text, None) && part != Part::Off {
                        // The agent has every call while a part is on.
                        let state = State {
                            hide_original: [hide; 5],
                            ..*state
                        };
                        let other = cheat.requests(&state, true);
                        let other = other.into_iter().flatten();
                        other.for_each(|request| state.memory.send(request));
                    }
                });
                if hide != hides.contains(name) {
                    toggle(hides, name);
                }
            });
            if place % 2 == 1 {
                ui.end_row();
            }
        }
    });
}

/// Draws the button of a cheat, with its key behind its label: grey while the cheat
/// does not apply, with the reason under the pointer, and pressed while a toggle is on,
/// one of Moves while it is off. A click names the cheat for the shell to run.
fn button(ui: &mut egui::Ui, cheat: &Cheat, state: &State<'_>, shared: &mut Shared<'_>) {
    let on = cheat.is_on(state);
    let applies = cheat.requests(state, !on);
    let label = shared.kept.hotkeys.label(cheat.name, cheat.label);
    // The button of a cheat of Moves shows the move, which Buzz has while the cheat is off.
    let pressed = if cheat.kind == Kind::Moves { !on } else { on };
    let button = egui::Button::new(label).selected(pressed);
    if clicked(ui, button, cheat.about, grey_for(applies).as_deref()) {
        shared.run.push(cheat.name.into());
    }
}

/// Draws the list that the level of `level` is chosen from: the 15 levels with their
/// numbers, in the order of the level select, and a mark on the one that is played.
fn levels(ui: &mut egui::Ui, state: &State<'_>, level: &mut i32) {
    // A settings file can have any number.
    *level = (*level).clamp(1, 15);
    let played = state.level.as_ref().ok().map(|level| level.file);
    let entry = |number: i32| {
        let (name, file) = LEVELS[number as usize - 1];
        let mark = if played == Some(file) {
            " (current)"
        } else {
            ""
        };
        format!("{number} {name}{mark}")
    };
    let list = egui::ComboBox::from_id_salt("level").selected_text(entry(*level));
    // High enough for the 15 levels: the list does not scroll.
    let list = list.height(f32::INFINITY).show_ui(ui, |ui| {
        for number in 1..=15 {
            ui.selectable_value(level, number, entry(number));
        }
    });
    list.response
        .on_hover_text("The level that Go to level and its key go to");
}

/// Draws the box `Auto buffer jump on contact` behind the toggle, and below them the slider
/// of the floor clearance, the box `Hide impossible` and the two buttons that set both. A
/// click and a key switch the shadow boxes on with what the slider and the box below it
/// have. Shadow boxes that are on get the three settings while the game has others, so
/// that the arrows follow a drag, a typed number and a click.
pub(super) fn corners(ui: &mut egui::Ui, state: &State<'_>, kept: &mut Kept) {
    // The box of the jump has what the game has, and is grey while the toggle is off.
    let game = state.memory.shadow_boxes;
    let mut jump = game.is_some_and(|(_, _, jump)| jump);
    let checkbox = egui::Checkbox::new(&mut jump, "Auto buffer jump on contact");
    let off = game.is_none().then_some(BOXES_OFF);
    clicked(ui, checkbox, BUFFER_JUMP, off);
    ui.end_row();
    // A number that is typed into the slider's field can be above the slider's end.
    let slider = egui::Slider::new(&mut kept.clearance, shadow_boxes::CLEARANCES);
    let slider = slider.clamping(egui::SliderClamping::Never);
    let slider = slider.text("Floor clearance").suffix(" units");
    // The text under the pointer is the row's: the slider, its field and its caption show it.
    let row = ui.horizontal(|ui| ui.add(slider));
    row.response.on_hover_text(FLOOR_CLEARANCE);
    ui.end_row();
    let hide = ui.checkbox(&mut kept.hide_impossible, "Hide impossible");
    hide.on_hover_text(HIDE_IMPOSSIBLE);
    for (label, about, filters) in FILTERS {
        if ui.button(label).on_hover_text(about).clicked() {
            (kept.clearance, kept.hide_impossible) = filters;
        }
    }
    let (clearance, hide) = (kept.clearance, kept.hide_impossible);
    let other = game.is_some_and(|game| game != (clearance, hide, jump));
    if other && let Ok(request) = shadow_boxes::request(state.model, clearance, hide, jump) {
        state.memory.send(Request::ShadowBoxes(Some(request)));
    }
}

/// Draws the line of the saved positions of the level that is played: `New`, `Delete` and
/// the coordinates of the selected position, and a number for each, of which one is
/// selected. `New` is grey where `save-position` does not apply, for that reason.
fn positions(
    ui: &mut egui::Ui,
    state: &State<'_>,
    no_new: Option<String>,
    kept: &mut BTreeMap<i32, Positions>,
) {
    let level = state.level.as_ref().ok();
    let saved = level.and_then(|level| kept.remove(&level.file));
    let mut saved = saved.unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        ui.label("Position");
        let new = hotkeys::grey(ui, egui::Button::new("New"), no_new);
        let new = new.on_hover_text("Saves where Buzz stands as another position of this level");
        if let (true, Some(level)) = (new.clicked(), level) {
            saved.save(level.buzz.position, true);
        }
        if saved.selected < saved.places.len() {
            let delete = ui.button("Delete");
            if delete
                .on_hover_text("Deletes the selected position")
                .clicked()
            {
                saved.places.remove(saved.selected);
                saved.selected = saved.selected.saturating_sub(1);
            }
        }
        if let Some(place) = saved.places.get_mut(saved.selected) {
            for axis in place {
                let axis = ui.add(egui::DragValue::new(axis));
                axis.on_hover_text("X, Y and Z of the selected position, in units. Y points down");
            }
        }
        for index in 0..saved.places.len() {
            let number = ui.selectable_value(&mut saved.selected, index, (index + 1).to_string());
            number.on_hover_text("A saved position of this level: Teleport takes Buzz there");
        }
    });
    // A level without a saved position has no entry.
    if let (Some(level), false) = (level, saved.places.is_empty()) {
        kept.insert(level.file, saved);
    }
}
