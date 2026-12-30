//! The hook on the game's update call and what depends on it: requests that run between two
//! updates, frozen values, the run, hold and step modes, the snapshots in their slots, the
//! tape, the macros, the dot, the fast-forward, the patch and the log of the writes of a
//! global.

use std::collections::BTreeMap;
use std::mem;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use belt_protocol::{MAX_MESSAGE_SIZE, Mode, NOT_SYNCED, Reply, Request, Status};
use windows_sys::Win32::Foundation::{HWND, LPARAM, TRUE};
use windows_sys::Win32::System::Threading::Sleep;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageA, EnumThreadWindows, IsWindow, IsWindowVisible, MSG, PM_REMOVE, PeekMessageA,
    PostMessageA, PostQuitMessage, SC_CLOSE, TranslateMessage, WM_ACTIVATEAPP, WM_CLOSE, WM_QUIT,
    WM_SYSCOMMAND,
};
use windows_sys::core::BOOL;

use crate::code::{self, Places};
use crate::collision_view;
use crate::dot::Dot;
use crate::keys;
use crate::macros::{Macros, Memory};
use crate::memory;
use crate::random;
use crate::shadow_boxes;
use crate::snapshot::Snapshot;
use crate::tape::{Player, Recorder};

/// How long a request waits for the hook, and how recently the hook must have run for that.
const WAIT: Duration = Duration::from_millis(100);

/// The ID of the game's main thread: it runs `DllMain` and later the game loop.
pub static MAIN_THREAD: AtomicU32 = AtomicU32::new(0);

/// The game's update function, for the entry of the hooked call. `install` stores it
/// before it redirects the call. From the first hook on nothing clears it and nothing
/// stores another: the game thread can be inside the entry when `release` gives the call
/// back, and when the next connection asks for the hook.
static UPDATE: AtomicU32 = AtomicU32::new(0);

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Mutex::default);

/// Tells the I/O thread that the hook has replied.
static REPLIED: Condvar = Condvar::new();

/// What the game thread and the I/O thread share.
#[derive(Default)]
struct State {
    /// The address of the game's update function, or 0 while the hook is not installed.
    main_loop: u32,
    /// The address of the hooked call, from the first hook on.
    call: u32,
    /// The game's stack pointer at the hooked call, from the hook's first part on.
    stack: u32,
    updates: u32,
    mode: Mode,
    /// By address, the bytes that the hook rewrites before every update.
    frozen: BTreeMap<u32, Vec<u8>>,
    /// When the hook last ran or waited in a hold.
    ran: Option<Instant>,
    /// The slot: a request from the I/O thread for the hook, which replaces it by the reply.
    request: Option<Request>,
    reply: Option<Reply>,
    /// By slot, each with what the macros kept between updates at its save.
    snapshots: BTreeMap<u8, (Snapshot, Memory)>,
    player: Option<Player>,
    recorder: Option<Recorder>,
    macros: Option<Macros>,
    dot: Option<Dot>,
    /// The fast-forward: the places with the bytes that they hold while an update runs that
    /// is not presented, and the N of which every Nth update is presented.
    fast: Option<(Places, u32)>,
    /// The patch: the places with the bytes that they hold while an update runs.
    patch: Places,
    /// While an update runs: the game's own bytes of the places of the fast-forward and of
    /// those of the patch, which go back when it has run.
    own: (Places, Places),
    random: random::Log,
}

/// The lock is never poisoned, because a panic ends the process.
fn lock() -> MutexGuard<'static, State> {
    STATE.lock().unwrap()
}

/// Runs a request other than `Hello` and `Keys`. If the hook is installed and ran within
/// `WAIT`, the request waits that long for the hook to run it between two updates. Otherwise,
/// or after that wait, the calling thread runs it, as it runs `Tape`, `Drop` and
/// `RandomEvents` at once: they touch no game memory.
pub fn run(request: Request) -> Reply {
    let mut state = lock();
    // On this thread, before the game thread has the request: the memory of the events.
    if matches!(request, Request::RandomLog(Some(_)))
        && state.main_loop != 0
        && let Err(error) = state.random.reserve()
    {
        return Reply::Error(error);
    }
    let at_once = matches!(
        request,
        Request::Tape | Request::Drop { .. } | Request::RandomEvents
    );
    if at_once || state.main_loop == 0 || state.ran.is_none_or(|ran| ran.elapsed() >= WAIT) {
        return state.execute(request, false);
    }
    state.request = Some(request);
    let (mut state, _) = REPLIED
        .wait_timeout_while(state, WAIT, |state| state.reply.is_none())
        .unwrap();
    match state.request.take() {
        Some(request) => state.execute(request, false),
        None => state.reply.take().expect("the hook leaves a reply"),
    }
}

/// Lets the game run by itself again and gives the hooked call back, for when the
/// connection closes. The snapshots stay.
pub fn release() {
    let mut state = lock();
    state.mode = Mode::Run;
    state.frozen.clear();
    state.player = None;
    state.recorder = None;
    state.macros = None;
    state.dot = None;
    state.fast = None;
    state.patch = Vec::new();
    // Off also where a call cannot be given back, which nobody is left to tell.
    let _ = shadow_boxes::set(None);
    let _ = collision_view::set(None);
    state.random.end();
    // The hooked call last. Where it cannot be given back, the hook stays installed.
    let back = [(state.call, hook(), state.main_loop)];
    if state.main_loop != 0 && code::redirect(&back).is_ok() {
        state.main_loop = 0;
    }
}

code::entry!(hook, UPDATE, before_update, after_update);

/// Runs on the game thread before the game's call to its update function: what the hook
/// does between two updates.
extern "C" fn before_update(arguments: *const u32) {
    let mut state = lock();
    state.stack = arguments as u32;
    state.write_frozen();
    // A player that has played its last record ends here, and the game is held.
    if state.player.take_if(|player| player.left() == 0).is_some() {
        state.mode = Mode::Hold;
    }
    let mut window = None;
    loop {
        if let Some(request) = state.request.take() {
            state.reply = Some(state.execute(request, true));
            REPLIED.notify_one();
        }
        // After the request, which can take long: the one that follows it is the hook's too.
        state.ran = Some(Instant::now());
        if state.mode != Mode::Hold {
            break;
        }
        drop(state);
        let closing = handle_messages(*window.get_or_insert_with(game_window));
        // Not `thread::sleep`, which asks wineserver for a timer on every call under Proton.
        // SAFETY: the call has no preconditions.
        unsafe { Sleep(1) };
        state = lock();
        if closing {
            state.mode = Mode::Run;
        }
    }
    if let Mode::Step(left) = state.mode {
        state.mode = if left > 1 {
            Mode::Step(left - 1)
        } else {
            Mode::Hold
        };
    }
    // What the player writes is the update's input, and the recorder reads it as that.
    let played = state.player.is_some();
    if state.player.as_mut().is_some_and(|player| !player.play()) {
        state.player = None;
    }
    // Where no player has written, the shadow boxes can let go of Jump in the input, and
    // where they do not have that Jump for a hit, the macros press and let go of buttons.
    let hit = shadow_boxes::before_update(played);
    if let Some(macros) = &mut state.macros {
        macros.before_update(played || hit);
    }
    // The collision view keeps the tests of one update, for its frame.
    collision_view::forget_tests();
    let number = state.updates + 1;
    if let Some(recorder) = &mut state.recorder {
        recorder.record(number);
    }
    // The mark of the log has the global as that record has it: both read it here.
    let stack = state.stack;
    state.random.before_update(number, stack);
    if let Some(dot) = &state.dot {
        dot.draw();
    }
    // The patch first and the fast-forward over it: they go back in the reverse order.
    let patch = state.write_patch();
    let own = state.skip();
    state.own = (own, patch);
}

/// Runs on the game thread when the update function has returned.
extern "C" fn after_update(_arguments: *const u32, _result: u32) {
    // The code is the game's own again before anything but this update has run. Every write
    // to the code is made under the lock: no request finds a code page writable.
    let mut state = lock();
    state.random.after_update();
    let (own, patch) = mem::take(&mut state.own);
    code::restore(&own);
    code::restore(&patch);
    if let Some(macros) = &mut state.macros {
        macros.after_update();
    }
    state.updates += 1;
}

/// Handles the game thread's window messages during a hold as the game's own loop does, so
/// that the game's `window` keeps responding. True when the game is closing: it notices that
/// only in its own loop, so the hold has to end.
fn handle_messages(window: HWND) -> bool {
    let mut msg = MSG::default();
    // SAFETY: `msg` is valid, and this is the thread that owns the windows.
    unsafe {
        while PeekMessageA(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            let close = msg.message == WM_SYSCOMMAND && msg.wParam & 0xFFF0 == SC_CLOSE as usize;
            if close || msg.message == WM_CLOSE || msg.message == WM_QUIT {
                // Left for the game to handle.
                PostMessageA(msg.hwnd, msg.message, msg.wParam, msg.lParam);
                return true;
            }
            // The game's loop drops a queued WM_ACTIVATEAPP.
            if msg.message != WM_ACTIVATEAPP {
                TranslateMessage(&msg);
                DispatchMessageA(&msg);
            }
        }
        // A message closed the window: one handled above, or one that another thread sent,
        // which `PeekMessageA` handles itself.
        if !window.is_null() && IsWindow(window) == 0 {
            PostQuitMessage(0);
            return true;
        }
    }
    false
}

/// The game thread's visible window, or null if it has none.
fn game_window() -> HWND {
    extern "system" fn visible(window: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the address of the handle in `game_window`.
        unsafe {
            if IsWindowVisible(window) != 0 {
                *(found as *mut HWND) = window;
            }
        }
        TRUE
    }
    let (thread, mut found) = (MAIN_THREAD.load(Ordering::Relaxed), null_mut());
    // SAFETY: `found` outlives the call, which is the only user of its address.
    unsafe { EnumThreadWindows(thread, Some(visible), &raw mut found as LPARAM) };
    found
}

impl State {
    /// Executes a request, on the game thread between two updates (`synced`) or on the I/O
    /// thread.
    fn execute(&mut self, request: Request, synced: bool) -> Reply {
        let result = match request {
            Request::Hello { .. } | Request::Keys { .. } | Request::About => {
                unreachable!("the I/O thread answers them")
            }
            Request::Read { ranges } => {
                // Checked before reading, so that the reply fits in one message. Encoded, a
                // range takes up to 6 bytes more than its length, and the rest of the reply
                // up to 19.
                let sizes = ranges.iter().map(|&(_, length)| u64::from(length) + 6);
                if sizes.sum::<u64>() + 19 > MAX_MESSAGE_SIZE as u64 {
                    return Reply::Error("the ranges exceed the message size limit".into());
                }
                let ranges = ranges
                    .iter()
                    .map(|&(address, length)| memory::read(address, length))
                    .collect();
                let status = self.status(synced);
                return Reply::Data { status, ranges };
            }
            Request::Tape => {
                let recorder = self.recorder.as_mut();
                let (first, records) = recorder.map_or((0, Vec::new()), Recorder::take);
                return Reply::Tape {
                    first,
                    playing: self.player.as_ref().map(|player| player.next as u32),
                    records,
                };
            }
            Request::RandomEvents => {
                let (lost, events) = self.random.take();
                return Reply::Random { lost, events };
            }
            // Without the hook nothing would rewrite a frozen value, and nothing would run
            // before an update.
            Request::Write { freeze: true, .. }
            | Request::SetMode(_)
            | Request::Record { .. }
            | Request::Play { .. }
            | Request::FastForward { .. }
            | Request::Patch { .. }
            | Request::Macros(Some(_))
            | Request::RandomLog(Some(_))
                if self.main_loop == 0 =>
            {
                Err("the hook is not installed".into())
            }
            Request::Write { ranges, freeze } => self.write(ranges, freeze),
            Request::Unfreeze { address } => {
                self.frozen.remove(&address);
                Ok(())
            }
            Request::SetHook { main_loop } => self.install(main_loop),
            Request::Dot {
                function,
                arguments,
            } => Dot::new(function, arguments).map(|dot| self.dot = Some(dot)),
            // Outside the hook the game may be changing its heap.
            Request::Save { .. } | Request::Restore { .. } if !synced => Err(NOT_SYNCED.into()),
            Request::Save {
                slot,
                ranges,
                heap,
                mark,
            } => {
                // Freed first: a snapshot whose mark is gone can never be restored again.
                self.snapshots.retain(|_, (snapshot, _)| snapshot.marked());
                // What the macros keep, which is nothing where none is on.
                let kept = self.macros.as_ref().map(|macros| macros.memory);
                let kept = kept.unwrap_or_default();
                Snapshot::take(&ranges, heap, mark, self.stack).map(|snapshot| {
                    self.snapshots.insert(slot, (snapshot, kept));
                })
            }
            Request::Restore { slot } => match self.snapshots.get(&slot) {
                Some(&(ref snapshot, kept)) => {
                    keys::keep(|| snapshot.restore(self.stack)).map(|()| {
                        self.write_frozen();
                        shadow_boxes::restored();
                        collision_view::forget_tests();
                        // The macros that are on go on as they did from the save.
                        if let Some(macros) = &mut self.macros {
                            macros.memory = kept;
                        }
                    })
                }
                None => Err(format!("there is no save state in slot {slot}")),
            },
            Request::Drop { slot } => {
                self.snapshots.remove(&slot);
                Ok(())
            }
            Request::Record { ranges } => {
                Recorder::new(ranges).map(|recorder| self.recorder = recorder)
            }
            Request::Play { ranges, records } => {
                Player::new(ranges, records).map(|player| self.player = player)
            }
            Request::FastForward { places, every } => self.fast_forward(places, every),
            Request::Patch { places } => self.takes(&places).map(|()| self.patch = places),
            Request::ShadowBoxes(request) => shadow_boxes::set(request),
            Request::CollisionView(request) => collision_view::set(request),
            Request::Macros(request) => Macros::new(request).map(|macros| self.macros = macros),
            Request::RandomLog(Some(request)) => {
                // The places that the patch and the fast-forward have, and those that
                // they have in the code while this update runs.
                let fast = self.fast.as_ref().map(|(places, _)| places);
                let places = [&self.patch, &self.own.0, &self.own.1];
                let places = places.into_iter().chain(fast).flatten();
                match self.random.on(request, places) {
                    Ok(code) => {
                        return Reply::RandomLog {
                            status: self.status(synced),
                            code,
                            variables: self.random.variables(),
                            ring: self.random.ring(),
                        };
                    }
                    Err(error) => Err(error),
                }
            }
            Request::RandomLog(None) => self.random.off(),
            Request::SetMode(mode) => {
                // A step of no updates is a hold.
                self.mode = if mode == Mode::Step(0) {
                    Mode::Hold
                } else {
                    mode
                };
                Ok(())
            }
        };
        match result {
            Ok(()) => Reply::Done(self.status(synced)),
            Err(error) => Reply::Error(error),
        }
    }

    /// Writes all the ranges or none of them. With `freeze` they become frozen values.
    fn write(&mut self, ranges: Vec<(u32, Vec<u8>)>, freeze: bool) -> Result<(), String> {
        let cannot = |address, length| format!("cannot write {length} bytes at {address:#010X}");
        // Checked for every range before the first is written: a write is whole or not at all.
        for (address, bytes) in &ranges {
            if !memory::writable(*address, bytes.len()) {
                return Err(cannot(address, bytes.len()));
            }
        }
        // A write fails only if the memory went away after the check.
        for (address, bytes) in &ranges {
            if !memory::write(*address, bytes) {
                return Err(cannot(address, bytes.len()));
            }
        }
        if freeze {
            self.frozen.extend(ranges);
        }
        Ok(())
    }

    fn write_frozen(&self) {
        for (&address, bytes) in &self.frozen {
            // Fails when the game has freed the memory.
            memory::write(address, bytes);
        }
    }

    /// Fails for places that a patch or a fast-forward cannot have: one outside the code,
    /// and one at an instruction or at the call of the log of the writes.
    fn takes(&self, places: &[(u32, Vec<u8>)]) -> Result<(), String> {
        for (address, bytes) in places {
            code::inside(*address, bytes.len())?;
        }
        self.random.apart(places)
    }

    /// Starts a fast-forward with these places, or ends it for no places.
    fn fast_forward(&mut self, places: Places, every: u32) -> Result<(), String> {
        self.takes(&places)?;
        self.fast = (!places.is_empty()).then_some((places, every));
        Ok(())
    }

    /// Before an update that a fast-forward does not present: writes the bytes of its places.
    /// Returns the game's own bytes, which go back when the update has run.
    fn skip(&mut self) -> Places {
        let Some((places, every)) = &self.fast else {
            return Vec::new();
        };
        // Presented: every Nth update, and the last two before the hold of a step or of a
        // player, so that the hold shows the picture of its moment.
        let nth = *every != 0 && (self.updates + 1).is_multiple_of(*every);
        let player = self.player.as_ref();
        let last = matches!(self.mode, Mode::Hold | Mode::Step(1))
            || player.is_some_and(|player| player.left() < 2);
        if nth || last {
            return Vec::new();
        }
        let own = code::change(places);
        // A place that cannot be changed ends the fast-forward, and this update is presented.
        if own.is_none() {
            self.fast = None;
        }
        own.unwrap_or_default()
    }

    /// Before an update: writes the bytes of the patch's places. Returns the game's own
    /// bytes, which go back when the update has run. A place that cannot be changed ends
    /// the patch.
    fn write_patch(&mut self) -> Places {
        let own = code::change(&self.patch);
        if own.is_none() {
            self.patch = Vec::new();
        }
        own.unwrap_or_default()
    }

    fn status(&self, synced: bool) -> Status {
        Status {
            synced,
            hooked: self.main_loop != 0,
            updates: self.updates,
            mode: self.mode,
        }
    }

    /// Redirects the game's one direct call to the function at `main_loop` to the entry of
    /// the hook. Does nothing when the hook is installed already. Refuses another function
    /// than that of the first hook: a game thread that is still inside the entry of a hook
    /// that has left calls the function that is stored.
    fn install(&mut self, main_loop: u32) -> Result<(), String> {
        let stored = UPDATE.load(Ordering::Relaxed);
        if self.call != 0 && main_loop != stored {
            return Err(format!("the hook is for the function at {stored:#010X}"));
        }
        if self.main_loop != 0 {
            return Ok(());
        }
        let calls = code::calls(main_loop)?;
        let [call] = calls[..] else {
            let count = calls.len();
            return Err(format!("found {count} calls to {main_loop:#010X}, not one"));
        };
        // Before the call is redirected: the entry can run at once.
        UPDATE.store(main_loop, Ordering::Relaxed);
        code::redirect(&[(call, main_loop, hook())])?;
        (self.main_loop, self.call) = (main_loop, call);
        Ok(())
    }
}
