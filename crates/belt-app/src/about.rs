//! The About panel: which game the window is connected to, what is loaded with it, the builds
//! of the app and of the agent, the connection, the game data and the files of the tool, and
//! above them, under a header of its own, the block with what the window says of the agent
//! and of ToyStory2Fix in the game's folder.

use std::env::consts::OS;
use std::path::Path;

use belt_data::{hex, known_files};
use belt_protocol::{About, BUILD, Identity, VERSION};
use eframe::egui;
use serde::{Deserialize, Serialize};

use crate::games::file_name;
use crate::install::{self, AGENT_PATH, Fix, Install, Installed};
use crate::link::Source;
use crate::memory::Memory;
use crate::model::{Model, integer};
use crate::releases;
use crate::replay::capital;
use crate::settings::Settings;
use crate::shell;

/// The headers of the two parts of a panel with a block: the block, which says what to do,
/// and the sections, which say what is so.
const BLOCK: &str = "Install and update";
const FACTS: &str = "Info";
const COPY: &str = "Copy as text";
const COPY_ABOUT: &str = "Copies these lines as text, for a report";
/// The box beside that button, and the box beside the button `Install ToyStory2Fix`.
const CHECK: &str = "Check for updates";
const CHECK_ABOUT: &str = "Asks GitHub once whether UtilityBelt has a newer release and, \
    when this panel is shown, whether the ToyStory2Fix of the game has one";
const RESET_ABOUT: &str = "Installs ToyStory2Fix with the options of its release. Unticked, \
    the options that you changed stay as you set them";
/// What the block says in a window that waits for its game.
const START: &str = "Start the game with UtilityBelt.asi in its scripts folder. \
    This window then connects by itself.";
/// What the release is for an executable that the tool has no symbol table for, and why the
/// window then asks for no hook: it names the game's update function to the agent.
const NO_RELEASE: &str = "Not a known release";
const NO_HOOK: &str = "Not installed: without a symbol table the window does not know \
    where the game's update function is";
/// The width that the names of the lines have at least, in points, so that the values of
/// the sections stand below one another: that of the longest name that is no file.
const NAMES: f32 = 86.0;
/// The size of the digits of a hash, in points: 32 of them have room in the narrowest column
/// of values that a first layout has.
const DIGITS: f32 = 11.0;
/// What the agent's file is among those that are loaded from the game's folder.
const THE_AGENT: &str = "The agent of this tool";
/// What a loaded file is whose hash the registry of the known files does not have, and what
/// it is where the file of the folder changed after the game started.
const UNKNOWN: &str = "Unknown";
const CHANGED: &str = "Changed since the game started";

/// What the shell knows of the connected game.
pub struct Game<'a> {
    pub identity: &'a Identity,
    /// What the agent says of itself and of the process. A memory dump has none.
    pub about: Option<&'a About>,
    pub memory: &'a Memory,
    /// The label of the game's build, and of its table the count of the symbols and the
    /// commit of the decompilation that it is made from. An executable without a table has
    /// neither.
    pub build: &'a str,
    pub table: Option<&'a (usize, String)>,
    /// The tables of the build, or why the tools are disabled.
    pub tools: Result<&'a Model, &'a str>,
    /// The SHA-256 of a file of the game's folder that changed after the game started: the
    /// game has not loaded the file with that hash.
    pub changed: Option<[u8; 32]>,
}

/// A section of the panel: its heading, and its lines.
type Section = (&'static str, Vec<Line>);

/// What the panel keeps between runs.
#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// The box `Check for updates`: whether the app asks GitHub for a newer release of
    /// itself and of the ToyStory2Fix that the game has.
    pub check_for_updates: bool,
    /// The releases of ToyStory2Fix that the app installed and that its list of the known
    /// files lacks. They are no setting.
    pub installed: Vec<Installed>,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            check_for_updates: true,
            installed: Vec::new(),
        }
    }
}

impl Kept {
    /// Notes a release that the app has installed, where the list of the known files lacks
    /// its file. A file has one note, the newest.
    pub fn note(&mut self, release: Installed) {
        let other = |sha256: &String| *sha256 != release.sha256;
        if known_files().iter().all(|file| other(&file.sha256)) {
            self.installed.retain(|noted| other(&noted.sha256));
            self.installed.push(release);
        }
    }

    /// The part as `Reset settings` leaves it: as at a first start, with what the app
    /// installed, which is no setting.
    pub fn reset(self) -> Self {
        Self {
            installed: self.installed,
            ..Self::default()
        }
    }
}

/// A line of the panel.
struct Line {
    name: String,
    value: String,
    /// Whether the value is a warning.
    warns: bool,
    /// Whether the name stands above the value, which then has the width of the panel.
    above: bool,
    /// The address that the first part of the value is a link to.
    link: Option<String>,
}

fn line(name: &str, value: impl Into<String>) -> Line {
    Line {
        name: name.into(),
        value: value.into(),
        warns: false,
        above: false,
        link: None,
    }
}

fn warning(name: &str, value: impl Into<String>) -> Line {
    Line {
        warns: true,
        ..line(name, value)
    }
}

/// A line with a path, which is long: of a file or a folder, or of a loaded file with what
/// is known of it.
fn long(name: &str, value: impl Into<String>) -> Line {
    Line {
        above: true,
        ..line(name, value)
    }
}

/// The block above the sections of the panel.
pub struct Block<'a> {
    /// The lines on the agent and on ToyStory2Fix in the game's folder.
    pub lines: &'a [install::Line],
    /// The destination of the install buttons.
    pub folder: Option<&'a Path>,
    /// Below them, what the last install says of itself, or why it did nothing.
    pub installed: Option<&'a Result<String, String>>,
    /// Whether an install of ToyStory2Fix can keep the options that the user changed in
    /// the INI of the folder, where the folder has one: the button has the box beside it
    /// then, and where the install cannot, a sentence that says so.
    pub keeps: Option<bool>,
    /// That box: whether the install takes the INI of the release as it is all the same.
    /// No window starts with it ticked.
    pub reset: &'a mut bool,
}

impl Block<'_> {
    /// Draws the block under its header, with the line of a window that waits for its game
    /// where it has no line on the agent, and below it a line and the header of the
    /// sections. A block that has nothing to say draws nothing. Returns the install that
    /// the button that was clicked starts.
    fn ui(&mut self, ui: &mut egui::Ui, waits: bool) -> Option<Install> {
        let warn = ui.visuals().warn_fg_color;
        let start = waits && self.lines.iter().all(|line| line.label.is_none());
        if !start && self.lines.is_empty() && self.installed.is_none() {
            return None;
        }
        ui.strong(BLOCK);
        if start {
            ui.label(START);
        }
        if let Some(folder) = self.folder
            && self.lines.iter().any(|line| line.install.is_some())
        {
            ui.label(format!("Install folder: {}", folder.display()));
        }
        let mut clicked = None;
        // The block changes at a click, and its next button can stand where the last one
        // stood: of quick clicks in a row a button takes the first alone.
        let first = |button: &egui::Response| !button.double_clicked() && !button.triple_clicked();
        for line in self.lines {
            // A line on the agent is a warning.
            let text = egui::RichText::new(&line.text);
            let text = match line.label {
                Some(_) => text.color(warn),
                None => text,
            };
            match &line.link {
                // The link stands behind the text, a space away from it.
                Some((link, address)) => {
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    let space = ui.fonts_mut(|fonts| fonts.glyph_width(&font, ' '));
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = space;
                        ui.label(text);
                        ui.hyperlink_to(link, address);
                    });
                }
                None => {
                    ui.label(text);
                }
            }
            match line.install {
                Some(Install::Agent | Install::App) => {
                    let button = ui.button(match line.install {
                        Some(Install::App) => install::UPDATE,
                        _ => install::INSTALL,
                    });
                    if button.clicked() && first(&button) {
                        clicked = line.install;
                    }
                }
                Some(Install::Fix) => {
                    ui.horizontal_wrapped(|ui| {
                        let button = ui.button(install::INSTALL_FIX);
                        if button.clicked() && first(&button) {
                            clicked = line.install;
                        }
                        match self.keeps {
                            Some(true) => {
                                let reset = ui.checkbox(self.reset, install::RESET);
                                reset.on_hover_text(RESET_ABOUT);
                            }
                            Some(false) => {
                                ui.label(install::REPLACES);
                            }
                            None => {}
                        }
                    });
                }
                None => {}
            }
        }
        match self.installed {
            Some(Ok(line)) => {
                ui.label(line);
            }
            Some(Err(line)) => {
                ui.colored_label(warn, line);
            }
            None => {}
        }
        ui.separator();
        ui.strong(FACTS);
        clicked
    }
}

/// Draws the panel, for the connected game or with the reason why the window has none.
/// Returns the install that the button of its block that was clicked starts.
pub fn ui(
    ui: &mut egui::Ui,
    source: &Source,
    settings: &Settings,
    game: Result<&Game<'_>, &str>,
    block: &mut Block<'_>,
    kept: &mut Kept,
) -> Option<Install> {
    let list = shell::scroll().auto_shrink(false);
    let panel = |ui: &mut egui::Ui| {
        // A window without a game waits for one, unless it is to show a memory dump.
        let waits = game.is_err() && matches!(source, Source::Agent(_));
        let clicked = block.ui(ui, waits);
        let sections = sections(source, settings, game, &kept.installed);
        ui.horizontal(|ui| {
            if ui.button(COPY).on_hover_text(COPY_ABOUT).clicked() {
                ui.ctx().copy_text(text(&sections));
            }
            let check = ui.checkbox(&mut kept.check_for_updates, CHECK);
            check.on_hover_text(CHECK_ABOUT);
        });
        draw(ui, &sections);
        clicked
    };
    list.show(ui, panel).inner
}

/// Draws the sections: each a heading over its lines, the names in one column and the
/// values in another, or a name above its value. A value that is longer than its row takes
/// several rows.
fn draw(ui: &mut egui::Ui, sections: &[Section]) {
    let warn = ui.visuals().warn_fg_color;
    let part = |ui: &mut egui::Ui, value: &str, warns: bool| {
        let text = egui::RichText::new(value);
        let text = if warns { text.color(warn) } else { text };
        if value.len() != 64 || !value.bytes().all(|digit| digit.is_ascii_hexdigit()) {
            ui.label(text);
            return;
        }
        // A hash has digits of one width, and two rows of 32 where a row does not hold
        // the 64.
        let font = egui::FontId::monospace(DIGITS);
        let digit = ui.fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
        let row = if 64.0 * digit > ui.available_width() {
            32.0
        } else {
            64.0
        };
        ui.scope(|ui| {
            ui.set_max_width(row * digit + 1.0);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            ui.label(text.font(font));
        });
    };
    for (heading, lines) in sections {
        ui.add_space(4.0);
        ui.strong(*heading);
        let width = ui.available_width();
        for line in lines {
            let (name, value) = (&line.name, &line.value);
            if line.above {
                // Each part of the value in a row of its own, a little further right, the
                // first as a link where the line has an address for it.
                ui.label(name);
                let parts = |ui: &mut egui::Ui| {
                    let mut values = value.split('\n');
                    if let Some(address) = &line.link {
                        ui.hyperlink_to(values.next().unwrap_or_default(), address);
                    }
                    values.for_each(|value| part(ui, value, line.warns));
                };
                ui.indent(name, parts);
                continue;
            }
            // With a width that is not infinite the grid wraps a value, and with two
            // columns it does so at the right edge of the panel.
            let grid = egui::Grid::new((heading, name)).num_columns(2);
            let grid = grid.min_col_width(NAMES).max_col_width(width);
            grid.min_row_height(0.0).show(ui, |ui| {
                ui.label(name);
                part(ui, value, line.warns);
                ui.end_row();
            });
        }
    }
}

/// The sections as text: each heading, and below it a line for each name with its value,
/// the parts of a value in one row, and every space a plain one.
fn text(sections: &[Section]) -> String {
    let mut text = String::new();
    for (heading, lines) in sections {
        text += &format!("{heading}\n");
        for Line { name, value, .. } in lines {
            let value = value.replace('\n', ", ").replace('\u{a0}', " ");
            text += &format!("  {name}: {value}\n");
        }
    }
    text
}

/// The sections of the panel. A loaded file has two parts in its value: what the file is,
/// and its hash, each in a row of its own. `installed` are the releases of ToyStory2Fix
/// that the app installed.
fn sections(
    source: &Source,
    settings: &Settings,
    game: Result<&Game<'_>, &str>,
    installed: &[Installed],
) -> Vec<Section> {
    let agent = game.ok().and_then(|game| game.about);
    let live = matches!(source, Source::Agent(_));
    let mut sections = Vec::new();

    // The system and the word behind it stay in one row: the space between them is one
    // at which no row ends.
    let app = format!("{BUILD}, {}\u{a0}build", capitalized(OS));
    let mut lines = vec![line("App", app)];
    match (game, agent) {
        (Ok(_), Some(about)) if about.build != BUILD => {
            let other = format!("{}: not the build of the app", about.build);
            lines.push(warning("Agent", other));
        }
        (Ok(_), Some(about)) => lines.push(line("Agent", &about.build)),
        (Ok(game), None) => {
            let version = game.identity.version;
            let none = format!("None: a memory dump, made with protocol {version}");
            lines.push(line("Agent", none));
        }
        (Err(_), _) => {}
    }
    lines.push(line("Protocol", VERSION.to_string()));
    sections.push(("UtilityBelt", lines));

    let mut lines = vec![match source {
        Source::Agent(port) => line("Address", format!("127.0.0.1:{port}")),
        Source::Dump(path) => long("Memory dump", path.display().to_string()),
    }];
    match game {
        Ok(game) => {
            // Nothing hooks a memory dump.
            match game.memory.status.filter(|_| live) {
                Some(status) if status.hooked => lines.push(line("Update hook", "Installed")),
                Some(_) if game.table.is_none() => lines.push(warning("Update hook", NO_HOOK)),
                Some(_) => lines.push(warning("Update hook", "Not installed")),
                None => {}
            }
            if let Some(reason) = &game.memory.refused {
                lines.push(warning("Refused", reason));
            }
        }
        Err(reason) => lines.push(warning("Not connected", reason)),
    }
    sections.push(("Connection", lines));

    if let Ok(game) = game {
        let identity = game.identity;
        let mut lines = vec![
            match game.table {
                Some(_) => line("Release", capitalized(game.build)),
                None => warning("Release", NO_RELEASE),
            },
            long("Executable", &identity.exe_path),
            line("SHA-256", hex(&identity.exe_sha256)),
        ];
        // The header of the image has the time at which the linker made the executable,
        // eight bytes behind the signature that its offset 0x3C leads to.
        let header = game
            .memory
            .get(identity.image_base, 0x400)
            .unwrap_or_default();
        let signature = header
            .get(0x3C..0x40)
            .map_or(0, |at| integer(at, false) as usize);
        if let Some(stamp) = header.get(signature + 8..signature + 12) {
            lines.push(line("Built", date(integer(stamp, false) as u32)));
        }
        let process = format!("{}, loaded at {:#010X}", identity.pid, identity.image_base);
        lines.push(line("Process", process));
        if let Err(disabled) = game.tools {
            lines.push(warning("Tools", format!("Disabled: {disabled}")));
        }
        sections.push(("Game", lines));
    }

    if let Ok(game) = game
        && let Some((symbols, commit)) = game.table
    {
        let commit = commit.get(..10).unwrap_or(commit);
        let mut lines = vec![
            line("Symbol table", format!("{}, {symbols} symbols", game.build)),
            line("Decompilation", format!("Commit {commit}")),
        ];
        if let Ok(model) = game.tools {
            let values = || model.groups.iter().flat_map(|(_, values)| values);
            let known = values().count();
            let known = match values().filter(|value| value.at.is_err()).count() {
                0 => known.to_string(),
                lacks => format!("{known}, {lacks} of them not in this executable"),
            };
            lines.push(line("Known values", known));
        }
        sections.push(("Game data", lines));
    }

    let path = settings.path();
    let mut lines = vec![match &settings.failure {
        Some(reason) => warning("Settings", format!("Not kept: {reason}")),
        None => long("Settings", path.display().to_string()),
    }];
    let recordings = path.with_file_name("recordings");
    lines.push(long("Recordings", recordings.display().to_string()));
    // The agent writes its log beside the game's executable.
    if let (Ok(game), true) = (game, live) {
        let executable = &game.identity.exe_path;
        let folder = executable.strip_suffix(file_name(executable));
        let log = format!("{}UtilityBelt.log", folder.unwrap_or_default());
        lines.push(long("Agent's log", log));
    }
    sections.push(("Files", lines));

    if let Some(about) = agent {
        let changed = game.ok().and_then(|game| game.changed);
        let loaded = |(path, sha256): &(String, Option<[u8; 32]>)| {
            let Some(sha256) = sha256 else {
                return long(path, "The file cannot be read");
            };
            // The hash is of the file that is there now, which the game has not loaded.
            if changed == Some(*sha256) {
                return long(path, CHANGED);
            }
            // What the file is: the agent, by its name, or the file of a release, by its
            // hash, as a link to the page of that release.
            let (what, link) = match install::release_of(sha256, installed) {
                _ if file_name(path).eq_ignore_ascii_case(file_name(AGENT_PATH)) => {
                    (THE_AGENT.into(), None)
                }
                Some((repository, release, _)) => {
                    let page = releases::page(repository, release);
                    (format!("{repository} {release}"), Some(page))
                }
                None => (UNKNOWN.into(), None),
            };
            Line {
                link,
                ..long(path, format!("{what}\n{}", hex(sha256)))
            }
        };
        let mut lines = Vec::from_iter(about.modules.iter().map(loaded));
        if Fix::loaded(&about.modules, installed) == Fix::Missing {
            lines.push(line("ToyStory2Fix", "Not loaded"));
        }
        sections.push(("Loaded from the game's folder", lines));
    }
    sections
}

/// A word with its first letter as a capital, and a word of two letters in capitals: `US`
/// and `Polish` for the labels of two builds.
fn capitalized(word: &str) -> String {
    match word.len() {
        2 => word.to_uppercase(),
        _ => capital(word),
    }
}

/// The day of a time in seconds since 1970, as `1999-10-29`.
fn date(seconds: u32) -> String {
    // In days since the first of March of the year 0, a leap day is the last of its year.
    let days = seconds / 86_400 + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let (day, month) = (day - (153 * month + 2) / 5 + 1, (month + 2) % 12 + 1);
    let year = year + 400 * era + u32::from(month < 3);
    format!("{year}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::tests::note;
    use crate::link;
    use crate::model::tests::us;

    const BASE: u32 = 0x0040_0000;

    /// The memory of a game with what the panel asks of it, with the hook or without. The
    /// game's memory is all zero but for the header of its image, which has the time stamp
    /// of the US executable.
    fn memory(hooked: bool) -> Memory {
        let mut game = link::tests::Game {
            zeros: 0..u32::MAX,
            ..Default::default()
        };
        (game.status.synced, game.status.hooked) = (hooked, hooked);
        game.write(BASE + 0x3C, &[0x80]);
        game.write(BASE + 0x88, &0x3819_79B4_u32.to_le_bytes());
        let mut memory = Memory::default();
        memory.want(BASE, 0x400);
        memory.read(&mut game).unwrap();
        memory
    }

    fn identity() -> Identity {
        Identity {
            version: VERSION,
            pid: 324,
            exe_path: r"C:\Users\Woody\Toy Story 2\toy2.exe".into(),
            exe_sha256: [0xAB; 32],
            image_base: BASE,
            image_size: 0x00A7_F000,
        }
    }

    /// The settings of an app in a folder that has no file.
    fn settings() -> Settings {
        Settings::load("/home/woody/belt/utilitybelt.json".into()).0
    }

    /// The names of the lines that are warnings.
    fn warnings(sections: &[Section]) -> Vec<&str> {
        let lines = sections.iter().flat_map(|(_, lines)| lines);
        let warnings = lines
            .filter(|line| line.warns)
            .map(|line| line.name.as_str());
        warnings.collect()
    }

    #[test]
    fn the_lines_beside_a_game_and_the_text_of_the_copy() {
        let (model, identity) = (us(), identity());
        // The loader is the file of a release, which the registry of the known files has.
        let loader = "096651439bbb95c823c139a8dcc3ea767a7fe6ebd1ee9c9e2c417dd4af7a421b";
        let byte = |at| u8::from_str_radix(&loader[2 * at..2 * at + 2], 16).unwrap();
        let about = About {
            build: BUILD.into(),
            modules: vec![
                ("DSOUND.dll".into(), Some(std::array::from_fn(byte))),
                (r"scripts\Other.asi".into(), None),
                (r"scripts\ToyStory2Fix.asi".into(), Some([0x4C; 32])),
                (r"scripts\UtilityBelt.asi".into(), Some([0x21; 32])),
            ],
        };
        let table = (3233, "39cbb288b3b712edd7b7e69e3ef35840a8d186cb".to_owned());
        let game = Game {
            identity: &identity,
            about: Some(&about),
            memory: &memory(true),
            build: "us",
            table: Some(&table),
            tools: Ok(&model),
            changed: None,
        };
        let (source, settings) = (Source::Agent(21720), settings());
        let known = model.groups.iter().map(|(_, values)| values.len());
        let expected = format!(
            r"UtilityBelt
  App: {BUILD}, {system} build
  Agent: {BUILD}
  Protocol: {VERSION}
Connection
  Address: 127.0.0.1:21720
  Update hook: Installed
Game
  Release: US
  Executable: C:\Users\Woody\Toy Story 2\toy2.exe
  SHA-256: {exe}
  Built: 1999-10-29
  Process: 324, loaded at 0x00400000
Game data
  Symbol table: us, 3233 symbols
  Decompilation: Commit 39cbb288b3
  Known values: {known}
Files
  Settings: /home/woody/belt/utilitybelt.json
  Recordings: /home/woody/belt/recordings
  Agent's log: C:\Users\Woody\Toy Story 2\UtilityBelt.log
Loaded from the game's folder
  DSOUND.dll: elishacloud/dxwrapper v1.0.2383.20, {loader}
  scripts\Other.asi: The file cannot be read
  scripts\ToyStory2Fix.asi: Unknown, {fix}
  scripts\UtilityBelt.asi: The agent of this tool, {agent}
",
            exe = "ab".repeat(32),
            fix = "4c".repeat(32),
            agent = "21".repeat(32),
            system = capitalized(OS),
            known = known.sum::<usize>(),
        );
        let shown = sections(&source, &settings, Ok(&game), &[]);
        assert_eq!(text(&shown), expected);
        // Nothing of it is a warning. The panel has the hash of a loaded file as a part of
        // its own, below what the file is.
        assert_eq!(warnings(&shown), [""; 0]);
        let parts = |line: &Line| Vec::from_iter(line.value.split('\n').map(str::to_owned));
        let loaded = &shown.last().unwrap().1;
        assert_eq!(parts(&loaded[1]), ["The file cannot be read"]);
        assert_eq!(parts(&loaded[3]), [THE_AGENT, &"21".repeat(32)]);
        // The file of a release is a link to the page of that release, and no other line
        // of the panel is a link.
        let page = "https://github.com/elishacloud/dxwrapper/releases/tag/v1.0.2383.20";
        let lines = shown.iter().flat_map(|(_, lines)| lines);
        let links =
            Vec::from_iter(lines.filter_map(|line| Some((&line.name, line.link.as_ref()?))));
        assert_eq!(links, [(&"DSOUND.dll".to_owned(), &page.to_owned())]);

        // A ToyStory2Fix that the list of the known files lacks is the release that the
        // app installed, by the note of it, and a link to the page of that release.
        let installed = [note(&"4c".repeat(32), "v1.4.0", &[])];
        let shown = sections(&source, &settings, Ok(&game), &installed);
        let fix = &shown.last().unwrap().1[2];
        let named = ["cheeseandcereal/ToyStory2Fix v1.4.0", &"4c".repeat(32)];
        assert_eq!(parts(fix), named);
        let page = "https://github.com/cheeseandcereal/ToyStory2Fix/releases/tag/v1.4.0";
        assert_eq!(fix.link.as_deref(), Some(page));
        // Where that file changed after the game started, the game has loaded another
        // one: the line names no release and has no hash.
        let changed = Game {
            changed: Some([0x4C; 32]),
            ..game
        };
        let shown = sections(&source, &settings, Ok(&changed), &installed);
        let loaded = &shown.last().unwrap().1;
        assert_eq!(parts(&loaded[2]), [CHANGED]);
        assert_eq!((&loaded[2].link, loaded[2].warns), (&None, false));
        assert_eq!(parts(&loaded[3]), [THE_AGENT, &"21".repeat(32)]);
    }

    #[test]
    fn the_app_notes_a_release_that_its_list_lacks() {
        let mut kept = Kept::default();
        // The file of a release of the list needs no note.
        let listed = "569795cec8cdf78d371a84c9ea867187c42b1c5283f57536a19ff2ef1141f7ad";
        kept.note(note(listed, "v1.3.1", &[]));
        assert_eq!(kept.installed, []);
        // A file that the list lacks has one, and with another release that one alone.
        let (first, second) = ("4c".repeat(32), "4d".repeat(32));
        kept.note(note(&first, "v1.4.0", &[]));
        kept.note(note(&second, "v1.5.0", &[]));
        kept.note(note(&first, "v1.4.0", &[]));
        kept.note(note(&second, "v1.5.1", &[]));
        let noted = [note(&first, "v1.4.0", &[]), note(&second, "v1.5.1", &[])];
        assert_eq!(kept.installed, noted);
        // `Reset settings` leaves the notes, which are no setting.
        kept.check_for_updates = false;
        let kept = kept.reset();
        assert!(kept.check_for_updates && kept.installed == noted);

        // A note is read as it is written, with the options of its release.
        let with = note(&second, "v1.5.1", &[("Fullscreen", "true")]);
        let written = serde_json::to_value(&with).unwrap();
        assert_eq!(written["defaults"]["Fullscreen"], "true");
        assert_eq!(serde_json::from_value::<Installed>(written).unwrap(), with);
    }

    #[test]
    fn what_does_not_fit_is_a_warning() {
        let (model, identity) = (us(), identity());
        // An agent of another build without ToyStory2Fix, a game without the hook, and a
        // settings file that cannot be written.
        let about = About {
            build: "0.1.0 (0000000, 2026-01-01)".into(),
            modules: Vec::new(),
        };
        let table = (3051, "39cbb288b3".to_owned());
        let game = Game {
            identity: &identity,
            about: Some(&about),
            memory: &memory(false),
            build: "uk",
            table: Some(&table),
            tools: Ok(&model),
            changed: None,
        };
        let (source, mut unkept) = (Source::Agent(21720), settings());
        unkept.failure = Some("cannot write the file".into());
        let shown = sections(&source, &unkept, Ok(&game), &[]);
        assert_eq!(warnings(&shown), ["Agent", "Update hook", "Settings"]);
        let shown = text(&shown);
        for line in [
            "Release: UK\n",
            "ToyStory2Fix: Not loaded\n",
            "Agent: 0.1.0 (0000000, 2026-01-01): not the build of the app\n",
            "Update hook: Not installed\n",
            "Settings: Not kept: cannot write the file\n",
        ] {
            assert!(shown.contains(line), "{line} in {shown}");
        }

        // An executable that is no known release: the panel has what it can know of it.
        let unknown = Game {
            build: "",
            table: None,
            tools: Err("unsupported build: no symbol table for this executable"),
            ..game
        };
        let shown = sections(&source, &settings(), Ok(&unknown), &[]);
        let headings = Vec::from_iter(shown.iter().map(|(heading, _)| *heading));
        let all = [
            "UtilityBelt",
            "Connection",
            "Game",
            "Files",
            "Loaded from the game's folder",
        ];
        assert_eq!(headings, all);
        assert_eq!(
            warnings(&shown),
            ["Agent", "Update hook", "Release", "Tools"]
        );
        let shown = text(&shown);
        for line in [
            "Release: Not a known release\n",
            "SHA-256: abab",
            "Built: 1999-10-29\n",
            "Tools: Disabled: unsupported build: no symbol table for this executable\n",
            "Update hook: Not installed: without a symbol table",
        ] {
            assert!(shown.contains(line), "{line} in {shown}");
        }

        // A known release that is loaded at another address has its table: no such reason.
        let tools = Err("unsupported build: loaded at 0x00500000");
        let shown = text(&sections(
            &source,
            &settings(),
            Ok(&Game { tools, ..game }),
            &[],
        ));
        assert!(shown.contains("Update hook: Not installed\n"), "{shown}");

        // Without a game the window has the lines that need none.
        let shown = sections(&source, &settings(), Err("no reply"), &[]);
        let headings = Vec::from_iter(shown.iter().map(|(heading, _)| *heading));
        assert_eq!(headings, ["UtilityBelt", "Connection", "Files"]);
        assert_eq!(warnings(&shown), ["Not connected"]);
    }

    #[test]
    fn the_lines_beside_a_memory_dump() {
        let (model, identity) = (us(), identity());
        // A dump has the status of the game that it was made of, and no agent.
        let table = (3233, "39cbb288b3".to_owned());
        let game = Game {
            identity: &identity,
            about: None,
            memory: &memory(true),
            build: "us",
            table: Some(&table),
            tools: Ok(&model),
            changed: None,
        };
        let source = Source::Dump("/home/woody/dumps/level-01.dump".into());
        let shown = text(&sections(&source, &settings(), Ok(&game), &[]));
        let agent = format!("Agent: None: a memory dump, made with protocol {VERSION}\n");
        assert!(shown.contains(&agent), "{shown}");
        let dump = "Connection\n  Memory dump: /home/woody/dumps/level-01.dump\nGame\n";
        assert!(shown.contains(dump), "{shown}");
        for absent in ["Loaded from", "Update hook", "Agent's log"] {
            assert!(!shown.contains(absent), "{absent} in {shown}");
        }
    }

    #[test]
    fn dates() {
        // The time stamps of the US, the UK and the Finnish executable, the first and the
        // last time that fit, and the days around a leap day.
        for (seconds, day) in [
            (0x3819_79B4, "1999-10-29"),
            (0x3883_95FF, "2000-01-17"),
            (0x38AB_17A6, "2000-02-16"),
            (0, "1970-01-01"),
            (u32::MAX, "2106-02-07"),
            (951_782_399, "2000-02-28"),
            (951_782_400, "2000-02-29"),
            (951_868_800, "2000-03-01"),
            (1_709_251_199, "2024-02-29"),
            (4_107_542_400, "2100-03-01"),
        ] {
            assert_eq!(date(seconds), day, "{seconds}");
        }
    }
}
