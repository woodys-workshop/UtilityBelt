//! Shadow boxes: the wall corners of a level where a shadow box can be tried, and the arrows
//! that mark them in the game's picture. A corner is marked while it is farther than the
//! clearance from every floor, also where a platform moves or turns. Where the caller asks
//! for it, the corners that Buzz cannot use are left out.
//!
//! The agent's feature module calls this in every frame that the game draws:
//!
//! 1. [`Geometry::refresh`] with the [`Level`] of the frame: a few numbers of the game and
//!    its tables of the meshes and the platforms, as the agent read them. The refresh asks
//!    for the level's collision data once for each visit of a level.
//! 2. [`Arrows::choose`] with the [`Frame`], for the arrows that the frame draws.
//! 3. The game's function that queues a segment, for the four strokes of each [`Arrow`].
//!
//! A frame whose buffers find no memory has no arrows.
//!
//! The [`Hit`] of a frame is that of the [`Observer`], which the agent's feature module
//! tells what seven calls of Buzz's collision see in every update.
//!
//! Before an update the module asks [`Arrows::new_hit`], and after a hit [`released`]
//! for the actions of that update, where the app asked for Jump to be let go.

mod arrows;
mod contact;
pub(crate) mod geometry;
mod jump;
mod moves;
pub(crate) mod surface;

pub use arrows::{Arrow, Arrows, Frame};
pub use contact::{Contact, Observer, Sweep};
pub use geometry::{Geometry, Level, Mesh, Record, nodes, records, wall_lists};
pub use jump::released;

/// The bytes of the game's table of the collision meshes, which has 300 of them, and of
/// its table of the platforms, which has 32.
pub const MESH_TABLE: usize = 300 * MESH;
pub const PLATFORM_TABLE: usize = 32 * PLATFORM;

// The layouts of what the game holds. A test holds each number against the type table.

/// A mesh, `Toy2::Collision::CollisionMeshInstance`: its size, and where it has its origin,
/// the number of its platform, the address of its tree, its kind and its flags.
const MESH: usize = 0x34;
const MESH_ORIGIN: usize = 0x00;
const MESH_PLATFORM: usize = 0x0C;
const MESH_TREE: usize = 0x10;
const MESH_KIND: usize = 0x2C;
const MESH_FLAGS: usize = 0x2E;

/// A platform, `Toy2::Platform::PlatformDescriptor`: its size, and where it has its three
/// angles and its flags.
const PLATFORM: usize = 0x34;
const PLATFORM_ANGLES: usize = 0x0C;
const PLATFORM_FLAGS: usize = 0x32;

/// A node of a collision tree, `Toy2::Collision::CollisionTreeNode`: its size, and where it
/// has its flag and the number of the records that follow it.
const NODE: usize = 12;
const NODE_FLAG: usize = 0;
const NODE_COUNT: usize = 2;

/// A record of a collision tree, `Toy2::Collision::CollisionTriangle`: its size, and where
/// its 18 numbers start: the first corner, the edges from it to the three others, and the
/// normals of its two triangles.
const RECORD: usize = 0x2C;
const RECORD_CORNERS: usize = 0x08;

/// A list of wall segments, which the game reads by offsets and the type table has no
/// type for: where it has the number of its segments, and its points, a point more than
/// segments. A point has the size of a `Vector3I`, with a number of the game's own for Y.
const LIST_SEGMENTS: usize = 0;
const LIST_POINTS: usize = 4;

/// The bytes of the numbers that the agent reads for a [`Level`]: the number of the level's
/// file, the level transition and its timer, the addresses of the start and of the end of
/// the level's collision data, and the address of the newest list of its wall segments.
pub const LEVEL_FILE: usize = 4;
pub const TRANSITION: usize = 2;
pub const TRANSITION_TIMER: usize = 2;
pub const LEVEL_DATA: usize = 4;
pub const LEVEL_DATA_END: usize = 4;
pub const WALL_LISTS: usize = 4;

/// The bytes of the numbers that the agent reads for a [`Frame`]: the count of the free 3D
/// sprites, the game's own pause, the frame delta and Buzz's position.
pub const FREE_SPRITES: usize = 4;
pub const PAUSED: usize = 2;
pub const FRAME_DELTA: usize = 4;
pub const BUZZ_POSITION: usize = size_of::<Point>();

/// A query of the game's sweeps, `Toy2::Collision::RaycastQuery`: where it has the place
/// that it starts at, its best fraction, and its hit as a [`Contact`].
pub const QUERY_ORIGIN: u32 = 0x00;
pub const QUERY_BEST: u32 = 0x20;
pub const QUERY_HIT: u32 = 0x2C;

/// The collision state of a body, `Toy2::Collision::BuzzCollisionState`: where it has the
/// floor that the body last hit as a [`Contact`].
pub const STATE_CONTACT: u32 = 0x00;

/// The bytes of a [`Contact`], and those of Buzz's floor contact,
/// `Toy2::BuzzActor.collisionFlags`.
pub const CONTACT: usize = 8;
pub const FLOOR_CONTACT: usize = 2;

/// The bytes of the numbers that the agent reads for [`released`]: the actions of an
/// update, and Buzz's jump state.
pub const ACTIONS: usize = 2;
pub const JUMP_STATE: usize = 2;

/// A place in the game's collision coordinates: 32 units for a scene unit, and Y points
/// down. It has the layout of the game's `Vector3I`, so the game's functions take a pointer
/// to one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[repr(C)]
pub struct Point {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl Point {
    /// The point that the game holds in the first 12 of these bytes.
    // Every frame reads the origin of each mesh of the game's table with this.
    #[inline]
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let ([x, y, z, ..], _) = bytes.as_chunks::<4>() else {
            return None;
        };
        let [x, y, z] = [x, y, z].map(|part| i32::from_le_bytes(*part));
        Some(Self { x, y, z })
    }
}

/// A corner that gave Buzz a floor contact from beyond his reach: the last one that the
/// observer of the hits saw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hit {
    /// Goes up with every hit. 0 until the first.
    pub serial: u32,
    /// The slot of the corner's mesh in the game's table.
    pub mesh: i32,
    /// The corner from the origin of its mesh, as the mesh is before it is turned.
    pub local: Point,
}

/// The bytes of a number at an offset.
pub(crate) fn field<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..)?.first_chunk().copied()
}

/// A place or a direction as the distances are computed with it. The sums below keep the
/// order of their terms: the products pass 2^53, where another order rounds another way.
type Vector = [f64; 3];

fn vector(point: Point) -> Vector {
    [point.x, point.y, point.z].map(f64::from)
}

fn sum(a: Vector, b: Vector) -> Vector {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: Vector, b: Vector) -> Vector {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vector, b: Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::Cell;
    use std::mem;

    use belt_data::{BitEntry, Primitive, TypeKind, TypeRef, TypeTable};

    use super::*;

    /// The arena of the level data, and where the collision data of a test starts in it.
    pub const ARENA: (u32, u32) = (0x0060_0000, 0x0010_0000);
    pub const START: u32 = ARENA.0 + 0x400;

    /// The normal of a floor, of a ceiling and of a wall.
    pub const UP: [i16; 3] = [0, -16384, 0];
    pub const DOWN: [i16; 3] = [0, 16384, 0];
    pub const SIDE: [i16; 3] = [16384, 0, 0];

    pub fn point([x, y, z]: [i32; 3]) -> Point {
        Point { x, y, z }
    }

    /// Numbers below a bound, for the tests with damaged bytes: the generator xorshift64
    /// of Marsaglia.
    pub fn random() -> impl Fn(usize) -> usize {
        let state = Cell::new(0x2545_F491_4F6C_DD1D_u64);
        move |below| {
            let mut next = state.get();
            next ^= next << 13;
            next ^= next >> 7;
            next ^= next << 17;
            state.set(next);
            (next >> 16) as usize % below
        }
    }

    /// The one rotation of the tests: a quarter turn of yaw, which takes +Z to +X.
    pub fn quarter_turn(angles: [i16; 3]) -> [[i16; 3]; 3] {
        assert_eq!(angles, [0, 1024, 0]);
        [[0, 0, 4096], [0, 4096, 0], [-4096, 0, 0]]
    }

    /// A record of a collision tree: its corners in scene units, three or four of them,
    /// and the normals of its two triangles.
    fn record(corners: &[[i16; 3]], normals: [[i16; 3]; 2]) -> Vec<u8> {
        let first = corners[0];
        // The edge from the first corner to another one. A triangle has any numbers in the
        // place of its third edge, as in the game's data.
        let edge = |corner: usize| match corners.get(corner) {
            Some(corner) => [0, 1, 2].map(|axis| corner[axis] - first[axis]),
            None => [0, -999, 0],
        };
        let numbers = [first, edge(1), edge(2), edge(3), normals[0], normals[1]];
        let numbers = numbers.as_flattened().iter();
        let mut record = vec![0; RECORD_CORNERS];
        record.extend(numbers.flat_map(|number| number.to_le_bytes()));
        record
    }

    /// The record of a triangle. 0x7FFF as the Y of the second normal marks it as one, and
    /// the rest of that normal is any numbers.
    pub fn triangle(corners: [[i16; 3]; 3], normal: [i16; 3]) -> Vec<u8> {
        record(&corners, [normal, [16384, 0x7FFF, 0]])
    }

    /// The record of a quad that is level or upright, between two opposite corners. Its
    /// second triangle has the corners beside these two and the last one.
    pub fn quad(first: [i16; 3], last: [i16; 3], normals: [[i16; 3]; 2]) -> Vec<u8> {
        // The second corner is as far along X as the last one, or else along Z.
        let along = if first[0] == last[0] { 2 } else { 0 };
        let (mut second, mut third) = (first, last);
        (second[along], third[along]) = (last[along], first[along]);
        record(&[first, second, third, last], normals)
    }

    /// A node of a collision tree: its flag and the number of its records.
    pub fn node(flag: i16, count: i16) -> Vec<u8> {
        let mut node = vec![0; NODE];
        node[NODE_FLAG..][..2].copy_from_slice(&flag.to_le_bytes());
        node[NODE_COUNT..][..2].copy_from_slice(&count.to_le_bytes());
        node
    }

    /// A collision tree: one node with these records, and the node that ends it.
    pub fn tree(records: &[Vec<u8>]) -> Vec<u8> {
        [node(1, records.len() as i16), records.concat(), node(-1, 0)].concat()
    }

    /// What a game holds of a level, for a refresh.
    #[derive(Clone)]
    pub struct Game {
        pub file: i32,
        pub transition: (i16, i16),
        /// The collision data, which the game has from the address `START` on.
        pub block: Vec<u8>,
        pub end: u32,
        pub meshes: Vec<u8>,
        pub platforms: Vec<u8>,
        /// The address of the newest list of wall segments, and whether a refresh hides
        /// the corners that Buzz cannot use.
        pub wall_lists: u32,
        pub hide: bool,
        /// How often a refresh read all of the collision data.
        pub reads: Cell<u32>,
    }

    impl Game {
        /// A level with these trees, and the address of each of them.
        pub fn new(trees: &[Vec<u8>]) -> (Self, Vec<u32>) {
            let mut game = Self {
                file: 1,
                transition: (0, 0),
                block: vec![0; 4],
                end: 0,
                meshes: vec![0; MESH_TABLE],
                platforms: vec![0; PLATFORM_TABLE],
                wall_lists: 0,
                hide: false,
                reads: Cell::new(0),
            };
            let addresses = Vec::from_iter(trees.iter().map(|tree| game.add(tree)));
            (game, addresses)
        }

        /// Adds bytes to the data, which starts with half its length, and returns their
        /// address.
        pub fn add(&mut self, bytes: &[u8]) -> u32 {
            let address = START + self.block.len() as u32;
            self.block.extend(bytes);
            let length = self.block.len() as u32;
            self.block[..4].copy_from_slice(&(length / 2).to_le_bytes());
            self.end = START + length;
            address
        }

        /// Adds a list of wall segments to the data, the newest from then on: from each
        /// of these points to the next, as X and Z in scene units.
        pub fn segments(&mut self, points: &[[i32; 2]]) {
            let count = [points.len() as u16 - 1, 0].map(u16::to_le_bytes);
            // The Y of a point is a number of the game's own.
            let numbers = points.iter().flat_map(|[x, z]| [*x, i32::MIN, *z]);
            let numbers = Vec::from_iter(numbers.flat_map(i32::to_le_bytes));
            let before = self.wall_lists.to_le_bytes();
            let list = [&before, count.as_flattened(), &numbers].concat();
            self.wall_lists = self.add(&list) + 4;
        }

        /// Puts a mesh into a slot of the table: its kind, its tree, its origin and the
        /// number of its platform.
        pub fn mesh(&mut self, slot: usize, kind: i16, tree: u32, origin: [i32; 3], platform: i32) {
            let mesh = &mut self.meshes[slot * MESH..][..MESH];
            for (part, at) in origin.iter().zip([0, 4, 8]) {
                mesh[MESH_ORIGIN + at..][..4].copy_from_slice(&part.to_le_bytes());
            }
            mesh[MESH_PLATFORM..][..4].copy_from_slice(&platform.to_le_bytes());
            mesh[MESH_TREE..][..4].copy_from_slice(&tree.to_le_bytes());
            mesh[MESH_KIND..][..2].copy_from_slice(&kind.to_le_bytes());
        }

        /// Gives a mesh of the table its flags.
        pub fn flags(&mut self, slot: usize, flags: i16) {
            let mesh = &mut self.meshes[slot * MESH..][..MESH];
            mesh[MESH_FLAGS..][..2].copy_from_slice(&flags.to_le_bytes());
        }

        /// Gives a platform of the table its angles and its flags.
        pub fn platform(&mut self, number: usize, angles: [i16; 3], flags: i16) {
            let platform = &mut self.platforms[number * PLATFORM..][..PLATFORM];
            for (angle, at) in angles.iter().zip([0, 2, 4]) {
                platform[PLATFORM_ANGLES + at..][..2].copy_from_slice(&angle.to_le_bytes());
            }
            platform[PLATFORM_FLAGS..][..2].copy_from_slice(&flags.to_le_bytes());
        }

        pub fn level(&self) -> Level<'_> {
            Level {
                file: self.file,
                transition: self.transition.0,
                transition_timer: self.transition.1,
                start: START,
                end: self.end,
                arena: ARENA,
                wall_lists: self.wall_lists,
                meshes: &self.meshes,
                platforms: &self.platforms,
            }
        }

        /// Copies memory of the game, which has nothing but the collision data.
        pub fn read(&self, address: u32, bytes: &mut [u8]) -> bool {
            let data = self.block.get(address.wrapping_sub(START) as usize..);
            let Some(data) = data.and_then(|data| data.get(..bytes.len())) else {
                return false;
            };
            bytes.copy_from_slice(data);
            // Every refresh reads the first number of the data.
            self.reads
                .set(self.reads.get() + u32::from(bytes.len() > 4));
            true
        }

        /// A refresh with a clearance.
        pub fn refresh(&self, geometry: &mut Geometry, clearance: u32) {
            let read = |address, bytes: &mut [u8]| self.read(address, bytes);
            geometry.refresh(&self.level(), clearance, self.hide, read, quarter_turn);
        }

        /// The game of a round of a test with damaged data: a copy with up to seven other
        /// bytes, each in the data, in the mesh of slot 0 or of slot 2, in any mesh, in
        /// the platform 3, in any platform, or in the lists of the wall segments, which
        /// start at `lists` of the data. And the number of what else the round changes:
        /// with 0 the data is cut off, and `stray` takes the others.
        pub fn damaged(&self, lists: usize, random: &impl Fn(usize) -> usize) -> (Self, usize) {
            let mut game = self.clone();
            for _ in 0..random(8) {
                let (bytes, from, length) = match random(9) {
                    0..3 => (&mut game.block, 0, usize::MAX),
                    3 => (&mut game.meshes, 0, MESH),
                    4 => (&mut game.meshes, 2 * MESH, MESH),
                    5 => (&mut game.meshes, 0, usize::MAX),
                    6 => (&mut game.platforms, 3 * PLATFORM, PLATFORM),
                    7 => (&mut game.platforms, 0, usize::MAX),
                    _ => (&mut game.block, lists, usize::MAX),
                };
                let at = from + random(length.min(bytes.len() - from));
                bytes[at] = [0, 1, 0x7F, 0x80, 0xFF, random(256) as u8][random(6)];
            }
            let number = random(40);
            if number == 0 {
                game.block.truncate(random(game.block.len()));
            }
            (game, number)
        }
    }

    /// Gives a level of such a round another number, by the number of the round.
    pub fn stray(level: &mut Level<'_>, number: usize, random: &impl Fn(usize) -> usize) {
        match number {
            1 => level.file = random(20) as i32 - 2,
            2 => level.transition_timer = random(2) as i16,
            3 => level.start = level.start.wrapping_add(random(9) as u32).wrapping_sub(4),
            4 => level.end = level.end.wrapping_add(random(999) as u32).wrapping_sub(500),
            5 => level.arena = (random(usize::MAX) as u32, random(usize::MAX) as u32),
            6 => level.wall_lists = level.wall_lists + random(99) as u32 - 50,
            7 => level.wall_lists = random(usize::MAX) as u32,
            _ => {}
        }
    }

    /// The offset and the type of a field, which can be a field of a field.
    pub fn field(table: &TypeTable, ty: &str, path: &str) -> (usize, TypeRef) {
        let (name, rest) = path.split_once('.').unwrap_or((path, ""));
        let TypeKind::Struct(fields) = &table.types[ty].kind else {
            panic!("{ty} is not a struct");
        };
        let field = fields.iter().find(|field| field.name == name).unwrap();
        match (&field.ty, rest) {
            (ty, "") => (field.offset as usize, ty.clone()),
            (TypeRef::Named(inner), rest) => {
                let (offset, ty) = self::field(table, inner, rest);
                (field.offset as usize + offset, ty)
            }
            _ => panic!("{ty}.{name} has no fields"),
        }
    }

    /// The bits of a name in a set of flags of the values files.
    pub fn mask(set: &str, name: &str) -> u32 {
        let files = belt_data::values_files();
        let set = files.iter().find_map(|(_, file)| file.bits.get(set));
        let named = |bit: &&BitEntry| bit.name.as_deref() == Some(name);
        set.unwrap().bits.iter().find(named).unwrap().mask
    }

    #[test]
    fn layouts_of_the_type_table() {
        let table = belt_data::type_table();
        let (short, long) = (Primitive::I16, Primitive::I32);
        let mesh = "Toy2::Collision::CollisionMeshInstance";
        let platform = "Toy2::Platform::PlatformDescriptor";
        let node = "Toy2::Collision::CollisionTreeNode";
        let record = "Toy2::Collision::CollisionTriangle";
        let query = "Toy2::Collision::RaycastQuery";
        let state = "Toy2::Collision::BuzzCollisionState";
        let vector = "Vector3I";
        let mut fields = vec![
            (vector, "x", mem::offset_of!(Point, x), long),
            (vector, "y", mem::offset_of!(Point, y), long),
            (vector, "z", mem::offset_of!(Point, z), long),
            (mesh, "origin.x", MESH_ORIGIN, long),
            (mesh, "origin.y", MESH_ORIGIN + 4, long),
            (mesh, "origin.z", MESH_ORIGIN + 8, long),
            (mesh, "platformIdx", MESH_PLATFORM, long),
            (mesh, "collisionTree", MESH_TREE, long),
            (mesh, "typeFlags", MESH_KIND, short),
            (mesh, "flags", MESH_FLAGS, short),
            (platform, "rotAngle.x", PLATFORM_ANGLES, short),
            (platform, "rotAngle.y", PLATFORM_ANGLES + 2, short),
            (platform, "rotAngle.z", PLATFORM_ANGLES + 4, short),
            (platform, "flags", PLATFORM_FLAGS, short),
            (node, "flag", NODE_FLAG, short),
            (node, "count", NODE_COUNT, short),
        ];
        // What the agent reads of a query and of a collision state, by its address.
        let offsets = [
            (query, "origin.x", QUERY_ORIGIN),
            (query, "origin.y", QUERY_ORIGIN + 4),
            (query, "origin.z", QUERY_ORIGIN + 8),
            (query, "bestDist", QUERY_BEST),
            (query, "hitFlags", QUERY_HIT),
            (state, "contactSurfaceIndex", STATE_CONTACT),
            (state, "contactSurfaceData", STATE_CONTACT + 4),
        ];
        let offsets = offsets.map(|(ty, path, offset)| (ty, path, offset as usize, long));
        fields.extend(offsets);
        // The 18 numbers of a record follow each other.
        let numbers = [
            "v0x", "v0y", "v0z", "e1x", "e1y", "e1z", "e2x", "e2y", "e2z", "e3x", "e3y", "e3z",
            "n1x", "n1y", "n1z", "n2x", "n2y", "n2z",
        ];
        let numbers = numbers.iter().zip((RECORD_CORNERS..).step_by(2));
        fields.extend(numbers.map(|(name, offset)| (record, *name, offset, short)));
        for (ty, path, offset, primitive) in fields {
            let expected = (offset, TypeRef::Primitive(primitive));
            assert_eq!(field(&table, ty, path), expected, "{ty}.{path}");
        }
        let sizes = [
            (vector, size_of::<Point>()),
            (mesh, MESH),
            (platform, PLATFORM),
            (node, NODE),
            (record, RECORD),
        ];
        for (ty, size) in sizes {
            assert_eq!(table.types[ty].size as usize, size, "{ty}");
        }
        // A contact is its surface and the address of its face, 4 bytes each.
        let (face, address) = field(&table, query, "hitFace");
        assert_eq!((face as u32, table.size_of(&address)), (QUERY_HIT + 4, 4));
        assert_eq!(CONTACT, 8);

        // The two tables and the numbers of a frame, as every executable has them.
        let globals = [
            ("Toy2::Collision::g_collisionMeshInstances", MESH_TABLE),
            ("Toy2::Platform::g_platformDescriptors", PLATFORM_TABLE),
            ("SoftwareRenderer::g_levelFileIndex", LEVEL_FILE),
            ("Toy2::g_levelTransition", TRANSITION),
            ("Toy2::g_levelTransitionTimer", TRANSITION_TIMER),
            ("Toy2::Levels::g_levelDataBase", LEVEL_DATA),
            ("Toy2::Collision::g_collisionCache", LEVEL_DATA_END),
            ("Renderer::g_spriteBufferCount", FREE_SPRITES),
            ("Toy2::g_isPaused", PAUSED),
            ("Renderer::g_frameDelta", FRAME_DELTA),
            ("InputManager::g_curButtonsPressed", ACTIONS),
        ];
        // Buzz's position is a field of his actor, and a `Point`. His floor contact is
        // another, and his first body has the first of two collision states.
        let actor = "Toy2::BuzzActor";
        let (_, position) = field(&table, actor, "transform.pos");
        assert_eq!(position, TypeRef::Named(vector.into()));
        let (_, contact) = field(&table, actor, "collisionFlags");
        assert_eq!(table.size_of(&contact) as usize, FLOOR_CONTACT);
        // His jump state is a signed number.
        let (_, jump_state) = field(&table, actor, "jumpState");
        assert_eq!(jump_state, TypeRef::Primitive(short));
        assert_eq!(table.size_of(&jump_state) as usize, JUMP_STATE);
        let states = TypeRef::Array {
            array: Box::new(TypeRef::Named(state.into())),
            length: 2,
        };
        // The lists of the wall segments are the second of eight numbers.
        let lists = TypeRef::Array {
            array: Box::new(TypeRef::Primitive(long)),
            length: 8,
        };
        assert_eq!(
            table.size_of(&TypeRef::Primitive(long)) as usize,
            WALL_LISTS
        );
        for symbols in belt_data::symbol_tables() {
            for (name, size) in globals {
                let ty = symbols.symbols[name].ty.as_ref().unwrap();
                assert_eq!(table.size_of(ty) as usize, size, "{name}");
            }
            let buzz = symbols.symbols["Toy2::g_buzzActor"].ty.as_ref();
            assert_eq!(buzz, Some(&TypeRef::Named(actor.into())));
            let bodies = &symbols.symbols["Toy2::Collision::g_buzzCollisionStates"];
            assert_eq!(bodies.ty.as_ref(), Some(&states));
            let wall_lists = &symbols.symbols["Toy2::Collision::g_terrainListHeads"];
            assert_eq!(wall_lists.ty.as_ref(), Some(&lists));
        }
    }
}
