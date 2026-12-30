//! The bodies of the map: surfaces in the level's space, which the level hides where it is
//! in front of them. A body is triangles of three corners each, in world units: a ball, a
//! tube, a hoop, and the view of the game's camera.

use std::f32::consts::{PI, TAU};

use super::{Vector, add, scale, units};
use crate::scene::{NO_TEXTURE, Vertex};
use crate::world::Camera;

/// A ball has this many rings of faces from pole to pole, and this many faces around.
const RINGS: u32 = 16;
const AROUND: u32 = 32;
/// A tube has this many faces around, and a hoop as many along its ring and this many
/// around the line of the ring.
const WALLS: u32 = 64;
const SIDES: u32 = 4;
/// The view of a camera has this many faces from one of its edges to the next.
const ACROSS: u32 = 8;

/// A corner of a body: a place, with a colour of red, green, blue and how much of it covers
/// what is behind the body.
fn corner(position: Vector, colour: [u8; 4], two_sided: bool) -> Vertex {
    Vertex {
        position,
        uv: [0.0; 2],
        colour,
        texture: NO_TEXTURE,
        two_sided: two_sided.into(),
    }
}

/// The triangles of a grid of faces, `rows` by `columns` of them, two for each face: `at`
/// gives the corner of a row and a column.
fn grid(rows: u32, columns: u32, at: impl Fn(u32, u32) -> Vertex) -> Vec<Vertex> {
    let mut points = Vec::new();
    for row in 0..=rows {
        for column in 0..=columns {
            points.push(at(row, column));
        }
    }
    let point = |row: u32, column: u32| points[(row * (columns + 1) + column) as usize];
    let mut corners = Vec::new();
    for row in 0..rows {
        for column in 0..columns {
            let [first, next, below, beyond] = [(0, 0), (0, 1), (1, 0), (1, 1)]
                .map(|(down, across)| point(row + down, column + across));
            corners.extend([first, below, next, next, below, beyond]);
        }
    }
    corners
}

/// A ball around a place. Both sides of its faces are drawn.
pub fn ball(middle: Vector, radius: f32, colour: [u8; 4]) -> Vec<Vertex> {
    grid(RINGS, AROUND, |ring, step| {
        // From one pole to the other, and around.
        let (across, along) = (ring as f32 * PI / RINGS as f32).sin_cos();
        let (sin, cos) = ((step % AROUND) as f32 * TAU / AROUND as f32).sin_cos();
        let place = add(middle, scale([across * cos, along, across * sin], radius));
        corner(place, colour, true)
    })
}

/// The direction on the level plane that is `step / WALLS` of a turn from +Z, with the
/// length 1.
fn outward(step: u32) -> Vector {
    let (sin, cos) = ((step % WALLS) as f32 * TAU / WALLS as f32).sin_cos();
    [sin, 0.0, cos]
}

/// The place in that direction on the ring around a place, on its level plane.
fn on_ring(middle: Vector, radius: f32, step: u32) -> Vector {
    add(middle, scale(outward(step), radius))
}

/// An upright tube around a place, open at both ends, which are `half` above the place and
/// below it. It has its colour at the height of the place and fades out toward both ends,
/// and only the inner sides of its faces are drawn, so that it never lies over what is
/// inside it. Its faces stand between the places of the ring around the place.
pub fn tube(middle: Vector, radius: f32, half: f32, colour: [u8; 4]) -> Vec<Vertex> {
    let [red, green, blue, covers] = colour;
    let rows = [(-half, 0), (0.0, covers), (half, 0)];
    grid(2, WALLS, |row, step| {
        let (height, covers) = rows[row as usize];
        let place = add(on_ring(middle, radius, step), [0.0, height, 0.0]);
        corner(place, [red, green, blue, covers], false)
    })
}

/// The ring around a place as a hoop: a tube around the line through the places of the
/// ring, which reaches `thick` from each of them, by where the place is. Both sides of its
/// faces are drawn.
pub fn hoop(
    middle: Vector,
    radius: f32,
    thick: impl Fn(Vector) -> f32,
    colour: [u8; 4],
) -> Vec<Vertex> {
    grid(WALLS, SIDES, |step, side| {
        let place = on_ring(middle, radius, step);
        // Around the line: away from the middle, up, toward the middle and down.
        let (up, away) = ((side % SIDES) as f32 * TAU / SIDES as f32).sin_cos();
        let [x, _, z] = scale(outward(step), away);
        corner(add(place, scale([x, -up, z], thick(place))), colour, true)
    })
}

/// The view of the game's camera as far as it sees: the pyramid of its rays from the camera
/// to the largest of the distances `far`, in world units, and a round end for each
/// distance, on the sphere of that distance around the camera. Both sides of its faces are
/// drawn. Nothing without a distance, and for a camera without a lens.
pub fn sight(camera: &Camera, far: &[f32], colour: [u8; 4]) -> Vec<Vertex> {
    if far.is_empty() || camera.across == 0 || camera.upward == 0 {
        return Vec::new();
    }
    let from = units(camera.position);
    // The place at a distance on a ray of the view, which is some faces from the first
    // edge of the view across and some upward.
    let at = |across: u32, upward: u32, far: f32| {
        let [x, y] = [across, upward].map(|faces| f64::from(2 * faces) / f64::from(ACROSS) - 1.0);
        corner(add(from, scale(camera.ray(x, y), far)), colour, true)
    };
    let farthest = far.iter().copied().fold(0.0, f32::max);
    let mut corners = Vec::new();
    // The four sides, each between the camera and the farthest end.
    for (side, upright) in [(0, false), (ACROSS, false), (0, true), (ACROSS, true)] {
        corners.extend(grid(1, ACROSS, |end, along| match upright {
            true => at(side, along, end as f32 * farthest),
            false => at(along, side, end as f32 * farthest),
        }));
    }
    for &far in far {
        corners.extend(grid(ACROSS, ACROSS, |across, upward| {
            at(across, upward, far)
        }));
    }
    corners
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{dot, sub};

    const COLOUR: [u8; 4] = [10, 20, 30, 40];

    fn away(corner: &Vertex, from: Vector) -> f32 {
        let apart = sub(corner.position, from);
        dot(apart, apart).sqrt()
    }

    #[test]
    fn a_ball_of_triangles() {
        let middle = [100.0, 200.0, 300.0];
        let ball = ball(middle, 50.0, COLOUR);
        // Every corner is 50 from the middle, from pole to pole, in the colour, and every
        // face has two triangles.
        assert_eq!(ball.len() as u32, 6 * RINGS * AROUND);
        assert!(
            ball.iter()
                .all(|corner| (away(corner, middle) - 50.0).abs() < 1e-3)
        );
        let heights = ball.iter().map(|corner| corner.position[1]);
        assert_eq!(heights.clone().fold(f32::MAX, f32::min), 150.0);
        assert_eq!(heights.fold(f32::MIN, f32::max), 250.0);
        assert!(
            ball.iter()
                .all(|corner| corner.colour == COLOUR && corner.two_sided == 1)
        );
    }

    #[test]
    fn a_tube_of_triangles() {
        let middle = [100.0, 200.0, 300.0];
        let tube = tube(middle, 50.0, 70.0, COLOUR);
        assert_eq!(tube.len() as u32, 12 * WALLS);
        // Every corner is 50 from the axis, at one of three heights: at that of the middle
        // it has the colour, and at the two ends none of it.
        for corner in &tube {
            let [x, y, z] = sub(corner.position, middle);
            assert!((x.hypot(z) - 50.0).abs() < 1e-3);
            let covers = [(-70.0, 0), (0.0, 40), (70.0, 0)]
                .map(|(height, covers)| (y == height).then_some([10, 20, 30, covers]));
            assert!(covers.contains(&Some(corner.colour)), "{corner:?}");
            assert_eq!(corner.two_sided, 0);
        }
        // Every triangle is wound the same way: its normal, the product of its first two
        // edges, points to the axis, which is where its one drawn side looks.
        for face in tube.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|corner| sub(face[corner].position, middle));
            let ([x, y, z], [u, v, w]) = (sub(b, a), sub(c, a));
            let normal = [y * w - z * v, x * v - y * u];
            assert!(normal[0] * a[0] + normal[1] * a[2] < 0.0);
        }
    }

    #[test]
    fn a_hoop_of_triangles() {
        let middle = [100.0, 200.0, 300.0];
        let ring = |step| on_ring(middle, 50.0, step);
        // A hoop that is 1 thick on one side of the ring and 3 on the other.
        let thick = |place: Vector| 2.0 + (place[0] - 100.0) / 50.0;
        let hoop = hoop(middle, 50.0, thick, COLOUR);
        assert_eq!(hoop.len() as u32, 6 * WALLS * SIDES);
        for corner in &hoop {
            // The place of the ring that the corner is around is the nearest one: the
            // corner is as far from it as the hoop is thick there.
            let places = (0..WALLS).map(ring);
            let place = places.min_by(|a, b| away(corner, *a).total_cmp(&away(corner, *b)));
            let reach = thick(place.unwrap());
            assert!((away(corner, place.unwrap()) - reach).abs() < 1e-3);
            // Away from the middle of the ring or toward it, at the height of the ring, or
            // straight above its line or below it.
            let [x, y, z] = sub(corner.position, middle);
            let (across, upward) = ((x.hypot(z) - 50.0).abs(), y.abs());
            let beside = (across - reach).abs() < 1e-3 && upward < 1e-3;
            let above = across < 1e-3 && (upward - reach).abs() < 1e-3;
            assert!(beside || above, "{corner:?}");
            assert!(corner.colour == COLOUR && corner.two_sided == 1);
        }
    }

    #[test]
    fn the_view_of_a_camera_as_a_body() {
        // A camera that looks along +Z, with a view of 45 degrees to each side, up and down.
        let camera = Camera {
            position: [3200, -1600, 640],
            across: 4096,
            upward: 4096,
            ..Camera::default()
        };
        let from = [100.0, -50.0, 20.0];
        let body = sight(&camera, &[5120.0, 7200.0], COLOUR);
        // Four sides of eight faces, and two ends of eight by eight.
        let (sides, ends) = body.split_at(4 * 6 * ACROSS as usize);
        assert_eq!(ends.len() as u32, 2 * 6 * ACROSS * ACROSS);
        // A side lies between the camera and the farthest end, in the plane of two edges.
        for (side, plane) in sides.chunks(6 * ACROSS as usize).zip([1, 1, 0, 0]) {
            for corner in side {
                let far = away(corner, from);
                assert!(far == 0.0 || (far - 7200.0).abs() < 0.01, "{far}");
                let off = sub(corner.position, from);
                assert!((off[plane].abs() - off[2]).abs() < 0.01, "{off:?}");
            }
        }
        // An end is on the sphere of its distance, inside the view, from edge to edge.
        for (end, far) in ends
            .chunks(6 * (ACROSS * ACROSS) as usize)
            .zip([5120.0, 7200.0])
        {
            for corner in end {
                let [x, y, z] = sub(corner.position, from);
                assert!((away(corner, from) - far).abs() < 0.01);
                assert!(x.abs() <= z + 0.01 && y.abs() <= z + 0.01);
            }
            let reach = |axis: usize| {
                let parts = end.iter().map(|corner| corner.position[axis] - from[axis]);
                parts.fold(0.0, f32::max)
            };
            // Farthest to the side in the middle of an edge, half a right angle from ahead.
            let side = far / 2.0_f32.sqrt();
            assert!((reach(0) - side).abs() < 0.01 && (reach(1) - side).abs() < 0.01);
            assert!((reach(2) - far).abs() < 0.01);
        }
        assert!(
            body.iter()
                .all(|corner| corner.colour == COLOUR && corner.two_sided == 1)
        );
        // Nothing without a distance, and nothing for a camera without a lens.
        assert!(sight(&camera, &[], COLOUR).is_empty());
        let blind = Camera {
            across: 0,
            ..camera
        };
        assert!(sight(&blind, &[5120.0], COLOUR).is_empty());
    }
}
