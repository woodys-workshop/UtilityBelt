//! Build tasks for the repository, run as `cargo xtask TASK`.

mod data;
mod dist;
mod known;
mod layouts;
mod markers;
mod port;
mod values;

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs};

use serde::Serialize;
use sha2::{Digest, Sha256};

const USAGE: &str =
    "usage: cargo xtask dist | data DECOMP SDK | port US_EXE EXE LABEL | values | known";

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let result = match args.next().as_deref() {
        Some("dist") => dist::run(),
        Some("data") => data::run(args),
        Some("port") => port::run(args),
        Some("values") => values::run(),
        Some("known") => known::run(),
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The repository's directory.
fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

/// The SHA-256 of a file, as the data files write it.
fn sha256(file: &[u8]) -> String {
    belt_data::hex(&Sha256::digest(file))
}

/// Writes a value as a data file, whole or not at all.
fn write_json(path: PathBuf, value: &impl Serialize) -> Result<(), Box<dyn Error>> {
    let new = path.with_extension("new");
    fs::write(&new, serde_json::to_string_pretty(value)? + "\n")?;
    Ok(fs::rename(new, path)?)
}
