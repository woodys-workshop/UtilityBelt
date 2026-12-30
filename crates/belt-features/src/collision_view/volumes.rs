//! The volumes of the collision view in a frame: the body of each actor that Buzz can
//! touch, his sphere against the level with the cross at his chest, the sphere of each
//! pickup that the game can collect, and the volume of each particle that the game tests
//! against him. And what the view hides of the game's own picture: the list of the actors
//! that the game draws without the hidden ones, the parts of the level's scene that are
//! the picture of a pickup or of another thing of the view, and the sprites of those
//! particles.
//!
//! The agent's feature module reads the game's tables and has the game draw the shapes.

use std::array;
use std::collections::TryReserveError;
use std::f64::consts::TAU;

use super::level::LOW_TRACTION;
use super::{Shapes, color};
use crate::shadow_boxes::{Point, field};

// The layouts of what the game holds. A test holds each number against the type table.

/// An actor, `Toy2::CreatureActor`: its size, and where it has its position, its yaw, the
/// clip that it plays, its flags, its velocity, its hit cooldown and the address of the
/// bodies of its clips.
pub const ACTOR: usize = 0x9C;
const ACTOR_POSITION: usize = 0x00;
pub(super) const ACTOR_YAW: usize = 0x0E;
const ACTOR_CLIP: usize = 0x12;
const ACTOR_FLAGS: usize = 0x40;
const ACTOR_VELOCITY: usize = 0x44;
const ACTOR_COOLDOWN: usize = 0x7C;
const ACTOR_BODIES: usize = 0x84;

/// The bytes of the game's table of its 64 actors, `Toy2::g_levelActors`.
pub const ACTOR_TABLE: usize = 64 * ACTOR;

/// The flags of an actor that the update has in its list, of one that Buzz can touch, and
/// of one whose touch costs him health.
const ACTIVE: u16 = 0x0002;
const TOUCHABLE: u16 = 0x0080;
const CONTACT_DAMAGE: u16 = 0x0100;

/// The bytes of the body of a clip, which the type table has no type for: eight 16-bit
/// numbers.
pub const BODY: usize = 16;

/// The game's table of the pickups, `Toy2::Collectables::PickupTable`: its size, how many
/// entries it holds, and where it has the number of its entries and the entries. An entry,
/// `Toy2::Levels::Type63`: its size, and where it has its link and its flags behind its
/// position.
pub const PICKUP_TABLE: usize = 0x704;
pub const PICKUPS: usize = 112;
const PICKUP_COUNT: usize = 0;
const PICKUP_ENTRIES: usize = 4;
const PICKUP: usize = 16;
const PICKUP_LINK: usize = 12;
const PICKUP_FLAGS: usize = 13;

/// The flags of a pickup: its radius, and whether the last frame drew it.
const RADIUS: u8 = 0x7F;
const DRAWN: u8 = 0x80;

/// The Y of a pickup that is gone.
const GONE: i32 = i32::MIN;

/// The first link of a pickup that is a model. A pickup with a lower one is a sprite.
const MODEL: u8 = 0x30;

/// The bytes of the game's table of its 64 particles, `Nu3D::Particles::g_particleInstances`.
/// A particle, `Nu3D::Particles::ParticleInstance`: its size, and where it has its lifetime,
/// the width of its sprite, the period of its tiles, its sprite sheet and its flags behind
/// its position.
pub const PARTICLE_TABLE: usize = 64 * PARTICLE;
pub(crate) const PARTICLE: usize = 0x3C;
pub(crate) const PARTICLE_LIFETIME: usize = 0x24;
const PARTICLE_WIDTH: usize = 0x26;
const PARTICLE_PERIOD: usize = 0x2A;
const PARTICLE_SHEET: usize = 0x2C;
const PARTICLE_FLAGS: usize = 0x32;

/// The flag of a particle that the game tests against Buzz's chest. What a touch does
/// goes by the sprite sheet. With these two Buzz collects the particle, the coin that a
/// killed actor leaves, and the particle is a puddle, which gives the ground under him
/// the surface of half its period less 90. With these five Buzz's spin throws the
/// particle back.
const TOUCHES_BUZZ: u16 = 0x0002;
const COIN: u8 = 16;
const PUDDLE: u8 = 22;
const THROWN: [u8; 5] = [4, 5, 51, 52, 55];

/// The bytes of the pointer to the scene, `NGNLoader::g_ngnImage`. The scene,
/// `NGNLoader::NGNImage`: where it has the address of its links, with their count behind
/// it. A link, `Nu3D::Link::Linker`: its size, and where it has the address of its part of
/// the scene, a `Nu3D::Link::DynamicScaler`, which has its matrix at `PART_MATRIX`.
pub const SCENE: usize = 4;
const SCENE_LINKS: u32 = 0x4C;
const LINK: u32 = 0x74;
const LINK_PART: u32 = 0x30;
const PART_MATRIX: u32 = 0x30;

/// The bytes of a model as the game queues it, `Nu3D::Primitive`. The game's function that
/// queues a part of the scene leaves out a model without a radius, as one of zeros is.
pub const PRIMITIVE: usize = 0x4C;

/// The bytes of the numbers that the agent reads for [`touch`]: Buzz's spin timer, his
/// spin charge and his stomp timer.
pub const SPIN_TIMER: usize = 4;
pub const SPIN_CHARGE: usize = 4;
pub const STOMP_TIMER: usize = 4;

/// The most entries of the game's list of the actors that it draws: its 64 actors and
/// Buzz. A 0 ends the list.
pub const LIST: usize = 65;

// What the game's code has as constants.

/// The point of Buzz that the game tests against the pickups and the bodies of the actors
/// is this many units above his position.
pub const CHEST: i32 = 7360;

/// What the game adds for Buzz's own size: to the radius of a pickup, in steps of 8 world
/// units, to the width of a particle, in world units, and to the radius of an actor's
/// body, in world units, with another number while he spins and after the impact of a
/// stomp.
pub const COLLECT: i32 = 14;
const CATCH: i32 = 100;
pub const TOUCH: i32 = 150;
const SPIN: i32 = 400;

/// Buzz's sphere against the level: its radius, and how far its middle is above his
/// position, in units.
const SPHERE: i32 = 4000;
const SPHERE_ABOVE: i32 = 4192;

/// A part of the view whose things can have a part of a level's scene as their picture
/// in the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Buzz,
    Particles,
    Scenery,
}

/// The parts of a level's scene that are the game's picture of a thing of the view and
/// no model of a pickup, which the table of the pickups names: the part of the view that
/// shows the thing, the number of the level file, or 0 for every level, and the links of
/// the scene, which the game's code names. `Level` leaves these parts in the picture,
/// and the part that shows the thing hides them with its option.
const MODELS: [(Owner, u8, &[u8]); 6] = [
    // Buzz's arm and chest in the visor view.
    (Owner::Buzz, 0, &[45, 46, 47]),
    // Al's Space Land: the missile of the buggy boss, a particle with a model.
    (Owner::Particles, 8, &[25]),
    // Slime Time: the lid of the garbage can of the boss.
    (Owner::Scenery, 3, &[0]),
    // Al's Penthouse: the train, in the near and in the far layer, and the six cannons,
    // each whole and destroyed in each layer.
    (Owner::Scenery, 11, &[38, 80]),
    (
        Owner::Scenery,
        11,
        &[
            50, 59, 66, 73, 51, 60, 67, 74, 58, 65, 72, 79, 52, 61, 68, 75, 53, 62, 69, 76, 54, 63,
            70, 77,
        ],
    ),
    // Tarmac Trouble: the three wheels of the aeroplane, in each layer.
    (Owner::Scenery, 14, &[10, 11, 13, 25, 26, 28]),
];

/// How many parts that table names: a frame has room for them beside the models of the
/// pickups.
pub const NAMED: usize = 37;

// The picture.

/// Red, green and blue of Buzz's sphere, of the cross at his chest and of the sphere of a
/// pickup.
pub const SPHERE_COLOR: [u8; 3] = [40, 230, 255];
pub const CROSS_COLOR: [u8; 3] = [255, 255, 255];
pub const PICKUP_COLOR: [u8; 3] = [255, 255, 90];
/// Those of an actor and of a particle whose touch hurts Buzz, of an actor whose touch
/// costs him nothing, and of a particle that hurts him only while he is on the ground.
pub(super) const HURTS: [u8; 3] = [255, 70, 60];
pub(super) const HARMLESS: [u8; 3] = [255, 190, 40];
const HURTS_ON_GROUND: [u8; 3] = [255, 160, 150];

/// The alpha of the faces of a volume, which let through what is behind them.
pub(super) const COVER: u8 = 0x58;

/// How far a cross of Buzz reaches along each axis, in world units.
pub(super) const ARM: f32 = 22.0;

/// The steps of a turn in the faces and the rings of an ellipsoid, and around a pole and
/// an air stream.
const STEPS: usize = 16;

/// The sine and the cosine of an angle of the game, which has 4,096 for a turn. They are
/// those of the crate `libm`: the agent calls no function of the C runtime's mathematics,
/// which would run on the x87 as the game has it.
pub(crate) fn sin_cos(angle: i16) -> (f64, f64) {
    libm::sincos(f64::from(angle) * (TAU / 4096.0))
}

/// The sine and the cosine of each step of a turn.
pub(super) fn circle() -> [(f32, f32); STEPS] {
    array::from_fn(|step| {
        let (sin, cos) = sin_cos((step * 4096 / STEPS) as i16);
        (sin as f32, cos as f32)
    })
}

/// A place in units as one in world units: 32 units are a world unit.
pub(crate) fn world(place: [i32; 3]) -> [f32; 3] {
    place.map(|part| part as f32 / 32.0)
}

/// An actor of the game's table that the game tests against Buzz's chest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Actor {
    /// In units.
    pub position: [i32; 3],
    /// In units a tick: along X, down and along Z.
    pub velocity: [i32; 3],
    /// In angle units.
    pub yaw: i16,
    /// The address of the body of the clip that the actor plays, `BODY` bytes.
    pub body: u32,
    /// Whether a touch costs Buzz health.
    pub hurts: bool,
}

impl Actor {
    /// Red, green and blue of its body: red where a touch costs Buzz health, and orange.
    pub fn color(&self) -> [u8; 3] {
        if self.hurts { HURTS } else { HARMLESS }
    }
}

/// The actors of the game's table that the game tests against Buzz's chest: those in the
/// list of its update that have `touchable` and a hit cooldown that is not negative.
pub fn actors(table: &[u8]) -> impl Iterator<Item = Actor> + '_ {
    let (actors, _) = table.as_chunks::<ACTOR>();
    actors.iter().filter_map(|actor| {
        let short = |at| field(actor, at).map(i16::from_le_bytes);
        let flags = short(ACTOR_FLAGS)? as u16;
        if flags & ACTIVE == 0 || flags & TOUCHABLE == 0 || short(ACTOR_COOLDOWN)? < 0 {
            return None;
        }
        let Point { x, y, z } = Point::read(actor.get(ACTOR_POSITION..)?)?;
        let velocity = Point::read(actor.get(ACTOR_VELOCITY..)?)?;
        let bodies = u32::from_le_bytes(field(actor, ACTOR_BODIES)?);
        // As the game adds them: without a check.
        let clip = i32::from(short(ACTOR_CLIP)?) as u32;
        Some(Actor {
            position: [x, y, z],
            velocity: [velocity.x, velocity.y, velocity.z],
            yaw: short(ACTOR_YAW)?,
            body: bodies.wrapping_add(clip.wrapping_mul(BODY as u32)),
            hurts: flags & CONTACT_DAMAGE != 0,
        })
    })
}

/// What the game adds to the radius of a body in an update, in world units, by Buzz's
/// spin timer, his spin charge and his stomp timer.
pub fn touch(spin_timer: i32, spin_charge: i32, stomp_timer: i32) -> i32 {
    if spin_timer > 20 || spin_charge <= -120 || stomp_timer < -30 {
        SPIN
    } else {
        TOUCH
    }
}

/// An ellipsoid in the level, in world units, with Y pointing down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ellipsoid {
    pub centre: [f32; 3],
    /// Its half axes: across its facing, along Y and along its facing.
    pub half: [f32; 3],
    /// The yaw of its facing, in angle units: with 0 its third half axis lies along +Z and
    /// its first along +X, and a quarter turn takes the third to +X and the first to -Z.
    pub yaw: i16,
}

impl Ellipsoid {
    fn sphere(centre: [f32; 3], radius: f32) -> Self {
        Self {
            centre,
            half: [radius; 3],
            yaw: 0,
        }
    }

    /// The body of an actor at a position, in units, with a yaw: Buzz touches the actor
    /// while his chest is inside it. The clip that the actor plays has eight numbers for
    /// it: its centre from the actor's position, a number that the game's test of a
    /// touch does not read, a scale for each axis and a radius. `touch` is what the game
    /// adds to the radius, in world units. Nothing for a scale of 0, which is no
    /// ellipsoid.
    pub fn body(clip: &[u8], [x, y, z]: [i32; 3], yaw: i16, touch: i32) -> Option<Self> {
        let (numbers, _) = clip.as_chunks::<2>();
        let numbers = numbers.first_chunk::<8>()?.map(i16::from_le_bytes);
        let [across, up, ahead, _, scales @ .., radius] = numbers.map(i32::from);
        let (sin, cos) = sin_cos(yaw);
        let (across, ahead) = (f64::from(across), f64::from(ahead));
        // To the nearest unit, and half a unit away from 0.
        let whole = |units: f64| (units + 0.5_f64.copysign(units)) as i32;
        // A scale of 256 leaves the radius as it is, and a world unit is 32 units.
        let reach = touch.saturating_add(radius).saturating_mul(256 * 32);
        let [wide, high, long] = scales.map(|scale| reach.checked_div(scale));
        Some(Self {
            centre: world([
                x.wrapping_sub(whole(cos * across + sin * ahead)),
                y.wrapping_add(up),
                z.wrapping_sub(whole(cos * ahead - sin * across)),
            ]),
            half: world([wide?, high?, long?]),
            // The game turns the body against the yaw of its actor.
            yaw: yaw.wrapping_neg(),
        })
    }

    /// What puts a point of the unit sphere on the ellipsoid.
    fn placed(self) -> impl Fn([f32; 3]) -> [f32; 3] + Copy {
        let (sin, cos) = sin_cos(self.yaw);
        let (sin, cos) = (sin as f32, cos as f32);
        let ([x, y, z], [wide, high, long]) = (self.centre, self.half);
        move |[u, v, w]| {
            let (u, v, w) = (u * wide, v * high, w * long);
            [x + u * cos + w * sin, y + v, z - u * sin + w * cos]
        }
    }

    /// Whether a point of the level, in world units, is inside it.
    pub fn contains(self, [x, y, z]: [f32; 3]) -> bool {
        let (sin, cos) = sin_cos(self.yaw);
        let (sin, cos) = (sin as f32, cos as f32);
        let ([middle_x, middle_y, middle_z], [wide, high, long]) = (self.centre, self.half);
        let (x, y, z) = (x - middle_x, y - middle_y, z - middle_z);
        // Along its half axes, each as a share of that axis: `placed`, the other way round.
        let along = [
            (x * cos - z * sin) / wide,
            y / high,
            (x * sin + z * cos) / long,
        ];
        along.iter().map(|share| share * share).sum::<f32>() < 1.0
    }

    /// Adds the ellipsoid to the shapes of a frame, in a color of red, green and blue: its
    /// faces, which let through what is behind them, and its rings.
    pub fn add(self, shapes: &mut Shapes, rgb: [u8; 3]) -> Result<(), TryReserveError> {
        let (place, circle) = (self.placed(), circle());
        let (face, edge) = (color(rgb, 1.0, COVER), color(rgb, 1.0, 255));
        // Each step of a turn with the step after it.
        let steps = circle.into_iter().zip(circle.into_iter().cycle().skip(1));
        // Eight bands from its top to its bottom, which half a turn leads to, each of 16
        // faces of two triangles.
        for (upper, lower) in steps.clone().take(STEPS / 2) {
            for (left, right) in steps.clone() {
                // A point by how far it is down the sphere and around it.
                let corner = |(ring, up): (f32, f32), (sin, cos): (f32, f32)| {
                    place([ring * cos, -up, ring * sin])
                };
                let (a, b) = (corner(upper, left), corner(upper, right));
                let (c, d) = (corner(lower, left), corner(lower, right));
                shapes.triangle([a, b, c], face)?;
                shapes.triangle([b, d, c], face)?;
            }
        }
        // Three rings, one around each of its axes.
        for axis in 0..3 {
            let point = |(sin, cos): (f32, f32)| match axis {
                0 => place([cos, 0.0, sin]),
                1 => place([cos, sin, 0.0]),
                _ => place([0.0, cos, sin]),
            };
            for (from, to) in steps.clone() {
                shapes.line([point(from), point(to)], edge)?;
            }
        }
        Ok(())
    }
}

/// Buzz's sphere against the level, for his position in units.
pub fn sphere([x, y, z]: [i32; 3]) -> Ellipsoid {
    let middle = [x, y.wrapping_sub(SPHERE_ABOVE), z];
    Ellipsoid::sphere(world(middle), SPHERE as f32 / 32.0)
}

/// The three segments of the cross at Buzz's chest, for his position in units: the chest
/// is above it, where Y is smaller.
pub fn cross([x, y, z]: [i32; 3]) -> [[[f32; 3]; 2]; 3] {
    let [x, y, z] = world([x, y.wrapping_sub(CHEST), z]);
    [
        [[x - ARM, y, z], [x + ARM, y, z]],
        [[x, y - ARM, z], [x, y + ARM, z]],
        [[x, y, z - ARM], [x, y, z + ARM]],
    ]
}

/// The entries of the game's table of the pickups, each behind its position.
fn entries(table: &[u8]) -> impl Iterator<Item = (Point, &[u8; PICKUP])> + '_ {
    let count = field(table, PICKUP_COUNT).map_or(0, u16::from_le_bytes);
    let entries = table.get(PICKUP_ENTRIES..).unwrap_or_default();
    let (pickups, _) = entries.as_chunks::<PICKUP>();
    let pickups = pickups.iter().take(count.into());
    pickups.filter_map(|pickup| Some((Point::read(pickup)?, pickup)))
}

/// The sphere of each pickup of the game's table that the game can collect in this frame:
/// one that is not gone, that the last frame drew and that has a radius above 0. Buzz's
/// chest can be 8 world units from it for each step of its radius plus `COLLECT`.
pub fn pickups(table: &[u8]) -> impl Iterator<Item = Ellipsoid> + '_ {
    entries(table).filter_map(|(Point { x, y, z }, pickup)| {
        let [flags] = field(pickup, PICKUP_FLAGS)?;
        let collected = y != GONE && flags & DRAWN != 0 && flags & RADIUS != 0;
        // A pickup's position is in world units.
        let middle = [x, y, z].map(|part| part as f32);
        let reach = 8 * (i32::from(flags & RADIUS) + COLLECT);
        collected.then(|| Ellipsoid::sphere(middle, reach as f32))
    })
}

/// Red, green and blue of the volume of a particle that the game tests against Buzz's
/// chest, by what a touch does to him, which goes by the sprite sheet. Nothing for a sheet
/// whose touch does nothing. `period` is that of the particle's tiles.
fn touch_color(sheet: u8, period: u8) -> Option<[u8; 3]> {
    Some(match sheet {
        COIN => PICKUP_COLOR,
        // A hit, also where his spin throws the particle back.
        0 | 1 | 4 | 5 | 19 | 21 | 51 | 52 | 54 | 55 => HURTS,
        // A hit only while he is on the ground.
        7 | 53 => HURTS_ON_GROUND,
        // Only while he is on the ground: a surface that hurts him, or low traction.
        PUDDLE => match period / 2 {
            90..=93 => HURTS_ON_GROUND,
            94..=97 => LOW_TRACTION,
            _ => return None,
        },
        _ => return None,
    })
}

/// A particle of the game's table that has a life.
struct Particle {
    /// Whether a frame queues a sprite for it: it has a sprite sheet.
    sprite: bool,
    /// Whether Buzz's spin throws it back, by its sprite sheet.
    thrown: bool,
    /// For one that the game tests against Buzz's chest, and whose touch does something:
    /// the volume of that test, with its color.
    volume: Option<(Ellipsoid, [u8; 3])>,
}

/// The particles of the game's table that have a life, in the order of the table. The game
/// touches one with a life above 0 and with `touches_buzz` while Buzz's chest is inside an
/// upright ellipsoid around it, whose half axes are the width of its sprite plus 100 world
/// units along X and Z and twice that along Y. A volume has `more` world units beside the
/// 100.
fn living(table: &[u8], more: i32) -> impl Iterator<Item = Particle> + '_ {
    let (particles, _) = table.as_chunks::<PARTICLE>();
    particles.iter().filter_map(move |particle| {
        let short = |at| field(particle, at).map(i16::from_le_bytes);
        let byte = |at| field(particle, at).map(|[byte]| byte);
        let (life, sheet) = (short(PARTICLE_LIFETIME)?, byte(PARTICLE_SHEET)?);
        if life == 0 {
            return None;
        }
        let tested = life > 0 && short(PARTICLE_FLAGS)? as u16 & TOUCHES_BUZZ != 0;
        let color = touch_color(sheet, byte(PARTICLE_PERIOD)?).filter(|_| tested);
        let Point { x, y, z } = Point::read(particle)?;
        // The game holds the square of the sum against its distances.
        let reach = (i32::from(short(PARTICLE_WIDTH)?) + CATCH + more).abs() as f32;
        let volume = Ellipsoid {
            centre: world([x, y, z]),
            half: [reach, 2.0 * reach, reach],
            yaw: 0,
        };
        Some(Particle {
            sprite: sheet != 0,
            thrown: THROWN.contains(&sheet),
            volume: color.map(|color| (volume, color)),
        })
    })
}

/// The volume of each particle of the game's table that the game tests against Buzz's
/// chest, with its red, green and blue: red where a touch hurts him, light red where it
/// hurts him only while he is on the ground, yellow for the coin that a killed actor left,
/// which he collects, and the cyan of the level's faces with low traction for a puddle
/// that gives the ground under him that surface.
pub fn particles(table: &[u8]) -> impl Iterator<Item = (Ellipsoid, [u8; 3])> + '_ {
    living(table, 0).filter_map(|particle| particle.volume)
}

/// The volume of each particle of the game's table that the game tests against Buzz's
/// chest and that his spin throws back, with `more` world units of reach beside the 100.
pub fn thrown(table: &[u8], more: i32) -> impl Iterator<Item = Ellipsoid> + '_ {
    let thrown = living(table, more).filter(|particle| particle.thrown);
    thrown.filter_map(|particle| Some(particle.volume?.0))
}

/// For each sprite of a particle that a frame queues, in the order in which the game queues
/// them, which is that of its table: whether the particle has a volume. The game queues a
/// sprite for each particle with a life and a sprite sheet.
pub fn sprites(table: &[u8]) -> impl Iterator<Item = bool> + '_ {
    let sprites = living(table, 0).filter(|particle| particle.sprite);
    sprites.map(|particle| particle.volume.is_some())
}

/// The link of each pickup of the game's table that is no sprite, behind which the level's
/// scene has its model, and whether the pickup is there: one that is gone has its model
/// too, without a size or, as the Cosmic Shield that Buzz has on, around him.
pub fn models(table: &[u8]) -> impl Iterator<Item = (u8, bool)> + '_ {
    entries(table).filter_map(|(place, pickup)| {
        let [link] = field(pickup, PICKUP_LINK)?;
        (link >= MODEL).then_some((link, place.y != GONE))
    })
}

/// The link of each part that the table names for a level file, with the part of the
/// view that shows its thing.
pub fn named(file: i32) -> impl Iterator<Item = (u8, Owner)> {
    let here = move |level: u8| level == 0 || i32::from(level) == file;
    let lines = MODELS.iter().filter(move |(_, level, _)| here(*level));
    lines.flat_map(|&(owner, _, links)| links.iter().map(move |link| (*link, owner)))
}

/// The part of the scene behind each link, by the address of the matrix that the game's
/// walk of the scene queues it with, and what came with the link. A link that the scene
/// lacks and one without a part have none. `scene` is the address of the scene, and
/// `read` copies game memory from an address into the bytes and says whether it could.
pub fn parts<'a, T: 'a>(
    scene: u32,
    links: impl Iterator<Item = (u8, T)> + 'a,
    mut read: impl FnMut(u32, &mut [u8]) -> bool + 'a,
) -> impl Iterator<Item = (u32, T)> + 'a {
    let mut word = move |address: u32| {
        let mut bytes = [0; 4];
        read(address, &mut bytes).then(|| u32::from_le_bytes(bytes))
    };
    let table = word(scene.wrapping_add(SCENE_LINKS));
    // A number with a sign, as the game compares it.
    let count = word(scene.wrapping_add(SCENE_LINKS + 4)).map_or(0, |count| count as i32);
    links.filter_map(move |(link, with)| {
        if i32::from(link) >= count {
            return None;
        }
        let link = table?.wrapping_add(LINK * u32::from(link));
        let part = word(link.wrapping_add(LINK_PART))?;
        (part != 0).then(|| (part.wrapping_add(PART_MATRIX), with))
    })
}

/// The list that the game's function draws in the place of the game's own list of its
/// actors, which has Buzz last. A hidden actor is a stand-in, an actor whose flags lack
/// `visible`, at its own place in the list, by which the game finds its pose. `own` has
/// the entries of the game's list, and what is behind the 0 that ends it does not count.
pub fn list(own: &[u32; LIST], buzz: u32, stand_in: u32, hide: [bool; 2]) -> [u32; LIST + 1] {
    let [actors, buzz_too] = hide;
    let mut list = [0; LIST + 1];
    let drawn = own.iter().take_while(|actor| **actor != 0);
    for (entry, &actor) in list.iter_mut().zip(drawn) {
        let hidden = if actor == buzz { buzz_too } else { actors };
        *entry = if hidden { stand_in } else { actor };
    }
    list
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeSet;

    use belt_data::{Primitive, TypeRef};

    use super::super::tests::{positions, random};
    use super::*;
    use crate::shadow_boxes::tests::{field as type_field, mask};

    /// An actor of the game's table: its position, its yaw, its clip, its flags, its hit
    /// cooldown and the address of its bodies, with its velocity.
    pub fn actor(numbers: [i32; 8], velocity: [i32; 3]) -> [u8; ACTOR] {
        let [x, y, z, yaw, clip, flags, cooldown, bodies] = numbers;
        let mut actor = [0; ACTOR];
        let velocity = velocity.map(i32::to_le_bytes);
        actor[ACTOR_VELOCITY..][..12].copy_from_slice(velocity.as_flattened());
        for (at, number) in [(ACTOR_POSITION, x), (4, y), (8, z), (ACTOR_BODIES, bodies)] {
            actor[at..][..4].copy_from_slice(&number.to_le_bytes());
        }
        let shorts = [
            (ACTOR_YAW, yaw),
            (ACTOR_CLIP, clip),
            (ACTOR_FLAGS, flags),
            (ACTOR_COOLDOWN, cooldown),
        ];
        for (at, number) in shorts {
            actor[at..][..2].copy_from_slice(&(number as i16).to_le_bytes());
        }
        actor
    }

    /// The table of the pickups with a count and these entries, each a position and flags.
    fn pickup_table(count: u16, entries: &[([i32; 3], u8)]) -> Vec<u8> {
        let mut table = vec![0; PICKUP_TABLE];
        table[PICKUP_COUNT..][..2].copy_from_slice(&count.to_le_bytes());
        let places = table[PICKUP_ENTRIES..].chunks_mut(PICKUP);
        for (entry, (position, flags)) in places.zip(entries) {
            let position = position.map(i32::to_le_bytes);
            entry[..12].copy_from_slice(position.as_flattened());
            entry[PICKUP_FLAGS] = *flags;
        }
        table
    }

    /// An entry of the table of the particles: its position, its lifetime, the width of
    /// its sprite, the period of its tiles, its sprite sheet and its flags.
    pub type Entry = ([i32; 3], i16, i16, u8, u8, u16);

    /// The table of the particles with these entries.
    pub fn particle_table(entries: &[Entry]) -> Vec<u8> {
        let mut table = vec![0; PARTICLE_TABLE];
        let particles = table.chunks_mut(PARTICLE).zip(entries);
        for (entry, (position, lifetime, width, period, sheet, flags)) in particles {
            let position = position.map(i32::to_le_bytes);
            entry[..12].copy_from_slice(position.as_flattened());
            entry[PARTICLE_LIFETIME..][..2].copy_from_slice(&lifetime.to_le_bytes());
            entry[PARTICLE_WIDTH..][..2].copy_from_slice(&width.to_le_bytes());
            entry[PARTICLE_PERIOD] = *period;
            entry[PARTICLE_SHEET] = *sheet;
            entry[PARTICLE_FLAGS..][..2].copy_from_slice(&flags.to_le_bytes());
        }
        table
    }

    /// The shapes of an ellipsoid in the color of an actor whose touch costs nothing.
    fn made(shape: Ellipsoid) -> Shapes {
        let mut shapes = Shapes::default();
        shape.add(&mut shapes, HARMLESS).unwrap();
        shapes
    }

    #[test]
    fn body_of_a_clip() {
        // 398, 378.8 and 181.6 world units, around a centre 217 world units above the robot.
        let robot = [0_i16, -6944, 0, 0, 256, 269, 561, 248].map(i16::to_le_bytes);
        let body = Ellipsoid {
            centre: world([16000, -10144, 9600]),
            half: world([12736, 12120, 5811]),
            yaw: 0,
        };
        let at = [16000, -3200, 9600];
        let touched = Ellipsoid::body(robot.as_flattened(), at, 0, TOUCH);
        assert_eq!(touched, Some(body));
        // While Buzz spins and after the impact of a stomp: 400 in the place of 150.
        let spin = Ellipsoid::body(robot.as_flattened(), at, 0, touch(21, 0, 0));
        let half = world([20736, 19733, 9462]);
        assert_eq!(spin.map(|body| body.half), Some(half));
        assert_eq!(touch(20, -119, -30), TOUCH);
        assert_eq!([touch(0, -120, 0), touch(0, 60, -31)], [SPIN; 2]);

        // A body lies behind the actor by its third number and beside it by its first,
        // and turns against the actor's yaw.
        let clip = [100_i16, -3296, 64, 1, 321, 317, 256, 315].map(i16::to_le_bytes);
        let clip = clip.as_flattened();
        let body = Ellipsoid {
            centre: world([936, 1704, 3100]),
            half: world([11866, 12016, 14880]),
            yaw: -1024,
        };
        let turned = |yaw| Ellipsoid::body(clip, [1000, 5000, 3000], yaw, TOUCH);
        assert_eq!(turned(1024), Some(body));
        // An eighth of a turn: 115.97 and 25.46 units for the 100 and the 64.
        let centre = |yaw| turned(yaw).map(|body| body.centre);
        assert_eq!(centre(512), Some(world([884, 1704, 3025])));
        assert_eq!(centre(-512), Some(world([975, 1704, 2884])));

        // A scale of 0 is no ellipsoid, and neither is a record that is cut off.
        let flat = [0_i16, 0, 0, 8, 550, 0, 725, 595].map(i16::to_le_bytes);
        assert_eq!(Ellipsoid::body(flat.as_flattened(), [0; 3], 0, TOUCH), None);
        assert_eq!(Ellipsoid::body(&clip[..BODY - 1], [0; 3], 0, TOUCH), None);
    }

    #[test]
    fn actors_that_buzz_can_touch() {
        // A robot whose touch hurts, in its clip 3. One that recovers from a hit. One that
        // the update does not have in its list, one without `touchable`, and one whose hit
        // cooldown is negative. A robot in its hit cooldown, in a clip before the first.
        let bodies = 0x0060_0000;
        let actors = [
            actor(
                [100, 200, 300, -1024, 3, 0x0183, 0, bodies],
                [-70_000, 64, 70_001],
            ),
            actor([1, 2, 3, 4, 0, 0x0082, 0, bodies], [0; 3]),
            actor([0, 0, 0, 0, 0, 0x0181, 0, bodies], [0; 3]),
            actor([0, 0, 0, 0, 0, 0x0103, 0, bodies], [0; 3]),
            actor([0, 0, 0, 0, 0, 0x0183, -1, bodies], [0; 3]),
            actor([0, 0, 0, 0, -1, 0x0183, 30, bodies], [0; 3]),
        ];
        let touched = Vec::from_iter(super::actors(actors.as_flattened()));
        let robot = Actor {
            position: [100, 200, 300],
            velocity: [-70_000, 64, 70_001],
            yaw: -1024,
            body: 0x0060_0030,
            hurts: true,
        };
        let recovers = Actor {
            position: [1, 2, 3],
            velocity: [0; 3],
            yaw: 4,
            body: 0x0060_0000,
            hurts: false,
        };
        let cooling = Actor {
            position: [0; 3],
            velocity: [0; 3],
            yaw: 0,
            body: 0x005F_FFF0,
            hurts: true,
        };
        assert_eq!(touched, [robot, recovers, cooling]);
        assert_ne!(robot.color(), recovers.color());
        // A table that is cut off has the actors that are whole.
        let cut = &actors.as_flattened()[..2 * ACTOR - 1];
        assert_eq!(Vec::from_iter(super::actors(cut)), [robot]);
    }

    #[test]
    fn shape_of_an_ellipsoid() {
        let shape = Ellipsoid {
            centre: [10.0, -20.0, 30.0],
            half: [3.0, 4.0, 5.0],
            yaw: 0,
        };
        let shapes = made(shape);
        let (faces, rings) = (positions(&shapes.triangles), positions(&shapes.lines));
        let (faces, rings) = (faces.as_chunks::<3>().0, rings.as_chunks::<2>().0);
        assert_eq!((faces.len(), rings.len()), (STEPS * STEPS, 3 * STEPS));
        // Every point is on the ellipsoid, by its distance along each of the three axes.
        let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
        let on = |point: &[f32; 3], shape: &Ellipsoid, axes: [[f32; 3]; 3]| {
            let from = [0, 1, 2].map(|part| point[part] - shape.centre[part]);
            let along = axes.map(|axis| (0..3).map(|part| from[part] * axis[part]).sum::<f32>());
            let parts = (0..3).map(|axis| (along[axis] / shape.half[axis]).powi(2));
            close(parts.sum(), 1.0)
        };
        let level = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let points = [faces.as_flattened(), rings.as_flattened()];
        assert!(points.concat().iter().all(|point| on(point, &shape, level)));
        // The faces and the rings reach the end of each half axis.
        for (axis, (middle, half)) in shape.centre.iter().zip(shape.half).enumerate() {
            for points in points {
                let parts = points.iter().map(|point| point[axis]);
                let (low, high) = (parts.clone().reduce(f32::min), parts.reduce(f32::max));
                assert!(close(low.unwrap(), middle - half));
                assert!(close(high.unwrap(), middle + half));
            }
        }
        // The faces close the surface: every edge of a triangle with an area is an edge
        // of one more, which has it the other way round. A band at the top and at the
        // bottom has one triangle without an area in each face.
        let whole = |point: &[f32; 3]| point.map(|part| (part * 1024.0).round() as i32);
        let mut edges = Vec::new();
        for triangle in faces {
            let [a, b, c] = triangle.each_ref().map(whole);
            if a != b && b != c && c != a {
                edges.extend([(a, b), (b, c), (c, a)]);
            }
        }
        assert_eq!(edges.len(), 3 * (STEPS * STEPS - 2 * STEPS));
        let mut pairs = edges.iter().map(|(from, to)| (*to, *from));
        assert!(pairs.all(|pair| edges.contains(&pair)));
        // Each ring is closed: a segment starts where the one before it ends.
        for ring in rings.as_chunks::<STEPS>().0 {
            let starts = ring.iter().skip(1).chain(ring.first());
            let mut joints = ring.iter().zip(starts);
            assert!(joints.all(|([_, end], [start, _])| whole(end) == whole(start)));
        }

        // A quarter turn takes the third half axis to +X and the first to -Z.
        let turned = Ellipsoid { yaw: 1024, ..shape };
        let axes = [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]];
        let shapes = made(turned);
        let (faces, rings) = (&shapes.triangles, &shapes.lines);
        assert_eq!((faces.len(), rings.len()), (3 * STEPS * STEPS, 6 * STEPS));
        let points = [positions(faces), positions(rings)].concat();
        assert!(points.iter().all(|point| on(point, &turned, axes)));
        assert!(!points.iter().all(|point| on(point, &turned, level)));
        // A point is inside up to the end of each half axis, both ways.
        for (axis, half) in axes.into_iter().zip(turned.half) {
            for reach in [half, -half] {
                let at = |share: f32| [0, 1, 2].map(|part| share * reach * axis[part]);
                let at = |share: f32| [0, 1, 2].map(|part| turned.centre[part] + at(share)[part]);
                assert!(turned.contains(at(0.99)) && !turned.contains(at(1.01)));
            }
        }
        // Without the yaw the third half axis lies along +Z, and the first along +X.
        assert!(shape.contains([10.0, -20.0, 34.9]) && !shape.contains([14.9, -20.0, 30.0]));
        // The faces let through what is behind them, and the rings do not.
        assert!(faces.iter().all(|vertex| vertex.color == 0x58FF_BE28));
        assert!(rings.iter().all(|vertex| vertex.color == 0xFFFF_BE28));
    }

    #[test]
    fn buzz_and_his_chest() {
        let buzz = [6400, -3200, 9600];
        // 125 world units around a point 131 world units above his position.
        let around = Ellipsoid {
            centre: [200.0, -231.0, 300.0],
            half: [125.0; 3],
            yaw: 0,
        };
        assert_eq!(sphere(buzz), around);
        let arms = [
            [[178.0, -330.0, 300.0], [222.0, -330.0, 300.0]],
            [[200.0, -352.0, 300.0], [200.0, -308.0, 300.0]],
            [[200.0, -330.0, 278.0], [200.0, -330.0, 322.0]],
        ];
        assert_eq!(cross(buzz), arms);
    }

    #[test]
    fn pickups_that_the_game_collects() {
        // A coin and a battery that the last frame drew. A coin that it did not draw, a
        // locked powerup, a pickup that is gone, and an entry beyond the count.
        let entries = [
            ([100, -200, 300], 0x80 | 17),
            ([-1, -2, -3], 0x80 | 28),
            ([0; 3], 17),
            ([0; 3], 0x80),
            ([0, GONE, 0], 0x80 | 17),
            ([7, 8, 9], 0x80 | 17),
        ];
        let table = pickup_table(5, &entries);
        let coin = Ellipsoid::sphere([100.0, -200.0, 300.0], 248.0);
        let battery = Ellipsoid::sphere([-1.0, -2.0, -3.0], 336.0);
        assert_eq!(Vec::from_iter(pickups(&table)), [coin, battery]);
        // A count beyond the table ends with the table, and a table that is cut off with
        // its last whole entry.
        let table = pickup_table(u16::MAX, &entries);
        assert_eq!(pickups(&table).count(), 3);
        let cut = PICKUP_ENTRIES + 2 * PICKUP - 1;
        assert_eq!(pickups(&table[..cut]).count(), 1);
        assert_eq!(pickups(&table[..1]).count(), 0);
    }

    #[test]
    fn particles_that_the_game_tests() {
        // The coin of a robot in the update of its kill, as the game has it, and the shot
        // of a flying robot. A flame, which has no sprite sheet. A puddle with low
        // traction, one that hurts, and a wave on the ground. A coin whose life is over, a
        // spark, which the game does not test, a shot that Buzz's spin has thrown back,
        // and a coin with another width in the last entry of the table.
        let robot = [194_774, 54_909, -339_001];
        let mut entries = [([0; 3], 0, 0, 0, 0, 0); 64];
        entries[0] = (robot, 399, 70, 2, COIN, 0x03E2);
        entries[1] = ([32, 64, 96], 110, 120, 200, 5, 0x03A3);
        entries[2] = ([0; 3], 120, 180, 200, 0, 0x0382);
        entries[3] = ([0; 3], 100, 250, 188, PUDDLE, 0x02B2);
        entries[4] = ([0; 3], 160, 250, 180, PUDDLE, 0x02B2);
        entries[5] = ([0; 3], 120, 350, 200, 53, 0x03BA);
        entries[6] = ([4, 5, 6], 0, 70, 2, COIN, 0x03E2);
        entries[7] = ([7, 8, 9], 30, 100, 200, 5, 0x0220);
        entries[8] = ([7, 8, 9], 50, 120, 200, 5, 0x03A1);
        entries[63] = ([64, -64, 32], 1, -150, 2, COIN, TOUCHES_BUZZ);
        let table = particle_table(&entries);
        let upright = |centre, reach: f32| Ellipsoid {
            centre,
            half: [reach, 2.0 * reach, reach],
            yaw: 0,
        };
        let coin = [194_774.0 / 32.0, 54_909.0 / 32.0, -339_001.0 / 32.0];
        let volumes = [
            (upright(coin, 170.0), PICKUP_COLOR),
            (upright([1.0, 2.0, 3.0], 220.0), HURTS),
            (upright([0.0; 3], 280.0), HURTS),
            (upright([0.0; 3], 350.0), LOW_TRACTION),
            (upright([0.0; 3], 350.0), HURTS_ON_GROUND),
            (upright([0.0; 3], 450.0), HURTS_ON_GROUND),
            (upright([2.0, -2.0, 1.0], 50.0), PICKUP_COLOR),
        ];
        assert_eq!(Vec::from_iter(particles(&table)), volumes);
        // Buzz's spin throws back the shot alone, which has a sheet of the five. With 32
        // world units more reach its volume has 252.
        assert_eq!(Vec::from_iter(thrown(&table, 0)), [volumes[1].0]);
        let more = [upright([1.0, 2.0, 3.0], 252.0)];
        assert_eq!(Vec::from_iter(thrown(&table, 32)), more);
        // A particle of each of the five sheets, and the sheets beside them.
        for sheet in 0..=u8::MAX {
            let table = particle_table(&[([0; 3], 1, 0, 0, sheet, TOUCHES_BUZZ)]);
            let count = usize::from([4, 5, 51, 52, 55].contains(&sheet));
            assert_eq!(thrown(&table, 0).count(), count, "{sheet}");
        }
        // A frame queues a sprite for each but the flame and the coin whose life is over,
        // in the order of the table: whether it is that of a particle with a volume.
        let queued = [true, true, true, true, true, false, false, true];
        assert_eq!(Vec::from_iter(sprites(&table)), queued);
        // A table that is cut off has the particles of its whole entries.
        assert_eq!(particles(&table[..PARTICLE_TABLE - 1]).count(), 6);
        assert_eq!(sprites(&table[..PARTICLE_TABLE - 1]).count(), 7);
        assert_eq!(sprites(&table[..PARTICLE - 1]).count(), 0);
    }

    /// The kinds of particles that have `touches_buzz` in the game's table of the kinds,
    /// and the kind 85, to which the code of the dinosaur gives it: each with its sprite
    /// sheet and its period, which a spawn doubles. Every one has a color.
    #[test]
    fn colors_of_the_kinds_that_the_game_tests() {
        let kinds = [
            (12, 21, 100),
            (14, 22, 94),
            (25, 0, 100),
            (34, 0, 100),
            (38, 5, 100),
            (56, 22, 90),
            (61, 16, 1),
            (63, 5, 100),
            (67, 52, 100),
            (69, 0, 100),
            (76, 5, 100),
            (80, 51, 100),
            (84, 52, 99),
            (85, 19, 4),
            (86, 52, 100),
            (89, 0, 100),
            (92, 4, 100),
            (93, 5, 100),
            (96, 52, 100),
            (97, 4, 100),
            (102, 53, 100),
            (104, 54, 100),
            (108, 52, 100),
            (109, 52, 98),
            (114, 5, 98),
            (116, 7, 100),
            (119, 55, 100),
            (120, 53, 94),
            (124, 1, 2),
        ];
        for (kind, sheet, period) in kinds {
            let color = match kind {
                61 => PICKUP_COLOR,
                14 => LOW_TRACTION,
                56 | 102 | 116 | 120 => HURTS_ON_GROUND,
                _ => HURTS,
            };
            assert_eq!(touch_color(sheet, 2 * period), Some(color), "{kind}");
        }
        // A sheet without a case in the game's test, and a puddle with another surface.
        assert_eq!(touch_color(17, 200), None);
        assert_eq!(
            [touch_color(PUDDLE, 178), touch_color(PUDDLE, 196)],
            [None; 2]
        );
        // The four colors tell the four meanings apart.
        let colors = [HURTS, HURTS_ON_GROUND, PICKUP_COLOR, LOW_TRACTION];
        assert!((0..4).all(|a| (0..a).all(|b| colors[a] != colors[b])));
    }

    #[test]
    fn parts_of_the_scene_behind_links() {
        // A scene with 0x80 links. A coin, two pickups that are models, one that is gone,
        // one whose link has no part of the scene, and one beyond the scene's links.
        let (scene, links) = (0x00B0_0000, 0x00C0_0000);
        let mut table = pickup_table(6, &[([0; 3], 17); 6]);
        table[PICKUP_ENTRIES + 3 * PICKUP + 4..][..4].copy_from_slice(&GONE.to_le_bytes());
        let entries = table[PICKUP_ENTRIES..].chunks_mut(PICKUP);
        for (entry, link) in entries.zip([5, 0x30, 0x7F, 0x31, 0x32, 0x80]) {
            entry[PICKUP_LINK] = link;
        }
        let part = |link: u32| links + LINK * link + LINK_PART;
        let memory = |count: u32| {
            let words = [
                (scene + SCENE_LINKS, links),
                (scene + SCENE_LINKS + 4, count),
                (part(5), 0x00D0_0400),
                (part(0x30), 0x00D0_0000),
                (part(0x7F), 0x00D0_0100),
                (part(0x31), 0x00D0_0200),
                (part(0x32), 0),
                (part(0x80), 0x00D0_0300),
            ];
            move |address: u32, bytes: &mut [u8]| {
                let word = words.iter().find(|(at, _)| *at == address);
                word.is_some_and(|(_, word)| {
                    bytes.copy_from_slice(&word.to_le_bytes());
                    true
                })
            }
        };
        // The pickups that are models, by their links, and the one that is gone says so.
        let pickups = [
            (0x30, true),
            (0x7F, true),
            (0x31, false),
            (0x32, true),
            (0x80, true),
        ];
        assert_eq!(Vec::from_iter(models(&table)), pickups);
        // Each part is the matrix behind its link, 0x30 bytes into it.
        let found = |scene, count| Vec::from_iter(parts(scene, models(&table), memory(count)));
        let (first, second) = ((0x00D0_0030, true), (0x00D0_0130, true));
        let (gone, last) = ((0x00D0_0230, false), (0x00D0_0330, true));
        assert_eq!(found(scene, 0x80), [first, second, gone]);
        assert_eq!(found(scene, 0x81), [first, second, gone, last]);
        // The count of the links has a sign.
        assert_eq!(found(scene, 0x31), [first]);
        assert!(found(scene, u32::MAX).is_empty());
        // No scene, and one that cannot be read.
        assert!(found(0, 0x80).is_empty() && found(scene + 1, 0x80).is_empty());
        // A table that is cut off has the models of its whole entries.
        let cut = &table[..PICKUP_ENTRIES + 2 * PICKUP - 1];
        assert_eq!(models(cut).count(), 0);
        let cut = &table[..PICKUP_ENTRIES + 2 * PICKUP];
        assert_eq!(models(cut).count(), 1);
        // Any link has its part, with what came with it: one below those of the pickups
        // too, as that of a cannon or of Buzz's arm.
        let links = [(5, 'a'), (0x32, 'b'), (0x7F, 'c')].into_iter();
        let found = Vec::from_iter(parts(scene, links, memory(0x80)));
        assert_eq!(found, [(0x00D0_0430, 'a'), (0x00D0_0130, 'c')]);
    }

    #[test]
    fn parts_of_a_scene_that_the_table_names() {
        // A frame has room for every link of the table.
        let links = MODELS.iter().map(|(.., links)| links.len());
        assert_eq!(links.sum::<usize>(), NAMED);
        // A level has its own parts and those of every level, each link once.
        let arm = [45, 46, 47].map(|link| (link, Owner::Buzz));
        assert_eq!(Vec::from_iter(named(1)), arm);
        assert_eq!(named(11).count(), 3 + 2 + 24);
        assert_eq!(named(14).last(), Some((28, Owner::Scenery)));
        for file in 0..=16 {
            let links = Vec::from_iter(named(file).map(|(link, _)| link));
            assert_eq!(BTreeSet::from_iter(&links).len(), links.len(), "{file}");
        }
    }

    #[test]
    fn list_of_the_drawn_actors() {
        let (buzz, stand_in) = (0x0052_F300, 0x1000_0000);
        let mut own = [0; LIST];
        own[..3].copy_from_slice(&[0x0052_C840, 0x0052_C8DC, buzz]);
        // What is behind the end of the game's list is left from an earlier frame.
        own[4] = 0x0052_C978;
        let drawn = |hide| {
            let list = list(&own, buzz, stand_in, hide);
            assert!(list[3..].iter().all(|entry| *entry == 0));
            [list[0], list[1], list[2]]
        };
        assert_eq!(drawn([false, false]), [own[0], own[1], buzz]);
        assert_eq!(drawn([true, false]), [stand_in, stand_in, buzz]);
        assert_eq!(drawn([false, true]), [own[0], own[1], stand_in]);
        assert_eq!(drawn([true, true]), [stand_in; 3]);
        // A list of all 64 actors and Buzz ends behind them.
        let mut full = [0x0052_C840; LIST];
        full[LIST - 1] = buzz;
        let list = list(&full, buzz, stand_in, [true, false]);
        assert_eq!(list[LIST - 2..], [stand_in, buzz, 0]);
    }

    /// The agent must not end the game for what the game holds, whatever that is.
    #[test]
    fn shapes_of_damaged_tables() {
        let random = random();
        let part = || [0, i32::MIN, i32::MAX, random(usize::MAX) as i32][random(4)];
        let points = |shape: Ellipsoid| {
            let shapes = made(shape);
            shapes.triangles.len() + shapes.lines.len()
        };
        let mut table = vec![0; ACTOR_TABLE];
        for round in 0..300 {
            for byte in &mut table {
                *byte = [0, 1, 0x7F, 0x80, 0xFF, random(256) as u8][random(6)];
            }
            // A table that the game cannot read whole, in every fourth round.
            let length = [random(table.len()), table.len()][(round % 4).min(1)];
            let table = &table[..length];
            for actor in actors(table) {
                let touch = touch(part(), part(), part());
                Ellipsoid::body(table, actor.position, actor.yaw, touch).map(points);
            }
            let (place, yaw) = ([(); 3].map(|()| part()), random(1 << 16) as i16);
            Ellipsoid::body(table, place, yaw, part()).map(points);
            let volumes = particles(table).map(|(volume, _)| volume);
            let volumes = volumes.chain(thrown(table, 32));
            thrown(table, 32).all(|volume| volume.contains(world(place)));
            let spheres = pickups(table).chain(volumes).map(points);
            assert_eq!(spheres.sum::<usize>() % (3 * STEPS * STEPS + 6 * STEPS), 0);
            sprites(table).count();
            // Game memory that has any bytes, where it can be read at all.
            let read = |_, bytes: &mut [u8]| {
                bytes.fill(random(256) as u8);
                random(4) != 0
            };
            parts(part() as u32, models(table), read).count();
            points(sphere(place));
            cross(place);
            if let Some(own) = table.as_chunks::<4>().0.first_chunk() {
                let hide = [random(2) == 0, random(2) == 0];
                list(&own.map(u32::from_le_bytes), part() as u32, 0, hide);
            }
        }
    }

    #[test]
    fn layouts_of_the_type_table() {
        let table = belt_data::type_table();
        let (byte, short, long) = (Primitive::U8, Primitive::I16, Primitive::I32);
        let (actor, buzz) = ("Toy2::CreatureActor", "Toy2::BuzzActor");
        let (pickups, pickup) = ("Toy2::Collectables::PickupTable", "Toy2::Levels::Type63");
        let (scene, link) = ("NGNLoader::NGNImage", "Nu3D::Link::Linker");
        let (part, model) = ("Nu3D::Link::DynamicScaler", "Nu3D::Primitive");
        let particle = "Nu3D::Particles::ParticleInstance";
        let fields = [
            (actor, "transform.pos.x", ACTOR_POSITION, long),
            (actor, "transform.pos.y", ACTOR_POSITION + 4, long),
            (actor, "transform.pos.z", ACTOR_POSITION + 8, long),
            (actor, "transform.angles.yaw", ACTOR_YAW, short),
            (actor, "primaryAnimIdx", ACTOR_CLIP, short),
            (actor, "actorFlags", ACTOR_FLAGS, short),
            (actor, "velX", ACTOR_VELOCITY, long),
            (actor, "gravityVel", ACTOR_VELOCITY + 4, long),
            (actor, "velForward", ACTOR_VELOCITY + 8, long),
            (actor, "damageCooldownTimer", ACTOR_COOLDOWN, short),
            (actor, "attachBone", ACTOR_BODIES, long),
            // The game reads the flags of Buzz, the last of its list, as those of an actor,
            // and the agent reads his position at the start of his actor.
            (buzz, "actorFlags", ACTOR_FLAGS, short),
            (buzz, "transform.pos.x", ACTOR_POSITION, long),
            (buzz, "transform.pos.y", ACTOR_POSITION + 4, long),
            (buzz, "transform.pos.z", ACTOR_POSITION + 8, long),
            (pickups, "recordCount", PICKUP_COUNT, Primitive::U16),
            (pickup, "pos.x", 0, long),
            (pickup, "pos.y", 4, long),
            (pickup, "pos.z", 8, long),
            (pickup, "props.linkId", PICKUP_LINK, byte),
            (pickup, "props.flags", PICKUP_FLAGS, byte),
            (particle, "pos.x", 0, long),
            (particle, "pos.y", 4, long),
            (particle, "pos.z", 8, long),
            (particle, "lifetime", PARTICLE_LIFETIME, short),
            (particle, "width", PARTICLE_WIDTH, short),
            (particle, "unkByte1", PARTICLE_PERIOD, byte),
            (particle, "spriteSheet", PARTICLE_SHEET, byte),
            (particle, "renderFlags", PARTICLE_FLAGS, short),
            (scene, "maxLinkId", SCENE_LINKS as usize + 4, long),
            // The radius without which the game leaves a model out.
            (model, "originRadius", 0x30, Primitive::F32),
        ];
        for (ty, path, offset, primitive) in fields {
            let expected = (offset, TypeRef::Primitive(primitive));
            assert_eq!(type_field(&table, ty, path), expected, "{ty}.{path}");
        }
        let array = |of: TypeRef, length| TypeRef::Array {
            array: Box::new(of),
            length,
        };
        let entries = (
            PICKUP_ENTRIES,
            array(TypeRef::Named(pickup.into()), PICKUPS as _),
        );
        assert_eq!(type_field(&table, pickups, "data"), entries);
        let named = |ty: &str| TypeRef::Named(ty.into());
        let pointer = |ty: &str| TypeRef::Pointer {
            pointer: Box::new(named(ty)),
        };
        // A link leads to its part of the scene, whose matrix the game queues.
        let links = (SCENE_LINKS as usize, pointer(link));
        assert_eq!(type_field(&table, scene, "links"), links);
        let linked = (LINK_PART as usize, pointer(part));
        assert_eq!(type_field(&table, link, "dynamicScaler"), linked);
        let matrix = (PART_MATRIX as usize, named("_D3DMATRIX"));
        assert_eq!(type_field(&table, part, "transformMatrix"), matrix);
        let sizes = [
            (actor, ACTOR),
            (pickups, PICKUP_TABLE),
            (pickup, PICKUP),
            (particle, PARTICLE),
            (link, LINK as usize),
            (model, PRIMITIVE),
        ];
        for (ty, size) in sizes {
            assert_eq!(table.types[ty].size as usize, size, "{ty}");
        }

        // The bits of the flags, by their names in the values files.
        let bits = [
            ("actor-flags", "active", u32::from(ACTIVE)),
            ("actor-flags", "touchable", TOUCHABLE.into()),
            ("actor-flags", "contact_damage", CONTACT_DAMAGE.into()),
            ("pickup", "radius", RADIUS.into()),
            ("pickup", "drawn", DRAWN.into()),
            ("particle", "touches_buzz", TOUCHES_BUZZ.into()),
        ];
        for (set, name, bit) in bits {
            assert_eq!(mask(set, name), bit, "{name}");
        }

        // The tables and the numbers of a frame, as every executable has them. The game's
        // own list of the actors that it draws is one of 64 addresses.
        let actors = array(TypeRef::Named(actor.into()), 64);
        assert_eq!(table.size_of(&actors) as usize, ACTOR_TABLE);
        let particles = array(TypeRef::Named(particle.into()), 64);
        assert_eq!(table.size_of(&particles) as usize, PARTICLE_TABLE);
        let globals = [
            ("Toy2::g_levelActors", actors),
            ("Toy2::Collectables::g_pickupTable", named(pickups)),
            ("Nu3D::Particles::g_particleInstances", particles),
            ("Toy2::g_buzzActor", named(buzz)),
            ("Toy2::Actor::g_activeActorArray", array(pointer(actor), 64)),
            ("NGNLoader::g_ngnImage", pointer(scene)),
            ("Toy2::Buzz::g_spinTimer", TypeRef::Primitive(long)),
            ("Toy2::Buzz::g_spinCharge", TypeRef::Primitive(long)),
            ("Toy2::Buzz::g_groundSlamTicker", TypeRef::Primitive(long)),
        ];
        assert_eq!([SPIN_TIMER, SPIN_CHARGE, STOMP_TIMER, SCENE], [4; 4]);
        for symbols in belt_data::symbol_tables() {
            for (name, ty) in &globals {
                assert_eq!(symbols.symbols[*name].ty.as_ref(), Some(ty), "{name}");
            }
        }
    }
}
