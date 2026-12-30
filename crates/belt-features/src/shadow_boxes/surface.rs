//! The faces of some meshes with trees of boxes over them, and the wall corners that they
//! leave: those that no floor hides and, where asked, that Buzz can use.

use std::collections::TryReserveError;
use std::ops::Range;
use std::{iter, mem};

use super::{Point, Vector, cross, dot, moves, sub, sum, vector};

/// How many faces a leaf of a tree holds at most.
const LEAF: usize = 8;

/// A face is a floor where the Y of its normal is below this, as for the game: it looks up,
/// less than 60 degrees from level. A normal has the length 16,384, and Y points down.
pub(crate) const WALKABLE: i32 = -8192;

/// The room that Buzz's sphere needs at the start of a move: its radius is 4,000, and the
/// moves that are tried are few, so a start that lacks 100 units counts.
const ROOM: f64 = 3900.0;

/// How far a wall segment goes on above the highest face and below the lowest: farther
/// than a start is from its corner, with the room of the sphere.
const SPARE: f64 = 20_000.0;

/// Straight down, and the four level ways along the axes.
const DOWN: Vector = [0.0, 1.0, 0.0];
const BESIDE: [Vector; 4] = [
    [1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, -1.0],
];

/// A triangle of a surface.
struct Face {
    corners: [Vector; 3],
    /// Across the corners, of any length.
    normal: Vector,
}

impl Face {
    /// Whether a place is no farther from the triangle than the clearance.
    fn near(&self, place: Vector, clearance: f64) -> bool {
        let [a, b, c] = self.corners;
        let height = dot(sub(place, a), self.normal);
        if height * height > clearance * clearance * dot(self.normal, self.normal) {
            return false;
        }
        // A place that is not over the triangle is nearest to it on one of its edges.
        let mut over = true;
        for (start, end) in [(a, b), (b, c), (c, a)] {
            let (edge, from) = (sub(end, start), sub(place, start));
            if dot(cross(edge, from), self.normal) >= 0.0 {
                continue;
            }
            over = false;
            let along = (dot(from, edge) / dot(edge, edge)).clamp(0.0, 1.0);
            let gap = sub(from, edge.map(|part| along * part));
            if dot(gap, gap) <= clearance * clearance {
                return true;
            }
        }
        over
    }
}

/// A box of a tree.
struct Node {
    low: Vector,
    high: Vector,
    /// The faces of a leaf. A branch has none of its own: the nodes of its two halves
    /// follow it.
    faces: Range<usize>,
    /// The node after the last one below this node: a walk that passes the box by goes on
    /// there. It is a later node, so that every walk ends.
    past: usize,
}

/// Some faces with a tree of boxes over them.
#[derive(Default)]
struct Tree {
    faces: Vec<Face>,
    nodes: Vec<Node>,
}

impl Tree {
    fn clear(&mut self) {
        self.faces.clear();
        self.nodes.clear();
    }

    /// Adds a triangle, unless it has no area: such a one has no distance to compare.
    fn push(&mut self, [a, b, c]: [Vector; 3]) -> Result<(), TryReserveError> {
        let normal = cross(sub(b, a), sub(c, a));
        if dot(normal, normal) != 0.0 {
            let corners = [a, b, c];
            self.faces.try_reserve(1)?;
            self.faces.push(Face { corners, normal });
        }
        Ok(())
    }

    /// Whether a place is no farther from a face than the clearance.
    #[inline]
    fn near(&self, place: Vector, clearance: f64) -> bool {
        let mut at = 0;
        while let Some(node) = self.nodes.get(at) {
            // Nothing in a box is near a place that is farther from the box along an axis.
            let beyond = |((part, low), high): ((&f64, &f64), &f64)| {
                *part < low - clearance || *part > high + clearance
            };
            if place.iter().zip(&node.low).zip(&node.high).any(beyond) {
                at = node.past;
                continue;
            }
            let faces = self.faces.get(node.faces.clone()).unwrap_or_default();
            if faces.iter().any(|face| face.near(place, clearance)) {
                return true;
            }
            at += 1;
        }
        false
    }

    /// How far the first face on the way from a place is, and whether it shows its front:
    /// its normal is on the side of the place. `first` is the answer of the trees before
    /// this one, and stays where this tree has no face before it. Nothing where no face is
    /// on the way, which is along an axis: `way` is the axis, forward or backward.
    fn first(
        &self,
        place: Vector,
        way: Vector,
        mut first: Option<(f64, bool)>,
    ) -> Option<(f64, bool)> {
        let mut at = 0;
        while let Some(node) = self.nodes.get(at) {
            // The way passes a box by that is beside it or behind the place.
            let apart = |(((part, way), low), high): (((&f64, &f64), &f64), &f64)| {
                (*way <= 0.0 && part < low) || (*way >= 0.0 && part > high)
            };
            let mut parts = place.iter().zip(&way).zip(&node.low).zip(&node.high);
            if parts.any(apart) {
                at = node.past;
                continue;
            }
            for face in self.faces.get(node.faces.clone()).unwrap_or_default() {
                let [a, b, c] = face.corners;
                // The way crosses a triangle that has it on one side of all three edges,
                // seen along the axis, and runs along a face that it does not cross.
                let side = |from, to| dot(cross(sub(to, from), sub(place, from)), way);
                let sides = [side(a, b), side(b, c), side(c, a)];
                let left = sides.iter().any(|side| *side < 0.0);
                let right = sides.iter().any(|side| *side > 0.0);
                let facing = dot(face.normal, way);
                if facing == 0.0 || (left && right) {
                    continue;
                }
                let (ahead, front) = (dot(sub(a, place), face.normal) / facing, facing < 0.0);
                // Of two faces at one place the front counts.
                let nearer = |(nearest, shown): (f64, bool)| {
                    ahead < nearest || (ahead == nearest && front && !shown)
                };
                if ahead >= 0.0 && first.is_none_or(nearer) {
                    first = Some((ahead, front));
                }
            }
            at += 1;
        }
        first
    }

    /// Makes the tree of the faces that were added.
    fn grow(&mut self) -> Result<(), TryReserveError> {
        branch(&mut self.nodes, &mut self.faces, 0)
    }
}

/// The faces of the fixed meshes as they lie in the level, or those of one platform as it
/// is turned, from its origin.
#[derive(Default)]
pub struct Surface {
    /// The faces that Buzz can stand on, which hide corners.
    floors: Tree,
    /// Whether the surface hides the corners that Buzz cannot use. While it does, it has
    /// every face, with its normal on the side that the face looks to, and each wall at
    /// each of its corners, with the moves that the game sweeps the corner on.
    hide: bool,
    faces: Tree,
    swept: Vec<(Point, u64)>,
    /// The corners of the walls. After `finish`, those that stay, each once and in order.
    pub corners: Vec<Point>,
    /// After `finish`, the corners that no floor hides and that are left out because Buzz
    /// cannot use them, each once and in order.
    pub hidden: Vec<Point>,
}

impl Surface {
    /// Empties the surface. `hide` says whether it hides the corners that Buzz cannot use.
    pub fn clear(&mut self, hide: bool) {
        self.floors.clear();
        self.hide = hide;
        self.faces.clear();
        self.swept.clear();
        self.corners.clear();
        self.hidden.clear();
    }

    /// Adds a triangle with its normal as the game holds it. A floor hides corners. Any
    /// other face that does not look straight up or down is a wall, whose corners can be
    /// marked.
    pub fn add(&mut self, corners: [Point; 3], normal: Point) -> Result<(), TryReserveError> {
        let walkable = normal.y < WALKABLE;
        let wall = !walkable && (normal.x != 0 || normal.z != 0);
        let (looks, [a, b, c]) = (vector(normal), corners.map(vector));
        let across = cross(sub(b, a), sub(c, a));
        // A triangle without an area has no corner to mark, and the game's sweeps pass a
        // face without a normal.
        if dot(across, across) == 0.0 || dot(looks, looks) == 0.0 {
            return Ok(());
        }
        if walkable {
            self.floors.push([a, b, c])?;
        }
        if self.hide {
            let turned = dot(across, looks) < 0.0;
            let corners = if turned { [a, c, b] } else { [a, b, c] };
            self.faces.push(corners)?;
        }
        if wall {
            self.corners.try_reserve(3)?;
            self.corners.extend(corners);
            if self.hide {
                let swept = moves::swept(looks);
                self.swept.try_reserve(3)?;
                self.swept.extend(corners.map(|corner| (corner, swept)));
            }
        }
        Ok(())
    }

    /// Adds wall segments among all faces: from each of these points to the next, seen
    /// from above. A segment stops Buzz at every height from the side that
    /// `(z1 - z2, x2 - x1)` points to: it is two upright triangles that look that way, from
    /// above the highest face to below the lowest.
    pub fn add_segments(
        &mut self,
        points: impl Iterator<Item = [f64; 2]> + Clone,
    ) -> Result<(), TryReserveError> {
        let heights = self.faces.faces.iter().flat_map(|face| face.corners);
        let (top, bottom) = heights.fold((0.0_f64, 0.0_f64), |(top, bottom), [_, height, _]| {
            (top.min(height - SPARE), bottom.max(height + SPARE))
        });
        for ([x1, z1], [x2, z2]) in points.clone().zip(points.skip(1)) {
            let (first, last) = ([x1, top, z1], [x2, bottom, z2]);
            self.faces.push([first, [x2, top, z2], [x1, bottom, z1]])?;
            self.faces.push([last, [x1, bottom, z1], [x2, top, z2]])?;
        }
        Ok(())
    }

    /// Makes the trees of the faces that were added, and leaves the corners that no floor
    /// hides at a clearance and, if the surface hides the others, that Buzz can use.
    /// `ground` says whether he needs a face of this surface under him for that.
    pub fn finish(&mut self, clearance: f64, ground: bool) -> Result<(), TryReserveError> {
        self.floors.grow()?;
        self.faces.grow()?;
        let mut corners = mem::take(&mut self.corners);
        corners.sort_unstable();
        corners.dedup();
        corners.retain(|corner| !self.near(vector(*corner), clearance));
        if self.hide {
            self.swept.sort_unstable();
            let mut hidden = mem::take(&mut self.hidden);
            hidden.try_reserve(corners.len())?;
            corners.retain(|corner| {
                let own = iter::once((&*self, [0.0; 3]));
                let possible = self.possible(*corner, [0.0; 3], ground, own);
                if !possible {
                    hidden.push(*corner);
                }
                possible
            });
            self.hidden = hidden;
        }
        self.corners = corners;
        Ok(())
    }

    /// Whether a place is no farther from a floor of this surface than the clearance.
    // A frame in which a platform moves asks this for every corner and every platform.
    #[inline]
    pub fn near(&self, place: Vector, clearance: f64) -> bool {
        self.floors.near(place, clearance)
    }

    /// The corners of a platform at rest that Buzz can use where it is, into `kept`: this
    /// surface is the platform's, which has the origin `at`, and the faces are those of the
    /// surfaces `among`, each with its origin. They are tested as the corners of the level.
    pub fn at_rest<'a>(
        &self,
        at: Vector,
        among: impl Iterator<Item = (&'a Surface, Vector)> + Clone,
        kept: &mut Vec<Point>,
    ) -> Result<(), TryReserveError> {
        kept.clear();
        kept.try_reserve(self.corners.len() + self.hidden.len())?;
        let corners = self.corners.iter().chain(&self.hidden).copied();
        kept.extend(corners.filter(|corner| self.possible(*corner, at, true, among.clone())));
        Ok(())
    }

    /// Whether Buzz can use a corner: a move on which the game sweeps it starts where he
    /// can be. There his sphere has room among the faces, the first face below shows its
    /// front, and so does the first face along each level axis, if there is one: the back
    /// of a face is seen from inside an object and from behind a wall. The faces are those
    /// of the surfaces `among`, each with its origin, and this surface has the origin `at`.
    fn possible<'a>(
        &self,
        corner: Point,
        at: Vector,
        ground: bool,
        among: impl Iterator<Item = (&'a Surface, Vector)> + Clone,
    ) -> bool {
        // The moves of every wall at the corner.
        let first = self.swept.partition_point(|(place, _)| *place < corner);
        let here = self.swept.iter().skip(first);
        let here = here.take_while(|(place, _)| *place == corner);
        let moves = here.fold(0, |all, (_, swept)| all | swept);
        moves::starts(moves).any(|start| {
            let start = sum(sum(at, vector(corner)), start);
            let trees = among.clone();
            let trees = trees.map(|(surface, origin)| (&surface.faces, sub(start, origin)));
            let first = |way: Vector| {
                let nearest = |first, (faces, start): (&Tree, _)| faces.first(start, way, first);
                trees.clone().fold(None, nearest).map(|(_, front)| front)
            };
            // A face at exactly the distance leaves room.
            let room = |(faces, start): (&Tree, _)| !faces.near(start, ROOM - 0.001);
            trees.clone().all(room)
                && first(DOWN).unwrap_or(!ground)
                && BESIDE.iter().all(|way| first(*way) != Some(false))
        })
    }
}

/// Adds the node of some faces to a tree, and below it the nodes of their halves. The
/// faces are at the place `first` of all faces.
fn branch(nodes: &mut Vec<Node>, faces: &mut [Face], first: usize) -> Result<(), TryReserveError> {
    if faces.is_empty() {
        return Ok(());
    }
    let each = |a: Vector, b: Vector, of: fn(f64, f64) -> f64| {
        [of(a[0], b[0]), of(a[1], b[1]), of(a[2], b[2])]
    };
    let corners = faces.iter().flat_map(|face| face.corners);
    let around = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let (low, high) = corners.fold(around, |(low, high), corner| {
        (each(low, corner, f64::min), each(high, corner, f64::max))
    });
    let (at, leaf) = (nodes.len(), faces.len() <= LEAF);
    let own = if leaf { faces.len() } else { 0 };
    nodes.try_reserve(1)?;
    // A walk goes on at the next node after a leaf, and after a branch until its halves
    // are there.
    nodes.push(Node {
        low,
        high,
        faces: first..first + own,
        past: at + 1,
    });
    if !leaf {
        // The halves on the two sides of the middle face along the longest side of the
        // box.
        let [x, y, z] = sub(high, low);
        let axis = if z > x.max(y) { 2 } else { usize::from(y > x) };
        let along = |face: &Face| -> f64 {
            let parts = face.corners.iter().filter_map(|corner| corner.get(axis));
            parts.sum()
        };
        let middle = faces.len() / 2;
        faces.select_nth_unstable_by(middle, |a, b| along(a).total_cmp(&along(b)));
        if let Some((near, far)) = faces.split_at_mut_checked(middle) {
            branch(nodes, near, first)?;
            branch(nodes, far, first + middle)?;
        }
        let past = nodes.len();
        if let Some(node) = nodes.get_mut(at) {
            node.past = past;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::point;
    use super::*;

    /// A level floor: a right triangle with legs of 10,000 units along +X and +Z.
    fn floor() -> Face {
        let corners = [[0.0; 3], [10_000.0, 0.0, 0.0], [0.0, 0.0, 10_000.0]];
        let normal = [0.0, -1.0e8, 0.0];
        Face { corners, normal }
    }

    #[test]
    fn a_place_is_near_a_floor_up_to_the_clearance() {
        let near = |place| floor().near(place, 4096.0);
        for (gap, expected) in [(4095.0, true), (4096.0, true), (4097.0, false)] {
            // Over the triangle, above and below it.
            assert_eq!(near([2000.0, -gap, 2000.0]), expected);
            assert_eq!(near([2000.0, gap, 2000.0]), expected);
            // Beside an edge, and beyond a corner along an edge.
            assert_eq!(near([2000.0, 0.0, -gap]), expected);
            assert_eq!(near([-gap, 0.0, 2000.0]), expected);
            assert_eq!(near([10_000.0 + gap, 0.0, 0.0]), expected);
            assert_eq!(near([0.0, 0.0, 10_000.0 + gap]), expected);
        }
        // 2,896 units along each of two axes are 4,095.6 units: out from the long edge,
        // and beside an edge and above it.
        assert!(near([7896.0, 0.0, 7896.0]));
        assert!(!near([7897.0, 0.0, 7897.0]));
        assert!(near([2000.0, -2896.0, -2896.0]));
        assert!(!near([2000.0, -2897.0, -2897.0]));
        // At another clearance, also at none.
        assert!(floor().near([2000.0, -15_000.0, 2000.0], 15_000.0));
        assert!(!floor().near([2000.0, -15_001.0, 2000.0], 15_000.0));
        assert!(floor().near([2000.0, 0.0, 2000.0], 0.0));
        assert!(floor().near([10_000.0, 0.0, 0.0], 0.0));
        assert!(!floor().near([2000.0, -1.0, 2000.0], 0.0));
        assert!(!floor().near([2000.0, 0.0, -1.0], 0.0));
    }

    #[test]
    fn the_tree_finds_what_a_look_at_every_floor_finds() {
        // 400 level floors in a square of 20 by 20, 1,000 units apart, at four heights.
        let mut surface = Surface::default();
        for index in 0..400 {
            let (x, y, z) = (1000 * (index % 20), 300 * (index % 4), 1000 * (index / 20));
            let corners = [[x, y, z], [x + 600, y, z], [x, y, z + 600]];
            surface
                .add(corners.map(point), point([0, -16384, 0]))
                .unwrap();
        }
        surface.finish(4096.0, true).unwrap();
        let floors = &surface.floors;
        assert!(floors.nodes.len() > 400 / LEAF);
        let leaves = floors.nodes.iter().map(|node| node.faces.len());
        assert_eq!(leaves.sum::<usize>(), 400);

        // Places on a grid, on the floors and up to 6,000 units from them.
        let places = (0..3000).map(|index| {
            let (x, z) = (index * 37 % 320 - 60, index * 53 % 320 - 60);
            [100 * x, 300 * (index % 40 - 20), 100 * z].map(f64::from)
        });
        for (clearance, near) in [(0.0, 47), (150.0, 75), (4096.0, 1396)] {
            let mut found = 0;
            for place in places.clone() {
                let every = floors
                    .faces
                    .iter()
                    .any(|floor| floor.near(place, clearance));
                assert_eq!(surface.near(place, clearance), every, "{place:?}");
                found += usize::from(every);
            }
            assert_eq!(found, near, "{clearance}");
        }
    }

    #[test]
    fn the_first_face_on_a_way_shows_its_front_or_its_back() {
        // 20 level squares in a row along X that look up, 1,000 units apart.
        let mut tree = Tree::default();
        let square = |x: f64, y: f64| [[x, y, 0.0], [x + 600.0, y, 0.0], [x, y, 600.0]];
        let other = |[a, b, c]: [Vector; 3]| [[a[0] + 600.0, a[1], 600.0], c, b];
        for index in 0..20 {
            let half = square(1000.0 * f64::from(index), 0.0);
            tree.push(half).unwrap();
            tree.push(other(half)).unwrap();
        }
        // A face 500 units over the eleventh square that looks down, and one in the place
        // of the first half of the sixth.
        let [a, b, c] = square(10_000.0, -500.0);
        tree.push([a, c, b]).unwrap();
        let [a, b, c] = square(5000.0, 0.0);
        tree.push([a, c, b]).unwrap();
        tree.grow().unwrap();
        assert!(tree.nodes.len() > 3);

        let (down, up, along) = ([0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
        let first = |place, way| tree.first(place, way, None).map(|(_, front)| front);
        // From over a square and from under it, also over the edge that its halves share
        // and over a corner.
        for place in [[2200.0, 200.0], [2300.0, 300.0], [2600.0, 600.0]] {
            let [x, z] = place;
            assert_eq!(first([x, -900.0, z], down), Some(true), "{place:?}");
            assert_eq!(first([x, 900.0, z], up), Some(false), "{place:?}");
            // A face behind the place is not on the way.
            assert_eq!(first([x, 900.0, z], down), None, "{place:?}");
        }
        // Beside the squares, and along them.
        assert_eq!(first([2700.0, -900.0, 200.0], down), None);
        assert_eq!(first([-900.0, 0.0, 200.0], along), None);
        // The nearer of two faces, and the front of two at one place.
        assert_eq!(first([10_200.0, -900.0, 200.0], down), Some(false));
        assert_eq!(first([10_200.0, -200.0, 200.0], down), Some(true));
        assert_eq!(first([5200.0, -900.0, 200.0], down), Some(true));
        assert_eq!(first([5200.0, 900.0, 200.0], up), Some(true));
        // So with the face of another tree: the square is 900 units below the place.
        let after = |other| tree.first([2200.0, -900.0, 200.0], down, Some(other));
        assert_eq!(after((899.0, false)), Some((899.0, false)));
        assert_eq!(after((900.0, false)), Some((900.0, true)));
        assert_eq!(after((901.0, false)), Some((900.0, true)));
    }

    #[test]
    fn faces_that_are_walls_and_floors() {
        let mut surface = Surface::default();
        let corners = [[0, 0, 0], [100, 0, 0], [0, 0, 100]].map(point);
        let mut add = |corners, normal| {
            surface.add(corners, point(normal)).unwrap();
            (surface.floors.faces.len(), surface.corners.len())
        };
        // A floor, and the same face too steep for one: a wall.
        assert_eq!(add(corners, [0, -8193, 0]), (1, 0));
        assert_eq!(add(corners, [14188, -8192, 0]), (1, 3));
        // A ceiling, a face without a normal and a face without an area are neither.
        assert_eq!(add(corners, [0, 16384, 0]), (1, 3));
        assert_eq!(add(corners, [0, 0, 0]), (1, 3));
        assert_eq!(
            add([corners[0], corners[1], corners[1]], [16384, 0, 0]),
            (1, 3)
        );
        // A slope that looks down is a wall.
        assert_eq!(add(corners, [0, 11585, 11585]), (1, 6));

        // The corners of the walls lie on the floor, which hides them at every clearance.
        surface.finish(0.0, true).unwrap();
        assert!(surface.corners.is_empty());
    }
}
