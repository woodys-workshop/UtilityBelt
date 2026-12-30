//! Save states (experimental): snapshots of the game's memory, kept inside the game in
//! numbered slots, which can be written back until the game leaves the level or loads it
//! again. The Cheats panel has their two buttons and their line, and a key can have each
//! of their actions. A save or a restore that meets the game in an update that takes long
//! waits for the end of that update.

use std::mem;
use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

use belt_protocol::{NO_MEMORY, NOT_SYNCED, Request};
use eframe::egui;

use crate::actions::playing;
use crate::hotkeys;
use crate::memory::{Memory, Sent};
use crate::model::Model;
use crate::world::Level;

/// Marks the level load of the snapshot when written over `Renderer::g_rendererValid`. The
/// game tests that flag only for not being 0, and sets it to 0 and to 1 when it loads a level.
const MARK: [u8; 4] = 2_u32.to_le_bytes();
/// What the flag holds in a level that has no snapshot.
const VALID: [u8; 4] = 1_u32.to_le_bytes();

// Two layouts that the data files lack, read in the game's instructions.

/// The size of `AudioManager::g_audioChannels`: 32 tracked sounds of 10 bytes.
const AUDIO_CHANNELS: u32 = 320;
/// The size of an entry in the table of the C runtime's small-block heap, which has one for
/// each region. At 8 the entry has a bit for each of the region's 32 groups that is not
/// committed, the highest for the first group, and at 12 the region's address.
const REGION_ENTRY: usize = 20;
/// The size of a group.
const GROUP: u32 = 1 << 15;

/// The three slots of the recording tool: the level start, where its last move ended, and
/// 100 rows before the row of its last long move. The user's are 1 to 10.
pub const LEVEL_START: u8 = 0;
pub const LAST_MOVE: u8 = 11;
pub const BEHIND: u8 = 12;
/// The slots of the line.
const SLOTS: RangeInclusive<u8> = 1..=10;

/// Why `New` is grey, and why `restore-state` does not apply.
const TEN: &str = "A level has ten save states at most. Each takes about 24 MB of the game's \
    memory";
const NO_STATE: &str = "no save state of this level";
/// The top bar's line for a save that the agent refuses with `NO_MEMORY`.
const WAY_OUT: &str = "Cannot save: the game has no memory left. Delete a save state or start \
    the game again";
/// How long the tool asks again for a save or a restore that the agent refuses with
/// `NOT_SYNCED`: as long as an update takes. With ToyStory2Fix the first update after a hold
/// takes 0.3 s and 1.7% of the hold, which is this long after a hold of 29 minutes.
const LIMIT: Duration = Duration::from_secs(30);

/// The line of the save states: what the window has saved in the level that is played. It
/// is the window's, so it outlives the tools of a connection.
#[derive(Default)]
pub struct Line {
    /// The process ID of the game that holds the save states.
    pid: u32,
    /// Their slots, in rising order, and which of them is selected.
    slots: Vec<u8>,
    selected: usize,
    /// Whether the game has left the level of the line's last save states.
    ended: bool,
}

pub struct SaveStates {
    /// The address of the executable's header.
    image: u32,
    /// The addresses of the C runtime's heap handle, and of the count and the address of the
    /// regions of its small-block heap.
    heap: u32,
    region_count: u32,
    regions: u32,
    /// The address of the flag that the mark is written over.
    mark: u32,
    /// The address and the size of the flag of the game's pause menu.
    paused: (u32, u32),
    /// The address of the pointer to the Direct3D framework object, and the object's size.
    framework: (u32, u32),
    /// What a snapshot leaves out besides that object, each an address and a length: what
    /// the game records about things that are not in the snapshot.
    left_out: Vec<(u32, u32)>,
    line: Line,
    /// The save or the restore of the last press, until the game has served it or refused
    /// it for good, and the moment up to which the tool asks for it again.
    waits: Option<(Request, Instant)>,
}

impl SaveStates {
    /// Resolves the names that the tool needs. The error names the one that is missing.
    pub fn new(model: &Model, image: u32) -> Result<Self, String> {
        // From one global up to another.
        let run = |first: &str, end: &str| {
            let first = model.address(first)?;
            Ok::<_, String>((first, model.address(end)?.saturating_sub(first)))
        };
        let framework = model.named("DrawingDevice::CD3DFramework")?;
        Ok(Self {
            image,
            heap: model.address("__crtheap")?,
            region_count: model.address("___sbh_cntHeaderList")?,
            regions: model.address("___sbh_pHeaderList")?,
            mark: model.address("Renderer::g_rendererValid")?,
            paused: model.range("Toy2::g_isPaused")?,
            framework: (
                model.address("DrawingDevice::g_drawingDevice")?,
                model.size(&framework),
            ),
            left_out: vec![
                // The music stream, which its own thread changes at any time.
                run(
                    "AudioManager::g_musicWaveFormat",
                    "AudioManager::g_audioStreamInitialized",
                )?,
                // The sound buffers and what each of them plays.
                run(
                    "AudioManager::g_playCursor",
                    "AudioManager::g_audioShutdownPending",
                )?,
                (
                    model.address("AudioManager::g_audioChannels")?,
                    AUDIO_CHANNELS,
                ),
                model.range("AudioManager::g_curLoopingTrack")?,
                // The volume of the sound effects and the two volume settings. That of the
                // music is in the stream's run: a restore changes no volume.
                model.range("AudioManager::g_sfxVolume")?,
                model.range("SaveManager::g_save0Data.musicVolume")?,
                model.range("SaveManager::g_save0Data.soundVolume")?,
                // A surface that the first frame of a level releases.
                model.range("Renderer::Glue::g_selectedTex")?,
                model.range("Renderer::Glue::g_sysMemBackdrop")?,
                // What is set on the Direct3D device. The game sets only what differs from it.
                model.range("Renderer::g_renderStateCache")?,
                model.range("Renderer::g_boundTextureIndices")?,
                model.range("Renderer::g_boundMaterial")?,
                model.range("Nu3D::g_currentBmpDataNode")?,
                // With an old time the game would run at its lowest frame rate for a second.
                model.range("Renderer::g_lastFrameTimestamp")?,
            ],
            line: Line::default(),
            waits: None,
        })
    }

    /// Takes the window's line for the game with this process ID. For another game the
    /// line is empty, and the game drops the snapshot of every slot of the tools, so that
    /// it holds none that the line does not show.
    pub fn connect(&mut self, line: Line, pid: u32, memory: &Memory) {
        self.line = line;
        if self.line.pid != pid {
            self.line = Line {
                pid,
                ..Line::default()
            };
            for slot in LEVEL_START..=BEHIND {
                memory.send(Request::Drop { slot });
            }
        }
    }

    /// Hands the line back to the window, which keeps it while it has no game.
    pub fn disconnect(&mut self) -> Line {
        mem::take(&mut self.line)
    }

    /// Follows a read of the frame, which the shell calls after each: a save that the game
    /// accepted is a save state of the line, and the selected one. A press that the game
    /// refused for the moment is asked again. When the game has left the level, the line
    /// is empty, and the game is asked to drop its snapshots.
    pub fn follow(&mut self, memory: &Memory) {
        // Asked with every read, so that it holds the bytes of a save when a key or a
        // button asks for one.
        let _ = self.save_into(memory, 1);
        let paused = self.in_pause_menu(memory);
        let line = &mut self.line;
        // What the game answered to the press that waits: the newest save or restore.
        let mut answer = None;
        for (sent, reply) in memory.sent() {
            if let (Sent::Save(slot), Ok(_)) = (sent, reply)
                && SLOTS.contains(slot)
            {
                line.selected = line.slots.partition_point(|other| other < slot);
                if line.slots.get(line.selected) != Some(slot) {
                    line.slots.insert(line.selected, *slot);
                }
                line.ended = false;
            }
            if let Sent::Save(_) | Sent::Restore(_) = sent {
                answer = Some(reply);
            }
        }
        // An update that takes longer than the agent waits for one leaves a request without
        // a moment between two updates: the next frame asks again, up to the limit. Without
        // the hook and in the game's pause menu no such moment comes.
        let hooked = memory.status.is_some_and(|status| status.hooked);
        match (answer, &self.waits) {
            (Some(Err(reason)), Some((request, until)))
                if reason == NOT_SYNCED && hooked && !paused =>
            {
                if Instant::now() < *until {
                    memory.send(request.clone());
                }
            }
            (Some(_), _) => self.waits = None,
            (None, _) => {}
        }
        // The game overwrites the mark when it leaves the level, and no snapshot of that
        // level can be restored again.
        let left = memory.last(self.mark, 4).is_ok_and(|flag| flag != MARK);
        if left && !line.slots.is_empty() {
            for slot in line.slots.drain(..) {
                memory.send(Request::Drop { slot });
            }
            line.ended = true;
        }
    }

    /// Whether the game's pause menu is open, by the frame's read.
    fn in_pause_menu(&self, memory: &Memory) -> bool {
        let paused = memory.get(self.paused.0, self.paused.1);
        paused.is_ok_and(|flag| flag.iter().any(|byte| *byte != 0))
    }

    /// Why a save and why a restore cannot work now: the buttons of each are grey then,
    /// with this reason under the pointer. The agent refuses both without the hook, outside
    /// a played level and in the game's pause menu, where no update comes. The tool sends
    /// no save during a level transition, and no restore without a save state.
    pub fn cannot(&self, memory: &Memory, level: &Result<Level, String>) -> [Option<String>; 2] {
        let hooked = memory.status.is_some_and(|status| status.hooked);
        let served = hooked && level.is_ok() && !self.in_pause_menu(memory);
        let unserved = (!served).then(|| NOT_SYNCED.to_owned());
        let ending = level.as_ref().ok().and_then(|level| playing(level).err());
        let none = self.line().1.is_none().then(|| NO_STATE.to_owned());
        [unserved.clone().or(ending), none.or(unserved)]
    }

    /// The request that takes a snapshot into a slot: of the executable's `.data` section and
    /// the small-block heap without what is left out, and of the C runtime's heap. `read`
    /// returns the game's bytes at an address and a length. An error when the game's memory
    /// is not what the tool takes it for.
    pub fn save(
        &self,
        slot: u8,
        mut read: impl FnMut(u32, u32) -> Result<Vec<u8>, String>,
    ) -> Result<Request, String> {
        // The mark must go where a load removes it, so the flag has to look like the flag
        // of a loaded level.
        let flag = read(self.mark, 4)?;
        if flag != VALID && flag != MARK {
            let flag = word(&flag, 0);
            return Err(format!("no level is loaded: the renderer's flag is {flag}"));
        }
        // The section table of every executable ends within the first 0x400 bytes.
        let data = data_section(&read(self.image, 0x400)?).ok_or("no .data section")?;
        let mut ranges = vec![(self.image.saturating_add(data.0), data.1)];
        let count = word(&read(self.region_count, 4)?, 0);
        let table = word(&read(self.regions, 4)?, 0);
        let table = read(table, count.saturating_mul(REGION_ENTRY as u32))?;
        for region in table.as_chunks::<REGION_ENTRY>().0 {
            let (uncommitted, address) = (word(region, 8), word(region, 12));
            // Windows reserves memory at multiples of 64 KiB. Anything else is not a region.
            if address == 0 || address % (1 << 16) != 0 {
                return Err(format!("no small-block region at {address:#010X}"));
            }
            let groups = (0..32).filter(|group| uncommitted & (0x8000_0000 >> group) == 0);
            ranges.extend(groups.map(|group| (address.saturating_add(group * GROUP), GROUP)));
        }
        if ranges.len() == 1 {
            return Err("the small-block heap has no memory".into());
        }
        // The Direct3D framework object records where the game's window is.
        let framework = (word(&read(self.framework.0, 4)?, 0), self.framework.1);
        Ok(Request::Save {
            slot,
            ranges: without(without(ranges, &self.left_out), &[framework]),
            heap: word(&read(self.heap, 4)?, 0),
            mark: (self.mark, MARK.to_vec()),
        })
    }

    /// The request that saves into a slot, or why the game cannot be saved. It takes the
    /// bytes of the game that a save names from the frame's read, which has them only when
    /// this was called in the frames before. Until then the reason is empty.
    pub fn save_into(&self, memory: &Memory, slot: u8) -> Result<Request, String> {
        let read = |address, length| match memory.get(address, length) {
            Ok(bytes) => Ok(bytes.to_vec()),
            Err(reason) => Err(reason.to_owned()),
        };
        self.save(slot, read)
            .map_err(|reason| match reason.as_str() {
                "" => reason,
                _ => format!("Cannot save: {reason}"),
            })
    }

    /// The save states of the line by their slots, and the selected one.
    pub fn line(&self) -> (&[u8], Option<u8>) {
        let line = &self.line;
        (&line.slots, line.slots.get(line.selected).copied())
    }

    /// The action `save-state`, and `new-state` of the button `New`: saves over the selected
    /// save state, or as another one into the lowest free slot, as the first does while
    /// the line has none. The error says why the game cannot be saved, and is empty while
    /// the bytes of a save are on their way: the shell then runs the action again.
    pub fn save_state(&mut self, memory: &Memory, new: bool) -> Result<(), String> {
        let (slots, selected) = self.line();
        let slot = match selected {
            Some(selected) if !new => selected,
            _ => SLOTS
                .into_iter()
                .find(|slot| !slots.contains(slot))
                .ok_or(TEN)?,
        };
        let request = self.save_into(memory, slot)?;
        self.press(memory, request);
        Ok(())
    }

    /// The action `restore-state`: restores the selected save state. It does not apply
    /// while the line has none.
    pub fn restore_state(&mut self, memory: &Memory) -> Result<(), String> {
        let slot = self.line().1;
        let slot = slot.ok_or_else(|| format!("Cannot restore: {NO_STATE}"))?;
        self.press(memory, Request::Restore { slot });
        Ok(())
    }

    /// Sends the save or the restore of a press. It then waits for the game, in the place
    /// of the press that waited before it: `follow` asks for it again.
    fn press(&mut self, memory: &Memory, request: Request) {
        self.waits = Some((request.clone(), Instant::now() + LIMIT));
        memory.send(request);
    }

    /// No press waits for the game any more. The shell calls this while no level is
    /// played: no update is under way then.
    pub fn wait_no_more(&mut self) {
        self.waits = None;
    }

    /// The actions `next-state` and `previous-state`: selects the save state after the
    /// selected one for a step of 1, and the one before it for -1.
    pub fn select(&mut self, step: isize) {
        let line = &mut self.line;
        let last = line.slots.len().saturating_sub(1);
        line.selected = line.selected.saturating_add_signed(step).min(last);
    }

    /// Draws the line of the save states, in the form of the line of the saved positions:
    /// `New` and `Delete`, and the number of each save state, of which one is selected.
    /// `New` names its action for the shell to run, and is grey where a save cannot work,
    /// for that reason.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        memory: &Memory,
        run: &mut Vec<String>,
        no_save: Option<String>,
    ) {
        let line = &mut self.line;
        ui.horizontal_wrapped(|ui| {
            ui.label("State");
            if line.ended {
                ui.weak("ended with the level");
            }
            let full = (line.slots.len() == SLOTS.count()).then(|| TEN.to_owned());
            let new = hotkeys::grey(ui, egui::Button::new("New"), no_save.or(full));
            let new = new.on_hover_text("Saves the state of the game as another save state");
            if new.clicked() {
                run.push("new-state".into());
            }
            if line.selected < line.slots.len() {
                let delete = ui.button("Delete");
                if delete
                    .on_hover_text("Deletes the selected save state")
                    .clicked()
                {
                    // The game accepts a drop at any time.
                    let slot = line.slots.remove(line.selected);
                    memory.send(Request::Drop { slot });
                    line.selected = line.selected.saturating_sub(1);
                }
            }
            for (index, slot) in line.slots.iter().enumerate() {
                let number = ui.selectable_value(&mut line.selected, index, slot.to_string());
                number.on_hover_text("A save state of this level: Restore state brings it back");
            }
        });
    }
}

/// The top bar's line for a request that the game refused. For a save that found no memory
/// it names the way out in place of the refusal. For a press of the save states that waits
/// for the game it says so, and after the limit what happened and what to do.
pub fn refused(reason: &str, states: Option<&SaveStates>) -> String {
    let waits = states.and_then(|states| states.waits.as_ref());
    match (reason, waits) {
        (NO_MEMORY, _) => WAY_OUT.into(),
        (NOT_SYNCED, Some((request, until))) => {
            let (label, verb) = match request {
                Request::Restore { .. } => ("Restore state", "restore"),
                _ => ("Save state", "save"),
            };
            if Instant::now() < *until {
                return format!("{label}: waiting for the game to finish its update");
            }
            let seconds = LIMIT.as_secs();
            format!(
                "Cannot {verb}: the game ran no update for {seconds} seconds. Try again when it runs"
            )
        }
        _ => format!("Refused: {reason}"),
    }
}

/// The 32-bit number at an offset in bytes read from the game.
fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// The offset in the image and the size of the `.data` section, from the start of an
/// executable's header.
fn data_section(header: &[u8]) -> Option<(u32, u32)> {
    let field = |at: usize| Some(word(header.get(at..at + 4)?, 0));
    // PE format: at 0x3C the offset of the PE header, which has the number of sections at 6
    // and the size of the optional header at 20, both 16 bits. The section table follows the
    // optional header. An entry has 40 bytes: the name, then the size and the offset.
    let pe = field(0x3C)? as usize;
    let count = field(pe + 6)? as u16 as usize;
    let table = pe + 24 + field(pe + 20)? as u16 as usize;
    let entry = (0..count)
        .map(|index| table + 40 * index)
        .find(|&entry| header.get(entry..entry + 8) == Some(b".data\0\0\0"))?;
    Some((field(entry + 12)?, field(entry + 8)?))
}

/// The ranges without what lies in a hole. Ranges and holes are an address and a length.
fn without(mut ranges: Vec<(u32, u32)>, holes: &[(u32, u32)]) -> Vec<(u32, u32)> {
    for &(low, length) in holes {
        let high = low.saturating_add(length);
        let parts = ranges.into_iter().flat_map(|(address, length)| {
            let end = address.saturating_add(length);
            // The part below the hole and the part above it.
            [(address, low.min(end)), (high.max(address), end)]
        });
        let parts = parts.filter(|(from, to)| from < to);
        ranges = parts.map(|(from, to)| (from, to - from)).collect();
    }
    ranges
}

#[cfg(test)]
mod tests {
    use std::io;

    use belt_protocol::Reply;

    use super::*;
    use crate::link::Link;
    use crate::link::tests::status;
    use crate::model::tests::us;

    const BASE: u32 = 0x0040_0000;
    /// The address of the flag of the game's pause menu in the US executable.
    const PAUSED: u32 = 0x0052_B818;

    /// The start of a header as the US executable has it: the PE header at 0x100, an
    /// optional header of 0xE0 bytes, and `.data` as the second of two sections.
    fn header() -> Vec<u8> {
        let mut header = vec![0; 0x400];
        header[0x3C..0x3E].copy_from_slice(&[0x00, 0x01]);
        header[0x106] = 2;
        header[0x114] = 0xE0;
        let table = 0x100 + 24 + 0xE0;
        header[table..table + 5].copy_from_slice(b".text");
        header[table + 40..table + 45].copy_from_slice(b".data");
        header[table + 48..table + 52].copy_from_slice(&0x0096_FD34_u32.to_le_bytes());
        header[table + 52..table + 56].copy_from_slice(&0x000D_F000_u32.to_le_bytes());
        header
    }

    #[test]
    fn ranges_without_holes() {
        let ranges = vec![(0x100, 0x100), (0x300, 0x10)];
        let holes = [(0x80, 0x90), (0x180, 4), (0x1F0, 0x118), (0x400, 0x100)];
        assert_eq!(
            without(ranges, &holes),
            [(0x110, 0x70), (0x184, 0x6C), (0x308, 8)]
        );
        assert_eq!(without(vec![(0x100, 0x100)], &[(0, 0x1000)]), []);
    }

    #[test]
    fn data_section_of_a_header() {
        let header = header();
        assert_eq!(data_section(&header), Some((0x000D_F000, 0x0096_FD34)));
        // A header that ends inside the section table.
        assert_eq!(data_section(&header[..0x22C]), None);
        assert_eq!(data_section(&[]), None);
    }

    /// What is left out has the same lengths in every executable.
    #[test]
    fn left_out_of_every_executable() {
        let lengths = |table: &belt_data::SymbolTable| {
            let model = Model::new(&table.symbols);
            let states = SaveStates::new(&model, table.build.image_base).unwrap();
            Vec::from_iter(states.left_out.iter().map(|range| range.1))
        };
        let mut tables = belt_data::symbol_tables().iter().map(lengths);
        let first = tables.next().unwrap();
        assert!(tables.all(|other| other == first));
    }

    /// The entry of a small-block region at 0x025D0000 whose first and third group are
    /// committed.
    fn region() -> [u8; 20] {
        let mut region = [0; 20];
        region[8..12].copy_from_slice(&0x5FFF_FFFF_u32.to_le_bytes());
        region[12..16].copy_from_slice(&0x025D_0000_u32.to_le_bytes());
        region
    }

    /// The memory of the US game as a save reads it: the flag, the header, the table of the
    /// small-block heap with one region, the framework object in it, the heap's handle.
    fn game(flag: u32, region: [u8; 20]) -> impl Fn(u32, u32) -> Result<Vec<u8>, String> {
        move |address, length| match (address, length) {
            (0x0088_4488, 4) => Ok(flag.to_le_bytes().to_vec()),
            (BASE, 0x400) => Ok(header()),
            (0x00E4_ED14, 4) => Ok(vec![1, 0, 0, 0]),
            (0x00E4_ED18, 4) => Ok(0x021B_0488_u32.to_le_bytes().to_vec()),
            (0x021B_0488, 20) => Ok(region.to_vec()),
            (0x0088_4008, 4) => Ok(0x025D_3010_u32.to_le_bytes().to_vec()),
            (0x00E4_ED1C, 4) => Ok(0x021B_0000_u32.to_le_bytes().to_vec()),
            _ => Err(format!("cannot read {length} bytes at {address:#010X}")),
        }
    }

    #[test]
    fn request_for_the_us_executable() {
        let states = SaveStates::new(&us(), BASE).unwrap();
        let mut region = region();
        let Ok(Request::Save {
            ranges, heap, mark, ..
        }) = states.save(1, game(1, region))
        else {
            panic!("no request");
        };
        assert_eq!(heap, 0x021B_0000);
        assert_eq!(mark, (0x0088_4488, vec![2, 0, 0, 0]));
        // `.data` in pieces around the fourteen places that are left out, in the order of
        // their addresses, of which the two volume settings lie side by side, then the two
        // groups, the first around the framework object.
        let starts = Vec::from_iter(ranges.iter().map(|range| range.0));
        let expected = [
            0x004D_F000,
            0x004F_CDB4,
            0x0052_82F8,
            0x0052_F0CF,
            0x0055_9C6C,
            0x0072_6F3C,
            0x0083_0C58,
            0x0083_0F98,
            0x0088_4010,
            0x00A4_CC94,
            0x00AA_D798,
            0x00B6_2410,
            0x00B6_2418,
            0x00E4_D940,
            0x025D_0000,
            0x025D_3244,
            0x025E_0000,
        ];
        assert_eq!(starts, expected);
        assert_eq!(ranges[0].1, 0x004F_CDB0 - 0x004D_F000);
        assert_eq!(ranges[3].1, 0x0055_9C68 - 0x0052_F0CF);
        assert_eq!(ranges[11].1, 4);
        let bytes: u32 = ranges.iter().map(|range| range.1).sum();
        let left_out = 0x120 + 0x20C4 + 320 + 7 * 4 + 2 + 2 * 32 + 564;
        assert_eq!(bytes, 0x0096_FD34 + 2 * 0x8000 - left_out);

        // Memory that is not what the tool takes it for gives no request.
        assert!(states.save(1, game(2, region)).is_ok());
        assert!(states.save(1, game(0, region)).is_err());
        region[12..16].copy_from_slice(&0x025D_0100_u32.to_le_bytes());
        assert!(states.save(1, game(1, region)).is_err());
        assert!(states.save(1, game(1, [0xFF; 20])).is_err());
    }

    /// A game in a level, with the memory of `game` and the flag of its pause menu. It
    /// keeps the saves, restores and drops that it accepts, each as the word of its command
    /// with the slot. A save writes the mark into the flag. `refusal` is the reason with
    /// which it refuses a save or a restore, and it counts those that it refuses.
    #[derive(Default)]
    struct Running {
        flag: u32,
        paused: bool,
        refusal: Option<&'static str>,
        refused: usize,
        accepted: Vec<String>,
    }

    impl Link for Running {
        fn request(&mut self, request: &Request) -> io::Result<Reply> {
            let status = status(9);
            let accepted = match (request, self.refusal) {
                (Request::Read { ranges }, _) => {
                    let memory = game(self.flag, region());
                    let read = |&(address, length): &(u32, u32)| match address {
                        PAUSED => Some(vec![u8::from(self.paused), 0]),
                        _ => memory(address, length).ok(),
                    };
                    let ranges = ranges.iter().map(read).collect();
                    return Ok(Reply::Data { status, ranges });
                }
                (Request::Save { .. } | Request::Restore { .. }, Some(refusal)) => {
                    self.refused += 1;
                    return Ok(Reply::Error(refusal.into()));
                }
                (Request::Save { slot, .. }, None) => {
                    self.flag = 2;
                    format!("save {slot}")
                }
                (Request::Restore { slot }, _) => format!("restore {slot}"),
                (Request::Drop { slot }, _) => format!("drop {slot}"),
                (other, _) => panic!("{other:?}"),
            };
            self.accepted.push(accepted);
            Ok(Reply::Done(status))
        }
    }

    /// A frame of the window: the read, which sends what the actions asked for, and what
    /// the tool does after it. Returns what the game accepted.
    fn frame(states: &mut SaveStates, memory: &mut Memory, game: &mut Running) -> Vec<String> {
        memory.read(game).unwrap();
        states.follow(memory);
        mem::take(&mut game.accepted)
    }

    /// The tool, and the frame's read of a game with this process ID once it holds the
    /// bytes that a save names.
    fn connected(line: Line, pid: u32, game: &mut Running) -> (SaveStates, Memory, Vec<String>) {
        let mut states = SaveStates::new(&us(), BASE).unwrap();
        let mut memory = Memory::default();
        states.connect(line, pid, &memory);
        let frames = (0..8).map(|_| frame(&mut states, &mut memory, game));
        let accepted = frames.flatten().collect();
        (states, memory, accepted)
    }

    #[test]
    fn the_line_has_what_the_game_accepted() {
        let mut game = Running {
            flag: 1,
            ..Running::default()
        };
        // A window without a line for the game: the game drops every slot of the tools.
        let (mut states, mut memory, dropped) = connected(Line::default(), 328, &mut game);
        assert_eq!(
            dropped,
            Vec::from_iter((0..13).map(|slot| format!("drop {slot}")))
        );
        assert_eq!(states.line(), (&[][..], None));
        let no_state = "Cannot restore: no save state of this level".to_owned();
        assert_eq!(states.restore_state(&memory), Err(no_state));

        // `Save state` adds 1, `New` adds 2 and 3, and each is selected when it is there.
        for (new, slot) in [(false, 1), (true, 2), (true, 3)] {
            assert_eq!(states.save_state(&memory, new), Ok(()));
            assert_eq!(states.line().0.len(), usize::from(slot) - 1);
            let saved = frame(&mut states, &mut memory, &mut game);
            assert_eq!(saved, [format!("save {slot}")]);
            assert_eq!(states.line().1, Some(slot));
        }
        // A save into a slot of the recording tool is no save state of the line.
        memory.send(states.save_into(&memory, LAST_MOVE).unwrap());
        assert_eq!(frame(&mut states, &mut memory, &mut game), ["save 11"]);
        assert_eq!(states.line(), (&[1, 2, 3][..], Some(3)));
        // The selection moves to the first and to the last, and no further.
        let select = |states: &mut SaveStates, step| {
            states.select(step);
            states.line().1
        };
        assert_eq!(select(&mut states, -1), Some(2));
        assert_eq!(select(&mut states, -1), Some(1));
        assert_eq!(select(&mut states, -1), Some(1));
        assert_eq!(select(&mut states, 1), Some(2));
        // `Restore state` restores the selected one, and `Save state` saves over it.
        states.restore_state(&memory).unwrap();
        states.save_state(&memory, false).unwrap();
        let sent = frame(&mut states, &mut memory, &mut game);
        assert_eq!(sent, ["restore 2", "save 2"]);
        assert_eq!(states.line(), (&[1, 2, 3][..], Some(2)));
        assert_eq!(select(&mut states, 1), Some(3));
        assert_eq!(select(&mut states, 1), Some(3));

        // A save that the game refuses adds nothing.
        game.refusal = Some(NO_MEMORY);
        states.save_state(&memory, true).unwrap();
        assert!(frame(&mut states, &mut memory, &mut game).is_empty());
        assert_eq!(memory.refused.as_deref(), Some(NO_MEMORY));
        assert_eq!(states.line(), (&[1, 2, 3][..], Some(3)));
        game.refusal = None;

        // `New` takes the lowest free slot, which is in the line by its number.
        states.line.slots.remove(1);
        states.save_state(&memory, true).unwrap();
        assert_eq!(frame(&mut states, &mut memory, &mut game), ["save 2"]);
        assert_eq!(states.line(), (&[1, 2, 3][..], Some(2)));
        // With ten save states there is no other one, and the selected one still saves.
        for slot in 4..=10 {
            states.save_state(&memory, true).unwrap();
            let saved = frame(&mut states, &mut memory, &mut game);
            assert_eq!(saved, [format!("save {slot}")]);
        }
        assert_eq!(states.save_state(&memory, true), Err(TEN.into()));
        assert_eq!(states.save_state(&memory, false), Ok(()));
        assert_eq!(frame(&mut states, &mut memory, &mut game), ["save 10"]);
    }

    #[test]
    fn the_line_through_a_lost_connection_and_the_end_of_its_level() {
        let mut game = Running {
            flag: 1,
            ..Running::default()
        };
        let (mut states, mut memory, _) = connected(Line::default(), 328, &mut game);
        for new in [false, true, true] {
            states.save_state(&memory, new).unwrap();
            frame(&mut states, &mut memory, &mut game);
        }
        states.select(-1);

        // The window keeps the line while it has no game. The same game is back: nothing
        // is dropped, and the line is as it was.
        let line = states.disconnect();
        let (mut states, mut memory, dropped) = connected(line, 328, &mut game);
        assert!(dropped.is_empty());
        assert_eq!(states.line(), (&[1, 2, 3][..], Some(2)));
        assert!(!states.line.ended);

        // The game leaves the level and overwrites the mark: the line is empty at once,
        // and the next frame has the game drop its snapshots.
        game.flag = 1;
        assert!(frame(&mut states, &mut memory, &mut game).is_empty());
        assert_eq!(states.line(), (&[][..], None));
        assert!(states.line.ended);
        let no_state = "Cannot restore: no save state of this level".to_owned();
        assert_eq!(states.restore_state(&memory), Err(no_state));
        let dropped = frame(&mut states, &mut memory, &mut game);
        assert_eq!(dropped, ["drop 1", "drop 2", "drop 3"]);
        // The next save is the first save state of the next level.
        states.save_state(&memory, false).unwrap();
        assert_eq!(frame(&mut states, &mut memory, &mut game), ["save 1"]);
        assert_eq!(states.line(), (&[1][..], Some(1)));
        assert!(!states.line.ended);
        assert!(frame(&mut states, &mut memory, &mut game).is_empty());

        // Another game: its line is empty, and it drops every slot of the tools.
        let (states, _, dropped) = connected(states.disconnect(), 332, &mut game);
        assert_eq!(dropped.len(), 13);
        assert_eq!(states.line(), (&[][..], None));
        assert!(!states.line.ended);
    }

    #[test]
    fn where_a_save_and_a_restore_cannot_work() {
        let mut game = Running {
            flag: 1,
            ..Running::default()
        };
        let (mut states, mut memory, _) = connected(Line::default(), 328, &mut game);
        let (played, menus) = (Ok(Level::default()), Err("No level is loaded".to_owned()));
        let (unserved, none) = (Some(NOT_SYNCED.to_owned()), Some(NO_STATE.to_owned()));
        // In a level that is played a save works, and a restore once there is a save state.
        assert_eq!(states.cannot(&memory, &played), [None, none.clone()]);
        states.save_state(&memory, false).unwrap();
        frame(&mut states, &mut memory, &mut game);
        assert_eq!(states.cannot(&memory, &played), [None, None]);
        // Neither works outside a level or in the game's pause menu, where a restore
        // without a save state has that reason first.
        let nowhere = [unserved.clone(), unserved.clone()];
        assert_eq!(states.cannot(&memory, &menus), nowhere);
        game.paused = true;
        frame(&mut states, &mut memory, &mut game);
        assert_eq!(states.cannot(&memory, &played), nowhere);
        states.line = Line::default();
        assert_eq!(states.cannot(&memory, &played), [unserved, none]);
        // A level transition takes a restore and no save.
        game.paused = false;
        frame(&mut states, &mut memory, &mut game);
        states.save_state(&memory, false).unwrap();
        frame(&mut states, &mut memory, &mut game);
        let ending = Ok(Level {
            transition: 5,
            ..Level::default()
        });
        let reason = "Buzz is dying or the level is ending".to_owned();
        assert_eq!(states.cannot(&memory, &ending), [Some(reason), None]);
    }

    #[test]
    fn the_top_bar_names_the_way_out_of_a_save_without_memory() {
        assert_eq!(refused(NO_MEMORY, None), WAY_OUT);
        assert_eq!(refused(NOT_SYNCED, None), format!("Refused: {NOT_SYNCED}"));
    }

    #[test]
    fn a_press_waits_for_an_update_that_takes_long() {
        let mut game = Running {
            flag: 1,
            ..Running::default()
        };
        let (mut states, mut memory, _) = connected(Line::default(), 328, &mut game);
        states.save_state(&memory, false).unwrap();
        assert_eq!(frame(&mut states, &mut memory, &mut game), ["save 1"]);
        // The top bar's line, and how many requests the game has refused.
        let bar = |states: &SaveStates, memory: &Memory, game: &Running| {
            let reason = memory.refused.as_deref();
            (
                reason.map(|reason| refused(reason, Some(states))),
                game.refused,
            )
        };
        let waiting = |label: &str| format!("{label}: waiting for the game to finish its update");
        let at_once = Some(format!("Refused: {NOT_SYNCED}"));

        // While the agent finds no moment between two updates, every frame asks again for
        // the restore, and the top bar says that it waits. The game then serves it once.
        game.refusal = Some(NOT_SYNCED);
        states.restore_state(&memory).unwrap();
        for asked in 1..=3 {
            assert!(frame(&mut states, &mut memory, &mut game).is_empty());
            let line = (Some(waiting("Restore state")), asked);
            assert_eq!(bar(&states, &memory, &game), line);
        }
        game.refusal = None;
        assert_eq!(frame(&mut states, &mut memory, &mut game), ["restore 1"]);
        assert_eq!(bar(&states, &memory, &game), (None, 3));
        assert!(frame(&mut states, &mut memory, &mut game).is_empty());

        // The newest press is the one that waits. The frame after it has the request that
        // waited before once more, and no later one.
        game.refusal = Some(NOT_SYNCED);
        states.restore_state(&memory).unwrap();
        frame(&mut states, &mut memory, &mut game);
        states.save_state(&memory, true).unwrap();
        frame(&mut states, &mut memory, &mut game);
        assert_eq!(game.refused, 6);
        frame(&mut states, &mut memory, &mut game);
        let line = (Some(waiting("Save state")), 7);
        assert_eq!(bar(&states, &memory, &game), line);
        game.refusal = None;
        assert_eq!(frame(&mut states, &mut memory, &mut game), ["save 2"]);
        assert_eq!(states.line(), (&[1, 2][..], Some(2)));

        // When the limit has passed, the tool asks no more, and the top bar says what
        // happened and what to do. A game that runs again gets no request.
        game.refusal = Some(NOT_SYNCED);
        states.save_state(&memory, false).unwrap();
        frame(&mut states, &mut memory, &mut game);
        states.waits.as_mut().unwrap().1 = Instant::now();
        for _ in 0..2 {
            frame(&mut states, &mut memory, &mut game);
            let late = "Cannot save: the game ran no update for 30 seconds. Try again when it runs";
            assert_eq!(bar(&states, &memory, &game), (Some(late.into()), 9));
        }
        game.refusal = None;
        assert!(frame(&mut states, &mut memory, &mut game).is_empty());

        // In the game's pause menu, and where the shell finds no level that is played, the
        // refusal is the last word.
        (game.refusal, game.paused) = (Some(NOT_SYNCED), true);
        states.restore_state(&memory).unwrap();
        for _ in 0..2 {
            frame(&mut states, &mut memory, &mut game);
            assert_eq!(bar(&states, &memory, &game), (at_once.clone(), 10));
        }
        game.paused = false;
        states.restore_state(&memory).unwrap();
        states.wait_no_more();
        for _ in 0..2 {
            frame(&mut states, &mut memory, &mut game);
            assert_eq!(bar(&states, &memory, &game), (at_once.clone(), 11));
        }
    }
}
