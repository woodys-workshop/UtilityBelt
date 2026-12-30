//! The recording tool on the command line: the commands `record` and `replay`, and the
//! connection that has the tool for them.

use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;
use std::{fs, thread};

use belt_protocol::{Identity, Reply, Request, Status};

use super::{Replay, State};
use crate::cli;
use crate::frames::FrameControl;
use crate::link::Link;
use crate::memory::Memory;
use crate::model::{Model, number};
use crate::recording::Recording;
use crate::rng::Logged;
use crate::states::SaveStates;

/// How long a command that waits for the game sleeps between two looks at it.
const LOOK: Duration = Duration::from_millis(10);

/// A connection of the command line, as its link. Once a command has started the
/// recording tool on it, each request that does more than read is a frame of the tool, as
/// the window has frames: the tool follows what the commands send.
pub struct Connection {
    link: Box<Logged>,
    tool: Option<Box<Tool>>,
    /// What the game does for this connection, by each request of a command that the game
    /// has accepted: `cheat` adds its places to the patch, and `macro` switches a macro
    /// beside those that are on. Nothing is read or sent through this memory.
    pub memory: Memory,
}

/// The recording tool without a window, with what a frame hands it.
struct Tool {
    replay: Replay,
    memory: Memory,
    states: SaveStates,
    frames: FrameControl,
}

impl Tool {
    /// A frame of the tool: the read, and the tool's exchange. A command holds no level
    /// start by itself.
    fn frame(&mut self, link: &mut dyn Link) -> io::Result<()> {
        self.memory.read(link)?;
        let (memory, states, frames) = (&self.memory, &self.states, &self.frames);
        self.replay.exchange(link, memory, states, frames, false)
    }
}

impl Connection {
    pub fn new(link: Box<dyn Link>) -> Self {
        Self {
            link: Box::new(Logged::new(link)),
            tool: None,
            memory: Memory::default(),
        }
    }

    /// The link as the command `rng` has it: behind every request it takes the events of
    /// a log of the random reads out of the game.
    pub fn logged(&mut self) -> &mut Logged {
        &mut self.link
    }

    /// The recording tool of the connection after two frames, of which the second has
    /// what the first asked the read for, and the status of the game. The first command
    /// that needs the tool starts it. It fails without the hook, and where the build lacks
    /// a name.
    fn tool(&mut self, model: &Model, identity: &Identity) -> cli::Result<(&mut Replay, Status)> {
        let tool = match self.tool.take() {
            Some(tool) => tool,
            None => {
                let states = SaveStates::new(model, identity.image_base)?;
                let frames = FrameControl::new(model)?;
                let (mut replay, memory) = Default::default();
                Replay::connect(&mut replay, model, identity);
                // A command asks for the tool: recording is on.
                replay.on = true;
                Box::new(Tool {
                    replay,
                    memory,
                    states,
                    frames,
                })
            }
        };
        let tool = self.tool.insert(tool);
        tool.frame(self.link.as_mut())?;
        tool.frame(self.link.as_mut())?;
        match (&tool.replay.disabled, tool.memory.status) {
            (Some(missing), _) => Err(missing.clone().into()),
            (None, Some(status)) if status.hooked => Ok((&mut tool.replay, status)),
            _ => Err("the hook is not installed".into()),
        }
    }
}

impl Link for Connection {
    fn request(&mut self, request: &Request) -> io::Result<Reply> {
        let reads = matches!(
            request,
            Request::Hello { .. } | Request::Read { .. } | Request::Keys { .. } | Request::Tape
        );
        let reply = match (&mut self.tool, reads) {
            // The frame's read sends the request, and the tool then sees what became of it.
            (Some(tool), false) => {
                tool.memory.send(request.clone());
                tool.frame(self.link.as_mut())?;
                match tool.memory.sent().first() {
                    Some((_, Ok(status))) => Reply::Done(*status),
                    Some((_, Err(reason))) => Reply::Error(reason.clone()),
                    None => Reply::Error("the request was not sent".into()),
                }
            }
            _ => self.link.request(request)?,
        };
        if let Reply::Done(_) = reply {
            self.memory.accepted(request);
        }
        Ok(reply)
    }
}

/// The command `record`: `start` has the tool record the visit of the level that is
/// entered next, and `save` writes the valid rows of the recording to a file, or with a
/// slot the rows that led to that save state.
pub fn record(game: &mut cli::Game<'_>, args: &[String]) -> cli::Result<()> {
    let (model, mut out) = (game.model()?, io::stdout());
    match args {
        [start] if start == "start" => {
            if cli::level(game.link, model).is_ok() {
                return Err("a level is played: record start is given before its level".into());
            }
            let (_, status) = game.link.tool(model, game.identity)?;
            for (name, value) in cli::status_lines(&status) {
                writeln!(out, "{name}={value}")?;
            }
        }
        [save, file, slot @ ..] if save == "save" && slot.len() < 2 => {
            let slot = slot.first().map(|_| cli::slot(slot)).transpose()?;
            let (replay, _) = game.link.tool(model, game.identity)?;
            // The window's recording is then that of an earlier visit.
            if let (None, false) = (slot, replay.unrecorded.is_empty()) {
                return Err(format!("this visit is not recorded: {}", replay.unrecorded).into());
            }
            let (rows, left_out) = replay.save(Path::new(file), slot)?;
            writeln!(out, "rows={rows}")?;
            if let (true, Some(reason)) = (left_out > 0, replay.valid().1) {
                writeln!(out, "left_out={left_out}\nreason={reason}")?;
            }
        }
        _ => return Err(cli::usage().into()),
    }
    Ok(())
}

/// The command `replay`: replays a recording from the next start of its level, with a
/// fast-forward that presents every Nth update, and returns when the player has played
/// the last row and holds the game.
pub fn replay(game: &mut cli::Game<'_>, args: &[String]) -> cli::Result<()> {
    let file = &args[0];
    let text = fs::read_to_string(file).map_err(|error| format!("cannot read {file}: {error}"))?;
    let recording = Recording::parse(&text)?;
    let every = args.get(1).map_or(Ok(0), |every| number(every))?;
    let rows = recording.rows.len();
    let unchecked = recording.rows.iter().filter(|row| row.checks.is_none());
    let unchecked = unchecked.count();
    let (replay, _) = game.link.tool(game.model()?, game.identity)?;
    replay.open(recording, file.clone());
    replay.every = every;
    replay.go_to(usize::MAX);
    let Connection { link, tool, .. } = &mut *game.link;
    let tool = tool.as_mut().ok_or("the tool is not started")?;
    // Until the player has played its last row, or the tool says why none is played.
    while tool.replay.notice.is_empty()
        && (tool.replay.wanted.is_some() || tool.replay.state == State::Replaying)
    {
        thread::sleep(LOOK);
        tool.frame(link.as_mut())?;
    }
    let replay = &tool.replay;
    if !replay.notice.is_empty() {
        return Err(replay.notice.clone().into());
    }
    // The wait of a replay ends at the next level start, whatever its level.
    if !replay.ended() {
        return Err("the game entered another level: the replay did not begin".into());
    }
    if let Some((row, value)) = replay.out {
        return Err(format!("out of step at update {}: {value}", row + 1).into());
    }
    let unchecked = match unchecked {
        0 => String::new(),
        unchecked => format!(", {unchecked} without check values"),
    };
    writeln!(io::stdout(), "in step: {rows} updates{unchecked}")?;
    Ok(())
}
