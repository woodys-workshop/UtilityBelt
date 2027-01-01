//! The agent's file inside the app, what the folder of the app's game has of it and of
//! ToyStory2Fix, the lines that the window has for the two and for a newer release of the
//! app itself, their installs, and the one function of the app that replaces files.

use std::collections::BTreeMap;
use std::env::consts::{ARCH, OS};
use std::fmt::Display;
use std::io::{self, Cursor, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};
use std::{env, fs, process, slice, thread};

use belt_data::{carry, hex, ini_settings, known_file};
use belt_protocol::{OTHER_VERSION, VERSION};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use crate::cli;
use crate::games::{self, EXECUTABLE, LOADER, file_name};
use crate::link::Source;
use crate::releases::{self, APP_ASSET, APP_REPOSITORY, ASSET, LIMIT, REPOSITORY};

/// The agent's file, in an app that `cargo xtask dist` built. No other build has one.
#[cfg(feature = "agent")]
pub const AGENT: Option<&[u8]> = Some(include_bytes!(env!("UTILITYBELT_AGENT")));
#[cfg(not(feature = "agent"))]
pub const AGENT: Option<&[u8]> = None;

/// The folder of the ASI files in a game's folder, and the agent's file, ToyStory2Fix and
/// its INI by their paths from the game's folder. The folder can have each name in any case.
const SCRIPTS: &str = "scripts";
pub const AGENT_PATH: &str = "scripts/UtilityBelt.asi";
const FIX_PATH: &str = "scripts/ToyStory2Fix.asi";
const INI_PATH: &str = "scripts/ToyStory2Fix.ini";
/// The four files that every release of ToyStory2Fix has, by their paths in its archive,
/// which are their paths from a game's folder: the two of the ASI loader first.
const FIX_FILES: [&str; 4] = [LOADER, "dsound.ini", FIX_PATH, INI_PATH];
/// What ToyStory2Fix needs for its enhanced controller support. Not every release has it.
const SDL_PATH: &str = "SDL3.dll";
/// The app in the archive of a release of UtilityBelt, which is the one for Windows. The
/// app for another system is an asset of its own, as `utilitybelt-linux-x86_64`.
const WINDOWS_APP: &str = "utilitybelt.exe";
/// The folder beside `toy2.exe`, or beside the app, for what an install replaces: each
/// install that moves a file has a folder with the next free number there.
const BACKUPS: &str = "UtilityBelt-backups";
/// How often the window looks at the folder of its game, and how long the port has to
/// refuse the connection beside that game before the window says that nothing listens.
const INTERVAL: Duration = Duration::from_secs(2);
const SILENCE: Duration = Duration::from_secs(5);

/// The two buttons of a line, the box beside the second, and what the top bar says of a
/// line on the agent while the app is connected: short, so that a bar of 851 pixels has
/// `Slow motion` and `Run` whole behind it.
pub const INSTALL: &str = "Install agent";
pub const INSTALL_FIX: &str = "Install ToyStory2Fix";
pub const UPDATE: &str = "Update UtilityBelt";
pub const RESET: &str = "Reset its options";
/// What stands in the place of that box where an install keeps no option of the INI that
/// is there, and what such an install says of the options.
pub const REPLACES: &str = "Its options will be those of the release. The ToyStory2Fix.ini \
    that is there moves to UtilityBelt-backups.";
const OF_THE_RELEASE: &str = "Its options are those of the release.";
const MISMATCH: &str = "Agent mismatch";
const RESTART_THE_GAME: &str = "Restart the game";
/// The sentences of the lines.
const OTHER: &str = "The UtilityBelt.asi in the game is of another version than this app.";
const NEWER: &str = "It is the newer one: the app that it came with works with it.";
const NOT_OURS: &str = "The UtilityBelt.asi in the game is not the one of this app.";
const RESTART: &str = "The UtilityBelt.asi of this app is in the game's folder. \
    Restart the game to load it.";
const OVERRIDE: &str = "If it does not load it then, a DLL override of its Wine prefix keeps \
    the dsound.dll of its folder out: set dsound to native,builtin.";
const COPY: &str = "Copy the UtilityBelt.asi that came with this app into the scripts folder \
    of the game, and start the game again.";
const NOT_CARRIED: &str = "This build of the app carries no UtilityBelt.asi.";
/// What an install says when it has written the file, and when the file was there.
const INSTALLED: &str = "Installed UtilityBelt.asi.";
const THERE: &str = "The UtilityBelt.asi of this app is in the folder already.";
/// What the top bar says of a newer release of UtilityBelt, the line of an app whose
/// executable an update has replaced with its label there, and what an update says.
pub const UPDATE_AVAILABLE: &str = "Update available";
const UPDATED: &str = "UtilityBelt has been updated. Restart it to use the new version.";
const RESTART_THE_APP: &str = "Restart UtilityBelt";
const RESTART_APP: &str = "Restart UtilityBelt to use it.";
const AGENT_UPDATED: &str = "Installed its UtilityBelt.asi.";
const RESTART_GAME: &str = "Restart the game to load it.";
/// What an install of ToyStory2Fix says about another ASI loader and when the fix loads.
const OTHER_LOADER: &str = "The ASI loader in the folder is not the one of this release: \
    dsound.dll and dsound.ini stay as they are.";
const NEXT_START: &str = "ToyStory2Fix will load the next time you start the game.";
/// The sentences of the lines on ToyStory2Fix, each with a link behind it, and the line
/// for a question that GitHub did not answer.
const NEWER_RELEASE: &str = "Newer release:";
const BEST: &str = "The game and tool work best with";
const OURS: &str = "cheeseandcereal's ToyStory2Fix";
const NOT_ASKED: &str = "Could not ask GitHub for a newer release:";
/// The line on a ToyStory2Fix that the running game has not loaded.
const CHANGED: &str = "The ToyStory2Fix in the game's folder has changed since the game \
    started. Restart the game to load it.";
/// What the window says while an install of ToyStory2Fix or an update is under way.
const DOWNLOADING: &str = "Downloading ToyStory2Fix.";
const DOWNLOADING_APP: &str = "Downloading UtilityBelt.";
/// What a folder lacks for an agent to load, behind `The game in FOLDER has` and `it has`.
const NO_LOADER: &str = "no ASI loader, which loads UtilityBelt.asi";
const NO_SCRIPTS: &str = "no scripts folder, which its ASI loader loads UtilityBelt.asi from";
/// Why an install refuses a folder that is no game's.
const NO_GAME: &str = "it has no toy2.exe";
/// How much later than the game's process a file is that the game has not loaded: the
/// Windows build has the start of a process in whole seconds.
const LATER: Duration = Duration::from_secs(1);

/// What the folder of a game has for the agent and of ToyStory2Fix.
#[derive(Debug, Clone, PartialEq)]
pub struct Survey {
    pub folder: PathBuf,
    /// Whether it has a folder `scripts`, and whether it has a `dsound.dll`: the two that
    /// are an ASI loader.
    pub scripts: bool,
    pub dsound: bool,
    /// Whether the running game has loaded that `dsound.dll`, where the app can tell.
    pub loaded: Option<bool>,
    /// The agent's file in `scripts`.
    pub agent: Found,
    /// The SHA-256 of ToyStory2Fix in `scripts`, where the folder has one, and whether it
    /// has the INI of ToyStory2Fix there.
    pub fix: Option<[u8; 32]>,
    pub ini: bool,
    /// Whether the game runs, and whether that ToyStory2Fix changed after it started, so
    /// that the game has not loaded it.
    pub running: bool,
    pub changed: bool,
}

impl Survey {
    /// Whether the folder has an ASI loader.
    pub fn loader(&self) -> bool {
        self.scripts && self.dsound
    }

    /// What the folder lacks of an ASI loader.
    fn lacks(&self) -> &'static str {
        match self.dsound {
            true => NO_SCRIPTS,
            false => NO_LOADER,
        }
    }

    /// Whether an install of ToyStory2Fix can keep the options that the user changed in
    /// the INI of the folder: the app knows the options that the ToyStory2Fix there came
    /// with. Nothing for a folder without that INI.
    pub fn keeps(&self, installed: &[Installed]) -> Option<bool> {
        let known = |sha256| matches!(release_of(&sha256, installed), Some((.., Some(_))));
        self.ini.then(|| self.fix.is_some_and(known))
    }
}

/// What a folder has in the place of the agent's file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Found {
    Missing,
    /// The agent inside the app, byte for byte.
    Ours,
    Other,
}

/// What a game has in the place of ToyStory2Fix.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fix<'a> {
    Missing,
    /// A file of no release that the app knows, as a build of one's own.
    Unknown,
    /// The file of a release: its repository, and its tag.
    Release(&'a str, &'a str),
}

impl<'a> Fix<'a> {
    /// For the SHA-256 of ToyStory2Fix in a folder, or for a folder without one.
    pub fn of(sha256: Option<&[u8; 32]>, installed: &'a [Installed]) -> Self {
        match sha256.map(|sha256| release_of(sha256, installed)) {
            Some(Some((repository, release, _))) => Self::Release(repository, release),
            Some(None) => Self::Unknown,
            None => Self::Missing,
        }
    }

    /// For the files that a game has loaded from its folder, as the agent names them: each
    /// with its SHA-256, where the agent could read it.
    pub fn loaded(modules: &[(String, Option<[u8; 32]>)], installed: &'a [Installed]) -> Self {
        let name = file_name(FIX_PATH);
        let is_fix = |(path, _): &&(String, _)| file_name(path).eq_ignore_ascii_case(name);
        match modules.iter().find(is_fix) {
            Some((_, Some(sha256))) => Self::of(Some(sha256), installed),
            Some((_, None)) => Self::Unknown,
            None => Self::Missing,
        }
    }
}

/// A release of ToyStory2Fix that the app has installed, as the window keeps it between
/// runs: by it the app knows the file of a release that its list of the known files lacks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Installed {
    /// SHA-256 of its `scripts/ToyStory2Fix.asi`, in lowercase hexadecimal.
    pub sha256: String,
    /// On GitHub, as `owner/name`.
    pub repository: String,
    /// The tag of the release.
    pub release: String,
    /// The settings of the INI beside that file in the archive, which are the defaults of
    /// the release.
    pub defaults: BTreeMap<String, String>,
}

/// A release: its repository, its tag, and the options that its ToyStory2Fix came with,
/// where the app knows them.
type Release<'a> = (&'a str, &'a str, Option<&'a BTreeMap<String, String>>);

/// The release that the file with this SHA-256 is of: by the list of the known files, and
/// for a file that the list lacks by the note of its install.
pub fn release_of<'a>(sha256: &[u8; 32], installed: &'a [Installed]) -> Option<Release<'a>> {
    if let Some(file) = known_file(sha256) {
        return Some((&file.repository, &file.release, file.defaults.as_ref()));
    }
    let sha256 = hex(sha256);
    let noted = installed.iter().find(|noted| noted.sha256 == sha256)?;
    Some((&noted.repository, &noted.release, Some(&noted.defaults)))
}

/// Looks at the folder of the game of the app with this port.
fn survey(port: u16) -> Result<Option<Survey>, String> {
    let Some(game) = games::find(port)? else {
        return Ok(None);
    };
    let changed = fs::metadata(inside(&game.folder, FIX_PATH)).and_then(|file| file.modified());
    let later = |started| changed.is_ok_and(|changed| changed >= started + LATER);
    Ok(Some(Survey {
        loaded: game.loaded,
        running: game.started.is_some(),
        changed: game.started.is_some_and(later),
        ..look(&game.folder)
    }))
}

/// Looks at a folder.
fn look(folder: &Path) -> Survey {
    let agent = match fs::read(inside(folder, AGENT_PATH)) {
        Ok(file) if AGENT == Some(&file[..]) => Found::Ours,
        Ok(_) => Found::Other,
        Err(_) => Found::Missing,
    };
    let fix = fs::read(inside(folder, FIX_PATH)).ok();
    Survey {
        scripts: entry(folder, SCRIPTS).is_dir(),
        dsound: entry(folder, LOADER).is_file(),
        loaded: None,
        agent,
        fix: fix.map(|file| Sha256::digest(file).into()),
        ini: inside(folder, INI_PATH).is_file(),
        running: false,
        changed: false,
        folder: folder.to_owned(),
    }
}

/// The entry of a folder with this name, whatever the case of its letters, or the name in
/// the folder where it has none.
fn entry(folder: &Path, name: &str) -> PathBuf {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names = entries.map(|entry| entry.file_name());
    let found = names.find(|found| found.eq_ignore_ascii_case(name));
    folder.join(found.unwrap_or_else(|| name.into()))
}

/// The file of a folder under this path, whose parts have `/` between them and are taken
/// as the folder has them, whatever their case.
fn inside(folder: &Path, path: &str) -> PathBuf {
    let parts = path.split('/');
    parts.fold(folder.to_owned(), |folder, name| entry(&folder, name))
}

/// How the app stands with the agent of its port, where that is a case of a line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Connection {
    /// Nothing listens: the port has refused the connection for five seconds since the
    /// survey first had the game.
    Silent,
    /// The agent turned the app away for its protocol version, the newer of the two or not.
    Refused { newer: bool },
    /// Connected, to an agent of the app's build or of another one.
    Connected { same: bool },
}

impl Connection {
    /// For the reason of a failed connection: turned away by an agent of another protocol
    /// version, whose answer names its version first.
    pub fn refused(reason: &str) -> Option<Self> {
        let theirs = reason.strip_prefix(OTHER_VERSION)?;
        let theirs = theirs.split(',').next().unwrap_or_default().trim();
        let newer = theirs.parse().is_ok_and(|theirs: u32| theirs > VERSION);
        Some(Self::Refused { newer })
    }
}

/// A line of the block that the About panel and the window without a game have: on the
/// agent or on ToyStory2Fix in the game's folder, or on the app itself.
#[derive(Debug, PartialEq)]
pub struct Line {
    pub text: String,
    /// A link behind the text: its text and its address.
    pub link: Option<(String, String)>,
    /// A warning label for the connected window's top bar.
    pub label: Option<&'static str>,
    /// The install that the button below it starts.
    pub install: Option<Install>,
}

/// An install that a button of the block starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Install {
    /// Of the agent of the app.
    Agent,
    /// Of the newest release of ToyStory2Fix.
    Fix,
    /// Of the newest release of UtilityBelt: the app itself, and its agent.
    App,
}

/// The line on the agent, by the first case that fits, for an app that carries the agent's
/// file or does not. Without a look at the folder the app has found no game.
pub fn line(connection: Connection, survey: Option<&Survey>, carried: bool) -> Option<Line> {
    use Connection::{Connected, Refused, Silent};
    use Found::{Missing, Other, Ours};

    let loader = survey.is_some_and(Survey::loader);
    let running = survey.is_some_and(|survey| survey.running);
    let folder = survey.map(|survey| survey.folder.display().to_string());
    let folder = folder.unwrap_or_default();
    let line = |text, label, install| {
        Some(Line {
            text,
            link: None,
            label: Some(label),
            install,
        })
    };
    // What is wrong with the agent that the game has.
    let wrong = match (connection, survey.map(|survey| survey.agent)) {
        // The game cannot load an agent, so the line offers what comes with a loader.
        (Silent, Some(_)) if !loader => {
            let lacks = survey.map_or(NO_LOADER, Survey::lacks);
            let text = format!("The game in {folder} has {lacks}. ToyStory2Fix comes with one.");
            return line(text, MISMATCH, Some(Install::Fix));
        }
        // No game runs: the window says to start it, where it has no line on the agent.
        (Silent, Some(Ours)) if !running => return None,
        (Silent | Refused { .. } | Connected { same: false }, Some(Ours)) => {
            let unloaded = survey.is_some_and(|survey| survey.loaded == Some(false));
            let text = match connection == Silent && unloaded {
                true => format!("{RESTART} {OVERRIDE}"),
                false => RESTART.into(),
            };
            return line(text, RESTART_THE_GAME, None);
        }
        (Silent, Some(Missing)) => {
            format!("The game in {folder} has no UtilityBelt.asi in its scripts folder.")
        }
        (Refused { newer: true }, _) => format!("{OTHER} {NEWER}"),
        (Refused { newer: false }, _) => OTHER.into(),
        (Connected { same: false }, _) => NOT_OURS.into(),
        // Only an app with the agent's file can tell that the folder has another one.
        (Silent | Connected { same: true }, Some(Other | Missing)) if carried => NOT_OURS.into(),
        _ => return None,
    };
    // The app installs into a folder with a loader, and says what to do by hand otherwise.
    match (loader, carried) {
        (true, true) => line(wrong, MISMATCH, Some(Install::Agent)),
        (true, false) => line(format!("{wrong} {NOT_CARRIED} {COPY}"), MISMATCH, None),
        (false, _) => line(format!("{wrong} {COPY}"), MISMATCH, None),
    }
}

/// The lines on ToyStory2Fix: for what the game has of it, and for what GitHub answered
/// when the app asked for the newest release of its repository, if it has asked. `loader`
/// says that the app has the game's folder, with an ASI loader in it: there a button
/// installs the newest release of `cheeseandcereal/ToyStory2Fix`. `changed` says that the
/// folder has another ToyStory2Fix than the running game has loaded.
pub fn fix_lines(
    fix: Fix<'_>,
    latest: Option<&Result<String, String>>,
    loader: bool,
    changed: bool,
) -> Vec<Line> {
    let line = |text: &str, link, install| Line {
        text: text.to_owned(),
        link,
        label: None,
        install: (install && loader).then_some(Install::Fix),
    };
    let best = || {
        let link = (OURS.to_owned(), releases::latest_page(REPOSITORY));
        line(BEST, Some(link), true)
    };
    let mut lines = Vec::from_iter(changed.then(|| line(CHANGED, None, false)));
    let (repository, release) = match fix {
        Fix::Release(repository, release) => (repository, release),
        // An ASI loader with no ToyStory2Fix to load.
        Fix::Missing if loader => return vec![best()],
        Fix::Missing | Fix::Unknown => return lines,
    };
    let ours = repository == REPOSITORY;
    match latest {
        Some(Ok(tag)) if releases::newer(repository, release, tag) => {
            let link = (
                format!("{repository} {tag}"),
                releases::page(repository, tag),
            );
            lines.push(line(NEWER_RELEASE, Some(link), ours));
        }
        Some(Err(reason)) => lines.push(line(&format!("{NOT_ASKED} {reason}"), None, false)),
        _ => {}
    }
    // The release of another repository: the app installs that of its own.
    if !ours {
        lines.push(best());
    }
    lines
}

/// The line on a release of UtilityBelt that is later than the app, by what GitHub
/// answered for the app's repository, with the button that updates to it. A question
/// that GitHub did not answer has no line.
pub fn app_line(latest: Option<&Result<String, String>>) -> Option<Line> {
    let tag = latest?.as_ref().ok()?;
    let link = (
        format!("{APP_REPOSITORY} {tag}"),
        releases::page(APP_REPOSITORY, tag),
    );
    releases::later(tag, env!("CARGO_PKG_VERSION")).then(|| Line {
        text: NEWER_RELEASE.into(),
        link: Some(link),
        label: None,
        install: Some(Install::App),
    })
}

/// The one line of an app whose executable an update has replaced: what the running app
/// would say of the agent and of releases is of the app before the update.
pub fn restart_line() -> Line {
    Line {
        text: UPDATED.into(),
        link: None,
        label: Some(RESTART_THE_APP),
        install: None,
    }
}

/// What a thread of the window has for it.
enum News {
    Survey(Result<Option<Survey>, String>),
    Installed(Result<String, String>),
    /// An update has replaced the executable of the app.
    Updated,
    /// The release that an install of ToyStory2Fix brought.
    Noted(Installed),
    /// What GitHub answered for a repository.
    Latest(String, Result<String, String>),
}

/// The window's view of the folder of its game. A thread looks at the folder every two
/// seconds, and an install and a question to GitHub each run on a thread of their own: the
/// window draws from what they have sent and waits for none.
pub struct Watch {
    port: u16,
    sender: Sender<News>,
    news: Receiver<News>,
    /// The newest look, or why the app cannot select a folder.
    pub survey: Result<Option<Survey>, String>,
    /// What the last install says of itself, or why it did nothing.
    pub installed: Option<Result<String, String>>,
    /// The release that an install of ToyStory2Fix brought, until the window has noted it.
    pub noted: Option<Installed>,
    /// Whether an install is under way: the window starts no second one beside it.
    installing: bool,
    /// Whether an update has replaced the executable of the app, which runs on as it was.
    pub updated: bool,
    /// What GitHub answered for each repository that the app has asked it for, and
    /// nothing while the answer is on its way.
    latest: BTreeMap<String, Option<Result<String, String>>>,
    /// Since when the port refuses the connection while the survey has the game.
    silent: Option<Instant>,
}

impl Watch {
    /// Starts the looks at the game of the app with this port.
    pub fn new(port: u16) -> Self {
        let watch = Self::idle(port);
        let looks = watch.sender.clone();
        // Until the window is gone, which has the other end.
        thread::spawn(move || {
            while looks.send(News::Survey(survey(port))).is_ok() {
                thread::sleep(INTERVAL);
            }
        });
        watch
    }

    /// A watch without the thread that looks at the folder.
    fn idle(port: u16) -> Self {
        let (sender, news) = mpsc::channel();
        Self {
            port,
            sender,
            news,
            survey: Ok(None),
            installed: None,
            noted: None,
            installing: false,
            updated: false,
            latest: BTreeMap::new(),
            silent: None,
        }
    }

    /// The survey of the selected install folder, if there is one.
    pub fn target(&self) -> Option<&Survey> {
        self.survey.as_ref().ok()?.as_ref()
    }

    /// Takes what the threads have sent, and is told whether the port refuses the
    /// connection at this moment. Returns whether nothing listens: the port has refused
    /// for five seconds beside a game that the survey has.
    pub fn follow(&mut self, refuses: bool, now: Instant) -> bool {
        for news in self.news.try_iter() {
            match news {
                News::Survey(survey) => self.survey = survey,
                News::Installed(result) => {
                    (self.installed, self.installing) = (Some(result), false);
                }
                News::Updated => self.updated = true,
                News::Noted(release) => self.noted = Some(release),
                News::Latest(repository, answer) => {
                    self.latest.insert(repository, Some(answer));
                }
            }
        }
        self.silent = match refuses && self.target().is_some() {
            true => self.silent.or(Some(now)),
            false => None,
        };
        self.silent
            .is_some_and(|since| now.duration_since(since) >= SILENCE)
    }

    /// Installs into the folder of the newest look, on a thread of its own, which then
    /// looks at the folder again: the agent of the app, or the newest release of
    /// ToyStory2Fix, with its INI as the release has it for `reset`. One install at a time.
    /// `installed` are the releases of ToyStory2Fix that the app installed. The newest
    /// release of UtilityBelt needs no folder.
    pub fn install(&mut self, install: Install, reset: bool, installed: &[Installed]) {
        if self.installing {
            return;
        }
        if install == Install::App {
            return self.update();
        }
        let Some(target) = self.target() else {
            return;
        };
        let folder = target.folder.clone();
        self.installing = true;
        if install == Install::Fix {
            self.installed = Some(Ok(DOWNLOADING.into()));
        }
        let (port, news, installed) = (self.port, self.sender.clone(), installed.to_vec());
        thread::spawn(move || {
            let run = || {
                let folder = install_folder(&folder)?;
                check_target(port, &folder)?;
                if install == Install::Agent {
                    return agent(&folder);
                }
                let (files, tag) = download()?;
                check_target(port, &folder)?;
                let (line, release) = release(&folder, &installed, files, tag, reset)?;
                let _ = news.send(News::Noted(release));
                Ok(line)
            };
            let _ = news.send(News::Installed(run()));
            let _ = news.send(News::Survey(survey(port)));
        });
    }

    /// Updates to the newest release of UtilityBelt, on a thread of its own, which then
    /// looks at the folder again: the executable of the app, and the agent in the folder
    /// of the newest look, if there is one.
    fn update(&mut self) {
        let folder = self.target().map(|target| target.folder.clone());
        (self.installing, self.installed) = (true, Some(Ok(DOWNLOADING_APP.into())));
        let (port, news) = (self.port, self.sender.clone());
        thread::spawn(move || {
            let run = || {
                let folder = folder.and_then(|folder| install_folder(&folder).ok());
                let release = download_app()?;
                // The agent goes into the folder only while discovery still selects it.
                let folder = folder.filter(|folder| check_target(port, folder).is_ok());
                let line = update(&executable()?, &release, folder.as_deref())?;
                let _ = news.send(News::Updated);
                Ok(line)
            };
            let _ = news.send(News::Installed(run()));
            let _ = news.send(News::Survey(survey(port)));
        });
    }

    /// What GitHub answered when the app asked for the newest release of the repository of
    /// a game's ToyStory2Fix: its tag, or why it named none. The app asks while the box
    /// `Check for updates` is ticked and the About panel is in view, once for a repository,
    /// on a thread of its own, and there is no answer until that one is there. With the box
    /// unticked it forgets the answers, so that it asks again once the box is ticked anew.
    pub fn latest(
        &mut self,
        fix: Fix<'_>,
        check: bool,
        viewed: bool,
    ) -> Option<&Result<String, String>> {
        let Fix::Release(repository, _) = fix else {
            return None;
        };
        self.asked(repository, check, viewed)
    }

    /// The same for the app's own repository, whatever panel is in view: the top bar has
    /// the notice of a newer release.
    pub fn latest_app(&mut self, check: bool) -> Option<&Result<String, String>> {
        self.asked(APP_REPOSITORY, check, true)
    }

    /// What GitHub answered for a repository, which the app asks once while `check` and
    /// `viewed` hold. Without `check` it forgets the answers.
    fn asked(
        &mut self,
        repository: &str,
        check: bool,
        viewed: bool,
    ) -> Option<&Result<String, String>> {
        if !check {
            self.latest.clear();
        }
        if check && viewed && !self.latest.contains_key(repository) {
            self.latest.insert(repository.to_owned(), None);
            let (news, repository) = (self.sender.clone(), repository.to_owned());
            thread::spawn(move || {
                let answer = releases::latest(&repository);
                let _ = news.send(News::Latest(repository, answer));
            });
        }
        self.latest.get(repository)?.as_ref()
    }
}

/// Resolves the game folder so a symlink change during a download cannot redirect writes.
fn install_folder(folder: &Path) -> Result<PathBuf, String> {
    game(folder)
        .and_then(|()| folder.canonicalize())
        .map_err(|error| cannot(folder, error))
}

/// Refuses a GUI install if discovery no longer selects the folder of its button.
fn check_target(port: u16, folder: &Path) -> Result<(), String> {
    let reason = match games::find(port) {
        Ok(Some(game)) if games::same_folder(&game.folder, folder) => return Ok(()),
        Ok(_) => "the folder was no longer selected.".into(),
        Err(reason) => reason,
    };
    Err(format!(
        "Did not install into {}: {reason}",
        folder.display()
    ))
}

/// Installs the agent of the app into a game's folder, for the button and for the command.
/// Returns the line that says what it did, or why it did nothing.
pub fn agent(folder: &Path) -> Result<String, String> {
    let placed = put_agent(folder, AGENT.ok_or(NOT_CARRIED)?)?;
    Ok(match placed.written {
        0 => THERE.into(),
        _ => format!("{INSTALLED}{}", placed.moved()),
    })
}

/// Puts an agent's file into a game's folder, which has to have an ASI loader.
fn put_agent(folder: &Path, agent: &[u8]) -> Result<Placed, String> {
    let placed = game(folder).and_then(|()| match look(folder) {
        survey if survey.loader() => place(folder, &[(AGENT_PATH, agent)]),
        survey => Err(io::Error::other(format!("it has {}", survey.lacks()))),
    });
    placed.map_err(|error| cannot(folder, error))
}

/// Why an install leaves a folder as it is.
fn cannot(folder: &Path, error: io::Error) -> String {
    format!("Cannot install into {}: {error}", folder.display())
}

/// A release's four files in the order of `FIX_FILES`, and its `SDL3.dll`, if it has one.
type Files = ([Vec<u8>; 4], Option<Vec<u8>>);

/// The files and tag of the latest ToyStory2Fix release.
fn download() -> Result<(Files, String), String> {
    let failed = |reason| format!("Cannot download ToyStory2Fix: {reason}");
    let tag = releases::latest(REPOSITORY).map_err(failed)?;
    let archive = releases::asset(REPOSITORY, &tag, ASSET).map_err(failed)?;
    Ok((members(&archive).map_err(failed)?, tag))
}

/// A release of UtilityBelt: its tag, its app for this system, and its agent.
type Update = (String, Vec<u8>, Vec<u8>);

/// The newest release of UtilityBelt. Its archive has the agent and the app for Windows.
fn download_app() -> Result<Update, String> {
    let failed = |reason| format!("Cannot download UtilityBelt: {reason}");
    let tag = releases::latest(APP_REPOSITORY).map_err(failed)?;
    let archive = releases::asset(APP_REPOSITORY, &tag, APP_ASSET).map_err(failed)?;
    let mut archive = open(&archive).map_err(failed)?;
    let agent = member(&mut archive, AGENT_PATH).map_err(failed)?;
    let app = match cfg!(windows) {
        true => member(&mut archive, WINDOWS_APP),
        false => releases::asset(APP_REPOSITORY, &tag, &format!("utilitybelt-{OS}-{ARCH}")),
    };
    Ok((tag, app.map_err(failed)?, agent))
}

/// The file of the running app.
fn executable() -> Result<PathBuf, String> {
    env::current_exe().map_err(|error| format!("Cannot update UtilityBelt: {error}"))
}

/// Puts a release of UtilityBelt in the place of what is there: its app gets the name and
/// the permissions of the app's executable, which moves to `UtilityBelt-backups` beside it
/// and runs on from there, and its agent goes into a game's folder, if there is one.
/// Returns the line that says what it did, with the reason for a folder that did not take
/// the agent: the app is updated all the same, and has a line on the agent once restarted.
fn update(
    executable: &Path,
    (tag, app, agent): &Update,
    folder: Option<&Path>,
) -> Result<String, String> {
    let replace = || {
        let permissions = fs::metadata(executable)?.permissions();
        let beside = executable.parent().unwrap_or(executable);
        let placed = put(beside, &[(executable.to_owned(), app)])?;
        fs::set_permissions(executable, permissions)?;
        Ok(placed)
    };
    let failed = |error: io::Error| format!("Cannot update {}: {error}", executable.display());
    let placed = replace().map_err(failed)?;
    let mut line = match placed.written {
        0 => format!("UtilityBelt {tag} is in place already."),
        _ => format!(
            "Updated UtilityBelt to {tag}.{} {RESTART_APP}",
            placed.moved()
        ),
    };
    match folder.map(|folder| put_agent(folder, agent)) {
        Some(Ok(placed)) if placed.written > 0 => {
            line += &format!(" {AGENT_UPDATED}{} {RESTART_GAME}", placed.moved());
        }
        Some(Err(reason)) => line += &format!(" {reason}"),
        _ => {}
    }
    Ok(line)
}

/// Puts the files of a release of ToyStory2Fix into a game's folder: ToyStory2Fix with its
/// INI always, with the `SDL3.dll` of a release that has one, and the two of the ASI loader
/// unless the folder has another loader than the release's, which stays as it is with its
/// INI. Where the app knows the options that the ToyStory2Fix of the folder came with, by
/// its list or by `installed`, the INI has the options that the user changed in the one
/// that is there. From any other ToyStory2Fix, and for `reset`, it is the release's own.
/// Returns the line that says what it did, with the note of the release.
fn release(
    folder: &Path,
    installed: &[Installed],
    (mut files, sdl): Files,
    tag: String,
    reset: bool,
) -> Result<(String, Installed), String> {
    let [loader, _, asi, ini] = &mut files;
    let note = Installed {
        sha256: hex(&Sha256::digest(asi)),
        repository: REPOSITORY.into(),
        release: tag,
        defaults: ini_settings(&String::from_utf8_lossy(ini)),
    };
    // The app knows the release in its hands too: a folder that has it keeps its options.
    let known = [slice::from_ref(&note), installed].concat();
    let defaults = match look(folder).fix {
        Some(sha256) if !reset => release_of(&sha256, &known).and_then(|(.., defaults)| defaults),
        _ => None,
    };
    let mut options = String::new();
    match (fs::read(inside(folder, INI_PATH)), defaults) {
        (Ok(user), Some(defaults)) => {
            let (user, new) = (String::from_utf8_lossy(&user), String::from_utf8_lossy(ini));
            let carried = carry(&user, defaults, &new);
            let kept = carried.kept.iter();
            let kept = Vec::from_iter(kept.map(|(key, value)| format!("{key} = {value}")));
            if !kept.is_empty() {
                options += &format!(" Kept of your options: {}.", kept.join(", "));
            }
            if !carried.dropped.is_empty() {
                options += &format!(" Not in this release: {}.", carried.dropped.join(", "));
            }
            *ini = carried.text.into_bytes();
        }
        (Ok(_), None) => options += &format!(" {OF_THE_RELEASE}"),
        (Err(_), _) => {}
    }

    // A `dsound.dll` with other bytes than the release's is the loader of another project.
    let other = fs::read(entry(folder, LOADER)).is_ok_and(|there| there != *loader);
    let files = FIX_FILES.into_iter().zip(&files);
    let files = files.skip(if other { 2 } else { 0 });
    let files = files.chain(sdl.iter().map(|sdl| (SDL_PATH, sdl)));
    let files = Vec::from_iter(files.map(|(path, bytes)| (path, &bytes[..])));
    let placed = place(folder, &files).map_err(|error| cannot(folder, error))?;
    let other = match other {
        true => format!(" {OTHER_LOADER}"),
        false => String::new(),
    };
    let tag = &note.release;
    if placed.written == 0 {
        let line = format!("ToyStory2Fix {tag} is in the folder already.{other}");
        return Ok((line, note));
    }
    let moved = placed.moved();
    let line = format!("Installed ToyStory2Fix {tag}.{options}{other}{moved} {NEXT_START}");
    Ok((line, note))
}

/// The files of a release of ToyStory2Fix from its archive.
fn members(archive: &[u8]) -> Result<Files, String> {
    let mut archive = open(archive)?;
    let mut files = FIX_FILES.map(|_| Vec::new());
    let mut sdl = archive.index_for_name(SDL_PATH).map(|_| Vec::new());
    let four = FIX_FILES.into_iter().zip(&mut files);
    for (path, bytes) in four.chain(sdl.iter_mut().map(|sdl| (SDL_PATH, sdl))) {
        *bytes = member(&mut archive, path)?;
    }
    Ok((files, sdl))
}

/// The archive of a release.
fn open(archive: &[u8]) -> Result<ZipArchive<Cursor<&[u8]>>, String> {
    let archive = ZipArchive::new(Cursor::new(archive));
    archive.map_err(|error| format!("its archive cannot be read: {error}"))
}

/// The file of an archive under this path.
fn member(archive: &mut ZipArchive<Cursor<&[u8]>>, path: &str) -> Result<Vec<u8>, String> {
    let unread = |error: &dyn Display| format!("{path} of its archive cannot be read: {error}");
    let file = archive.by_name(path).map_err(|error| unread(&error))?;
    let mut bytes = Vec::new();
    let read = file.take(LIMIT + 1).read_to_end(&mut bytes);
    read.map_err(|error| unread(&error))?;
    if bytes.len() as u64 > LIMIT {
        return Err(unread(&format_args!("more than {} MiB", LIMIT >> 20)));
    }
    Ok(bytes)
}

/// What an install did.
#[derive(Debug, PartialEq)]
pub struct Placed {
    /// How many of the files it wrote: the folder had the others with the same bytes.
    pub written: usize,
    /// The folder of the files that were there, and those files, each by its path from the
    /// game's folder.
    pub backup: Option<PathBuf>,
    pub moved: Vec<PathBuf>,
}

impl Placed {
    /// The sentence on the files that were there, behind a space: where they are, and each
    /// of them. Nothing where no file was there.
    fn moved(&self) -> String {
        let Some(backup) = &self.backup else {
            return String::new();
        };
        let files = self.moved.iter().map(|file| file.display().to_string());
        let files = Vec::from_iter(files).join(", ");
        format!(" Moved to {}: {files}.", backup.display())
    }
}

/// Refuses a folder that is not a game's.
fn game(folder: &Path) -> io::Result<()> {
    match entry(folder, EXECUTABLE).is_file() {
        true => Ok(()),
        false => Err(io::Error::other(NO_GAME)),
    }
}

/// A file for a game's folder: where it goes, its bytes, and whether a file is there.
type New<'a> = (PathBuf, &'a [u8], bool);

/// Where the new bytes of a file wait for its name: `NAME.PID.new`, with the ID of the
/// app's process, a name that one install has alone.
fn fresh(file: &Path) -> PathBuf {
    file.with_added_extension(format!("{}.new", process::id()))
}

/// A path below a game's folder, from that folder.
fn within<'a>(folder: &Path, path: &'a Path) -> &'a Path {
    path.strip_prefix(folder).unwrap_or(path)
}

/// Puts files into a game's folder, each under its path from that folder, whose parts have
/// `/` between them and are taken as the folder has them, whatever their case. The one
/// function of the app that writes there, but for an update of an app that lies there.
pub fn place(folder: &Path, files: &[(&str, &[u8])]) -> io::Result<Placed> {
    game(folder)?;
    let files = files
        .iter()
        .map(|&(path, bytes)| (inside(folder, path), bytes));
    put(folder, &Vec::from_iter(files))
}

/// Puts files into a folder. A file that is there with the same bytes stays untouched. No
/// file is overwritten or deleted: the new bytes go to a name of the app's own, a file
/// that is there moves into a new folder of `UtilityBelt-backups` under its path from the
/// folder, and the new bytes then get its name. So a write that is cut short leaves the
/// file whole, and an install that fails leaves every file as it was.
fn put(folder: &Path, files: &[(PathBuf, &[u8])]) -> io::Result<Placed> {
    let mut new: Vec<New<'_>> = Vec::new();
    for (file, bytes) in files {
        let file = file.clone();
        match fs::read(&file) {
            Ok(there) if there == *bytes => {}
            Ok(_) => new.push((file, bytes, true)),
            // No file, or a link that leads to none, which moves as a file does.
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let there = file.symlink_metadata().is_ok();
                new.push((file, bytes, there));
            }
            Err(error) => return Err(error),
        }
    }
    let backup = prepare(folder, &new).inspect_err(|_| undo(folder, &new, None, &[]))?;
    // The renames that are done, each from one path to another, for a failure to undo.
    let mut renamed = Vec::new();
    let swapped = new.iter().try_for_each(|(file, _, there)| {
        if let (true, Some(backup)) = (*there, &backup) {
            let aside = backup.join(within(folder, file));
            fs::create_dir_all(aside.parent().unwrap_or(backup))?;
            fs::rename(file, &aside)?;
            renamed.push((file.clone(), aside));
        }
        fs::rename(fresh(file), file)?;
        renamed.push((fresh(file), file.clone()));
        io::Result::Ok(())
    });
    swapped.inspect_err(|_| undo(folder, &new, backup.as_deref(), &renamed))?;
    let moved = new.iter().filter(|(.., there)| *there);
    let moved = moved.map(|(file, ..)| within(folder, file).to_owned());
    Ok(Placed {
        written: new.len(),
        backup: backup.map(|backup| within(folder, &backup).to_owned()),
        moved: moved.collect(),
    })
}

/// Takes back what an install did before it failed: its renames, the last first, and then
/// what the app made for it, the new bytes and each folder of the backup that holds nothing.
fn undo(folder: &Path, new: &[New<'_>], backup: Option<&Path>, renamed: &[(PathBuf, PathBuf)]) {
    for (from, to) in renamed.iter().rev() {
        let _ = fs::rename(to, from);
    }
    for (file, ..) in new {
        let _ = fs::remove_file(fresh(file));
        let aside = backup.map(|backup| backup.join(within(folder, file)));
        let made = aside.iter().flat_map(|aside| aside.ancestors().skip(1));
        for made in made.take_while(|made| *made != folder) {
            let _ = fs::remove_dir(made);
        }
    }
}

/// Writes the new bytes beside the files of the game, and makes the folder for the files
/// that are there: the first number that the app can create in `UtilityBelt-backups`.
fn prepare(folder: &Path, new: &[New<'_>]) -> io::Result<Option<PathBuf>> {
    for (file, bytes, _) in new {
        fs::create_dir_all(file.parent().unwrap_or(folder))?;
        fs::write(fresh(file), bytes)?;
    }
    if !new.iter().any(|(.., there)| *there) {
        return Ok(None);
    }
    let backups = entry(folder, BACKUPS);
    fs::create_dir_all(&backups)?;
    let mut number = 1;
    loop {
        let backup = backups.join(number.to_string());
        match fs::create_dir(&backup) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
            created => return created.map(|()| Some(backup)),
        }
    }
}

/// `game [FOLDER]`: prints what the app finds of the folder of its game, or of a folder.
pub fn game_command(source: &Source, args: &[String]) -> cli::Result<()> {
    let survey = match (args.first(), source) {
        (Some(folder), _) => look(Path::new(folder)),
        (None, Source::Agent(port)) => {
            survey(*port)?.ok_or_else(|| format!("no running toy2.exe has the port {port}"))?
        }
        (None, Source::Dump(_)) => return Err("a memory dump has no running game".into()),
    };
    let agent = match survey.agent {
        Found::Missing => "missing",
        Found::Ours => "same",
        Found::Other => "other",
    };
    let fix = match Fix::of(survey.fix.as_ref(), &[]) {
        Fix::Missing => "missing".to_owned(),
        Fix::Unknown => "unknown".to_owned(),
        Fix::Release(repository, release) => format!("{repository} {release}"),
    };
    let mut out = io::stdout();
    writeln!(out, "folder={}", survey.folder.display())?;
    writeln!(out, "loader={}", survey.loader())?;
    if let Some(loaded) = survey.loaded {
        writeln!(out, "loaded={loaded}")?;
    }
    writeln!(out, "agent={agent}")?;
    writeln!(out, "fix={fix}")?;
    Ok(())
}

/// `install agent FOLDER`, `install fix FOLDER [reset]` and `install app FOLDER`: installs
/// the agent of the app, or the newest release of ToyStory2Fix, into a game's folder, or
/// the newest release of UtilityBelt in the place of the app, with its agent in the folder.
pub fn install_command(_: &Source, args: &[String]) -> cli::Result<()> {
    let app = |folder: &String| {
        let folder = install_folder(Path::new(folder))?;
        update(&executable()?, &download_app()?, Some(&folder))
    };
    let newest = |folder: &String, reset| {
        let folder = install_folder(Path::new(folder))?;
        let (files, tag) = download()?;
        // The command-line mode keeps no notes of what the app installed.
        release(&folder, &[], files, tag, reset).map(|(line, _)| line)
    };
    let installed = match args {
        [what, folder] if what == "agent" => agent(Path::new(folder)),
        [what, folder] if what == "app" => app(folder),
        [what, folder] if what == "fix" => newest(folder, false),
        [what, folder, reset] if what == "fix" && reset == "reset" => newest(folder, true),
        _ => return Err(cli::usage().into()),
    };
    writeln!(io::stdout(), "{}", installed?)?;
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use belt_data::{KnownFile, known_files};
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::*;
    use crate::settings::tests::folder;

    /// The file of a release of ToyStory2Fix in the list of the known files.
    fn listed(repository: &str, release: &str) -> &'static KnownFile {
        let of = |file: &&KnownFile| file.repository == repository && file.release == release;
        known_files().iter().find(of).unwrap()
    }

    /// The bytes of a SHA-256 in hexadecimal.
    fn hash(text: &str) -> [u8; 32] {
        std::array::from_fn(|at| u8::from_str_radix(&text[2 * at..2 * at + 2], 16).unwrap())
    }

    /// The folder of a game that runs, with an ASI loader or with nothing of one.
    fn survey(loader: bool, agent: Found) -> Survey {
        Survey {
            folder: "/games/Toy Story 2".into(),
            scripts: loader,
            dsound: loader,
            loaded: None,
            agent,
            fix: None,
            ini: false,
            running: true,
            changed: false,
        }
    }

    /// The note of the install of the ToyStory2Fix with this SHA-256, with the options that
    /// its release came with.
    pub fn note(sha256: &str, release: &str, defaults: &[(&str, &str)]) -> Installed {
        let pair = |(key, value): &(&str, &str)| (key.to_string(), value.to_string());
        Installed {
            sha256: sha256.into(),
            repository: REPOSITORY.into(),
            release: release.into(),
            defaults: defaults.iter().map(pair).collect(),
        }
    }

    #[test]
    fn the_cases_of_the_agent() {
        use Connection::{Connected, Refused, Silent};
        use Found::{Missing, Other, Ours};

        let (other, same) = (Connected { same: false }, Connected { same: true });
        let (older, newer) = (Refused { newer: false }, Refused { newer: true });
        // What a case gives an app that carries the agent: the text, the label of the top
        // bar, and the button that follows. No line on the agent has a link.
        let carried = |connection, survey: Option<Survey>| {
            let line = line(connection, survey.as_ref(), true)?;
            assert_eq!(line.link, None);
            Some((line.text, line.label.unwrap(), line.install))
        };
        let wrong = |text: &str, install| Some((text.to_owned(), MISMATCH, install));
        let (agent, fix, none) = (Some(Install::Agent), Some(Install::Fix), None);
        let no_loader = "The game in /games/Toy Story 2 has no ASI loader, which loads \
            UtilityBelt.asi. ToyStory2Fix comes with one.";
        let no_agent =
            "The game in /games/Toy Story 2 has no UtilityBelt.asi in its scripts folder.";
        let both = format!("{OTHER} {NEWER}");

        // Nothing listens. A game without a loader gets ToyStory2Fix, which has one, and
        // is told what it lacks: with a `dsound.dll`, the folder that the loader loads from.
        let no_scripts = "The game in /games/Toy Story 2 has no scripts folder, which its ASI \
            loader loads UtilityBelt.asi from. ToyStory2Fix comes with one.";
        for found in [Missing, Other, Ours] {
            let shown = carried(Silent, Some(survey(false, found)));
            assert_eq!(shown, wrong(no_loader, fix), "{found:?}");
            let [dsound, scripts] = [true, false].map(|dsound| Survey {
                dsound,
                scripts: !dsound,
                ..survey(false, found)
            });
            assert_eq!(carried(Silent, Some(dsound)), wrong(no_scripts, fix));
            assert_eq!(carried(Silent, Some(scripts)), wrong(no_loader, fix));
        }
        assert_eq!(
            carried(Silent, Some(survey(true, Missing))),
            wrong(no_agent, agent)
        );
        assert_eq!(
            carried(Silent, Some(survey(true, Other))),
            wrong(NOT_OURS, agent)
        );
        for found in [Missing, Other] {
            // An agent of another protocol version, the newer one or not.
            assert_eq!(
                carried(older, Some(survey(true, found))),
                wrong(OTHER, agent)
            );
            assert_eq!(
                carried(newer, Some(survey(true, found))),
                wrong(&both, agent)
            );
            // Connected, also to an agent of the app's build: the folder has another file.
            for connection in [other, same] {
                let shown = carried(connection, Some(survey(true, found)));
                assert_eq!(shown, wrong(NOT_OURS, agent), "{connection:?} {found:?}");
            }
        }
        // The app's file is in the folder, and the game does not run it.
        let restart = Some((RESTART.to_owned(), RESTART_THE_GAME, none));
        for connection in [Silent, older, newer, other] {
            let shown = carried(connection, Some(survey(true, Ours)));
            assert_eq!(shown, restart, "{connection:?}");
        }
        // A game that has not loaded the ASI loader of its folder will not load the agent.
        let unloaded = Survey {
            loaded: Some(false),
            ..survey(true, Ours)
        };
        let shown = carried(Silent, Some(unloaded.clone()));
        let text = format!("{RESTART} {OVERRIDE}");
        assert_eq!(shown, Some((text, RESTART_THE_GAME, none)));
        assert_eq!(carried(other, Some(unloaded)), restart);
        // A game that does not run, in a folder that is named to the app: there is nothing
        // to restart, and the window has the line of one that waits. A folder that lacks
        // something has its line all the same.
        let stopped = |loader, agent| Survey {
            running: false,
            ..survey(loader, agent)
        };
        assert_eq!(carried(Silent, Some(stopped(true, Ours))), None);
        assert_eq!(
            carried(Silent, Some(stopped(true, Missing))),
            wrong(no_agent, agent)
        );
        assert_eq!(
            carried(Silent, Some(stopped(false, Ours))),
            wrong(no_loader, fix)
        );
        // Without a folder, and with one that has no loader, the app installs nothing.
        for (connection, sentence) in [(older, OTHER), (newer, &both), (other, NOT_OURS)] {
            let by_hand = wrong(&format!("{sentence} {COPY}"), none);
            assert_eq!(carried(connection, None), by_hand, "{connection:?}");
            assert_eq!(carried(connection, Some(survey(false, Other))), by_hand);
        }
        // Nothing to say: the agent of the app's build with the app's file, and an agent
        // of the app's build in a game that the app has not found.
        assert_eq!(carried(same, Some(survey(true, Ours))), None);
        assert_eq!(carried(same, None), None);

        // An app without the agent's file says so where the button would be. It cannot
        // tell another file from its own, so it has no line where the connection fits.
        let bare = |connection, loader, agent| {
            let line = line(connection, Some(&survey(loader, agent)), false)?;
            assert_ne!(line.install, Some(Install::Agent));
            Some(line.text)
        };
        let without = |sentence: &str| Some(format!("{sentence} {NOT_CARRIED} {COPY}"));
        assert_eq!(bare(Silent, true, Missing), without(no_agent));
        assert_eq!(bare(older, true, Other), without(OTHER));
        assert_eq!(bare(other, true, Other), without(NOT_OURS));
        for (connection, agent) in [(Silent, Other), (same, Other), (same, Missing)] {
            assert_eq!(
                bare(connection, true, agent),
                None,
                "{connection:?} {agent:?}"
            );
        }
        assert_eq!(bare(Silent, false, Other).as_deref(), Some(no_loader));
    }

    #[test]
    fn the_cases_of_toystory2fix() {
        // What a case gives: for each line its text, the text and the address of its link,
        // and whether the button follows. `latest` is what GitHub answered, if it was asked.
        let shown = |fix, latest: Option<Result<&str, &str>>, loader| {
            let latest = latest.map(|answer| answer.map(str::to_owned).map_err(str::to_owned));
            let lines = fix_lines(fix, latest.as_ref(), loader, false);
            Vec::from_iter(lines.into_iter().map(|line| {
                assert_eq!(line.label, None);
                (line.text, line.link, line.install == Some(Install::Fix))
            }))
        };
        let github = "https://github.com";
        let link =
            |text: &str, address: &str| Some((text.to_owned(), format!("{github}/{address}")));
        let newer = |repository: &str, tag: &str, button| {
            let address = format!("{repository}/releases/tag/{tag}");
            let link = link(&format!("{repository} {tag}"), &address);
            (NEWER_RELEASE.to_owned(), link, button)
        };
        let best = |button| {
            let link = link(OURS, "cheeseandcereal/ToyStory2Fix/releases/latest");
            (BEST.to_owned(), link, button)
        };
        let ours = |release| Fix::Release(REPOSITORY, release);
        let other = |release| Fix::Release("RibShark/ToyStory2Fix", release);

        // A release of the repository whose ToyStory2Fix the app installs: a line where
        // GitHub names a newer one, with the button where the app has a folder with a loader.
        for loader in [true, false] {
            let line = newer(REPOSITORY, "v1.3.1", loader);
            assert_eq!(shown(ours("v1.3.0"), Some(Ok("v1.3.1")), loader), [line]);
            // A tag that the list does not have is newer than a release of the list.
            let line = newer(REPOSITORY, "v1.4.0", loader);
            assert_eq!(shown(ours("v1.3.1"), Some(Ok("v1.4.0")), loader), [line]);
            // The release that GitHub names or a later one of the list, an answer that is on
            // its way, and a box that is unticked.
            assert_eq!(shown(ours("v1.3.1"), Some(Ok("v1.3.1")), loader), []);
            assert_eq!(shown(ours("v1.3.1"), Some(Ok("v1.2.0")), loader), []);
            assert_eq!(shown(ours("v1.3.0"), None, loader), []);
            // A release that the list does not have, which the app installed: no release
            // of the list is newer, and one that came out after it is.
            assert_eq!(shown(ours("v1.4.0"), Some(Ok("v1.4.0")), loader), []);
            assert_eq!(shown(ours("v1.4.0"), Some(Ok("v1.3.1")), loader), []);
            let line = newer(REPOSITORY, "v1.4.1", loader);
            assert_eq!(shown(ours("v1.4.0"), Some(Ok("v1.4.1")), loader), [line]);
            // GitHub did not answer.
            let reason = "io: Connection refused (os error 111)";
            let line = (format!("{NOT_ASKED} {reason}"), None, false);
            assert_eq!(shown(ours("v1.3.0"), Some(Err(reason)), loader), [line]);

            // A release of another repository: the suggestion, with the button, and above
            // it the newer release of that repository, without one.
            let (repository, lines) = ("RibShark/ToyStory2Fix", [best(loader)]);
            assert_eq!(shown(other("v1.1.0"), Some(Ok("v1.1.0")), loader), lines);
            assert_eq!(shown(other("v1.0.0.1"), None, loader), lines);
            let lines = [newer(repository, "v1.1.0", false), best(loader)];
            assert_eq!(shown(other("v1.0.0.1"), Some(Ok("v1.1.0")), loader), lines);
            // No release: a build of one's own gets no line, whatever GitHub says.
            assert_eq!(shown(Fix::Unknown, Some(Ok("v1.3.1")), loader), []);
        }
        // No ToyStory2Fix: the suggestion in a folder with an ASI loader, which would load it.
        assert_eq!(shown(Fix::Missing, None, true), [best(true)]);
        assert_eq!(shown(Fix::Missing, None, false), []);

        // A ToyStory2Fix that changed after the game started has its line first, without
        // an install, also a file of no release.
        let changed = |fix, latest: Option<&str>| {
            let latest = latest.map(|tag| Ok(tag.to_owned()));
            let lines = fix_lines(fix, latest.as_ref(), true, true);
            Vec::from_iter(lines.into_iter().map(|line| (line.text, line.install)))
        };
        let restart = || (CHANGED.to_owned(), None);
        assert_eq!(changed(Fix::Unknown, None), [restart()]);
        assert_eq!(changed(ours("v1.3.1"), Some("v1.3.1")), [restart()]);
        let install = (NEWER_RELEASE.to_owned(), Some(Install::Fix));
        assert_eq!(
            changed(ours("v1.3.0"), Some("v1.3.1")),
            [restart(), install]
        );
    }

    #[test]
    fn the_line_on_a_newer_release_of_the_app() {
        let line = |answer: Result<&str, &str>| {
            let answer = answer.map(str::to_owned).map_err(str::to_owned);
            app_line(Some(&answer))
        };
        // A later release than the app: its page, and the button that updates to it.
        let newer = line(Ok("v99.0.0")).unwrap();
        let page = "https://github.com/woodys-workshop/UtilityBelt/releases/tag/v99.0.0";
        let link = Some((
            "woodys-workshop/UtilityBelt v99.0.0".to_owned(),
            page.to_owned(),
        ));
        assert_eq!((newer.text.as_str(), newer.link), (NEWER_RELEASE, link));
        assert_eq!((newer.label, newer.install), (None, Some(Install::App)));
        // The release of the app itself, an answer that is on its way, and none.
        assert_eq!(line(Ok(concat!("v", env!("CARGO_PKG_VERSION")))), None);
        assert_eq!(app_line(None), None);
        assert_eq!(line(Err("io: Connection refused (os error 111)")), None);
    }

    #[test]
    fn toystory2fix_among_the_loaded_files() {
        let listed = hash(&listed(REPOSITORY, "v1.3.1").sha256);
        let loaded = |name: &str, sha256| {
            let loader = ("DSOUND.dll".to_owned(), Some([7; 32]));
            Fix::loaded(&[loader, (name.to_owned(), sha256)], &[])
        };
        // By its name, in any case, and by its hash, which the agent has where it can read
        // the file.
        for name in [r"scripts\ToyStory2Fix.asi", "Scripts/TOYSTORY2FIX.ASI"] {
            let release = Fix::Release(REPOSITORY, "v1.3.1");
            assert_eq!(loaded(name, Some(listed)), release, "{name}");
            assert_eq!(loaded(name, Some([7; 32])), Fix::Unknown);
            assert_eq!(loaded(name, None), Fix::Unknown);
        }
        // Another file with the bytes of the release is not ToyStory2Fix.
        let other = loaded(r"scripts\Other.asi", Some(listed));
        assert_eq!(other, Fix::Missing);
    }

    #[test]
    fn a_release_that_the_app_installed_is_known_by_its_note() {
        // The note of a file that the list of the known files lacks, and one of a file
        // that the list has for another release.
        let listed = listed(REPOSITORY, "v1.3.0");
        let options = [("Fullscreen", "false")];
        let installed = [
            note(&"4c".repeat(32), "v1.4.0", &options),
            note(&listed.sha256, "v9.9.9", &options),
        ];
        // A noted file is of the release of its note, with the options that it came with.
        let noted = Some((REPOSITORY, "v1.4.0", Some(&installed[0].defaults)));
        assert_eq!(release_of(&[0x4C; 32], &installed), noted);
        assert_eq!(
            Fix::of(Some(&[0x4C; 32]), &installed),
            Fix::Release(REPOSITORY, "v1.4.0")
        );
        // The list comes first, and a file that neither has is of no release.
        let sha256 = hash(&listed.sha256);
        let first = Some((REPOSITORY, "v1.3.0", listed.defaults.as_ref()));
        assert_eq!(release_of(&sha256, &installed), first);
        assert_eq!(release_of(&[0x4C; 32], &[]), None);
        assert_eq!(Fix::of(Some(&[7; 32]), &installed), Fix::Unknown);
        assert_eq!(Fix::of(None, &installed), Fix::Missing);
        // A folder with an INI gets the box that keeps the changed options where the app
        // knows what its ToyStory2Fix came with, and a folder without an INI gets none.
        let folder = |fix, ini| Survey {
            fix,
            ini,
            ..survey(true, Found::Ours)
        };
        let keeps = |fix, ini| folder(fix, ini).keeps(&installed);
        assert_eq!(keeps(Some([0x4C; 32]), true), Some(true));
        assert_eq!(keeps(Some(sha256), true), Some(true));
        for unknown in [Some([7; 32]), None] {
            assert_eq!(keeps(unknown, true), Some(false), "{unknown:?}");
        }
        assert_eq!(keeps(Some([0x4C; 32]), false), None);
    }

    #[test]
    fn the_version_of_an_agent_that_turns_the_app_away() {
        let refusal = |theirs: u32| format!("{OTHER_VERSION} {theirs}, the app has {VERSION}");
        let refused = |newer| Some(Connection::Refused { newer });
        assert_eq!(Connection::refused(&refusal(VERSION - 1)), refused(false));
        assert_eq!(Connection::refused(&refusal(VERSION + 1)), refused(true));
        // An answer that names no number is of another version all the same.
        assert_eq!(Connection::refused(OTHER_VERSION), refused(false));
        let reason = "cannot connect to 127.0.0.1:21720: Connection refused (os error 111)";
        assert_eq!(Connection::refused(reason), None);
    }

    #[test]
    fn files_are_placed_with_a_backup() {
        let game = folder("place");
        let read = |path: &str| fs::read_to_string(game.join(path)).ok();
        // What an install did: how many files it wrote, the number of its backup, and the
        // files that are there.
        let placed = |written, backup: Option<u32>, moved: &[&str]| Placed {
            written,
            backup: backup.map(|number| Path::new(BACKUPS).join(number.to_string())),
            moved: moved.iter().map(PathBuf::from).collect(),
        };
        // A folder without `toy2.exe` is refused, and gets nothing.
        let agent = [(AGENT_PATH, &b"first"[..])];
        let refused = place(&game, &agent).unwrap_err();
        assert_eq!(refused.to_string(), NO_GAME);
        assert_eq!(fs::read_dir(&game).unwrap().count(), 0);

        // A game whose names have another case than the app's: the file takes the place
        // of the one that is there, which moves into the first backup under its path.
        fs::create_dir(game.join("Scripts")).unwrap();
        for (path, bytes) in [("TOY2.EXE", "game"), ("Scripts/utilitybelt.ASI", "before")] {
            fs::write(game.join(path), bytes).unwrap();
        }
        let there = ["Scripts/utilitybelt.ASI"];
        assert_eq!(place(&game, &agent).unwrap(), placed(1, Some(1), &there));
        assert_eq!(read("Scripts/utilitybelt.ASI").as_deref(), Some("first"));
        let moved = "UtilityBelt-backups/1/Scripts/utilitybelt.ASI";
        assert_eq!(read(moved).as_deref(), Some("before"));
        // The same bytes again: nothing is written, and no backup is made.
        assert_eq!(place(&game, &agent).unwrap(), placed(0, None, &[]));
        // Two files, of which one is new to the folder: one backup for the install, with
        // the next number, and the backup before it as it was.
        let files = [(AGENT_PATH, &b"second"[..]), ("dsound.ini", &b"loader"[..])];
        assert_eq!(place(&game, &files).unwrap(), placed(2, Some(2), &there));
        assert_eq!(read("Scripts/utilitybelt.ASI").as_deref(), Some("second"));
        assert_eq!(read("dsound.ini").as_deref(), Some("loader"));
        assert_eq!(
            read("UtilityBelt-backups/2/Scripts/utilitybelt.ASI").as_deref(),
            Some("first")
        );
        assert_eq!(read(moved).as_deref(), Some("before"));
        // A file that was not there has no backup.
        fs::remove_file(game.join("dsound.ini")).unwrap();
        let loader = [("dsound.ini", &b"loader"[..])];
        assert_eq!(place(&game, &loader).unwrap(), placed(1, None, &[]));

        // An install that fails changes no file. One cannot write its new bytes: the name
        // of the second file's is taken by a folder. The other fails once its files have
        // moved: the name of its last file is that of a folder which it made for the file
        // before it. Each file is as it was, a file of the user's with the name `NAME.new`
        // too, and nothing of the app is beside them.
        fs::write(game.join("Scripts/utilitybelt.ASI.new"), "user").unwrap();
        let taken = fresh(&game.join("dsound.ini"));
        fs::create_dir(&taken).unwrap();
        let two = [(AGENT_PATH, &b"third"[..]), ("dsound.ini", &b"other"[..])];
        assert!(place(&game, &two).is_err());
        fs::remove_dir(taken).unwrap();
        let (inner, outer) = (("new/file", &b"inner"[..]), ("new", &b"outer"[..]));
        assert!(place(&game, &[two[0], two[1], inner, outer]).is_err());
        // That folder stays, and is no file that an install replaces.
        assert!(place(&game, &[outer]).is_err());
        assert_eq!(read("Scripts/utilitybelt.ASI").as_deref(), Some("second"));
        assert_eq!(read("Scripts/utilitybelt.ASI.new").as_deref(), Some("user"));
        assert_eq!(read("dsound.ini").as_deref(), Some("loader"));
        let names = |folder: &str| {
            let entries = fs::read_dir(game.join(folder)).unwrap().flatten();
            let mut names = Vec::from_iter(entries.map(|entry| entry.file_name()));
            names.sort();
            names
        };
        assert_eq!(names("Scripts"), ["utilitybelt.ASI", "utilitybelt.ASI.new"]);
        assert_eq!(names(BACKUPS), ["1", "2"]);
        let all = ["Scripts", "TOY2.EXE", BACKUPS, "dsound.ini", "new"];
        assert_eq!(names(""), all);
        assert_eq!(names("new"), [""; 0]);
        fs::remove_dir_all(game).unwrap();
    }

    /// A ZIP archive with these files.
    fn archive(files: &[(&str, &str)]) -> Vec<u8> {
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        for (path, text) in files {
            let options = SimpleFileOptions::default();
            archive.start_file(*path, options).unwrap();
            archive.write_all(text.as_bytes()).unwrap();
        }
        archive.finish().unwrap().into_inner()
    }

    #[test]
    fn the_files_of_an_archive() {
        // The files in another order than the app's, beside one that is no file of a release.
        let files = [
            ("scripts/ToyStory2Fix.ini", "ini"),
            ("readme.txt", "-"),
            ("scripts/ToyStory2Fix.asi", "asi"),
            ("dsound.ini", "loader ini"),
            ("dsound.dll", "loader"),
            ("SDL3.dll", "sdl"),
        ];
        let whole = archive(&files);
        let text = |file: Vec<u8>| String::from_utf8(file).unwrap();
        let found = |archive: &[u8]| {
            let (four, sdl) = members(archive).unwrap();
            (four.map(text), sdl.map(text))
        };
        let four = ["loader", "loader ini", "asi", "ini"].map(str::to_owned);
        assert_eq!(found(&whole), (four.clone(), Some("sdl".to_owned())));
        // The archive of a release without `SDL3.dll` gives the four alone.
        assert_eq!(found(&archive(&files[..5])), (four, None));
        // An archive without one of the four is refused, and so is one that is cut short.
        let refused = members(&archive(&files[..3])).unwrap_err();
        let start = "dsound.dll of its archive cannot be read: ";
        assert!(refused.starts_with(start), "{refused}");
        let refused = members(&whole[..whole.len() / 2]).unwrap_err();
        assert!(
            refused.starts_with("its archive cannot be read: "),
            "{refused}"
        );
    }

    #[test]
    fn a_release_brings_its_loader_and_keeps_the_changed_options() {
        let game = folder("release");
        let read = |path: &str| fs::read_to_string(game.join(path)).ok();
        let write = |path: &str, text: &str| fs::write(game.join(path), text).unwrap();
        // A game with the loader of the release under a name in capitals, with the INI of
        // another loader, and with a ToyStory2Fix that the app installed, in whose INI the
        // user changed two options.
        fs::create_dir(game.join("scripts")).unwrap();
        let came = [
            ("Fullscreen", "true"),
            ("Allow32Bit", "false"),
            ("Widescreen", "true"),
        ];
        let user = "[ToyStory2Fix]\nFullscreen = false\nAllow32Bit = true\nWidescreen = true\n";
        for (path, text) in [
            ("toy2.exe", "game"),
            ("DSOUND.DLL", "loader"),
            ("dsound.ini", "of another release"),
            ("scripts/ToyStory2Fix.asi", "old"),
            ("scripts/ToyStory2Fix.ini", user),
        ] {
            write(path, text);
        }
        // The release comes with another value of the option that the user left as it was.
        let new =
            "[ToyStory2Fix]\r\n; Windowed or not\r\nFullscreen = true\r\nWidescreen = false\r\n";
        let files = || (["loader", "loader ini", "new", new].map(Vec::from), None);
        let sha256 = |asi: &str| hex(&Sha256::digest(asi));
        let installed = [note(&sha256("old"), "v1.3.0", &came)];
        let install = |folder: &Path, reset| {
            let done = release(folder, &installed, files(), "v1.3.1".into(), reset);
            done.map(|(line, _)| line)
        };
        let backup = |number: u32| Path::new(BACKUPS).join(number.to_string());
        let found = look(&game);
        assert!(found.loader() && !found.running && !found.changed);
        assert_eq!(found.fix, Some(Sha256::digest("old").into()));

        // The loader stays, and its INI is the release's. So is ToyStory2Fix, and its INI
        // has the changed value that the release has a line for: the changed key that the
        // release lacks is named. A change is a value that the ToyStory2Fix of the folder
        // did not come with: the option that the user left has the value of the release.
        // The three files that were there are in the backup, and are named.
        let said = install(&game, false).unwrap();
        let line = format!(
            "Installed ToyStory2Fix v1.3.1. Kept of your options: Fullscreen = false. Not in \
             this release: Allow32Bit. Moved to {}: dsound.ini, scripts/ToyStory2Fix.asi, \
             scripts/ToyStory2Fix.ini. ToyStory2Fix will load the next time you start the game.",
            backup(1).display()
        );
        assert_eq!(said, line);
        assert_eq!(read("DSOUND.DLL").as_deref(), Some("loader"));
        assert_eq!(read("dsound.ini").as_deref(), Some("loader ini"));
        assert_eq!(read("scripts/ToyStory2Fix.asi").as_deref(), Some("new"));
        let carried = new.replace("Fullscreen = true", "Fullscreen = false");
        assert_eq!(read("scripts/ToyStory2Fix.ini"), Some(carried.clone()));
        let moved = |number, file: &str| read(backup(number).join(file).to_str().unwrap());
        assert_eq!(
            moved(1, "dsound.ini").as_deref(),
            Some("of another release")
        );
        assert_eq!(moved(1, "scripts/ToyStory2Fix.asi").as_deref(), Some("old"));
        assert_eq!(moved(1, "scripts/ToyStory2Fix.ini").as_deref(), Some(user));
        assert_eq!(fs::read_dir(game.join(backup(1))).unwrap().count(), 2);

        // The same release again changes nothing: the app has that release in its hands,
        // so it keeps the changed option of the INI that is there. It notes the release
        // with the options of its INI.
        let (said, noted) = release(&game, &installed, files(), "v1.3.1".into(), false).unwrap();
        assert_eq!(said, "ToyStory2Fix v1.3.1 is in the folder already.");
        assert!(!game.join(backup(2)).exists());
        let comes = [("Fullscreen", "true"), ("Widescreen", "false")];
        assert_eq!(noted, note(&sha256("new"), "v1.3.1", &comes));
        // With the options of the release, the INI is the release's own, and the one that
        // was there is in the next backup: the line says so.
        let said = install(&game, true).unwrap();
        let line = format!(
            "Installed ToyStory2Fix v1.3.1. {OF_THE_RELEASE} Moved to {}: \
             scripts/ToyStory2Fix.ini. {NEXT_START}",
            backup(2).display()
        );
        assert_eq!(said, line);
        assert_eq!(read("scripts/ToyStory2Fix.ini").as_deref(), Some(new));
        assert_eq!(moved(2, "scripts/ToyStory2Fix.ini"), Some(carried));

        // Another loader under the name of the release's stays as it is, and so does what
        // the folder has of its INI, also where that is nothing: the line says so.
        write("DSOUND.DLL", "other loader");
        let said = install(&game, true).unwrap();
        let already = format!("ToyStory2Fix v1.3.1 is in the folder already. {OTHER_LOADER}");
        assert_eq!(said, already);
        fs::remove_file(game.join("dsound.ini")).unwrap();
        // A ToyStory2Fix without a note is of no release, so the app cannot tell what the
        // user changed: the INI is the release's own, and the user's is in the backup.
        write("scripts/ToyStory2Fix.asi", "mine");
        write("scripts/ToyStory2Fix.ini", user);
        let said = install(&game, false).unwrap();
        let line = format!(
            "Installed ToyStory2Fix v1.3.1. {OF_THE_RELEASE} {OTHER_LOADER} Moved to {}: \
             scripts/ToyStory2Fix.asi, scripts/ToyStory2Fix.ini. {NEXT_START}",
            backup(3).display()
        );
        assert_eq!(said, line);
        assert_eq!(read("scripts/ToyStory2Fix.ini").as_deref(), Some(new));
        assert_eq!(moved(3, "scripts/ToyStory2Fix.ini").as_deref(), Some(user));
        assert_eq!(read("DSOUND.DLL").as_deref(), Some("other loader"));
        assert_eq!(read("dsound.ini"), None);

        // A folder that is no game's is refused. A game without a loader, with `scripts`
        // alone and an INI that a loader left, gets the four files.
        let bare = game.join("bare");
        fs::create_dir_all(bare.join("scripts")).unwrap();
        let refused = install(&bare, false).unwrap_err();
        let reason = format!("Cannot install into {}: {NO_GAME}", bare.display());
        assert_eq!(refused, reason);
        write("bare/toy2.exe", "game");
        write("bare/dsound.ini", "left");
        let found = look(&bare);
        assert!(!found.loader() && found.scripts && !found.dsound);
        let (said, _) = release(&bare, &[], files(), "v1.3.1".into(), false).unwrap();
        let line = format!(
            "Installed ToyStory2Fix v1.3.1. Moved to {}: dsound.ini. {NEXT_START}",
            backup(1).display()
        );
        assert_eq!(said, line);
        let texts = FIX_FILES.map(|path| fs::read_to_string(bare.join(path)).unwrap());
        assert_eq!(texts, ["loader", "loader ini", "new", new]);
        assert!(look(&bare).loader());
        fs::remove_dir_all(game).unwrap();
    }

    #[test]
    fn a_release_brings_its_sdl3_dll() {
        let game = folder("sdl");
        let read = |path: &str| fs::read_to_string(game.join(path)).ok();
        let write = |path: &str, text: &str| fs::write(game.join(path), text).unwrap();
        let four = ["loader", "loader ini", "asi", "[ToyStory2Fix]\n"];
        fs::create_dir(game.join("scripts")).unwrap();
        write("toy2.exe", "game");
        for (path, text) in FIX_FILES.into_iter().zip(four) {
            write(path, text);
        }
        let install = |sdl: Option<&str>| {
            let files = (four.map(Vec::from), sdl.map(Vec::from));
            let (said, _) = release(&game, &[], files, "v2.1.0".into(), false).unwrap();
            said
        };
        // A release that has the four alone brings no `SDL3.dll`.
        let already = "ToyStory2Fix v2.1.0 is in the folder already.";
        assert_eq!(install(None), already);
        assert_eq!(read("SDL3.dll"), None);
        // A release with one puts it beside `toy2.exe`.
        let installed = "Installed ToyStory2Fix v2.1.0.";
        assert_eq!(install(Some("sdl")), format!("{installed} {NEXT_START}"));
        assert_eq!(read("SDL3.dll").as_deref(), Some("sdl"));
        assert_eq!(install(Some("sdl")), already);
        // So it does beside another loader, and the one that was there is in the backup.
        write("dsound.dll", "other loader");
        let backup = Path::new(BACKUPS).join("1");
        let line = format!(
            "{installed} {OTHER_LOADER} Moved to {}: SDL3.dll. {NEXT_START}",
            backup.display()
        );
        assert_eq!(install(Some("other sdl")), line);
        assert_eq!(read("SDL3.dll").as_deref(), Some("other sdl"));
        let moved = "UtilityBelt-backups/1/SDL3.dll";
        assert_eq!(read(moved).as_deref(), Some("sdl"));
        // A release without one leaves the `SDL3.dll` of the folder as it is.
        assert_eq!(install(None), format!("{already} {OTHER_LOADER}"));
        assert_eq!(read("SDL3.dll").as_deref(), Some("other sdl"));
        fs::remove_dir_all(game).unwrap();
    }

    #[test]
    fn an_update_replaces_the_app_and_the_agent() {
        let game = folder("update");
        let read = |path: &str| fs::read_to_string(game.join(path)).ok();
        let write = |path: &str, text: &str| fs::write(game.join(path), text).unwrap();
        // An app beside a game with an ASI loader and an agent, and one in another folder.
        fs::create_dir(game.join("scripts")).unwrap();
        fs::create_dir(game.join("apps")).unwrap();
        for (path, text) in [
            ("toy2.exe", "game"),
            ("dsound.dll", "loader"),
            ("scripts/UtilityBelt.asi", "old agent"),
            ("utilitybelt.exe", "old app"),
            ("apps/utilitybelt", "old app"),
        ] {
            write(path, text);
        }
        let release = |tag: &str| (tag.to_owned(), b"new app".to_vec(), b"new agent".to_vec());
        let backup = |number: u32| Path::new(BACKUPS).join(number.to_string());
        let updated = |tag: &str, number, app: &str| {
            let backup = backup(number);
            format!(
                "Updated UtilityBelt to {tag}. Moved to {}: {app}. {RESTART_APP}",
                backup.display()
            )
        };

        // The app and the agent that were there are in backups of the game's folder.
        let app = game.join("utilitybelt.exe");
        let said = update(&app, &release("v1.0.1"), Some(&game)).unwrap();
        let line = format!(
            "{} {AGENT_UPDATED} Moved to {}: scripts/UtilityBelt.asi. {RESTART_GAME}",
            updated("v1.0.1", 1, "utilitybelt.exe"),
            backup(2).display()
        );
        assert_eq!(said, line);
        assert_eq!(read("utilitybelt.exe").as_deref(), Some("new app"));
        assert_eq!(
            read("scripts/UtilityBelt.asi").as_deref(),
            Some("new agent")
        );
        let moved = |number, file: &str| read(backup(number).join(file).to_str().unwrap());
        assert_eq!(moved(1, "utilitybelt.exe").as_deref(), Some("old app"));
        assert_eq!(
            moved(2, "scripts/UtilityBelt.asi").as_deref(),
            Some("old agent")
        );
        // The same release again changes nothing.
        let said = update(&app, &release("v1.0.1"), Some(&game)).unwrap();
        assert_eq!(said, "UtilityBelt v1.0.1 is in place already.");
        assert!(!game.join(backup(3)).exists());

        // An app without a game: its file keeps its permissions, and the one that was
        // there is in a backup beside it.
        let app = game.join("apps/utilitybelt");
        #[cfg(unix)]
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&app, fs::Permissions::from_mode(0o750)).unwrap();
            || fs::metadata(&app).unwrap().permissions().mode() & 0o777
        };
        let said = update(&app, &release("v1.0.1"), None).unwrap();
        assert_eq!(said, updated("v1.0.1", 1, "utilitybelt"));
        assert_eq!(read("apps/utilitybelt").as_deref(), Some("new app"));
        let moved = "apps/UtilityBelt-backups/1/utilitybelt";
        assert_eq!(read(moved).as_deref(), Some("old app"));
        #[cfg(unix)]
        assert_eq!(mode(), 0o750);

        // A folder that takes no agent: the app is updated all the same, and the line has
        // the reason.
        fs::remove_file(game.join("dsound.dll")).unwrap();
        write("apps/utilitybelt", "old app");
        let said = update(&app, &release("v1.0.2"), Some(&game)).unwrap();
        let line = format!(
            "{} Cannot install into {}: it has {NO_LOADER}",
            updated("v1.0.2", 2, "utilitybelt"),
            game.display()
        );
        assert_eq!(said, line);
        assert_eq!(
            read("scripts/UtilityBelt.asi").as_deref(),
            Some("new agent")
        );
        // An executable that is not there is no app to update.
        let refused = update(&game.join("none"), &release("v1.0.2"), None).unwrap_err();
        let start = format!("Cannot update {}: ", game.join("none").display());
        assert!(refused.starts_with(&start), "{refused}");
        fs::remove_dir_all(game).unwrap();
    }

    #[test]
    fn a_stale_agent_button_leaves_the_game_folder_alone() {
        let game = folder("stale-agent-button");
        fs::write(game.join(EXECUTABLE), "game").unwrap();
        fs::write(game.join(LOADER), "loader").unwrap();
        fs::create_dir(game.join(SCRIPTS)).unwrap();
        let mut watch = Watch::idle(0);
        watch.survey = Ok(Some(look(&game)));
        watch.install(Install::Agent, false, &[]);
        let news = watch.news.recv_timeout(Duration::from_secs(10)).unwrap();
        let News::Installed(Err(reason)) = news else {
            panic!("expected a canceled install");
        };
        let folder = game.canonicalize().unwrap();
        let prefix = format!("Did not install into {}:", folder.display());
        assert!(reason.starts_with(&prefix), "{reason}");
        assert_eq!(fs::read_dir(game.join(SCRIPTS)).unwrap().count(), 0);
        fs::remove_dir_all(game).unwrap();
    }

    #[test]
    fn the_watch_follows_what_its_threads_send() {
        // The watch of a window without its thread: the test sends what the threads do.
        let mut watch = Watch::idle(0);
        let send = |watch: &Watch, news| watch.sender.send(news).unwrap();
        let start = Instant::now();
        let after = |seconds: f32| start + Duration::from_secs_f32(seconds);

        // Nothing listens once the port has refused for five seconds beside a game: not
        // without a game, however long it refuses, and not before the five are over.
        assert!(!watch.follow(true, start) && !watch.follow(true, after(60.0)));
        send(&watch, News::Survey(Ok(Some(survey(true, Found::Missing)))));
        assert!(!watch.follow(true, after(60.0)) && !watch.follow(true, after(64.9)));
        assert!(watch.follow(true, after(65.0)));
        // A port that does not refuse ends that, and the five seconds begin anew.
        assert!(!watch.follow(false, after(66.0)) && !watch.follow(true, after(67.0)));
        assert!(!watch.follow(true, after(71.9)) && watch.follow(true, after(72.0)));

        // While an install is under way, a click starts no second one, which would say
        // that it downloads. The answer of the first ends it.
        watch.installing = true;
        watch.install(Install::Fix, false, &[]);
        assert_eq!(watch.installed, None);
        send(&watch, News::Installed(Ok(THERE.into())));
        watch.follow(false, start);
        assert_eq!(watch.installed, Some(Ok(THERE.into())));
        assert!(!watch.installing);
        // An ambiguous look clears the target and prevents another install.
        send(
            &watch,
            News::Survey(Err("Multiple toy2.exe processes".into())),
        );
        assert!(!watch.follow(true, after(73.0)));
        assert!(watch.target().is_none());
        watch.install(Install::Fix, false, &[]);
        assert!(!watch.installing);
        // The release that an install brought waits for the window to note it.
        let release = note(&"4c".repeat(32), "v1.4.0", &[("Fullscreen", "true")]);
        send(&watch, News::Noted(release.clone()));
        watch.follow(false, start);
        assert_eq!(watch.noted, Some(release));

        // The app asks GitHub nothing while the box `Check for updates` is unticked, and
        // nothing while the About panel is not in view.
        let fix = Fix::Release(REPOSITORY, "v1.3.0");
        assert_eq!(watch.latest(fix, false, true), None);
        assert_eq!(watch.latest(fix, true, false), None);
        assert!(watch.latest.is_empty());
        // The answer for a repository is there while the box is ticked, with no second
        // question, and it is forgotten once the box is unticked.
        send(&watch, News::Latest(REPOSITORY.into(), Ok("v1.3.1".into())));
        watch.follow(false, start);
        assert_eq!(watch.latest(fix, true, true), Some(&Ok("v1.3.1".into())));
        assert_eq!(watch.latest(Fix::Unknown, true, true), None);
        assert_eq!(watch.latest(fix, false, true), None);
        assert!(watch.latest.is_empty());
        // The answer for the app's own repository needs no panel in view, and the watch
        // notes an update that has replaced the executable of the app.
        let answer = Ok("v1.0.1".to_owned());
        send(&watch, News::Latest(APP_REPOSITORY.into(), answer.clone()));
        send(&watch, News::Updated);
        assert!(!watch.updated);
        watch.follow(false, start);
        assert_eq!(watch.latest_app(true), Some(&answer));
        assert!(watch.updated);
        assert_eq!(watch.latest_app(false), None);
        assert!(watch.latest.is_empty());
    }

    impl Watch {
        /// For a test of the window: a watch without the thread of the looks, to which an
        /// install has sent the release that it brought.
        pub fn noting(release: Installed) -> Self {
            let watch = Self::idle(0);
            watch.sender.send(News::Noted(release)).unwrap();
            watch
        }
    }
}
