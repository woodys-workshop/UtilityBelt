//! The level state: Buzz, the actors and the pickups of the level that is played, read once
//! per frame for every panel.

use std::f64::consts::TAU;
use std::ops::Range;

use belt_features::collision_view::volumes::{CHEST, COLLECT};

use crate::memory::Memory;
use crate::model::{Model, integer};

const CREATURES: &str = "Toy2::Actor::CreatureId";
/// The creatures of the bosses: those of the ten levels with tokens and of the five boss
/// levels.
const BOSSES: [&str; 14] = [
    "TINMAN", "2_ZKITE", "2_DRILL", "3_CLOWN", "3_DINO", "5_BBUGGY", "3_GUNSP", "4_GUNSL",
    "6_PROSP", "5_SMITH", "2_SLIME", "5_BI", "5_ZPOD", "5_ZEMP",
];
/// Why a read has no level: the game is in its menus, a level has ended and the next one
/// has not started, or bytes that the level state needs are on their way.
pub const NOT_LOADED: &str = "No level is loaded";
const NOT_STARTED: &str = "The level has not started";
pub const READING: &str = "Reading the level";
/// A pickup with a link below this is a sprite, and every sprite of the levels is a coin.
const SPRITES: u8 = 48;
/// The Y of a pickup that is gone.
const GONE: i32 = i32::MIN;
/// The 15 levels in the order of the level select, which numbers them from 1: the name of
/// each as the game writes it, and the number of its level file, which is another order.
pub const LEVELS: [(&str, i32); 15] = [
    ("Andy's House", 1),
    ("Andy's Neighborhood", 2),
    ("Bombs Away", 6),
    ("Construction Yard", 4),
    ("Alleys and Gullies", 5),
    ("Slime Time", 3),
    ("Al's Toy Barn", 7),
    ("Al's Space Land", 8),
    ("Toy Barn Encounter", 9),
    ("Elevator Hop", 10),
    ("Al's Penthouse", 11),
    ("The Evil Emperor Zurg", 12),
    ("Airport Infiltration", 13),
    ("Tarmac Trouble", 14),
    ("Final Showdown", 15),
];
/// How near the game's camera has to be to the bounding sphere of an actor for the actor
/// to be active whatever the camera looks at, in units: 3,200 world units.
pub const ACTIVE: i32 = 400 * 256;
/// The level file and the phase of an actor that the game has active wherever its camera
/// is: Bombs Away, and RC in its race.
const ALL_ACTIVE: i32 = 6;
const RACE: i32 = 202;
/// Buzz has left the level when he is more than this many units below its death plane:
/// there the game kills him, unless his health is below 0.
const BELOW: i32 = 0x2000;
/// The game's test of an actor's sphere against the camera's view, and where its code
/// names the first plane that it reads: `mov ebx, ADDRESS`, at this offset. It reads six
/// planes in a row from there, in the game's own code the third and the next of its eight.
const TEST: &str = "Nu3D::Frustum::TestSphereAllPlanes";
const NAMES_PLANES: u32 = 0x18;
const MOV_EBX: u8 = 0xBB;
const TESTED: usize = 6;
const OWN: &str = "Nu3D::Viewport::g_frustumData.leftRightPlane";

/// The reader of the level state.
pub struct World {
    /// The address and the size of each global that every frame reads.
    file: (u32, u32),
    buzz: (u32, u32),
    action: (u32, u32),
    actors: (u32, u32),
    spawns: (u32, u32),
    count: (u32, u32),
    pickups: (u32, u32),
    meshes: (u32, u32),
    transition: (u32, u32),
    timer: (u32, u32),
    camera: (u32, u32),
    lens: (u32, u32),
    cull: (u32, u32),
    plane: (u32, u32),
    /// The instruction of the game's test that names its planes, and the game's own planes
    /// there.
    test: (u32, u32),
    own: u32,
    /// The fields that are read of each struct.
    buzz_fields: Fields<9>,
    actor: Fields<13>,
    spawn: Fields<1>,
    pickup: Fields<5>,
    mesh: Fields<1>,
    camera_fields: Fields<6>,
    lens_fields: Fields<2>,
    normal: Fields<3>,
    /// The bits `active` and `contact_damage` of an actor's flags and `radius` of a
    /// pickup's.
    active: u16,
    contact_damage: u16,
    radius: u8,
    /// The creatures of the bosses.
    bosses: Vec<i16>,
    /// The way to the kind of a pickup: the address of the pointer to the level's object
    /// list, the offsets of the list's entries and of an object's pointer to its
    /// descriptions, and the bytes of the id in the third description.
    objects: u32,
    entries: u32,
    descriptions: u32,
    id: (u32, u32),
    addresses: Addresses,
    /// Whether the last read had a played level, the number of its visit, and the kinds of
    /// its pickups once they are read.
    played: bool,
    visit: u32,
    kinds: Option<Vec<Kind>>,
}

impl World {
    /// Resolves the names that the level state needs. The error names the one that is
    /// missing.
    pub fn new(model: &Model) -> Result<Self, String> {
        let offset = |ty: &str, field: &str| {
            Ok::<_, String>(Fields::new(model, ty, [field])?.ranges[0].start as u32)
        };
        let creature = |name: &&str| {
            // A spawn record holds the creature in one byte.
            let creature = (0..=255).find(|&creature| creature_name(model, creature) == *name);
            creature.ok_or_else(|| format!("no creature {name}"))
        };
        let buzz = [
            ".transform.pos.x",
            ".transform.pos.y",
            ".transform.pos.z",
            ".transform.angles.yaw",
            ".gravityVel",
            ".health",
            ".jumpState",
            ".respawnPos.y",
            ".supportGraceTimer",
        ];
        let actor = [
            ".creatureId",
            ".transform.pos.x",
            ".transform.pos.y",
            ".transform.pos.z",
            ".transform.angles.yaw",
            ".actorPhase",
            ".actorFlags",
            ".areaIndex",
            ".boundingOffset.x",
            ".boundingOffset.y",
            ".boundingOffset.z",
            ".boundingSphereRadius",
            ".visibilityDistance",
        ];
        let pickup = [
            ".pos.x",
            ".pos.y",
            ".pos.z",
            ".props.linkId",
            ".props.flags",
        ];
        let camera = [
            ".pos.x",
            ".pos.y",
            ".pos.z",
            ".angles.pitch",
            ".angles.yaw",
            ".roll",
        ];
        let (transform, instance) = (
            "Nu3D::Camera::ActiveCameraTransform",
            "Nu3D::Camera::CameraInstance",
        );
        let action_state = "Toy2::Buzz::g_buzzActionState";
        let actor_flags = "Toy2::g_levelActors[0].actorFlags";
        let spawn_flags = "RawLoader::g_creatureListRam[0].entCtrl.actorFlags";
        let pickup_flags = "Toy2::Collectables::g_pickupTable.data[0].props.flags";
        let description = Fields::new(model, "Toy2::Levels::ObjectDesc", [".id"])?;
        let id = &description.ranges[0];
        let pickups = model.range("Toy2::Collectables::g_pickupTable.data")?;
        Ok(Self {
            file: model.range("Toy2::g_levelFileIndex")?,
            buzz: model.range("Toy2::g_buzzActor")?,
            action: model.range(action_state)?,
            actors: model.range("Toy2::g_levelActors")?,
            spawns: model.range("RawLoader::g_creatureListRam")?,
            count: model.range("Toy2::Collectables::g_pickupTable.recordCount")?,
            pickups,
            meshes: model.range("Toy2::Collision::g_collisionMeshInstances")?,
            transition: model.range("Toy2::g_levelTransition")?,
            timer: model.range("Toy2::g_levelTransitionTimer")?,
            camera: model.range("Toy2::Camera::g_activeCameraTransform")?,
            // The copy that the game makes of a camera for every use of it: in a played
            // level it is the camera of the level's picture between two updates.
            lens: model.range("Nu3D::Camera::g_secondaryCamera")?,
            cull: model.range("Toy2::Levels::g_type63CullDistance")?,
            plane: model.range("Toy2::Collision::g_worldMaxY")?,
            // The opcode and the four bytes of the address.
            test: (model.address(TEST)? + NAMES_PLANES, 5),
            own: model.address(OWN)?,
            buzz_fields: Fields::new(model, "Toy2::BuzzActor", buzz)?,
            actor: Fields::new(model, "Toy2::CreatureActor", actor)?,
            spawn: Fields::new(model, "RawLoader::CreatureListRam", [".entCtrl.actorFlags"])?,
            pickup: Fields::new(model, "Toy2::Levels::Type63", pickup)?,
            mesh: Fields::new(
                model,
                "Toy2::Collision::CollisionMeshInstance",
                [".collisionTree"],
            )?,
            camera_fields: Fields::new(model, transform, camera)?,
            lens_fields: Fields::new(model, instance, [".fovRadians", ".aspectHOverW"])?,
            normal: Fields::new(model, "Plane", [".normal.x", ".normal.y", ".normal.z"])?,
            active: mask(model, actor_flags, "active")? as u16,
            contact_damage: mask(model, spawn_flags, "contact_damage")? as u16,
            radius: mask(model, pickup_flags, "radius")? as u8,
            bosses: BOSSES.iter().map(creature).collect::<Result<_, _>>()?,
            objects: model.address("Toy2::Levels::g_objectListBase")?,
            entries: offset("Toy2::Levels::ObjectList", ".entries")?,
            descriptions: offset("Toy2::Levels::Object", ".desc")?,
            // The game's classification reads the third description.
            id: ((2 * description.size + id.start) as u32, id.len() as u32),
            addresses: Addresses {
                position: model.address("Toy2::g_buzzActor.transform.pos")?,
                speeds: model.address("Toy2::g_buzzActor.velX")?,
                jump_state: model.address("Toy2::g_buzzActor.jumpState")?,
                grounded_timer: model.address("Toy2::g_buzzActor.supportGraceTimer")?,
                removal_timer: model.address("Toy2::g_levelActors[0].killTimer")?,
                area_index: model.address("Toy2::g_levelActors[0].areaIndex")?,
                actor_size: model.range("Toy2::g_levelActors[0]")?.1,
                pickups: pickups.0,
                pickup_size: model.range("Toy2::Collectables::g_pickupTable.data[0]")?.1,
                visible: mask(model, actor_flags, "visible")? as u16,
                drawn: mask(model, pickup_flags, "drawn")? as u8,
                held: [
                    mask(model, action_state, "zipline")?,
                    mask(model, action_state, "swing")?,
                    mask(model, action_state, "grappling_hook")?,
                ],
            },
            played: false,
            visit: 0,
            kinds: None,
        })
    }

    /// Once per frame, before the panels draw: asks the frame's read for what the level
    /// state needs and returns the level as the last read has it, or the reason why there
    /// is none.
    pub fn read(&mut self, memory: &Memory) -> Result<Level, String> {
        // Every range is asked for before the first that is missing ends the frame.
        let get = |(address, length)| memory.get(address, length).map_err(reason);
        let [file, buzz, action] = [self.file, self.buzz, self.action].map(get);
        let [actors, spawns, count] = [self.actors, self.spawns, self.count].map(get);
        let [pickups, meshes] = [self.pickups, self.meshes].map(get);
        let [transition, timer] = [self.transition, self.timer].map(get);
        let [camera, lens, cull, plane] = [self.camera, self.lens, self.cull, self.plane].map(get);
        let test = get(self.test);
        let (file, action) = (integer(file?, true) as i32, integer(action?, false));
        let (transition, timer) = (integer(transition?, true), integer(timer?, true));
        let [x, y, z, yaw, velocity_y, health, jump, respawn_y, grounded] =
            self.buzz_fields.values(buzz?);

        // A menu has no collision trees.
        let loaded = self.mesh.rows(meshes?).iter().any(|&[tree]| tree != 0);
        // A level is played until a transition is set and its timer has run out. Until the
        // next one starts, Buzz stays where he was: all zero before the first.
        let started = (transition == 0 || timer != 0) && [x, y, z, yaw] != [0; 4];
        if !(loaded && started) {
            self.played = false;
            return Err(if loaded { NOT_STARTED } else { NOT_LOADED }.into());
        }
        // A visit begins: the kinds of its pickups are read again.
        if !self.played {
            (self.played, self.visit, self.kinds) = (true, self.visit + 1, None);
        }

        let lens = self.lens_fields.values(lens?);
        let view = self.view(memory, test?, lens)?;
        let camera = Camera::new(self.camera_fields.values(camera?), view);
        // The frame draws a pickup within a quarter of this number, in steps of 16 world
        // units.
        let pickups_within = 16 * (integer(cull?, true) as i32 / 4);

        let mut pickups = self.pickup.rows(pickups?);
        pickups.truncate(integer(count?, false) as usize);
        if self.kinds.is_none() {
            self.kinds = Some(self.classify(memory, &pickups)?);
        }
        let kinds = self.kinds.as_deref().unwrap_or_default();
        let pickups = pickups.iter().zip(kinds).enumerate();
        let pickups = pickups.map(|(index, (&[x, y, z, link, flags], &kind))| Pickup {
            index,
            kind,
            position: (y != GONE).then_some([x, y, z]),
            radius: (flags as u8 & self.radius) >> self.radius.trailing_zeros(),
            link: link as u8,
            flags: flags as u8,
        });

        // The spawn record of a slot is the entry with its number.
        let spawns = self.spawn.rows(spawns?);
        let actors = self.actor.rows(actors?).into_iter().zip(spawns);
        // The game takes a slot as in use while its creature is above 0.
        let actors = actors.enumerate().filter(|(_, (actor, _))| actor[0] > 0);
        let actors = actors.map(|(slot, (actor, [spawned]))| {
            let [creature, x, y, z, yaw, phase, flags, area, ..] = actor;
            let [.., dx, dy, dz, radius, draw_distance] = actor;
            // A distance decides whether an actor is active, unless it is dead or removed,
            // with which the game does not update it, or active everywhere.
            let decides = phase > 0 && area >= 0 && file != ALL_ACTIVE && phase != RACE;
            // Its bounding sphere as the update takes it: the centre without a check of the
            // sum, and the radius and the camera's distance from the centre in steps of 256
            // units, with the squares of the three axes added up in 32 bits.
            let centre = [x.wrapping_add(dx), y.wrapping_add(dy), z.wrapping_add(dz)];
            let radius = 256 * (radius >> 3);
            let apart = [0, 1, 2].map(|axis| {
                let step = camera.position[axis].wrapping_sub(centre[axis]) >> 8;
                step.wrapping_mul(step)
            });
            let apart = apart[0].wrapping_add(apart[1]).wrapping_add(apart[2]);
            Actor {
                slot,
                creature: creature as i16,
                position: [x, y, z],
                yaw: yaw as i16,
                phase: phase as i16,
                flags: flags as u16,
                area: area as i8,
                active: flags as u16 & self.active != 0,
                // A script clears the bit of a live actor while it recovers from a hit.
                enemy: spawned as u16 & self.contact_damage != 0,
                boss: self.bosses.contains(&(creature as i16)),
                visible_within: decides.then_some(4 * 32 * draw_distance),
                sphere: decides.then_some((centre, radius)),
                near: apart < ((radius + ACTIVE) >> 8).pow(2),
            }
        });

        Ok(Level {
            file,
            visit: self.visit,
            hooked: memory.status.is_some_and(|status| status.hooked),
            transition: transition as i16,
            death_plane: integer(plane?, true) as i32,
            buzz: Buzz {
                position: [x, y, z],
                yaw: yaw as i16,
                velocity_y,
                health: health as i16,
                jump: jump as i16,
                action: action as u32,
                respawn_y,
                grounded: grounded != 0,
            },
            camera,
            actors: actors.collect(),
            pickups: pickups.collect(),
            pickups_within,
            addresses: self.addresses,
        })
    }

    /// The tangents of half the view across and upward that the game tests an actor with.
    /// The instruction of the test names its planes. The game makes its own from the lens,
    /// and they are not read: while a frame is drawn, their sides are those of a portal.
    /// Other planes are read, as those that ToyStory2Fix puts there for its option
    /// `OriginalActivationRange`. Where they cannot be read, the view is that of the lens.
    fn view(&self, memory: &Memory, test: &[u8], lens: [i32; 2]) -> Result<[f64; 2], String> {
        let lens = tangents(lens);
        let [MOV_EBX, planes @ ..] = test else {
            return Ok(lens);
        };
        let planes = integer(planes, false) as u32;
        if planes == self.own {
            return Ok(lens);
        }
        match memory.get(planes, (TESTED * self.normal.size) as u32) {
            Ok(planes) => Ok(sides(&self.normal.rows(planes))),
            Err("") => Err(READING.into()),
            Err(_) => Ok(lens),
        }
    }

    /// The kind of each pickup. A model has it in the third description of its object,
    /// which is three pointers from the level's object list, as the game's classification
    /// reads it. The read of each frame leads one pointer further.
    fn classify(&self, memory: &Memory, pickups: &[[i32; 5]]) -> Result<Vec<Kind>, String> {
        let pointer = |address| Ok::<_, &str>(integer(memory.get(address, 4)?, false) as u32);
        let list = pointer(self.objects);
        let classify = |&[.., link, _]: &[i32; 5]| {
            let link = link as u8;
            if link < SPRITES {
                return Ok(Kind::Coin);
            }
            // A stale pointer can lie at the end of the address space.
            let entry = list?.wrapping_add(self.entries + 4 * u32::from(link));
            let object = pointer(entry)?;
            let descriptions = pointer(object.wrapping_add(self.descriptions))?;
            let id = memory.get(descriptions.wrapping_add(self.id.0), self.id.1)?;
            Ok(kind(integer(id, true)))
        };
        // Every pickup is asked for before the first that is missing ends the frame.
        let kinds = Vec::from_iter(pickups.iter().map(classify));
        kinds.into_iter().collect::<Result<_, _>>().map_err(reason)
    }
}

/// Why a range has no bytes. The frame's read gives no reason while they are on their way.
fn reason(text: &str) -> String {
    let reason = if text.is_empty() { READING } else { text };
    reason.into()
}

/// The bits of a name in the flag value at a place, by the values files.
fn mask(model: &Model, place: &str, name: &str) -> Result<u32, String> {
    let (_, ty) = model.typed(place, None)?;
    model.mask(&ty, name)
}

/// The tangents of half the view across and upward of a lens: the field of view in radians
/// and the height of the picture over its width, each as the bits of a float.
fn tangents(lens: [i32; 2]) -> [f64; 2] {
    let [fov, aspect] = lens.map(|bits| f64::from(f32::from_bits(bits as u32)));
    let upward = (fov / 2.0).tan();
    [upward / aspect, upward]
}

/// The tangents of half the view across and upward of the planes of the game's test, each
/// by its normal, as the bits of three floats: two planes across the view, then its left,
/// its right, its upper and its lower side.
fn sides(normals: &[[i32; 3]]) -> [f64; 2] {
    let normal = |plane: usize| normals[plane].map(|bits| f64::from(f32::from_bits(bits as u32)));
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // Two sides lie at the angle between the normal of one and the opposite of the other's.
    [(2, 3), (4, 5)].map(|(side, other)| {
        let (side, other) = (normal(side), normal(other));
        let cosine = dot(side, other) / (dot(side, side) * dot(other, other)).sqrt();
        ((1.0 + cosine) / (1.0 - cosine)).sqrt()
    })
}

/// The kind of a pickup that is a model, by the id that the game's classification reads.
/// The game takes every id that it does not know as a part: these are the five ids of the
/// parts in the levels.
fn kind(id: i64) -> Kind {
    match id {
        32 => Kind::Battery,
        18 => Kind::ExtraLife,
        19 => Kind::GreenLaser,
        // 36 is the see-through shape of a collected token.
        36 | 72 => Kind::Token,
        6 => Kind::Hint,
        31 | 50 | 80 => Kind::ChallengeCollectible,
        38 | 40 | 41 | 48 | 53 => Kind::Part,
        60 => Kind::CosmicShield,
        39 => Kind::RocketBoots,
        30 => Kind::DiskLauncher,
        20 => Kind::HoverBoots,
        100 => Kind::GrapplingHook,
        _ => Kind::Unknown,
    }
}

/// The level that is played.
#[derive(Debug, PartialEq, Eq, Default)]
pub struct Level {
    /// The number of the level file, `Toy2::g_levelFileIndex`: 1 to 15.
    pub file: i32,
    /// Goes up each time a level starts to be played.
    pub visit: u32,
    /// Whether the hook is installed, by the status of the read.
    pub hooked: bool,
    /// `Toy2::g_levelTransition`: 0 while the level is played on. Any other number ends
    /// the level, or is the death of Buzz.
    pub transition: i16,
    /// The death plane, `Toy2::Collision::g_worldMaxY`: the largest Y of the level's
    /// collision faces, in units.
    pub death_plane: i32,
    pub buzz: Buzz,
    /// The game's camera: it decides which actors are active and which pickups are drawn,
    /// not Buzz.
    pub camera: Camera,
    /// The slots in use, in their order.
    pub actors: Vec<Actor>,
    /// The entries of the pickup table, in their order.
    pub pickups: Vec<Pickup>,
    /// How far the camera can be from a pickup on the ground plane, at any height, while
    /// the frame draws the pickup, in world units: 6,656. Only a drawn pickup is collected,
    /// and only the model of a drawn pickup spins. On the side of larger X and of larger Z
    /// the frame draws up to 15 world units farther.
    pub pickups_within: i32,
    /// Where the actions write. For `actions.rs` alone.
    pub addresses: Addresses,
}

impl Level {
    /// How many actors the game updates, and how many of these are visible: the readouts
    /// Active actor count and Visible actor count of the common list.
    pub fn counts(&self) -> (usize, usize) {
        let active = self.actors.iter().filter(|actor| actor.active);
        let visible = active
            .clone()
            .filter(|actor| actor.flags & self.addresses.visible != 0);
        (active.count(), visible.count())
    }

    /// Whether the last frame drew a pickup: its flags have `drawn`.
    pub fn drawn(&self, pickup: &Pickup) -> bool {
        pickup.flags & self.addresses.drawn != 0
    }

    /// Whether Buzz is in the void, as players call it: beyond the death plane while no
    /// level transition has begun. That is the game's own test of whether to kill him, and
    /// with a health below 0 it does not: he falls on below the level.
    pub fn in_void(&self) -> bool {
        self.transition == 0 && self.buzz.position[1] >= self.void_from()
    }

    /// The first Y of the void, in units: one beyond those that the death plane lets a
    /// Buzz have whose health is 0 or more.
    pub fn void_from(&self) -> i32 {
        self.death_plane.saturating_add(BELOW + 1)
    }

    /// Whether a pickup is in Buzz's reach as the game tests it: the game collects such a
    /// pickup once a frame has drawn it.
    pub fn in_reach(&self, pickup: &Pickup) -> bool {
        let band = self.band(pickup, self.buzz.position[1]);
        band.is_some_and(|(reached, _)| reached)
    }

    /// The game's test of whether a pickup is in Buzz's reach, for a Buzz at his X and Z
    /// with the Y `y`: whether it holds, and the first and the last Y around `y` between
    /// which it stays as it is. The game takes the distance from his chest in steps of 8
    /// world units and adds up its squares in 32 bits, and the test holds while that sum is
    /// below the square of the pickup's radius plus 14. So it holds near the pickup, and
    /// again in bands far above and below it, where the sum is negative or has wrapped to a
    /// small number: the first band begins 370,728 world units from the pickup. Nothing for
    /// a pickup that is gone or has the radius 0: it is never in reach.
    pub fn band(&self, pickup: &Pickup, y: i32) -> Option<(bool, [i64; 2])> {
        const WRAP: i64 = 1 << 32;
        let place = pickup.position.filter(|_| pickup.radius != 0)?;
        let [x, _, z] = self.buzz.position.map(|part| part >> 5);
        // The squares of the steps on X and Z, as the game adds them up.
        let ground = [(x, place[0]), (z, place[2])].map(|(chest, pickup)| {
            let step = chest.wrapping_sub(pickup) >> 3;
            step.wrapping_mul(step) as u32
        });
        let ground = i64::from(ground[0].wrapping_add(ground[1]));
        // The Y of Buzz from which his chest is at the pickup's height: the vertical step
        // is 0 there, and one more with every 256 units.
        let origin = 32 * (i64::from(place[1]) + i64::from(CHEST / 32));
        let step = (i64::from(y) - origin).div_euclid(256);
        // With half of 2^32 added to it, the sum of the squares passes the test while what
        // it has beyond a multiple of 2^32 is below this.
        let passes = WRAP / 2 + (i64::from(pickup.radius) + i64::from(COLLECT)).pow(2);
        let sum = step * step + ground + WRAP / 2;
        let (whole, reached) = (sum - sum % WRAP, sum % WRAP < passes);
        // The sums of this band, or of this gap between two bands, as squares of the
        // vertical step.
        let [first, last] = match reached {
            true => [whole, whole + passes - 1],
            false => [whole + passes, whole + WRAP - 1],
        }
        .map(|sum| sum - ground - WRAP / 2);
        // The steps with these squares on the side of the pickup where Buzz is, or on both
        // sides where the squares begin at 0.
        let far = last.isqrt();
        let near = match first > 0 {
            true => (first - 1).isqrt() + 1,
            false => -far,
        };
        let [first, last] = match step < 0 {
            true => [-far, -near],
            false => [near, far],
        };
        Some((reached, [origin + 256 * first, origin + 256 * last + 255]))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Buzz {
    /// In units.
    pub position: [i32; 3],
    /// In angle units.
    pub yaw: i16,
    /// His vertical speed, in units a tick: above 0 while he falls.
    pub velocity_y: i32,
    pub health: i16,
    /// The jump state: 0 while he is in no jump.
    pub jump: i16,
    /// The action state, a flag value of the set `buzz-action`.
    pub action: u32,
    /// The Y of his respawn point, where he returns after a death, in units.
    pub respawn_y: i32,
    /// Whether he stands on something: his grounded timer is not 0.
    pub grounded: bool,
}

/// The game's camera as the update of the actors takes it, `Toy2::Camera::
/// g_activeCameraTransform`, with the view that the game tests an actor with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Camera {
    /// In units.
    pub position: [i32; 3],
    /// In angle units. A positive pitch looks down, and a yaw of 0 along +Z.
    pub pitch: i16,
    pub yaw: i16,
    pub roll: i16,
    /// The tangents of half the view across and of half the view upward, in 4096ths: 5,254
    /// and 2,955 for a picture of 16 by 9, which are 52.06 and 35.81 degrees, and 3,940
    /// across for one of 4 by 3, 43.89 degrees.
    pub across: i32,
    pub upward: i32,
}

impl Camera {
    /// The camera of a transform and of a view: the tangents of half of it across and
    /// upward.
    fn new([x, y, z, pitch, yaw, roll]: [i32; 6], view: [f64; 2]) -> Self {
        // A lens that is no lens gives no view, and neither do planes that are none.
        let [across, upward] = view.map(|tangent| match tangent.is_finite() {
            true => (tangent * 4096.0).round() as i32,
            false => 0,
        });
        Self {
            position: [x, y, z],
            pitch: pitch as i16,
            yaw: yaw as i16,
            roll: roll as i16,
            across,
            upward,
        }
    }

    /// A ray of the view, as a direction of the length 1 in the coordinates of the level,
    /// in which Y points down: `x` and `y` say where it is in the view, each from -1 at one
    /// edge to 1 at the other. The view is the pyramid of these rays, with its tip at
    /// `position`.
    pub fn ray(&self, x: f64, y: f64) -> [f32; 3] {
        let turn = |angle: i16| (f64::from(angle) * TAU / 4096.0).sin_cos();
        let ((sp, cp), (sy, cy), (sr, cr)) = (turn(self.pitch), turn(self.yaw), turn(self.roll));
        // The game pitches, then yaws, then turns by the roll around the level's Z axis.
        let rolled = |[x, y, z]: [f64; 3]| [x * cr - y * sr, x * sr + y * cr, z];
        let [right, up, ahead] = [
            [cy, 0.0, -sy],
            [-sp * sy, cp, -sp * cy],
            [cp * sy, sp, cp * cy],
        ]
        .map(rolled);
        let (across, upward) = (
            f64::from(self.across) / 4096.0,
            f64::from(self.upward) / 4096.0,
        );
        let ray =
            [0, 1, 2].map(|axis| ahead[axis] + x * across * right[axis] + y * upward * up[axis]);
        let length = ray.iter().map(|part| part * part).sum::<f64>().sqrt();
        ray.map(|part| (part / length) as f32)
    }

    /// The four edges of the view, in an order in which each lies beside the next and the
    /// last beside the first.
    pub fn edges(&self) -> [[f32; 3]; 4] {
        [(-1.0, 1.0), (1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)].map(|(x, y)| self.ray(x, y))
    }
}

/// An actor slot in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Actor {
    /// 0 to 63.
    pub slot: usize,
    /// A value of `Toy2::Actor::CreatureId`.
    pub creature: i16,
    /// In units.
    pub position: [i32; 3],
    /// In angle units.
    pub yaw: i16,
    /// Below 100 it is the health.
    pub phase: i16,
    /// A flag value of the set `actor-flags`.
    pub flags: u16,
    /// The area index: negative while the actor is removed.
    pub area: i8,
    /// The game updates the actor: its flags have `active`.
    pub active: bool,
    /// The flags of its spawn record have `contact_damage`.
    pub enemy: bool,
    /// Its creature is one of the 14 bosses.
    pub boss: bool,
    /// How far the game's camera can be from the actor's position while it sees the actor,
    /// in units. An actor that is not within `ACTIVE` of the camera is active only while
    /// the camera sees it. Nothing for an actor for which no distance decides: a dead or
    /// removed one is never active, and one of Bombs Away or in the phase of RC's race is
    /// active everywhere.
    pub visible_within: Option<i32>,
    /// Its bounding sphere, as the game holds it against the sphere of `ACTIVE` around its
    /// camera: its centre and its radius, in units. The game holds a sphere of that radius
    /// around the actor's position against the camera's view. Nothing for an actor for
    /// which no distance decides.
    pub sphere: Option<([i32; 3], i32)>,
    /// The camera is within `ACTIVE` of that sphere, by the game's steps. An actor that is
    /// active and near is active whatever the camera looks at, and one that is active and
    /// not near because the camera sees it.
    pub near: bool,
}

impl Actor {
    /// Whether the actor is removed: a negative area index hides it and stops it.
    pub fn removed(&self) -> bool {
        self.area < 0
    }
}

/// An entry of the pickup table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pickup {
    /// Its entry of `Toy2::Collectables::g_pickupTable`.
    pub index: usize,
    pub kind: Kind,
    /// In world units. `None` while the pickup is gone.
    pub position: Option<[i32; 3]>,
    /// `radius` of its flags: 0 for the pickup of a locked powerup.
    pub radius: u8,
    /// Its link, and its flags, a flag value of the set `pickup`: what `collect` copies.
    pub link: u8,
    pub flags: u8,
}

/// The kind of a pickup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Coin,
    Battery,
    ExtraLife,
    GreenLaser,
    Token,
    Hint,
    ChallengeCollectible,
    Part,
    CosmicShield,
    RocketBoots,
    DiskLauncher,
    HoverBoots,
    GrapplingHook,
    Unknown,
}

impl Kind {
    /// The kind as the panels and the `world` command show it.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Coin => "coin",
            Kind::Battery => "battery",
            Kind::ExtraLife => "extra life",
            Kind::GreenLaser => "green laser",
            Kind::Token => "token",
            Kind::Hint => "hint",
            Kind::ChallengeCollectible => "challenge collectible",
            Kind::Part => "part for Mr. Potato Head",
            Kind::CosmicShield => "Cosmic Shield",
            Kind::RocketBoots => "Rocket Boots",
            Kind::DiskLauncher => "Disk Launcher",
            Kind::HoverBoots => "Hover Boots",
            Kind::GrapplingHook => "Grappling Hook",
            Kind::Unknown => "unknown",
        }
    }
}

/// The name of a creature as the panels and the `world` command show it: its name in the
/// enum `Toy2::Actor::CreatureId` without `CREATURE_`, as in `SHEEP`, or else its number.
pub fn creature_name(model: &Model, creature: i16) -> String {
    let number = i32::from(creature).to_le_bytes();
    // A value of the enum is its number, then its name if it has one: `6 CREATURE_SHEEP`.
    let value = model.named(CREATURES).map(|ty| model.value(&ty, &number));
    match value.unwrap_or_default().split_once(" CREATURE_") {
        Some((_, name)) => name.to_owned(),
        None => creature.to_string(),
    }
}

/// What is selected for the whole window: a place in units, a pickup by its index or an
/// actor by its slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    Nothing,
    Place([i32; 3]),
    Pickup(usize),
    Actor(usize),
}

/// What the actions need of the connected game besides the level: the addresses that they
/// write to, the sizes that lead from the first actor and pickup to another, and bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Addresses {
    /// Buzz's position, the first of his five speeds, his jump state, which his floor
    /// contact follows, and his grounded timer.
    pub position: u32,
    pub speeds: u32,
    pub jump_state: u32,
    pub grounded_timer: u32,
    /// The removal timer and the area index of the actor in slot 0, and the size of an
    /// actor.
    pub removal_timer: u32,
    pub area_index: u32,
    pub actor_size: u32,
    /// The first entry of the pickup table, and the size of an entry.
    pub pickups: u32,
    pub pickup_size: u32,
    /// The bit `visible` of an actor's flags, and the bit `drawn` of a pickup's.
    pub visible: u16,
    pub drawn: u8,
    /// The bits `zipline`, `swing` and `grappling_hook` of Buzz's action state.
    pub held: [u32; 3],
}

/// Where some scalar fields are in a struct of the game.
pub struct Fields<const N: usize> {
    /// The size of the struct.
    pub size: usize,
    /// The bytes of each field in the struct.
    pub ranges: [Range<usize>; N],
}

impl<const N: usize> Fields<N> {
    /// Resolves the fields of the struct `ty` by their paths, as in `.origin.x`. The error
    /// names what is missing.
    pub fn new(model: &Model, ty: &str, paths: [&str; N]) -> Result<Self, String> {
        let named = model.named(ty)?;
        let scalars = model.scalars(&named);
        let mut ranges = [const { 0..0 }; N];
        for (range, path) in ranges.iter_mut().zip(paths) {
            let scalar = scalars.iter().find(|(scalar, ..)| scalar == path);
            let (_, bytes, _) = scalar.ok_or_else(|| format!("no field {ty}{path}"))?;
            *range = bytes.clone();
        }
        let size = model.size(&named) as usize;
        Ok(Self { size, ranges })
    }

    /// The fields of one struct, as signed numbers.
    pub fn values(&self, bytes: &[u8]) -> [i32; N] {
        let value = |range: &Range<usize>| integer(&bytes[range.clone()], true) as i32;
        self.ranges.each_ref().map(value)
    }

    /// The fields of each struct of an array.
    pub fn rows(&self, bytes: &[u8]) -> Vec<[i32; N]> {
        let structs = bytes.chunks_exact(self.size);
        structs.map(|bytes| self.values(bytes)).collect()
    }
}

#[cfg(test)]
pub mod tests {
    use std::sync::LazyLock;

    use super::*;
    use crate::link;
    use crate::model::tests::us;

    const BASE: u32 = 0x0040_0000;
    /// Inside the game's level arena, where a level has its objects.
    const OBJECTS: u32 = 0x0060_0000;

    /// A game with the hook installed, whose memory is the image of the US executable.
    struct Game {
        model: Model,
        image: link::tests::Game,
    }

    impl Game {
        /// Writes a number at a place.
        fn set(&mut self, place: &str, number: i64) {
            self.image.set(&self.model, place, number);
        }

        /// Writes the numbers of the fields of a struct of the type `ty` at an address.
        fn fill<const N: usize>(&mut self, at: u32, ty: &str, fields: [&str; N], to: [i32; N]) {
            let fields = Fields::new(&self.model, ty, fields).unwrap();
            self.image.put(at, &fields, to);
        }

        /// Puts a creature into a slot, with the flags of its spawn record.
        fn actor(&mut self, slot: u32, numbers: [i32; 8], spawned: i32) {
            let fields = [
                ".creatureId",
                ".transform.pos.x",
                ".transform.pos.y",
                ".transform.pos.z",
                ".transform.angles.yaw",
                ".actorPhase",
                ".actorFlags",
                ".areaIndex",
            ];
            let (actors, size) = self.model.range("Toy2::g_levelActors[0]").unwrap();
            self.fill(actors + slot * size, "Toy2::CreatureActor", fields, numbers);
            let spawn = format!("RawLoader::g_creatureListRam[{slot}].entCtrl.actorFlags");
            self.set(&spawn, spawned.into());
        }

        /// Puts the game's camera at a place, with its pitch, its yaw and its roll.
        fn camera(&mut self, [x, y, z]: [i32; 3], [pitch, yaw, roll]: [i32; 3]) {
            let fields = [
                ".pos.x",
                ".pos.y",
                ".pos.z",
                ".angles.pitch",
                ".angles.yaw",
                ".roll",
            ];
            let (at, _) = self
                .model
                .range("Toy2::Camera::g_activeCameraTransform")
                .unwrap();
            let transform = "Nu3D::Camera::ActiveCameraTransform";
            self.fill(at, transform, fields, [x, y, z, pitch, yaw, roll]);
        }

        /// Has the game's test of an actor's sphere name the planes at an address.
        fn tests(&mut self, planes: u32) {
            let at = self.model.place(TEST).unwrap().0 + NAMES_PLANES;
            self.image.write(at, &[MOV_EBX]);
            self.image.write(at + 1, &planes.to_le_bytes());
        }

        /// Puts six planes at an address, each by its normal.
        fn planes(&mut self, at: u32, normals: [[f32; 3]; TESTED]) {
            let fields = [".normal.x", ".normal.y", ".normal.z"];
            for (at, normal) in (at..).step_by(16).zip(normals) {
                let bits = normal.map(|part| part.to_bits() as i32);
                self.fill(at, "Plane", fields, bits);
            }
        }

        /// Writes numbers into fields of the actor of a slot.
        fn alter<const N: usize>(&mut self, slot: u32, fields: [&str; N], to: [i32; N]) {
            let (actors, size) = self.model.range("Toy2::g_levelActors[0]").unwrap();
            self.fill(actors + slot * size, "Toy2::CreatureActor", fields, to);
        }

        /// Puts a pickup into an entry of the pickup table: its position, link and flags.
        /// A model gets an object whose third description has the id.
        fn pickup(&mut self, index: u32, numbers: [i32; 5], id: i32) {
            let fields = [
                ".pos.x",
                ".pos.y",
                ".pos.z",
                ".props.linkId",
                ".props.flags",
            ];
            let place = format!("Toy2::Collectables::g_pickupTable.data[{index}]");
            let (entry, _) = self.model.range(&place).unwrap();
            self.fill(entry, "Toy2::Levels::Type63", fields, numbers);
            let link = numbers[3] as u32;
            let (object, descriptions) =
                (OBJECTS + 0x1000 + 32 * link, OBJECTS + 0x8000 + 64 * link);
            let list = Fields::new(&self.model, "Toy2::Levels::ObjectList", [".entries"]).unwrap();
            let entry = OBJECTS + list.ranges[0].start as u32 + 4 * link;
            self.image.write(entry, &object.to_le_bytes());
            self.fill(
                object,
                "Toy2::Levels::Object",
                [".desc"],
                [descriptions as i32],
            );
            let third = Fields::new(&self.model, "Toy2::Levels::ObjectDesc", [".id"]).unwrap();
            let third = descriptions + 2 * third.size as u32;
            self.fill(third, "Toy2::Levels::ObjectDesc", [".id"], [id]);
        }

        /// What the reader of the level state returns after each read, up to the first
        /// level or the first reason other than bytes on their way.
        fn read(&mut self, world: &mut World) -> Vec<Result<Level, String>> {
            self.frames(world, &mut Memory::default())
        }

        /// As `read`, with the memory of a window, which a further frame can read again.
        fn frames(&mut self, world: &mut World, memory: &mut Memory) -> Vec<Result<Level, String>> {
            let mut results = Vec::new();
            loop {
                results.push(world.read(memory));
                if results.last() != Some(&Err(READING.into())) {
                    return results;
                }
                memory.read(&mut self.image).unwrap();
            }
        }
    }

    /// A game at the start of a level with Buzz, four actors and seven pickups.
    fn game() -> Game {
        // What is not in the image cannot be read.
        let image = link::tests::Game {
            zeros: BASE..BASE + 0x00A7_F000,
            ..Default::default()
        };
        let mut game = Game { model: us(), image };
        game.set("Toy2::g_levelFileIndex", 1);
        game.set(
            "Toy2::Collision::g_collisionMeshInstances[7].collisionTree",
            0x0061_0000,
        );
        game.set("Toy2::g_buzzActor.transform.pos.x", 6400);
        game.set("Toy2::g_buzzActor.transform.pos.y", -3200);
        game.set("Toy2::g_buzzActor.transform.pos.z", 9600);
        game.set("Toy2::g_buzzActor.transform.angles.yaw", 1024);
        game.set("Toy2::g_buzzActor.gravityVel", 64);
        game.set("Toy2::g_buzzActor.health", 14);
        game.set("Toy2::g_buzzActor.respawnPos.y", -3264);
        game.set("Toy2::Buzz::g_buzzActionState", 0x8000_0001);
        // The lowest collision face of Andy's House.
        game.set("Toy2::Collision::g_worldMaxY", 475_168);
        // The game's camera looks along -X at the robot of slot 2, from 4,687.5 world units,
        // with the view of a picture of 16 by 9.
        game.camera([166_000, -3200, 9600], [0, 3072, 0]);
        let lens = [1.25_f32, 0.5625].map(|number| number.to_bits() as i32);
        let (view, _) = game.model.range("Nu3D::Camera::g_secondaryCamera").unwrap();
        let fields = [".fovRadians", ".aspectHOverW"];
        game.fill(view, "Nu3D::Camera::CameraInstance", fields, lens);
        // The game's test of an actor's sphere names the game's own planes.
        game.tests(game.model.place(OWN).unwrap().0);
        game.set("Toy2::Levels::g_type63CullDistance", 1664);

        // A sheep, which is a collectible. A robot that recovers from a hit, so that its
        // flags lack `contact_damage`. A slot that is not in use. The boss. A removed robot.
        game.actor(0, [6, 100, 200, 300, -1024, 102, 0x0080, 0], 0x0080);
        game.actor(2, [3, 16000, -3200, 9600, 0, 4, 0x00A3, 0], 0x01A0);
        game.actor(3, [0, 1, 2, 3, 4, 5, 0x0182, 0], 0x0180);
        game.actor(5, [5, -400, -500, -600, 2048, 20, 0x0180, 0], 0x0180);
        game.actor(63, [4, 7, 8, 9, 0, 1, 0x219C, -1], 0x019C);
        // The bounding spheres of the robots and of the boss, each with its centre above
        // the actor and its radius in world units, and their draw distances: 5,120 and
        // 7,200 world units.
        let sphere = [
            ".boundingOffset.y",
            ".boundingSphereRadius",
            ".visibilityDistance",
        ];
        for (slot, numbers) in [
            (2, [-6560, 298, 1280]),
            (5, [-18144, 850, 1800]),
            (63, [-6560, 298, 1280]),
        ] {
            game.alter(slot, sphere, numbers);
        }

        // A coin, a battery, a token that is not out, a hint, the Cosmic Shield while it is
        // locked, a part behind a link above 127, an id that no kind has, and an entry
        // beyond the count.
        game.set("Toy2::Levels::g_objectListBase", OBJECTS.into());
        game.set("Toy2::Collectables::g_pickupTable.recordCount", 7);
        game.pickup(0, [200, -100, 300, 16, 0x11], 0);
        game.pickup(1, [210, -110, 310, 60, 0x91], 32);
        game.pickup(2, [220, i32::MIN, 320, 61, 0x1E], 72);
        game.pickup(3, [230, -130, 330, 62, 0x11], 6);
        game.pickup(4, [240, -140, 340, 63, 0x00], 60);
        game.pickup(5, [250, -150, 350, 200, 0x11], 48);
        game.pickup(6, [260, -160, 360, 64, 0x11], 7);
        game.pickup(7, [270, -170, 370, 65, 0x11], 32);
        game
    }

    /// The level of `game`, read once for all tests.
    static LEVEL: LazyLock<Level> = LazyLock::new(|| {
        let mut game = game();
        let mut world = World::new(&game.model).unwrap();
        game.read(&mut world).pop().unwrap().unwrap()
    });

    /// The level of `game`, for the tests of the modules that take a level. Its actors: a
    /// sheep in slot 0, an active robot in slot 2, the boss of Andy's House in slot 5 and
    /// a removed robot in slot 63. Its pickups: a coin, a battery, a token that is gone, a
    /// hint, a locked Cosmic Shield, a part and one of an unknown kind.
    pub fn level() -> Level {
        Level {
            actors: LEVEL.actors.clone(),
            pickups: LEVEL.pickups.clone(),
            ..*LEVEL
        }
    }

    #[test]
    fn fields_by_name() {
        let model = us();
        let record = "Toy2::Collision::CollisionTriangle";
        let fields = Fields::new(&model, record, [".v0x", ".n2y"]).unwrap();
        assert_eq!((fields.size, &fields.ranges), (44, &[8..10, 40..42]));
        let mut bytes = [0; 44];
        bytes[8..10].copy_from_slice(&(-2_i16).to_le_bytes());
        bytes[40..42].copy_from_slice(&0x7FFF_i16.to_le_bytes());
        assert_eq!(fields.values(&bytes), [-2, 0x7FFF]);
        assert_eq!(fields.rows(&[bytes, bytes].concat()).len(), 2);

        let missing = |ty, path| Fields::new(&model, ty, [path]).err().unwrap();
        assert_eq!(missing(record, ".nope"), format!("no field {record}.nope"));
        assert_eq!(missing("Toy2::Nope", ".x"), "no type Toy2::Nope");
    }

    #[test]
    fn creature_names() {
        let model = us();
        assert_eq!(creature_name(&model, 6), "SHEEP");
        assert_eq!(creature_name(&model, 62), "6_REX");
        // A number without a creature.
        assert_eq!(creature_name(&model, 200), "200");
    }

    /// Each of the 15 level files is that of one level, so the number of a level leads to
    /// its level file, and the level file back to the number.
    #[test]
    fn levels_by_number_and_by_file() {
        for (number, (name, file)) in (1..=15).zip(LEVELS) {
            let levels = (1..).zip(LEVELS).filter(|(_, level)| level.1 == file);
            let numbers = Vec::from_iter(levels.map(|(number, _)| number));
            assert_eq!(numbers, [number], "{name}");
            // The two orders differ in the first two boss levels alone.
            let differs =
                [("Bombs Away", 3, 6), ("Slime Time", 6, 3)].contains(&(name, number, file));
            assert_eq!(file != number, differs, "{name}");
        }
    }

    #[test]
    fn level_of_a_game() {
        let mut game = game();
        let mut world = World::new(&game.model).unwrap();
        // Nothing is read at first. The first read has the globals, and the next four lead
        // to the kinds of the pickups: the object list, its entries, the descriptions of
        // the objects and their ids.
        assert_eq!(game.read(&mut world).len(), 6);
        let level = level();
        assert_eq!((level.file, level.visit, level.hooked), (1, 1, true));
        assert_eq!((level.transition, level.death_plane), (0, 475_168));
        let buzz = Buzz {
            position: [6400, -3200, 9600],
            yaw: 1024,
            velocity_y: 64,
            health: 14,
            jump: 0,
            action: 0x8000_0001,
            respawn_y: -3264,
            grounded: false,
        };
        assert_eq!(level.buzz, buzz);
        // He stands on something while his grounded timer is not 0.
        game.set("Toy2::g_buzzActor.supportGraceTimer", 6);
        assert!(game.read(&mut world).pop().unwrap().unwrap().buzz.grounded);
        // Half the view is 52.06 degrees across and 35.81 degrees upward, measured at its
        // edges in the game.
        let camera = Camera {
            position: [166_000, -3200, 9600],
            pitch: 0,
            yaw: 3072,
            roll: 0,
            across: 5254,
            upward: 2955,
        };
        assert_eq!((level.camera, level.pickups_within), (camera, 6656));

        let actor = |slot, creature, position, numbers: [i32; 4], words: [bool; 3], sees| Actor {
            slot,
            creature,
            position,
            yaw: numbers[0] as i16,
            phase: numbers[1] as i16,
            flags: numbers[2] as u16,
            area: numbers[3] as i8,
            active: words[0],
            enemy: words[1],
            boss: words[2],
            visible_within: sees,
            sphere: sees.map(|_| (position, 0)),
            near: false,
        };
        // The camera sees the robot within 5,120 world units and the boss within 7,200, and
        // is near neither: their spheres have 296 and 848 world units, around a centre 205
        // and 567 world units above them. The sheep has neither a draw distance nor a
        // radius, and no distance decides for a removed actor.
        let actors = [
            actor(
                0,
                6,
                [100, 200, 300],
                [-1024, 102, 0x0080, 0],
                [false; 3],
                Some(0),
            ),
            Actor {
                sphere: Some(([16000, -9760, 9600], 9472)),
                ..actor(
                    2,
                    3,
                    [16000, -3200, 9600],
                    [0, 4, 0x00A3, 0],
                    [true, true, false],
                    Some(163_840),
                )
            },
            Actor {
                sphere: Some(([-400, -18644, -600], 27_136)),
                ..actor(
                    5,
                    5,
                    [-400, -500, -600],
                    [2048, 20, 0x0180, 0],
                    [false, true, true],
                    Some(230_400),
                )
            },
            actor(
                63,
                4,
                [7, 8, 9],
                [0, 1, 0x219C, -1],
                [false, true, false],
                None,
            ),
        ];
        assert_eq!(level.actors, actors);
        // The camera is near the robot within 3,496 world units of the centre of its
        // sphere, and on the side of smaller X, where the game's steps end the distance 8
        // world units earlier, within 3,488: where the game flips the bit.
        let mut near = |game: &mut Game, far| {
            game.camera([16000 + far, -9760, 9600], [0; 3]);
            game.read(&mut world).pop().unwrap().unwrap().actors[1].near
        };
        let ends = [111_871, 111_872, -111_616, -111_617];
        let found = ends.map(|far| near(&mut game, far));
        assert_eq!(found, [true, false, true, false]);
        game.camera([166_000, -3200, 9600], [0, 3072, 0]);
        // Nor does one decide for RC in its race, for a dead actor or in Bombs Away.
        let mut within = |game: &mut Game| {
            let level = game.read(&mut world).pop().unwrap().unwrap();
            Vec::from_iter(level.actors.iter().map(|actor| actor.visible_within))
        };
        game.alter(2, [".actorPhase"], [202]);
        game.alter(0, [".actorPhase"], [0]);
        assert_eq!(within(&mut game), [None, None, Some(230_400), None]);
        game.set("Toy2::g_levelFileIndex", 6);
        assert_eq!(within(&mut game), [None; 4]);

        let pickup = |index, kind, position: [i32; 3], link, flags, radius| Pickup {
            index,
            kind,
            position: (position[1] != i32::MIN).then_some(position),
            radius,
            link,
            flags,
        };
        let pickups = [
            pickup(0, Kind::Coin, [200, -100, 300], 16, 0x11, 17),
            pickup(1, Kind::Battery, [210, -110, 310], 60, 0x91, 17),
            pickup(2, Kind::Token, [220, i32::MIN, 320], 61, 0x1E, 30),
            pickup(3, Kind::Hint, [230, -130, 330], 62, 0x11, 17),
            pickup(4, Kind::CosmicShield, [240, -140, 340], 63, 0x00, 0),
            pickup(5, Kind::Part, [250, -150, 350], 200, 0x11, 17),
            pickup(6, Kind::Unknown, [260, -160, 360], 64, 0x11, 17),
        ];
        assert_eq!(level.pickups, pickups);
        // The last frame drew the battery, and not the coin.
        let drawn = level.pickups.iter().map(|pickup| level.drawn(pickup));
        assert_eq!(Vec::from_iter(drawn.take(2)), [false, true]);

        // Where the actions write, in the US executable.
        let addresses = Addresses {
            position: 0x0052_F300,
            speeds: 0x0052_F368,
            jump_state: 0x0052_F38C,
            grounded_timer: 0x0052_F39C,
            removal_timer: 0x0052_C8B0,
            area_index: 0x0052_C8AC,
            actor_size: 156,
            pickups: 0x0055_46BC,
            pickup_size: 16,
            visible: 0x0001,
            drawn: 0x80,
            held: [0x0008, 0x0400, 0x2000],
        };
        assert_eq!(level.addresses, addresses);
    }

    /// Buzz in the void, and the pickups in his reach there, at the edges that the game has.
    #[test]
    fn buzz_in_the_void() {
        let mut level = level();
        let mut falls_on = |y, transition| {
            (level.buzz.position[1], level.transition) = (y, transition);
            level.in_void()
        };
        // The game tests from one unit beyond 0x2000 units below the death plane whether
        // to kill Buzz. A Buzz whom it has killed there is dying, with the transition 2.
        assert!(!falls_on(-3200, 0) && !falls_on(483_360, 0) && falls_on(483_361, 0));
        assert!(!falls_on(483_361, 2));

        // A coin at the height 0 straight above or below Buzz, whose chest is 7,360 units
        // above his position: in reach at these Y of his, in units.
        let coin = Pickup {
            position: Some([200, 0, 300]),
            ..level.pickups[0]
        };
        let (gone, locked) = (level.pickups[2], level.pickups[4]);
        let mut reached = |pickup: &Pickup, y| {
            level.buzz.position[1] = y;
            level.in_reach(pickup)
        };
        let mut band = |first, last| {
            let inside = reached(&coin, first) && reached(&coin, last);
            inside && !reached(&coin, first - 1) && !reached(&coin, last + 1)
        };
        // The sphere of the coin, 30 steps of 8 world units to each side.
        assert!(band(-320, 15_295));
        // The first two bands of the void below the coin, and the first above it: where
        // the sum of the squares is 2^31 or more, or has passed 2^32 by less than 31 * 31.
        assert!(band(11_870_656, 16_784_831));
        assert!(band(20_555_200, 23_733_951));
        assert!(band(-16_769_856, -11_855_681));
        // At the first Y of the first band the coin is in reach from 370,720 world units
        // beside it too, and not from 8 more.
        let beside = |far| Pickup {
            position: Some([200 - far, 0, 300]),
            ..coin
        };
        assert!(reached(&beside(370_720), 11_870_656));
        assert!(!reached(&beside(370_728), 11_870_656));
        // A pickup that is gone and a locked powerup are never in reach.
        assert!(gone.position.is_none() && locked.radius == 0);
        assert!(!reached(&gone, 12_000_000));
        let locked = Pickup {
            position: coin.position,
            ..locked
        };
        assert!(!reached(&locked, 12_000_000) && !reached(&locked, 7_360));
        assert_eq!(level.band(&gone, 12_000_000), None);
        assert_eq!(level.band(&locked, 12_000_000), None);

        // Each band, and each gap between two, from its first Y to its last, for a Buzz
        // anywhere in it: the sphere, the first four bands below the coin by the game's
        // arithmetic, and the first above it.
        let stretch = |y| level.band(&coin, y).unwrap();
        assert_eq!(stretch(0), (true, [-320, 15_295]));
        assert_eq!(stretch(15_296), (false, [15_296, 11_870_655]));
        for y in [11_870_656, 12_000_000, 16_784_831] {
            assert_eq!(stretch(y), (true, [11_870_656, 16_784_831]));
        }
        for y in [16_784_832, 18_000_000, 20_555_199] {
            assert_eq!(stretch(y), (false, [16_784_832, 20_555_199]));
        }
        assert_eq!(stretch(21_000_000), (true, [20_555_200, 23_733_951]));
        assert_eq!(stretch(27_000_000), (true, [26_534_592, 29_066_431]));
        assert_eq!(stretch(33_562_047), (true, [31_394_752, 33_562_047]));
        assert_eq!(stretch(-321), (false, [-11_855_680, -321]));
        assert_eq!(stretch(-14_000_000), (true, [-16_769_856, -11_855_681]));
        // The band that holds at the largest Y that Buzz can have ends beyond it.
        assert_eq!(stretch(i32::MAX), (true, [2_147_458_240, 2_147_491_263]));
        // 6,656 world units beside the coin, as far as the frame draws a pickup, the first
        // band begins 7 steps of 256 units before it does straight below the coin, and ends
        // 6 before.
        let band = level.band(&beside(6656), 12_000_000);
        assert_eq!(band, Some((true, [11_868_864, 16_783_295])));
    }

    /// The view of the game's camera, which the map draws.
    #[test]
    fn view_of_a_camera() {
        let camera = |pitch, yaw, roll| Camera {
            pitch,
            yaw,
            roll,
            across: 5254,
            upward: 2955,
            ..Camera::default()
        };
        let near =
            |edge: [f32; 3], to: [f32; 3]| (0..3).all(|axis| (edge[axis] - to[axis]).abs() < 1e-4);
        // Along +Z, the edges are 52.06 degrees beside it and 35.81 degrees above and below
        // it, each of the length 1.
        let length = (1.0 + 1.282_715_f32.powi(2) + 0.721_436_f32.powi(2)).sqrt();
        let [x, y, z] = [1.282_715 / length, 0.721_436 / length, 1.0 / length];
        let level = [[-x, y, z], [x, y, z], [x, -y, z], [-x, -y, z]];
        let edges = camera(0, 0, 0).edges();
        assert!(
            edges.iter().zip(level).all(|(edge, to)| near(*edge, to)),
            "{edges:?}"
        );
        // A quarter turn of yaw looks along +X, as the yaw of an actor does: the ray in the
        // middle of the view, and the edges around it.
        let turned = [[z, y, x], [z, y, -x], [z, -y, -x], [z, -y, x]];
        let edges = camera(0, 1024, 0).edges();
        assert!(
            edges.iter().zip(turned).all(|(edge, to)| near(*edge, to)),
            "{edges:?}"
        );
        assert!(near(camera(0, 1024, 0).ray(0.0, 0.0), [1.0, 0.0, 0.0]));
        // A positive pitch looks down, where Y is larger: by an eighth of a turn, the
        // middle of the view lies halfway between +Z and +Y.
        let down = camera(512, 0, 0).edges();
        let middle = [0, 1, 2].map(|axis| down.iter().map(|edge| edge[axis]).sum::<f32>());
        assert!(
            near(middle, [0.0, middle[2], middle[2]]) && middle[1] > 0.0,
            "{down:?}"
        );
        // The game turns by the roll around the level's Z axis.
        let rolled = camera(0, 0, 1024).edges();
        let quarter = level.map(|[x, y, z]| [-y, x, z]);
        assert!(
            rolled.iter().zip(quarter).all(|(edge, to)| near(*edge, to)),
            "{rolled:?}"
        );
        // A camera without a lens, as in a level state that no game filled, has no view.
        let none = Camera::new([0; 6], tangents([0; 2]));
        assert_eq!((none.across, none.upward), (0, 0));
    }

    /// The view of the planes that the game's test of an actor's sphere reads.
    #[test]
    fn view_of_the_planes_of_the_test() {
        // The normals of the six planes at the start of Andy's House, where the camera
        // looks along +Z with a pitch of 39 angle units: the game's own for a picture of
        // 16 by 9, and those that ToyStory2Fix had put in their place for one of 4 by 3.
        let wide = [
            [0.0, -0.059781674, -0.99821156],
            [0.0, 0.059789408, 0.9982111],
            [-0.61485654, -0.04715225, -0.7872281],
            [0.61485654, -0.047152225, -0.7872281],
            [0.0, -0.844495, -0.5355636],
            [0.0, 0.77452976, -0.63253754],
        ];
        let narrow = [
            [0.0, -0.05978167, -0.9982115],
            [0.0, 0.0597894, 0.99821097],
            [-0.7206743, -0.041450422, -0.69203347],
            [0.72067434, -0.04145041, -0.69203347],
            [0.0, -0.8444949, -0.5355635],
            [0.0, 0.7745297, -0.63253754],
        ];
        // The sides of a view of 45 degrees to each side and 30 degrees up and down, along
        // +Z, with normals of the length 2 that point into the view.
        let (side, half, most) = (2.0_f32.sqrt(), 1.0, 3.0_f32.sqrt());
        let made = [
            [0.0; 3],
            [0.0; 3],
            [side, 0.0, side],
            [-side, 0.0, side],
            [0.0, -most, half],
            [0.0, most, half],
        ];
        let mut game = game();
        let mut world = World::new(&game.model).unwrap();
        let mut view = |game: &mut Game| {
            let camera = game.read(&mut world).pop().unwrap().unwrap().camera;
            (camera.across, camera.upward)
        };
        // The test names the game's own planes: the view is that of the lens, of 16 by 9,
        // whatever those planes hold.
        let (own, _) = game.model.place(OWN).unwrap();
        game.planes(own, narrow);
        assert_eq!(view(&mut game), (5254, 2955));
        // It names other planes: the view is theirs, whatever the lens says.
        let other = OBJECTS + 0x0010_0000;
        game.tests(other);
        for (normals, tangents) in [
            (narrow, (3940, 2955)),
            (wide, (5254, 2955)),
            (made, (4096, 2365)),
        ] {
            game.planes(other, normals);
            assert_eq!(view(&mut game), tangents);
        }
        // Planes that are none give no view.
        game.planes(other, [[0.0; 3]; TESTED]);
        assert_eq!(view(&mut game), (0, 0));
        // Planes that cannot be read, and an instruction that is not the game's, leave the
        // view of the lens.
        game.tests(0x10);
        assert_eq!(view(&mut game), (5254, 2955));
        game.tests(other);
        game.planes(other, narrow);
        assert_eq!(view(&mut game), (3940, 2955));
        let (test, _) = game.model.place(TEST).unwrap();
        game.image.write(test + NAMES_PLANES, &[0x90]);
        assert_eq!(view(&mut game), (5254, 2955));
    }

    #[test]
    fn visits_of_levels() {
        let mut game = game();
        let mut world = World::new(&game.model).unwrap();
        let reason = |game: &mut Game, world: &mut World| game.read(world).pop().unwrap().err();
        let visit = |game: &mut Game, world: &mut World| {
            let level = game.read(world).pop().unwrap().unwrap();
            (level.visit, level.pickups[1].kind)
        };
        assert_eq!(visit(&mut game, &mut world), (1, Kind::Battery));
        // The kinds are read once per visit: within one, another id changes nothing.
        game.pickup(1, [210, -110, 310, 60, 0x91], 18);
        assert_eq!(visit(&mut game, &mut world), (1, Kind::Battery));

        // The level ends when a transition is set and its timer has run out.
        game.set("Toy2::g_levelTransition", 5);
        game.set("Toy2::g_levelTransitionTimer", 46);
        assert_eq!(visit(&mut game, &mut world), (1, Kind::Battery));
        assert_eq!(game.read(&mut world).pop().unwrap().unwrap().transition, 5);
        game.set("Toy2::g_levelTransitionTimer", 0);
        assert_eq!(reason(&mut game, &mut world).unwrap(), NOT_STARTED);
        // A menu has no collision trees.
        let tree = "Toy2::Collision::g_collisionMeshInstances[7].collisionTree";
        game.set(tree, 0);
        assert_eq!(reason(&mut game, &mut world).unwrap(), NOT_LOADED);

        // The next level starts: another visit, whose kinds are read again.
        game.set(tree, 0x0061_0000);
        assert_eq!(reason(&mut game, &mut world).unwrap(), NOT_STARTED);
        game.set("Toy2::g_levelTransition", 0);
        assert_eq!(visit(&mut game, &mut world), (2, Kind::ExtraLife));
        // Before the first level Buzz is nowhere.
        for field in ["pos.x", "pos.y", "pos.z", "angles.yaw"] {
            game.set(&format!("Toy2::g_buzzActor.transform.{field}"), 0);
        }
        assert_eq!(reason(&mut game, &mut world).unwrap(), NOT_STARTED);
    }
}
