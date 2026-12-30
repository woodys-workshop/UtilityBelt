//! The corners of a level in a frame: the trees of the collision meshes, read from a copy of
//! the level's collision data, the meshes as the game's table has them in the frame, and
//! the platforms that move and turn them.

use std::collections::TryReserveError;
use std::{iter, mem};

use super::surface::Surface;
use super::{
    LIST_POINTS, LIST_SEGMENTS, MESH, MESH_FLAGS, MESH_KIND, MESH_ORIGIN, MESH_PLATFORM,
    MESH_TABLE, MESH_TREE, NODE, NODE_COUNT, NODE_FLAG, PLATFORM, PLATFORM_ANGLES, PLATFORM_FLAGS,
    PLATFORM_TABLE, Point, RECORD, RECORD_CORNERS, field, sub, vector,
};

/// The kind of a mesh on a platform. A mesh that the game has switched off has the kind 0.
const ON_PLATFORM: i16 = 8;

/// The flags of a mesh that is no part of the level's surface: Buzz passes through it, or
/// it is the outline of a sector.
const IGNORED: i16 = 0x500;

/// The flag of a platform that turns its mesh by its angles.
const ROTATED: i16 = 8;

/// The Y of the second normal of a record that holds one triangle and not two.
const SINGLE: i16 = 0x7FFF;

/// How many frames in a row a platform stands before it is at rest.
const REST: u8 = 8;

/// A matrix that turns a mesh, with 4,096 for one: its rows give X, Y and Z.
type Rotation = [[i16; 3]; 3];

const IDENTITY: Rotation = [[4096, 0, 0], [0, 4096, 0], [0, 0, 4096]];

/// What the game holds of its level in a frame.
pub struct Level<'a> {
    /// The number of the level's file, `SoftwareRenderer::g_levelFileIndex`: 1 to 15 in a
    /// level.
    pub file: i32,
    /// `Toy2::g_levelTransition` and `Toy2::g_levelTransitionTimer`.
    pub transition: i16,
    pub transition_timer: i16,
    /// Where the level's collision data starts and ends: the addresses in
    /// `Toy2::Levels::g_levelDataBase` and in `Toy2::Collision::g_collisionCache`.
    pub start: u32,
    pub end: u32,
    /// The arena that the game loads a level into, `Toy2::Levels::g_levelDataHeapBase`: its
    /// address and its length.
    pub arena: (u32, u32),
    /// The newest list of the level's wall segments, which is in the collision data: the
    /// address in `Toy2::Collision::g_terrainListHeads[1]`, 0 for none. The shadow boxes
    /// read it while the impossible corners are hidden, and the collision view in every
    /// frame.
    pub wall_lists: u32,
    /// The table `Toy2::Collision::g_collisionMeshInstances`, `MESH_TABLE` bytes.
    pub meshes: &'a [u8],
    /// The table `Toy2::Platform::g_platformDescriptors`, `PLATFORM_TABLE` bytes.
    pub platforms: &'a [u8],
}

impl Level<'_> {
    /// The length of the level's collision data, which `read` copies from an address into
    /// the bytes, saying whether it could. Nothing where the game is in no level, or what
    /// it holds is not the data of a level.
    pub fn length(&self, mut read: impl FnMut(u32, &mut [u8]) -> bool) -> Option<u32> {
        let (file, start, end) = (self.file, self.start, self.end);
        let (arena, size) = self.arena;
        // The transition that ends a visit has run out. The next visit can have its data
        // at the same addresses.
        let left = self.transition != 0 && self.transition_timer == 0;
        let inside = arena <= start && u64::from(end) <= u64::from(arena) + u64::from(size);
        let tables = self.meshes.len() == MESH_TABLE && self.platforms.len() == PLATFORM_TABLE;
        let length = end.saturating_sub(start);
        if !(1..=15).contains(&file) || left || !inside || !tables || length < 4 || start & 3 != 0 {
            return None;
        }
        // The data starts with half its length. The two addresses are left over from the
        // last level until a load sets them.
        let mut half = [0; 4];
        if !read(start, &mut half) || 2 * u64::from(u32::from_le_bytes(half)) != u64::from(length) {
            return None;
        }
        Some(length)
    }

    /// The meshes of the game's table, each nothing where it is not that of a level.
    pub fn meshes(&self) -> impl Iterator<Item = Option<Mesh>> {
        let (meshes, _) = self.meshes.as_chunks::<MESH>();
        let (platforms, _) = self.platforms.as_chunks::<PLATFORM>();
        meshes.iter().map(|mesh| Mesh::read(mesh, platforms))
    }
}

/// A mesh of the game's table as a frame has it.
pub struct Mesh {
    pub origin: Point,
    pub tree: u32,
    /// 6 or 7 for a mesh that is fixed in the level, 8 for one on a platform, and 0 for a
    /// mesh that is no part of the level's surface.
    pub kind: i16,
    pub flags: i16,
    /// The angles by which a platform turns the mesh, with 4,096 for a turn.
    pub angles: [i16; 3],
}

impl Mesh {
    // Every frame reads each mesh of the game's table with this.
    #[inline]
    fn read(mesh: &[u8; MESH], platforms: &[[u8; PLATFORM]]) -> Option<Self> {
        let origin = Point::read(mesh.get(MESH_ORIGIN..)?)?;
        let tree = u32::from_le_bytes(field(mesh, MESH_TREE)?);
        let kind = i16::from_le_bytes(field(mesh, MESH_KIND)?);
        let flags = i16::from_le_bytes(field(mesh, MESH_FLAGS)?);
        let part = (is_fixed(kind) || kind == ON_PLATFORM) && flags & IGNORED == 0;
        let kind = if part { kind } else { 0 };
        let mut angles = [0; 3];
        if kind == ON_PLATFORM {
            let platform = i32::from_le_bytes(field(mesh, MESH_PLATFORM)?);
            let platform = platforms.get(usize::try_from(platform).ok()?)?;
            // The platform's angles have 16,384 for a turn, and the matrix takes 4,096.
            if i16::from_le_bytes(field(platform, PLATFORM_FLAGS)?) & ROTATED != 0 {
                let [turn] = triples(platform, PLATFORM_ANGLES)?;
                angles = turn.map(|angle| angle >> 2);
            }
        }
        Some(Self {
            origin,
            tree,
            kind,
            flags,
            angles,
        })
    }

    /// The matrix that turns the mesh. `rotate` is the game's function
    /// `Nu3D::Math::EulerToRotationMatrix`, which makes the matrix of three angles.
    pub fn rotation(&self, rotate: impl Fn([i16; 3]) -> Rotation) -> Rotation {
        match self.angles {
            [0, 0, 0] => IDENTITY,
            angles => rotate(angles),
        }
    }
}

/// A mesh of the game's table as the corners were last made with it.
#[derive(Default)]
struct Slot {
    tree: u32,
    origin: Point,
    /// 0 for a mesh that has no part in the corners.
    kind: i16,
    angles: [i16; 3],
    rotation: Rotation,
    /// The faces of a mesh on a platform, turned, from the origin of the mesh.
    platform: Surface,
    /// The frames in a row in which a platform was as in the frame before: `REST` of them
    /// in the frame in which it comes to rest, and one more while it is at rest, with the
    /// corners that Buzz can use where it is.
    still: u8,
    rested: Vec<Point>,
}

impl Slot {
    /// The corners of a platform to mark, from the origin of its mesh: those that Buzz can
    /// use among its own faces, or at rest where it is.
    fn corners(&self) -> &[Point] {
        if self.still > REST {
            &self.rested
        } else {
            &self.platform.corners
        }
    }
}

/// The wall corners of the level that are farther than the clearance from every floor.
#[derive(Default)]
pub struct Geometry {
    /// One for each mesh of the game's table, from the first level on.
    slots: Vec<Slot>,
    /// The faces of the fixed meshes.
    fixed: Surface,
    /// The slots of the meshes on platforms.
    moving: Vec<usize>,
    corners: Vec<Point>,
    /// What the corners were last made with: the clearance, whether the impossible ones
    /// are hidden, and the newest list of the wall segments.
    clearance: f64,
    hide: bool,
    wall_lists: u32,
    /// The copy of the level's collision data, and what the game had when it was made. The
    /// start is 0 while there is no level.
    block: Vec<u8>,
    start: u32,
    end: u32,
    file: i32,
    generation: u32,
}

impl Geometry {
    /// Follows the game's level into a frame: afterwards the corners are those of the
    /// frame, or none where the game is in no level. `hide` leaves out the corners that
    /// Buzz cannot use: every move that the game answers with the contact starts in a
    /// floor, a wall or an object, or behind a wall. A platform is held to its own faces,
    /// and when it has come to rest to those of the level and of every platform.
    ///
    /// `read` copies game memory from an address into the bytes and says whether it could.
    /// It is asked for the first number of the collision data in every frame, and for all
    /// of the data when a visit of a level starts. `rotate` is the game's function
    /// `Nu3D::Math::EulerToRotationMatrix`, which makes the matrix of three angles. A
    /// buffer that finds no memory leaves no corners, and the next refresh starts anew.
    pub fn refresh(
        &mut self,
        level: &Level<'_>,
        clearance: u32,
        hide: bool,
        read: impl FnMut(u32, &mut [u8]) -> bool,
        rotate: impl Fn([i16; 3]) -> [[i16; 3]; 3],
    ) {
        let followed = self.follow(level, f64::from(clearance), hide, read, rotate);
        if followed.is_none() {
            self.unload();
        }
    }

    /// The corners to mark, each once and in order.
    pub fn corners(&self) -> &[Point] {
        &self.corners
    }

    /// Another number after every change of the level or of which meshes it has.
    pub(super) fn generation(&self) -> u32 {
        self.generation
    }

    /// Where a place of a mesh is in the level: `local` is from the origin of the mesh, as
    /// the mesh is before it is turned. Nothing for a mesh that has no part in the corners.
    pub fn position(&self, mesh: i32, local: Point) -> Option<Point> {
        let slot = self.slots.get(usize::try_from(mesh).ok()?)?;
        if self.start == 0 || slot.kind == 0 {
            return None;
        }
        place(&slot.rotation, local, slot.origin)
    }

    /// Whether a place in the level is farther than the clearance from every floor.
    pub fn away_from_floors(&self, place: Point) -> bool {
        let fixed = || self.fixed.near(vector(place), self.clearance);
        self.start != 0 && !fixed() && !self.near_platform(place)
    }

    /// Whether a place has a corner that is left out because Buzz cannot use it, and that
    /// no floor hides in this frame. A hit there has its arrow all the same: it shows that
    /// he can. Every corner of a platform counts, because a platform at rest leaves out
    /// corners that it has while it moves.
    pub(super) fn left_out(&self, corner: Point) -> bool {
        let platforms = self.moving.iter().filter_map(|slot| self.slots.get(*slot));
        let mut placed = platforms.flat_map(|slot| {
            let hidden = slot.platform.hidden.iter().chain(&slot.platform.corners);
            hidden.filter_map(|hidden| place(&IDENTITY, *hidden, slot.origin))
        });
        let fixed = self.fixed.hidden.binary_search(&corner).is_ok();
        (fixed || placed.any(|placed| placed == corner)) && self.away_from_floors(corner)
    }

    /// Whether a place in the level is no farther than the clearance from a floor of a
    /// platform.
    fn near_platform(&self, place: Point) -> bool {
        let mut slots = self.moving.iter().filter_map(|slot| self.slots.get(*slot));
        slots.any(|slot| {
            let from = sub(vector(place), vector(slot.origin));
            slot.platform.near(from, self.clearance)
        })
    }

    /// Forgets the level. The next refresh reads everything anew.
    fn unload(&mut self) {
        if self.start != 0 {
            self.generation = self.generation.wrapping_add(1);
        }
        (self.start, self.end) = (0, 0);
        self.moving.clear();
        self.corners.clear();
    }

    fn follow(
        &mut self,
        level: &Level<'_>,
        clearance: f64,
        hide: bool,
        mut read: impl FnMut(u32, &mut [u8]) -> bool,
        rotate: impl Fn([i16; 3]) -> Rotation,
    ) -> Option<()> {
        let (file, start, end) = (level.file, level.start, level.end);
        let length = level.length(&mut read)?;
        let reload = file != self.file || start != self.start || end != self.end;
        if reload {
            // The game does not change the data while the level is loaded.
            self.block.clear();
            self.block.try_reserve(length as usize).ok()?;
            self.block.resize(length as usize, 0);
            if !read(start, &mut self.block) {
                return None;
            }
        }
        (self.start, self.end, self.file) = (start, end, file);
        // Another clearance hides other corners, and so do the other setting and other
        // wall segments: every surface is made anew from the data.
        let with = (clearance, hide, level.wall_lists);
        let anew = reload || with != (self.clearance, self.hide, self.wall_lists);
        (self.clearance, self.hide, self.wall_lists) = with;

        if self.slots.is_empty() {
            self.slots.try_reserve_exact(MESH_TABLE / MESH).ok()?;
            self.slots.resize_with(MESH_TABLE / MESH, Slot::default);
        }
        // Whether a mesh has another tree or kind, whether a fixed mesh changed, and
        // whether anything did.
        let (mut topology, mut fixed, mut changed) = (reload, anew, anew);
        for (slot, mesh) in self.slots.iter_mut().zip(level.meshes()) {
            let mesh = mesh?;
            let (origin, tree, kind, angles) = (mesh.origin, mesh.tree, mesh.kind, mesh.angles);
            let replaced = tree != slot.tree || kind != slot.kind;
            topology |= replaced;
            let turned = anew || replaced || angles != slot.angles;
            if !turned && (kind == 0 || origin == slot.origin) {
                // A platform comes to rest in its `REST`th frame without a change.
                if hide && kind == ON_PLATFORM && slot.still < REST {
                    slot.still += 1;
                    changed |= slot.still == REST;
                }
                continue;
            }
            changed = true;
            slot.still = 0;
            fixed |= is_fixed(kind) || is_fixed(slot.kind);
            (slot.tree, slot.origin, slot.kind, slot.angles) = (tree, origin, kind, angles);
            if turned {
                slot.rotation = mesh.rotation(&rotate);
                slot.platform.clear(hide);
                if kind == ON_PLATFORM {
                    let nodes = nodes(&self.block, start, tree)?;
                    let platform = &mut slot.platform;
                    let origin = Point::default();
                    records(nodes, &slot.rotation, origin, |record| {
                        record.add_to(platform)
                    })?;
                    // The level's ground is under a platform, and no face of its own.
                    slot.platform.finish(clearance, false).ok()?;
                }
            }
        }
        if !changed {
            return Some(());
        }
        if topology {
            self.generation = self.generation.wrapping_add(1);
            self.moving.clear();
            self.moving.try_reserve(self.slots.len()).ok()?;
            let slots = self.slots.iter().enumerate();
            let moving = slots.filter(|(_, slot)| slot.kind == ON_PLATFORM);
            self.moving.extend(moving.map(|(index, _)| index));
        }
        if fixed {
            // Among other fixed faces every platform comes to rest anew.
            self.slots.iter_mut().for_each(|slot| slot.still = 0);
            self.fixed.clear(hide);
            for slot in self.slots.iter().filter(|slot| is_fixed(slot.kind)) {
                let nodes = nodes(&self.block, start, slot.tree)?;
                let fixed = &mut self.fixed;
                records(nodes, &slot.rotation, slot.origin, |record| {
                    record.add_to(fixed)
                })?;
            }
            if hide {
                wall_lists(&self.block, start, level.wall_lists, |points| {
                    let points = points.iter().filter_map(|point| Point::read(point));
                    let points =
                        points.map(|point| [point.x, point.z].map(|part| 32.0 * f64::from(part)));
                    self.fixed.add_segments(points)
                })?;
            }
            self.fixed.finish(clearance, true).ok()?;
        }
        // The corners of a platform that has come to rest are tested once: among the faces
        // of the fixed meshes and of every platform, where each is in this frame. Not where
        // more meshes are on platforms than the game has platforms, which no level has.
        let few = self.moving.len() <= PLATFORM_TABLE / PLATFORM;
        for index in &self.moving {
            let due = self.slots.get_mut(*index);
            let due = due.filter(|slot| few && slot.still == REST);
            let Some(mut rested) = due.map(|slot| mem::take(&mut slot.rested)) else {
                continue;
            };
            let platforms = self.moving.iter().filter_map(|slot| self.slots.get(*slot));
            let platforms = platforms.map(|slot| (&slot.platform, vector(slot.origin)));
            let among = iter::once((&self.fixed, [0.0; 3])).chain(platforms);
            if let Some(slot) = self.slots.get(*index) {
                let at = vector(slot.origin);
                slot.platform.at_rest(at, among, &mut rested).ok()?;
            }
            if let Some(slot) = self.slots.get_mut(*index) {
                (slot.rested, slot.still) = (rested, REST + 1);
            }
        }

        // A fixed corner that no platform hides, and a corner of a platform, where it is in
        // this frame, that no floor hides at all.
        let mut corners = mem::take(&mut self.corners);
        corners.clear();
        let platforms = self.moving.iter().filter_map(|slot| self.slots.get(*slot));
        let on_platforms = platforms.clone().map(|slot| slot.corners().len());
        let room = self.fixed.corners.len() + on_platforms.sum::<usize>();
        corners.try_reserve(room).ok()?;
        let fixed = self.fixed.corners.iter().copied();
        corners.extend(fixed.filter(|corner| !self.near_platform(*corner)));
        for slot in platforms {
            let placed = slot.corners().iter();
            let placed = placed.filter_map(|corner| place(&IDENTITY, *corner, slot.origin));
            corners.extend(placed.filter(|corner| self.away_from_floors(*corner)));
        }
        corners.sort_unstable();
        corners.dedup();
        self.corners = corners;
        Some(())
    }
}

/// Whether a mesh of this kind is fixed in the level.
fn is_fixed(kind: i16) -> bool {
    matches!(kind, 6 | 7)
}

/// Some vectors of 16-bit numbers that follow each other from an offset on.
fn triples<const N: usize>(bytes: &[u8], at: usize) -> Option<[[i16; 3]; N]> {
    let (triples, _) = bytes.get(at..)?.as_chunks::<6>();
    let triples = triples.first_chunk::<N>()?;
    Some(triples.map(|[a, b, c, d, e, f]| [[a, b], [c, d], [e, f]].map(i16::from_le_bytes)))
}

/// Where a place of a mesh is in the level, for the matrix that turns the mesh and its
/// origin. Nothing for a place that the game's coordinates do not reach.
fn place(rotation: &Rotation, local: Point, origin: Point) -> Option<Point> {
    let along = |row: &[i16; 3], origin: i32| {
        let [x, y, z] = row.map(i64::from);
        let (a, b, c) = (i64::from(local.x), i64::from(local.y), i64::from(local.z));
        i32::try_from(i64::from(origin) + (x * a + y * b + z * c) / 4096).ok()
    };
    let [x, y, z] = rotation;
    Some(Point {
        x: along(x, origin.x)?,
        y: along(y, origin.y)?,
        z: along(z, origin.z)?,
    })
}

/// Hands the wall segments of a level to `add`, as the points of each of their lists. The
/// lists are in the collision data `block`, which the game has from the address `start`
/// on: the newest is at the address `list`, and each has the address of the list before it
/// in the four bytes in front of it. Nothing where a list is not in the data, or `add`
/// finds no memory.
pub fn wall_lists(
    block: &[u8],
    start: u32,
    mut list: u32,
    mut add: impl FnMut(&[[u8; size_of::<Point>()]]) -> Result<(), TryReserveError>,
) -> Option<()> {
    // A list lies in front of the one that names it, so that every walk ends.
    let mut data = block;
    while list != 0 {
        let at = list.checked_sub(start)? as usize;
        let (before, here) = data.split_at_checked(at)?;
        let (rest, link) = before.split_last_chunk()?;
        // The points of a list are one more than its segments, in scene units.
        let count = usize::from(u16::from_le_bytes(field(here, LIST_SEGMENTS)?));
        let points = here.get(LIST_POINTS..).unwrap_or_default();
        let (points, _) = points.as_chunks();
        add(points.get(..=count)?).ok()?;
        (list, data) = (u32::from_le_bytes(*link), rest);
    }
    Some(())
}

/// The nodes of the tree at an address, in the collision data `block`, which the game has
/// from the address `start` on.
pub fn nodes(block: &[u8], start: u32, tree: u32) -> Option<&[u8]> {
    // The data starts with its length, and a tree is at an even address.
    match tree.checked_sub(start) {
        Some(at) if at >= 4 && tree & 1 == 0 => block.get(at as usize..),
        _ => None,
    }
}

/// A record of the tree of a mesh as it lies in the level: a triangle with its normal as
/// the game holds it, or a quad of two triangles.
pub struct Record {
    pub corners: [Point; 3],
    pub normal: Point,
    /// Of a quad: its fourth corner and the normal of its second triangle, which has the
    /// second corner, the fourth and the third.
    pub second: Option<(Point, Point)>,
}

impl Record {
    /// Adds the triangle of the record to a surface, or its two.
    fn add_to(&self, surface: &mut Surface) -> Result<(), TryReserveError> {
        let [a, b, c] = self.corners;
        surface.add([a, b, c], self.normal)?;
        match self.second {
            Some((d, normal)) => surface.add([b, d, c], normal),
            None => Ok(()),
        }
    }
}

/// Hands the records of a mesh to `add`, turned and from an origin. Its tree is a row of
/// nodes, each followed by its records, and a node with a negative flag ends it. Nothing
/// where the tree is not that of a level, or `add` finds no memory.
pub fn records(
    mut nodes: &[u8],
    rotation: &Rotation,
    origin: Point,
    mut add: impl FnMut(Record) -> Result<(), TryReserveError>,
) -> Option<()> {
    while i16::from_le_bytes(field(nodes, NODE_FLAG)?) >= 0 {
        let (node, records) = nodes.split_first_chunk::<NODE>()?;
        let count = usize::try_from(i16::from_le_bytes(field(node, NODE_COUNT)?)).ok()?;
        let (records, rest) = records.split_at_checked(count * RECORD)?;
        for record in records.as_chunks::<RECORD>().0 {
            // The first corner, the edges from it to the others, and the two normals. A
            // corner is in scene units from the origin of the mesh, as the mesh is before
            // it is turned.
            let [first, second, third, fourth, normal, other] = triples(record, RECORD_CORNERS)?;
            let [x, y, z] = first.map(i32::from);
            let corner = |edge: [i16; 3]| {
                let [a, b, c] = edge.map(i32::from);
                let (x, y, z) = (32 * (x + a), 32 * (y + b), 32 * (z + c));
                place(rotation, Point { x, y, z }, origin)
            };
            let turned = |normal: [i16; 3]| {
                let [x, y, z] = normal.map(i32::from);
                place(rotation, Point { x, y, z }, Point::default()).unwrap_or_default()
            };
            let corners = [corner([0; 3])?, corner(second)?, corner(third)?];
            // A quad is two triangles that share the second and the third corner.
            let second = match other[1] {
                SINGLE => None,
                _ => Some((corner(fourth)?, turned(other))),
            };
            add(Record {
                corners,
                normal: turned(normal),
                second,
            })
            .ok()?;
        }
        nodes = rest;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::{
        ARENA, DOWN, Game, SIDE, START, UP, node, point, quad, random, stray, tree, triangle,
    };
    use super::super::{Arrow, Arrows, Frame, Hit};
    use super::*;

    /// The corners of the fixed mesh of `level` at a clearance of 4,096.
    const FIXED: [[i32; 3]; 7] = [
        [12800, -12800, 6400],
        [12800, -9600, 6400],
        [16000, -9600, 6400],
        [16000, -9600, 12800],
        [19200, -32000, 22400],
        [22400, -32000, 19200],
        [22400, -32000, 22400],
    ];

    /// Corners as the geometry has them: each once and in order.
    fn points(corners: &[&[[i32; 3]]]) -> Vec<Point> {
        let mut corners = Vec::from_iter(corners.concat().into_iter().map(point));
        corners.sort();
        corners.dedup();
        corners
    }

    /// The tree of a platform's mesh: a floor of 200 by 200 scene units around the origin,
    /// and a wall up from one of its edges, 300 high. With `behind`, also a higher wall
    /// 9,600 units in front of that wall, whose back is to the places beside its corners.
    fn platform_tree(behind: bool) -> Vec<u8> {
        let floor = quad([-100, 0, -100], [100, 0, 100], [UP; 2]);
        let wall = quad([100, 0, -100], [100, -300, 100], [SIDE; 2]);
        let higher = quad([400, 0, -400], [400, -600, 400], [SIDE; 2]);
        tree(&[floor, wall, higher][..if behind { 3 } else { 2 }])
    }

    /// A level with a fixed mesh in slot 0, and the tree of a platform's mesh.
    fn level() -> (Game, Vec<u32>) {
        let mut fixed = vec![
            // A ceiling above the floor.
            quad([0, -2000, 0], [1000, -2000, 1000], [DOWN; 2]),
            // A wall on the floor, 300 high, and one that shares a corner with it.
            quad([500, 0, 200], [500, -300, 400], [SIDE; 2]),
            triangle([[500, -300, 200], [400, -300, 200], [400, -400, 200]], SIDE),
            // A wall with a corner 32 units above the floor and one 4,096 units above it.
            triangle([[200, 0, 200], [200, -1, 300], [200, -128, 200]], SIDE),
            // A quad whose first triangle is a ceiling and whose second is a wall.
            quad([600, -1000, 600], [700, -1000, 700], [DOWN, SIDE]),
        ];
        // A level floor of 1,000 by 1,000 scene units in five strips: more floors than a
        // leaf of the tree holds.
        let strip = |x| quad([x, 0, 0], [x + 200, 0, 1000], [UP; 2]);
        fixed.extend((0..5).map(|index| strip(200 * index)));
        let (mut game, trees) = Game::new(&[tree(&fixed), platform_tree(false)]);
        game.mesh(0, 6, trees[0], [0; 3], 0);
        (game, trees)
    }

    #[test]
    fn corners_of_fixed_meshes_at_a_clearance() {
        let (game, _) = level();
        let mut geometry = Geometry::default();
        game.refresh(&mut geometry, 4096);
        // No corner on the floor, none of a ceiling, and each place once.
        assert_eq!(geometry.corners(), points(&[&FIXED]));
        assert!(geometry.away_from_floors(point([16000, -4097, 6400])));
        assert!(!geometry.away_from_floors(point([16000, -4096, 6400])));

        // Another clearance has other corners, with nothing read again.
        let generation = geometry.generation();
        let low = [[6400, -4096, 6400], [6400, -32, 9600]];
        for (clearance, more) in [(4095, 1), (32, 1), (31, 2), (0, 2)] {
            game.refresh(&mut geometry, clearance);
            let expected = points(&[&FIXED, &low[..more]]);
            assert_eq!(geometry.corners(), expected, "{clearance}");
        }
        game.refresh(&mut geometry, 15_000);
        assert_eq!(geometry.corners(), points(&[&FIXED[4..]]));
        assert_eq!((game.reads.get(), geometry.generation()), (1, generation));
    }

    #[test]
    fn a_platform_moves_turns_and_is_switched_off() {
        let (mut game, trees) = level();
        let mut geometry = Geometry::default();
        let corners = |game: &Game, geometry: &mut Geometry| {
            game.refresh(geometry, 4096);
            (geometry.corners().to_vec(), geometry.generation())
        };
        // The platform's floor is 4,097 units under the top of the first wall.
        game.mesh(2, 8, trees[1], [16000, -5503, 6400], 3);
        let own = [[19200, -15103, 3200], [19200, -15103, 9600]];
        let (all, generation) = corners(&game, &mut geometry);
        assert_eq!(all, points(&[&FIXED, &own]));
        // 4,096 units under it: the floor hides the two corners over it.
        game.mesh(2, 8, trees[1], [16000, -5504, 6400], 3);
        let own = [[19200, -15104, 3200], [19200, -15104, 9600]];
        let rest = points(&[&FIXED[..1], &FIXED[3..], &own]);
        assert_eq!(corners(&game, &mut geometry), (rest, generation));
        // Two of its corners where two fixed ones are: each place once.
        game.mesh(2, 8, trees[1], [12800, 0, 9600], 3);
        let all = points(&[&FIXED]);
        assert_eq!(corners(&game, &mut geometry), (all.clone(), generation));
        // The top of its wall 4,096 units over the fixed floor, which hides it.
        game.mesh(2, 8, trees[1], [12800, 5504, 9600], 3);
        assert_eq!(corners(&game, &mut geometry), (all, generation));

        // Away from the fixed mesh, and turned by a quarter of yaw: +Z goes to +X.
        game.mesh(2, 8, trees[1], [100_000, 0, 0], 3);
        game.platform(3, [0, 4096, 0], 8);
        let own = [[96800, -9600, -3200], [103_200, -9600, -3200]];
        let all = points(&[&FIXED, &own]);
        assert_eq!(corners(&game, &mut geometry), (all, generation));
        let turned = geometry.position(2, point([3200, -9600, 3200]));
        assert_eq!(turned, Some(point([103_200, -9600, -3200])));
        // A matrix that takes a place to no whole number: the place is cut toward the
        // origin of its mesh, not rounded down.
        let half = [[2048, 0, 0], [0, 2048, 0], [0, 0, 2048]];
        let cut = place(&half, point([3, -3, 1]), point([10; 3]));
        assert_eq!(cut, Some(point([11, 9, 10])));
        // A platform without the flag does not turn its mesh.
        game.platform(3, [0, 4096, 0], 0);
        let own = [[103_200, -9600, -3200], [103_200, -9600, 3200]];
        let all = points(&[&FIXED, &own]);
        assert_eq!(corners(&game, &mut geometry), (all, generation));

        // The game switches the mesh off and on, and Buzz passes through the fixed mesh.
        game.mesh(2, 0, trees[1], [100_000, 0, 0], 3);
        let (all, off) = corners(&game, &mut geometry);
        assert_eq!((all, off != generation), (points(&[&FIXED]), true));
        assert_eq!(geometry.position(2, Point::default()), None);
        game.mesh(2, 8, trees[1], [100_000, 0, 0], 3);
        game.meshes[MESH_FLAGS + 1] = 1;
        let (all, on) = corners(&game, &mut geometry);
        assert_eq!((all, on != off), (points(&[&own]), true));
        // The outline of a sector is no part of the surface either.
        game.meshes[2 * MESH + MESH_FLAGS + 1] = 4;
        assert!(corners(&game, &mut geometry).0.is_empty());
        assert_eq!(game.reads.get(), 1);
    }

    #[test]
    fn a_visit_ends_and_the_level_is_loaded_again() {
        let (mut game, _) = level();
        let mut geometry = Geometry::default();
        game.refresh(&mut geometry, 4096);
        let generation = geometry.generation();
        // A transition that is under way ends nothing.
        game.transition = (1, 20);
        game.refresh(&mut geometry, 4096);
        assert_eq!(geometry.corners(), points(&[&FIXED]));
        assert_eq!(geometry.generation(), generation);
        // One that has run out does, and so does the level select, which has the file 16.
        for (transition, file) in [((1, 0), 1), ((0, 0), 16)] {
            (game.transition, game.file) = (transition, file);
            game.refresh(&mut geometry, 4096);
            assert!(geometry.corners().is_empty());
            assert_eq!(geometry.position(0, Point::default()), None);
            assert!(!geometry.away_from_floors(point([0, -99_999, 0])));
        }
        // The level again, with its data at the same addresses: all of it is read anew.
        game.file = 1;
        game.refresh(&mut geometry, 4096);
        assert_eq!(geometry.corners(), points(&[&FIXED]));
        assert_eq!(game.reads.get(), 2);
        assert_ne!(geometry.generation(), generation);
    }

    #[test]
    fn no_corners_from_data_that_is_not_a_level() {
        let refresh = |game: &Game, level: &Level<'_>| {
            let mut geometry = Geometry::default();
            let read = |address, bytes: &mut [u8]| game.read(address, bytes);
            geometry.refresh(level, 4096, false, read, |_| IDENTITY);
            geometry.corners().len()
        };
        let changed = |change: &dyn Fn(&mut Game, &[u32])| {
            let (mut game, trees) = level();
            game.mesh(2, 8, trees[1], [100_000, 0, 0], 3);
            change(&mut game, &trees);
            refresh(&game, &game.level())
        };
        assert_eq!(changed(&|_, _| ()), 9);
        // The first number is not half the length.
        assert_eq!(changed(&|game, _| game.block[0] += 1), 0);
        // A tree in the first number, at the end of the data, and at an odd address.
        assert_eq!(changed(&|game, _| game.mesh(0, 6, START + 2, [0; 3], 0)), 0);
        assert_eq!(changed(&|game, _| game.mesh(0, 6, game.end, [0; 3], 0)), 0);
        let odd = |game: &mut Game, trees: &[u32]| game.mesh(0, 6, trees[0] + 1, [0; 3], 0);
        assert_eq!(changed(&odd), 0);
        // A platform's number that the table of the platforms does not have.
        for platform in [32, -1] {
            let other = |game: &mut Game, trees: &[u32]| {
                game.mesh(2, 8, trees[1], [0; 3], platform);
            };
            assert_eq!(changed(&other), 0);
        }
        // A corner that the game's coordinates do not reach.
        let far = |game: &mut Game, trees: &[u32]| game.mesh(0, 6, trees[0], [i32::MAX; 3], 0);
        assert_eq!(changed(&far), 0);

        // A tree without its last node, and a node with more records than the data holds.
        let wall = triangle([[0, 0, 0], [10, 0, 0], [0, -10, 0]], SIDE);
        for (count, end, corners) in [(1, -1, 3), (1, 1, 0), (2, -1, 0)] {
            let tree = [node(1, count), wall.clone(), node(end, 0)].concat();
            let (mut game, trees) = Game::new(&[tree]);
            game.mesh(0, 6, trees[0], [0; 3], 0);
            assert_eq!(refresh(&game, &game.level()), corners);
        }

        // Data that is not in the arena, and a table of another length.
        let (game, _) = level();
        let level = game.level();
        for arena in [(ARENA.0 + 0x800, ARENA.1), (ARENA.0, 0x400)] {
            assert_eq!(refresh(&game, &Level { arena, ..level }), 0);
        }
        let meshes = &game.meshes[MESH..];
        assert_eq!(refresh(&game, &Level { meshes, ..level }), 0);
        let platforms = &game.platforms[1..];
        assert_eq!(refresh(&game, &Level { platforms, ..level }), 0);
    }

    /// The upper corner of the wall over the floor of `room`, and that of the wall under it.
    const OVER: [i32; 3] = [32000, -19200, 32000];
    const UNDER: [i32; 3] = [32000, 19200, 32000];

    /// A level that hides the corners that Buzz cannot use: a floor of 2,000 by 2,000
    /// scene units, a wall over its middle, the same wall under it, and more records.
    fn room(more: &[Vec<u8>]) -> Game {
        let wall = |y| [[1000, y, 1000], [1000, y, 1100], [1000, y - 300, 1000]];
        let floor = quad([0, 0, 0], [2000, 0, 2000], [UP; 2]);
        let walls = [-300, 600].map(|y| triangle(wall(y), SIDE));
        let (mut game, trees) = Game::new(&[tree(&[&[floor], &walls[..], more].concat())]);
        game.mesh(0, 6, trees[0], [0; 3], 0);
        game.hide = true;
        game
    }

    /// Whether a level has a corner at a clearance of 4,096.
    fn marked(game: &Game, corner: [i32; 3]) -> bool {
        let mut geometry = Geometry::default();
        game.refresh(&mut geometry, 4096);
        geometry.corners().contains(&point(corner))
    }

    #[test]
    fn a_corner_stays_where_buzz_can_be_beside_it() {
        // In the open over the floor. Under the floor Buzz has no ground.
        let mut open = room(&[]);
        assert!(marked(&open, OVER) && !marked(&open, UNDER));
        open.hide = false;
        assert!(marked(&open, OVER) && marked(&open, UNDER));

        // A wall on any side that has its back to the places beside the corner, and all
        // four: the inside of an object. Walls that look at these places are a room.
        let sides = [
            ([1400, 0, 600], [1400, -2000, 1400], SIDE),
            ([600, 0, 600], [600, -2000, 1400], [-16384, 0, 0]),
            ([600, 0, 1400], [1400, -2000, 1400], [0, 0, 16384]),
            ([600, 0, 600], [1400, -2000, 600], [0, 0, -16384]),
        ];
        let object = sides.map(|(first, last, out)| quad(first, last, [out; 2]));
        for wall in object.chunks(1) {
            assert!(!marked(&room(wall), OVER));
        }
        assert!(!marked(&room(&object), OVER));
        let inward = |(first, last, out): ([i16; 3], _, [i16; 3])| {
            quad(first, last, [out.map(|part| -part); 2])
        };
        assert!(marked(&room(&sides.map(inward)), OVER));
        // A ceiling between the floor and the wall: Buzz would be over its back.
        let ceiling = quad([0, -100, 0], [2000, -100, 2000], [DOWN; 2]);
        assert!(!marked(&room(&[ceiling]), OVER));
        // Another wall in the open, and the same where it looks down by more than 60
        // degrees: the game takes no corner of such a wall for a floor. At the corners of
        // the first wall it takes nothing away.
        let other = [[500, -300, 1000], [500, -300, 1100], [500, -600, 1000]];
        let down = [6924, 14849, 0];
        for (normal, floor) in [(SIDE, true), (down, false)] {
            let game = room(&[triangle(other, normal)]);
            assert_eq!(marked(&game, [16000, -19200, 32000]), floor);
        }
        let first = [[1000, -300, 1000], [1000, -300, 1100], [1000, -600, 1000]];
        assert!(marked(&room(&[triangle(first, down)]), OVER));

        // A face over the places beside the corner, in a mesh of its own: 3,900 units over
        // the lowest of them it leaves the room of Buzz's sphere, and a unit lower none.
        let roof = tree(&[quad([0, 0, 0], [2000, 0, 2000], [DOWN; 2])]);
        for (height, left) in [(-20_898, true), (-20_897, false)] {
            let mut game = room(&[]);
            let address = game.add(&roof);
            game.mesh(1, 6, address, [0, height, 0], 0);
            assert_eq!(marked(&game, OVER), left, "{height}");
        }
    }

    #[test]
    fn a_wall_segment_takes_room_and_has_a_back() {
        let with = |lists: &[[[i32; 2]; 2]]| {
            let mut game = room(&[]);
            lists.iter().for_each(|points| game.segments(points));
            game
        };
        // A level without wall segments has no list: the game holds 0 for it, as it does
        // before its first level. Its corners are tested among the faces alone.
        let none = with(&[]);
        assert!(none.wall_lists == 0 && marked(&none, OVER) && !marked(&none, UNDER));
        // A segment 3,008 units in front of the wall leaves no room on either side of
        // it, and one 12,800 units in front does, where it looks at the places beside the
        // corner.
        let (near, far) = ([[1094, 0], [1094, 2000]], [[1400, 0], [1400, 2000]]);
        assert!(!marked(&with(&[near]), OVER));
        assert!(marked(&with(&[far]), OVER));
        // From its back Buzz is outside the level. This one starts far from the wall, which
        // is beside its second triangle.
        assert!(!marked(&with(&[[[1400, 40_000], [1400, 0]]]), OVER));
        // The newest list names the list before it.
        assert!(!marked(&with(&[near, far]), OVER));
        assert!(!marked(&with(&[far, near]), OVER));
        // Where the game has another newest list, the corners are made anew.
        let (mut game, mut geometry) = (with(&[far]), Geometry::default());
        let before = game.wall_lists;
        game.segments(&near);
        game.refresh(&mut geometry, 4096);
        assert!(!geometry.corners().contains(&point(OVER)));
        game.wall_lists = before;
        game.refresh(&mut geometry, 4096);
        assert!(geometry.corners().contains(&point(OVER)));

        // Lists that are not those of a level leave no corner while they are read: one at
        // the end of the data, in its first number or before it, with more points than
        // the data holds, and one that names itself.
        let damaged = |change: &dyn Fn(&mut Game)| {
            let mut game = with(&[far, far]);
            change(&mut game);
            let hidden = marked(&game, OVER);
            game.hide = false;
            (hidden, marked(&game, OVER))
        };
        assert_eq!(damaged(&|_| ()), (true, true));
        assert_eq!(damaged(&|game| game.wall_lists = game.end), (false, true));
        assert_eq!(damaged(&|game| game.wall_lists = START + 2), (false, true));
        assert_eq!(damaged(&|game| game.wall_lists = START - 4), (false, true));
        let list = |game: &Game| (game.wall_lists - START) as usize;
        let more = |game: &mut Game| {
            let count = list(game);
            game.block[count] = 2;
        };
        assert_eq!(damaged(&more), (false, true));
        let itself = |game: &mut Game| {
            let link = list(game) - 4;
            game.block[link..][..4].copy_from_slice(&game.wall_lists.to_le_bytes());
        };
        assert_eq!(damaged(&itself), (false, true));
    }

    /// A hit shows that Buzz can use its corner, whatever the moves that are tried say.
    #[test]
    fn a_hit_has_its_arrow_at_a_corner_that_is_left_out() {
        // The room, and a platform whose higher wall has its back to the places beside the
        // corners of its first wall.
        let mut game = room(&[]);
        let platform = game.add(&platform_tree(true));
        game.mesh(2, 8, platform, [200_000, 0, 0], 3);
        let (mut geometry, mut arrows) = (Geometry::default(), Arrows::default());
        let mut frame = Frame {
            free: 2000,
            delta: 1,
            ..Frame::default()
        };
        // Where the arrow of a hit is in the frame of the hit. Its corner has no other one.
        let mut shown = |game: &Game, clearance, mesh, local: [i32; 3]| {
            game.refresh(&mut geometry, clearance);
            frame.hit.serial += 1;
            (frame.hit.mesh, frame.hit.local) = (mesh, point(local));
            let chosen = arrows.choose(&geometry, &frame, |_, _| 0).unwrap();
            let lime = chosen.first().filter(|arrow| arrow.hit);
            let lime = lime.map(|arrow| arrow.corner);
            assert!(
                chosen
                    .iter()
                    .all(|arrow| arrow.hit || Some(arrow.corner) != lime)
            );
            lime
        };
        // At a corner that is marked, and at corners that are left out: under the floor,
        // and on the platform behind its higher wall.
        assert_eq!(shown(&game, 4096, 0, OVER), Some(point(OVER)));
        assert_eq!(shown(&game, 4096, 0, UNDER), Some(point(UNDER)));
        let own = Some(point([203_200, -9600, 3200]));
        assert_eq!(shown(&game, 4096, 2, [3200, -9600, 3200]), own);
        // The clearance decides as it does while no corner is left out: no arrow at a
        // corner that a floor hides, of the level or of a platform, and none where no
        // corner is.
        let low = [32000, 9600, 32000];
        assert_eq!(shown(&game, 9599, 0, low), Some(point(low)));
        assert_eq!(shown(&game, 9600, 0, low), None);
        assert_eq!(shown(&game, 4096, 0, [32000, 9601, 32000]), None);
        game.mesh(2, 8, platform, [32000, 19200 + 4097, 32000], 3);
        assert_eq!(shown(&game, 4096, 0, UNDER), Some(point(UNDER)));
        game.mesh(2, 8, platform, [32000, 19200 + 4096, 32000], 3);
        assert_eq!(shown(&game, 4096, 0, UNDER), None);
    }

    #[test]
    fn a_platform_is_held_to_its_own_faces() {
        // The platform of `level`, and the same with a higher wall 9,600 units in front of
        // its wall, whose back is to the places beside the corners of the first.
        let (mut game, trees) = Game::new(&[platform_tree(false), platform_tree(true)]);
        game.hide = true;
        let corners = |game: &Game| {
            let mut geometry = Geometry::default();
            game.refresh(&mut geometry, 4096);
            geometry.corners().to_vec()
        };
        // No floor of the level is under the platform, and its corners stay.
        game.mesh(2, 8, trees[0], [100_000, 0, 0], 3);
        let own = [[103_200, -9600, -3200], [103_200, -9600, 3200]];
        assert_eq!(corners(&game), points(&[&own]));
        // The same mesh as a part of the level has no ground beside it.
        game.mesh(2, 6, trees[0], [100_000, 0, 0], 3);
        assert!(corners(&game).is_empty());
        // Behind the higher wall the corners of the first go, also where the platform has
        // turned by a quarter of yaw: +Z goes to +X.
        game.mesh(2, 8, trees[1], [100_000, 0, 0], 3);
        let higher = |x, z| [[x, -19200, z], [x, 0, z]];
        let all = [higher(112_800, -12800), higher(112_800, 12800)].concat();
        assert_eq!(corners(&game), points(&[&all]));
        game.platform(3, [0, 4096, 0], 8);
        let turned = [higher(87200, -12800), higher(112_800, -12800)].concat();
        assert_eq!(corners(&game), points(&[&turned]));
        game.hide = false;
        let first = [[96800, -9600, -3200], [103_200, -9600, -3200]];
        assert_eq!(corners(&game), points(&[&turned, &first]));
    }

    /// The corners of the wall over the floor of `room` at a clearance of 4,096, and those
    /// of the platform of `level` at a place: the upper corners of its wall, which looks
    /// along +X.
    const WALL: [[i32; 3]; 3] = [[32000, -9600, 32000], [32000, -9600, 35200], OVER];

    fn on_platform([x, y, z]: [i32; 3]) -> [[i32; 3]; 2] {
        [-3200, 3200].map(|side| [x + 3200, y - 9600, z + side])
    }

    /// The room with the platform of `level` in slot 2, at a place over its floor, and
    /// the address of the platform's tree.
    fn room_with_a_platform() -> (Game, u32) {
        let mut game = room(&[]);
        let platform = game.add(&platform_tree(false));
        game.mesh(2, 8, platform, [9600, -6400, 16000], 3);
        (game, platform)
    }

    /// The corners at a clearance of 4,096 after some more frames.
    fn after(game: &Game, geometry: &mut Geometry, frames: u8) -> Vec<Point> {
        (0..frames).for_each(|_| game.refresh(geometry, 4096));
        geometry.corners().to_vec()
    }

    #[test]
    fn a_platform_at_rest_is_held_to_the_level() {
        // A wall segment of the room is 3,008 units in front of the platform's wall.
        let (mut game, platform) = room_with_a_platform();
        game.segments(&[[494, 100], [494, 900]]);
        let mut geometry = Geometry::default();
        let with = |place| points(&[&WALL, &on_platform(place)]);
        // Until it has stood for `REST` frames, its corners are those of its own faces.
        let place = [9600, -6400, 16000];
        assert_eq!(after(&game, &mut geometry, 1), with(place));
        assert_eq!(after(&game, &mut geometry, REST - 1), with(place));
        // At rest they have no room beside the segment, for as long as it stands.
        assert_eq!(after(&game, &mut geometry, 1), points(&[&WALL]));
        assert_eq!(after(&game, &mut geometry, 3 * REST), points(&[&WALL]));
        // It moves and stops again.
        let place = [9600, -6400, 16064];
        game.mesh(2, 8, platform, place, 3);
        assert_eq!(after(&game, &mut geometry, 1), with(place));
        assert_eq!(after(&game, &mut geometry, REST), points(&[&WALL]));
        // Out in the open its corners stay at rest, and beyond the room's floor, where
        // Buzz has no ground beside them, they go.
        for (place, stay) in [([9600, -6400, 48000], true), ([96000, -6400, 48000], false)] {
            game.mesh(2, 8, platform, place, 3);
            assert_eq!(after(&game, &mut geometry, REST), with(place));
            let rest = if stay { with(place) } else { points(&[&WALL]) };
            assert_eq!(after(&game, &mut geometry, 1), rest, "{place:?}");
        }

        // A wall that reaches down through the room's floor, with a ceiling of its own
        // under that floor: among its own faces Buzz would be over a back, and at rest the
        // room's floor is his ground.
        let wall = quad([100, 100, -100], [100, -300, 100], [SIDE; 2]);
        let ceiling = quad([-100, 100, -400], [400, 100, 400], [DOWN; 2]);
        let through = game.add(&tree(&[wall, ceiling]));
        game.mesh(2, 8, through, [9600, 0, 48000], 3);
        assert_eq!(after(&game, &mut geometry, REST), points(&[&WALL]));
        let rest = with([9600, 0, 48000]);
        assert_eq!(after(&game, &mut geometry, 1), rest);
    }

    #[test]
    fn a_platform_at_rest_is_held_to_the_other_platforms_once() {
        // A second platform: a ceiling under the places beside the corners of the first,
        // over whose back Buzz would be.
        let (mut game, first) = room_with_a_platform();
        let ceiling = quad([0, 0, -500], [400, 0, 500], [DOWN; 2]);
        let second = game.add(&tree(&[ceiling]));
        game.mesh(4, 8, second, [12800, -8000, 16000], 5);
        let mut geometry = Geometry::default();
        let with = |place| points(&[&WALL, &on_platform(place)]);
        // Both come to rest in one frame, and the corners of the first go.
        let place = [9600, -6400, 16000];
        assert_eq!(after(&game, &mut geometry, REST), with(place));
        assert_eq!(after(&game, &mut geometry, 1), points(&[&WALL]));
        // The second goes away: the first is not tested again until it has moved itself.
        game.mesh(4, 8, second, [12800, -8000, 80000], 5);
        assert_eq!(after(&game, &mut geometry, 2 * REST), points(&[&WALL]));
        let moved = [9600, -6400, 16064];
        game.mesh(2, 8, first, moved, 3);
        assert_eq!(after(&game, &mut geometry, 1), with(moved));
        assert_eq!(after(&game, &mut geometry, REST), with(moved));
        // The second comes back in the frame in which the first comes to rest: it counts
        // where it is in that frame.
        game.mesh(2, 8, first, place, 3);
        assert_eq!(after(&game, &mut geometry, REST), with(place));
        game.mesh(4, 8, second, [12800, -8000, 16000], 5);
        assert_eq!(after(&game, &mut geometry, 1), points(&[&WALL]));
    }

    #[test]
    fn more_meshes_on_platforms_than_the_game_has_platforms_are_not_tested() {
        // A wall segment of the room is 3,008 units in front of the platform's wall, and
        // 32 more meshes are on platforms beyond the room's floor: the game has 32 platforms.
        let (mut game, platform) = room_with_a_platform();
        game.segments(&[[494, 100], [494, 900]]);
        let far = |slot: usize| [96000 + 64000 * slot as i32, -6400, 48000];
        (3..35).for_each(|slot| game.mesh(slot, 8, platform, far(slot), 3));
        let mut geometry = Geometry::default();
        let own = (3..35).flat_map(|slot| on_platform(far(slot)));
        let own = Vec::from_iter(own.chain(on_platform([9600, -6400, 16000])));
        let all = points(&[&WALL, &own]);
        assert_eq!(after(&game, &mut geometry, 3 * REST), all);
        // Without one of them they are a level's, and are tested in that frame: they
        // have stood.
        game.mesh(34, 0, platform, far(34), 3);
        assert_eq!(after(&game, &mut geometry, 1), points(&[&WALL]));
    }

    #[test]
    fn a_platform_comes_to_rest_anew() {
        // A fixed mesh: a ceiling under the places beside the corners of the platform.
        let (mut game, _) = room_with_a_platform();
        let ceiling = quad([0, 0, -500], [400, 0, 500], [DOWN; 2]);
        let ceiling = game.add(&tree(&[ceiling]));
        game.mesh(1, 6, ceiling, [12800, -8000, 16000], 0);
        let (mut geometry, mut arrows) = (Geometry::default(), Arrows::default());
        let (moving, rest) = (
            points(&[&WALL, &on_platform([9600, -6400, 16000])]),
            points(&[&WALL]),
        );
        assert_eq!(after(&game, &mut geometry, REST), moving);
        assert_eq!(after(&game, &mut geometry, 1), rest);
        // The game switches the ceiling off and on: the platform comes to rest anew.
        game.mesh(1, 0, ceiling, [12800, -8000, 16000], 0);
        assert_eq!(after(&game, &mut geometry, 1), moving);
        assert_eq!(after(&game, &mut geometry, 2 * REST), moving);
        game.mesh(1, 6, ceiling, [12800, -8000, 16000], 0);
        assert_eq!(after(&game, &mut geometry, REST), moving);
        assert_eq!(after(&game, &mut geometry, 1), rest);
        // So after another clearance.
        game.refresh(&mut geometry, 4095);
        assert_eq!(geometry.corners(), moving);
        assert_eq!(after(&game, &mut geometry, 1), moving);
        assert_eq!(after(&game, &mut geometry, REST), rest);

        // A platform that turns in every frame never rests: a quarter of yaw takes +Z to
        // +X.
        let turned = [[6400, -16000, 12800], [12800, -16000, 12800]];
        for _ in 0..REST {
            game.platform(3, [0, 4096, 0], 8);
            assert_eq!(after(&game, &mut geometry, 1), points(&[&WALL, &turned]));
            game.platform(3, [0; 3], 8);
            assert_eq!(after(&game, &mut geometry, 1), moving);
        }
        // A hit at a corner that the platform leaves out at rest has its arrow.
        assert_eq!(after(&game, &mut geometry, REST), rest);
        let (mut frame, corner) = (Frame::default(), point([12800, -16000, 19200]));
        (frame.hit.serial, frame.hit.mesh) = (1, 2);
        (frame.hit.local, frame.free) = (point([3200, -9600, 3200]), 2000);
        let chosen = arrows.choose(&geometry, &frame, |_, _| 0);
        assert_eq!(chosen.unwrap().first(), Some(&Arrow { corner, hit: true }));
        // While the corners that Buzz cannot use are not hidden, nothing comes to rest.
        game.hide = false;
        let under = [[32000, 9600, 32000], [32000, 19200, 35200], UNDER];
        let all = points(&[&WALL, &under, &on_platform([9600, -6400, 16000])]);
        assert_eq!(after(&game, &mut geometry, 1), all);
        assert_eq!(after(&game, &mut geometry, 3 * REST), all);
    }

    #[test]
    fn another_setting_or_mesh_makes_the_corners_anew() {
        let mut game = room(&[]);
        // Three meshes that are off at first: a ceiling between the floor and the wall,
        // another wall in the open, and the same where it looks down.
        let other = [[500, -300, 1000], [500, -300, 1100], [500, -600, 1000]];
        let ceiling = quad([0, -100, 0], [2000, -100, 2000], [DOWN; 2]);
        let more = [
            ceiling,
            triangle(other, SIDE),
            triangle(other, [6924, 14849, 0]),
        ];
        let [ceiling, upright, down] = more.map(|record| game.add(&tree(&[record])));
        let mut geometry = Geometry::default();
        let mut corners = |game: &Game, clearance| {
            game.refresh(&mut geometry, clearance);
            // Nothing is read again.
            assert_eq!(game.reads.get(), 1);
            (geometry.corners().to_vec(), geometry.generation())
        };
        let over = [[32000, -9600, 32000], [32000, -9600, 35200], OVER];
        let under = [[32000, 9600, 32000], [32000, 19200, 35200], UNDER];
        let (hidden, generation) = corners(&game, 4096);
        assert_eq!(hidden, points(&[&over]));
        // The setting off and on again, and another clearance: a hit keeps its arrow.
        game.hide = false;
        let all = points(&[&over, &under]);
        assert_eq!(corners(&game, 4096), (all, generation));
        let higher = points(&[&over[2..], &under[1..]]);
        assert_eq!(corners(&game, 9600), (higher, generation));
        game.hide = true;
        let higher = points(&[&over[2..]]);
        assert_eq!(corners(&game, 9600), (higher, generation));
        assert_eq!(corners(&game, 4096), (hidden.clone(), generation));

        // The other wall has its corners, and where it looks down none.
        game.mesh(2, 6, upright, [0; 3], 0);
        let more = other.map(|corner| corner.map(|part| 32 * i32::from(part)));
        assert_eq!(corners(&game, 4096).0, points(&[&over, &more]));
        game.mesh(2, 0, upright, [0; 3], 0);
        game.mesh(3, 6, down, [0; 3], 0);
        assert_eq!(corners(&game, 4096).0, hidden);
        // Over the ceiling every corner goes, until the game switches the ceiling off.
        game.mesh(1, 6, ceiling, [0; 3], 0);
        assert!(corners(&game, 4096).0.is_empty());
        game.mesh(1, 0, ceiling, [0; 3], 0);
        assert_eq!(corners(&game, 4096).0, hidden);
    }

    /// The agent must not end the game for what the game holds, whatever that is.
    #[test]
    fn a_refresh_returns_for_damaged_data() {
        let random = random();
        let (mut whole, trees) = level();
        whole.mesh(2, 8, trees[1], [16000, -5503, 6400], 3);
        whole.platform(3, [0, 4096, 0], 8);
        // Two lists of wall segments across the floor, after the trees.
        let lists = whole.block.len();
        whole.segments(&[[0, 900], [900, 900], [900, 0]]);
        whole.segments(&[[100, 0], [100, 1000]]);
        let (mut geometry, mut arrows) = (Geometry::default(), Arrows::default());
        for round in 0..30_000 {
            // Other bytes, a part of the data that the game cannot read, and another
            // number of the level.
            let (game, number) = whole.damaged(lists, &random);
            let mut level = game.level();
            stray(&mut level, number, &random);
            // A visit ends in every seventh round: the game writes the data in a load alone,
            // and the geometry reads it once for a visit.
            level.transition = (round % 7 == 0) as i16;
            let read = |address, bytes: &mut [u8]| game.read(address, bytes);
            let rotate = |_| [[(); 3]; 3].map(|row| row.map(|()| random(1 << 16) as i16));
            let (clearance, hide) = ([0, 4096, 15_000, u32::MAX][random(4)], random(2) == 0);
            // In every eighth round the platform comes to rest, in the last of its frames.
            let frames = if round % 8 == 1 { REST } else { 0 };
            for _ in 0..=frames {
                geometry.refresh(&level, clearance, hide, read, rotate);
            }

            // Everything else that the agent asks of the geometry. Half of the hits are of
            // the fixed mesh, and half are at one of its corners.
            let part = || [0, i32::MIN, i32::MAX, random(1 << 20) as i32][random(4)];
            let place = || point([part(), part(), part()]);
            geometry.away_from_floors(place());
            let hit = Hit {
                serial: random(3) as u32,
                mesh: [0, random(302) as i32 - 1][random(2)],
                local: [point(FIXED[random(7)]), place()][random(2)],
            };
            let frame = Frame {
                hit,
                free: [-1, 3, 9, 2000, i32::MAX][random(5)],
                paused: random(2) == 0,
                delta: [1, 2, i32::MIN, i32::MAX][random(4)],
                buzz: place(),
            };
            let view = |_, _| (round % 5 == 0) as i32;
            arrows.choose(&geometry, &frame, view).unwrap();
        }

        // The visit ends, and the level is there as it is, after all of that.
        whole.platform(3, [0, 4096, 0], 0);
        whole.transition = (1, 0);
        whole.refresh(&mut geometry, 4096);
        whole.transition = (0, 0);
        whole.refresh(&mut geometry, 4096);
        let own = [[19200, -15103, 3200], [19200, -15103, 9600]];
        assert_eq!(geometry.corners(), points(&[&FIXED, &own]));
    }
}
