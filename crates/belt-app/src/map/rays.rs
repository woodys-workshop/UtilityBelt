//! The rays of the map through a scene: how far the picture shows something on a ray. A ray
//! goes through an index of the scene, which is a tree of boxes over the triangles that no
//! link moves, and a ball around each linked instance.

use std::ops::Range;
use std::sync::Arc;

use super::{Vector, add, dot, scale, sub};
use crate::scene::{Matrix, Scene, place};

/// How many triangles a leaf of the tree of an `Index` holds at most.
const LEAF: usize = 8;

fn cross(a: Vector, b: Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// How many times its length a ray from `eye` goes until it meets a triangle, if it does,
/// and whether it meets the front, which the picture draws of every face: the test of
/// Möller and Trumbore.
pub fn hit([first, second, third]: [Vector; 3], eye: Vector, ray: Vector) -> Option<(f32, bool)> {
    let (to_second, to_third) = (sub(second, first), sub(third, first));
    let (across, from) = (cross(ray, to_third), sub(eye, first));
    let (along, facing) = (cross(from, to_second), dot(to_second, across));
    // A ray along the triangle divides by zero here, and no comparison below holds then.
    let [u, v, steps] =
        [dot(from, across), dot(ray, along), dot(to_third, along)].map(|part| part / facing);
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && steps > 0.0).then_some((steps, facing > 0.0))
}

/// What the rays of the map go through a scene with: a tree of boxes over the triangles
/// that no link moves, and a ball around each linked instance.
pub struct Index {
    pub scene: Arc<Scene>,
    nodes: Vec<Node>,
    /// The triangles of the leaves, each by its place among the triangles of the scene.
    order: Vec<u32>,
    /// The ball around each linked instance as its shape has it: its middle and its radius.
    balls: Vec<(Vector, f32)>,
}

/// A box of the tree.
struct Node {
    low: Vector,
    high: Vector,
    /// The triangles of a leaf, as places in `Index::order`.
    triangles: Range<usize>,
    /// For a branch, which has no triangles of its own: its second half. Its first half
    /// is the node that follows it. 0 for a leaf.
    second: usize,
}

impl Index {
    pub fn new(scene: Arc<Scene>) -> Self {
        let corner = |index: &u32| scene.vertices[*index as usize].position;
        let (fixed, _) = scene.indices[..scene.fixed as usize].as_chunks::<3>();
        let boxes = fixed
            .iter()
            .map(|triangle| around(triangle.iter().map(corner)));
        let boxes = Vec::from_iter(boxes);
        let (mut nodes, mut order) = (Vec::new(), Vec::from_iter(0..fixed.len() as u32));
        branch(&mut nodes, &mut order, &boxes, 0);
        let balls = scene.linked.iter().map(|linked| {
            let corners = &scene.indices[linked.start as usize..linked.end as usize];
            let corners = corners.iter().map(corner);
            let [low, high] = around(corners.clone());
            let middle = scale(add(low, high), 0.5);
            let away = |corner| dot(sub(corner, middle), sub(corner, middle));
            (middle, corners.map(away).fold(0.0, f32::max).sqrt())
        });
        let balls = balls.collect();
        Self {
            scene,
            nodes,
            order,
            balls,
        }
    }

    /// The middle of the level: of the box around the triangles that no link moves.
    pub fn middle(&self) -> Vector {
        let level = &self.nodes[0];
        scale(add(level.low, level.high), 0.5)
    }

    /// How far the picture shows something on a ray, in lengths of the ray from `eye` on:
    /// the nearest triangle that it draws there, if that is nearer than `limit`. It draws
    /// nothing above the cut, of a face with one side only the front, and no instance that
    /// the game hides.
    pub fn shown(
        &self,
        matrices: &[Option<Matrix>],
        eye: Vector,
        ray: Vector,
        cut: f32,
        limit: f32,
    ) -> Option<f32> {
        let scene = &self.scene;
        // A triangle of the scene, placed by the matrix of its instance if a link moves it.
        let look = |triangle: usize, matrix: Option<&Matrix>| {
            let corners = [0, 1, 2].map(|corner| scene.indices[3 * triangle + corner]);
            let corners = corners.map(|index| scene.vertices[index as usize]);
            let places = corners.map(|corner| match matrix {
                Some(matrix) => place(matrix, corner.position),
                None => corner.position,
            });
            let (steps, front) = hit(places, eye, ray)?;
            let drawn = (front || corners[0].two_sided != 0) && eye[1] + steps * ray[1] >= cut;
            drawn.then_some(steps)
        };
        let mut nearest = limit;
        // The boxes of the tree that the ray meets before what is found.
        let mut nodes = vec![0];
        while let Some(at) = nodes.pop() {
            let node = &self.nodes[at];
            if !meets(node, eye, ray, nearest) {
                continue;
            }
            if node.second != 0 {
                nodes.extend([node.second, at + 1]);
            }
            for &triangle in &self.order[node.triangles.clone()] {
                let steps = look(triangle as usize, None);
                nearest = steps.map_or(nearest, |steps| nearest.min(steps));
            }
        }
        // The linked instances whose ball the ray meets before what is found.
        let linked = scene.linked.iter().zip(&self.balls).zip(matrices);
        for ((linked, (middle, radius)), matrix) in linked {
            let Some(matrix) = matrix else {
                continue;
            };
            // A matrix can make its instance larger: by the longest of its first three rows.
            let [x, y, z, _] = matrix.map(|[x, y, z, _]| dot([x, y, z], [x, y, z]));
            let reach = radius * radius * x.max(y).max(z);
            // How far along the ray the middle of the ball is, and how far beside it.
            let (from, length) = (sub(place(matrix, *middle), eye), dot(ray, ray));
            let along = dot(from, ray) / length;
            let beside = sub(from, scale(ray, along));
            if dot(beside, beside) <= reach && along - (reach / length).sqrt() < nearest {
                for triangle in linked.start as usize / 3..linked.end as usize / 3 {
                    let steps = look(triangle, Some(matrix));
                    nearest = steps.map_or(nearest, |steps| nearest.min(steps));
                }
            }
        }
        (nearest < limit).then_some(nearest)
    }
}

/// The box around some places: its lowest and its highest corner.
fn around(places: impl Iterator<Item = Vector>) -> [Vector; 2] {
    places.fold([[f32::MAX; 3], [f32::MIN; 3]], |[low, high], place| {
        let low = [0, 1, 2].map(|axis| low[axis].min(place[axis]));
        [low, [0, 1, 2].map(|axis| high[axis].max(place[axis]))]
    })
}

/// Adds the node of some triangles to a tree, and below it the nodes of their halves. The
/// triangles are those of `order`, which starts at the place `first` of the whole order,
/// and `boxes` has the box of every triangle.
fn branch(nodes: &mut Vec<Node>, order: &mut [u32], boxes: &[[Vector; 2]], first: usize) {
    let [low, high] = around(order.iter().flat_map(|&triangle| boxes[triangle as usize]));
    let (at, leaf) = (nodes.len(), order.len() <= LEAF);
    nodes.push(Node {
        low,
        high,
        triangles: first..first + if leaf { order.len() } else { 0 },
        second: 0,
    });
    if leaf {
        return;
    }
    // The halves on the two sides of the middle triangle along the longest side of the box.
    let sides = sub(high, low);
    let longer = |longest, axis| {
        if sides[axis] > sides[longest] {
            axis
        } else {
            longest
        }
    };
    let axis = (1..3).fold(0, longer);
    let along = |triangle: &u32| {
        let [low, high] = boxes[*triangle as usize];
        low[axis] + high[axis]
    };
    let middle = order.len() / 2;
    order.select_nth_unstable_by(middle, |a, b| along(a).total_cmp(&along(b)));
    let (near, far) = order.split_at_mut(middle);
    branch(nodes, near, boxes, first);
    nodes[at].second = nodes.len();
    branch(nodes, far, boxes, first + middle);
}

/// Whether a ray from `eye` meets the box of a node before it has gone `limit` times its
/// length.
fn meets(node: &Node, eye: Vector, ray: Vector, limit: f32) -> bool {
    let (mut enter, mut leave) = (0.0_f32, limit);
    for axis in 0..3 {
        // A ray along a side of the box divides by zero here, and the comparisons hold.
        let low = (node.low[axis] - eye[axis]) / ray[axis];
        let high = (node.high[axis] - eye[axis]) / ray[axis];
        enter = enter.max(low.min(high));
        leave = leave.min(low.max(high));
    }
    enter <= leave
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::scene::{IDENTITY, Vertex};

    /// The index of a scene of triangles: those that no link moves, and those of one
    /// linked instance. A triangle is its corners and whether it has two sides.
    pub fn index(fixed: &[([Vector; 3], u32)], linked: &[([Vector; 3], u32)]) -> Index {
        let corners = fixed.iter().chain(linked).flat_map(|(corners, two_sided)| {
            corners.map(|position| Vertex {
                position,
                uv: [0.0; 2],
                colour: [0; 4],
                texture: 0,
                two_sided: *two_sided,
            })
        });
        let (fixed, all) = (
            3 * fixed.len() as u32,
            3 * (fixed.len() + linked.len()) as u32,
        );
        let mut scene = Scene {
            vertices: corners.collect(),
            indices: (0..all).collect(),
            fixed,
            ..Scene::default()
        };
        scene.linked.push(fixed..all);
        Index::new(Arc::new(scene))
    }

    /// The matrix that moves an instance by some world units.
    pub fn moved(by: Vector) -> Matrix {
        let mut matrix = IDENTITY;
        matrix[3][..3].copy_from_slice(&by);
        matrix
    }

    #[test]
    fn the_place_that_the_picture_shows() {
        // A level triangle that looks up, or down with its corners the other way around.
        let triangle = |y: f32, up: bool, two_sided: u32| {
            let mut corners = [[0.0, y, 0.0], [100.0, y, 0.0], [0.0, y, 100.0]];
            if !up {
                corners.swap(1, 2);
            }
            (corners, two_sided)
        };
        // From the top: one that looks up, one that looks down, one that looks down and
        // has two sides. Between the last two, a matrix puts the one of a linked instance.
        let fixed = [
            triangle(100.0, true, 0),
            triangle(200.0, false, 0),
            triangle(300.0, false, 1),
        ];
        let index = index(&fixed, &[triangle(0.0, true, 0)]);
        let lowered = moved([0.0, 250.0, 0.0]);
        // From 1,000 above the first, straight down: the Y of what is found.
        let within = |x: f32, matrix, cut, limit| {
            let steps = index.shown(&[matrix], [x, -900.0, 20.0], [0.0, 1.0, 0.0], cut, limit);
            steps.map(|steps| steps - 900.0)
        };
        let from = |x, matrix, cut| within(x, matrix, cut, f32::INFINITY);
        assert_eq!(from(20.0, Some(lowered), f32::MIN), Some(100.0));
        // Below the cut: not the far side of the second, but the linked one, and the
        // far side of the third while the game hides the linked one.
        assert_eq!(from(20.0, Some(lowered), 150.0), Some(250.0));
        assert_eq!(from(20.0, None, 150.0), Some(300.0));
        // Nothing below all of them, and nothing beside them.
        assert_eq!(from(20.0, Some(lowered), 350.0), None);
        assert_eq!(from(120.0, Some(lowered), f32::MIN), None);
        // Only what is nearer than the limit.
        assert_eq!(within(20.0, None, f32::MIN, 1000.5), Some(100.0));
        assert_eq!(within(20.0, None, f32::MIN, 1000.0), None);
    }

    #[test]
    fn the_middle_of_a_level() {
        // Two triangles that no link moves, and a linked one far away from them.
        let low = ([[-200.0, -300.0, 0.0], [0.0; 3], [0.0, 0.0, 80.0]], 0);
        let high = ([[0.0; 3], [400.0, 100.0, 0.0], [0.0, 0.0, 600.0]], 0);
        let linked = ([[9000.0; 3], [9100.0; 3], [9200.0; 3]], 0);
        let index = index(&[low, high], &[linked]);
        assert_eq!(index.middle(), [100.0, -100.0, 300.0]);
    }

    #[test]
    fn the_tree_finds_what_a_look_at_every_triangle_finds() {
        // Numbers from 0 to 1 that are the same in every run.
        let mut state = 1_u32;
        let mut number = move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1 << 24) as f32
        };
        // Small triangles all over a cube, some of them with two sides.
        let mut triangles = Vec::new();
        for count in 0..700 {
            let first = [0, 1, 2].map(|_| 1000.0 * number());
            let corners = [0, 1, 2].map(|_| [0, 1, 2].map(|axis| first[axis] + 200.0 * number()));
            triangles.push((corners, count % 3 / 2));
        }
        let index = index(&triangles, &[]);
        assert!(index.nodes.len() > 100);
        assert!(index.nodes.iter().all(|node| node.triangles.len() <= LEAF));
        let mut order = index.order.clone();
        order.sort();
        assert_eq!(order, Vec::from_iter(0..700));
        // Rays from outside the cube through it.
        let mut found = 0;
        for _ in 0..300 {
            let eye = [0, 1, 2].map(|_| 3000.0 * number() - 1000.0);
            let ray = sub([0, 1, 2].map(|_| 1000.0 * number()), eye);
            let nearest = triangles.iter().filter_map(|(corners, two_sided)| {
                let (steps, front) = hit(*corners, eye, ray)?;
                (front || *two_sided != 0).then_some(steps)
            });
            let nearest = nearest.min_by(f32::total_cmp);
            assert_eq!(index.shown(&[], eye, ray, f32::MIN, f32::INFINITY), nearest);
            found += usize::from(nearest.is_some());
        }
        assert!(found > 100, "{found}");
    }
}
