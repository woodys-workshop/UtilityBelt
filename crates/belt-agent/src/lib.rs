//! `UtilityBelt.asi`, the agent: a DLL inside the game that answers the app's requests on
//! local TCP. It holds no game addresses, and knows the game only in its feature modules.

#![cfg(windows)]
#![allow(unsafe_code)]

mod code;
mod collision_view;
mod dot;
mod hook;
mod keys;
mod macros;
mod memory;
mod random;
mod shadow_boxes;
mod snapshot;
mod tape;

use std::env;
use std::ffi::{OsString, c_void};
use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::process;
use std::ptr::{null, null_mut};
use std::sync::LazyLock;
use std::sync::atomic::Ordering;
use std::thread;

use belt_protocol::{
    About, BUILD, DEFAULT_PORT, Identity, OTHER_VERSION, PORT_VARIABLE, Reply, Request, VERSION,
    read_message, write_message,
};
use sha2::{Digest, Sha256};
use windows_sys::Win32::Foundation::{HINSTANCE, HMODULE, TRUE};
use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows_sys::Win32::System::ProcessStatus::{
    K32EnumProcessModules, K32GetModuleInformation, MODULEINFO,
};
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentThreadId};
use windows_sys::core::BOOL;

/// `UtilityBelt.log` beside the game executable. Every run of the game starts it anew.
static LOG: LazyLock<Option<File>> = LazyLock::new(|| {
    let exe = env::current_exe().ok()?;
    File::create(exe.with_file_name("UtilityBelt.log")).ok()
});

#[unsafe(no_mangle)]
extern "system" fn DllMain(_module: HINSTANCE, reason: u32, _reserved: *mut c_void) -> BOOL {
    // The loader lock is held, so all work happens on the I/O thread.
    if reason == DLL_PROCESS_ATTACH {
        // SAFETY: the call has no preconditions.
        hook::MAIN_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
        thread::spawn(io_thread);
    }
    TRUE
}

/// Listens on 127.0.0.1 and serves one client at a time.
fn io_thread() {
    let port = env::var(PORT_VARIABLE).unwrap_or_else(|_| DEFAULT_PORT.to_string());
    let Ok(port) = port.parse::<u16>() else {
        return log(&format!("bad {PORT_VARIABLE}: {port}"));
    };
    let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
        Ok(listener) => listener,
        Err(error) => return log(&format!("cannot listen on 127.0.0.1:{port}: {error}")),
    };
    log(&format!("listening on 127.0.0.1:{port}"));
    thread::spawn(keys::watch);
    for stream in listener.incoming().flatten() {
        if let Err(error) = serve(stream) {
            log(&format!("connection closed: {error}"));
        }
        hook::release();
        keys::release();
    }
}

/// Answers one client's requests until it disconnects.
fn serve(mut stream: TcpStream) -> io::Result<()> {
    stream.set_nodelay(true)?;
    loop {
        let reply = match read_message(&mut stream) {
            // Answered on this thread: it reads a file, which the game must not wait for.
            Ok(Request::Hello { version: VERSION }) => identity()
                .unwrap_or_else(|error| Reply::Error(format!("cannot identify the game: {error}"))),
            Ok(Request::Hello { version }) => {
                let error = format!("{OTHER_VERSION} {VERSION}, the app has {version}");
                return write_message(&mut stream, &Reply::Error(error));
            }
            // Answered on this thread too: the state of keys must not wait for an update.
            Ok(Request::Keys { keys, range }) => keys::reply(&keys, range),
            // And this one, which reads the files of the modules.
            Ok(Request::About) => Reply::About(about()),
            Ok(request) => hook::run(request),
            // The client closed the connection.
            Err(error) if error.kind() == ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(error),
        };
        match write_message(&mut stream, &reply) {
            // The game is at its memory limit. The client hears of it, and the connection
            // stays, so that it can free memory.
            Err(error) if error.kind() == ErrorKind::OutOfMemory => {
                let reply = Reply::Error("no memory for the reply".into());
                write_message(&mut stream, &reply)?;
            }
            written => written?,
        }
    }
}

/// Describes the game's process and its executable.
fn identity() -> io::Result<Reply> {
    let exe = env::current_exe()?;
    let mut image = MODULEINFO::default();
    let size = size_of::<MODULEINFO>() as u32;
    // SAFETY: a null name selects the executable's module, and `image` is valid for `size` bytes.
    let ok = unsafe {
        K32GetModuleInformation(
            GetCurrentProcess(),
            GetModuleHandleW(null()),
            &mut image,
            size,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Reply::Identity(Identity {
        version: VERSION,
        pid: process::id(),
        exe_path: exe.display().to_string(),
        exe_sha256: sha256(&exe)?,
        image_base: image.lpBaseOfDll as u32,
        image_size: image.SizeOfImage,
    }))
}

/// The SHA-256 of a file, read in pieces: the game's process may have little memory left.
fn sha256(path: &Path) -> io::Result<[u8; 32]> {
    let mut file = File::open(path)?;
    let (mut hash, mut piece) = (Sha256::new(), [0; 0x4000]);
    loop {
        match file.read(&mut piece)? {
            0 => return Ok(hash.finalize().into()),
            read => hash.update(piece.get(..read).unwrap_or_default()),
        }
    }
}

/// Describes the agent and what is loaded into the game's process.
fn about() -> About {
    About {
        build: BUILD.into(),
        modules: modules(),
    }
}

/// The modules of the process whose files are in the folder of the executable or below it,
/// without the executable: each as its path from that folder, with the SHA-256 of its file
/// where that can be read.
fn modules() -> Vec<(String, Option<[u8; 32]>)> {
    let Ok(exe) = env::current_exe() else {
        return Vec::new();
    };
    // The root of a drive ends with its separator, and no other folder does.
    let folder = exe.parent().unwrap_or(&exe).display().to_string();
    let folder = folder.trim_end_matches(['\\', '/']);
    let mut handles: [HMODULE; 1024] = [null_mut(); 1024];
    let mut size = 0;
    // SAFETY: `handles` is valid for the size that the call is given, and a null name
    // selects the executable's module.
    let executable = unsafe {
        let room = size_of_val(&handles) as u32;
        K32EnumProcessModules(GetCurrentProcess(), handles.as_mut_ptr(), room, &mut size);
        GetModuleHandleW(null())
    };
    let count = size as usize / size_of::<HMODULE>();
    let mut modules = Vec::new();
    for &module in handles.iter().take(count) {
        let mut name = [0; 1024];
        // SAFETY: `name` is valid for the length that the call is given.
        let length = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) };
        let path = OsString::from_wide(name.get(..length as usize).unwrap_or_default());
        let text = Path::new(&path).display().to_string();
        // The name of a folder has no case on Windows.
        let start = text.get(..folder.len());
        let inside = start.is_some_and(|start| start.eq_ignore_ascii_case(folder));
        let from = text
            .get(folder.len()..)
            .filter(|_| inside && module != executable);
        if let Some(from) = from.and_then(|from| from.strip_prefix(['\\', '/'])) {
            modules.push((from.to_owned(), sha256(Path::new(&path)).ok()));
        }
    }
    modules
}

fn log(line: &str) {
    if let Some(mut file) = LOG.as_ref() {
        let _ = writeln!(file, "{line}");
    }
}
