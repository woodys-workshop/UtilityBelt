//! `utilitybelt`, the app. With a command it runs in command-line mode. Without one it opens
//! its window.

mod about;
mod actions;
mod actors;
mod cheats;
mod cli;
mod collision_view;
mod common;
mod dot;
mod editing;
mod editor;
mod frames;
mod games;
mod hex;
mod hotkeys;
mod inspector;
mod install;
mod link;
mod macros;
mod map;
mod memory;
mod model;
mod recording;
mod releases;
mod render;
mod replay;
mod rng;
mod scene;
mod settings;
mod shadow_boxes;
mod shell;
mod states;
mod tables;
mod values;
mod void;
mod world;

use std::env;
use std::error::Error;
use std::io::{self, Write};
use std::process::ExitCode;

use belt_protocol::{DEFAULT_PORT, PORT_VARIABLE};

use crate::link::Source;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // `eprintln!` panics when standard error is a pipe whose reader has gone.
            let _ = writeln!(io::stderr(), "utilitybelt: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    if args == ["--version"] {
        writeln!(io::stdout(), "utilitybelt {}", env!("CARGO_PKG_VERSION"))?;
        return Ok(());
    }
    let (source, command) = match args {
        [option, file, command @ ..] if option == "--dump" => (Source::Dump(file.into()), command),
        [option, port, command @ ..] if option == "--port" => {
            (Source::Agent(parse_port(port)?), command)
        }
        command => match env::var(PORT_VARIABLE) {
            Ok(port) => (Source::Agent(parse_port(&port)?), command),
            Err(_) => (Source::Agent(DEFAULT_PORT), command),
        },
    };
    match command {
        [] => Ok(shell::run(source)?),
        [lines] if lines == "-" => cli::run_lines(&source),
        [command, args @ ..] => cli::run(&source, command, args),
    }
}

fn parse_port(text: &str) -> Result<u16, String> {
    text.parse().map_err(|_| format!("bad port: {text}"))
}
