//! Requests and replies between the app and the agent, and their framing.
//!
//! The app sends one request and reads one reply. A message on the wire is a 32-bit
//! little-endian length followed by the message encoded with `postcard`.

use std::io::{self, ErrorKind, Read, Write};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Goes up with every change of the requests and replies, also when one is only added: an
/// agent that does not know a request can only close the connection. `Request::Hello` and
/// `Reply::Error` report a mismatch, so their encoding must stay the same in every version.
pub const VERSION: u32 = 1;

/// How the agent's answer to a `Hello` of another version begins, in every version.
pub const OTHER_VERSION: &str = "the agent has protocol version";

/// The agent's refusal of a `Save` or a `Restore` that it cannot run between two updates,
/// and of a `Save` that finds no memory. The app knows the two refusals by these texts.
pub const NOT_SYNCED: &str = "a save state needs the hook and running gameplay";
pub const NO_MEMORY: &str = "no memory for a save state";

/// What a binary says of its build: the version of the workspace, and behind it the commit
/// with its date where `cargo xtask dist` built the binary.
pub const BUILD: &str = match option_env!("UTILITYBELT_BUILD") {
    Some(build) => build,
    None => concat!(env!("CARGO_PKG_VERSION"), " (development build)"),
};

/// The agent listens on 127.0.0.1 at this port, or at the one in the environment variable
/// `PORT_VARIABLE`.
pub const DEFAULT_PORT: u16 = 21720;
pub const PORT_VARIABLE: &str = "UTILITYBELT_PORT";

/// The largest encoded message, not counting its length prefix.
pub const MAX_MESSAGE_SIZE: usize = 16 * 1024 * 1024;

/// The most bytes of records that fit into a `Reply::Tape`: the rest of that reply takes up
/// to 16 bytes of its message.
pub const MAX_TAPE_SIZE: usize = MAX_MESSAGE_SIZE - 16;

/// The most events of one `Reply::Random`: one less than the agent's ring holds.
pub const MAX_RANDOM_EVENTS: usize = 0xFFFF;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    /// The first request of a connection. Answered with `Reply::Identity`.
    Hello {
        version: u32,
    },
    /// Answered with `Reply::About`, at once: the request does not wait for an update.
    About,
    /// Each key is a Windows virtual-key code, and the range is an address and a length of
    /// 32 bytes at the most. Answered with `Reply::Keys`, at once: the request does not
    /// wait for an update. The agent watches these keys and the bits of this range until
    /// a request names others or the connection closes.
    Keys {
        keys: Vec<u8>,
        range: Option<(u32, u32)>,
    },
    /// Each range is an address and a length. Answered with `Reply::Data`.
    Read {
        ranges: Vec<(u32, u32)>,
    },
    /// Each range is an address and its bytes. The agent writes them together, between the
    /// same two updates when the request is synchronised, or none of them if one cannot be
    /// written. With `freeze`, it also rewrites them before every update.
    Write {
        ranges: Vec<(u32, Vec<u8>)>,
        freeze: bool,
    },
    Unfreeze {
        address: u32,
    },
    /// Installs the hook on the game's one call to the function at `main_loop`.
    SetHook {
        main_loop: u32,
    },
    SetMode(Mode),
    /// Takes a snapshot into a slot: copies the ranges, every allocated block of the heap
    /// with this handle and the 256 KiB below the game's stack pointer at the hooked call,
    /// then writes the bytes of `mark` at its address. The slot also keeps what the macros
    /// that are on keep between updates. Only between two updates. The snapshots whose mark
    /// is not in place are dropped first.
    Save {
        slot: u8,
        ranges: Vec<(u32, u32)>,
        heap: u32,
        mark: (u32, Vec<u8>),
    },
    /// Writes the snapshot of a slot back, its copy of the stack only where the hooked call
    /// has the stack pointer of the save, and gives the macros that are on what the slot
    /// keeps for them. Only between two updates, and only while the mark is in place and
    /// the heap has the blocks of the snapshot.
    Restore {
        slot: u8,
    },
    /// Frees the snapshot of a slot. Answered at once.
    Drop {
        slot: u8,
    },
    /// Before every update, appends the bytes of these ranges to the recorder's buffer as one
    /// record, until the connection closes. `Tape` takes the records out. No ranges end the
    /// recorder.
    Record {
        ranges: Vec<(u32, u32)>,
    },
    /// Before every update, writes the next record to these ranges. A record is the bytes of
    /// all ranges, one after the other. The game is held after the update of the last
    /// record. No records end the player.
    Play {
        ranges: Vec<(u32, u32)>,
        records: Vec<u8>,
    },
    /// Takes the recorded records out. Answered with `Reply::Tape`, at once.
    Tape,
    /// Each place is an address in the executable's code and the bytes that it holds while
    /// an update runs that is not presented. Every `every`th update is presented, none for
    /// 0, and so are the last two before a hold. No places end the fast-forward. The agent
    /// refuses a place that shares a byte with an instruction or with the call of a
    /// `RandomLog` whose jumps the code can hold.
    FastForward {
        places: Vec<(u32, Vec<u8>)>,
        every: u32,
    },
    /// Each place is an address in the executable's code and the bytes that it holds while
    /// an update runs, in every update, until the connection closes or a later `Patch`
    /// names other places. No places end the patch. The agent refuses a place that shares
    /// a byte with an instruction or with the call of a `RandomLog` whose jumps the code
    /// can hold.
    Patch {
        places: Vec<(u32, Vec<u8>)>,
    },
    /// Calls the game's function at this address before every update, with these arguments
    /// on the stack, until the connection closes or a later `Dot` names another call. The
    /// function is cdecl, so one that takes fewer arguments ignores the rest. The app's dot
    /// is the sprite that such a call queues. The agent refuses an address that the game's
    /// code does not call. Without the hook nothing makes the call.
    Dot {
        function: u32,
        arguments: [u32; 9],
    },
    /// Marks the shadow boxes of the level in the game's picture until the connection
    /// closes or `None` ends it. Meanwhile calls of the game's code go to the agent, which
    /// refuses a request with a call that is not the game's own. A later request gives the
    /// shadow boxes its clearance, its `hide` and its `buffer_jump` alone.
    ShadowBoxes(Option<ShadowBoxes>),
    /// Draws the collision view in the game's picture until the connection closes or
    /// `None` ends it: for each part that is on, what Buzz collides with in the place of
    /// what the game draws, or over it. Meanwhile calls of the game's code go to the
    /// agent, which refuses a request with a call that is not the game's own. A later
    /// request gives the view its parts alone, and one without a part ends it.
    CollisionView(Option<CollisionView>),
    /// Presses and lets go of buttons and of directions for the player before every update,
    /// by the macros that are on, until the connection closes or `None` ends it. A later
    /// request gives the macros what it has, and they forget what they kept between
    /// updates. Without the hook nothing runs before an update.
    Macros(Option<Macros>),
    /// Logs every write of one global of the game, which the app knows as the random
    /// cursor, until the connection closes or `None` ends it. Meanwhile the start of each
    /// instruction of the request is a jump to code of the agent, and the call of the
    /// request goes to the agent. The agent refuses a request as a whole: for an
    /// instruction that does not write the global by its address or shares a byte with
    /// another, with the call or with a place of `Patch` or of `FastForward`, for a call
    /// that is not the game's own, for a log that is on, and for another request than
    /// that of the first log of this game: the agent makes its code once. Answered with
    /// `Reply::RandomLog`. Without the hook nothing marks the updates. `None` is
    /// answered with `Reply::Done`, also where no log is on: it takes back the jumps
    /// that the game's code holds, those among them that an earlier end could not take
    /// back, and the events that nobody has taken out stay for one more `RandomEvents`.
    RandomLog(Option<RandomLog>),
    /// Takes the logged events out. Answered with `Reply::Random`, at once.
    RandomEvents,
}

/// What the agent needs of the game for the log of the writes of a global. Each address
/// is that of the connected executable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RandomLog {
    /// The global, of four bytes.
    pub cursor: u32,
    /// The instructions of the game's code that write the global, 1 to 1,024:
    /// the address, the length, and where it is known the count of bytes from the stack
    /// pointer at the instruction to the return address of the function that holds it,
    /// a multiple of 4 up to 1,156. The game thread alone runs these instructions.
    pub writes: Vec<(u32, u8, Option<u32>)>,
    /// The direct call whose first argument the events name as the actor: the agent
    /// redirects it while the log is on, as a feature redirects its calls.
    pub actor_call: u32,
    /// Three words of the game's stack that each event of an update has, as offsets
    /// from the stack pointer at the hooked call, each a multiple of 4 from -1,024 to
    /// -4.
    pub phase_slots: [i32; 3],
}

/// What the agent needs of the game for the macros. Each address is that of the connected
/// executable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Macros {
    /// The macros that are on, by the bits that the crate `belt-features` has for them.
    pub on: u16,
    /// Globals, by what they hold: the actions of an update, the gameplay input, the frame
    /// delta, Buzz's actor, his action state, the Y of his jump start, whether that Y is
    /// valid, and the demo mode.
    pub actions: u32,
    pub gameplay_input: u32,
    pub frame_delta: u32,
    pub buzz: u32,
    pub action_state: u32,
    pub jump_start: u32,
    pub jump_start_valid: u32,
    pub demo: u32,
    /// And for the wiggle: the Rocket Boots timer, the stick's count, which the agent
    /// writes, its two axes, which it writes for the circle jump, and the camera's orbit
    /// yaw.
    pub rocket_boots: u32,
    pub stick_count: u32,
    pub stick: (u32, u32),
    pub orbit_yaw: u32,
    /// And for the two macros of a pole: the pole state, the jump cooldown, the pole
    /// record offset, whether Buzz is knocked back, and where the game's code has the
    /// address of its pointer to the record of the level's poles, in the instruction
    /// that loads the pointer, as for the collision view.
    pub pole_state: u32,
    pub jump_cooldown: u32,
    pub pole_offset: u32,
    pub knocked_back: u32,
    pub poles: u32,
    /// And for the dodge on a zipline: the zipline state, Buzz's distance along the line
    /// that he rides, its length and its direction, and the game's table of the particles.
    pub zipline_state: u32,
    pub zipline_distance: u32,
    pub zipline_length: u32,
    pub zipline_direction: u32,
    pub particle_table: u32,
    /// And for the spin, beside that table: the spin timer, the spin charge, and the
    /// game's table of its actors.
    pub spin_timer: u32,
    pub spin_charge: u32,
    pub actor_table: u32,
}

/// What the agent needs of the game for the shadow boxes. Each address is that of the
/// connected executable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShadowBoxes {
    /// A wall corner is marked while it is farther than this from every floor, in units.
    pub clearance: u32,
    /// Whether the corners that Buzz cannot use are left out.
    pub hide: bool,
    /// Whether Jump is let go in the update after a hit, where the game starts no jump
    /// from Jump held down: an update in which no record of a `Play` is the input.
    pub buffer_jump: bool,
    /// The calls that the agent redirects while the feature is on, each as the address of
    /// the call instruction and of the function that the game calls there: the flush of
    /// the frame's 3D queues, the four sweeps of a corner, the sweep of the wall segments,
    /// the substep of Buzz's body, and Buzz's footing.
    pub calls: [(u32, u32); 8],
    /// Functions that the agent calls: the one that queues a line segment, the test of a
    /// sphere against the view, and the one that makes a rotation matrix of three angles.
    pub queue_segment: u32,
    pub test_sphere: u32,
    pub rotation: u32,
    /// Globals, by what they hold: the collision of the level, the count of free 3D
    /// sprites, the game's own pause, the frame delta, Buzz's position, his floor contact,
    /// and the collision state of his body.
    pub collision: Collision,
    pub free_sprites: u32,
    pub paused: u32,
    pub frame_delta: u32,
    pub buzz_position: u32,
    pub floor_contact: u32,
    pub collision_state: u32,
    /// The actions of an update, and Buzz's jump state.
    pub actions: u32,
    pub jump_state: u32,
}

/// Where the game has the collision of its level, for both features: globals, by what
/// they hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Collision {
    /// The table of the collision meshes and that of the platforms, the number of the
    /// level file, the pointers to the start and to the end of the level's collision
    /// data, the pointer to the newest list of its wall segments, and the arena of the
    /// level data as its address and its length.
    pub meshes: u32,
    pub platforms: u32,
    pub level_file: u32,
    pub level_data: u32,
    pub level_data_end: u32,
    pub wall_lists: u32,
    pub arena: (u32, u32),
    /// The level transition and its timer.
    pub transition: u32,
    pub transition_timer: u32,
}

/// What the agent needs of the game for the collision view. Each address is that of the
/// connected executable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollisionView {
    /// The parts, in this order: the level's collision faces and its infinite walls in
    /// the place of the level's own geometry, with the volumes of what Buzz can hold on
    /// to, the fluids and the air streams, and the collision volumes of the actors, of
    /// Buzz, of the pickups, of the particles that the game tests against Buzz, and of
    /// the scenery, which is what the game's code tests against him by itself: at a
    /// place of a level, at a boss or at what an enemy shoots.
    pub parts: [Part; 6],
    /// The calls of a frame's drawing that the agent redirects while a part is on, each
    /// as the address of the call instruction and of the function that the game calls
    /// there: the walk of the level's scene, the queueing of the actors, the queueing of
    /// a coin's sprite, the drawing of the 2D sprites, the two with which the walk queues
    /// a part of the scene, and the two that queue the sprite of a particle, of one that
    /// faces the camera and of one that lies flat.
    pub calls: [(u32, u32); 8],
    /// Functions that the agent calls: the clear of the picture, the switch of the
    /// level's fog, the one that draws a list of vertices, those that set the world
    /// transform, the render state and the texture, and the one that makes a rotation
    /// matrix of three angles.
    pub clear: u32,
    pub fog: u32,
    pub draw: u32,
    pub world_transform: u32,
    pub render_state: u32,
    pub bind_texture: u32,
    pub rotation: u32,
    /// Globals, by what they hold: whether the game renders in software, the place of its
    /// camera, and the collision of the level.
    pub software: u32,
    pub camera: u32,
    pub collision: Collision,
    /// Where the game's code has the address of its pointer to the record of the level's
    /// swings, in the instruction that loads the pointer: ten executables have the
    /// pointers to a level's records in a table that their symbols lack. The pointers to
    /// the records of the poles and of the ziplines follow that of the swings.
    pub swings: u32,
    /// For the volumes: the table of the actors, Buzz's actor, which starts with his
    /// position, the table of the pickups, the pointer to the scene, whose links have the
    /// models of the pickups, the table of the particles, and Buzz's spin timer, his spin
    /// charge and his stomp timer.
    pub actor_table: u32,
    pub buzz_actor: u32,
    pub pickup_table: u32,
    pub scene: u32,
    pub particle_table: u32,
    pub spin_timer: u32,
    pub spin_charge: u32,
    pub stomp_timer: u32,
    /// The calls of the game's distance test that the agent redirects with those of a
    /// frame, in an update, each as the address of the call instruction, in the order of
    /// the names that the crate `belt-features` has for them, and the function that they
    /// all go to. And the bits of the destroyed cannons of Al's Penthouse.
    pub tests: [u32; 12],
    pub within: u32,
    pub destroyed: u32,
    /// For the level: the height of the water of Al's Penthouse, which the level's code
    /// holds. And what says whether an air stream runs. In the code of Elevator Hop the
    /// strength of the fan, the bits of the two switches and the strength of the blower.
    /// For Airport Infiltration the strength of the engines in its code, whether the
    /// sector of the engines is visible, and the sector of the frame.
    pub water: u32,
    pub fans: [u32; 6],
}

/// A part of the collision view: off, in the place of the game's own picture of its things,
/// which the view hides, or over that picture. The level is off or in the place of its
/// picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Part {
    Off,
    InPlace,
    Over,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Run,
    Hold,
    /// Updates left before holding.
    Step(u32),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reply {
    Identity(Identity),
    /// One entry per requested range, `None` where the range could not be read.
    Data {
        status: Status,
        ranges: Vec<Option<Vec<u8>>>,
    },
    Done(Status),
    Error(String),
    /// One entry per requested key: whether it is down, and whether it was pressed since
    /// the reply before, while the game's window had the focus. `focused` says whether the
    /// foreground window belongs to the game's process. `raised` has the bits of the
    /// requested range that went from 0 to 1 since the reply before, whatever window had
    /// the focus, where a bit is 0 once two looks in a row have read it so. It is empty
    /// without a range. The first reply for other keys or another range than the request
    /// before names no press and no raised bit.
    Keys {
        focused: bool,
        down: Vec<bool>,
        pressed: Vec<bool>,
        raised: Vec<u8>,
    },
    /// The records since the `Tape` before. `first` is the number of the first of them: a
    /// record has the count of updates that its update makes. `playing` is the index of the
    /// player's record that the next update gets, or nothing while no player runs.
    Tape {
        first: u32,
        playing: Option<u32>,
        records: Vec<u8>,
    },
    About(About),
    /// The log of the writes is on. Each pair is an address and a length in the agent's
    /// memory: the code that the agent made for the instructions of the request, which
    /// is one stub and behind it a trampoline for each instruction in the order of the
    /// request, the variables that this code reads and writes, and the ring of the
    /// events that it appends to.
    RandomLog {
        status: Status,
        code: (u32, u32),
        variables: (u32, u32),
        ring: (u32, u32),
    },
    /// The events since the `RandomEvents` before, the oldest first, `MAX_RANDOM_EVENTS`
    /// at the most, and before them the count of the events that the agent could not
    /// deliver: its ring had them no more, or they found no memory. The events of a
    /// reply that the agent answered with `Reply::Error` are lost without a count.
    Random {
        lost: u32,
        events: Vec<RandomEvent>,
    },
}

/// An event of the log of the writes of a global.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RandomEvent {
    /// Before an update: the count of updates that it makes, the global, and the ID of
    /// the thread that runs the update.
    Update {
        number: u32,
        cursor: u32,
        thread: u32,
    },
    /// When that update has run. An update that the log went on or off in has none.
    Updated {
        number: u32,
        cursor: u32,
        thread: u32,
    },
    /// A write of the global by an instruction of the request.
    Write(RandomWrite),
}

/// What an event has of a write of the global. `update` is the update under way whose
/// `Update` the log has, or 0. `at` is the address of the instruction. `before` and
/// `after` are the global before and after the instruction. `caller` is the stack word
/// at the depth that the request has for the instruction, or 0 without one. `slots` are
/// the three stack words of the request, and zeros where `update` is 0. `actor` is the
/// first argument of the last call of the request's `actor_call` in the update that
/// runs, or 0. `thread` is the ID of the thread that ran the instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RandomWrite {
    pub update: u32,
    pub at: u32,
    pub before: u32,
    pub after: u32,
    pub caller: u32,
    pub slots: [u32; 3],
    pub actor: u32,
    pub thread: u32,
}

/// The game's process and its executable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub version: u32,
    pub pid: u32,
    pub exe_path: String,
    pub exe_sha256: [u8; 32],
    pub image_base: u32,
    pub image_size: u32,
}

/// What the agent says of itself and of what is loaded into the game's process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    /// The agent's build, as `BUILD` has it.
    pub build: String,
    /// The modules of the process whose files are in the folder of the executable or below
    /// it, without the executable: each as its path from that folder, with the SHA-256 of
    /// its file where the agent could read it.
    pub modules: Vec<(String, Option<[u8; 32]>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    /// The request ran on the game thread between two updates.
    pub synced: bool,
    pub hooked: bool,
    /// Updates counted by the hook.
    pub updates: u32,
    pub mode: Mode,
}

/// Writes one message with a single write call.
pub fn write_message(writer: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    let size = postcard::experimental::serialized_size(message).map_err(io::Error::other)?;
    check_size(size)?;
    // Allocated once, at its size: the agent must not end the game for a message that
    // finds no memory.
    let mut frame = Vec::new();
    frame.try_reserve_exact(4 + size)?;
    frame.extend_from_slice(&(size as u32).to_le_bytes());
    frame.resize(4 + size, 0);
    postcard::to_slice(message, &mut frame[4..]).map_err(io::Error::other)?;
    writer.write_all(&frame)
}

pub fn read_message<T: DeserializeOwned>(reader: &mut impl Read) -> io::Result<T> {
    let mut size = [0; 4];
    reader.read_exact(&mut size)?;
    let size = u32::from_le_bytes(size) as usize;
    check_size(size)?;
    // The agent must not end the game for a message that finds no memory.
    let mut message = Vec::new();
    message.try_reserve_exact(size)?;
    message.resize(size, 0);
    reader.read_exact(&mut message)?;
    postcard::from_bytes(&message).map_err(|error| io::Error::new(ErrorKind::InvalidData, error))
}

fn check_size(size: usize) -> io::Result<()> {
    if size > MAX_MESSAGE_SIZE {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "message exceeds 16 MiB",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two messages that report a version mismatch, which every version encodes this way.
    #[test]
    fn mismatch_frames() {
        let mut frames = Vec::new();
        write_message(&mut frames, &Request::Hello { version: 1 }).unwrap();
        write_message(&mut frames, &Reply::Error("no".into())).unwrap();
        assert_eq!(frames, [2, 0, 0, 0, 0, 1, 4, 0, 0, 0, 3, 2, b'n', b'o']);
    }

    #[test]
    fn round_trip() {
        let requests = [
            Request::Write {
                ranges: vec![(0x009F_5FFC, vec![1, 0, 0, 0]), (0x0052_F38C, vec![2])],
                freeze: true,
            },
            Request::Keys {
                keys: vec![0x76, 0x20],
                range: Some((0x0052_9CF0, 8)),
            },
            Request::Dot {
                function: 0x004B_8CC0,
                arguments: [1.0_f32.to_bits(), 0, 0, 0, 0, 0, 0, 0xFF00_FF00, 0xC40],
            },
            Request::Restore { slot: 11 },
            Request::Play {
                ranges: vec![(0x0088_279C, 2), (0x0052_F2D4, 4)],
                records: vec![0x10, 0, 1, 0, 0, 0],
            },
            Request::Tape,
            Request::FastForward {
                places: vec![(0x0044_1900, vec![0])],
                every: 4,
            },
            Request::Patch {
                places: vec![(0x0048_5269, vec![0xEB, 0x10]), (0x0048_64A8, vec![0xEB])],
            },
            Request::ShadowBoxes(None),
            Request::CollisionView(None),
            Request::About,
            Request::Macros(None),
            Request::RandomLog(Some(RandomLog {
                cursor: 0x0052_ADAC,
                writes: vec![(0x0040_7811, 6, Some(84)), (0x0048_E965, 10, None)],
                actor_call: 0x0040_891B,
                phase_slots: [-16, -20, -24],
            })),
            Request::RandomLog(None),
            Request::RandomEvents,
        ];
        let status = Status {
            synced: true,
            hooked: true,
            updates: 300,
            mode: Mode::Step(2),
        };
        let replies = [
            Reply::Data {
                status,
                ranges: vec![Some(vec![0x4D, 0x5A]), None],
            },
            Reply::Keys {
                focused: true,
                down: vec![true, false],
                pressed: vec![false, true],
                raised: vec![0x20, 0, 0, 0, 0x04, 0, 0, 0],
            },
            Reply::Tape {
                first: 301,
                playing: Some(2),
                records: vec![0x10, 0, 1, 0, 0, 0],
            },
            Reply::About(About {
                build: BUILD.into(),
                modules: vec![
                    ("DSOUND.dll".into(), Some([7; 32])),
                    ("scripts\\Fix.asi".into(), None),
                ],
            }),
            Reply::RandomLog {
                status,
                code: (0x0B2F_0000, 18_312),
                variables: (0x1002_0000, 1_064),
                ring: (0x0C40_0000, 0x28_0000),
            },
            Reply::Random {
                lost: 3,
                events: vec![
                    RandomEvent::Update {
                        number: 301,
                        cursor: 0x0084_C3E0,
                        thread: 0x0124,
                    },
                    RandomEvent::Write(RandomWrite {
                        update: 301,
                        at: 0x0040_7811,
                        before: 0x0084_C3E0,
                        after: 0x0084_C3E1,
                        caller: 0x0040_8920,
                        slots: [0x0049_E158, 0, 0x3D],
                        actor: 0x0052_DC40,
                        thread: 0x0124,
                    }),
                    RandomEvent::Updated {
                        number: 301,
                        cursor: 0x0084_C3E1,
                        thread: 0x0124,
                    },
                ],
            },
        ];

        let mut stream = Vec::new();
        for request in &requests {
            write_message(&mut stream, request).unwrap();
        }
        for reply in &replies {
            write_message(&mut stream, reply).unwrap();
        }

        let mut stream = stream.as_slice();
        for request in requests {
            assert_eq!(read_message::<Request>(&mut stream).unwrap(), request);
        }
        for reply in replies {
            assert_eq!(read_message::<Reply>(&mut stream).unwrap(), reply);
        }
        assert!(stream.is_empty());
    }

    #[test]
    fn tape_limit() {
        // The longest that each part of the reply beside the records can be.
        let reply = |size| Reply::Tape {
            first: u32::MAX,
            playing: Some(u32::MAX),
            records: vec![0; size],
        };
        let mut stream = Vec::new();
        write_message(&mut stream, &reply(MAX_TAPE_SIZE)).unwrap();
        assert_eq!(stream.len(), 4 + MAX_MESSAGE_SIZE);
        assert!(write_message(&mut stream, &reply(MAX_TAPE_SIZE + 1)).is_err());
    }

    #[test]
    fn random_limit() {
        // The most events, each as long as an event can be.
        let event = RandomEvent::Write(RandomWrite {
            update: u32::MAX,
            at: u32::MAX,
            before: u32::MAX,
            after: u32::MAX,
            caller: u32::MAX,
            slots: [u32::MAX; 3],
            actor: u32::MAX,
            thread: u32::MAX,
        });
        let reply = Reply::Random {
            lost: u32::MAX,
            events: vec![event; MAX_RANDOM_EVENTS],
        };
        let mut stream = Vec::new();
        write_message(&mut stream, &reply).unwrap();
        // An event is its kind and ten numbers of up to five bytes: the reply fits a
        // quarter of the largest message.
        assert_eq!(stream.len(), 4 + 9 + 51 * MAX_RANDOM_EVENTS);
        assert!(stream.len() < MAX_MESSAGE_SIZE / 4);
    }

    #[test]
    fn size_limit() {
        // Only the length: the limit is checked before the message is read.
        let frame = (MAX_MESSAGE_SIZE as u32 + 1).to_le_bytes();
        let error = read_message::<Request>(&mut frame.as_slice()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);

        let reply = Reply::Error("x".repeat(MAX_MESSAGE_SIZE));
        let mut stream = Vec::new();
        assert!(write_message(&mut stream, &reply).is_err());
        assert!(stream.is_empty());
    }
}
