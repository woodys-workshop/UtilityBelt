//! The level in the collision view: the faces of the collision meshes that stop Buzz,
//! where they are in a frame, colored by what a face does to him and outlined, the
//! infinite walls: the level's wall segments, which stop him from one side at every
//! height, what he can hold on to, the fluids and the air streams.

use std::collections::TryReserveError;

use super::{Shapes, color, fluids, holds, streams};
use crate::shadow_boxes::geometry::{Record, nodes, records, wall_lists};
use crate::shadow_boxes::surface::WALKABLE;
use crate::shadow_boxes::{Level, Point};

/// The bytes of the place of the game's camera, `Nu3D::Camera::g_cameraWorldPos`: three
/// floats in world units.
pub const CAMERA: usize = 12;

/// The color of the picture where no face is, for the game's function that clears it.
pub const BACKGROUND: u32 = 0xFF10_1418;

/// The surface of a mesh whose faces do nothing but stop Buzz. A mesh has its surface in
/// the low byte of its flags.
const PLAIN: u8 = 255;

/// The colors of a plain face: one that Buzz can stand on, one that looks down more than
/// that, and any other.
const FLOOR: [u8; 3] = [80, 200, 100];
const CEILING: [u8; 3] = [200, 110, 210];
const WALL: [u8; 3] = [110, 140, 225];
/// The colors of the other surfaces: two that hurt Buzz, low traction, slippery, and a
/// surface that the code of a level tests, as a switch for a stomp.
const HURTS: [u8; 3] = [240, 70, 50];
const HURTS_MORE: [u8; 3] = [150, 20, 20];
pub(super) const LOW_TRACTION: [u8; 3] = [60, 200, 230];
const SLIPPERY: [u8; 3] = [235, 240, 255];
const TESTED: [u8; 3] = [245, 205, 50];
/// The color of the outlines.
const OUTLINE: [u8; 3] = [24, 28, 40];

/// The colors of an infinite wall: seen from the side that stops Buzz, and from behind.
const STOPS: [u8; 3] = [255, 120, 30];
const BEHIND: [u8; 3] = [150, 150, 160];

/// Where the light comes from, as a direction of length 1. A face that looks there has
/// its color, and one that looks away from it two fifths of it.
const LIGHT: [f32; 3] = [0.37, -0.80, 0.47];

/// How far an outline is in front of its face, in world units, so that the face does not
/// hide it.
const LIFT: f32 = 1.5;

/// How far an infinite wall goes up and down from the camera's height, in world units:
/// farther than the far corners of the game's view, whose far distance is 48,000.
pub(super) const SPAN: f32 = 131_072.0;

/// Where the game has what the level's view reads beside the level's collision.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sources {
    /// Where it has the address of the record of the swings: an entry of
    /// `Toy2::Levels::g_recordData`, which has the records of the poles, of the ziplines
    /// and of the air streams in other entries.
    pub swings: u32,
    /// The height of the water of Al's Penthouse, for `fluids::add`.
    pub water: u32,
    /// What says whether an air stream runs, for `streams::add`.
    pub fans: [u32; 6],
}

/// The level's collision as a frame draws it.
#[derive(Default)]
pub struct Faces {
    /// The copy of the level's collision data, which every frame reads.
    block: Vec<u8>,
    /// The faces with their outlines, and the infinite walls: they take the place of the
    /// level's picture. The walls are apart for the game's fog, which their far ends
    /// would take to all of them.
    pub shapes: Shapes,
    pub walls: Shapes,
    /// What goes over the frame's picture: the volumes of the swings, of the poles and of
    /// the ziplines, the fluids and the air streams.
    pub over: Shapes,
}

impl Faces {
    /// Makes the shapes of a frame from what the game holds of its level. `camera` has
    /// the place of the game's camera, and `at` is where the game has the rest.
    ///
    /// `read` copies game memory from an address into the bytes and says whether it
    /// could, and `rotate` is the game's function `Nu3D::Math::EulerToRotationMatrix`,
    /// which makes the matrix of three angles. False, and no shapes, where the game is in
    /// no level, where what it holds is not the data of a level, and where a buffer finds
    /// no memory.
    pub fn make(
        &mut self,
        level: &Level<'_>,
        camera: &[u8; CAMERA],
        at: &Sources,
        mut read: impl FnMut(u32, &mut [u8]) -> bool,
        rotate: impl Fn([i16; 3]) -> [[i16; 3]; 3],
    ) -> bool {
        self.clear();
        let [a, b, c, d, e, f, g, h, i, j, k, l] = *camera;
        let camera = [[a, b, c, d], [e, f, g, h], [i, j, k, l]].map(f32::from_le_bytes);
        let made = self.fill(level, camera, &mut read, rotate).is_some()
            && self.add(level.file, camera, at, read).is_ok();
        if !made {
            self.clear();
        }
        made
    }

    fn clear(&mut self) {
        for shapes in [&mut self.shapes, &mut self.walls, &mut self.over] {
            shapes.clear();
        }
    }

    /// Adds what is no face of a mesh and no wall segment.
    fn add(
        &mut self,
        file: i32,
        camera: [f32; 3],
        at: &Sources,
        mut read: impl FnMut(u32, &mut [u8]) -> bool,
    ) -> Result<(), TryReserveError> {
        holds::add(&mut self.over, at.swings, &mut read)?;
        fluids::add(&mut self.over, file, camera, number(&mut read, at.water))?;
        streams::add(&mut self.over, file, at, read)
    }

    fn fill(
        &mut self,
        level: &Level<'_>,
        camera: [f32; 3],
        mut read: impl FnMut(u32, &mut [u8]) -> bool,
        rotate: impl Fn([i16; 3]) -> [[i16; 3]; 3],
    ) -> Option<()> {
        let length = level.length(&mut read)? as usize;
        // The room for the data is there before the bytes are: `resize` allocates nothing.
        self.block.clear();
        self.block.try_reserve(length).ok()?;
        self.block.resize(length, 0);
        if !read(level.start, &mut self.block) {
            return None;
        }
        for mesh in level.meshes() {
            let mesh = mesh?;
            if mesh.kind == 0 {
                continue;
            }
            let nodes = nodes(&self.block, level.start, mesh.tree)?;
            let (rotation, surface) = (mesh.rotation(&rotate), mesh.flags as u8);
            let shapes = &mut self.shapes;
            records(nodes, &rotation, mesh.origin, |record| {
                face(shapes, &record, surface)
            })?;
        }
        let walls = &mut self.walls;
        wall_lists(&self.block, level.start, level.wall_lists, |points| {
            ribbons(walls, points, camera)
        })
    }
}

/// A place of the level in world units.
pub(super) fn world(point: Point) -> [f32; 3] {
    [point.x, point.y, point.z].map(|part| part as f32 / 32.0)
}

/// A number of 32 bits that the game has at an address, or nothing where `read` cannot
/// copy it.
pub(super) fn number(read: &mut impl FnMut(u32, &mut [u8]) -> bool, address: u32) -> Option<i32> {
    let mut bytes = [0; 4];
    read(address, &mut bytes).then(|| i32::from_le_bytes(bytes))
}

/// A normal as the game holds it, with 16,384 for one, as a direction.
fn direction(normal: Point) -> [f32; 3] {
    [normal.x, normal.y, normal.z].map(|part| part as f32 / 16384.0)
}

/// How bright a face is that looks along a direction of length 1.
fn shade([x, y, z]: [f32; 3]) -> f32 {
    let [a, b, c] = LIGHT;
    0.7 + 0.3 * (x * a + y * b + z * c)
}

/// The color of a face with a normal, of a mesh with a surface.
fn paint(surface: u8, normal: Point) -> [u8; 3] {
    match surface {
        0..=3 => HURTS,
        4..=7 => LOW_TRACTION,
        13 => SLIPPERY,
        16..=19 => HURTS_MORE,
        // Y points down, so a floor has a normal with a negative Y.
        PLAIN if normal.y < WALKABLE => FLOOR,
        PLAIN if normal.y > -WALKABLE => CEILING,
        PLAIN => WALL,
        _ => TESTED,
    }
}

/// Adds a face of a mesh with a surface: its triangle or its two, and its outline.
fn face(shapes: &mut Shapes, record: &Record, surface: u8) -> Result<(), TryReserveError> {
    let lit = |normal| color(paint(surface, normal), shade(direction(normal)), 255);
    let [a, b, c] = record.corners.map(world);
    shapes.triangle([a, b, c], lit(record.normal))?;
    let second = record.second.map(|(d, normal)| (world(d), normal));
    if let Some((d, normal)) = second {
        shapes.triangle([b, d, c], lit(normal))?;
    }
    // Around a quad the corners follow each other as the first, the second, the fourth
    // and the third.
    let ring = [Some(a), Some(b), second.map(|(d, _)| d), Some(c)];
    let ring = ring.into_iter().flatten();
    let [x, y, z] = direction(record.normal).map(|part| LIFT * part);
    let lifted = |[a, b, c]: [f32; 3]| [a + x, b + y, c + z];
    for (from, to) in ring.clone().zip(ring.cycle().skip(1)) {
        shapes.line([lifted(from), lifted(to)], color(OUTLINE, 1.0, 255))?;
    }
    Ok(())
}

/// Adds the wall segments of a list as ribbons, from each of its points to the next. A
/// ribbon goes `SPAN` up and down from the camera's height, so that no picture shows its
/// ends, and has a line at each point of its list. A segment stops Buzz from the side
/// that `(z1 - z2, x2 - x1)` points to: seen from there its ribbon has another color than
/// from behind. A ribbon is lit, as a face is.
fn ribbons(
    shapes: &mut Shapes,
    points: &[[u8; size_of::<Point>()]],
    [eye_x, eye_y, eye_z]: [f32; 3],
) -> Result<(), TryReserveError> {
    let (top, bottom) = (eye_y - SPAN, eye_y + SPAN);
    // A point has its X and its Z in world units, and a number of the game's own for Y.
    let points = points.iter().filter_map(|point| Point::read(point));
    let points = points.map(|point| [point.x as f32, point.z as f32]);
    for ([x1, z1], [x2, z2]) in points.clone().zip(points.clone().skip(1)) {
        let (across, along) = (z1 - z2, x2 - x1);
        let side = (eye_x - x1) * across + (eye_z - z1) * along;
        let rgb = if side > 0.0 { STOPS } else { BEHIND };
        // The side of the ribbon that the camera sees looks along this.
        let length = (across * across + along * along)
            .sqrt()
            .max(f32::MIN_POSITIVE);
        let toward = if side > 0.0 { length } else { -length };
        let fill = color(rgb, shade([across / toward, 0.0, along / toward]), 255);
        let (first, last) = ([x1, top, z1], [x2, bottom, z2]);
        shapes.triangle([first, [x2, top, z2], [x1, bottom, z1]], fill)?;
        shapes.triangle([last, [x1, bottom, z1], [x2, top, z2]], fill)?;
    }
    for [x, z] in points {
        // A little toward the camera, so that the ribbons at the point do not hide it.
        let (ahead, beside) = (eye_x - x, eye_z - z);
        let length = (ahead * ahead + beside * beside).sqrt().max(LIFT);
        let (x, z) = (x + LIFT * ahead / length, z + LIFT * beside / length);
        shapes.line([[x, top, z], [x, bottom, z]], color(OUTLINE, 1.0, 255))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use belt_data::{Primitive, TypeKind, TypeRef};

    use super::super::tests::{colors, extent, positions, random};
    use super::*;
    use crate::shadow_boxes::tests::{
        DOWN, Game, SIDE, START, UP, point, quad, quarter_turn, stray, tree, triangle,
    };

    /// A floor of 100 by 200 world units, and a wall of 200 by 100 that looks along +X.
    const FLOOR_QUAD: ([i16; 3], [i16; 3]) = ([0, 0, 0], [100, 0, 200]);
    const WALL_TRIANGLE: [[i16; 3]; 3] = [[0, 0, 0], [0, -100, 0], [0, 0, 200]];

    /// A level with these records as a fixed mesh in slot 0, which has a plain surface and
    /// its origin at 10, -20 and 30 world units, and the address of its tree.
    fn level(records: &[Vec<u8>]) -> (Game, u32) {
        let (mut game, trees) = Game::new(&[tree(records)]);
        game.mesh(0, 6, trees[0], [320, -640, 960], 0);
        game.flags(0, PLAIN.into());
        (game, trees[0])
    }

    /// The shapes of a frame, with the camera at a place in world units.
    fn make(game: &Game, faces: &mut Faces, camera: [f32; 3]) -> bool {
        let camera = camera.map(f32::to_le_bytes);
        let camera = camera.as_flattened().try_into().unwrap();
        let read = |address, bytes: &mut [u8]| game.read(address, bytes);
        let (level, at) = (game.level(), Sources::default());
        faces.make(&level, camera, &at, read, quarter_turn)
    }

    /// The faces of a level, as the places of the triangles' and of the lines' vertices.
    fn places(game: &Game) -> (Vec<[f32; 3]>, Vec<[f32; 3]>) {
        let mut faces = Faces::default();
        assert!(make(game, &mut faces, [0.0; 3]));
        let shapes = &faces.shapes;
        (positions(&shapes.triangles), positions(&shapes.lines))
    }

    #[test]
    fn faces_of_a_mesh_where_it_is() {
        let floor = quad(FLOOR_QUAD.0, FLOOR_QUAD.1, [UP; 2]);
        let (game, _) = level(&[floor, triangle(WALL_TRIANGLE, SIDE)]);
        let mut faces = Faces::default();
        assert!(make(&game, &mut faces, [0.0; 3]));
        // The quad is two triangles that share its second and its third corner.
        let [a, b, c, d] = [[10, 30], [110, 30], [10, 230], [110, 230]];
        let floor = [a, b, c, b, d, c].map(|[x, z]| [x as f32, -20.0, z as f32]);
        let wall = [
            [10.0, -20.0, 30.0],
            [10.0, -120.0, 30.0],
            [10.0, -20.0, 230.0],
        ];
        let triangles = &faces.shapes.triangles;
        assert_eq!(positions(triangles), [&floor[..], &wall[..]].concat());
        // Each face has the color of what it is, lit by its normal.
        let lit = |rgb, normal| color(rgb, shade(normal), 255);
        let (green, blue) = (lit(FLOOR, [0.0, -1.0, 0.0]), lit(WALL, [1.0, 0.0, 0.0]));
        let painted = colors(triangles);
        assert_eq!(painted, [[green; 6].as_slice(), &[blue; 3]].concat());
        assert_eq!((green, blue), (0xFF4B_BC5E, 0xFF59_71B6));

        // The outline of the quad goes around it, 1.5 world units in front of it, and so
        // does that of the triangle.
        let around = [a, b, b, d, d, c, c, a].map(|[x, z]| [x as f32, -21.5, z as f32]);
        let [a, b, c] = wall.map(|[x, y, z]| [x + 1.5, y, z]);
        let lines = &faces.shapes.lines;
        let places = positions(lines);
        assert_eq!(places, [&around[..], &[a, b, b, c, c, a]].concat());
        assert!(lines.iter().all(|vertex| vertex.color == 0xFF18_1C28));
    }

    #[test]
    fn a_face_has_the_color_of_what_it_does_to_buzz() {
        // A plain face is a floor up to 60 degrees from level, as for the game, and a
        // face that looks down more than that is no wall.
        let plain = |y| paint(PLAIN, point([0, y, 0]));
        assert_eq!([plain(-16384), plain(-8193)], [FLOOR; 2]);
        assert_eq!([plain(-8192), plain(0), plain(8192)], [WALL; 3]);
        assert_eq!([plain(8193), plain(16384)], [CEILING; 2]);
        // Any other surface has its color whatever the face looks at.
        let surfaces = [
            (0, HURTS),
            (3, HURTS),
            (4, LOW_TRACTION),
            (7, LOW_TRACTION),
            (13, SLIPPERY),
            (16, HURTS_MORE),
            (19, HURTS_MORE),
            (8, TESTED),
            (14, TESTED),
            (36, TESTED),
            (254, TESTED),
        ];
        for (surface, rgb) in surfaces {
            let colors = [-16384, 0, 16384].map(|y| paint(surface, point([0, y, 0])));
            assert_eq!(colors, [rgb; 3], "{surface}");
        }
        // The surface of a mesh is the low byte of its flags, of which 0x200 lets the
        // camera through.
        let (mut game, _) = level(&[triangle(WALL_TRIANGLE, UP)]);
        let mut faces = Faces::default();
        for (flags, rgb) in [(0x00FF, FLOOR), (0x02FF, FLOOR), (0x0200, HURTS)] {
            game.flags(0, flags);
            assert!(make(&game, &mut faces, [0.0; 3]));
            let lit = color(rgb, shade([0.0, -1.0, 0.0]), 255);
            let mut colors = faces.shapes.triangles.iter().map(|vertex| vertex.color);
            assert!(colors.all(|color| color == lit));
        }
        // A face toward the light has its color, and one that looks away two fifths.
        assert!((shade(LIGHT) - 1.0).abs() < 0.001);
        assert!((shade(LIGHT.map(|part| -part)) - 0.4).abs() < 0.001);
    }

    #[test]
    fn a_platform_moves_and_turns_its_faces() {
        let (mut game, tree) = level(&[triangle(WALL_TRIANGLE, SIDE)]);
        // On a platform that does not turn its mesh, at another place.
        game.mesh(0, 8, tree, [16000, 0, 0], 3);
        game.platform(3, [0, 4096, 0], 0);
        let wall = [[500.0, 0.0, 0.0], [500.0, -100.0, 0.0], [500.0, 0.0, 200.0]];
        let outline = |[a, b, c]: [[f32; 3]; 3]| vec![a, b, b, c, c, a];
        let lifted = wall.map(|[x, y, z]| [x + 1.5, y, z]);
        assert_eq!(places(&game), (wall.to_vec(), outline(lifted)));
        // Turned by a quarter of yaw: +Z goes to +X, and the wall looks along -Z.
        game.platform(3, [0, 4096, 0], 8);
        let wall = [[500.0, 0.0, 0.0], [500.0, -100.0, 0.0], [700.0, 0.0, 0.0]];
        let lifted = wall.map(|[x, y, z]| [x, y, z - 1.5]);
        assert_eq!(places(&game), (wall.to_vec(), outline(lifted)));
        let mut faces = Faces::default();
        assert!(make(&game, &mut faces, [0.0; 3]));
        let lit = color(WALL, shade([0.0, 0.0, -1.0]), 255);
        let mut colors = faces.shapes.triangles.iter().map(|vertex| vertex.color);
        assert!(colors.all(|color| color == lit));
        // The platform has moved on in the next frame.
        game.mesh(0, 8, tree, [16000, -3200, 320], 3);
        let wall = wall.map(|[x, y, z]| [x, y - 100.0, z + 10.0]);
        assert_eq!(places(&game).0, wall);
    }

    #[test]
    fn only_the_meshes_that_stop_buzz_have_faces() {
        let (mut game, tree) = level(&[triangle(WALL_TRIANGLE, SIDE)]);
        let drawn = |game: &Game| places(game).0.len() / 3;
        // Fixed meshes of both kinds and a mesh on a platform.
        for (kind, faces) in [(6, 1), (7, 1), (8, 1), (0, 0), (5, 0), (9, 0)] {
            game.mesh(0, kind, tree, [0; 3], 0);
            assert_eq!(drawn(&game), faces, "{kind}");
        }
        // Buzz passes through a mesh with 0x100, and one with 0x400 is the outline of a
        // sector.
        game.mesh(0, 6, tree, [0; 3], 0);
        for (flags, faces) in [(0x00FF, 1), (0x01FF, 0), (0x04FF, 0), (0x02FF, 1)] {
            game.flags(0, flags);
            assert_eq!(drawn(&game), faces, "{flags:#X}");
        }
        // The same tree in two slots is two meshes.
        game.mesh(7, 7, tree, [3200, 0, 0], 0);
        game.flags(0, 0x00FF);
        assert_eq!(drawn(&game), 2);
    }

    #[test]
    fn infinite_walls_are_ribbons_around_the_camera() {
        let (mut game, _) = level(&[triangle(WALL_TRIANGLE, UP)]);
        // Two segments, from 100, 0 over 100, 400 to 300, 400 on X and Z. The first stops
        // Buzz from the side of the smaller X, and the second from that of the larger Z.
        game.segments(&[[100, 0], [100, 400], [300, 400]]);
        let mut faces = Faces::default();
        let eye = [0.0, 1000.0, 200.0];
        assert!(make(&game, &mut faces, eye));
        let (top, bottom) = (1000.0 - SPAN, 1000.0 + SPAN);
        let ribbon = |[x1, z1]: [f32; 2], [x2, z2]: [f32; 2]| {
            let quad = [
                [x1, top, z1],
                [x2, top, z2],
                [x1, bottom, z1],
                [x2, bottom, z2],
            ];
            [quad[0], quad[1], quad[2], quad[3], quad[2], quad[1]]
        };
        let first = ribbon([100.0, 0.0], [100.0, 400.0]);
        let second = ribbon([100.0, 400.0], [300.0, 400.0]);
        // The ribbons are apart from the face of the mesh.
        let (face, walls) = (&faces.shapes.triangles, &faces.walls.triangles);
        assert_eq!(face.len(), 3);
        assert_eq!(positions(walls), [first, second].concat());
        // The camera is in front of the first and behind the second. Each is lit as a
        // face that looks at the camera.
        let lit = |rgb, normal| color(rgb, shade(normal), 255);
        let (orange, gray) = (lit(STOPS, [-1.0, 0.0, 0.0]), lit(BEHIND, [0.0, 0.0, -1.0]));
        assert_eq!(colors(walls), [[orange; 6], [gray; 6]].concat());
        // Apart from the outline of the face, a line at each point: upright, within 1.5
        // world units of it, and in the color of the outlines.
        let (outline, lines) = (&faces.shapes.lines, &faces.walls.lines);
        let points = [[100.0, 0.0], [100.0, 400.0], [300.0, 400.0]];
        assert_eq!((outline.len(), lines.len()), (6, 2 * points.len()));
        for (line, [x, z]) in positions(lines).chunks(2).zip(points) {
            let ([x1, y1, z1], [x2, y2, z2]) = (line[0], line[1]);
            assert_eq!(([x1, z1], y1, y2), ([x2, z2], top, bottom));
            let from = ((x1 - x).powi(2) + (z1 - z).powi(2)).sqrt();
            let nearer = (x1 - eye[0]).powi(2) + (z1 - eye[2]).powi(2);
            assert!((from - 1.5).abs() < 0.001, "{from}");
            assert!(nearer < (x - eye[0]).powi(2) + (z - eye[2]).powi(2));
        }
        assert!(colors(lines).iter().all(|color| *color == 0xFF18_1C28));

        // From the other side of both, and far below the level: the ribbons are around
        // the height of the camera.
        let eye = [200.0, 375_000.0, 500.0];
        assert!(make(&game, &mut faces, eye));
        let walls = &faces.walls.triangles;
        let (gray, orange) = (lit(BEHIND, [1.0, 0.0, 0.0]), lit(STOPS, [0.0, 0.0, 1.0]));
        assert_eq!(colors(walls), [[gray; 6], [orange; 6]].concat());
        assert_eq!(extent(walls)[1], [375_000.0 - SPAN, 375_000.0 + SPAN]);

        // The newest list names the list before it: both are drawn.
        game.segments(&[[0, 0], [0, 50]]);
        assert!(make(&game, &mut faces, eye));
        assert_eq!(faces.walls.triangles.len(), 3 * 6);
        assert_eq!(faces.walls.lines.len(), 5 * 2);
    }

    #[test]
    fn no_shapes_from_what_is_no_level() {
        let shapes = |change: &dyn Fn(&mut Game)| {
            let (mut game, _) = level(&[triangle(WALL_TRIANGLE, UP)]);
            game.segments(&[[0, 0], [0, 50]]);
            let mut faces = Faces::default();
            // The shapes of the frame before do not stay.
            assert!(make(&game, &mut faces, [0.0; 3]));
            change(&mut game);
            let made = make(&game, &mut faces, [0.0; 3]);
            let (face, walls) = (&faces.shapes, &faces.walls);
            let lengths = |shapes: &Shapes| [shapes.triangles.len(), shapes.lines.len()];
            (made, lengths(face), lengths(walls))
        };
        // The face with its outline, and a ribbon with the lines at its two points.
        assert_eq!(shapes(&|_| ()), (true, [3, 6], [6, 4]));
        let none = (false, [0; 2], [0; 2]);
        // The level select, a visit that has ended, and data that is not a level's.
        assert_eq!(shapes(&|game| game.file = 16), none);
        assert_eq!(shapes(&|game| game.transition = (1, 0)), none);
        assert_eq!(shapes(&|game| game.block[0] += 1), none);
        // A transition that is under way draws on.
        assert!(shapes(&|game| game.transition = (1, 20)).0);
        // A tree and a list of wall segments that the data does not have.
        assert_eq!(shapes(&|game| game.mesh(0, 6, game.end, [0; 3], 0)), none);
        assert_eq!(shapes(&|game| game.wall_lists = START + 2), none);
        // A level without wall segments has no list.
        assert_eq!(shapes(&|game| game.wall_lists = 0), (true, [3, 6], [0; 2]));
    }

    /// The agent must not end the game for what the game holds, whatever that is.
    #[test]
    fn the_shapes_are_made_from_damaged_data() {
        let random = random();
        let floor = quad(FLOOR_QUAD.0, FLOOR_QUAD.1, [UP, DOWN]);
        let (mut whole, tree) = level(&[floor, triangle(WALL_TRIANGLE, SIDE)]);
        whole.mesh(2, 8, tree, [16000, -5503, 6400], 3);
        whole.platform(3, [0, 4096, 0], 8);
        let lists = whole.block.len();
        whole.segments(&[[0, 900], [900, 900], [900, 0]]);
        whole.segments(&[[100, 0], [100, 1000]]);
        let mut faces = Faces::default();
        for _ in 0..20_000 {
            // Other bytes, a part of the data that the game cannot read, and another
            // number of the level.
            let (game, number) = whole.damaged(lists, &random);
            let mut level = game.level();
            stray(&mut level, number, &random);
            let camera = [f32::MAX, f32::NAN, -1.0e30, 0.0, 500.0, 375_000.0];
            let camera = [(); 3].map(|()| camera[random(camera.len())].to_le_bytes());
            let camera = camera.as_flattened().try_into().unwrap();
            let read = |address, bytes: &mut [u8]| game.read(address, bytes);
            let rotate = |_| [[(); 3]; 3].map(|row| row.map(|()| random(1 << 16) as i16));
            let made = faces.make(&level, camera, &Sources::default(), read, rotate);
            // Whole triangles and whole lines, and none where the data is no level's.
            for shapes in [&faces.shapes, &faces.walls] {
                let (triangles, lines) = (shapes.triangles.len(), shapes.lines.len());
                assert_eq!((triangles % 3, lines % 2), (0, 0));
                assert!(made || (triangles, lines) == (0, 0));
            }
        }
        // The level is there as it is, after all of that.
        assert!(make(&whole, &mut faces, [0.0; 3]));
        let triangles = [&faces.shapes, &faces.walls].map(|shapes| shapes.triangles.len());
        assert_eq!(triangles, [2 * 9, 3 * 6]);
    }

    #[test]
    fn layouts_of_the_type_table() {
        // The place of the camera is three floats, as every executable has it.
        let table = belt_data::type_table();
        let TypeKind::Struct(fields) = &table.types["Vector3F"].kind else {
            panic!("Vector3F is not a struct");
        };
        let floats = fields.iter().map(|field| (field.offset, &field.ty));
        let float = TypeRef::Primitive(Primitive::F32);
        assert!(floats.eq([0, 4, 8].map(|offset| (offset, &float))));
        assert_eq!(table.types["Vector3F"].size as usize, CAMERA);
        for symbols in belt_data::symbol_tables() {
            let camera = symbols.symbols["Nu3D::Camera::g_cameraWorldPos"]
                .ty
                .as_ref();
            assert_eq!(camera, Some(&TypeRef::Named("Vector3F".into())));
        }
    }
}
