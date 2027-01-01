//! Command-line mode: sends commands to the game and prints the replies.
//!
//! Output is written with `writeln!`: `println!` panics when the output is a pipe whose
//! reader has gone, as with `head`.

use std::cell::OnceCell;
use std::error::Error;
use std::fs;
use std::io::{self, Write};
use std::ops::RangeInclusive;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use belt_data::TypeRef;
use belt_protocol::{Identity, Mode, Reply, Request, Status};

use crate::common;
use crate::frames::FrameControl;
use crate::link::{self, Link, Source, failure};
use crate::memory::Memory;
use crate::model::{Model, Value, change, is_number, number};
use crate::replay::{self, Connection};
use crate::rng;
use crate::scene;
use crate::states::SaveStates;
use crate::world::{Level, World, creature_name};

pub type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// A command: its name, its arguments as the list of commands shows them, how many
/// arguments it takes, and the function that runs it.
type Command = (&'static str, &'static str, RangeInclusive<usize>, Run);
/// Runs a command for the connected game, with as many arguments as its line allows.
type Run = fn(&mut Game<'_>, &[String]) -> Result<()>;

/// For a command that takes any number of arguments.
const ANY: usize = usize::MAX;
/// The arguments of `write` and `freeze`.
const PAIRS: &str = "ADDRESS HEXBYTES [ADDRESS HEXBYTES]...";
/// The arguments of `tape`, of `fast-forward` and of `patch`.
const TAPE: &str = "record [PLACE]... | play FILE PLACE... | read FILE";
const FAST: &str = "N|off [ADDRESS HEXBYTES]...";
const PATCH: &str = "off | ADDRESS HEXBYTES [ADDRESS HEXBYTES]...";
/// The arguments of `install`.
const INSTALL: &str = "agent FOLDER | fix FOLDER [reset] | app FOLDER";
/// How long the command stream waits for its next line before the connection takes the
/// events of a log of the random reads out of the game.
const IDLE: Duration = Duration::from_millis(50);

/// The commands, in the order of the list of commands. A command is one line here, and its
/// function can be in another module.
const COMMANDS: &[Command] = &[
    ("identity", "", 0..=0, identity),
    ("resolve", "NAME", 1..=1, resolve),
    ("read", "ADDRESS [LENGTH | TYPE]", 1..=2, read),
    ("write", PAIRS, 2..=ANY, write),
    ("freeze", PAIRS, 2..=ANY, freeze),
    ("unfreeze", "ADDRESS", 1..=1, unfreeze),
    ("values", "[GROUP]", 0..=ANY, values),
    ("world", "", 0..=0, world),
    ("scene", "", 0..=0, scene::command),
    ("set", "NAME VALUE...", 2..=ANY, set),
    ("cheat", "[NAME [WORD...]]", 0..=ANY, crate::cheats::command),
    ("macro", "[NAME on|off]", 0..=2, crate::macros::command),
    ("hook", "ADDRESS", 1..=1, hook),
    ("mode", "run|hold", 1..=1, mode),
    ("step", "COUNT", 1..=1, step),
    ("save", "[SLOT]", 0..=1, save),
    ("restore", "[SLOT]", 0..=1, restore),
    ("drop", "SLOT", 1..=1, drop_slot),
    ("tape", TAPE, 1..=ANY, tape),
    ("fast-forward", FAST, 1..=ANY, fast_forward),
    ("patch", PATCH, 1..=ANY, patch),
    ("record", "start | save FILE [SLOT]", 1..=3, replay::record),
    ("replay", "FILE [N]", 1..=2, replay::replay),
    ("rng", "on | off | read FILE", 1..=2, rng::command),
    ("status", "", 0..=0, status),
    ("keys", "KEY...", 1..=ANY, keys),
    ("dot", "", 0..=0, dot),
    ("dump", "FILE", 1..=1, scene::dump),
];

/// A command that needs no game: its name, its arguments as the list of commands shows
/// them, how many arguments it takes, and the function that runs it.
type Local = (&'static str, &'static str, RangeInclusive<usize>, RunLocal);
type RunLocal = fn(&Source, &[String]) -> Result<()>;

/// The commands that need no game. The app looks at them before it connects.
const LOCAL: &[Local] = &[
    ("game", "[FOLDER]", 0..=1, crate::install::game_command),
    ("install", INSTALL, 2..=3, crate::install::install_command),
];

/// The connected game of a command.
pub struct Game<'a> {
    /// The link, through which the recording tool follows what the commands send.
    pub link: &'a mut Connection,
    /// What the game answered when the app connected.
    pub identity: &'a Identity,
    /// The tables of the game's build, once a command has needed them.
    tables: &'a OnceCell<std::result::Result<Model, String>>,
    /// The length of a record of the recorder that `tape record` started on this connection.
    record: usize,
}

impl<'a> Game<'a> {
    /// The tables of the game's build. Only names need them, so numbers work with every
    /// executable.
    pub fn model(&self) -> Result<&'a Model> {
        let tables = self.tables.get_or_init(|| Model::load(self.identity));
        Ok(tables.as_ref().map_err(String::as_str)?)
    }

    /// The address that a number or a name stands for.
    fn address(&self, text: &str) -> Result<u32> {
        if is_number(text) {
            return Ok(number(text)?);
        }
        Ok(self.model()?.address(text)?)
    }
}

/// Runs one command.
pub fn run(source: &Source, command: &str, args: &[String]) -> Result<()> {
    if let Some(run) = local(command, args) {
        return run(source, args);
    }
    // Found before connecting, so that a mistyped command is reported without a game.
    let command = find(command, args)?;
    let (link, identity) = source.connect()?;
    let (link, identity, tables) = (&mut Connection::new(link), &identity, &OnceCell::new());
    let mut game = Game {
        link,
        identity,
        tables,
        record: 0,
    };
    command(&mut game, args)
}

/// Runs the commands on standard input, one per line, over one connection. An empty line
/// ends the output of each command. After an error the next line is read, so that a
/// mistyped command does not close the connection, which would release the game. While
/// no line comes, the connection takes the events of a log of the random reads out of
/// the game, so that a script that sleeps between two lines loses none.
pub fn run_lines(source: &Source) -> Result<()> {
    let (link, identity) = source.connect()?;
    let (link, identity, tables) = (&mut Connection::new(link), &identity, &OnceCell::new());
    let mut game = Game {
        link,
        identity,
        tables,
        record: 0,
    };
    // The lines come from a thread of their own, so that the wait for one can end.
    let (sender, lines) = mpsc::channel();
    thread::spawn(move || {
        let mut lines = io::stdin().lines();
        while lines.next().is_some_and(|line| sender.send(line).is_ok()) {}
    });
    loop {
        let line = match lines.recv_timeout(IDLE) {
            Ok(line) => line?,
            Err(RecvTimeoutError::Timeout) => {
                // A link that broke here fails the next command.
                let _ = game.link.logged().idle();
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let words: Vec<String> = line.split_whitespace().map(String::from).collect();
        let Some((command, args)) = words.split_first() else {
            continue;
        };
        let done = find(command, args).and_then(|run| run(&mut game, args));
        if let Err(error) = done {
            writeln!(io::stderr(), "utilitybelt: {error}")?;
        }
        writeln!(io::stdout())?;
    }
    Ok(())
}

/// The function of a command with these arguments, or the list of commands as the error.
fn find(command: &str, args: &[String]) -> Result<Run> {
    let takes = |(name, _, count, _): &&Command| *name == command && count.contains(&args.len());
    match COMMANDS.iter().find(takes) {
        Some((.., run)) => Ok(*run),
        None => Err(usage().into()),
    }
}

/// The function of a command that needs no game, with these arguments.
fn local(command: &str, args: &[String]) -> Option<RunLocal> {
    let takes = |(name, _, count, _): &&Local| *name == command && count.contains(&args.len());
    LOCAL.iter().find(takes).map(|(.., run)| *run)
}

/// The list of commands: the error for a command that the app does not know, and for one
/// with the wrong number of arguments.
pub fn usage() -> String {
    let mut text = "usage: utilitybelt [--port PORT | --dump FILE] [COMMAND]\n".to_owned();
    text += "       utilitybelt --version\n\n";
    let commands = COMMANDS
        .iter()
        .map(|(name, arguments, ..)| (name, arguments));
    let local = LOCAL.iter().map(|(name, arguments, ..)| (name, arguments));
    for (name, arguments) in commands.chain(local) {
        text += format!("{name} {arguments}").trim_end();
        text += "\n";
    }
    text + "-\n\n\
        ADDRESS is a number or a NAME: a symbol, then .field and [index] steps into its type\n\
        PLACE is a NAME with a type, which gives its length\n\
        FILE holds the records of a tape as bytes or a recording as text, and SLOT is 0 to 255\n\
        FILE of rng read gets a line for each write of the game's random cursor since rng on\n\
        N is of a fast-forward: every Nth update is presented, and none for 0\n\
        VALUE is a number, or a change of named bits in a held game: +name, -name or name=number\n\
        NAME of set is also random-table-position or rng-value, which move the random cursor\n\
        KEY is a Windows virtual-key code: 0x76 for F7\n\
        WORD is on or off for a toggle, three coordinates for teleport, for level the number \
        of the level in the level select, 1 to 15, and for shadow-boxes a clearance behind on, \
        3300 units without one, all behind the clearance, for the corners that Buzz cannot \
        use too, or hide, as without a word, and buffer behind either, to let go of Jump for \
        the update after a hit, and for a toggle of the collision view other than \
        collision-level hide behind on, for volumes in the place of the models and sprites, \
        which are then not in the picture\n\
        FOLDER is that of a game, with its toy2.exe. game and install need no \
        connection: game prints what the folder has for the agent and of ToyStory2Fix, for the \
        running game of the port without FOLDER, install agent puts the UtilityBelt.asi of \
        this app into it, and install fix the newest release of cheeseandcereal/ToyStory2Fix, \
        with the options that are changed in the INI there where the ToyStory2Fix there is a \
        release that the app knows, and with those of the release otherwise and behind reset, \
        and install app the newest release of UtilityBelt, whose app takes the place of this \
        one and whose UtilityBelt.asi goes into FOLDER\n\
        - runs the commands on standard input, one per line, over one connection"
}

fn identity(game: &mut Game<'_>, _: &[String]) -> Result<()> {
    let mut out = io::stdout();
    for (name, value) in identity_lines(game.identity) {
        writeln!(out, "{name}={value}")?;
    }
    Ok(())
}

fn resolve(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    let model = game.model()?;
    let (address, ty) = model.place(&args[0])?;
    let mut out = io::stdout();
    writeln!(out, "address={address:#010X}")?;
    if let Some(ty) = ty {
        writeln!(out, "size={}", model.size(&ty))?;
    }
    Ok(())
}

/// Prints bytes for an address and a length. Otherwise it prints the values at a name, or
/// at an address seen as a type.
fn read(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    let (text, second) = (&args[0], args.get(1));
    let mut out = io::stdout();
    if let Some(length) = second.filter(|length| is_number(length)) {
        let (address, length) = (game.address(text)?, number(length)?);
        let (_, bytes) = link::read(game.link, address, length)??;
        writeln!(out, "{}", hex(&bytes))?;
        return Ok(());
    }
    let model = game.model()?;
    let (address, ty) = model.typed(text, second.map(String::as_str))?;
    let (_, bytes) = link::read(game.link, address, model.size(&ty))??;
    for (path, range, ty) in model.scalars(&ty) {
        writeln!(out, "{text}{path}={}", model.value(ty, &bytes[range]))?;
    }
    Ok(())
}

fn write(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    store(game, args, false)
}

fn freeze(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    store(game, args, true)
}

/// Writes each address with its bytes, as one request.
fn store(game: &mut Game<'_>, args: &[String], freeze: bool) -> Result<()> {
    let ranges = pairs(game, args)?;
    send(game.link, &Request::Write { ranges, freeze })
}

/// The addresses with their bytes that the arguments name.
fn pairs(game: &Game<'_>, args: &[String]) -> Result<Vec<(u32, Vec<u8>)>> {
    let mut ranges = Vec::new();
    for place in args.chunks(2) {
        // The last address can lack its bytes.
        let [text, bytes] = place else {
            return Err(usage().into());
        };
        ranges.push((game.address(text)?, hex_bytes(bytes)?));
    }
    Ok(ranges)
}

fn unfreeze(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    let address = game.address(&args[0])?;
    send(game.link, &Request::Unfreeze { address })
}

/// Prints the values of the group that the words name, or of every group without a word.
fn values(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    let (model, group) = (game.model()?, args.join(" "));
    let groups = model.groups.iter();
    let groups = groups.filter(|(name, _)| group.is_empty() || *name == group);
    let values: Vec<_> = groups.flat_map(|(_, values)| values).collect();
    if values.is_empty() {
        return Err(format!("no group {group}").into());
    }
    print_values(game.link, model, &values)
}

/// Prints values of the groups: a line for each number of a value, under the label of the
/// value.
fn print_values(link: &mut dyn Link, model: &Model, values: &[&Value]) -> Result<()> {
    // One read, so that every value is of the same moment.
    let places = values.iter().filter_map(|value| value.at.as_ref().ok());
    let ranges = places.map(|(address, ty)| (*address, model.size(ty)));
    let ranges = ranges.collect();
    let mut data = match link.request(&Request::Read { ranges })? {
        Reply::Data { ranges, .. } => ranges.into_iter(),
        reply => return Err(failure(reply)),
    };
    let mut out = io::stdout();
    for value in values {
        let label = format!("{}{}", value.known.label, value.about().mark());
        let place = &value.known.place;
        let ty = match &value.at {
            Ok((_, ty)) => ty,
            Err(missing) => {
                writeln!(out, "{label}\t{missing}")?;
                continue;
            }
        };
        let bytes = data.next().flatten();
        let bytes = bytes.ok_or_else(|| format!("cannot read {place}"))?;
        // An array is one line: `read` prints its elements.
        let lines = match ty {
            TypeRef::Array { .. } => vec![(String::new(), 0..bytes.len(), ty)],
            _ => model.scalars(ty),
        };
        for (path, range, ty) in lines {
            let text = model.value(ty, &bytes[range]);
            writeln!(out, "{label}\t{place}{path}={text}")?;
        }
    }
    Ok(())
}

/// Prints the level: a line with the level file, a line for Buzz, a line for the game's
/// camera, and a line for each actor in use and for each pickup. The parts of a line have
/// tabs between them.
fn world(game: &mut Game<'_>, _: &[String]) -> Result<()> {
    let model = game.model()?;
    let level = level(game.link, model)?;
    let place = |[x, y, z]: [i32; 3]| format!("x={x}\ty={y}\tz={z}");
    let mut out = io::stdout();
    writeln!(out, "level_file={}", level.file)?;
    let (buzz, at) = (level.buzz, place(level.buzz.position));
    let (yaw, health, action) = (buzz.yaw, buzz.health, buzz.action);
    write!(out, "buzz\t{at}\tyaw={yaw}\thealth={health}")?;
    writeln!(out, "\taction={action:#010X}")?;
    let (camera, at) = (level.camera, place(level.camera.position));
    let (pitch, yaw, roll) = (camera.pitch, camera.yaw, camera.roll);
    let (across, upward) = (camera.across, camera.upward);
    write!(out, "camera\t{at}\tpitch={pitch}\tyaw={yaw}\troll={roll}")?;
    write!(out, "\tacross={across}\tupward={upward}")?;
    // The four edges of the view, each as three numbers.
    let edge = |[x, y, z]: [f32; 3]| format!("{x:.5},{y:.5},{z:.5}");
    let edges = camera.edges().map(edge).join(";");
    let within = level.pickups_within;
    writeln!(out, "\tedges={edges}\tpickups_within={within}")?;
    for actor in &level.actors {
        let (slot, creature) = (actor.slot, creature_name(model, actor.creature));
        let (at, yaw, phase) = (place(actor.position), actor.yaw, actor.phase);
        let (flags, area) = (actor.flags, actor.area);
        write!(
            out,
            "actor\tslot={slot}\tcreature={creature}\t{at}\tyaw={yaw}"
        )?;
        write!(out, "\tphase={phase}\tflags={flags:#06X}\tarea={area}")?;
        if let Some(within) = actor.visible_within {
            write!(out, "\tvisible_within={within}")?;
        }
        let words = [
            ("enemy", actor.enemy),
            ("boss", actor.boss),
            ("active", actor.active),
        ];
        for (word, _) in words.iter().filter(|(_, holds)| *holds) {
            write!(out, "\t{word}")?;
        }
        writeln!(out)?;
    }
    for pickup in &level.pickups {
        let (index, kind) = (pickup.index, pickup.kind.name());
        let at = pickup.position.map_or("gone".to_owned(), place);
        let (radius, link, flags) = (pickup.radius, pickup.link, pickup.flags);
        write!(out, "pickup\tindex={index}\tkind={kind}\t{at}")?;
        write!(out, "\tradius={radius}\tlink={link}\tflags={flags:#04X}")?;
        writeln!(out, "{}", if level.drawn(pickup) { "\tdrawn" } else { "" })?;
    }
    Ok(())
}

/// Reads the level without a window: with one read, and as many more as the kinds of the
/// pickups take.
pub fn level(link: &mut dyn Link, model: &Model) -> Result<Level> {
    let mut world = World::new(model)?;
    Memory::default().until(link, |memory| world.read(memory))
}

/// Writes a place from typed values or, for a flag value, from named changes.
fn set(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    let model = game.model()?;
    let range = set_range(game.link, model, &args[0], &args[1..])?;
    let (ranges, freeze) = (vec![range], false);
    send(game.link, &Request::Write { ranges, freeze })
}

/// What `set` writes: the address of a place, and the bytes of a value for each of its
/// numbers, or of a flag value after named changes. Refuses a place with a hazard before
/// any request. For the two readouts of the random cursor it writes the cursor.
fn set_range(
    link: &mut dyn Link,
    model: &Model,
    name: &str,
    words: &[String],
) -> Result<(u32, Vec<u8>)> {
    // A readout has no place: it is named as the values files name it.
    if let Ok(readout) = serde_json::from_value(name.into()) {
        return common::set(link, model, readout, words);
    }
    if let Some(hazard) = model.hazard(name) {
        let advice = "The write command takes every place";
        return Err(format!("{name} is dangerous to write: {hazard}. {advice}").into());
    }
    let (address, ty) = model.typed(name, None)?;
    // For a flag value, a word that is no number is a named change.
    if let Some(set) = model.flags(&ty)
        && words.iter().any(|word| model.encode(&ty, word).is_err())
    {
        let (status, mut bytes) = link::read(link, address, model.size(&ty))??;
        for word in words {
            bytes = change(set, &bytes, word)?;
        }
        // The write of the whole value is exact only while nothing else can write it.
        if !held(status) {
            return Err("a named change needs a synchronized hold on this connection".into());
        }
        return Ok((address, bytes));
    }
    let scalars = model.scalars(&ty);
    let count = scalars.len();
    if count != words.len() {
        return Err(format!("{name} needs a value for each of its numbers: {count}").into());
    }
    let mut bytes = Vec::new();
    for ((_, range, ty), word) in scalars.into_iter().zip(words) {
        // One write holds the numbers only if each starts where the one before it ends.
        if range.start != bytes.len() {
            return Err(format!("{name} has padding or a union: set its parts one by one").into());
        }
        bytes.extend(model.encode(ty, word)?);
    }
    Ok((address, bytes))
}

fn hook(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    let main_loop = game.address(&args[0])?;
    send(game.link, &Request::SetHook { main_loop })
}

fn mode(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    let mode = match args[0].as_str() {
        "run" => Mode::Run,
        "hold" => Mode::Hold,
        _ => return Err(usage().into()),
    };
    send(game.link, &Request::SetMode(mode))
}

fn step(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    let count = number(&args[0])?;
    send(game.link, &Request::SetMode(Mode::Step(count)))
}

fn save(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    let slot = slot(args)?;
    let states = SaveStates::new(game.model()?, game.identity.image_base)?;
    let read = |address, length| match link::read(game.link, address, length) {
        Ok(read) => read.map(|(_, bytes)| bytes),
        Err(broken) => Err(broken.to_string()),
    };
    let request = states.save(slot, read)?;
    send(game.link, &request)
}

fn restore(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    let slot = slot(args)?;
    send(game.link, &Request::Restore { slot })
}

fn drop_slot(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    let slot = slot(args)?;
    send(game.link, &Request::Drop { slot })
}

/// The slot that the first argument names, or slot 1 without one.
pub fn slot(args: &[String]) -> Result<u8> {
    let Some(text) = args.first() else {
        return Ok(1);
    };
    Ok(u8::try_from(number(text)?).map_err(|_| format!("bad slot: {text}"))?)
}

/// The requests of the agent's tape as they are. A record is the bytes of the places, one
/// after the other.
fn tape(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    match (args[0].as_str(), &args[1..]) {
        ("record", places) => {
            let ranges = ranges(game, places)?;
            game.record = ranges.iter().map(|range| range.1 as usize).sum();
            send(game.link, &Request::Record { ranges })
        }
        ("play", [file, places @ ..]) if !places.is_empty() => {
            let records = fs::read(file).map_err(|error| format!("cannot read {file}: {error}"))?;
            let ranges = ranges(game, places)?;
            let request = Request::Play { ranges, records };
            send(game.link, &request)
        }
        ("read", [file]) => {
            let (first, playing, records) = match game.link.request(&Request::Tape)? {
                Reply::Tape {
                    first,
                    playing,
                    records,
                    ..
                } => (first, playing, records),
                reply => return Err(failure(reply)),
            };
            fs::write(file, &records).map_err(|error| format!("cannot write {file}: {error}"))?;
            let playing = playing.map_or("none".to_owned(), |record| record.to_string());
            let count = records.len() / game.record.max(1);
            let mut out = io::stdout();
            writeln!(out, "first={first}\nplaying={playing}\nrecords={count}")?;
            Ok(())
        }
        _ => Err(usage().into()),
    }
}

/// The address and the length of each place that the arguments name.
fn ranges(game: &Game<'_>, places: &[String]) -> Result<Vec<(u32, u32)>> {
    let model = game.model()?;
    let ranges = places.iter().map(|place| model.range(place));
    Ok(ranges.collect::<std::result::Result<_, _>>()?)
}

/// The request of the agent's fast-forward as it is: every Nth update is presented, none
/// for 0, and each address holds its bytes during the others. Without an address it is the
/// fast-forward of the frame control. `off` ends it.
fn fast_forward(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    let (places, every) = match (args[0].as_str(), &args[1..]) {
        ("off", []) => (Vec::new(), 0),
        // The two places of the frame control, once a read has brought the code there.
        (every, []) => {
            let (frames, mut memory) = (FrameControl::new(game.model()?)?, Memory::default());
            let every = Some(number(every)?);
            let _ = frames.fast_forward(&memory, every);
            memory.read(game.link)?;
            return send(game.link, &frames.fast_forward(&memory, every)?);
        }
        (every, places) => (pairs(game, places)?, number(every)?),
    };
    send(game.link, &Request::FastForward { places, every })
}

/// The request of the agent's patch: each address holds its bytes while an update runs,
/// in every update. `off` ends it.
fn patch(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    let places = match args {
        [off] if off == "off" => Vec::new(),
        places => pairs(game, places)?,
    };
    send(game.link, &Request::Patch { places })
}

fn status(game: &mut Game<'_>, _: &[String]) -> Result<()> {
    send(game.link, &Request::Read { ranges: vec![] })
}

/// Prints whether each key is down, and whether it was pressed since the command before on
/// this connection, with the virtual-key codes as typed.
fn keys(game: &mut Game<'_>, args: &[String]) -> Result<()> {
    let mut keys = Vec::new();
    for text in args {
        let key = u8::try_from(number(text)?).map_err(|_| format!("bad key: {text}"))?;
        keys.push(key);
    }
    let mut out = io::stdout();
    let range = None;
    match game.link.request(&Request::Keys { keys, range })? {
        Reply::Keys {
            focused,
            down,
            pressed,
            ..
        } => {
            for ((text, down), pressed) in args.iter().zip(down).zip(pressed) {
                let state = if down { "down" } else { "up" };
                writeln!(
                    out,
                    "{text}={state}{}",
                    if pressed { " pressed" } else { "" }
                )?;
            }
            writeln!(out, "focused={focused}")?;
        }
        reply => return Err(failure(reply)),
    }
    Ok(())
}

/// Shows the dot in the game for as long as the connection lasts.
fn dot(game: &mut Game<'_>, _: &[String]) -> Result<()> {
    let request = crate::dot::request(game.model()?)?;
    send(game.link, &request)
}

/// Sends a request whose reply holds only a status, and prints the status.
pub fn send(link: &mut dyn Link, request: &Request) -> Result<()> {
    let status = match link.request(request)? {
        Reply::Data { status, .. } | Reply::Done(status) => status,
        reply => return Err(failure(reply)),
    };
    let mut out = io::stdout();
    for (name, value) in status_lines(&status) {
        writeln!(out, "{name}={value}")?;
    }
    Ok(())
}

/// Whether the game waits in a hold, where only requests change its memory.
pub fn held(status: Status) -> bool {
    status.synced && status.mode == Mode::Hold
}

/// The names and values of a status, as the commands that print it do.
pub fn status_lines(status: &Status) -> [(&'static str, String); 4] {
    let mode = match status.mode {
        Mode::Run => "run".into(),
        Mode::Hold => "hold".into(),
        Mode::Step(left) => format!("step {left}"),
    };
    [
        ("synced", status.synced.to_string()),
        ("hooked", status.hooked.to_string()),
        ("updates", status.updates.to_string()),
        ("mode", mode),
    ]
}

/// The names and values of an identity, as the `identity` command prints them.
pub fn identity_lines(identity: &Identity) -> [(&'static str, String); 6] {
    [
        ("version", identity.version.to_string()),
        ("pid", identity.pid.to_string()),
        ("exe_path", identity.exe_path.clone()),
        ("exe_sha256", belt_data::hex(&identity.exe_sha256)),
        ("image_base", format!("{:#010X}", identity.image_base)),
        ("image_size", format!("{:#010X}", identity.image_size)),
    ]
}

/// Bytes in hexadecimal, as `read` prints them: `4D 5A`.
pub fn hex(bytes: &[u8]) -> String {
    let pairs: Vec<String> = bytes.iter().map(|byte| format!("{byte:02X}")).collect();
    pairs.join(" ")
}

fn hex_bytes(text: &str) -> Result<Vec<u8>> {
    let byte = |pair: &[u8]| {
        let high = (pair[0] as char).to_digit(16)?;
        let low = (*pair.get(1)? as char).to_digit(16)?;
        Some((high << 4 | low) as u8)
    };
    let bytes: Option<Vec<u8>> = text.as_bytes().chunks(2).map(byte).collect();
    bytes.ok_or_else(|| format!("bad hex bytes: {text}").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_of_the_table() {
        let found = |line: &str| {
            let words = Vec::from_iter(line.split(' ').map(String::from));
            find(&words[0], &words[1..]).is_ok()
        };
        for line in [
            "identity",
            "read 0x00400000",
            "read 0x00400000 16",
            "write 4 00 8 00",
            "values Level and game state",
            "world",
            "macro",
            "macro rapid-fire on",
            "keys 0x76 0x77",
            "save",
            "restore 11",
            "tape read records.bin",
            "fast-forward off",
            "patch off",
            "patch 4 00 8 00",
            "record start",
            "record save visit.toy2rec 3",
            "replay visit.toy2rec",
            "rng on",
            "rng read log.tsv",
        ] {
            assert!(found(line), "{line}");
        }
        for line in [
            "identity now",
            "read",
            "read 4 8 12",
            "write 4",
            "keys",
            "macro rapid-fire on now",
            "save 1 2",
            "drop",
            "tape",
            "patch",
            "record",
            "replay visit.toy2rec 4 8",
            "rng",
            "rng read log.tsv now",
            "nope",
        ] {
            assert!(!found(line), "{line}");
        }
        // The commands that need no game.
        let found = |line: &str| {
            let words = Vec::from_iter(line.split(' ').map(String::from));
            local(&words[0], &words[1..]).is_some()
        };
        for line in [
            "game",
            "game /games/toy2",
            "install agent /games/toy2",
            "install fix /games/toy2 reset",
            "install app /games/toy2",
        ] {
            assert!(found(line), "{line}");
        }
        for line in ["game a b", "install", "install agent", "identity"] {
            assert!(!found(line), "{line}");
        }
        // The list of commands has every command once.
        let usage = usage();
        let names = COMMANDS.iter().map(|(name, ..)| name);
        for name in names.chain(LOCAL.iter().map(|(name, ..)| name)) {
            let lines = usage
                .lines()
                .filter(|line| line.split(' ').next() == Some(name));
            assert_eq!(lines.count(), 1, "{name}");
        }
    }
}
