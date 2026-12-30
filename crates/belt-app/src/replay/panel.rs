//! The Recording panel: the control that turns recording on and off, the name and the files
//! of the recording, the switch between its two modes, the replay, the move to an update
//! and the status line, above the input editor.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;
use eframe::egui::PopupCloseBehavior::CloseOnClickOutside;
use eframe::egui::containers::menu::{MenuButton, MenuConfig};
use eframe::egui::emath::GuiRounding as _;

use super::{Input, Replay, TURNED_OFF, capital, level};
use crate::actions::NO_HOOK;
use crate::editor::Editor;
use crate::frames::FrameControl;
use crate::recording::{Recording, differ};
use crate::settings::Settings;
use crate::shell::{Shared, about, clicked};
use crate::states::SaveStates;

/// The ending of the name of a recording's file, and what the file of its backup has
/// before it.
const ENDING: &str = ".toy2rec";
const BACKUP: &str = ".backup";
/// How often the window holds a recording with changes against its backup.
const INTERVAL: Duration = Duration::from_secs(15);
/// The width of the field of the name, with which its line fills the panel's 442 pixels.
const NAME_WIDTH: f32 = 196.0;
/// The least width of the field `go to` behind the buttons of its line: the room of `+1000`
/// and of its grey text.
const GO_TO_WIDTH: f32 = 40.0;
/// For how many seconds the line below the name has what `Save`, `Keep state` or `Open`
/// said, where it has something to say of the recording too, and where the window keeps
/// the time of that.
const SAID: f64 = 10.0;
const SAID_AT: &str = "said at";

// What the pointer shows on the controls.
const TURN_ON: &str = "Turns recording on: the tool then records the input of every visit of a \
    level, from its level start on, unless a recording with a name and rows is open. A visit \
    that is under way is not recorded: leave the level and enter it again. Open turns recording \
    on too";
const TURN_OFF: &str = "While recording is on, the tool records the input of every visit of a \
    level, from its level start on, unless a recording with a name and rows is open. The \
    caption says whether the game is on the recording. A click opens a menu that turns \
    recording off: the game then takes the keyboard and the controller, and the recording \
    stays as it is";
const NAME: &str = "The name of the recording, under which Save writes its file. A recording \
    with a name and rows stays when a level is entered, and that visit is not recorded. One \
    without a name is replaced by the next visit. A name without rows is that of the next visit";
const NEW: &str = "Closes the recording. In a level whose start the tool has saved, the game \
    goes back to that start and is held there, and what it plays from there is recorded. \
    Elsewhere the next level that is entered is recorded. The recording that is closed is the \
    first line of Open";
const OPEN: &str = "Lists the recording that was closed last and the files of this executable. \
    The one that is chosen becomes the recording: Go to end then brings its state back";
const SAVE: &str = "Writes the rows of the recording that a replay can repeat to the file of its \
    name, for this executable, in the place of a file of that name. A recording without a name \
    gets one: its level and a number. While the recording has changes that are not saved, the \
    window keeps a backup of it, which Open lists with .backup behind its name";
const KEEP_STATE: &str = "Writes the input that led to the selected save state to a file with a \
    name of its own. The state comes back by a replay from the start of the level: only for a \
    visit without the pause menu, a cheat or a teleport, and only in the same game. Each \
    replayed update takes about 16 KiB of the game's memory, so a long visit shortens the \
    session";
const KEEP: &str = "Writes the file of this name, in the place of a file of that name";
const RECORD: &str = "The game takes the keyboard and the controller, and every update that it \
    plays is a row of the recording at the place: the rows from there on are replaced. A click \
    switches to it at the place, without moving the game";
const REPLAYS: &str = "The game takes the rows of the recording as its input, from the place on. \
    A click switches to it at the place, without moving the game";
const REPLAY: &str = "Replays the recording from its first row: its input takes the place of the \
    keyboard and the controller. Where the replay waits for a level start, the tool sets the \
    game's unlocks and the tokens of that level to the recording's in the game's menus and \
    level select, and the game keeps them. A second click ends the wait";
const GO_TO_END: &str = "Replays the recording without showing it and holds the game at its end. \
    Each replayed update takes about 16 KiB of the game's memory";
const GO_TO: &str = "Holds the game before an update, as a double click on its row does: 490 is \
    update 490, and +100 and -100 count from the place. Enter begins the move";

impl Replay {
    /// Draws the Recording panel: the name and the files of the recording, the control of
    /// recording, the switch, the replay and the status line, and below them the input
    /// editor. `states` has the selected save state, `frames` says whether ToyStory2Fix is
    /// loaded, and `build` is the label of the game's build, which names the folder of its
    /// recordings.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        shared: &mut Shared<'_>,
        states: &SaveStates,
        frames: &FrameControl,
        build: &str,
        editor: &mut Editor,
    ) {
        // While recording is off the tool does nothing, and neither without the hook.
        let off = (!self.on).then_some(TURNED_OFF);
        let hooked = shared.memory.status.is_some_and(|status| status.hooked);
        let unhooked = (!hooked).then_some(NO_HOOK);
        let empty = self.recording.rows.is_empty();
        let empty = empty.then_some("there is no recording");
        let needs = off.or(unhooked).or(empty);
        let keys = &shared.kept.hotkeys;

        ui.horizontal(|ui| {
            let name = egui::TextEdit::singleline(&mut self.name).desired_width(NAME_WIDTH);
            ui.add(name.hint_text("name")).on_hover_text(NAME);
            if clicked(ui, egui::Button::new("New"), NEW, off) {
                shared.run.push("new-recording".into());
            }
            let fix = frames.toystory2fix(shared.memory);
            menu(ui, "Open", OPEN, None, |ui| self.files(ui, build, fix));
            if clicked(ui, egui::Button::new("Save"), SAVE, empty) {
                if self.name.trim().is_empty() {
                    let level = level(self.recording.header.level_file);
                    self.name = made(level, &names(build));
                }
                let said = self.write(build, &self.name.clone(), None);
                self.say(ui, said);
            }
            // The selected save state of the line, or why a replay cannot bring it back.
            let slot = states.line().1;
            let slot = slot.ok_or_else(|| "no save state of this level".to_owned());
            let slot = slot.and_then(|slot| self.rows_of(slot).map(|_| slot));
            // The name of a kept state is another than that of the recording.
            let open = file(build, &self.name);
            let grey = off.or(slot.as_ref().err().map(String::as_str));
            let kept = menu(ui, "Keep state", KEEP_STATE, grey, |ui| {
                let (field, name) = field(ui, "name of the kept state", 160.0, true);
                let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
                let enter = field.lost_focus() && enter;
                // The field has the keyboard while the menu is open.
                if !field.has_focus() {
                    field.request_focus();
                }
                let reason = match file(build, &name) {
                    None => Some("the kept state has no name"),
                    path if path == open => Some("that is the name of the recording"),
                    Some(_) => None,
                };
                let keep = clicked(ui, egui::Button::new("Keep"), KEEP, reason);
                let keeps = reason.is_none() && (keep || enter);
                if keeps {
                    ui.close();
                }
                keeps.then_some(name)
            });
            if let (Some(Some(name)), Ok(slot)) = (kept, slot) {
                let said = self.write(build, &name, Some(slot));
                self.say(ui, said);
            }
        });

        // The line below the name. It begins with the control of recording: a button turns
        // recording on, and a menu turns it off, so that no single click does. Its caption
        // says whether a visit is recorded yet. Behind it: what `Save`, `Keep state` or
        // `Open` said, and some seconds later what there is to say of the recording's
        // changes, if anything: that their backup cannot be written, first.
        let changes = self.changes();
        let now = ui.input(|input| input.time);
        let since = ui.data(|data| data.get_temp::<f64>(egui::Id::unique(SAID_AT)));
        let fresh = since.is_some_and(|since| now - since < SAID);
        ui.horizontal_wrapped(|ui| {
            if !self.on {
                let on = egui::Button::new("Turn recording on");
                if clicked(ui, on, TURN_ON, unhooked) {
                    shared.run.push("recording-on".into());
                }
            } else {
                let caption = match self.caption() {
                    (caption, true) => {
                        egui::RichText::new(caption).color(ui.visuals().warn_fg_color)
                    }
                    (caption, false) => egui::RichText::new(caption),
                };
                let off = menu(ui, caption, TURN_OFF, None, |ui| {
                    let off = ui.button("Turn recording off").clicked();
                    if off {
                        ui.close();
                    }
                    off
                });
                if off == Some(true) {
                    shared.run.push("recording-off".into());
                }
            }
            let said = self.filed.as_ref().filter(|_| fresh || changes.is_none());
            match (said, &self.no_backup) {
                (Some(Ok(done)), _) => ui.weak(done),
                (Some(Err(reason)), _) | (None, Some(reason)) => {
                    ui.colored_label(ui.visuals().warn_fg_color, capital(reason))
                }
                (None, None) => ui.label(changes.unwrap_or_default()),
            }
        });

        ui.horizontal_wrapped(|ui| {
            // A caption that the line has no room for goes to the next line whole.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            // The switch: the mode that the game is in is lit, and a click on the other one
            // switches to it at the place. Its two captions stand together.
            let lit = self.input();
            let unlit = lit.is_none().then_some("the game is not on the recording");
            let unlit = off.or(unlit);
            let replay = keys.label("record", "replay");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (input, caption, text) in [
                    (Input::Keys, "record", RECORD),
                    (Input::Rows, replay.as_str(), REPLAYS),
                ] {
                    let caption = egui::Button::selectable(lit == Some(input), caption);
                    if clicked(ui, caption, text, unlit) && lit != Some(input) {
                        shared.run.push("record".into());
                    }
                }
            });
            // Pressed while the replay waits for its level start.
            let label = keys.label("replay", "Replay from start");
            let replay = egui::Button::new(label).selected(self.waits_for_a_level_start());
            if clicked(ui, replay, REPLAY, needs) {
                shared.run.push("replay".into());
            }
            // At the end of its valid rows the game is where the button would bring it.
            let there = self.place() == Some(self.valid().0);
            let there = there.then_some("the game is at the end of the recording");
            let end = egui::Button::new(keys.label("go-to-end", "Go to end"));
            if clicked(ui, end, GO_TO_END, needs.or(there)) {
                shared.run.push("go-to-end".into());
            }
            // The field takes the room that the line has left. Where keys in the captions
            // leave too little, it has a line of its own.
            let room = ui.available_size_before_wrap().x;
            let width = if room < GO_TO_WIDTH { NAME_WIDTH } else { room };
            let (go, text) = field(ui, "go to", width, needs.is_none());
            let go = go.on_hover_text(GO_TO).on_disabled_hover_text(GO_TO);
            if go.lost_focus()
                && ui.input(|input| input.key_pressed(egui::Key::Enter))
                && let Some(row) = row_of(&text, self.place())
            {
                self.go_to(row);
            }
        });

        // The line as of this frame: a name that is typed and a file that is opened change
        // it also while no game is there to exchange with. It has the room of two lines of
        // text, each of whole pixels as a label lays them out, so that the rows of the
        // editor stay where they are when it gets a second sentence or loses one, as with
        // every restore and with the step after it.
        let row = ui.text_style_height(&egui::TextStyle::Body);
        let row = row.round_to_pixels(ui.pixels_per_point());
        let line = self.line();
        ui.vertical(|ui| {
            ui.set_min_height(2.0 * row);
            if !self.on {
                ui.weak(line);
            } else if self.warns() {
                ui.colored_label(ui.visuals().warn_fg_color, line);
            } else {
                ui.label(line);
            }
        });
        ui.separator();
        editor.ui(ui, self, shared.run);
    }

    /// Draws the menu of `Open`: the recording that was closed last, and the files of the
    /// build. The line below the name says why the chosen file was not opened, or that it
    /// is a backup.
    fn files(&mut self, ui: &mut egui::Ui, build: &str, fix: Option<bool>) {
        if let Some((name, before)) = self.before() {
            let name = match name.trim() {
                "" => String::new(),
                name => format!("{name}: "),
            };
            let (level, updates) = (level(before.header.level_file), before.rows.len());
            let before = format!("The recording before: {name}{level}, {updates} updates");
            if ui.button(before).clicked() {
                self.reopen();
                ui.close();
            }
        }
        let names = names(build);
        if names.is_empty() {
            ui.weak(format!("No file in recordings/{build}"));
        }
        for name in names {
            if ui.button(&name).clicked() {
                let refused = |reason| format!("cannot open {name}: {reason}");
                if let Some(said) = self.read(build, &name, fix).map_err(refused).transpose() {
                    self.say(ui, said);
                }
                ui.close();
            }
        }
    }

    /// Has the line below the name say what `Save`, `Keep state` or `Open` did.
    fn say(&mut self, ui: &egui::Ui, said: Result<String, String>) {
        self.filed = Some(said);
        let now = ui.input(|input| input.time);
        ui.data_mut(|data| data.insert_temp(egui::Id::unique(SAID_AT), now));
    }

    /// What the line below the name says of the recording: that one with a name has rows
    /// that its file does not have, and that one without a name which the user has worked
    /// on, by a rerecord or a change of its rows, does not stay.
    fn changes(&self) -> Option<String> {
        let rows = self.valid().0;
        match self.name.trim() {
            "" => {
                let worked = self.recording.header.rerecords > 0 || !self.undone.is_empty();
                (rows > 0 && worked).then(|| "No name: the next visit takes its place".into())
            }
            name => self
                .unsaved()
                .then(|| format!("{name} has changes that are not saved")),
        }
    }

    /// Writes the valid rows of the recording to the file of a name, or with a slot the rows
    /// that led to that save state. Returns what the panel says of it.
    fn write(&mut self, build: &str, name: &str, slot: Option<u8>) -> Result<String, String> {
        let (folder, name) = (folder(build), name.trim());
        let path = file(build, name).ok_or("the file has no name")?;
        let failed = |error| format!("cannot create {}: {error}", folder.display());
        fs::create_dir_all(&folder).map_err(failed)?;
        let (rows, left_out) = self.save(&path, slot)?;
        // A backup of that name was of the file as it was, and the window's own can be of
        // changes that the file has since.
        let _ = file(build, &format!("{name}{BACKUP}")).map(fs::remove_file);
        self.backup();
        Ok(match (slot, self.valid().1) {
            (Some(slot), _) => format!("Kept save state {slot} as {name}: {rows} updates"),
            (None, Some(reason)) if left_out > 0 => {
                format!("Saved {name}: {rows} updates, without the {left_out} after them: {reason}")
            }
            (None, _) => format!("Saved {name}: {rows} updates"),
        })
    }

    /// Makes the file of a name the recording of the window. Refused for a file that the
    /// game cannot replay, as far as that shows before the level start: `fix` says whether
    /// ToyStory2Fix is loaded, once the tool knows. Returns what the panel says of a backup.
    fn read(
        &mut self,
        build: &str,
        name: &str,
        fix: Option<bool>,
    ) -> Result<Option<String>, String> {
        let path = file(build, name).ok_or("the recording has no name")?;
        let text = fs::read_to_string(&path).map_err(|error| error.to_string())?;
        let recording = Recording::parse(&text)?;
        let header = &recording.header;
        let fix = fix.is_some_and(|fix| fix != header.toystory2fix);
        let executable = header.executable != self.executable;
        differ(&[(executable, "the executable"), (fix, "ToyStory2Fix")])?;
        let Some(of) = name.strip_suffix(BACKUP) else {
            self.open(recording, name.into());
            return Ok(None);
        };
        // A backup is the recording of its name with changes that the file of that name
        // lacks, and the window has it as the backup of that recording.
        let updates = recording.rows.len();
        let said = format!("Opened the backup of {of}: {updates} updates");
        self.open(recording, of.into());
        let saved = file(build, of).and_then(|file| fs::read_to_string(file).ok());
        let saved = saved.and_then(|text| Recording::parse(&text).ok());
        self.file = saved.map(|saved| saved.rows).unwrap_or_default();
        self.backed = Some((path, self.recording.clone()));
        Ok(Some(said))
    }

    /// Whether it is time to hold the recording against its backup: once in `INTERVAL` for
    /// a window that asks in every frame.
    pub fn backup_due(&mut self, now: Instant) -> bool {
        let due = |checked| now.duration_since(checked) >= INTERVAL;
        let due = self.checked.is_none_or(due);
        if due {
            self.checked = Some(now);
        }
        due
    }

    /// Keeps the backup of a recording with changes that no file has, which are those of
    /// the line below the name: the rows that `Save` would write, as `NAME.backup.toy2rec`
    /// beside the file of its name, or of the name that `Save` would give it, in the folder
    /// of the recording's executable. The window can be without a game then. A backup that
    /// is not of these changes any more, as after `Save`, goes.
    pub fn backup(&mut self) {
        let recording = &self.recording;
        let backup = self.changes().and_then(|_| {
            let mut builds = belt_data::symbol_tables().iter().map(|table| &table.build);
            let build = builds.find(|build| build.sha256 == recording.header.executable)?;
            let name = match self.name.trim() {
                "" => made(level(recording.header.level_file), &names(&build.label)),
                name => name.to_owned(),
            };
            let (header, rows) = (recording.header.clone(), &recording.rows[..self.valid().0]);
            let rows = rows.to_vec();
            let path = file(&build.label, &format!("{name}{BACKUP}"))?;
            Some((path, Recording { header, rows }))
        });
        if backup == self.backed {
            self.no_backup = None;
            return;
        }
        // The text goes to a file of another name, which then takes the place of the backup:
        // a write that is cut short leaves the backup whole. A recording that was never
        // saved can be without its folder.
        self.no_backup = backup.as_ref().and_then(|(path, recording)| {
            let new = path.with_added_extension("new");
            let _ = fs::create_dir_all(path.parent().unwrap_or(path));
            let written = fs::write(&new, recording.write()).and_then(|()| fs::rename(new, path));
            let failed = |error| format!("no backup: cannot write {}: {error}", path.display());
            written.err().map(failed)
        });
        if self.no_backup.is_some() {
            return;
        }
        // A backup under another name goes, and so does one whose changes a file has.
        if let Some((old, _)) = &self.backed
            && backup.as_ref().is_none_or(|(path, _)| path != old)
        {
            let _ = fs::remove_file(old);
        }
        self.backed = backup;
    }
}

/// Draws a button that opens a menu. It is grey while there is a reason why it does not
/// apply, and the pointer shows its text with that reason. A click in the menu leaves it
/// open, so that it can have a field. Returns what the menu's content returned, while the
/// menu is open.
fn menu<R>(
    ui: &mut egui::Ui,
    label: impl Into<egui::WidgetText>,
    text: &str,
    reason: Option<&str>,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let config = MenuConfig::new().close_behavior(CloseOnClickOutside);
    let menu = MenuButton::new(label.into()).config(config);
    let (button, shown) = ui
        .add_enabled_ui(reason.is_none(), |ui| menu.ui(ui, content))
        .inner;
    let text = |ui: &mut egui::Ui| about(ui, text, reason);
    button.on_hover_ui(text).on_disabled_hover_ui(text);
    shown.map(|shown| shown.inner)
}

/// Draws a field for a text that the window holds between its frames and nowhere else, by
/// the grey text of the field. Returns the field and its text.
fn field(ui: &mut egui::Ui, hint: &str, width: f32, enabled: bool) -> (egui::Response, String) {
    let id = egui::Id::unique(hint);
    let mut text: String = ui.data(|data| data.get_temp(id)).unwrap_or_default();
    let edit = egui::TextEdit::singleline(&mut text).hint_text(hint);
    let field = ui.add_enabled(enabled, edit.desired_width(width));
    ui.data_mut(|data| data.insert_temp(id, text.clone()));
    (field, text)
}

/// The row before which the field `go to` holds the game: `490` is the row of update 490, and
/// `+100` and `-100` count from the place. Nothing for a text that is no such number.
fn row_of(text: &str, place: Option<usize>) -> Option<usize> {
    let text = text.trim();
    let number = text.parse::<isize>().ok()?;
    if text.starts_with(['+', '-']) {
        Some(place?.saturating_add_signed(number))
    } else {
        usize::try_from(number - 1).ok()
    }
}

/// The name that `Save` gives a recording without one: its level and the first number that
/// no file of the build has, as in `andys-house-1`.
fn made(level: &str, names: &[String]) -> String {
    let letter = |letter: char| match letter {
        ' ' => Some('-'),
        letter => letter
            .is_ascii_alphanumeric()
            .then_some(letter.to_ascii_lowercase()),
    };
    let level = String::from_iter(level.chars().filter_map(letter));
    let free = |number: &u32| !names.contains(&format!("{level}-{number}"));
    let number = (1..).find(free).unwrap_or_default();
    format!("{level}-{number}")
}

/// The folder of the recordings of a build: `recordings/us` beside the settings file. A
/// recording replays only on the executable that it was made on.
fn folder(build: &str) -> PathBuf {
    let recordings = Settings::beside_the_executable().with_file_name("recordings");
    recordings.join(build)
}

/// The file of a recording with a name: `NAME.toy2rec` in the folder of a build. A name is
/// a file name without a path, and nothing without one.
fn file(build: &str, name: &str) -> Option<PathBuf> {
    let name = std::path::Path::new(name.trim()).file_name()?.to_str()?;
    Some(folder(build).join(format!("{name}{ENDING}")))
}

/// The names of the recordings in the folder of a build, in the order of the alphabet.
fn names(build: &str) -> Vec<String> {
    let files = fs::read_dir(folder(build)).into_iter().flatten().flatten();
    let name = |file: fs::DirEntry| {
        let name = file.file_name().to_str()?.strip_suffix(ENDING)?.to_owned();
        Some(name)
    };
    let mut names = Vec::from_iter(files.filter_map(name));
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::Row;

    const ROW: Row = Row::new(0, 1);

    /// A window with the recording of a visit of Andy's Neighborhood, of four rows, in the
    /// game of a build whose folder of recordings one test has for itself: it is empty.
    fn visit(build: &str) -> Replay {
        let mut builds = belt_data::symbol_tables().iter().map(|table| &table.build);
        let executable = &builds.find(|known| known.label == build).unwrap().sha256;
        let _ = fs::remove_dir_all(folder(build));
        let mut tool = Replay::default();
        tool.executable.clone_from(executable);
        tool.recording.header.executable.clone_from(executable);
        (tool.recording.header.level_file, tool.recording.rows) = (2, vec![ROW; 4]);
        tool
    }

    /// The recording of a file of a build, if there is that file.
    fn read(build: &str, name: &str) -> Option<Recording> {
        let text = fs::read_to_string(file(build, name)?).ok()?;
        Some(Recording::parse(&text).unwrap())
    }

    /// The pointer on `Keep state` and on `Go to end` tells the limits of a kept state in
    /// the words of the design, and the pointer on the control of recording what it turns
    /// on and off.
    #[test]
    fn the_texts_of_the_design() {
        let design = include_str!("../../../../docs/design.md");
        for text in [KEEP_STATE, GO_TO_END, TURN_ON, TURN_OFF] {
            assert!(design.contains(text), "{text}");
        }
    }

    #[test]
    fn the_line_below_the_name() {
        let mut tool = Replay::default();
        tool.recording.rows = vec![ROW; 3];
        // The recording of a visit is a draft, until the user has worked on it.
        assert_eq!(tool.changes(), None);
        tool.recording.header.rerecords = 1;
        let draft = "No name: the next visit takes its place";
        assert_eq!(tool.changes().as_deref(), Some(draft));
        // With a name it stays, and the line tells of rows that its file does not have.
        tool.name = " walk1 ".into();
        let changes = "walk1 has changes that are not saved";
        assert_eq!(tool.changes().as_deref(), Some(changes));
        tool.file = tool.recording.rows.clone();
        assert_eq!(tool.changes(), None);
    }

    #[test]
    fn the_backup_of_a_recording() {
        let (draft, named) = ("andys-neighborhood-1.backup", "walk1.backup");
        let mut tool = visit("czech");
        let delta = |name: &str| read("czech", name).map(|backup| backup.rows[0].delta);
        // The recording of a visit that was only played has none.
        tool.backup();
        assert_eq!(read("czech", draft), None);
        // With a rerecord it has one, under the name that `Save` would give it, with the
        // rows that `Save` would write.
        tool.recording.header.rerecords = 1;
        tool.marked = Some((3, "the tool wrote a value of the game".into()));
        tool.backup();
        let (header, rows) = (tool.recording.header.clone(), vec![ROW; 3]);
        assert_eq!(read("czech", draft), Some(Recording { header, rows }));
        // Nothing is written while nothing changes: a file that is gone stays away.
        fs::remove_file(file("czech", draft).unwrap()).unwrap();
        tool.backup();
        assert_eq!(delta(draft), None);
        tool.recording.rows[0].delta = 2;
        tool.backup();
        assert_eq!(delta(draft), Some(2));
        // With a name the backup is beside the file of that name, and the other one goes.
        tool.name = "walk1".into();
        tool.backup();
        assert_eq!((delta(draft), delta(named)), (None, Some(2)));
        // A backup whose changes the file has goes, and comes back with the next ones.
        tool.file = tool.recording.rows[..3].to_vec();
        tool.backup();
        assert_eq!(delta(named), None);
        tool.file.clear();
        tool.backup();
        assert_eq!(delta(named), Some(2));
        // A write that fails leaves the backup whole, and the line has the reason until
        // the recording is as its backup again, or a write succeeds.
        let new = file("czech", named).unwrap().with_added_extension("new");
        fs::create_dir(&new).unwrap();
        for (changed, fails) in [(3, true), (2, false), (3, true)] {
            tool.recording.rows[0].delta = changed;
            tool.backup();
            assert_eq!((tool.no_backup.is_some(), delta(named)), (fails, Some(2)));
        }
        let reason = tool.no_backup.clone().unwrap_or_default();
        assert!(reason.starts_with("no backup: cannot write "), "{reason}");
        fs::remove_dir(new).unwrap();
        tool.backup();
        assert_eq!((&tool.no_backup, delta(named)), (&None, Some(3)));
        // `Save` writes the file of the name, and the backup goes.
        tool.write("czech", "walk1", None).unwrap();
        assert_eq!(names("czech"), ["walk1"]);
        fs::remove_dir_all(folder("czech")).unwrap();
    }

    #[test]
    fn a_backup_opens_as_the_recording_of_its_name() {
        let mut tool = visit("danish");
        tool.name = "walk1".into();
        tool.write("danish", "walk1", None).unwrap();
        tool.recording.rows[1].delta = 2;
        tool.backup();
        assert_eq!(names("danish"), ["walk1", "walk1.backup"]);
        // In another window: the rows of the backup under the name of the recording, with
        // the changes that its file does not have.
        let mut window = Replay {
            executable: tool.executable.clone(),
            ..Replay::default()
        };
        let said = "Opened the backup of walk1: 4 updates";
        let opened = window.read("danish", "walk1.backup", None);
        assert_eq!(opened, Ok(Some(said.into())));
        assert_eq!(
            (&window.name, &window.recording),
            (&tool.name, &tool.recording)
        );
        let changes = "walk1 has changes that are not saved";
        assert_eq!(window.changes().as_deref(), Some(changes));
        // `Save` there puts them into that file, and the backup goes.
        window.write("danish", "walk1", None).unwrap();
        assert_eq!(names("danish"), ["walk1"]);
        assert_eq!(read("danish", "walk1"), Some(tool.recording));
        fs::remove_dir_all(folder("danish")).unwrap();
    }

    #[test]
    fn a_backup_is_due_once_in_its_interval() {
        let (mut tool, start) = (Replay::default(), Instant::now());
        let due = [0, 1, 2, 3, 4].map(|half| tool.backup_due(start + INTERVAL / 2 * half));
        assert_eq!(due, [true, false, true, false, true]);
    }

    #[test]
    fn the_file_of_a_name() {
        let file = |name: &str| {
            let file = file("us", name)?;
            Some(file.strip_prefix(folder("us")).unwrap().to_owned())
        };
        // A name keeps its dots, and loses the path in front of it.
        assert_eq!(file("run.v2"), Some("run.v2.toy2rec".into()));
        assert_eq!(file(" ../other/run "), Some("run.toy2rec".into()));
        for nameless in ["", " ", "..", "/"] {
            assert_eq!(file(nameless), None, "{nameless:?}");
        }
    }

    #[test]
    fn the_name_that_save_makes() {
        let names = ["andys-house-1", "andys-house-3", "walk1"].map(String::from);
        assert_eq!(made("Andy's House", &names), "andys-house-2");
        assert_eq!(made("Al's Toy Barn", &names), "als-toy-barn-1");
        assert_eq!(made("the level", &[]), "the-level-1");
    }

    #[test]
    fn the_row_of_go_to_update() {
        // A number is an update, and the game is held before it.
        assert_eq!(row_of("490", None), Some(489));
        assert_eq!(row_of(" 1 ", Some(7)), Some(0));
        // With a sign it counts from the place, and not below the first row.
        assert_eq!(row_of("+100", Some(489)), Some(589));
        assert_eq!(row_of("-100", Some(589)), Some(489));
        assert_eq!(row_of("-100", Some(7)), Some(0));
        assert_eq!(row_of("+100", None), None);
        for text in ["", "0", "+", "x", "4 9", "++5", "+-5", "1.5", "0x10"] {
            assert_eq!(row_of(text, Some(7)), None, "{text:?}");
        }
    }
}
