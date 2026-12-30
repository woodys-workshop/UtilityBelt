//! The settings file: what the window keeps between runs, as JSON beside the executable.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{env, fs, io};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::shell::Kept;

const NAME: &str = "utilitybelt.json";
/// The name under which a file that the app could not read is kept.
const UNREADABLE: &str = "utilitybelt.unreadable.json";
/// How often the window holds its settings against the file.
const INTERVAL: Duration = Duration::from_secs(1);

pub struct Settings {
    path: PathBuf,
    /// What the file holds.
    file: Vec<u8>,
    /// Whether the file holds something that the app could not read. It gets another name
    /// before the app writes its own, so that a typing mistake does not cost the settings.
    unreadable: bool,
    /// When the settings were last held against the file.
    checked: Instant,
    /// Why the file cannot be written, for the top bar, until a write succeeds.
    pub failure: Option<String>,
}

/// What the app writes to the file: the version of the file, which is 1, then the settings.
#[derive(Serialize)]
struct File<'a> {
    version: u32,
    #[serde(flatten)]
    kept: &'a Kept,
}

impl Settings {
    /// Where the file is: beside the executable, or in the working directory if the system
    /// does not say where the executable is.
    pub fn beside_the_executable() -> PathBuf {
        let executable = env::current_exe().unwrap_or_default();
        executable.with_file_name(NAME)
    }

    /// Reads the file. Returns it with what it holds of the last run: nothing for a file
    /// that is missing or empty, and of any other what the app can read. A file of settings
    /// without a version is deleted, and the app starts as without a file.
    pub fn load(path: PathBuf) -> (Self, Kept) {
        let mut file = fs::read(&path).unwrap_or_default();
        let parts = serde_json::from_slice::<Map<String, Value>>(&file);
        if parts.is_ok_and(|parts| !parts.contains_key("version")) {
            let _ = fs::remove_file(&path);
            file.clear();
        }
        let (kept, whole) = if file.is_empty() {
            (Kept::default(), true)
        } else {
            Kept::parse(&file)
        };
        let settings = Self {
            path,
            file,
            unreadable: !whole,
            checked: Instant::now(),
            failure: None,
        };
        (settings, kept)
    }

    /// Where the file is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether it is time to hold the settings against the file: once a second for a window
    /// that asks in every frame, so that a drag does not write the file again and again.
    pub fn due(&mut self) -> bool {
        let due = self.checked.elapsed() >= INTERVAL;
        if due {
            self.checked = Instant::now();
        }
        due
    }

    /// Writes the settings, unless the file holds them. If that fails, the app goes on
    /// without it, and the next call tries again.
    pub fn write(&mut self, kept: &Kept) {
        let written = self.replace(kept);
        let path = self.path.display();
        self.failure = written
            .err()
            .map(|error| format!("cannot write {path}: {error}"));
    }

    fn replace(&mut self, kept: &Kept) -> io::Result<()> {
        let mut text = serde_json::to_string_pretty(&File { version: 1, kept })?;
        text.push('\n');
        if text.as_bytes() == self.file {
            return Ok(());
        }
        if self.unreadable {
            fs::rename(&self.path, self.path.with_file_name(UNREADABLE))?;
            self.unreadable = false;
        }
        // The text goes to a file of another name, which then takes the place of the settings
        // file: a write that is cut short leaves the settings file whole.
        let new = self.path.with_extension("json.new");
        fs::write(&new, &text)?;
        fs::rename(new, &self.path)?;
        self.file = text.into_bytes();
        Ok(())
    }
}

#[cfg(test)]
pub mod tests {
    use std::process;

    use super::*;

    /// An empty directory for a test, among the system's temporary files.
    pub fn folder(test: &str) -> PathBuf {
        let folder = env::temp_dir().join(format!("utilitybelt-{test}-{}", process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn text(path: &PathBuf) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn written_when_the_settings_change() {
        let folder = folder("written");
        let path = folder.join(NAME);
        // No file: the app starts with nothing kept and writes that.
        let (mut settings, mut kept) = Settings::load(path.clone());
        settings.write(&kept);
        let first = text(&path);
        assert!(first.ends_with("}\n") && settings.failure.is_none());
        assert!(first.starts_with("{\n  \"version\": 1,\n"), "{first}");

        // A change is written, and the directory has the settings file alone.
        kept.common.removed.push("Speed".into());
        settings.write(&kept);
        assert!(text(&path) != first && text(&path).contains("Speed"));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);

        // The next run reads what this one wrote. It writes nothing while nothing changes:
        // the file that was removed stays away.
        let (mut settings, kept) = Settings::load(path.clone());
        assert_eq!(kept.common.removed, ["Speed"]);
        fs::remove_file(&path).unwrap();
        settings.write(&kept);
        assert!(!path.exists());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_unreadable_file_is_kept_under_another_name() {
        let folder = folder("unreadable");
        let (path, aside) = (folder.join(NAME), folder.join(UNREADABLE));
        // A file with a typing mistake, and one of which the app can read a part.
        for unreadable in [r#"{"advanced": true,"#, r#"{"version": 1, "hex": 7}"#] {
            fs::write(&path, unreadable).unwrap();
            let (mut settings, mut kept) = Settings::load(path.clone());
            // Nothing is touched before the app writes its own file.
            assert!(text(&path) == unreadable && !aside.exists());
            settings.write(&kept);
            assert_eq!(text(&aside), unreadable);
            assert!(Kept::parse(text(&path).as_bytes()).1 && settings.failure.is_none());
            // A later write leaves the file of the other name as it is.
            fs::write(&aside, "left").unwrap();
            kept.common.removed.push("Speed".into());
            settings.write(&kept);
            assert!(text(&aside) == "left" && text(&path).contains("Speed"));
            fs::remove_file(&aside).unwrap();
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_file_without_a_version_is_deleted() {
        let folder = folder("version");
        let path = folder.join(NAME);
        fs::write(&path, r#"{"common": {"removed": ["Speed"]}}"#).unwrap();
        // The app starts as without a file, and the file that it writes has the version.
        let (mut settings, kept) = Settings::load(path.clone());
        assert!(!path.exists() && kept.common.removed.is_empty());
        settings.write(&kept);
        assert!(text(&path).contains(r#""version": 1"#));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_app_goes_on_without_a_file_that_it_cannot_write() {
        let folder = folder("unwritable");
        // A directory that is not there stands for one that cannot be written.
        let path = folder.join("missing").join(NAME);
        let (mut settings, kept) = Settings::load(path.clone());
        settings.write(&kept);
        let failure = settings.failure.clone().unwrap_or_default();
        let start = format!("cannot write {}: ", path.display());
        assert!(failure.starts_with(&start), "{failure}");
        // The next write tries again, and the line goes when it succeeds.
        fs::create_dir(folder.join("missing")).unwrap();
        settings.write(&kept);
        assert!(settings.failure.is_none() && path.exists());
        fs::remove_dir_all(folder).unwrap();
    }
}
