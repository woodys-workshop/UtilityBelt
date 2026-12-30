//! The collision view: a feature that runs at calls of the game's own code, inside a
//! frame's drawing. While a part of it is on, the agent has redirected those calls to the
//! handlers of this module, which have the game draw what Buzz collides with in the place
//! of what it draws itself, or over it. One handler runs in the update, at the calls of
//! the game's distance test: it copies what the game tests against Buzz's position there,
//! for the frame of that update. The app sends every address.

#![deny(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)]

mod volumes;

use std::mem;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use belt_features::collision_view::hazards::{BIT, Call, Calls, PLACE, TESTS};
use belt_features::collision_view::level::{BACKGROUND, CAMERA, Faces, Sources};
use belt_features::collision_view::{FORMAT, SOFTWARE, Vertex};
use belt_features::shadow_boxes::{LEVEL_FILE, MESH_TABLE, PLATFORM_TABLE};
use belt_protocol::{CollisionView, Part};

use self::volumes::{
    Volumes, after_actors, after_coin, after_part, before_actors, before_coin, before_part,
    before_particle,
};
use crate::memory::number;
use crate::shadow_boxes::{level, rotation};
use crate::{code, memory};

/// The feature's state behind its own lock: nothing while the view is off, which is while
/// the calls are the game's own, so `set` alone makes it nothing. A request takes the
/// hook's lock first and this one second. A handler takes this one alone, for its own
/// work, and never holds it across the game's function of its call.
static VIEW: Mutex<Option<View>> = Mutex::new(None);

/// The game's functions that the redirected calls go to, for the entries of those calls:
/// the walk of the level's scene, the queueing of the actors, the queueing of a coin's
/// sprite, the drawing of a frame's 2D sprites, the queueing of a part of the scene where
/// the walk goes through the portals and where it goes over the cells, and the queueing
/// of a particle's sprite that faces the camera and of one that lies flat. And the game's
/// distance test, which the calls of an update go to. `set` stores them before it
/// redirects a call, and nothing clears them: a thread can be inside an entry when the
/// view goes off.
static WORLD: AtomicU32 = AtomicU32::new(0);
static ACTORS: AtomicU32 = AtomicU32::new(0);
static COIN: AtomicU32 = AtomicU32::new(0);
static SPRITES: AtomicU32 = AtomicU32::new(0);
static PORTALS: AtomicU32 = AtomicU32::new(0);
static CELLS: AtomicU32 = AtomicU32::new(0);
static PARTICLE: AtomicU32 = AtomicU32::new(0);
static FLAT: AtomicU32 = AtomicU32::new(0);
static TEST: AtomicU32 = AtomicU32::new(0);

/// The game's cdecl functions that the handlers call: `Renderer::ClearScreen`, which takes
/// a color and what to clear, `Renderer::SetFogEnable`, which takes whether the level's
/// fog is on, `DrawingDevice::DrawPrimitive`, which takes the kind of the primitives, the
/// format of the vertices, the vertices, their count and flags,
/// `DrawingDevice::SetWorldTransform`, `Renderer::InitRenderState` and
/// `Renderer::BindTexture`.
type Clear = extern "C" fn(u32, u32);
type Fog = extern "C" fn(i32);
type DrawPrimitive = extern "C" fn(u32, u32, *const Vertex, u32, u32) -> i32;
type WorldTransform = extern "C" fn(*const [f32; 16]) -> i32;
type RenderState = extern "C" fn(u32);
type BindTexture = extern "C" fn(u32);

/// For `Renderer::ClearScreen`: the picture and its depth.
const PICTURE_AND_DEPTH: u32 = 3;

/// The kinds of primitives of Direct3D: a list of lines, and a list of triangles.
const LINES: u32 = 2;
const TRIANGLES: u32 = 4;
/// The most vertices of a draw call, which takes fewer than 65,536: whole lines and whole
/// triangles.
const MOST: usize = 60_000;
/// The flags of a draw call, `D3DDP_DONOTUPDATEEXTENTS | D3DDP_DONOTLIGHT`: a vertex has
/// the color that it comes with.
const UNLIT: u32 = 0x18;

/// The game's render flags, for `Renderer::InitRenderState`: both sides of a triangle
/// show, the color is blended into the picture by its alpha, nothing is written to the
/// depth, and nothing is tested against it.
const BOTH_SIDES: u32 = 0x40;
const BLENDED: u32 = 0x400;
const NO_DEPTH_WRITE: u32 = 0x800;
const NO_DEPTH_TEST: u32 = 0x4;

/// The flags of the view's three kinds of draws: tested against the depth of the picture
/// and written to it, blended without a write to the depth, and over everything.
const SOLID: u32 = BOTH_SIDES;
const TRANSLUCENT: u32 = BOTH_SIDES | BLENDED | NO_DEPTH_WRITE;
const ON_TOP: u32 = BOTH_SIDES | NO_DEPTH_TEST | NO_DEPTH_WRITE;

/// The world transform of the shapes, which are in the game's world. The game keeps the
/// address of the matrix that it got last, so this one stays where it is.
static IDENTITY: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// The view while a part of it is on.
struct View {
    /// The request that switched the view on, with the parts of the last request.
    request: CollisionView,
    /// Where the game has what the level's part reads beside the level's collision: the
    /// addresses of the request, and for the record of the swings what the instruction
    /// of the request loads it from.
    sources: Sources,
    /// The game's tables of the meshes and of the platforms, as a frame reads them.
    meshes: [u8; MESH_TABLE],
    platforms: [u8; PLATFORM_TABLE],
    faces: Faces,
    /// Whether the frame under way has the level's collision in the place of the level's
    /// picture: its shapes are made, and the game's walk queues no part of the level.
    shown: bool,
    volumes: Volumes,
    /// The calls of the game's distance test that the last update made, for its frame.
    /// It is the one thing that the view keeps from an update: the places of most of
    /// these tests are on the game's stack while the update runs, and nowhere after it.
    /// The hook empties it before every update and behind a restored save state.
    tests: Calls,
}

impl View {
    /// Makes the level's collision of a frame, before the game walks its level. False
    /// where the frame has none.
    fn make(&mut self) -> bool {
        let at = &self.request;
        if matches!(at.parts, [Part::Off, ..]) || !drawing(at) {
            return false;
        }
        let Some(camera) = number::<CAMERA>(at.camera) else {
            return false;
        };
        let Some(level) = level(&at.collision, &mut self.meshes, &mut self.platforms) else {
            return false;
        };
        let (read, rotate) = (memory::read_into, rotation(at.rotation));
        self.faces
            .make(&level, &camera, &self.sources, read, rotate)
    }

    /// Draws the level's collision in the place of the level's picture, when the game
    /// has walked its level: the picture and its depth are cleared, which takes the
    /// backdrop away. The infinite walls are drawn without the level's fog: the game
    /// works it out at the corners of a triangle, which a wall has far above and below
    /// the camera. The outlines of the faces come last, over the walls.
    fn level(&self) {
        let at = &self.request;
        if !self.shown {
            return;
        }
        // SAFETY: the app sent these addresses as those of the game's functions of these
        // types, and `set` found a call to each in the game's code. They reach no call
        // that a feature redirects, so they run under the feature's lock.
        let clear: Clear = unsafe { mem::transmute(at.clear as usize) };
        let fog: Fog = unsafe { mem::transmute(at.fog as usize) };
        clear(BACKGROUND, PICTURE_AND_DEPTH);
        draw(at, TRIANGLES, &self.faces.shapes.triangles, SOLID);
        fog(0);
        draw(at, TRIANGLES, &self.faces.walls.triangles, SOLID);
        draw(at, LINES, &self.faces.walls.lines, SOLID);
        fog(1);
        draw(at, LINES, &self.faces.shapes.lines, SOLID);
    }

    /// Draws what goes over the frame's 3D picture, before the game draws its 2D sprites:
    /// the volumes of what Buzz can hold on to, the fluids and the air streams, the
    /// volumes of the actors, of Buzz, of the pickups and of the particles, and what the
    /// last update tested against Buzz's position.
    fn over(&mut self) {
        let at = &self.request;
        if self.shown {
            draw(at, TRIANGLES, &self.faces.over.triangles, TRANSLUCENT);
            draw(at, LINES, &self.faces.over.lines, SOLID);
        }
        if drawing(at) {
            self.volumes.draw(at, &self.tests);
        }
    }

    /// Whether the game's walk is to leave out the part of the scene with a matrix. The
    /// picture of a thing of the view goes with the option of the part that shows the
    /// thing, and with nothing else. Every other part of the scene is the level's own
    /// geometry, which goes while the frame has the level's collision in its place.
    fn leaves_out(&self, matrix: u32) -> bool {
        self.volumes.hides(matrix).unwrap_or(self.shown)
    }
}

/// The calls that the view redirects, each with the game's function and the entry of its
/// handler, or for off the other way round: the eight of a frame, and those of the game's
/// distance test, which share an entry.
fn calls(request: &CollisionView, on: bool) -> [(u32, u32, u32); CALLS] {
    let [world, actors, coin, sprites, portals, cells, particle, flat] = request.calls;
    let frame = [
        (world, self::world()),
        (actors, self::actors()),
        (coin, self::coin()),
        (sprites, self::sprites()),
        (portals, self::portals()),
        (cells, self::cells()),
        (particle, self::particle()),
        (flat, self::flat()),
    ];
    let tests = request.tests.map(|call| ((call, request.within), test()));
    let mut calls = [(0, 0, 0); CALLS];
    let named = frame.into_iter().chain(tests);
    for (slot, ((call, function), entry)) in calls.iter_mut().zip(named) {
        *slot = if on {
            (call, function, entry)
        } else {
            (call, entry, function)
        };
    }
    calls
}
const CALLS: usize = 8 + TESTS.len();

/// Whether a view leaves out parts of the scene, at the two calls of the game's walk: the
/// level's, or the picture of a thing of a part that hides its things. No actor is a
/// part of the scene.
fn at_the_walk(request: &CollisionView) -> bool {
    let [level, _, things @ ..] = request.parts;
    level != Part::Off || things.contains(&Part::InPlace)
}

/// Whether the game draws a level with its hardware renderer. The view does nothing
/// where it does not.
fn drawing(at: &CollisionView) -> bool {
    let software = number::<SOFTWARE>(at.software).map(i32::from_le_bytes);
    let file = number::<LEVEL_FILE>(at.collision.level_file).map(i32::from_le_bytes);
    software == Some(0) && file.is_some_and(|file| (1..=15).contains(&file))
}

/// Has the game draw vertices of its world at once, as `TRIANGLES` or as `LINES`, with
/// the camera of the frame and with render flags: `SOLID`, `TRANSLUCENT` or `ON_TOP`.
fn draw(at: &CollisionView, kind: u32, vertices: &[Vertex], flags: u32) {
    if vertices.is_empty() {
        return;
    }
    // SAFETY: as in `View::level`.
    let world_transform: WorldTransform = unsafe { mem::transmute(at.world_transform as usize) };
    let render_state: RenderState = unsafe { mem::transmute(at.render_state as usize) };
    let bind_texture: BindTexture = unsafe { mem::transmute(at.bind_texture as usize) };
    let primitive: DrawPrimitive = unsafe { mem::transmute(at.draw as usize) };
    world_transform(&IDENTITY);
    bind_texture(0);
    render_state(flags);
    for part in vertices.chunks(MOST) {
        primitive(kind, FORMAT, part.as_ptr(), part.len() as u32, UNLIT);
    }
}

/// The lock is never poisoned, because a panic ends the process.
fn lock() -> MutexGuard<'static, Option<View>> {
    VIEW.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Switches the collision view on, gives a view that is on the parts of the request, or
/// switches it off for `None` and for a request without a part: the calls are the game's
/// own again. The caller holds the hook's lock.
pub fn set(request: Option<CollisionView>) -> Result<(), String> {
    let mut view = lock();
    let Some(request) = request.filter(|request| request.parts != [Part::Off; 6]) else {
        // Off also where a call cannot be given back: its handler passes through.
        let off = view.take();
        return off.map_or(Ok(()), |off| code::redirect(&calls(&off.request, false)));
    };
    // The view keeps its addresses while it is on, and nothing is written to the code.
    if let Some(on) = view.as_mut() {
        on.request.parts = request.parts;
        return Ok(());
    }
    code::called(&[
        request.clear,
        request.fog,
        request.draw,
        request.world_transform,
        request.render_state,
        request.bind_texture,
        request.rotation,
    ])?;
    let swings = code::loaded(request.swings)?;
    // Before a call is redirected: its handler can run at once.
    let games = [
        &WORLD, &ACTORS, &COIN, &SPRITES, &PORTALS, &CELLS, &PARTICLE, &FLAT,
    ];
    for (game, (_, function)) in games.into_iter().zip(request.calls) {
        game.store(function, Ordering::Relaxed);
    }
    TEST.store(request.within, Ordering::Relaxed);
    code::redirect(&calls(&request, true))?;
    let sources = Sources {
        swings,
        water: request.water,
        fans: request.fans,
    };
    *view = Some(View {
        request,
        sources,
        meshes: [0; MESH_TABLE],
        platforms: [0; PLATFORM_TABLE],
        faces: Faces::default(),
        shown: false,
        volumes: Volumes::new(),
        tests: Calls::default(),
    });
    Ok(())
}

/// Empties the list of the tests: before an update, which makes its own, and behind a
/// restored save state, which has not had the update of the list. The caller holds the
/// hook's lock.
pub fn forget_tests() {
    if let Some(view) = lock().as_mut() {
        view.tests.clear();
    }
}

code::entry!(world, WORLD, before_world, after_world);
code::entry!(actors, ACTORS, before_actors, after_actors);
code::entry!(coin, COIN, before_coin, after_coin);
code::entry!(sprites, SPRITES, before_sprites, after_sprites);
code::entry!(portals, PORTALS, before_part, after_part);
code::entry!(cells, CELLS, before_part, after_part);
code::entry!(particle, PARTICLE, before_particle, after_coin);
code::entry!(flat, FLAT, before_particle, after_coin);
code::entry!(test, TEST, before_test, after_test);

/// Runs before the game walks the scene of its level: the view makes the level's
/// collision and finds the parts of the scene that are the picture of a thing of the
/// view, which say what the walk is to leave out, and what the frame is to leave out of
/// the particles.
extern "C" fn before_world(_arguments: *const u32) {
    if let Some(view) = lock().as_mut() {
        view.shown = view.make();
        view.volumes.find(&view.request);
    }
}

/// Runs on the game thread when the game has walked the scene of its level, in every
/// frame that it draws: in gameplay, in the game's own pause and in the level select.
extern "C" fn after_world(_arguments: *const u32, _result: u32) {
    if let Some(view) = lock().as_ref() {
        view.level();
    }
}

/// Runs before the game draws the 2D sprites of such a frame, when the frame's 3D
/// picture is drawn.
extern "C" fn before_sprites(_arguments: *const u32) {
    if let Some(view) = lock().as_mut() {
        view.over();
    }
}

/// Nothing follows the 2D sprites.
extern "C" fn after_sprites(_arguments: *const u32, _result: u32) {}

/// Runs in an update, before the game's distance test at one of the calls of the view:
/// copies the call for the frame of the update, and nothing else. The copy is the game's
/// return address, which says which call it is, the three arguments, what the first two
/// point to, and the word of the game's stack that has the bit of a cannon.
extern "C" fn before_test(arguments: *const u32) {
    // The game's call instruction has put its return address into the slot below the
    // arguments, and the entry has written nothing there. The frames of the functions
    // that led to the call are above the arguments.
    let mut frame = [0; 4 * (BIT + 2)];
    if !memory::read_frame((arguments as u32).wrapping_sub(4), &mut frame) {
        return;
    }
    let [back, first, second, steps, .., word] = frame.as_chunks().0 else {
        return;
    };
    let words = [back, first, second, steps, word];
    let [back, first, second, steps, word] = words.map(|word| u32::from_le_bytes(*word));
    // A place is a global or a local of the function that holds the call.
    let mut places = [(first, [0; PLACE]), (second, [0; PLACE])];
    for (address, place) in &mut places {
        if !memory::read_into(*address, place) {
            return;
        }
    }
    if let Some(view) = lock().as_mut() {
        view.tests.add(Call {
            back,
            places,
            steps,
            word,
        });
    }
}

/// The game goes on with the answer of its test.
extern "C" fn after_test(_arguments: *const u32, _result: u32) {}
