//! The command `rng` of the command line, and the link of a connection of the command
//! line, which takes the log out of the game while other commands run.

use std::fs::File;
use std::io::{self, BufWriter, Write as _};

use belt_data::hex;
use belt_protocol::{Identity, RandomEvent, RandomWrite, Reply, Request, VERSION};

use super::capture::{Capture, Event};
use crate::cli::{self, Game};
use crate::link::Link;
use crate::model::Model;

/// The second line of a file of `rng read`: the names of the 11 fields of a line.
const FIELDS: &str = "kind\tupdate\tat\tbefore\tafter\tcaller\tslot0\tslot1\tslot2\tactor\tthread";

/// What a command prints: names, each with its value.
type Lines = Vec<(&'static str, String)>;

/// The link of a connection of the command line. Behind every request that it sends, it
/// takes the events of a log that is on out of the game: the game keeps 65,535 of them,
/// and other commands can run for long.
pub struct Logged {
    link: Box<dyn Link>,
    /// The capture of the connection, from its first `rng on` on.
    capture: Option<Capture>,
    /// The log of the last `rng on` that the game accepted.
    log: Option<Taken>,
}

/// What the connection has taken of a log.
struct Taken {
    /// The first line of a file of `rng read`: what the log is of.
    about: String,
    events: Vec<Event>,
}

impl Link for Logged {
    fn request(&mut self, request: &Request) -> io::Result<Reply> {
        let reply = self.link.request(request)?;
        // The game has answered the request, whatever becomes of the take behind it. A
        // link that broke there fails the next request.
        let _ = self.idle();
        Ok(reply)
    }
}

/// The command `rng`, for the connection of a game. `on` has the game log every write of
/// its random cursor and the start and the end of every update, and from then on the
/// connection takes the events out of the game behind every request and while it waits
/// for a command. `read` writes a line for each event since `on` to a file. `off` ends
/// the log, whose events stay for `read`, and so does the end of the connection.
pub fn command(game: &mut Game<'_>, args: &[String]) -> cli::Result<()> {
    let lines = match args {
        [on] if on == "on" => {
            let (model, identity) = (game.model()?, game.identity);
            game.link.logged().on(model, identity)?
        }
        [off] if off == "off" => game.link.logged().off()?,
        [read, file] if read == "read" => game.link.logged().read(file)?,
        _ => return Err(cli::usage().into()),
    };
    let mut out = io::stdout();
    for (name, value) in lines {
        writeln!(out, "{name}={value}")?;
    }
    Ok(())
}

impl Logged {
    /// The link of a connection over a link to a game: it takes a log out of the game
    /// behind every request once `rng on` has started one.
    pub fn new(link: Box<dyn Link>) -> Self {
        let (capture, log) = (None, None);
        Self { link, capture, log }
    }

    /// Takes the events of a log that is on out of the game: behind a request, and for
    /// the time in which the command line waits for its next command.
    pub fn idle(&mut self) -> io::Result<()> {
        if let (Some(capture), Some(log)) = (&mut self.capture, &mut self.log) {
            log.events.extend(capture.take(self.link.as_mut())?);
        }
        Ok(())
    }

    /// `rng on`: starts a log, which takes the place of the log before. A refusal of
    /// the game is the error, and the next `rng on` asks again, but behind a log that
    /// another thread has ended.
    fn on(&mut self, model: &Model, identity: &Identity) -> cli::Result<Lines> {
        let link = self.link.as_mut();
        let capture = match &mut self.capture {
            Some(capture) => capture,
            none => none.insert(Capture::new(model, identity.image_base)?),
        };
        if capture.armed().is_some() {
            return Err("the log is on: rng off ends it".into());
        }
        capture.arm(link)?;
        let Some(armed) = capture.armed() else {
            let reason = capture.refused().unwrap_or_default().to_owned();
            capture.disarm(link)?;
            return Err(reason.into());
        };
        let range = |(address, length): (u32, u32)| format!("{address:#010X}+{length}");
        let [code, variables, ring] = [armed.code, armed.variables, armed.ring].map(range);
        let (places, sha256) = (capture.places(), hex(&identity.exe_sha256));
        let (cursor, table) = (places.cursor, places.table);
        // The file has its numbers in lower case, as its lines have theirs.
        let about = format!(
            "# sha256={sha256} protocol={VERSION} cursor={cursor:#010X} table={table:#010X} \
             code={code} variables={variables} ring={ring}"
        );
        let mut lines = vec![
            ("places", armed.places.to_string()),
            ("actor_call", format!("{:#010X}", places.actor_call)),
            ("code", code),
            ("variables", variables),
            ("ring", ring),
        ];
        lines.extend(told(capture));
        self.log = Some(Taken {
            about: about.to_lowercase(),
            events: Vec::new(),
        });
        Ok(lines)
    }

    /// `rng off`: ends the log and takes what the game has left of it. Where the game
    /// cannot end its log, the command says why, and the next `rng on` has it try again.
    fn off(&mut self) -> cli::Result<Lines> {
        let capture = self.capture.as_mut();
        let capture = capture.filter(|capture| capture.armed().is_some());
        let (Some(capture), Some(log)) = (capture, &mut self.log) else {
            return Err("the log is not on".into());
        };
        log.events.extend(capture.disarm(self.link.as_mut())?);
        let mut lines = log.counts();
        lines.extend(told(capture));
        // Why the game could not end the log is said once: it stands no more.
        capture.disarm(self.link.as_mut())?;
        Ok(lines)
    }

    /// `rng read`: writes the events of the log to a file, with those that the game has
    /// now.
    fn read(&mut self, file: &str) -> cli::Result<Lines> {
        let (Some(capture), Some(log)) = (&mut self.capture, &mut self.log) else {
            return Err("there is no log: rng on starts one".into());
        };
        log.events.extend(capture.take(self.link.as_mut())?);
        let written = log.write(file);
        written.map_err(|error| format!("cannot write {file}: {error}"))?;
        let mut lines = log.counts();
        lines.extend(problem(capture));
        Ok(lines)
    }
}

impl Taken {
    /// How many events the log has, and how many the game lost.
    fn counts(&self) -> Lines {
        let lost = self.events.iter().filter_map(|event| match event {
            Event::Lost(events) => Some(u64::from(*events)),
            _ => None,
        });
        let (gaps, lost) = (lost.clone().count(), lost.sum::<u64>());
        let events = self.events.len() - gaps;
        vec![("events", events.to_string()), ("lost", lost.to_string())]
    }

    /// Writes the file of `rng read`: what the log is of, the names of the fields, and a
    /// line for each event.
    fn write(&self, file: &str) -> io::Result<()> {
        let mut out = BufWriter::new(File::create(file)?);
        writeln!(out, "{}\n{FIELDS}", self.about)?;
        for event in &self.events {
            writeln!(out, "{}", line(event))?;
        }
        out.flush()
    }
}

/// Why a log has ended by itself, or why the game could not end it, where either is.
fn problem(capture: &Capture) -> Option<(&'static str, String)> {
    capture.refused().map(|reason| ("problem", reason.into()))
}

/// What is wrong with a log, and the game's status when it last switched the log.
fn told(capture: &Capture) -> Lines {
    let status = capture.switched();
    let status = status.iter().flat_map(cli::status_lines);
    problem(capture).into_iter().chain(status).collect()
}

/// The line of an event in a file of `rng read`: 11 fields with tabs between them. The
/// update is decimal and every other number hexadecimal. A field for which the kind of
/// the event has no number is `0`. `L` has the count of the lost events in the place of
/// the update.
fn line(event: &Event) -> String {
    match *event {
        Event::Lost(events) => format!("L\t{events}{}", "\t0".repeat(9)),
        Event::Game(RandomEvent::Update {
            number,
            cursor,
            thread,
        }) => {
            let unused = "\t0".repeat(6);
            format!("U\t{number}\t0\t{cursor:#010x}{unused}\t{thread:#010x}")
        }
        Event::Game(RandomEvent::Updated {
            number,
            cursor,
            thread,
        }) => {
            let unused = "\t0".repeat(5);
            format!("D\t{number}\t0\t0\t{cursor:#010x}{unused}\t{thread:#010x}")
        }
        Event::Game(RandomEvent::Write(RandomWrite {
            update,
            at,
            before,
            after,
            caller,
            slots: [first, second, third],
            actor,
            thread,
        })) => {
            let numbers = [at, before, after, caller, first, second, third, actor];
            let numbers = numbers.map(|number| format!("\t{number:#010x}"));
            format!("W\t{update}{}\t{thread:#010x}", numbers.concat())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs;
    use std::rc::Rc;

    use super::super::capture::tests::{ENTRY, Game, MOVEMENT, SOUND, THREAD, write};
    use super::*;
    use crate::link::tests::identity;
    use crate::model::tests::us;
    use crate::replay::Connection;
    use crate::settings::tests::folder;

    /// A game that a test keeps while a connection has it as its link.
    struct Shared(Rc<RefCell<Game>>);

    impl Link for Shared {
        fn request(&mut self, request: &Request) -> io::Result<Reply> {
            self.0.borrow_mut().request(request)
        }
    }

    /// A connection of the command line to a game, and the game.
    fn connection() -> (Connection, Rc<RefCell<Game>>) {
        let game = Rc::new(RefCell::new(Game::new()));
        (Connection::new(Box::new(Shared(game.clone()))), game)
    }

    /// What a command prints, as lines of text.
    fn printed(lines: cli::Result<Lines>) -> Vec<String> {
        let lines = lines.unwrap().into_iter();
        lines
            .map(|(name, value)| format!("{name}={value}"))
            .collect()
    }

    /// The error of a command.
    fn refused(lines: cli::Result<Lines>) -> String {
        lines.unwrap_err().to_string()
    }

    const STATUS: [&str; 4] = ["synced=true", "hooked=true", "updates=7", "mode=run"];
    const UPDATE: RandomEvent = RandomEvent::Update {
        number: 1,
        cursor: 0x0084_C3E5,
        thread: THREAD,
    };
    const UPDATED: RandomEvent = RandomEvent::Updated {
        number: 1,
        cursor: 0x0084_C3E6,
        thread: THREAD,
    };

    #[test]
    fn the_command_on_a_connection() {
        let (mut connection, game) = connection();
        let identity = Identity {
            exe_sha256: [0xAB; 32],
            ..identity()
        };
        let (model, status) = (us(), Request::Read { ranges: vec![] });
        let file = folder("rng").join("log.tsv");
        let path = file.to_str().unwrap();
        let asked = || game.borrow_mut().asked();
        // Before `rng on` a request is the request alone, and so is the wait for a
        // command.
        connection.request(&status).unwrap();
        let logged = connection.logged();
        logged.idle().unwrap();
        assert_eq!(refused(logged.off()), "the log is not on");
        assert_eq!(
            refused(logged.read(path)),
            "there is no log: rng on starts one"
        );
        assert_eq!((asked(), file.exists()), (vec![], false));

        let on = printed(logged.on(&model, &identity));
        let expected = [
            "places=250",
            "actor_call=0x0040891B",
            "code=0x0C070000+18310",
            "variables=0x79ACF8CC+1064",
            "ring=0x0BDF0000+2621440",
        ];
        assert_eq!(on, [&expected[..], &STATUS].concat());
        assert_eq!(asked().len(), 2);
        assert_eq!(
            refused(logged.on(&model, &identity)),
            "the log is on: rng off ends it"
        );
        assert_eq!(asked(), []);

        // From here on the events are taken out behind every request and in the wait
        // for a command.
        let take = || Request::RandomEvents;
        game.borrow_mut().events = vec![UPDATE, write(MOVEMENT, ENTRY, THREAD)];
        connection.request(&status).unwrap();
        assert_eq!(asked(), [take()]);
        game.borrow_mut().events = vec![write(SOUND, 0, THREAD)];
        game.borrow_mut().lost = 3;
        connection.logged().idle().unwrap();
        assert_eq!(asked(), [take()]);
        // A link that breaks at the take does not fail the request before it.
        game.borrow_mut().broken = true;
        assert!(connection.request(&status).is_ok() && connection.logged().idle().is_err());
        game.borrow_mut().broken = false;
        assert_eq!(asked(), [take(), take()]);

        // `rng read` takes what the game has and writes the events since `rng on`: a line
        // of 11 fields for each, and zeros for a write without a caller.
        game.borrow_mut().events = vec![UPDATED];
        let logged = connection.logged();
        let counts = ["events=4", "lost=3"];
        assert_eq!(printed(logged.read(path)), counts);
        assert_eq!(asked(), [take()]);
        let about = format!(
            "# sha256={} protocol={VERSION} cursor=0x0052adac table=0x0084c3e0 \
             code=0x0c070000+18310 variables=0x79acf8cc+1064 ring=0x0bdf0000+2621440",
            "ab".repeat(32)
        );
        let lines = [
            "U\t1\t0\t0x0084c3e5\t0\t0\t0\t0\t0\t0\t0x00000124",
            "W\t1\t0x00407811\t0x0084c3e5\t0x0084c3e6\t0x79a6d1ff\t0x0049e158\t0x00000000\t\
             0x0049e150\t0x0052dc40\t0x00000124",
            "L\t3\t0\t0\t0\t0\t0\t0\t0\t0\t0",
            "W\t1\t0x0049e7cc\t0x0084c3e5\t0x0084c3e6\t0x00000000\t0x0049e158\t0x00000000\t\
             0x0049e150\t0x0052dc40\t0x00000124",
            "D\t1\t0\t0\t0x0084c3e6\t0\t0\t0\t0\t0\t0x00000124",
        ];
        let fields = |line: &str| line.split('\t').count();
        assert!(fields(FIELDS) == 11 && lines.iter().all(|line| fields(line) == 11));
        let written = |lines: &[&str]| [&[&about, FIELDS], lines].concat().join("\n") + "\n";
        assert_eq!(fs::read_to_string(&file).unwrap(), written(&lines));

        // `rng off` ends the log with one last take. Its events stay for `rng read`,
        // and no request takes anything more.
        game.borrow_mut().events = vec![write(MOVEMENT, ENTRY, THREAD)];
        let off = printed(logged.off());
        let counts = ["events=5", "lost=3"];
        assert_eq!(off, [&counts[..], &STATUS].concat());
        assert_eq!(asked(), [Request::RandomLog(None), take()]);
        assert_eq!(refused(logged.off()), "the log is not on");
        assert_eq!(printed(logged.read(path)), counts);
        let all = [&lines[..], &lines[1..2]].concat();
        assert_eq!(fs::read_to_string(&file).unwrap(), written(&all));
        connection.request(&status).unwrap();
        connection.logged().idle().unwrap();
        assert_eq!(asked(), []);

        // The next `rng on` starts a log without the events of the one before.
        let logged = connection.logged();
        assert_eq!(printed(logged.on(&model, &identity))[0], "places=250");
        let counts = ["events=0", "lost=0"];
        assert_eq!(printed(logged.read(path)), counts);
        assert_eq!(fs::read_to_string(&file).unwrap(), written(&[]));
        fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_log_that_the_game_refuses() {
        let (mut connection, game) = connection();
        let (model, identity, status) = (us(), identity(), Request::Read { ranges: vec![] });
        let file = folder("rng-refused").join("log.tsv");
        let path = file.to_str().unwrap();
        let asked = || game.borrow_mut().asked().len();
        // The command fails with the game's reason and leaves no log to read or to end.
        let reason = "the hook is not installed";
        game.borrow_mut().refuses[0] = Some(reason);
        let logged = connection.logged();
        assert_eq!(refused(logged.on(&model, &identity)), reason);
        assert_eq!(refused(logged.off()), "the log is not on");
        assert_eq!(
            refused(logged.read(path)),
            "there is no log: rng on starts one"
        );
        assert_eq!((asked(), file.exists()), (2, false));
        connection.request(&status).unwrap();
        assert_eq!(asked(), 0);
        // The next one asks again.
        game.borrow_mut().refuses[0] = None;
        let logged = connection.logged();
        let on = printed(logged.on(&model, &identity));
        assert_eq!(on[..2], ["places=250", "actor_call=0x0040891B"]);
        assert_eq!(on[5..], STATUS);
        assert_eq!(asked(), 2);
        // A game that cannot end the log: the command takes what the game had and says
        // why, without a status of the game. The next `rng on` has the game try again.
        game.borrow_mut().events = vec![UPDATE];
        game.borrow_mut().refuses[1] = Some("cannot write the code at 0x00407811");
        let kept = "the game's code keeps the jumps of a log: cannot write the code at 0x00407811";
        let counts = ["events=1", "lost=0"];
        let problem = format!("problem={kept}");
        assert_eq!(printed(logged.off()), [&counts[..], &[&problem]].concat());
        assert_eq!(refused(logged.off()), "the log is not on");
        assert_eq!(refused(logged.on(&model, &identity)), kept);
        assert_eq!(asked(), 3);
        // A refused `rng on` behind a log leaves the events of that log for `rng read`.
        assert_eq!(printed(logged.read(path)), counts);
        game.borrow_mut().refuses[1] = None;
        assert_eq!(printed(logged.on(&model, &identity))[0], "places=250");
        // A write of another thread, taken in the wait for a command: the game has ended
        // the log. `rng read` has the events before that write and says why, and the
        // connection has no log from there on.
        let read = |thread| write(SOUND, 0x0040_6276, thread);
        game.borrow_mut().events = vec![read(THREAD), read(0x0200)];
        logged.idle().unwrap();
        let ended = "the log has ended: the threads 0x124 and 0x200 both wrote";
        let lines = printed(logged.read(path));
        assert_eq!(lines[..2], ["events=1", "lost=0"]);
        assert!(lines[2].starts_with(&format!("problem={ended}")) && lines.len() == 3);
        assert_eq!(refused(logged.off()), "the log is not on");
        assert!(refused(logged.on(&model, &identity)).starts_with(ended));
        fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }
}
