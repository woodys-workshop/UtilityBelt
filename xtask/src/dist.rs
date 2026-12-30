//! `dist`: builds the agent and the apps for Windows and the host, checks the embedded
//! agent, and packages the Windows binaries in `dist/UtilityBelt.zip`.

use std::error::Error;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, io};

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const AGENT: &str = "UtilityBelt.asi";
const WINDOWS_APP: &str = "utilitybelt.exe";
const NATIVE_APP: &str = "utilitybelt";
/// The app in `dist/` by its name there, each with its target: none for the host.
const APPS: [(&str, Option<&str>); 2] = [
    (WINDOWS_APP, Some("x86_64-pc-windows-msvc")),
    (NATIVE_APP, None),
];

pub fn run() -> Result<(), Box<dyn Error>> {
    let dist = crate::root().join("dist");
    fs::create_dir_all(&dist)?;
    // One stamp for the three: the About panel holds that of the agent against that of the app.
    let stamp = stamp();
    let stamp = stamp.as_deref();
    let agent = dist.join(AGENT);
    let built = build(
        "belt-agent",
        Some("i686-pc-windows-msvc"),
        "belt_agent.dll",
        stamp,
        None,
    )?;
    put(&built, &agent)?;
    for (name, target) in APPS {
        let built = build("belt-app", target, name, stamp, Some(&agent))?;
        put(&built, &dist.join(name))?;
    }
    // An app installs the agent that it holds: it has to be the file beside it.
    let agent = fs::read(agent)?;
    let windows = fs::read(dist.join(WINDOWS_APP))?;
    let native_path = dist.join(NATIVE_APP);
    let native = fs::read(&native_path)?;
    for (name, app) in [(WINDOWS_APP, &windows), (NATIVE_APP, &native)] {
        if agent.is_empty() || !app.windows(agent.len()).any(|bytes| bytes == agent) {
            return Err(format!("dist/{name} does not hold the bytes of dist/{AGENT}").into());
        }
    }
    #[cfg(target_os = "linux")]
    {
        let release_name = format!("{NATIVE_APP}-linux-{}", std::env::consts::ARCH);
        put(&native_path, &dist.join(release_name))?;
    }
    package(&dist, &windows, &agent)
}

fn package(dist: &Path, windows: &[u8], agent: &[u8]) -> Result<(), Box<dyn Error>> {
    let path = dist.join("UtilityBelt.zip");
    let new = path.with_added_extension(format!("{}.new", std::process::id()));
    let file = fs::File::create(&new)?;
    let write = || -> Result<(), Box<dyn Error>> {
        let mut archive = ZipWriter::new(file);
        for (member, bytes) in [(WINDOWS_APP, windows), ("scripts/UtilityBelt.asi", agent)] {
            archive.start_file(member, SimpleFileOptions::default())?;
            archive.write_all(bytes)?;
        }
        archive.finish()?;
        Ok(fs::rename(&new, path)?)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&new);
    })
}

/// Builds one package and returns the path of its output. Cargo cannot set a target per
/// package, so each package gets its own run. The build has the stamp in the variable that
/// `BUILD` of the protocol reads, and an app has the path of the agent's file in the
/// variable that its feature `agent` reads.
fn build(
    package: &str,
    target: Option<&str>,
    output: &str,
    stamp: Option<&str>,
    agent: Option<&Path>,
) -> Result<PathBuf, Box<dyn Error>> {
    let root = crate::root();
    let mut cargo = Command::new(env!("CARGO"));
    cargo.current_dir(root);
    cargo.args(["build", "--release", "--package", package]);
    cargo.args(target.into_iter().flat_map(|target| ["--target", target]));
    cargo.envs(stamp.map(|stamp| ("UTILITYBELT_BUILD", stamp)));
    // The sources of the dependencies lie in Cargo's home, usually inside the builder's home
    // directory. The binaries name them under /cargo instead, both in Rust and in C.
    if let Some(home) = cargo_home() {
        let flags = format!("target.'cfg(all())'.rustflags=['--remap-path-prefix={home}=/cargo']");
        cargo.args(["--config", &flags]);
        cargo.env("TARGET_CFLAGS", format!("-fmacro-prefix-map={home}=/cargo"));
    }
    if let Some(agent) = agent {
        cargo.args(["--features", "agent"]);
        cargo.env("UTILITYBELT_AGENT", agent);
    }
    if !cargo.status()?.success() {
        return Err(format!("building {package} failed").into());
    }
    let folder = root.join("target").join(target.unwrap_or_default());
    Ok(folder.join("release").join(output))
}

/// Cargo's home: rustup sets the variable, and the default is `.cargo` in the home directory.
fn cargo_home() -> Option<String> {
    let home = env::var_os("CARGO_HOME").map(PathBuf::from);
    let home = home.or_else(|| Some(env::home_dir()?.join(".cargo")))?;
    Some(home.to_str()?.to_owned())
}

/// Replaces a distribution file only if its bytes differ, so copying an unchanged agent
/// does not trigger an app rebuild. A running app can keep using the file it started from.
fn put(built: &Path, file: &Path) -> io::Result<()> {
    if fs::read(file).ok() == Some(fs::read(built)?) {
        return Ok(());
    }
    let new = file.with_added_extension("new");
    fs::copy(built, &new)?;
    fs::rename(new, file)
}

/// What the binaries say of their build: the version of the workspace, the commit with its
/// date, and whether the working directory has changes that the commit lacks. The date is
/// the commit's, so that a second build of a commit is the same. Nothing where Git does not
/// answer, as outside a repository.
fn stamp() -> Option<String> {
    let git = |args: &[&str]| {
        let mut git = Command::new("git");
        let output = git.current_dir(crate::root()).args(args).output();
        let output = output.ok().filter(|output| output.status.success())?;
        Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    };
    let commit = git(&["log", "-1", "--abbrev=7", "--format=%h, %cs"])?;
    let changes = match git(&["status", "--porcelain"])?.as_str() {
        "" => "",
        _ => ", with changes",
    };
    Some(format!("{} ({commit}{changes})", env!("CARGO_PKG_VERSION")))
}
