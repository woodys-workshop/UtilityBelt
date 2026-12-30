//! Game discovery by agent port or explicit folder, using Windows process information or
//! the host's `/proc` under Wine.

use std::env;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use belt_protocol::{DEFAULT_PORT, PORT_VARIABLE};
#[cfg(windows)]
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// Selects a game folder even when no game is running there.
const GAME_VARIABLE: &str = "UTILITYBELT_GAME";
/// The game's executable, and the ASI loader that ToyStory2Fix ships, by their names in the
/// game's folder, which can have them in any case.
pub const EXECUTABLE: &str = "toy2.exe";
pub const LOADER: &str = "dsound.dll";

/// The game of an app.
#[derive(Debug, PartialEq)]
pub struct Game {
    /// The folder of its `toy2.exe`.
    pub folder: PathBuf,
    /// Whether the sole matching process in this folder has mapped its `dsound.dll`, when known.
    pub loaded: Option<bool>,
    /// The latest known start time of a matching process in this folder.
    pub started: Option<SystemTime>,
}

/// The explicit game folder, running or not, or the only running game with this port.
pub fn find(port: u16) -> Result<Option<Game>, String> {
    select(
        port,
        running(port),
        env::var_os(GAME_VARIABLE).map(PathBuf::from),
    )
}

pub(super) fn same_folder(left: &Path, right: &Path) -> bool {
    left == right || matches!((left.canonicalize(), right.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Each entry is a `toy2.exe` configured for this port, even when its folder is unknown.
fn select(
    port: u16,
    mut games: Vec<Option<Game>>,
    folder: Option<PathBuf>,
) -> Result<Option<Game>, String> {
    if let Some(folder) = folder {
        let matches: Vec<_> = games
            .into_iter()
            .flatten()
            .filter(|game| same_folder(&game.folder, &folder))
            .collect();
        let loaded = match matches.as_slice() {
            [game] => game.loaded,
            _ => None,
        };
        return Ok(Some(Game {
            folder,
            loaded,
            started: matches.iter().filter_map(|game| game.started).max(),
        }));
    }
    if games.len() > 1 {
        return Err(format!(
            "Multiple toy2.exe processes are configured for port {port}. Set {GAME_VARIABLE} to the desired game folder or close the extra copies."
        ));
    }
    Ok(games.pop().flatten())
}

/// The name of a file without its folder, for a path of Windows or of Linux.
pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// The port on which the agent of a game with these variables listens: that of
/// `UTILITYBELT_PORT`, or the agent's own without the variable.
fn port_of<'a>(mut variables: impl Iterator<Item = &'a str>) -> Option<u16> {
    let port = variables.find_map(|variable| {
        let (name, value) = variable.split_once('=')?;
        name.eq_ignore_ascii_case(PORT_VARIABLE).then_some(value)
    });
    port.map_or(Some(DEFAULT_PORT), |port| port.parse().ok())
}

/// The processes of `/proc`. Under Wine a game is a process of the host, whose command
/// line is that of its Windows program and whose mapped files the kernel names by their
/// paths, so the search knows nothing of the launcher, the prefix or drive letters.
#[cfg(not(windows))]
fn running(port: u16) -> Vec<Option<Game>> {
    use std::fs;

    let Ok(processes) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    let text = |pid: u32, file: &str| {
        let bytes = fs::read(format!("/proc/{pid}/{file}")).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    };
    let pids = processes.flatten().filter_map(|process| {
        let pid = process.file_name().to_str()?.parse::<u32>().ok()?;
        let matches = is_game(&text(pid, "cmdline")?)
            && port_of(text(pid, "environ")?.split('\0')) == Some(port);
        matches.then_some(pid)
    });
    pids.map(|pid| {
        let mut game = mapped(&text(pid, "maps")?)?;
        game.started = text(pid, "stat").and_then(|stat| {
            let uptime = fs::read_to_string("/proc/uptime").ok()?;
            SystemTime::now().checked_sub(age(&stat, &uptime)?)
        });
        Some(game)
    })
    .collect()
}

/// How long a process has run, from its `/proc/PID/stat` and from `/proc/uptime`, which
/// begins with the seconds since the system started. The 22nd field of `stat` is when the
/// process started, in hundredths of a second since then. The second is the name of the
/// process in brackets, which can have spaces and brackets.
#[cfg(not(windows))]
fn age(stat: &str, uptime: &str) -> Option<Duration> {
    let start = stat.rsplit_once(')')?.1.split_whitespace().nth(19)?;
    let (start, uptime): (f64, f64) =
        (start.parse().ok()?, uptime.split(' ').next()?.parse().ok()?);
    Duration::try_from_secs_f64(uptime - start / 100.0).ok()
}

/// Whether a command line is the game's: its first word names `toy2.exe`, in any case and
/// in any folder. Not by the name of the process, which under Wine is that of the main
/// thread.
#[cfg(not(windows))]
fn is_game(cmdline: &str) -> bool {
    let first = cmdline.split('\0').next().unwrap_or_default();
    file_name(first).eq_ignore_ascii_case(EXECUTABLE)
}

/// The game of a process with these mapped files, as `/proc/PID/maps` lists them: the
/// folder of the mapped `toy2.exe`, and whether the `dsound.dll` of that folder is mapped.
#[cfg(not(windows))]
fn mapped(maps: &str) -> Option<Game> {
    // A line ends with the path of its file, which is where its first `/` is.
    let files = || {
        let paths = maps
            .lines()
            .filter_map(|line| line.find('/').map(|at| &line[at..]));
        paths.map(Path::new)
    };
    let named = |file: &Path, name: &str| {
        let found = file.file_name();
        found.is_some_and(|found| found.eq_ignore_ascii_case(name))
    };
    let folder = files().find(|file| named(file, EXECUTABLE))?.parent()?;
    let loaded = files().any(|file| named(file, LOADER) && file.parent() == Some(folder));
    Some(Game {
        folder: folder.to_owned(),
        loaded: Some(loaded),
        started: None,
    })
}

/// Games with this port among the processes of Windows. Under Wine they are those of the
/// app's own prefix.
#[cfg(windows)]
fn running(port: u16) -> Vec<Option<Game>> {
    let Ok(mut system) = System::new() else {
        return Vec::new();
    };
    let always = UpdateKind::Always;
    let facts = ProcessRefreshKind::nothing()
        .with_exe(always)
        .with_environ(always);
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, facts);
    let games = system.processes().values().filter(|process| {
        let variables = process
            .environ()
            .iter()
            .filter_map(|variable| variable.to_str());
        process.name().eq_ignore_ascii_case(EXECUTABLE) && port_of(variables) == Some(port)
    });
    games
        .map(|game| {
            // The crate has the start in whole seconds.
            let started = SystemTime::UNIX_EPOCH + Duration::from_secs(game.start_time());
            Some(Game {
                folder: game.exe()?.parent()?.to_owned(),
                loaded: None,
                started: Some(started),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(folder: impl Into<PathBuf>, start: u64) -> Game {
        Game {
            folder: folder.into(),
            loaded: Some(true),
            started: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(start)),
        }
    }

    #[test]
    fn automatic_discovery_counts_all_matching_processes() {
        let discover = |games| select(21763, games, None);
        let found = || Some(game("a", 1));
        assert_eq!(discover(vec![]), Ok(None));
        assert_eq!(discover(vec![None]), Ok(None));
        assert_eq!(discover(vec![found()]), Ok(found()));
        for games in [
            vec![found(), found()],
            vec![found(), Some(game("b", 2))],
            vec![found(), None],
            vec![None, None],
        ] {
            let error = discover(games).unwrap_err();
            assert!(error.contains("21763") && error.contains(GAME_VARIABLE));
        }
    }

    #[test]
    fn explicit_folder_keeps_its_path_and_uses_only_its_matching_processes() {
        let cwd = env::current_dir().unwrap();
        let matching = |start| Some(game(&cwd, start));
        let other = || {
            Some(Game {
                loaded: Some(false),
                ..game("other", 3)
            })
        };
        let find = |games| select(21763, games, Some(".".into())).unwrap().unwrap();
        assert_eq!(
            find(vec![other(), None]),
            Game {
                folder: ".".into(),
                started: None,
                loaded: None,
            }
        );
        assert_eq!(find(vec![other(), matching(1), None]), game(".", 1));
        for (first, second) in [(1, 2), (2, 1)] {
            assert_eq!(
                find(vec![matching(first), other(), matching(second)]),
                Game {
                    loaded: None,
                    ..game(".", 2)
                }
            );
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn the_game_among_the_processes() {
        // The command line of a game under Proton and under a plain Wine, with a folder
        // whose name has a space and a name in capitals, and those of what starts a game.
        let folder = r"X:\documents\Toy Story 2";
        for game in [
            format!("{folder}\\toy2.exe\0--windowed\0-w\0960\0"),
            format!("{folder}\\TOY2.EXE\0"),
            "Z:/home/woody/game/Toy2.exe".to_owned(),
            "toy2.exe\0-w\0".to_owned(),
        ] {
            assert!(is_game(&game), "{game}");
        }
        for other in [
            "start.exe\0/exec\0toy2.exe\0",
            "/usr/bin/python3\0/usr/bin/umu-run\0/home/woody/game/toy2.exe\0",
            r"C:\windows\system32\services.exe",
            r"X:\game\toy2.exe.bak",
            r"X:\game\not-toy2.exe",
            "",
        ] {
            assert!(!is_game(other), "{other}");
        }

        // The port of a game: that of its environment, and the agent's own without one. A
        // port that is no number is the port of no app.
        let port = |environ: &str| port_of(environ.split('\0'));
        assert_eq!(
            port("HOME=/home/woody\0UTILITYBELT_PORT=21763\0"),
            Some(21763)
        );
        assert_eq!(port("UtilityBelt_Port=21763\0"), Some(21763));
        assert_eq!(
            port("HOME=/home/woody\0UTILITYBELT_PORTS=21763\0"),
            Some(21720)
        );
        assert_eq!(port(""), Some(21720));
        assert_eq!(port("UTILITYBELT_PORT=\0"), None);
        assert_eq!(port("UTILITYBELT_PORT=99999\0"), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn the_age_of_a_process() {
        // The `stat` of a game under Proton, whose name has a space and a bracket, 300.25
        // seconds after the system started.
        let fields = "S 1 2 2 0 -1 4194560 9 0 0 0 5 3 0 0 20 0 9 0 30025 1024 8";
        let stat = format!("4711 (toy 2) .exe) {fields}");
        let age = |uptime: &str| age(&stat, uptime).map(|age| age.as_secs_f64());
        assert_eq!(age("420.75 1234.56\n"), Some(120.5));
        // A text that is no `stat`, no uptime, and an uptime before the start.
        for (stat, uptime) in [("", "420.75"), ("4711 (toy2.exe) S 1", "420.75")] {
            assert_eq!(super::age(stat, uptime), None, "{stat}");
        }
        assert_eq!((age(""), age("300.0 1.0")), (None, None));
    }

    #[cfg(not(windows))]
    #[test]
    fn the_folder_among_the_mapped_files() {
        // The maps of a game under Proton, with the ASI loader of its folder beside Wine's
        // own `dsound.dll`, in a folder whose name has a space.
        let game = "/home/woody/Toy Story 2";
        let wine = "/home/woody/.steam/GE-Proton/files/lib/wine/i386-windows";
        let line =
            |range: &str, file: &str| format!("{range} r-xp 00000000 fd:00 116395446  {file}\n");
        let maps = [
            "00010000-00011000 rw-p 00000000 00:00 0\n".to_owned(),
            line("00400000-004df000", &format!("{game}/Toy2.exe")),
            line("799c0000-799ff000", &format!("{wine}/ddraw.dll")),
            line("7a590000-7a5b2000", &format!("{wine}/dsound.dll")),
            line("7a6b0000-7a6b1000", &format!("{game}/DSOUND.dll")),
            "7ffe0000-7ffe1000 r--p 00000000 00:00 0  [vvar]\n".to_owned(),
        ];
        let found = |maps: &str| mapped(maps).map(|game| (game.folder, game.loaded));
        let folder = PathBuf::from(game);
        assert_eq!(found(&maps.concat()), Some((folder.clone(), Some(true))));
        // With a DLL override that keeps the loader out, the game has Wine's own alone, and
        // a loader that an install moved away is not that of the folder.
        assert_eq!(
            found(&[&maps[..4], &maps[5..]].concat().concat()),
            Some((folder.clone(), Some(false)))
        );
        let moved = maps
            .concat()
            .replace("2/DSOUND", "2/UtilityBelt-backups/1/DSOUND");
        assert_eq!(found(&moved), Some((folder, Some(false))));
        // Without the mapped executable the folder is unknown.
        assert_eq!(found(&maps[2..].concat()), None);
        assert_eq!(found(""), None);
    }
}
