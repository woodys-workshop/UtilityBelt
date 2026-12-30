//! The INI of ToyStory2Fix: its settings as ToyStory2Fix reads them, and a user's changes of
//! them in the INI of another release.

use std::collections::BTreeMap;

/// The one section that ToyStory2Fix asks its reader for.
const SECTION: &str = "ToyStory2Fix";

/// What the reader trims: the white space of C's `isspace`.
const SPACE: [char; 6] = [' ', '\t', '\n', '\x0B', '\x0C', '\r'];

/// A line that is a setting.
struct Setting<'a> {
    key: &'a str,
    value: &'a str,
    /// What the line has behind the value: white space, a comment and the line end.
    rest: &'a str,
}

/// The lines of an INI text with their line ends, each with the setting that ToyStory2Fix
/// reads from it, if it is one. Its reader, `linb::ini`, ends a line at its first `;` and
/// at the last ` //` before that, and trims it. `[name]` begins a section, and every other
/// line that is not empty is a setting of its section: a key and a value around the first
/// `=`, or a key alone.
fn lines(text: &str) -> impl Iterator<Item = (&str, Option<Setting<'_>>)> {
    let mut section = "";
    text.split_inclusive('\n').map(move |line| {
        let end = line.find(';').unwrap_or(line.len());
        let end = line[..end].rfind(" //").unwrap_or(end);
        let content = line[..end].trim_end_matches(SPACE);
        let rest = &line[content.len()..];
        // The reader skips a byte order mark at the start of a line.
        let content = content.trim_start_matches('\u{feff}');
        let content = content.trim_start_matches(SPACE);
        if content.starts_with('[') && content.ends_with(']') {
            section = content[1..content.len() - 1].trim_matches(SPACE);
            return (line, None);
        }
        if content.is_empty() || section != SECTION {
            return (line, None);
        }
        let (key, value) = content.split_once('=').unwrap_or((content, ""));
        let (key, value) = (key.trim_end_matches(SPACE), value.trim_start_matches(SPACE));
        (line, Some(Setting { key, value, rest }))
    })
}

/// The settings of an INI text as ToyStory2Fix reads it, each key with its value. Of two
/// lines with one key the first counts.
pub fn ini_settings(text: &str) -> BTreeMap<String, String> {
    let mut settings = BTreeMap::new();
    for setting in lines(text).filter_map(|(_, setting)| setting) {
        let value = settings.entry(setting.key.to_owned());
        value.or_insert_with(|| setting.value.to_owned());
    }
    settings
}

/// The INI of a release with a user's changes.
#[derive(Debug, PartialEq, Eq)]
pub struct Carried {
    pub text: String,
    /// The user's values that the text has in the place of the release's own, each with its
    /// key, in the order of the text.
    pub kept: Vec<(String, String)>,
    /// The keys of the user's changes that the release does not have.
    pub dropped: Vec<String>,
}

/// Carries a user's changes of the settings into the INI of a new release. A change is a
/// value of the user's INI that is not the default of the user's release. The new INI gets
/// a change as `key = value` in the line of its key, in front of what that line has behind
/// its value, and every other line of it stays byte for byte: its comments, its order and
/// its line ends.
pub fn carry(user: &str, defaults: &BTreeMap<String, String>, new: &str) -> Carried {
    let mut changed = ini_settings(user);
    changed.retain(|key, value| defaults.get(key) != Some(value));
    let (mut text, mut kept) = (String::new(), Vec::new());
    for (line, setting) in lines(new) {
        // ToyStory2Fix reads the first line of a key, so no later one takes the value.
        if let Some(Setting { key, value, rest }) = setting
            && let Some(change) = changed.remove(key)
            && change != value
        {
            text += &format!("{key} = {change}{rest}");
            kept.push((key.to_owned(), change));
        } else {
            text += line;
        }
    }
    Carried {
        text,
        kept,
        dropped: changed.into_keys().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::KnownFile;

    const RIBSHARK: &str = include_str!("../testdata/RibShark/v1.0.0.1.ini");
    const ANDETSTK: &str = include_str!("../testdata/AndetSTK/1.0.0.ini");
    const GRASMANEK94_3: &str = include_str!("../testdata/grasmanek94/version_3_0_0.ini");
    const V1_3_0: &str = include_str!("../testdata/cheeseandcereal/v1.3.0.ini");
    const V1_3_1: &str = include_str!("../testdata/cheeseandcereal/v1.3.1.ini");
    const V2_0_0: &str = include_str!("../testdata/cheeseandcereal/v2.0.0.ini");
    const V2_2_0: &str = include_str!("../testdata/cheeseandcereal/v2.2.0.ini");

    /// The INIs from the release archives of ToyStory2Fix and its forks, in upload order.
    const RELEASES: [(&str, &str, &str); 18] = [
        ("RibShark/ToyStory2Fix", "v1.0.0.1", RIBSHARK),
        ("RibShark/ToyStory2Fix", "v1.1.0", RIBSHARK),
        ("icup321/ToyStory2Fix", "v1.0.0", RIBSHARK),
        ("AndetSTK/ToyStory2Fix", "1.0.0", ANDETSTK),
        ("AndetSTK/ToyStory2Fix", "1.0.1", ANDETSTK),
        ("AndetSTK/ToyStory2Fix", "1.0.2", ANDETSTK),
        (
            "Juan-Antonio-Doe/ToyStory2Fix",
            "v1.0.0",
            include_str!("../testdata/Juan-Antonio-Doe/v1.0.0.ini"),
        ),
        (
            "grasmanek94/ToyStory2Fix",
            "version_1_0_0",
            include_str!("../testdata/grasmanek94/version_1_0_0.ini"),
        ),
        (
            "grasmanek94/ToyStory2Fix",
            "version_2_0_0",
            include_str!("../testdata/grasmanek94/version_2_0_0.ini"),
        ),
        ("grasmanek94/ToyStory2Fix", "version_3_0_0", GRASMANEK94_3),
        (
            "cheeseandcereal/ToyStory2Fix",
            "v1.2.0",
            include_str!("../testdata/cheeseandcereal/v1.2.0.ini"),
        ),
        ("cheeseandcereal/ToyStory2Fix", "v1.3.0", V1_3_0),
        ("cheeseandcereal/ToyStory2Fix", "v1.3.1", V1_3_1),
        ("cheeseandcereal/ToyStory2Fix", "v2.0.0", V2_0_0),
        ("cheeseandcereal/ToyStory2Fix", "v2.0.1", V2_0_0),
        (
            "cheeseandcereal/ToyStory2Fix",
            "v2.1.0",
            include_str!("../testdata/cheeseandcereal/v2.1.0.ini"),
        ),
        ("cheeseandcereal/ToyStory2Fix", "v2.2.0", V2_2_0),
        ("cheeseandcereal/ToyStory2Fix", "v2.2.1", V2_2_0),
    ];

    fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        let pair = |(key, value): &(&str, &str)| (key.to_string(), value.to_string());
        pairs.iter().map(pair).collect()
    }

    /// The INI of a release with other values in the lines of some keys, and every other
    /// byte as it is.
    fn with(ini: &str, values: &[(&str, &str)]) -> String {
        let settings = ini_settings(ini);
        let mut text = ini.to_owned();
        for (key, value) in values {
            let line = format!("\n{key} = {}", settings[*key]);
            assert_eq!(text.matches(&line).count(), 1, "{key}");
            text = text.replace(&line, &format!("\n{key} = {value}"));
        }
        text
    }

    #[test]
    fn a_text_is_read_as_toystory2fix_reads_it() {
        let text = "\u{feff}[ToyStory2Fix]\r\n\
            Key=1 ; one\r\n\
            ; Other = 2\r\n\
            \tWide  =  a b \r\n\
            Slashes = 3 // three\n\
            Address = http://a // b // c\n\
            Key = 4\n\
            word\n\
            Empty =\n\
            Equals = a = b\n\
            [Other]\n\
            Elsewhere = 5\n\
            [ ToyStory2Fix ]\n\
            Again = 6";
        let settings = [
            ("Address", "http://a // b"),
            ("Again", "6"),
            ("Empty", ""),
            ("Equals", "a = b"),
            ("Key", "1"),
            ("Slashes", "3"),
            ("Wide", "a b"),
            ("word", ""),
        ];
        assert_eq!(Vec::from_iter(ini_settings(text)), pairs(&settings));
        // A setting above the section line and one of a section with another name are not
        // read, and the name of the section is held letter by letter.
        let outside = "Above = 1\n[toystory2fix]\nLower = 2\n[ToyStory2Fix]\nKey = 3\n";
        assert_eq!(
            Vec::from_iter(ini_settings(outside)),
            pairs(&[("Key", "3")])
        );
    }

    /// The defaults of the list are the settings of the INI files.
    #[test]
    fn the_known_files_have_the_settings_of_each_release() {
        let files = include_str!("../../../data/known/files.json");
        let files: Vec<KnownFile> = serde_json::from_str(files).unwrap();
        let mut counts = Vec::new();
        for (repository, release, ini) in RELEASES {
            let of = |file: &&KnownFile| file.repository == repository && file.release == release;
            let file = files.iter().find(of).unwrap();
            let settings = ini_settings(ini);
            counts.push(settings.len());
            assert_eq!(file.defaults, Some(settings), "{repository} {release}");
        }
        assert_eq!(
            counts,
            [
                6, 6, 6, 9, 9, 9, 10, 17, 20, 22, 14, 15, 15, 28, 28, 28, 32, 32
            ]
        );
        let newest = ini_settings(V2_2_0);
        assert_eq!(newest["UninvertCamera"], "false");
        assert_eq!(newest["ResolutionWidth"], "auto");
        assert_eq!(ini_settings(GRASMANEK94_3)["MouseSensitivity"], "4.0");
    }

    #[test]
    fn every_release_is_carried_into_every_later_one() {
        for (index, (_, old_release, old)) in RELEASES.iter().enumerate() {
            for (_, new_release, new) in &RELEASES[index + 1..] {
                let (defaults, release) = (ini_settings(old), ini_settings(new));
                let lacking = |key: &&String| !release.contains_key(*key);
                let dropped = Vec::from_iter(defaults.keys().filter(lacking).cloned());

                // A user who changed nothing gets the new INI.
                let unchanged = Carried {
                    text: new.to_string(),
                    kept: Vec::new(),
                    dropped: Vec::new(),
                };
                let carried = carry(old, &defaults, new);
                assert_eq!(carried, unchanged, "{old_release} {new_release}");

                // A user who changed every value keeps each one that the new INI has a line
                // for, and no other byte of the new INI is another.
                let user = Vec::from_iter(defaults.keys().map(|key| (key.as_str(), "mine")));
                let user = with(old, &user);
                let shared = release.keys().filter(|key| defaults.contains_key(*key));
                let shared = Vec::from_iter(shared.map(|key| (key.as_str(), "mine")));
                let mut carried = carry(&user, &defaults, new);
                carried.kept.sort();
                let changed = Carried {
                    text: with(new, &shared),
                    kept: pairs(&shared),
                    dropped,
                };
                assert_eq!(carried, changed, "{old_release} {new_release}");
            }
        }
    }

    #[test]
    fn a_change_is_kept_and_a_default_is_not() {
        // A user of 1.3.0 who changed three values and left the camera as the release had it.
        let changes = [
            ("Fullscreen", "false"),
            ("ResolutionWidth", "1600"),
            ("ResolutionHeight", "900"),
        ];
        let defaults = ini_settings(V1_3_0);
        let carried = carry(&with(V1_3_0, &changes), &defaults, V1_3_1);
        assert_eq!(carried.text, with(V1_3_1, &changes));
        assert_eq!(carried.kept, pairs(&changes));
        assert_eq!(carried.dropped, [""; 0]);
        // The default of the camera changed between the two releases, and the user has the
        // new one.
        assert_eq!(defaults["UninvertCamera"], "true");
        assert_eq!(ini_settings(&carried.text)["UninvertCamera"], "false");

        // A user who had changed the camera to what the new release has gets the new INI.
        let user = with(V1_3_0, &[("UninvertCamera", "false")]);
        let carried = carry(&user, &defaults, V1_3_1);
        assert!(carried.text == V1_3_1 && carried.kept.is_empty() && carried.dropped.is_empty());

        // A changed key that the new release lacks is named, and an unchanged one is not.
        let user = with(
            RIBSHARK,
            &[("Allow32Bit", "false"), ("Widescreen", "false")],
        );
        let carried = carry(&user, &ini_settings(RIBSHARK), V1_3_1);
        assert_eq!(carried.text, with(V1_3_1, &[("Widescreen", "false")]));
        assert_eq!(carried.kept, pairs(&[("Widescreen", "false")]));
        assert_eq!(carried.dropped, ["Allow32Bit"]);
        let carried = carry(RIBSHARK, &ini_settings(RIBSHARK), V1_3_1);
        assert_eq!(carried.dropped, [""; 0]);
    }

    #[test]
    fn a_changed_line_keeps_what_is_behind_its_value() {
        // The INI of this release has line ends of both kinds.
        let new = GRASMANEK94_3;
        assert!(new.contains("MouseLook = true\r\n"));
        assert!(new.contains("ObjectDrawDistance = 65536\n"));
        // The user's INI has the other line end in each of the two lines, a comment behind
        // a value, and no line end at its end.
        let user = "[ToyStory2Fix]\nMouseLook=false ; no mouse\nObjectDrawDistance = 4096\r\n\
            PortableGame = true";
        let carried = carry(user, &ini_settings(new), new);
        let kept = [
            ("MouseLook", "false"),
            ("ObjectDrawDistance", "4096"),
            ("PortableGame", "true"),
        ];
        assert_eq!(carried.text, with(new, &kept));
        assert_eq!(carried.kept, pairs(&kept));
        assert!(carried.text.contains("MouseLook = false\r\n"));
        assert!(carried.text.contains("ObjectDrawDistance = 4096\n"));
        assert!(carried.text.ends_with("PortableGame = true\r\n"));

        // A comment behind a value of the new INI stays behind the user's value.
        let new = "[ToyStory2Fix]\r\nWidth = auto  ; in pixels\r\nHeight = auto // too\r\n";
        let user = "[ToyStory2Fix]\nWidth = 1600\nHeight = 900";
        let carried = carry(user, &ini_settings(new), new);
        let text = "[ToyStory2Fix]\r\nWidth = 1600  ; in pixels\r\nHeight = 900 // too\r\n";
        assert_eq!(carried.text, text);
    }

    #[test]
    fn what_toystory2fix_does_not_read_is_not_carried() {
        let new = "[ToyStory2Fix]\nKey = 1\nOther = 2\nKey = 3\n";
        let defaults = ini_settings(new);
        let carried = |user: &str| carry(user, &defaults, new);
        let unchanged = Carried {
            text: new.to_owned(),
            kept: Vec::new(),
            dropped: Vec::new(),
        };

        // Of a key that the user's INI has twice, the first value is the user's. And of a
        // key that the new INI has twice, the first line takes it.
        let twice = carried("[ToyStory2Fix]\nKey = 5\nKey = 1\nOther = 2\nOther = 6\n");
        assert_eq!(twice.text, "[ToyStory2Fix]\nKey = 5\nOther = 2\nKey = 3\n");
        assert_eq!(twice.kept, pairs(&[("Key", "5")]));

        // ToyStory2Fix reads no setting of an INI without the line of its section.
        assert_eq!(carried("Key = 5\nOther = 6\n"), unchanged);
        // Nor of a file that is no INI.
        assert_eq!(carried(""), unchanged);
        assert_eq!(carried("{ \"Key\": 5 }\nMZ\u{0}\u{3}=\u{0}\n"), unchanged);
    }
}
