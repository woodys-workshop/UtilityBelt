//! The hotkeys: keys of the keyboard that run actions while the game's window has the
//! keyboard. The app gets no keys then, so the agent watches them, and the app asks it which
//! were pressed. An action is one of the tools, a cheat, or a custom action, which the user
//! makes on a known value. The keys of the tools also run their actions while the app's
//! window has the keyboard, where the app reads them itself.
//!
//! A controller button runs an action too. The app reads no controller: the agent watches
//! the bytes of the game's DirectInput joystick state (`DIJOYSTATE`) that the app names.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::mem;
use std::ops::RangeInclusive;

use belt_protocol::{Reply, Request};
use eframe::egui;
use serde::{Deserialize, Serialize};

use crate::actions::NO_HOOK;
use crate::cheats::{CHEATS, Cheat, grey_for};
use crate::inspector::toggle;
use crate::link::{Link, failure};
use crate::macros::{MACROS, Macro};
use crate::memory::Memory;
use crate::model::Model;
use crate::shell::{self, Shared};
use crate::tables;
use crate::values::{NO_MATCH, has, search};
use crate::world::READING;

/// The actions of the tools that can have a key, but for the macros: the name by which the
/// shell runs each, its group and its label.
const TOOLS: [(&str, &str, &str); 15] = [
    ("hold", "Frame control", "Hold or run"),
    ("step", "Frame control", "Step"),
    ("fast-forward", "Frame control", "Fast-forward"),
    ("slow-motion", "Frame control", "Slow motion"),
    ("save-state", "Save states", "Save state"),
    ("new-state", "Save states", "New save state"),
    ("restore-state", "Save states", "Restore state"),
    ("next-state", "Save states", "Next save state"),
    ("previous-state", "Save states", "Previous save state"),
    ("record", "Recording", "Record or replay"),
    ("replay", "Recording", "Replay from start"),
    ("go-to-end", "Recording", "Go to end"),
    ("step-back", "Recording", "Step back"),
    ("undo", "Recording", "Undo"),
    ("redo", "Recording", "Redo"),
];

/// The actions of the tools that can have a key, in the order of the list: those of
/// `TOOLS`, and each macro with the caption of its toggle.
fn tools() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    let toggle = |entry: &Macro| (entry.name, "Macros", entry.label);
    TOOLS.into_iter().chain(MACROS.iter().map(toggle))
}

/// The label of an action of the tools that can have a key.
pub fn tool_label(action: &str) -> &'static str {
    let tool = tools().find(|(name, ..)| *name == action);
    tool.map_or("", |(.., label)| label)
}

/// The keys that the app has at first: F7 saves a state and F8 restores it. A cheat that
/// writes the save data gets a key only from the user.
const FIRST: [(&str, u8); 2] = [("save-state", 0x76), ("restore-state", 0x77)];
/// The section of the list that is open at first: that of the first keys.
const FIRST_OPEN: &str = "Save states";

/// The Windows virtual-key codes of F1 to F24.
const F_KEYS: RangeInclusive<u8> = 0x70..=0x87;
/// The codes that a hotkey can have: the digits and the letters, whose codes are their
/// characters, and F1 to F24.
const CODES: [RangeInclusive<u8>; 3] = [b'0'..=b'9', b'A'..=b'Z', F_KEYS];

/// Where the game's code names the state of its joystick: the function, and where it has
/// `push OFFSET state` and `push 0x50`, the length of the state. The symbols of the French
/// executable lack the state.
const STATE: (&str, u32) = ("InputManager::UpdateInputState", 0x157);
/// The game's flag of a joystick of its own: its first number is not 0 while the game has
/// opened a DirectInput joystick.
const OWN_JOYSTICK: &str = "InputManager::g_isInputDeviceValid";
/// Where the state has the inputs of such a joystick, and in how many bytes: its 32
/// buttons, each a byte that is not 0 while the button is down. The game's controls menu
/// calls inputs 0 to 19 `joy 1` to `joy 20`.
const BUTTONS: (u32, u32) = (0x30, 32);
/// Where it has them without one: in the two sliders, as a number of 64 bits whose bit n
/// is input n. ToyStory2Fix writes it from v2.1.0 on, where its `EnhancedControllerSupport`
/// reads controllers through SDL. Without that the sliders stay 0.
const MASK: (u32, u32) = (0x18, 8);
/// The inputs that ToyStory2Fix writes there, each with its name.
const INPUTS: [(u32, &str); 32] = [
    (0, "A"),
    (1, "B"),
    (2, "X"),
    (3, "Y"),
    (4, "LB"),
    (5, "RB"),
    (6, "Back"),
    (7, "Start"),
    (8, "L3"),
    (9, "R3"),
    (10, "Guide"),
    (11, "Misc 1"),
    (12, "Right paddle 1"),
    (13, "Left paddle 1"),
    (14, "Right paddle 2"),
    (15, "Left paddle 2"),
    (16, "Touchpad"),
    (17, "Misc 2"),
    (18, "Misc 3"),
    (19, "Misc 4"),
    (20, "Misc 5"),
    (21, "Misc 6"),
    (34, "D-pad up"),
    (35, "D-pad right"),
    (36, "D-pad down"),
    (37, "D-pad left"),
    (38, "LT"),
    (39, "RT"),
    (40, "Right stick up"),
    (41, "Right stick right"),
    (42, "Right stick down"),
    (43, "Right stick left"),
];

/// What the pointer shows on the button of a key.
const HOW: &str = "Click, then press a letter, a digit, F1 to F24 or a controller button. An \
    action can have one key and one button: Escape leaves both as they are, and Delete removes \
    both. They run the action while the game's window has the keyboard, and the game gets them \
    too. The keys of Frame control, Save states, Recording and Macros also run their actions \
    while this window has the keyboard, unless a text field has it. The game reads the \
    controller, so a controller button does nothing while the game is held. To assign one, \
    press it in the game's window, or in any window with the controller support of \
    ToyStory2Fix v2.1.0 or newer.";
/// On the line that makes a custom action: what the pointer shows on its two kinds and on
/// the field of its value, and the grey text of its search field.
const KIND: &str = "Set writes the value once. Freeze is a toggle: a press freezes the place, \
    and the next one unfreezes it";
const VALUE: &str = "The value that the action writes or freezes the place at: a number, as \
    the values panels take it. Without one, Freeze freezes what the place holds";
const FIND: &str = "find a value, by label or symbol";

/// What the hotkeys keep between runs. A panel has it as `shared.kept.hotkeys`.
#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// The key of each action that has one, by the name of the action. A key has one
    /// action.
    keys: BTreeMap<String, Key>,
    /// The controller button of each action that has one, by the name of the action: the
    /// number of its input. A button has one action.
    buttons: BTreeMap<String, u32>,
    /// The custom actions, in the order in which they were made.
    custom: Vec<Custom>,
    /// The sections of the list that are open, by the names of their groups.
    open: BTreeSet<String>,
}

impl Default for Kept {
    /// The first keys, for settings without keys. Settings whose keys the user has all
    /// removed have that, and stay without.
    fn default() -> Self {
        let keys = FIRST.map(|(action, key)| (action.to_owned(), Key(key)));
        Self {
            keys: keys.into(),
            buttons: BTreeMap::new(),
            custom: Vec::new(),
            open: BTreeSet::from([FIRST_OPEN.into()]),
        }
    }
}

impl Kept {
    /// `Reset hotkeys`: the keys of a first start, no other key and no controller button.
    pub fn reset_keys(&mut self) {
        self.keys = Self::default().keys;
        self.buttons.clear();
    }

    /// The part as `Reset settings` leaves it: as at a first start, with the keys and the
    /// controller buttons, which `Reset hotkeys` resets, and the custom actions, which are
    /// no setting.
    pub fn reset(self) -> Self {
        Self {
            keys: self.keys,
            buttons: self.buttons,
            custom: self.custom,
            ..Self::default()
        }
    }

    /// The name of the key of an action, as a button shows it: `F8`.
    fn key(&self, action: &str) -> Option<String> {
        self.keys.get(action).map(|&key| key.into())
    }

    /// Whether an action has a key or a controller button.
    fn bound(&self, action: &str) -> bool {
        self.keys.contains_key(action) || self.buttons.contains_key(action)
    }

    /// The label of the button of an action, with the key of the action behind it:
    /// `Restore state (F8)`.
    pub fn label(&self, action: &str, label: &str) -> String {
        match self.key(action) {
            Some(key) => format!("{label} ({key})"),
            None => label.into(),
        }
    }

    /// The custom action with this name.
    pub fn custom(&self, name: &str) -> Option<&Custom> {
        self.custom.iter().find(|action| action.name() == name)
    }
}

/// The key of an action: its Windows virtual-key code. The settings file has it as the
/// name of the key, as in `F7`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
struct Key(u8);

impl From<Key> for String {
    fn from(key: Key) -> Self {
        name(key.0)
    }
}

impl TryFrom<String> for Key {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let key = egui::Key::from_name(&text).and_then(code);
        key.map(Self).ok_or_else(|| format!("bad key: {text}"))
    }
}

/// An action that the user made on a value of the groups: a write of a value to its place,
/// or a toggle that freezes the place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Custom {
    /// The place of the value, as its group has it.
    place: String,
    /// What the action writes, or freezes the place at, as it was typed. A toggle without
    /// it freezes what the place holds.
    value: String,
    /// Whether the action is the toggle.
    freeze: bool,
}

impl Custom {
    /// The name by which the shell runs the action and the keys have it. It has spaces,
    /// which the name of no cheat has.
    fn name(&self) -> String {
        let kind = if self.freeze { "freeze" } else { "set" };
        let name = format!("{kind} {} {}", self.place, self.value);
        name.trim_end().into()
    }

    /// The action in words: `Set Health to 14`, `Freeze Health at 14`, or `Freeze Health`
    /// for a toggle that freezes what the place holds.
    pub fn words(&self, model: &Model) -> String {
        let label = label(model, &self.place);
        match (self.freeze, self.value.as_str()) {
            (false, value) => format!("Set {label} to {value}"),
            (true, "") => format!("Freeze {label}"),
            (true, value) => format!("Freeze {label} at {value}"),
        }
    }

    /// The address and the size of the place, and the bytes of the value if the action has
    /// one. Or why there is no such action: the build lacks the place, a write there is a
    /// hazard, the place holds more than one number, or the value is none of its type.
    fn range(&self, model: &Model) -> Result<(u32, u32, Option<Vec<u8>>), String> {
        let (address, ty) = model.typed(&self.place, None)?;
        if let Some(hazard) = model.hazard(&self.place) {
            return Err(hazard.into());
        }
        if model.parts(&ty).next().is_some() {
            return Err("the value is not one number".into());
        }
        let bytes = match (self.value.as_str(), self.freeze) {
            ("", true) => None,
            ("", false) => return Err("Set needs a value".into()),
            (value, _) => Some(model.encode(&ty, value)?),
        };
        Ok((address, model.size(&ty), bytes))
    }

    /// The request of a press, or the reason why the action does not apply: there is no
    /// such action for the build, the hook is not installed, or the place is frozen at
    /// another value than that of the action. A toggle that is on unfreezes its place.
    pub fn requests(&self, model: &Model, memory: &Memory) -> Result<Vec<Request>, String> {
        let (address, size, bytes) = self.range(model)?;
        // Without the hook the agent freezes nothing, and writes while an update runs.
        if !memory.status.ok_or(READING)?.hooked {
            return Err(NO_HOOK.into());
        }
        // A toggle is on while its place is frozen: at its value, if it has one.
        let on = |frozen: &Vec<u8>| bytes.as_ref().is_none_or(|bytes| bytes == frozen);
        if self.freeze && memory.frozen.get(&address).is_some_and(on) {
            return Ok(vec![Request::Unfreeze { address }]);
        }
        let bytes = match bytes {
            Some(bytes) => bytes,
            // The reason is empty while the bytes are on their way.
            None => match memory.get(address, size) {
                Ok(held) => held.to_vec(),
                Err("") => return Err(READING.into()),
                Err(reason) => return Err(reason.into()),
            },
        };
        unfrozen(model, memory, &self.place, address, &bytes)?;
        let (ranges, freeze) = (vec![(address, bytes)], self.freeze);
        Ok(vec![Request::Write { ranges, freeze }])
    }
}

/// The label that a group of the values files has for a place, or else the place.
fn label<'a>(model: &'a Model, place: &'a str) -> &'a str {
    model.known(place).map_or(place, |value| &value.known.label)
}

/// Fails for a write to a place that is frozen at other bytes: the frozen value would undo
/// the write, and a toggle would take the place from what froze it, both without a word.
pub fn unfrozen(
    model: &Model,
    memory: &Memory,
    place: &str,
    address: u32,
    bytes: &[u8],
) -> Result<(), String> {
    match memory.frozen.get(&address) {
        Some(frozen) if frozen != bytes => {
            let label = label(model, place);
            Err(format!("{label} is frozen at another value"))
        }
        _ => Ok(()),
    }
}

/// A name with a count behind it, unless that is 0: `Infinite (2)`.
pub fn counted(name: &str, count: usize) -> String {
    match count {
        0 => name.into(),
        count => format!("{name} ({count})"),
    }
}

/// The list of the keys.
#[derive(Default)]
pub struct Hotkeys {
    /// The action whose button in the list waits for a key or for a controller button.
    waiting: Option<String>,
    /// Whether this frame has drawn the panel, until `typed` takes it.
    drawn: bool,
    /// For the custom action that the user makes next: whether it is the toggle, its value
    /// as typed, and the text that finds its place among the known values.
    freeze: bool,
    value: String,
    search: String,
    /// The keys of the actions that the game's process had down at the agent's last reply.
    down: Vec<Key>,
    /// Those that were down when the app's window got the keyboard, until they come up.
    held: Vec<Key>,
    /// Where the game's code names the state of its joystick, and the game's flag of a
    /// joystick of its own.
    places: (u32, u32),
    /// Whether the game has a joystick of its own, as of the last range that the agent
    /// was asked to watch.
    own: bool,
}

impl Hotkeys {
    /// Resolves the names of the controller. The error names the one that is missing.
    pub fn new(model: &Model) -> Result<Self, String> {
        let state = model.address(STATE.0)? + STATE.1;
        Ok(Self {
            places: (state, model.address(OWN_JOYSTICK)?),
            ..Self::default()
        })
    }

    /// The range of the game's memory that has the inputs of the controller, for the agent
    /// to watch. Nothing until a read has brought the game's code and its flag, and
    /// nothing where the code is not the game's own.
    fn range(&mut self, memory: &Memory) -> Option<(u32, u32)> {
        let (code, own) = self.places;
        let (code, own) = (memory.get(code, 7), memory.get(own, 4));
        // `push OFFSET state` and `push 0x50`.
        let [0x68, a, b, c, d, 0x6A, 0x50] = *code.ok()? else {
            return None;
        };
        self.own = own.ok()? != [0; 4];
        let (offset, length) = if self.own { BUTTONS } else { MASK };
        let state = u32::from_le_bytes([a, b, c, d]);
        Some((state.wrapping_add(offset), length))
    }

    /// The names of the actions whose keys or controller buttons were pressed since the
    /// call before. The shell calls this with the link after the read of each frame, for
    /// an agent and not for a memory dump, and runs the actions before the next read. An
    /// error means that the link is broken.
    ///
    /// The agent watches the keys of the last request and says what a press is: a key that
    /// goes down while the game's window has the focus. It is asked without keys too, which
    /// ends its watch of the keys that the actions had before. It watches the inputs of
    /// the controller as bits of the game's memory, and names those that went down,
    /// whatever window has the focus. The first of them becomes the controller button of
    /// an action whose button in the list waits. Without such a button, and while the
    /// game's window has the focus, they run their actions.
    pub fn pressed(
        &mut self,
        link: &mut dyn Link,
        memory: &Memory,
        kept: &mut Kept,
    ) -> io::Result<Vec<String>> {
        let keys = kept.keys.values().map(|key| key.0).collect();
        let range = self.range(memory);
        let (focused, down, pressed, raised) = match link.request(&Request::Keys { keys, range })? {
            Reply::Keys {
                focused,
                down,
                pressed,
                raised,
            } => (focused, down, pressed, raised),
            reply => return Err(io::Error::other(failure(reply).to_string())),
        };
        let keys = kept.keys.values().zip(down);
        self.down = Vec::from_iter(keys.filter(|(_, down)| *down).map(|(key, _)| *key));
        let actions = kept.keys.keys().zip(pressed);
        let pressed = actions.filter(|(_, pressed)| *pressed);
        let mut actions = Vec::from_iter(pressed.map(|(action, _)| action.clone()));
        let raised = mask(&raised, self.own);
        if let Some(action) = self.waiting.take_if(|_| raised != 0) {
            // A button has one action, so this takes it from the action that had it.
            let input = raised.trailing_zeros();
            kept.buttons.retain(|_, button| *button != input);
            kept.buttons.insert(action, input);
        } else if focused {
            // A number that no input has, as a person can write one into the settings
            // file, is no bit of the mask.
            let pressed = |input: u32| raised.unbounded_shr(input) & 1 != 0;
            let buttons = kept.buttons.iter().filter(|(_, input)| pressed(**input));
            actions.extend(buttons.map(|(action, _)| action.clone()));
        }
        Ok(actions)
    }

    /// The names of the actions of the tools whose keys went down in the app's window in
    /// this frame: the agent names no press there. As with the agent, a key that is held is
    /// one press, and one that the game's process had down when the window got the keyboard
    /// is none until it comes up. A key with Ctrl or Alt is the window's own. The shell
    /// calls this on every frame, when the panels have drawn. A frame that drew no Hotkeys
    /// panel ends the wait of a button of the list: nobody would see which action gets the
    /// next controller button.
    pub fn typed(&mut self, ctx: &egui::Context, kept: &Kept) -> Vec<String> {
        if !mem::take(&mut self.drawn) {
            self.waiting = None;
        }
        let action = |key| {
            let mut names = tools().map(|(name, ..)| name);
            names.find(|name| kept.keys.get(*name) == Some(&key))
        };
        let mut actions = Vec::new();
        let mut look = |event: &egui::Event| match *event {
            egui::Event::WindowFocused(true) => self.held.clone_from(&self.down),
            egui::Event::Key {
                key,
                pressed,
                repeat: false,
                modifiers,
                ..
            } => {
                let Some(key) = code(key).map(Key) else {
                    return;
                };
                if !pressed {
                    self.held.retain(|held| *held != key);
                } else if !(modifiers.ctrl || modifiers.alt || self.held.contains(&key)) {
                    actions.extend(action(key).map(String::from));
                }
            }
            _ => {}
        };
        ctx.input(|input| input.events.iter().for_each(&mut look));
        actions
    }

    /// Draws the Hotkeys panel, the list of the keys: a section for each group of actions,
    /// which opens to the actions of the group with their keys, and a last one for the
    /// custom actions. The header of a section has the number of its actions that have a
    /// key or a controller button.
    pub fn ui(&mut self, ui: &mut egui::Ui, shared: &mut Shared<'_>) {
        let (model, memory, run) = (shared.model, shared.memory, &mut *shared.run);
        let kept = &mut shared.kept.hotkeys;
        self.drawn = true;
        let list = shell::scroll().auto_shrink(false);
        list.show(ui, |ui| {
            let actions = Vec::from_iter(actions());
            for group in actions.chunk_by(|first, second| first.1 == second.1) {
                let keys = group.iter().filter(|action| kept.bound(action.0));
                self.section(ui, kept, &group[0].1, keys.count(), |list, ui, kept| {
                    egui::Grid::new("keys").show(ui, |ui| {
                        for (action, _, label) in group {
                            ui.label(*label);
                            list.key(ui, kept, action);
                            ui.end_row();
                        }
                    });
                });
            }
            let keys = kept.custom.iter().map(Custom::name);
            let keys = keys.filter(|action| kept.bound(action));
            self.section(ui, kept, "Custom", keys.count(), |list, ui, kept| {
                list.custom(ui, model, memory, kept, run);
            });
        });
        // The keys that are pressed in the app's window while a button waits are for that
        // button, and for no action or table.
        if self.waiting.is_some() {
            tables::taken(ui.ctx());
            let taken = |event: &egui::Event| match *event {
                egui::Event::Key {
                    key, pressed: true, ..
                } => {
                    self.set(key, kept);
                    false
                }
                _ => true,
            };
            ui.input_mut(|input| input.events.retain(taken));
        }
    }

    /// Draws a section of the list: a header with the name of its group and the number of
    /// its actions that have a key or a controller button, which a click opens and closes,
    /// and under an open one what `add` draws.
    fn section(
        &mut self,
        ui: &mut egui::Ui,
        kept: &mut Kept,
        group: &str,
        keys: usize,
        add: impl FnOnce(&mut Self, &mut egui::Ui, &mut Kept),
    ) {
        let header = egui::CollapsingHeader::new(counted(group, keys)).id_salt(group);
        let header = header.open(Some(kept.open.contains(group)));
        let header = header.show(ui, |ui| add(self, ui, kept));
        if header.header_response.clicked() {
            toggle(&mut kept.open, group);
        }
    }

    /// Draws the custom actions and the line that makes one. An action is a button that
    /// runs it, as the button of a cheat does: grey with the reason under the pointer while
    /// the action does not apply, and pressed while the place of a toggle is frozen. At the
    /// right are its key and the button that deletes it.
    fn custom(
        &mut self,
        ui: &mut egui::Ui,
        model: &Model,
        memory: &Memory,
        kept: &mut Kept,
        run: &mut Vec<String>,
    ) {
        let mut deleted = None;
        for action in &kept.custom {
            let name = action.name();
            let button = |ui: &mut egui::Ui| {
                let applies = action.requests(model, memory);
                // A press of a toggle that is on unfreezes its place.
                let frozen = matches!(applies.as_deref(), Ok([Request::Unfreeze { .. }]));
                let button = egui::Button::new(action.words(model)).selected(frozen);
                if grey(ui, button, grey_for(applies)).clicked() {
                    run.push(name.clone());
                }
            };
            let controls = |ui: &mut egui::Ui| {
                let delete = ui.button("Delete");
                if delete
                    .on_hover_text("Deletes the action with its key and its controller button")
                    .clicked()
                {
                    deleted = Some(name.clone());
                }
                self.key(ui, kept, &name);
            };
            // The two controls keep their place, and long words are cut short.
            let sides = egui::Sides::new().shrink_left().truncate();
            sides.show(ui, button, controls);
        }
        if let Some(name) = deleted {
            kept.custom.retain(|action| action.name() != name);
            kept.keys.remove(&name);
            kept.buttons.remove(&name);
        }

        // The line that makes an action: its kind, its value, and the search for its place.
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.freeze, false, "Set")
                .on_hover_text(KIND);
            ui.selectable_value(&mut self.freeze, true, "Freeze")
                .on_hover_text(KIND);
            let value = egui::TextEdit::singleline(&mut self.value).desired_width(60.0);
            ui.add(value.hint_text("value")).on_hover_text(VALUE);
            let field = search(ui, &mut self.search, FIND);
            // The values that it finds are below the line, which a small panel has at its end.
            if field.changed() {
                field.scroll_to_me(Some(egui::Align::TOP));
            }
        });
        let text = self.search.trim().to_lowercase();
        if text.is_empty() {
            return;
        }
        // The values that the search finds, each as the action that a click makes of it.
        let groups = model.groups.iter();
        let values =
            groups.flat_map(|(group, values)| values.iter().map(move |value| (group, value)));
        let mut found = values.filter(|(_, value)| has(value, &text)).peekable();
        if found.peek().is_none() {
            ui.weak(NO_MATCH);
        }
        for (group, value) in found {
            let action = Custom {
                place: value.known.place.clone(),
                value: self.value.trim().into(),
                freeze: self.freeze,
            };
            ui.horizontal(|ui| {
                let button = egui::Button::new(action.words(model));
                let button = grey(ui, button, action.range(model).err());
                ui.weak(group);
                if button.clicked() {
                    self.search.clear();
                    if !kept.custom.contains(&action) {
                        kept.custom.push(action);
                    }
                }
            });
        }
    }

    /// Draws the button of the key of an action, which shows the key and the controller
    /// button of the action, as in `F8, RB`, or `none`. After a click it waits for the next
    /// key that is pressed in the app's window, or for the next input of the controller
    /// that goes down.
    fn key(&mut self, ui: &mut egui::Ui, kept: &Kept, action: &str) {
        let waits = self.waiting.as_deref() == Some(action);
        let input = kept.buttons.get(action);
        let input = input.map(|input| input_name(*input, self.own));
        let names = Vec::from_iter(kept.key(action).into_iter().chain(input));
        let key = match names.as_slice() {
            _ if waits => "press a key or button".into(),
            [] => "none".into(),
            names => names.join(", "),
        };
        let button = ui.add(egui::Button::new(key).selected(waits));
        let button = button.on_hover_text(HOW);
        if button.clicked() {
            self.waiting = (!waits).then(|| action.into());
        } else if waits && button.clicked_elsewhere() {
            self.waiting = None;
        }
    }

    /// Takes a key for the action whose button waits: Escape leaves its key and its
    /// controller button as they are, Delete removes both, and a key with a code becomes
    /// its key. For any other key the button waits on.
    fn set(&mut self, key: egui::Key, kept: &mut Kept) {
        let Some(action) = &self.waiting else { return };
        match (key, code(key)) {
            (egui::Key::Escape, _) => {}
            (egui::Key::Delete, _) => {
                kept.keys.remove(action);
                kept.buttons.remove(action);
            }
            // A key has one action, so this takes it from the action that had it.
            (_, Some(code)) => {
                kept.keys.retain(|_, key| key.0 != code);
                kept.keys.insert(action.clone(), Key(code));
            }
            (_, None) => return,
        }
        self.waiting = None;
    }
}

/// Draws a button that is grey while there is a reason why it does not apply, which the
/// pointer on it then shows in the color of a warning, as on the button of a cheat.
pub fn grey(ui: &mut egui::Ui, button: egui::Button<'_>, reason: Option<String>) -> egui::Response {
    let button = ui.add_enabled(reason.is_none(), button);
    button.on_disabled_hover_ui(|ui| {
        ui.set_max_width(ui.spacing().tooltip_width);
        ui.colored_label(ui.visuals().warn_fg_color, reason.unwrap_or_default());
    })
}

/// The actions of the tools and the cheats, in the order of the list. Each has the name
/// by which the shell runs it, its group, which is the kind of a cheat, and its label.
fn actions() -> impl Iterator<Item = (&'static str, String, &'static str)> {
    let tools = tools().map(|(name, group, label)| (name, group.into(), label));
    let cheat = |cheat: &Cheat| (cheat.name, format!("{:?}", cheat.kind), cheat.label);
    tools.chain(CHEATS.iter().map(cheat))
}

/// The name of the key with a code, which is the name that `egui` has for the key: `7`,
/// `A`, `F12`.
fn name(code: u8) -> String {
    if F_KEYS.contains(&code) {
        format!("F{}", code - F_KEYS.start() + 1)
    } else {
        char::from(code).to_string()
    }
}

/// The code of a key that `egui` reports, if a hotkey can have that key.
fn code(key: egui::Key) -> Option<u8> {
    let mut codes = CODES.into_iter().flatten();
    codes.find(|&code| name(code) == key.name())
}

/// The inputs of the controller that the agent's bytes of the joystick's state name, as a
/// mask whose bit n is input n: of the buttons of the game's own joystick, or else of the
/// mask of ToyStory2Fix. Nothing without the bytes.
fn mask(bytes: &[u8], own: bool) -> u64 {
    if own {
        let buttons = bytes.iter().zip(0..u64::BITS);
        let down = buttons.filter(|(byte, _)| **byte != 0);
        down.fold(0, |mask, (_, input)| mask | 1 << input)
    } else {
        bytes.try_into().map_or(0, u64::from_le_bytes)
    }
}

/// The name of an input of the controller, as a button shows it: the name that the input
/// has with ToyStory2Fix, as in `RB`, or `Joy 6` for input 5 where it has none or the game
/// has a joystick of its own. The game's controls menu numbers inputs 0 to 19 the same way.
fn input_name(input: u32, own: bool) -> String {
    match INPUTS.iter().find(|(number, _)| *number == input) {
        Some((_, name)) if !own => (*name).into(),
        _ => format!("Joy {}", input.saturating_add(1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cheats;
    use crate::link::tests::status;
    use crate::model::tests::us;
    use crate::shell;
    use crate::shell::tests::Rest;
    use crate::tables::tests::{key, released};

    const F7: u8 = 0x76;
    const F8: u8 = 0x77;
    /// Three known values: a number, a number with a hazard, and an array.
    const HEALTH: &str = "Toy2::g_buzzActor.health";
    const ROCKET_TIMER: &str = "Toy2::g_rocketBootsDuration";
    const TOKENS: &str = "SaveManager::g_save0Data.tokens";

    fn kept(keys: &[(&str, u8)]) -> Kept {
        let keys = keys.iter().map(|&(action, key)| (action.into(), Key(key)));
        Kept {
            keys: keys.collect(),
            ..Kept::default()
        }
    }

    fn custom(place: &str, value: &str, freeze: bool) -> Custom {
        Custom {
            place: place.into(),
            value: value.into(),
            freeze,
        }
    }

    /// A game that keeps the requests that it gets, has the first key down and names the
    /// second as pressed. It names these bits of the watched range as raised, and says
    /// whether its window has the focus. Every byte of its memory is 7.
    #[derive(Default)]
    struct Game {
        requests: Vec<Request>,
        raised: Vec<u8>,
        focused: bool,
    }

    impl Link for Game {
        fn request(&mut self, request: &Request) -> io::Result<Reply> {
            self.requests.push(request.clone());
            let status = status(1);
            Ok(match request {
                Request::Keys { keys, .. } => Reply::Keys {
                    focused: self.focused,
                    down: Vec::from_iter((0..keys.len()).map(|key| key == 0)),
                    pressed: Vec::from_iter((0..keys.len()).map(|key| key == 1)),
                    raised: self.raised.clone(),
                },
                Request::Read { ranges } => Reply::Data {
                    status,
                    ranges: Vec::from_iter(
                        ranges.iter().map(|range| Some(vec![7; range.1 as usize])),
                    ),
                },
                _ => Reply::Done(status),
            })
        }
    }

    #[test]
    fn the_actions_of_the_keys_that_were_pressed() {
        let (mut hotkeys, mut game) = (Hotkeys::default(), Game::default());
        let memory = Memory::default();
        let mut keys = kept(&[("step", F8), ("hold", F7), ("save-state", b'S')]);
        let pressed = hotkeys.pressed(&mut game, &memory, &mut keys).unwrap();
        assert_eq!(pressed, ["save-state"]);
        assert_eq!(hotkeys.down, [Key(F7)]);
        // Without a key the game is asked all the same, which ends its watch.
        let none = hotkeys.pressed(&mut game, &memory, &mut kept(&[])).unwrap();
        assert!(none.is_empty() && hotkeys.down.is_empty());
        // The keys are in the order of their actions' names.
        let range = None;
        let asked = [vec![F7, b'S', F8], vec![]].map(|keys| Request::Keys { keys, range });
        assert_eq!(game.requests, asked);
    }

    #[test]
    fn the_actions_of_the_controller_buttons_that_were_pressed() {
        let (mut hotkeys, mut game) = (Hotkeys::default(), Game::default());
        let memory = Memory::default();
        // A number that no input has is no button.
        let buttons = [("hold", 5), ("step", 34), ("redo", 0), ("undo", 64)];
        let mut keys = kept(&[]);
        keys.buttons = buttons.map(|(action, input)| (action.into(), input)).into();
        // The mask of ToyStory2Fix: RB and D-pad up go down, which runs their actions
        // while the game's window has the focus, and no other.
        game.raised = (1_u64 << 5 | 1 << 34).to_le_bytes().into();
        let run = hotkeys.pressed(&mut game, &memory, &mut keys).unwrap();
        assert!(run.is_empty());
        game.focused = true;
        let run = hotkeys.pressed(&mut game, &memory, &mut keys).unwrap();
        assert_eq!(run, ["hold", "step"]);
        // A button of the list that waits takes the first of them, with the focus and
        // without it, and then none runs an action. A button has one action.
        for focused in [true, false] {
            (game.focused, hotkeys.waiting) = (focused, Some("undo".into()));
            let run = hotkeys.pressed(&mut game, &memory, &mut keys).unwrap();
            assert!(run.is_empty() && hotkeys.waiting.is_none(), "{focused}");
        }
        let bound = [("redo".into(), 0), ("step".into(), 34), ("undo".into(), 5)].into();
        assert_eq!(keys.buttons, bound);
        // A joystick of the game's own has a byte for each button.
        let buttons = [[0x80].as_slice(), &[0; 4], &[0x80], &[0; 25], &[1]].concat();
        assert_eq!(mask(&buttons, true), 1 | 1 << 5 | 1 << 31);
    }

    #[test]
    fn the_range_of_the_controller_that_the_agent_watches() {
        let mut hotkeys = Hotkeys::new(&us()).unwrap();
        let (mut game, mut memory) = (crate::link::tests::Game::default(), Memory::default());
        let mut range = |hotkeys: &mut Hotkeys, game: &mut dyn Link| {
            memory.read(game).unwrap();
            hotkeys.range(&memory)
        };
        // In the US executable: the code that names the state of the joystick, and the
        // flag of a game without a joystick of its own. The agent watches no range until
        // a read has brought the two, and then the mask of ToyStory2Fix.
        let code = [0x68, 0xD8, 0x9C, 0x52, 0x00, 0x6A, 0x50];
        game.write(0x0041_4C47, &code);
        game.write(0x0052_9CA0, &[0; 4]);
        assert_eq!(range(&mut hotkeys, &mut game), None);
        assert_eq!(range(&mut hotkeys, &mut game), Some((0x0052_9CF0, 8)));
        // A game with a joystick of its own has the inputs in the buttons of the state.
        game.write(0x0052_9CA0, &[1, 0, 0, 0]);
        assert_eq!(range(&mut hotkeys, &mut game), Some((0x0052_9D08, 32)));
        // Where the code has another byte in the place of `68`, of `6A` or of `50`, the
        // agent watches no range.
        for at in [0, 5, 6] {
            game.write(0x0041_4C47, &code);
            game.write(0x0041_4C47 + at, &[0xE9]);
            assert_eq!(range(&mut hotkeys, &mut game), None, "{at}");
        }
    }

    /// A frame of the app's window with these events. Returns what `draw` returns, which
    /// has the frame's input.
    fn frame<T: Default>(
        ctx: &egui::Context,
        events: &[egui::Event],
        draw: impl FnOnce(&mut egui::Ui) -> T,
    ) -> T {
        let input = egui::RawInput {
            events: events.to_vec(),
            ..Default::default()
        };
        let (mut draw, mut drawn) = (Some(draw), T::default());
        let output = ctx.run_ui(input, |ui| {
            if let Some(draw) = draw.take() {
                drawn = draw(ui);
            }
        });
        output.drop_without_applying_deltas();
        drawn
    }

    #[test]
    fn the_actions_of_the_keys_that_went_down_in_the_window() {
        use egui::Key::{L, M, N};
        let (mut hotkeys, ctx) = (Hotkeys::default(), egui::Context::default());
        let keys = kept(&[
            ("step", F8),
            ("hold", F7),
            ("new-state", b'N'),
            ("rapid-fire", b'M'),
            ("nudge-down", b'L'),
        ]);
        let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
        let (down, up) = (key(egui::Key::F8, none), released(egui::Key::F8, none));
        let typed = |hotkeys: &mut Hotkeys, events: &[egui::Event]| {
            frame(&ctx, events, |ui| hotkeys.typed(ui.ctx(), &keys))
        };
        // The actions of the tools, in the order of the presses. A macro is one of them,
        // by the table of the macros.
        let presses = [down.clone(), key(N, shift), key(M, none)];
        let pressed = typed(&mut hotkeys, &presses);
        assert_eq!(pressed, ["step", "new-state", "rapid-fire"]);
        // A key that is held goes down again and again, which is one press.
        assert!(typed(&mut hotkeys, &[down.clone(), down.clone()]).is_empty());
        assert_eq!(typed(&mut hotkeys, &[up.clone(), down.clone()]), ["step"]);
        // The key of a cheat and a key without an action are none of the window, and a key
        // with Ctrl or with Alt is the window's own.
        let (ctrl, alt) = (egui::Modifiers::CTRL, egui::Modifiers::ALT);
        let others = [
            key(L, none),
            key(egui::Key::F9, none),
            key(egui::Key::F7, ctrl),
            released(egui::Key::F7, none),
            key(egui::Key::F7, alt),
        ];
        assert!(typed(&mut hotkeys, &others).is_empty());

        // A key that the game's process has down when the window gets the keyboard is no
        // press there, until it has come up.
        let focus = [
            egui::Event::WindowFocused(false),
            egui::Event::WindowFocused(true),
        ];
        hotkeys.down = vec![Key(F8)];
        assert!(typed(&mut hotkeys, std::slice::from_ref(&up)).is_empty());
        let came = [focus.as_slice(), &[down.clone(), key(N, none)]].concat();
        assert_eq!(typed(&mut hotkeys, &came), ["new-state"]);
        assert!(typed(&mut hotkeys, std::slice::from_ref(&down)).is_empty());
        assert_eq!(typed(&mut hotkeys, &[up, down]), ["step"]);
    }

    #[test]
    fn a_key_for_the_button_that_waits_is_no_key_of_an_action() {
        let (model, memory, ctx) = (us(), Memory::default(), egui::Context::default());
        let (level, mut kept) = (Err("No level is loaded".into()), shell::Kept::default());
        kept.hotkeys = super::tests::kept(&[("step", F8)]);
        let mut hotkeys = Hotkeys {
            waiting: Some("hold".into()),
            ..Hotkeys::default()
        };
        let (mut rest, mut run) = (Rest::default(), Vec::new());
        let mut shared = rest.shared(&model, &memory, &level, &mut run, &mut kept);
        // The button waits on while another window has the keyboard: without the
        // controller support of ToyStory2Fix the game reads the controller in its own.
        let away = [egui::Event::WindowFocused(false), egui::Event::PointerGone];
        frame(&ctx, &away, |ui| {
            hotkeys.ui(ui, &mut shared);
            hotkeys.typed(ui.ctx(), &shared.kept.hotkeys)
        });
        assert!(hotkeys.waiting.is_some());
        // The list takes the key for its button, and the key of Step runs no step.
        let none = egui::Modifiers::NONE;
        let (down, up) = (key(egui::Key::F8, none), released(egui::Key::F8, none));
        let typed = frame(&ctx, std::slice::from_ref(&down), |ui| {
            hotkeys.ui(ui, &mut shared);
            hotkeys.typed(ui.ctx(), &shared.kept.hotkeys)
        });
        assert!(typed.is_empty() && hotkeys.waiting.is_none());
        assert_eq!(kept.hotkeys.keys, super::tests::kept(&[("hold", F8)]).keys);
        // Without a button that waits, the key then runs its new action.
        let typed = frame(&ctx, &[up, down], |ui| {
            hotkeys.typed(ui.ctx(), &kept.hotkeys)
        });
        assert_eq!(typed, ["hold"]);
        // A frame that does not draw the list ends the wait of a button.
        hotkeys.waiting = Some("step".into());
        frame(&ctx, &[], |ui| hotkeys.typed(ui.ctx(), &kept.hotkeys));
        assert_eq!(hotkeys.waiting, None);
    }

    #[test]
    fn a_key_for_the_button_that_waits_moves_no_selection_of_a_table() {
        let (model, memory, ctx) = (us(), Memory::default(), egui::Context::default());
        let (level, mut kept) = (Err("No level is loaded".into()), shell::Kept::default());
        let mut hotkeys = Hotkeys::default();
        let (mut rest, mut run) = (Rest::default(), Vec::new());
        let mut shared = rest.shared(&model, &memory, &level, &mut run, &mut kept);
        // A frame in which a key goes down, with a table that has a selected row and is
        // drawn before the list. Returns whether the table got the key, and whether a
        // button of the list waits.
        let mut pressed = |hotkeys: &mut Hotkeys, pressed: egui::Key| {
            let events = [key(pressed, egui::Modifiers::NONE)];
            let got = frame(&ctx, &events, |ui| {
                let got = tables::keys(ui, Some(3)).is_some();
                hotkeys.ui(ui, &mut shared);
                got
            });
            (got, hotkeys.waiting.is_some())
        };
        // The table has the arrow keys from its second frame on.
        assert_eq!(pressed(&mut hotkeys, egui::Key::ArrowDown), (false, false));
        assert_eq!(pressed(&mut hotkeys, egui::Key::ArrowDown), (true, false));
        // A button waits, from a frame in which the list is drawn with it: the down arrow
        // is no key of an action, so the button waits on, and the table gets no key.
        hotkeys.waiting = Some("hold".into());
        pressed(&mut hotkeys, egui::Key::F25);
        assert_eq!(pressed(&mut hotkeys, egui::Key::ArrowDown), (false, true));
        assert_eq!(pressed(&mut hotkeys, egui::Key::ArrowDown), (false, true));
        assert_eq!(pressed(&mut hotkeys, egui::Key::Escape), (false, false));
        // The frame after the button's last one is still the button's.
        assert_eq!(pressed(&mut hotkeys, egui::Key::ArrowDown), (false, false));
        assert_eq!(pressed(&mut hotkeys, egui::Key::ArrowDown), (true, false));
    }

    #[test]
    fn the_first_keys_of_settings_without_keys() {
        // What the settings file has for the hotkeys.
        let stored = |text| serde_json::from_str::<Kept>(text).unwrap();
        // The two first keys, and no other: every other action has none until the user
        // sets one.
        let first = kept(&[("save-state", F7), ("restore-state", F8)]).keys;
        assert_eq!(stored("{}").keys, first);
        assert_eq!(Kept::default().keys, first);
        // Stored keys stay as they are, also when the user has removed every one.
        assert!(stored(r#"{"keys":{}}"#).keys.is_empty());
        let hold = kept(&[("hold", b'H')]).keys;
        assert_eq!(stored(r#"{"keys":{"hold":"H"}}"#).keys, hold);
        // A file without the entry of its keys has the first keys, beside what else it has.
        let no_entry = r#"{"custom":[{"place":"Toy2::g_nope","value":"","freeze":true}]}"#;
        assert_eq!(stored(no_entry).keys, first);
        assert_eq!(stored(no_entry).custom, [custom("Toy2::g_nope", "", true)]);
        // A key is there by its name. Space is no key of an action, and neither is a code.
        for other in [r#""Space""#, "72"] {
            let text = format!(r#"{{"keys":{{"hold":{other}}}}}"#);
            assert!(serde_json::from_str::<Kept>(&text).is_err(), "{other}");
        }
        // Each first key is for an action of the list, and no two actions have one name.
        let names = BTreeSet::from_iter(actions().map(|(name, ..)| name));
        assert!(first.keys().all(|action| names.contains(action.as_str())));
        assert_eq!(names.len(), actions().count());
        // The key of a cheat that is gone stays in the file of a user as it is, and the
        // list has no line for it.
        let gone = stored(r#"{"keys":{"lift":"L"}}"#);
        assert_eq!(gone.keys, kept(&[("lift", b'L')]).keys);
        let written = serde_json::to_string(&gone).unwrap();
        assert!(written.contains(r#""keys":{"lift":"L"}"#) && !names.contains("lift"));
        // The section that is open at first is that of the first keys.
        let with_key = actions().filter(|(name, ..)| first.contains_key(*name));
        let sections = BTreeSet::from_iter(with_key.map(|(_, group, _)| group));
        assert_eq!(stored("{}").open, sections);
        assert!(stored(r#"{"open":[]}"#).open.is_empty());
        // What the settings file has at a first start.
        let written = serde_json::to_string(&Kept::default()).unwrap();
        let keys = r#"{"restore-state":"F8","save-state":"F7"}"#;
        let rest = r#""buttons":{},"custom":[],"open":["Save states"]"#;
        assert_eq!(written, format!(r#"{{"keys":{keys},{rest}}}"#));
    }

    #[test]
    fn custom_actions_in_the_settings() {
        // The custom actions are kept beside the keys, and one has its key by its name.
        let text = r#"{"keys":{"set Toy2::g_buzzActor.health 14":"H"},"custom":[
            {"place":"Toy2::g_buzzActor.health","value":"14","freeze":false},
            {"place":"Toy2::g_nope","value":"","freeze":true}]}"#;
        let stored = serde_json::from_str::<Kept>(text).unwrap();
        let (action, nope) = (
            custom(HEALTH, "14", false),
            custom("Toy2::g_nope", "", true),
        );
        assert_eq!(stored.custom, [action.clone(), nope.clone()]);
        assert_eq!(stored.key(&action.name()).as_deref(), Some("H"));
        assert_eq!(stored.custom(&action.name()), Some(&action));
        assert_eq!(stored.custom("health"), None);
        // An action whose place the build lacks stays in the settings as it was, beside
        // the others: the whole file is read, and what the app writes has the action.
        let file = format!(r#"{{"hotkeys":{text}}}"#);
        let (settings, whole) = shell::Kept::parse(file.as_bytes());
        assert!(whole && settings.hotkeys.custom == stored.custom);
        let written = serde_json::to_string(&settings).unwrap();
        let nope = r#"{"place":"Toy2::g_nope","value":"","freeze":true}"#;
        assert!(written.contains(nope), "{written}");
    }

    #[test]
    fn a_key_for_the_button_that_waits() {
        let mut hotkeys = Hotkeys::default();
        let mut keys = kept(&[]);
        let mut set = |action: &str, key, keys: &mut Kept| {
            hotkeys.waiting = Some(action.into());
            hotkeys.set(key, keys);
            hotkeys.waiting.clone()
        };
        assert_eq!(set("hold", egui::Key::F7, &mut keys), None);
        assert_eq!(set("step", egui::Key::H, &mut keys), None);
        assert_eq!(keys.keys, kept(&[("hold", F7), ("step", b'H')]).keys);
        // A key has one action, and an action has one key.
        assert_eq!(set("step", egui::Key::F7, &mut keys), None);
        assert_eq!(keys.keys, kept(&[("step", F7)]).keys);
        // A key that cannot be set, Escape and Delete, which removes the controller button
        // of the action too.
        let waits = Some("step".to_owned());
        keys.buttons = [("step".into(), 5)].into();
        assert_eq!(set("step", egui::Key::Space, &mut keys), waits);
        assert_eq!(set("step", egui::Key::Escape, &mut keys), None);
        assert_eq!(keys.keys, kept(&[("step", F7)]).keys);
        assert_eq!(set("step", egui::Key::Delete, &mut keys), None);
        assert!(keys.keys.is_empty() && keys.buttons.is_empty());
    }

    #[test]
    fn keys_and_codes_convert_both_ways() {
        // Each code has the name of a key of `egui`, and that key has the code.
        let codes = Vec::from_iter(CODES.into_iter().flatten());
        assert_eq!(codes.len(), 10 + 26 + 24);
        for &key in &codes {
            let named = egui::Key::from_name(&name(key));
            assert_eq!(named.and_then(code), Some(key), "{}", name(key));
        }
        // No other key has a code.
        let with_code = egui::Key::ALL.iter().filter(|&&key| code(key).is_some());
        assert_eq!(with_code.count(), codes.len());
        for key in [egui::Key::Space, egui::Key::Delete, egui::Key::F25] {
            assert_eq!(code(key), None);
        }
        // The codes are those of Windows.
        for (key, windows) in [
            (egui::Key::Num0, 0x30),
            (egui::Key::A, 0x41),
            (egui::Key::Z, 0x5A),
            (egui::Key::F7, 0x76),
            (egui::Key::F24, 0x87),
        ] {
            assert_eq!(code(key), Some(windows));
            assert_eq!(name(windows), key.name());
        }
    }

    #[test]
    fn keys_on_the_buttons_and_the_sections_of_the_list() {
        let keys = kept(&[("teleport", F8)]);
        assert_eq!(keys.label("teleport", "Teleport"), "Teleport (F8)");
        assert_eq!(keys.label("nudge-down", "Nudge down"), "Nudge down");
        assert_eq!(counted("Movement", 2), "Movement (2)");
        assert_eq!(counted("Give", 0), "Give");
        // A controller button has the name of its input with ToyStory2Fix. One without, or
        // of a joystick of the game's own, is counted from 1.
        let names = [0, 5, 21, 22, 34, 43].map(|input| input_name(input, false));
        assert_eq!(
            names.join(", "),
            "A, RB, Misc 6, Joy 23, D-pad up, Right stick left"
        );
        assert_eq!(input_name(5, true), "Joy 6");
        // The sections of the list are the groups of the actions, in this order.
        let actions = Vec::from_iter(actions());
        let groups = actions.chunk_by(|first, second| first.1 == second.1);
        let sections = Vec::from_iter(groups.map(|group| group[0].1.as_str()));
        let order = "Frame control, Save states, Recording, Macros, Movement, Give, Infinite, \
                     Unlocks, Powerups, Level, Moves, Practice, Collision, Void";
        assert_eq!(sections.join(", "), order);
    }

    #[test]
    fn custom_actions_in_words_and_by_name() {
        let model = us();
        let words = |place, value, freeze| custom(place, value, freeze).words(&model);
        assert_eq!(words(HEALTH, "14", false), "Set Health to 14");
        assert_eq!(words(HEALTH, "14", true), "Freeze Health at 14");
        assert_eq!(words(HEALTH, "", true), "Freeze Health");
        // A place that no group has is shown as it is.
        let nope = words("Toy2::g_nope", "1", false);
        assert_eq!(nope, "Set Toy2::g_nope to 1");
        let name = |value, freeze| custom(HEALTH, value, freeze).name();
        assert_eq!(name("14", false), "set Toy2::g_buzzActor.health 14");
        assert_eq!(name("", true), "freeze Toy2::g_buzzActor.health");
        assert!(CHEATS.iter().all(|cheat| !cheat.name.contains(' ')));
    }

    #[test]
    fn custom_actions_that_cannot_be() {
        let model = us();
        let refused =
            |place, value, freeze| custom(place, value, freeze).range(&model).unwrap_err();
        assert_eq!(
            refused("Toy2::g_nope", "1", false),
            "no symbol Toy2::g_nope"
        );
        // An address, as a person can type one into the settings file, is no known value.
        let address = refused("0x0052F396", "1", false);
        assert_eq!(address, "0x0052F396 has no type");
        let hazard = refused(ROCKET_TIMER, "250", false);
        assert!(
            hazard.starts_with("When it runs out, the game writes"),
            "{hazard}"
        );
        assert_eq!(refused(ROCKET_TIMER, "", true), hazard);
        assert_eq!(refused(TOKENS, "1", false), "the value is not one number");
        assert_eq!(refused(HEALTH, "", false), "Set needs a value");
        assert_eq!(refused(HEALTH, "full", true), "bad value: full");
        let large = "70000 does not fit in 2 bytes";
        assert_eq!(refused(HEALTH, "70000", false), large);
        // A number in the forms that the values panels take, and a toggle without one.
        let range = |value, freeze| custom(HEALTH, value, freeze).range(&model);
        let health = 0x0052_F396;
        assert_eq!(range("-1", false), Ok((health, 2, Some(vec![0xFF, 0xFF]))));
        assert_eq!(range("0x0E", true), Ok((health, 2, Some(vec![14, 0]))));
        assert_eq!(range("", true), Ok((health, 2, None)));
    }

    #[test]
    fn presses_of_custom_actions() {
        let (model, mut game, mut memory) = (us(), Game::default(), Memory::default());
        let health = 0x0052_F396;
        let write = |bytes: &[u8], freeze| {
            let ranges = vec![(health, bytes.to_vec())];
            Ok(vec![Request::Write { ranges, freeze }])
        };
        let set = custom(HEALTH, "14", false);
        let freeze = custom(HEALTH, "5", true);
        let hold = custom(HEALTH, "", true);
        // Nothing is read yet: the status and the bytes of the place are on their way.
        assert_eq!(set.requests(&model, &memory), Err(READING.into()));
        memory.read(&mut game).unwrap();
        assert_eq!(set.requests(&model, &memory), write(&[14, 0], false));
        assert_eq!(freeze.requests(&model, &memory), write(&[5, 0], true));
        assert_eq!(hold.requests(&model, &memory), Err(READING.into()));
        memory.read(&mut game).unwrap();
        assert_eq!(hold.requests(&model, &memory), write(&[7, 7], true));

        // While the place is frozen, a toggle without a value unfreezes it, whatever froze
        // it, and so does a toggle with the frozen value. A toggle and a write with
        // another value are refused.
        memory.frozen.insert(health, vec![5, 0]);
        let unfreeze = Ok(vec![Request::Unfreeze { address: health }]);
        assert_eq!(freeze.requests(&model, &memory), unfreeze);
        assert_eq!(hold.requests(&model, &memory), unfreeze);
        let frozen = Err("Health is frozen at another value".to_owned());
        assert_eq!(set.requests(&model, &memory), frozen);
        let other = custom(HEALTH, "9", true);
        assert_eq!(other.requests(&model, &memory), frozen);
        let same = custom(HEALTH, "5", false);
        assert_eq!(same.requests(&model, &memory), write(&[5, 0], false));

        // An action that cannot be says why before anything else, and nothing applies
        // without the hook.
        let hazard = custom(ROCKET_TIMER, "250", false).requests(&model, &memory);
        assert!(hazard.unwrap_err().starts_with("When it runs out"));
        memory.status.as_mut().unwrap().hooked = false;
        assert_eq!(set.requests(&model, &memory), Err(NO_HOOK.into()));
        assert_eq!(freeze.requests(&model, &memory), Err(NO_HOOK.into()));
    }

    /// A custom action runs where a cheat runs: by its name, again in the next frame while
    /// bytes are on their way, and with its words and the reason for the top bar when it
    /// does not apply.
    #[test]
    fn custom_actions_run_as_cheats_do() {
        let (model, mut game) = (us(), Game::default());
        let (mut memory, mut kept) = (Memory::default(), shell::Kept::default());
        let level = Err("No level is loaded".into());
        let (set, timer) = (custom(HEALTH, "14", false), custom(ROCKET_TIMER, "", true));
        kept.hotkeys.custom = vec![set.clone(), timer.clone()];
        let mut run = |memory: &Memory, name: &str| {
            let (mut rest, mut again) = (Rest::default(), Vec::new());
            let mut shared = rest.shared(&model, memory, &level, &mut again, &mut kept);
            (cheats::run(name, &mut shared), again)
        };
        // Nothing is read yet: the action is named again for the next frame.
        assert_eq!(run(&memory, &set.name()), (Ok(()), vec![set.name()]));
        memory.read(&mut game).unwrap();
        assert_eq!(run(&memory, &set.name()), (Ok(()), Vec::new()));
        let (hazard, _) = run(&memory, &timer.name());
        let hazard = hazard.unwrap_err();
        let line = "Freeze Rocket Boots timer: When it runs out, the game writes";
        assert!(hazard.starts_with(line), "{hazard}");
        let none = Err("set nothing 1: no such cheat".to_owned());
        assert_eq!(run(&memory, "set nothing 1"), (none, Vec::new()));
        // So does the key of a cheat that is gone: it writes nothing, and the top bar says so.
        let gone = Err("lift: no such cheat".to_owned());
        assert_eq!(run(&memory, "lift"), (gone, Vec::new()));
        memory.read(&mut game).unwrap();
        let ranges = vec![(0x0052_F396, vec![14, 0])];
        let write = Request::Write {
            ranges,
            freeze: false,
        };
        let read = Request::Read { ranges: Vec::new() };
        assert_eq!(game.requests, [read.clone(), write, read]);
    }
}
