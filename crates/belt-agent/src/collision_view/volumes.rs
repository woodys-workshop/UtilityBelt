//! The volumes of the collision view: the bodies of the actors, Buzz's sphere with the
//! crosses at his chest and at his position, the spheres of the pickups, the volumes of
//! the particles that the game tests against Buzz, and what the last update tested
//! against his position, which the game draws over a frame's 3D picture. And the four
//! handlers that take the game's own picture of them away, each with another argument
//! for the game's function of its call.

use std::collections::TryReserveError;
use std::sync::atomic::{AtomicU32, Ordering};

use belt_features::collision_view::hazards::{self, Calls, DESTROYED};
use belt_features::collision_view::volumes::{
    self, ACTOR, ACTOR_TABLE, BODY, CROSS_COLOR, Ellipsoid, LIST, NAMED, Owner, PARTICLE_TABLE,
    PICKUP_COLOR, PICKUP_TABLE, PICKUPS, PRIMITIVE, SCENE, SPHERE_COLOR, SPIN_CHARGE, SPIN_TIMER,
    STOMP_TIMER,
};
use belt_features::collision_view::{Shapes, color};
use belt_features::shadow_boxes::{BUZZ_POSITION, LEVEL_FILE, Point};
use belt_protocol::{CollisionView, Part};

use super::{LINES, ON_TOP, SOLID, TRANSLUCENT, TRIANGLES, draw, drawing, lock};
use crate::code;
use crate::memory::{self, number};

/// The list of the actors that the game's function draws while the view hides some, the
/// actor that stands in for a hidden one, whose flags lack `visible`, and the model that
/// stands in for that of a part of the scene that the view leaves out, which has no
/// radius. They stay where they are: the game's function can be reading them when the
/// view goes off.
static SHOWN: [AtomicU32; LIST + 1] = [const { AtomicU32::new(0) }; LIST + 1];
static STAND_IN: [u8; ACTOR] = [0; ACTOR];
static NO_MODEL: [u8; PRIMITIVE] = [0; PRIMITIVE];

/// The game's own arguments of a call that is under way with others: its list of the
/// actors, the width and the height of a sprite, and the model of a part. 0 while the
/// slot of an argument has the game's own. The second part of a handler gives the slot
/// its value back, also when the view has gone off meanwhile.
static OWN_LIST: AtomicU32 = AtomicU32::new(0);
static OWN_SIZE: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
static OWN_MODEL: AtomicU32 = AtomicU32::new(0);

/// Where the call that queues a sprite has the width and the height among its arguments.
const SIZE: usize = 2;

/// What the volumes keep: the game's tables of the actors, of the pickups and of the
/// particles as a frame reads them, the shapes of a frame, what `drawing` said of the
/// frame to the handler of the actors, which that of a coin takes, the parts of the
/// scene that are the picture of a thing of the view in a frame, each as the address of
/// its matrix with whether the frame hides it, with zeros behind them, and how many
/// sprites of particles the frame has queued.
pub(super) struct Volumes {
    actors: [u8; ACTOR_TABLE],
    pickups: [u8; PICKUP_TABLE],
    particles: [u8; PARTICLE_TABLE],
    shapes: Shapes,
    cross: Shapes,
    drawing: bool,
    things: [(u32, bool); PICKUPS + NAMED],
    queued: usize,
}

impl Volumes {
    pub(super) fn new() -> Self {
        Self {
            actors: [0; ACTOR_TABLE],
            pickups: [0; PICKUP_TABLE],
            particles: [0; PARTICLE_TABLE],
            shapes: Shapes::default(),
            cross: Shapes::default(),
            drawing: false,
            things: [(0, false); PICKUPS + NAMED],
            queued: 0,
        }
    }

    /// Finds what a frame needs of the scene and of the particles, before the game walks
    /// its scene, while the view leaves out a part of the scene. The parts of the scene
    /// that are no geometry of the level, each with whether the part of the view that
    /// shows its thing hides it: the model of each pickup of the game's table, which
    /// `Pickups` hides where the pickup is there, and the parts that the crate names for
    /// this level, each for `Buzz`, for `Particles` or for `Scenery`. And the particles
    /// as the frame draws them, while their part hides them: no sprite of any other
    /// frame loses its size. A scene or a table that cannot be read has none, and
    /// neither has a frame that the view does not draw.
    pub(super) fn find(&mut self, at: &CollisionView) {
        (self.things, self.queued) = ([(0, false); PICKUPS + NAMED], 0);
        let [_, _, buzz, pickups, particles, scenery] = at.parts;
        let hides = |part: Part| part == Part::InPlace;
        let draws = super::at_the_walk(at) && drawing(at);
        let hidden = draws && hides(particles);
        if !(hidden && memory::read_into(at.particle_table, &mut self.particles)) {
            self.particles = [0; PARTICLE_TABLE];
        }
        let scene = number::<SCENE>(at.scene).map(u32::from_le_bytes);
        let file = number::<LEVEL_FILE>(at.collision.level_file).map(i32::from_le_bytes);
        if let (true, Some(scene), Some(file)) = (draws, scene, file) {
            let table = memory::read_into(at.pickup_table, &mut self.pickups);
            let table = if table { self.pickups.as_slice() } else { &[] };
            let models = volumes::models(table);
            let models = models.map(|(link, there)| (link, there && hides(pickups)));
            let named = volumes::named(file).map(|(link, owner)| {
                let part = match owner {
                    Owner::Buzz => buzz,
                    Owner::Particles => particles,
                    Owner::Scenery => scenery,
                };
                (link, hides(part))
            });
            let things = volumes::parts(scene, models.chain(named), memory::read_into);
            for (kept, thing) in self.things.iter_mut().zip(things) {
                *kept = thing;
            }
        }
    }

    /// Whether the frame hides the part of the scene with a matrix that is the picture
    /// of a thing of the view, and nothing for any other part. The zeros behind the
    /// things match no call: a matrix is 0x30 bytes into a part.
    pub(super) fn hides(&self, matrix: u32) -> Option<bool> {
        let thing = self.things.iter().find(|(thing, _)| *thing == matrix);
        thing.map(|(_, hidden)| *hidden)
    }

    /// Whether the frame hides the sprite of a particle that the game queues next: that
    /// of a particle with a volume. The game queues a sprite for each particle that has
    /// one, in the order of its table, which the frame has read before the walk.
    fn hides_next_sprite(&mut self) -> bool {
        let hidden = volumes::sprites(&self.particles).nth(self.queued);
        self.queued += 1;
        hidden == Some(true)
    }

    /// Has the game draw the volumes of the parts that are on, over the frame's 3D
    /// picture: the faces first, which let through what is behind them, then the rings,
    /// and the crosses of Buzz, which nothing hides. `tests` has the calls of the game's
    /// distance test that the last update made. A frame that finds no memory for its
    /// shapes has none.
    pub(super) fn draw(&mut self, at: &CollisionView, tests: &Calls) {
        self.shapes.clear();
        self.cross.clear();
        if self.make(at, tests).is_ok() {
            draw(at, TRIANGLES, &self.shapes.triangles, TRANSLUCENT);
            draw(at, LINES, &self.shapes.lines, SOLID);
            draw(at, LINES, &self.cross.lines, ON_TOP);
        }
    }

    /// Makes the shapes of a frame. A part whose table cannot be read has none.
    fn make(&mut self, at: &CollisionView, tests: &Calls) -> Result<(), TryReserveError> {
        let [_, actors, buzz, pickups, particles, scenery] = at.parts;
        // The scenery: what the update tested against Buzz's position.
        if scenery != Part::Off {
            let destroyed = number::<DESTROYED>(at.destroyed).map_or(0, u32::from_le_bytes);
            for hazard in hazards::hazards(tests, &at.tests, at.buzz_actor, destroyed) {
                hazard.add(&mut self.shapes)?;
            }
        }
        if actors != Part::Off
            && let Some(touch) = touch(at)
            && memory::read_into(at.actor_table, &mut self.actors)
        {
            for actor in volumes::actors(&self.actors) {
                let clip = number::<BODY>(actor.body);
                let body =
                    clip.and_then(|clip| Ellipsoid::body(&clip, actor.position, actor.yaw, touch));
                if let Some(body) = body {
                    body.add(&mut self.shapes, actor.color())?;
                }
            }
        }
        // Buzz's actor starts with his position.
        let position = || Point::read(&number::<BUZZ_POSITION>(at.buzz_actor)?);
        if buzz != Part::Off
            && let Some(Point { x, y, z }) = position()
        {
            volumes::sphere([x, y, z]).add(&mut self.shapes, SPHERE_COLOR)?;
            let arms = volumes::cross([x, y, z]).into_iter();
            for arm in arms.chain(hazards::cross([x, y, z])) {
                self.cross.line(arm, color(CROSS_COLOR, 1.0, 255))?;
            }
        }
        if pickups != Part::Off && memory::read_into(at.pickup_table, &mut self.pickups) {
            for sphere in volumes::pickups(&self.pickups) {
                sphere.add(&mut self.shapes, PICKUP_COLOR)?;
            }
        }
        if particles != Part::Off && memory::read_into(at.particle_table, &mut self.particles) {
            for (volume, rgb) in volumes::particles(&self.particles) {
                volume.add(&mut self.shapes, rgb)?;
            }
        }
        Ok(())
    }
}

/// What the game adds to the radius of a body in the update of this frame, in world
/// units, or nothing where one of Buzz's three timers cannot be read.
fn touch(at: &CollisionView) -> Option<i32> {
    let spin_timer = i32::from_le_bytes(number::<SPIN_TIMER>(at.spin_timer)?);
    let spin_charge = i32::from_le_bytes(number::<SPIN_CHARGE>(at.spin_charge)?);
    let stomp_timer = i32::from_le_bytes(number::<STOMP_TIMER>(at.stomp_timer)?);
    Some(volumes::touch(spin_timer, spin_charge, stomp_timer))
}

/// Runs before the game queues the actors of a frame, whose list is the one argument of
/// its function. While the view hides the actors or Buzz, the function gets a list with
/// stand-ins in the slot of that argument.
pub(super) extern "C" fn before_actors(arguments: *const u32) {
    let (hide, buzz) = {
        let mut view = lock();
        let Some(view) = view.as_mut() else {
            return;
        };
        let at = &view.request;
        view.volumes.drawing = drawing(at);
        if !view.volumes.drawing {
            return;
        }
        let [_, actors, buzz, ..] = at.parts;
        let hide = [actors, buzz].map(|part| part == Part::InPlace);
        (hide, at.buzz_actor)
    };
    if hide == [false; 2] {
        return;
    }
    let [own] = code::arguments(arguments);
    let mut bytes = [0; 4 * LIST];
    if !memory::read_into(own, &mut bytes) {
        return;
    }
    let mut list = [0; LIST];
    for (actor, bytes) in list.iter_mut().zip(bytes.as_chunks().0) {
        *actor = u32::from_le_bytes(*bytes);
    }
    let stand_in = STAND_IN.as_ptr() as u32;
    let shown = volumes::list(&list, buzz, stand_in, hide);
    for (entry, actor) in SHOWN.iter().zip(shown) {
        entry.store(actor, Ordering::Relaxed);
    }
    OWN_LIST.store(own, Ordering::Relaxed);
    // SAFETY: the slot of the argument is the game's function's to read, and the second
    // part writes the game's value back before the game's code runs on.
    unsafe { arguments.cast_mut().write(SHOWN.as_ptr() as u32) };
}

/// Runs when the game has queued the actors: the slot has the game's own list again.
pub(super) extern "C" fn after_actors(arguments: *const u32, _result: u32) {
    give_back(arguments, &OWN_LIST);
}

/// Runs before the game queues the sprite of a coin, whose width and height are the third
/// and the fourth argument of its function. While the view hides the pickups, the sprite
/// gets no width and no height in the slots of the two.
pub(super) extern "C" fn before_coin(arguments: *const u32) {
    let hidden = |view: &super::View| {
        let [_, _, _, pickups, ..] = view.request.parts;
        pickups == Part::InPlace && view.volumes.drawing
    };
    if lock().as_ref().is_some_and(hidden) {
        no_size(arguments);
    }
}

/// Runs before the game queues the sprite of a particle, at either of its two calls, with
/// the arguments of a coin's sprite. While the view hides the particles, the sprite of a
/// particle with a volume gets no width and no height.
pub(super) extern "C" fn before_particle(arguments: *const u32) {
    let hidden = |view: &mut super::View| view.volumes.hides_next_sprite();
    if lock().as_mut().is_some_and(hidden) {
        no_size(arguments);
    }
}

/// Gives the sprite of a call no width and no height, and keeps the game's own for the
/// second part of the handler.
fn no_size(arguments: *const u32) {
    // SAFETY: an entry passes the address of its call's arguments on the game's stack,
    // of which this call has nine. The slots are the game's function's to read, and the
    // second part writes the game's values back before the game's code runs on.
    let size = unsafe { arguments.add(SIZE).cast::<[u32; 2]>().cast_mut() };
    for (own, part) in OWN_SIZE.iter().zip(unsafe { size.read() }) {
        own.store(part, Ordering::Relaxed);
    }
    unsafe { size.write([0; 2]) };
}

/// Runs when the game has queued the sprite of a coin or of a particle: the two slots
/// have the game's own again.
pub(super) extern "C" fn after_coin(arguments: *const u32, _result: u32) {
    let own = OWN_SIZE
        .each_ref()
        .map(|part| part.swap(0, Ordering::Relaxed));
    if own != [0; 2] {
        // SAFETY: as in the first part.
        unsafe { arguments.add(SIZE).cast::<[u32; 2]>().cast_mut().write(own) };
    }
}

/// Runs before the game's walk queues a part of the scene, whose model is the first
/// argument of its function and whose matrix the second. The model of a part that the
/// frame leaves out is one without a radius in the slot of the first, which the function
/// leaves out.
pub(super) extern "C" fn before_part(arguments: *const u32) {
    let [own, matrix] = code::arguments(arguments);
    if !lock().as_ref().is_some_and(|view| view.leaves_out(matrix)) {
        return;
    }
    OWN_MODEL.store(own, Ordering::Relaxed);
    // SAFETY: the slot of the argument is the game's function's to read, and the second
    // part writes the game's value back before the game's code runs on.
    unsafe { arguments.cast_mut().write(NO_MODEL.as_ptr() as u32) };
}

/// Runs when the game has queued the part: the slot has the game's own model again.
pub(super) extern "C" fn after_part(arguments: *const u32, _result: u32) {
    give_back(arguments, &OWN_MODEL);
}

/// Gives the slot of a call's first argument the game's own value back, where the first
/// part of the handler kept one.
fn give_back(arguments: *const u32, own: &AtomicU32) {
    let own = own.swap(0, Ordering::Relaxed);
    if own != 0 {
        // SAFETY: an entry passes the address of its call's arguments on the game's
        // stack, where they stay until the entry returns to the game's code.
        unsafe { arguments.cast_mut().write(own) };
    }
}
