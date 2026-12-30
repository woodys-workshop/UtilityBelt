//! The shadow boxes: a feature that runs at calls of the game's own code. While it is on,
//! the agent has redirected those calls to the handlers of this module. The app sends every
//! address.

#![deny(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)]

use std::mem;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use belt_features::shadow_boxes::{
    ACTIONS, Arrows, BUZZ_POSITION, CONTACT, Contact, FLOOR_CONTACT, FRAME_DELTA, FREE_SPRITES,
    Frame, Geometry, JUMP_STATE, LEVEL_DATA, LEVEL_DATA_END, LEVEL_FILE, Level, MESH_TABLE,
    Observer, PAUSED, PLATFORM_TABLE, Point, QUERY_BEST, QUERY_HIT, QUERY_ORIGIN, STATE_CONTACT,
    Sweep, TRANSITION, TRANSITION_TIMER, WALL_LISTS, released,
};
use belt_protocol::{Collision, ShadowBoxes};

use crate::memory::number;
use crate::{code, memory};

/// The feature's state behind its own lock: nothing while the feature is off, which is
/// while the calls are the game's own, so `set` alone makes it nothing. A request takes
/// the hook's lock first and this one second. A handler takes this one alone, for its own
/// work, and never holds it across the game's function of its call.
static BOXES: Mutex<Option<Boxes>> = Mutex::new(None);

/// The game's functions that the redirected calls go to, for the entries of those calls:
/// the flush of a frame's 3D queues, the sweep of a corner, the sweep of the wall segments,
/// the substep of a body, and Buzz's footing. `set` stores them before it redirects a
/// call, and nothing clears them: a thread can be inside an entry when the feature goes
/// off.
static FLUSH: AtomicU32 = AtomicU32::new(0);
static CORNER: AtomicU32 = AtomicU32::new(0);
static WALLS: AtomicU32 = AtomicU32::new(0);
static SUBSTEP: AtomicU32 = AtomicU32::new(0);
static FOOTING: AtomicU32 = AtomicU32::new(0);

/// Whether a substep of Buzz's first body is under way that began with the feature on.
/// While it is not, the handlers of the sweeps inside a substep pass without the lock: the
/// sweep of a corner runs some 16 times in an average update of Andy's House.
static OBSERVING: AtomicBool = AtomicBool::new(false);

/// The game's cdecl functions that the drawing calls: `Nu3D::Math::EulerToRotationMatrix`,
/// `Nu3D::Frustum::TestSphereAllPlanesAlt`, and `Renderer::Sprite::QueueSegment`, which
/// takes a corner, the way to the other end, and red, green and blue as four bytes each.
type Rotation = extern "C" fn(*const [i16; 3], *mut [[i16; 3]; 3]) -> *mut [[i16; 3]; 3];
type TestSphere = extern "C" fn(*const [f32; 3], f32) -> i32;
type QueueSegment = extern "C" fn(*const Point, *const Point, u32, u32, u32);

/// The feature while it is on.
struct Boxes {
    /// The request that switched the feature on, with the clearance, the `hide` and the
    /// `buffer_jump` of the last request.
    request: ShadowBoxes,
    /// What the drawing keeps from frame to frame.
    geometry: Geometry,
    arrows: Arrows,
    /// The game's tables of the meshes and of the platforms, as a frame reads them.
    meshes: [u8; MESH_TABLE],
    platforms: [u8; PLATFORM_TABLE],
    observer: Observer,
    /// The sweep of a corner that is under way, as its handler found it before the game's
    /// function ran.
    sweep: Option<Sweep>,
}

impl Boxes {
    /// The eight calls that the feature redirects, each with the game's function and the
    /// entry of its handler, or for off the other way round.
    fn calls(&self, on: bool) -> [(u32, u32, u32); 8] {
        let [draw, first, second, third, fourth, walls, substep, footing] = self.request.calls;
        // The four sweeps of a corner share an entry, which calls the function of the
        // first: the three others are redirected only where they go to that function.
        let shared = |(call, _)| ((call, first.1), corner());
        let calls = [
            (draw, flush()),
            (first, corner()),
            shared(second),
            shared(third),
            shared(fourth),
            (walls, self::walls()),
            (substep, self::substep()),
            (footing, self::footing()),
        ];
        calls.map(|((call, function), entry)| {
            if on {
                (call, function, entry)
            } else {
                (call, entry, function)
            }
        })
    }

    /// Queues the arrows of a frame, before the game flushes the frame's 3D queues: none
    /// where a part of what the game holds cannot be read, or a buffer finds no memory.
    fn draw(&mut self) -> Option<()> {
        let at = &self.request;
        let level = level(&at.collision, &mut self.meshes, &mut self.platforms)?;
        let frame = Frame {
            hit: self.observer.hit(),
            free: i32::from_le_bytes(number::<FREE_SPRITES>(at.free_sprites)?),
            paused: i16::from_le_bytes(number::<PAUSED>(at.paused)?) != 0,
            delta: i32::from_le_bytes(number::<FRAME_DELTA>(at.frame_delta)?),
            buzz: Point::read(&number::<BUZZ_POSITION>(at.buzz_position)?)?,
        };
        // SAFETY: the app sent these addresses as those of the game's functions of these
        // types, and `set` found a call to each in the game's code. They reach no call
        // that the feature redirects, so they run under the feature's lock.
        let test_sphere: TestSphere = unsafe { mem::transmute(at.test_sphere as usize) };
        let queue_segment: QueueSegment = unsafe { mem::transmute(at.queue_segment as usize) };
        let (read, rotate) = (memory::read_into, rotation(at.rotation));
        self.geometry
            .refresh(&level, at.clearance, at.hide, read, rotate);
        let in_view = |middle: [f32; 3], radius| test_sphere(&middle, radius);
        for arrow in self.arrows.choose(&self.geometry, &frame, in_view).ok()? {
            let [red, green, blue] = arrow.color().map(u32::from);
            for stroke in arrow.strokes() {
                queue_segment(&arrow.corner, &stroke, red, green, blue);
            }
        }
        Some(())
    }
}

/// What the game holds of its level for a frame of either feature, with its two tables
/// read into the buffers, or nothing where a part of it cannot be read.
pub fn level<'a>(
    at: &Collision,
    meshes: &'a mut [u8],
    platforms: &'a mut [u8],
) -> Option<Level<'a>> {
    if !memory::read_into(at.meshes, meshes) || !memory::read_into(at.platforms, platforms) {
        return None;
    }
    Some(Level {
        file: i32::from_le_bytes(number::<LEVEL_FILE>(at.level_file)?),
        transition: i16::from_le_bytes(number::<TRANSITION>(at.transition)?),
        transition_timer: i16::from_le_bytes(number::<TRANSITION_TIMER>(at.transition_timer)?),
        start: u32::from_le_bytes(number::<LEVEL_DATA>(at.level_data)?),
        end: u32::from_le_bytes(number::<LEVEL_DATA_END>(at.level_data_end)?),
        arena: at.arena,
        wall_lists: u32::from_le_bytes(number::<WALL_LISTS>(at.wall_lists)?),
        meshes,
        platforms,
    })
}

/// The game's function that makes the matrix of three angles, for a frame of either
/// feature.
pub fn rotation(address: u32) -> impl Fn([i16; 3]) -> [[i16; 3]; 3] {
    // SAFETY: the app sent this address as that of the game's function of this type, and
    // `set` found a call to it in the game's code. It reaches no call that a feature
    // redirects, so it runs under the feature's lock.
    let rotation: Rotation = unsafe { mem::transmute(address as usize) };
    move |angles| {
        let mut matrix = [[0; 3]; 3];
        rotation(&angles, &mut matrix);
        matrix
    }
}

/// The lock is never poisoned, because a panic ends the process.
fn lock() -> MutexGuard<'static, Option<Boxes>> {
    BOXES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Switches the shadow boxes on, gives shadow boxes that are on the clearance, the `hide`
/// and the `buffer_jump` of the request, or switches them off for `None`: the calls are
/// the game's own again. The caller holds the hook's lock.
pub fn set(request: Option<ShadowBoxes>) -> Result<(), String> {
    let mut boxes = lock();
    let Some(request) = request else {
        // Off also where a call cannot be given back: its handler passes through.
        let off = boxes.take();
        return off.map_or(Ok(()), |off| code::redirect(&off.calls(false)));
    };
    // The feature keeps its addresses while it is on, and nothing is written to the code.
    if let Some(on) = boxes.as_mut() {
        (on.request.clearance, on.request.hide) = (request.clearance, request.hide);
        on.request.buffer_jump = request.buffer_jump;
        return Ok(());
    }
    code::called(&[request.queue_segment, request.test_sphere, request.rotation])?;
    let on = Boxes {
        request,
        geometry: Geometry::default(),
        arrows: Arrows::default(),
        meshes: [0; MESH_TABLE],
        platforms: [0; PLATFORM_TABLE],
        observer: Observer::default(),
        sweep: None,
    };
    // Before a call is redirected: its handler can run at once.
    let [flush, corner, _, _, _, walls, substep, footing] = request.calls;
    let games = [
        (&FLUSH, flush),
        (&CORNER, corner),
        (&WALLS, walls),
        (&SUBSTEP, substep),
        (&FOOTING, footing),
    ];
    for (game, (_, function)) in games {
        game.store(function, Ordering::Relaxed);
    }
    code::redirect(&on.calls(true))?;
    *boxes = Some(on);
    Ok(())
}

/// Forgets the hit of the moment, whose arrow can be in the picture and whose update with
/// Jump let go can be the next: a restored save state has not had it. The caller holds the
/// hook's lock.
pub fn restored() {
    if let Some(boxes) = lock().as_mut() {
        boxes.arrows.forget(boxes.observer.hit());
    }
}

/// Runs before an update, when the tape's player has written the update's input, which
/// `played` says, or there is no player. After a hit, where the request asks for it and
/// no player has written, Jump is let go in the actions of the update if the game would
/// start no jump from it. Returns whether the update is such a one after a hit: its Jump
/// is this feature's, and the macros stay out of it. The caller holds the hook's lock.
pub fn before_update(played: bool) -> bool {
    let request = {
        let mut boxes = lock();
        let Some(boxes) = boxes.as_mut() else {
            return false;
        };
        // Asked before every update: a hit counts for the one update after it.
        if !boxes.arrows.new_hit() || !boxes.request.buffer_jump || played {
            return false;
        }
        boxes.request
    };
    if let Some(actions) = number::<ACTIONS>(request.actions)
        && let Some(state) = number::<JUMP_STATE>(request.jump_state)
        && let Some(actions) = released(u16::from_le_bytes(actions), i16::from_le_bytes(state))
    {
        memory::write(request.actions, &actions.to_le_bytes());
    }
    true
}

code::entry!(flush, FLUSH, before_flush, after_flush);

/// Runs on the game thread before the game's call that flushes the 3D queues of a frame:
/// in gameplay, in the game's own pause and in the level select.
extern "C" fn before_flush(_arguments: *const u32) {
    if let Some(boxes) = lock().as_mut() {
        boxes.draw();
    }
}

/// Nothing follows the flush.
extern "C" fn after_flush(_arguments: *const u32, _result: u32) {}

// The observer of the hits hears of seven calls of Buzz's collision. Each part of a
// handler looks at the feature anew, so the feature can go off and on inside an update: a
// substep that began before an off tells nothing after it.

code::entry!(corner, CORNER, before_corner, after_corner);
code::entry!(walls, WALLS, before_walls, after_walls);
code::entry!(substep, SUBSTEP, before_substep, after_substep);
code::entry!(footing, FOOTING, before_footing, after_footing);

/// The bytes at an offset of what an argument of a call points to, which is a frame of the
/// game thread's stack, or nothing where they cannot be read.
fn frame<const N: usize>(address: u32, offset: u32) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    memory::read_frame(address.wrapping_add(offset), &mut bytes).then_some(bytes)
}

/// A point of such a frame.
fn point(address: u32, offset: u32) -> Option<Point> {
    Point::read(&frame::<{ size_of::<Point>() }>(address, offset)?)
}

/// The contact in the bytes of a read.
fn contact(bytes: Option<[u8; CONTACT]>) -> Option<Contact> {
    Contact::read(&bytes?)
}

/// The sweep of a corner from the arguments of its call: the two ends of the sphere's
/// way, the query and the radius.
fn sweep(arguments: *const u32) -> Option<Sweep> {
    let [start, end, query, radius] = code::arguments(arguments);
    Some(Sweep {
        query,
        start: point(start, 0)?,
        end: point(end, 0)?,
        radius: radius as i32,
        best: i32::from_le_bytes(frame(query, QUERY_BEST)?),
    })
}

/// Runs before each of the game's four sweeps of a corner of a face. The game's function
/// shifts the ends of the sweep in place and writes to its argument slots, so the second
/// part gets the sweep from here.
extern "C" fn before_corner(arguments: *const u32) {
    if OBSERVING.load(Ordering::Relaxed)
        && let Some(boxes) = lock().as_mut()
    {
        boxes.sweep = sweep(arguments);
    }
}

/// Runs after the sweep of a corner. A sweep that misses, as most do, tells nothing.
extern "C" fn after_corner(_arguments: *const u32, result: u32) {
    if result == 1
        && OBSERVING.load(Ordering::Relaxed)
        && let Some(boxes) = lock().as_mut()
        && let Some(sweep) = boxes.sweep.take()
        && let Some(origin) = point(sweep.query, QUERY_ORIGIN)
        && let Some(best) = frame(sweep.query, QUERY_BEST)
    {
        let best = i32::from_le_bytes(best);
        boxes.observer.corner(&sweep, result, origin, best);
    }
}

/// Nothing precedes the sweep of the wall segments.
extern "C" fn before_walls(_arguments: *const u32) {}

/// Runs after the game's sweep of the wall segments, which leaves its arguments as they
/// are: the first is the query.
extern "C" fn after_walls(arguments: *const u32, result: u32) {
    let [query] = code::arguments(arguments);
    if OBSERVING.load(Ordering::Relaxed)
        && let Some(boxes) = lock().as_mut()
        && let Some(best) = frame(query, QUERY_BEST)
        && let Some(hit) = contact(frame(query, QUERY_HIT))
    {
        let best = i32::from_le_bytes(best);
        boxes.observer.walls(query, result, best, hit);
    }
}

/// Runs before the game's substep of a body, whose fourth argument is the address of the
/// body's collision state.
extern "C" fn before_substep(arguments: *const u32) {
    let [_, _, _, state] = code::arguments(arguments);
    if let Some(boxes) = lock().as_mut() {
        let first = state == boxes.request.collision_state;
        boxes.observer.substep_starts(first);
        OBSERVING.store(first, Ordering::Relaxed);
    }
}

/// Runs after the substep. A collision state that cannot be read holds no floor.
extern "C" fn after_substep(_arguments: *const u32, result: u32) {
    if OBSERVING.swap(false, Ordering::Relaxed)
        && let Some(boxes) = lock().as_mut()
    {
        let state = boxes.request.collision_state.wrapping_add(STATE_CONTACT);
        let state = contact(number(state)).unwrap_or_default();
        boxes.observer.substep_ends(result, state);
    }
}

/// Runs before the game works out Buzz's footing, which runs the substeps of an update.
extern "C" fn before_footing(_arguments: *const u32) {
    if let Some(boxes) = lock().as_mut() {
        boxes.observer.footing_starts();
    }
}

/// Runs after Buzz's footing. A floor contact that cannot be read is none.
extern "C" fn after_footing(_arguments: *const u32, _result: u32) {
    if let Some(boxes) = lock().as_mut() {
        let contact = number::<FLOOR_CONTACT>(boxes.request.floor_contact);
        let contact = contact.map_or(0, u16::from_le_bytes);
        boxes.observer.footing_ends(contact);
    }
}
