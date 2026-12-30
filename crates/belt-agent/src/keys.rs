//! The state of keys, for the client's hotkeys. A thread looks at the keys that the client
//! asked about last, so that a press between two requests is not lost. It looks at the bits
//! of a range of the game's memory too: what they mean is the client's knowledge.

use std::mem;
use std::process;
use std::sync::{Condvar, Mutex};

use belt_protocol::Reply;
use windows_sys::Win32::System::Threading::Sleep;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use crate::memory;

/// The time between two looks at the keys, in milliseconds.
const INTERVAL: u32 = 5;

/// The most bytes of a watched range.
const RANGE: usize = 32;

/// No keys and no range, which is what a connection starts with.
const NOTHING: Watch = Watch {
    keys: Vec::new(),
    range: None,
    seen: [[0xFF; 2]; RANGE],
    raised: [0; RANGE],
    focused: false,
};

/// The lock is never poisoned, because a panic ends the process.
static WATCH: Mutex<Watch> = Mutex::new(NOTHING);

/// Tells the watching thread that there are keys or a range to look at.
static WATCHED: Condvar = Condvar::new();

/// The keys and the range that the client asked about last.
struct Watch {
    keys: Vec<Key>,
    /// The address and the length of the range.
    range: Option<(u32, u32)>,
    /// Each byte of the range as the last look and the one before read it: all 1 at
    /// first, so that the first looks only give the state.
    seen: [[u8; 2]; RANGE],
    /// The bits of the range that went from 0 to 1 since the last reply.
    raised: [u8; RANGE],
    /// Whether the foreground window belonged to the game's process at the last look.
    focused: bool,
}

struct Key {
    /// The Windows virtual-key code.
    code: u8,
    /// Whether the key was down at the last look.
    down: bool,
    /// Whether the key was pressed since the last reply.
    pressed: bool,
}

impl Watch {
    /// Looks at the keys and at the range. A key is pressed when it is down, it was up at
    /// the look before, and the game's window had the focus at both looks: a key that is
    /// down when the focus comes is no press. Under Proton a key event changes the state
    /// when the game thread next handles its window messages. A bit of the range is raised
    /// when a look reads it as 1 after two that read it as 0, whatever window has the
    /// focus. A look that cannot read the range leaves what is known of it.
    fn look(&mut self) {
        let mut process = 0;
        // SAFETY: `process` is valid, and the calls take any window handle and any key code.
        let focused = unsafe {
            GetWindowThreadProcessId(GetForegroundWindow(), &mut process);
            process == process::id()
        };
        for key in &mut self.keys {
            // SAFETY: as above. The sign bit of the state says that the key is down.
            let down = unsafe { GetAsyncKeyState(key.code.into()) } < 0;
            key.pressed |= down && !key.down && focused && self.focused;
            key.down = down;
        }
        let mut now = [0; RANGE];
        // A range of more than `RANGE` bytes is not read.
        if let Some((address, length)) = self.range
            && let Some(read) = now.get_mut(..length as usize)
            && memory::read_into(address, read)
        {
            for ((now, seen), raised) in now.into_iter().zip(&mut self.seen).zip(&mut self.raised) {
                let [last, before] = *seen;
                // Two looks: Wine's `GetDeviceState` clears the game's joystick state before
                // it fills it, so one look can find a held button up.
                *raised |= now & !last & !before;
                *seen = [now, last];
            }
        }
        self.focused = focused;
    }
}

/// Answers a `Keys` request: whether the foreground window belongs to the game's process,
/// which of the keys are down, which were pressed since the reply before, and which bits
/// of the range were raised since. The thread watches these keys and this range from now on.
pub fn reply(keys: &[u8], range: Option<(u32, u32)>) -> Reply {
    let mut watch = WATCH.lock().unwrap();
    let watched = watch.keys.iter().map(|key| key.code);
    if !watched.eq(keys.iter().copied()) || watch.range != range {
        // Nothing is known of other keys or of another range. Without the focus at the
        // look before, the first look at the keys only gives their state.
        let key = |&code| Key {
            code,
            down: false,
            pressed: false,
        };
        *watch = Watch {
            keys: keys.iter().map(key).collect(),
            range,
            ..NOTHING
        };
        WATCHED.notify_one();
    }
    watch.look();
    let length = range.map_or(0, |(_, length)| length as usize);
    Reply::Keys {
        focused: watch.focused,
        down: watch.keys.iter().map(|key| key.down).collect(),
        pressed: Vec::from_iter(watch.keys.iter_mut().map(|key| mem::take(&mut key.pressed))),
        raised: Vec::from_iter(watch.raised.iter_mut().take(length).map(mem::take)),
    }
}

/// Runs the restore of a save state and leaves the watched range as it was: the state
/// holds the bytes of its save, whose bits the watch would take for raised ones. No
/// look comes meanwhile.
pub fn keep<T>(restore: impl FnOnce() -> T) -> T {
    let watch = WATCH.lock().unwrap();
    let mut bytes = [0; RANGE];
    let range = watch.range.filter(|&(address, length)| {
        let bytes = bytes.get_mut(..length as usize);
        bytes.is_some_and(|bytes| memory::read_into(address, bytes))
    });
    let restored = restore();
    if let Some((address, length)) = range {
        memory::write(address, bytes.get(..length as usize).unwrap_or_default());
    }
    restored
}

/// Ends the watch, for when the connection closes.
pub fn release() {
    *WATCH.lock().unwrap() = NOTHING;
}

/// Looks at the watched keys and range every few milliseconds, and sleeps while there are
/// none.
pub fn watch() {
    loop {
        let watch = WATCH.lock().unwrap();
        let mut watch = WATCHED
            .wait_while(watch, |watch| {
                watch.keys.is_empty() && watch.range.is_none()
            })
            .unwrap();
        watch.look();
        drop(watch);
        // Not `thread::sleep`, which asks wineserver for a timer on every call under Proton.
        // SAFETY: the call has no preconditions.
        unsafe { Sleep(INTERVAL) };
    }
}
