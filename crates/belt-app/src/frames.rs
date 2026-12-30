//! Frame control: installs the hook on the game's update, holds the game and steps it, runs
//! it in slow motion, and runs it as a fast-forward, in which the game presents only some of
//! its updates. The game is held or it runs, and it runs as the two boxes say: in slow
//! motion, as a fast-forward, or at normal speed with neither ticked.

use std::cell::OnceCell;
use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

use belt_protocol::{Mode, Request, Status};
use eframe::egui;
use serde::{Deserialize, Serialize};

use crate::cli::status_lines;
use crate::memory::Memory;
use crate::model::Model;
use crate::shell::Shared;

/// The game's update function, which the hook is installed on.
pub const MAIN_LOOP: &str = "Toy2::Game::MainLoop";

// The place of the fast-forward, read in the game's instructions: where the function that
// draws a frame ends the scene and waits for the next frame. Each of the 14 executables has
// the same 19 bytes there, apart from the operands of the two calls.

/// The game's function that draws a frame, and the offset of the 19 bytes in it.
const RENDER_GAME: &str = "Toy2::RenderGame";
const FRAME_END: u32 = 0x98F;
/// Where the 19 bytes have the argument that asks `Renderer::EndScene` for a present, and
/// the argument of an update that is not presented.
const PRESENT: (u32, &[u8]) = (1, &[0]);
/// Where they have the call of the frame delay, and five bytes that do nothing.
const FRAME_DELAY: (u32, &[u8]) = (12, &[0x90; 5]);

/// Why the 19 bytes are not tested before the first read that has them.
const NOT_READ: &str = "the game's code is not read yet";
/// Why one of the two boxes is grey: the other one is ticked.
const SLOW_ON: &str = "slow motion is on";
const FAST_ON: &str = "the fast-forward is on";

/// What the two fields of the panel's boxes take: the single steps of slow motion in a
/// second, and the updates that a fast-forward runs for each one that the game presents.
const RATE: RangeInclusive<u32> = 1..=30;
const PER_FRAME: RangeInclusive<u32> = 2..=16;

/// What the pointer shows on the boxes `Fast-forward at` and `Frame delta 1`.
const FAST_FORWARD: &str = "The game runs this many updates for each frame that it shows, and \
    does not wait for the next frame. Each update takes about 16 KiB of the game's memory \
    for good, so the game then runs out of memory sooner";
const FRAME_DELTA_1: &str = "Freezes the frame delta at 1 while the game runs, as it is while \
    the game is held or steps. Every update is then one tick. The box is kept between runs";

/// What the tool keeps between runs. A panel has it as `shared.kept.frames`.
#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// How many updates a step of the panel runs.
    step: u32,
    /// How many single steps slow motion runs per second.
    rate: u32,
    /// How many updates a fast-forward runs for each one that the game presents.
    per_frame: u32,
    /// The box `Frame delta 1`, which counts in advanced mode: simple mode has no panel
    /// that shows it.
    pub delta_1: bool,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            step: 1,
            rate: 10,
            per_frame: 4,
            delta_1: false,
        }
    }
}

pub struct FrameControl {
    /// The address of the game's update function.
    main_loop: u32,
    /// The address of the frame delta, and the bytes of a delta of 1.
    frame_delta: (u32, Vec<u8>),
    /// The address of the 19 bytes of the fast-forward, and those of the two functions that
    /// the game calls there.
    frame_end: u32,
    end_scene: u32,
    frame_delay: u32,
    /// Whether the second call goes to another function than the game's frame delay, once
    /// the 19 bytes have passed their test.
    toystory2fix: OnceCell<bool>,
    /// The box of slow motion: single steps at the kept rate, and none while the recording
    /// tool moves the game to a row.
    slow: bool,
    /// While that box is ticked: whether a hold or a step has the game, so that slow motion
    /// sends no step until `Hold` ends the hold.
    held: bool,
    next_step: Instant,
    /// The fast-forward of the panel's box: every Nth update is presented.
    fast: Option<u32>,
    /// Whether the frame delta stays frozen while the game runs, as the game was told
    /// last: the kept box `Frame delta 1`, in advanced mode.
    delta_1: bool,
}

impl FrameControl {
    /// Resolves the names that the tool needs. The error names the one that is missing.
    pub fn new(model: &Model) -> Result<Self, String> {
        let main_loop = model.address(MAIN_LOOP)?;
        let (frame_delta, ty) = model.typed("Renderer::g_frameDelta", None)?;
        Ok(Self {
            main_loop,
            frame_delta: (frame_delta, model.encode(&ty, "1")?),
            frame_end: model.address(RENDER_GAME)? + FRAME_END,
            end_scene: model.address("Renderer::EndScene")?,
            frame_delay: model.address("Renderer::DoFrameDelay")?,
            toystory2fix: OnceCell::new(),
            slow: false,
            held: false,
            next_step: Instant::now(),
            fast: None,
            delta_1: false,
        })
    }

    /// The address of the frame delta, which the tool freezes and unfreezes by itself.
    pub fn frame_delta(&self) -> u32 {
        self.frame_delta.0
    }

    /// The request for a fast-forward that presents every Nth update, none for 0. Without a
    /// number it is the request for what the panel's box asks for: its fast-forward, or the
    /// end of any. The error is the reason why the tool has not its two places.
    pub fn fast_forward(&self, memory: &Memory, every: Option<u32>) -> Result<Request, String> {
        let Some(every) = every.or(self.fast) else {
            let places = Vec::new();
            return Ok(Request::FastForward { places, every: 0 });
        };
        self.tested(memory)?;
        let places = [PRESENT, FRAME_DELAY];
        let places = places.map(|(offset, bytes)| (self.frame_end + offset, bytes.to_vec()));
        let places = places.into();
        Ok(Request::FastForward { places, every })
    }

    /// Whether the call of the frame delay goes to another function than the game's, as it
    /// does with ToyStory2Fix. Nothing until the tool has tested the 19 bytes.
    pub fn toystory2fix(&self, memory: &Memory) -> Option<bool> {
        self.tested(memory).ok()
    }

    /// Why the tool cannot say that, where a read has brought no 19 bytes that pass.
    pub fn untested(&self, memory: &Memory) -> Option<String> {
        self.tested(memory)
            .err()
            .filter(|reason| reason != NOT_READ)
    }

    /// Tests the 19 bytes, once in a connection: a later read can come while an update of a
    /// fast-forward runs, and would have its bytes. Returns what `toystory2fix` returns, or
    /// why the tool has not its two places.
    fn tested(&self, memory: &Memory) -> Result<bool, String> {
        if let Some(toystory2fix) = self.toystory2fix.get() {
            return Ok(*toystory2fix);
        }
        let code = match memory.get(self.frame_end, 19) {
            Ok(code) => code,
            Err("") => return Err(NOT_READ.into()),
            Err(reason) => return Err(reason.into()),
        };
        let tested = frame_end(code, self.frame_end, self.end_scene, self.frame_delay);
        let tested = tested.ok_or_else(|| {
            format!("the code at {RENDER_GAME} + {FRAME_END:#X} is not what a fast-forward changes")
        })?;
        Ok(*self.toystory2fix.get_or_init(|| tested))
    }

    /// Whether the game is held: its mode is Hold, by a button, a key, a step or the
    /// recording tool. A hold between two steps of slow motion is none, and neither is one
    /// of the recording tool's own, after which the game goes on in the mode `onward`.
    pub fn held(&self, memory: &Memory, onward: Option<Mode>) -> bool {
        let held = |status| shown(status, onward) == Mode::Hold;
        memory.status.is_some_and(held) && !self.slow()
    }

    /// Whether slow motion runs: its box is ticked, and no hold and no step has the game.
    pub fn slow(&self) -> bool {
        self.slow && !self.held
    }

    /// The action `hold`, of the button `Hold`: holds the game, or ends its hold, after
    /// which the game goes on as the two boxes say.
    pub fn hold(&mut self, memory: &Memory) {
        if !self.held(memory, None) {
            self.held = true;
            self.send(memory, Mode::Hold);
        } else if self.slow {
            // Slow motion goes on with its next step.
            self.held = false;
        } else {
            self.send(memory, Mode::Run);
        }
    }

    /// The action `run`, of the two buttons `Run`: unticks both boxes, and the game runs
    /// at normal speed.
    pub fn run(&mut self, memory: &Memory) {
        self.slow = false;
        if self.fast.is_some() {
            let _ = self.set_fast(memory, None);
        }
        self.send(memory, Mode::Run);
    }

    /// The action `step` and the button `Step`: this many updates, then a hold.
    pub fn step(&mut self, memory: &Memory, updates: u32) {
        self.held = true;
        self.send(memory, Mode::Step(updates));
    }

    /// The action `slow-motion`: what a click on the box of slow motion does. Ticked while
    /// the game is held, the box says how the game goes on after the hold. Unticked while
    /// slow motion runs, the game runs at normal speed. The error is the line for the top
    /// bar.
    pub fn switch_slow_motion(
        &mut self,
        memory: &Memory,
        onward: Option<Mode>,
    ) -> Result<(), String> {
        if self.fast.is_some() {
            return Err(format!("Slow motion: {FAST_ON}"));
        }
        let (held, ran) = (self.held(memory, onward), self.slow());
        self.slow = !self.slow;
        if self.slow {
            self.held = held;
        } else if ran {
            self.send(memory, Mode::Run);
        }
        Ok(())
    }

    /// The action `fast-forward`: what a click on the box of the fast-forward does. A hold
    /// stays through it. The error is the line for the top bar.
    pub fn switch_fast_forward(&mut self, memory: &Memory, kept: &Kept) -> Result<(), String> {
        // The number that the panel's field takes, also where the settings file had another.
        let per_frame = kept.per_frame.clamp(*PER_FRAME.start(), *PER_FRAME.end());
        let fast = self.fast.is_none().then_some(per_frame);
        let switched = if self.slow {
            Err(SLOW_ON.into())
        } else {
            self.set_fast(memory, fast)
        };
        switched.map_err(|reason| format!("Fast-forward: {reason}"))
    }

    /// Starts the fast-forward of the box, gives it another number, or ends it.
    fn set_fast(&mut self, memory: &Memory, fast: Option<u32>) -> Result<(), String> {
        self.tested(memory)?;
        self.fast = fast;
        memory.send(self.fast_forward(memory, None)?);
        Ok(())
    }

    /// What the tool does on every frame of the window, also where no panel shows it: it
    /// tests the code of the fast-forward, so that a key and the recording tool have the
    /// answer, tells the game of the kept box `Frame delta 1`, which counts in advanced
    /// mode, and sends the step of slow motion that is due. It sends none while the
    /// recording tool is `busy`: a move to a row runs at its own pace.
    pub fn frame(&mut self, memory: &Memory, kept: &Kept, advanced: bool, busy: bool) {
        let _ = self.tested(memory);
        // A freeze needs the hook. A connection starts without one.
        let delta_1 = kept.delta_1 && advanced;
        if let Some(status) = memory.status
            && status.hooked
            && delta_1 != self.delta_1
        {
            self.delta_1 = delta_1;
            self.freeze(memory, status.mode);
        }
        if self.slow() && !busy && self.next_step <= Instant::now() {
            // One interval after this step was due, or now if that has passed. The rate is
            // one that the panel's field takes, also where the settings file had another.
            let rate = kept.rate.clamp(*RATE.start(), *RATE.end());
            self.next_step = (self.next_step + Duration::from_secs(1) / rate).max(Instant::now());
            self.send(memory, Mode::Step(1));
        }
    }

    /// Draws the panel. `onward` is the mode in which the game goes on after a hold of the
    /// recording tool's own, while the mode Hold of the frame's read is such a hold.
    pub fn ui(&mut self, ui: &mut egui::Ui, shared: &mut Shared<'_>, onward: Option<Mode>) {
        let (memory, kept) = (shared.memory, &mut shared.kept.frames);
        let Some(status) = memory.status else { return };
        if !status.hooked {
            if ui.button("Install hook").clicked() {
                let main_loop = self.main_loop;
                memory.send(Request::SetHook { main_loop });
            }
            return;
        }
        ui.horizontal(|ui| {
            // Drawn as pressed: `Hold` while the game is held, and `Run` while it runs at
            // normal speed, which it does in neither slow motion nor a fast-forward.
            let held = self.held(memory, onward);
            let runs = shown(status, onward) == Mode::Run && !self.slow && self.fast.is_none();
            if ui.add(egui::Button::new("Run").selected(runs)).clicked() {
                shared.run.push("run".into());
            }
            if ui.add(egui::Button::new("Hold").selected(held)).clicked() {
                shared.run.push("hold".into());
            }
            if ui.button("Step").clicked() {
                self.step(memory, kept.step);
            }
            ui.add(egui::DragValue::new(&mut kept.step).range(1..=u32::MAX));
            ui.label("updates");
        });
        // Each of the two boxes is grey while the other one is ticked, with the reason
        // under the pointer.
        ui.horizontal(|ui| {
            let mut slow = self.slow;
            let ticked = egui::Checkbox::new(&mut slow, "Slow motion at");
            let ticked = ui.add_enabled(self.fast.is_none(), ticked);
            ticked.on_disabled_hover_text(FAST_ON);
            if slow != self.slow {
                let _ = self.switch_slow_motion(memory, onward);
            }
            ui.add(egui::DragValue::new(&mut kept.rate).range(RATE));
            ui.label("updates per second");
        });
        ui.horizontal(|ui| {
            // Grey also while the tool has not its two places.
            let reason = self.tested(memory).err();
            let reason = reason.or_else(|| self.slow.then(|| SLOW_ON.into()));
            let mut on = self.fast.is_some();
            let ticked = egui::Checkbox::new(&mut on, "Fast-forward at");
            let ticked = ui.add_enabled(reason.is_none(), ticked);
            ticked
                .on_hover_text(FAST_FORWARD)
                .on_disabled_hover_text(reason.unwrap_or_default());
            ui.add(egui::DragValue::new(&mut kept.per_frame).range(PER_FRAME));
            ui.label("updates per frame");
            // A click on the box, or another number while the fast-forward is on.
            let fast = on.then_some(kept.per_frame);
            if fast != self.fast {
                let _ = self.set_fast(memory, fast);
            }
        });
        ui.checkbox(&mut kept.delta_1, "Frame delta 1")
            .on_hover_text(FRAME_DELTA_1);
        ui.label(line(status, onward, self.slow()));
    }

    fn send(&self, memory: &Memory, mode: Mode) {
        // A hold comes at once, with the picture of the update that a fast-forward presented
        // last. The agent presents the last two updates of a step, so a step of two holds
        // the game with the picture of its moment.
        let held = memory
            .status
            .is_some_and(|status| status.mode == Mode::Hold);
        let mode = match mode {
            Mode::Hold if self.fast.is_some() && !held => Mode::Step(2),
            mode => mode,
        };
        self.freeze(memory, mode);
        memory.send(Request::SetMode(mode));
    }

    /// Freezes the frame delta at 1 for a mode, or unfreezes it. An update advances the game
    /// by the frame delta, which the game sets to the ticks since the last frame. Frozen at
    /// 1, every update is one tick: while the game is held or steps, and while it runs with
    /// the box `Frame delta 1` ticked in advanced mode.
    fn freeze(&self, memory: &Memory, mode: Mode) {
        let (address, one) = self.frame_delta.clone();
        memory.send(if self.delta_1 || mode != Mode::Run {
            Request::Write {
                ranges: vec![(address, one)],
                freeze: true,
            }
        } else {
            Request::Unfreeze { address }
        });
    }
}

/// The mode of a status as a user has it. A hold of the recording tool's own is none: it
/// has the mode `onward`, in which the game goes on after it.
fn shown(status: Status, onward: Option<Mode>) -> Mode {
    let onward = onward.filter(|_| status.mode == Mode::Hold);
    onward.unwrap_or(status.mode)
}

/// The panel's line of the update and the mode. While slow motion runs, the mode is that:
/// the game is held between two of its steps, which is no hold for a user.
fn line(status: Status, onward: Option<Mode>, slow: bool) -> String {
    let mode = shown(status, onward);
    let [.., (_, updates), (_, mode)] = status_lines(&Status { mode, ..status });
    let mode = if slow { "slow motion" } else { &mode };
    format!("Update {updates}, mode {mode}")
}

/// Tests the 19 bytes at `place`: `push 1`, a call of `Renderer::EndScene`, `add esp, 8`,
/// `push 1`, a call and `push 0`. Returns whether the second call goes to another function
/// than the game's frame delay, or nothing for other code.
fn frame_end(code: &[u8], place: u32, end_scene: u32, frame_delay: u32) -> Option<bool> {
    let code: &[u8; 19] = code.try_into().ok()?;
    let shape = code[..3] == [0x6A, 0x01, 0xE8]
        && code[7..13] == [0x83, 0xC4, 0x08, 0x6A, 0x01, 0xE8]
        && code[17..] == [0x6A, 0x00];
    // The operand of a call is the distance from the instruction after it to the function.
    let call = |at: usize| {
        let operand = u32::from_le_bytes(code[at..at + 4].try_into().unwrap());
        (place + at as u32 + 4).wrapping_add(operand)
    };
    (shape && call(3) == end_scene).then(|| call(13) != frame_delay)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::link::tests::{Game, status};
    use crate::model::tests::us;

    /// The 19 bytes of the US executable, where the place is `0x004418FF`.
    pub const CODE: [u8; 19] = [
        0x6A, 0x01, 0xE8, 0xDA, 0x14, 0x07, 0x00, 0x83, 0xC4, 0x08, 0x6A, 0x01, 0xE8, 0x50, 0xEF,
        0x04, 0x00, 0x6A, 0x00,
    ];

    /// The tool for the US executable beside a game in a mode, which has this code at the
    /// place, after `frames` frames of the window.
    fn beside(mode: Mode, code: [u8; 19], frames: usize) -> (FrameControl, Memory, Game) {
        let (mut tool, mut memory) = (FrameControl::new(&us()).unwrap(), Memory::default());
        let mut game = Game::default();
        game.status.mode = mode;
        game.write(tool.frame_end, &code);
        for _ in 0..frames {
            tool.frame(&memory, &Kept::default(), true, false);
            memory.read(&mut game).unwrap();
        }
        (tool, memory, game)
    }

    /// What the game got since the call before, without the reads.
    fn sent(memory: &mut Memory, game: &mut Game) -> Vec<Request> {
        memory.read(game).unwrap();
        std::mem::take(&mut game.sent)
    }

    #[test]
    fn the_code_of_the_fast_forward() {
        let test = |code: &[u8]| frame_end(code, 0x0044_18FF, 0x004B_2DE0, 0x0049_0860);
        assert_eq!(test(&CODE), Some(false));
        for at in 0..19 {
            let mut code = CODE;
            code[at] ^= 0x10;
            // With ToyStory2Fix the second call goes to a function of its own. Any other
            // byte that differs is other code.
            let expected = (13..17).contains(&at).then_some(true);
            assert_eq!(test(&code), expected, "byte {at}");
        }
        assert_eq!(test(&CODE[..18]), None);
        assert_eq!(test(&[CODE.as_slice(), &[0x90]].concat()), None);
    }

    #[test]
    fn the_line_of_the_update_and_the_mode() {
        let status = |mode| Status { mode, ..status(0) };
        assert_eq!(line(status(Mode::Hold), None, false), "Update 0, mode hold");
        // A hold of the recording tool's own, as before a level in advanced mode.
        let own = Some(Mode::Run);
        assert_eq!(line(status(Mode::Hold), own, false), "Update 0, mode run");
        assert_eq!(
            line(status(Mode::Step(2)), own, false),
            "Update 0, mode step 2"
        );
        // Slow motion: the game is held between two steps, or it runs one.
        for mode in [Mode::Hold, Mode::Step(1)] {
            assert_eq!(line(status(mode), None, true), "Update 0, mode slow motion");
        }
    }

    #[test]
    fn the_request_of_a_fast_forward() {
        // Before the first frame's read the tool has not tested the code.
        let (tool, memory, _) = beside(Mode::Run, CODE, 0);
        let not_read = Err("the game's code is not read yet".to_owned());
        assert_eq!(tool.fast_forward(&memory, Some(4)), not_read);
        assert_eq!(
            (tool.toystory2fix(&memory), tool.untested(&memory)),
            (None, None)
        );

        let (mut tool, mut memory, mut game) = beside(Mode::Run, CODE, 1);
        let places = vec![(0x0044_1900, vec![0]), (0x0044_190B, vec![0x90; 5])];
        let fast = |every| Request::FastForward {
            places: places.clone(),
            every,
        };
        let end = || Request::FastForward {
            places: Vec::new(),
            every: 0,
        };
        assert_eq!(tool.fast_forward(&memory, Some(0)), Ok(fast(0)));
        assert_eq!(tool.fast_forward(&memory, None), Ok(end()));
        assert_eq!(tool.toystory2fix(&memory), Some(false));
        // The action switches the fast-forward of the box on and off. While it is on, the
        // request without a number is the one for it.
        tool.switch_fast_forward(&memory, &Kept::default()).unwrap();
        assert_eq!(sent(&mut memory, &mut game), [fast(4)]);
        assert_eq!(tool.fast_forward(&memory, None), Ok(fast(4)));
        assert_eq!(tool.fast_forward(&memory, Some(0)), Ok(fast(0)));
        // The code is tested once: a read during an update that is not presented would
        // have the bytes of the fast-forward.
        game.write(tool.frame_end + 12, &[0x90; 5]);
        tool.frame(&memory, &Kept::default(), true, false);
        memory.read(&mut game).unwrap();
        tool.switch_fast_forward(&memory, &Kept::default()).unwrap();
        assert_eq!(sent(&mut memory, &mut game), [end()]);
        assert_eq!(tool.toystory2fix(&memory), Some(false));

        // Other code at the place: no request, and the reason for the top bar.
        let mut other = CODE;
        other[1] = 0;
        let (mut tool, memory, _) = beside(Mode::Run, other, 3);
        let reason = "the code at Toy2::RenderGame + 0x98F is not what a fast-forward changes";
        assert_eq!(tool.fast_forward(&memory, Some(4)), Err(reason.into()));
        assert_eq!(tool.fast_forward(&memory, None), Ok(end()));
        let line = tool.switch_fast_forward(&memory, &Kept::default());
        assert_eq!(line, Err(format!("Fast-forward: {reason}")));
        assert_eq!((tool.fast, tool.toystory2fix(&memory)), (None, None));
        assert_eq!(tool.untested(&memory), Some(reason.into()));
    }

    #[test]
    fn the_kept_box_of_the_frame_delta() {
        let ticked = Kept {
            delta_1: true,
            ..Kept::default()
        };
        // Before the first read nothing is known of the game, and nothing is sent.
        let (mut tool, mut memory, mut game) = beside(Mode::Run, CODE, 0);
        tool.frame(&memory, &ticked, true, false);
        assert_eq!(sent(&mut memory, &mut game), []);
        let (address, one) = tool.frame_delta.clone();
        let freeze = [Request::Write {
            ranges: vec![(address, one)],
            freeze: true,
        }];
        let (unfreeze, run) = (
            [Request::Unfreeze { address }],
            [Request::SetMode(Mode::Run)],
        );
        // In advanced mode the box freezes the frame delta of a game that runs, once.
        tool.frame(&memory, &ticked, true, false);
        assert_eq!(sent(&mut memory, &mut game), freeze);
        tool.frame(&memory, &ticked, true, false);
        assert_eq!(sent(&mut memory, &mut game), []);
        // Simple mode has no such box: the game runs with its own frame deltas there.
        tool.frame(&memory, &ticked, false, false);
        assert_eq!(sent(&mut memory, &mut game), unfreeze);
        tool.frame(&memory, &ticked, true, false);
        assert_eq!(sent(&mut memory, &mut game), freeze);
        // With the box ticked `Run` leaves the frame delta frozen, and without it a hold does.
        game.status.mode = Mode::Hold;
        memory.read(&mut game).unwrap();
        tool.hold(&memory);
        assert_eq!(sent(&mut memory, &mut game), [&freeze[..], &run].concat());
        tool.frame(&memory, &Kept::default(), true, false);
        assert_eq!(sent(&mut memory, &mut game), freeze);
        tool.hold(&memory);
        assert_eq!(sent(&mut memory, &mut game), [unfreeze, run].concat());
    }

    /// A frame of the window in which a step of slow motion is due: the modes that the
    /// tool has asked for since the frame before. The game is then in the mode `then`.
    fn frame(
        tool: &mut FrameControl,
        memory: &mut Memory,
        game: &mut Game,
        then: Mode,
    ) -> Vec<Mode> {
        tool.next_step = Instant::now();
        tool.frame(memory, &Kept::default(), true, false);
        let sent = sent(memory, game);
        game.status.mode = then;
        memory.read(game).unwrap();
        let mode = |request| match request {
            Request::SetMode(mode) => Some(mode),
            _ => None,
        };
        sent.into_iter().filter_map(mode).collect()
    }

    #[test]
    fn a_hold_and_the_two_boxes() {
        let (tool, memory, game) = &mut beside(Mode::Run, CODE, 1);
        let (step, kept) = ([Mode::Step(1)], Kept::default());
        // Slow motion: the tool steps the game, which is held between two steps and not
        // held for a user. The other box takes no click.
        tool.switch_slow_motion(memory, None).unwrap();
        assert_eq!(frame(tool, memory, game, Mode::Hold), step);
        assert!(tool.slow() && !tool.held(memory, None));
        // No step is sent while the recording tool is busy.
        tool.next_step = Instant::now();
        tool.frame(memory, &kept, true, true);
        assert_eq!(sent(memory, game), []);
        let grey = Err("Fast-forward: slow motion is on".to_owned());
        assert_eq!(tool.switch_fast_forward(memory, &kept), grey);
        // `Hold` holds the game and leaves the box. `Hold` again, and slow motion goes on.
        tool.hold(memory);
        assert_eq!(frame(tool, memory, game, Mode::Hold), [Mode::Hold]);
        assert!(tool.slow && tool.held(memory, None));
        tool.hold(memory);
        assert_eq!(frame(tool, memory, game, Mode::Hold), step);
        // A step holds the game too. Unticked in a hold, the box leaves the game held, and
        // `Hold` then lets it run at normal speed.
        tool.step(memory, 3);
        assert_eq!(frame(tool, memory, game, Mode::Hold), [Mode::Step(3)]);
        tool.switch_slow_motion(memory, None).unwrap();
        assert_eq!(frame(tool, memory, game, Mode::Hold), []);
        assert!(tool.held(memory, None));
        tool.hold(memory);
        assert_eq!(frame(tool, memory, game, Mode::Run), [Mode::Run]);
        // Ticked in a hold, the box leaves the game held as well: slow motion begins when
        // the hold ends. Unticked while slow motion runs, it lets the game run.
        tool.hold(memory);
        assert_eq!(frame(tool, memory, game, Mode::Hold), [Mode::Hold]);
        tool.switch_slow_motion(memory, None).unwrap();
        assert_eq!(frame(tool, memory, game, Mode::Hold), []);
        tool.hold(memory);
        assert_eq!(frame(tool, memory, game, Mode::Hold), step);
        tool.switch_slow_motion(memory, None).unwrap();
        assert_eq!(frame(tool, memory, game, Mode::Hold), [Mode::Run]);
        // The game is then in a hold of the recording tool's own, which is none: ticked in
        // it, slow motion runs.
        tool.switch_slow_motion(memory, Some(Mode::Run)).unwrap();
        assert!(tool.slow() && !tool.held(memory, Some(Mode::Run)));
        // `Run` unticks the box.
        tool.run(memory);
        assert_eq!(frame(tool, memory, game, Mode::Run), [Mode::Run]);
        assert!(!tool.slow);

        // The fast-forward: the other box takes no click. A hold during it is a step of two
        // updates and leaves the box, and `Hold` again lets the fast-forward go on.
        tool.switch_fast_forward(memory, &kept).unwrap();
        let grey = Err("Slow motion: the fast-forward is on".to_owned());
        assert_eq!(tool.switch_slow_motion(memory, None), grey);
        tool.hold(memory);
        assert_eq!(frame(tool, memory, game, Mode::Hold), [Mode::Step(2)]);
        tool.hold(memory);
        assert_eq!(frame(tool, memory, game, Mode::Run), [Mode::Run]);
        assert_eq!(tool.fast, Some(4));
        // `Run` unticks that box too, which ends the fast-forward.
        tool.run(memory);
        let end = Request::FastForward {
            places: Vec::new(),
            every: 0,
        };
        assert_eq!(sent(memory, game).first(), Some(&end));
        assert_eq!(tool.fast, None);
    }
}
