//! The arrows of a frame: one at each corner of the geometry that is in view, as many as
//! the game's pool of sprites has room for, and a larger one at the corner of a hit for 45
//! ticks.

use std::collections::TryReserveError;
use std::mem;

use super::{Geometry, Hit, Point, dot, sub, vector};

/// How many ticks of the game the arrow of a hit stays.
const FLASH: i32 = 45;

/// What the choice of a frame's arrows takes beside the geometry.
#[derive(Clone, Copy, Debug, Default)]
pub struct Frame {
    /// The last hit that the observer of the hits saw.
    pub hit: Hit,
    /// The free records of the game's pool of 3D sprites, `Renderer::g_spriteBufferCount`.
    /// A segment takes one.
    pub free: i32,
    /// Whether the game is in its own pause: `Toy2::g_isPaused` is not 0.
    pub paused: bool,
    /// The ticks of the frame, `Renderer::g_frameDelta`.
    pub delta: i32,
    /// Where Buzz is, `Toy2::g_buzzActor.transform.pos`.
    pub buzz: Point,
}

/// An arrow that points down at a corner: cyan, or lime and twice the size for a hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arrow {
    pub corner: Point,
    pub hit: bool,
}

impl Arrow {
    fn size(&self) -> i32 {
        if self.hit { 2 } else { 1 }
    }

    /// The four segments of the arrow, each as the way from the corner to its other end.
    /// The game's function that queues a segment takes the corner, such a way and the
    /// color.
    pub fn strokes(&self) -> [Point; 4] {
        let (out, y) = (3072 * self.size(), -5120 * self.size());
        [(out, 0), (-out, 0), (0, out), (0, -out)].map(|(x, z)| Point { x, y, z })
    }

    /// Red, green and blue, as the game's function takes them.
    pub fn color(&self) -> [u8; 3] {
        [0, 255, if self.hit { 0 } else { 255 }]
    }

    /// The ball around the arrow, for the game's test against the view: its middle and its
    /// radius in scene units.
    fn ball(&self) -> ([f32; 3], f32) {
        let Point { x, y, z } = self.corner;
        let middle = [x, y.wrapping_sub(2560 * self.size()), z];
        let middle = middle.map(|part| part as f32 / 32.0);
        (middle, 125.0 * self.size() as f32)
    }
}

/// The choice of the arrows from frame to frame.
#[derive(Default)]
pub struct Arrows {
    arrows: Vec<Arrow>,
    /// The geometry's generation and the serial of the last hit in the frame before. There
    /// is no generation before the first frame and after `forget`.
    generation: Option<u32>,
    seen: u32,
    /// The hit whose arrow shows, and the ticks that it still does.
    hit: Hit,
    ticks: i32,
    /// Whether a hit has got its arrow since `new_hit` was asked.
    new_hit: bool,
}

impl Arrows {
    /// The arrows of a frame: that of a hit first, then those of the corners in view, the
    /// nearest to Buzz where the pool has no room for all of them.
    ///
    /// `in_view` is the game's function `Nu3D::Frustum::TestSphereAllPlanesAlt`, which
    /// takes the middle and the radius of a ball.
    pub fn choose(
        &mut self,
        geometry: &Geometry,
        frame: &Frame,
        mut in_view: impl FnMut([f32; 3], f32) -> i32,
    ) -> Result<&[Arrow], TryReserveError> {
        let (hit, mut free) = (frame.hit, frame.free);
        // The game's result has a bit for each side of the view that the ball is outside of.
        let mut shows = |arrow: &Arrow| {
            let (middle, radius) = arrow.ball();
            in_view(middle, radius) & 0x5555_5555 == 0
        };
        // Where the corner of a hit is in this frame, while it is one of the corners, or
        // one that is left out because Buzz cannot use it.
        let marked = |hit: &Hit| {
            let corner = geometry.position(hit.mesh, hit.local)?;
            let found = geometry.corners().binary_search(&corner).is_ok();
            (found || geometry.left_out(corner)).then_some(corner)
        };
        self.arrows.clear();
        // Another level, or other meshes: a hit from before is of no corner that is there.
        let before = self.generation.replace(geometry.generation());
        if before.is_some_and(|before| before != geometry.generation()) {
            (self.seen, self.ticks) = (hit.serial, 0);
        }
        let mut flash = None;
        if hit.serial != self.seen {
            self.seen = hit.serial;
            flash = marked(&hit);
            if flash.is_some() {
                (self.hit, self.ticks, self.new_hit) = (hit, FLASH, true);
            }
        }
        if self.ticks > 0 {
            flash = flash.or_else(|| marked(&self.hit));
            match flash {
                None => self.ticks = 0,
                // The ticks stand still in the game's own pause.
                Some(_) if !frame.paused => self.ticks = self.ticks.wrapping_sub(frame.delta),
                Some(_) => {}
            }
            let arrow = flash.map(|corner| Arrow { corner, hit: true });
            if let Some(arrow) = arrow.filter(|arrow| free >= 4 && shows(arrow)) {
                self.arrows.try_reserve(1)?;
                self.arrows.push(arrow);
                free -= 4;
            }
        }
        if free < 4 {
            return Ok(&self.arrows);
        }

        let first = self.arrows.len();
        self.arrows.try_reserve(geometry.corners().len())?;
        let corners = geometry.corners().iter().copied();
        let corners = corners.filter(|corner| flash != Some(*corner));
        let arrows = corners.map(|corner| Arrow { corner, hit: false });
        self.arrows.extend(arrows.filter(|arrow| shows(arrow)));
        // An arrow is four segments.
        let room = usize::try_from(free / 4).unwrap_or(0);
        if let Some(arrows) = self.arrows.get_mut(first..)
            && arrows.len() > room
        {
            let far = |arrow: &Arrow| {
                let gap = sub(vector(frame.buzz), vector(arrow.corner));
                dot(gap, gap)
            };
            arrows.select_nth_unstable_by(room, |a, b| far(a).total_cmp(&far(b)));
            self.arrows.truncate(first + room);
        }
        Ok(&self.arrows)
    }

    /// Takes `hit`, the last one, as seen, ends the arrow that shows, and makes a hit
    /// that is new none: a restored save state has not had them. The next frame is a
    /// first one: a hit that comes with it has its arrow, also where the restored level
    /// has other meshes.
    pub fn forget(&mut self, hit: Hit) {
        (self.generation, self.seen, self.ticks) = (None, hit.serial, 0);
        self.new_hit = false;
    }

    /// Whether a hit has got its arrow since the call before: once for each such hit. A
    /// hit at a corner that the clearance hides gets none, and neither does a hit from
    /// before `forget`.
    pub fn new_hit(&mut self) -> bool {
        mem::take(&mut self.new_hit)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Game, SIDE, UP, point, quad, tree, triangle};
    use super::*;

    /// A level of two walls 6,400 units over a floor, whose six corners have the X of 320,
    /// 640, 960, 1,280, 1,600 and 1,920 units, with the address of its tree and its geometry.
    fn walls() -> (Game, u32, Geometry) {
        let walls = tree(&[
            triangle([[10, 0, 0], [20, 0, 5], [30, -5, 0]], SIDE),
            triangle([[40, 0, 0], [50, 0, 5], [60, -5, 0]], SIDE),
            quad([0, 200, -10], [100, 200, 10], [UP; 2]),
        ]);
        let (mut game, trees) = Game::new(&[walls]);
        game.mesh(0, 7, trees[0], [0; 3], 0);
        let mut geometry = Geometry::default();
        game.refresh(&mut geometry, 4096);
        (game, trees[0], geometry)
    }

    /// A frame of one tick with a hit of this serial at the corner with the X of 640, and
    /// with this many free records in the pool. Buzz is at the origin of the level.
    fn frame(serial: u32, free: i32) -> Frame {
        let mut frame = Frame::default();
        (frame.hit.serial, frame.hit.local) = (serial, point([640, 0, 160]));
        (frame.free, frame.delta) = (free, 1);
        frame
    }

    /// The X of the corner of a hit's arrow, which comes first, and of the other arrows.
    fn drawn(arrows: &[Arrow]) -> (Option<i32>, Vec<i32>) {
        let first = arrows.first().filter(|arrow| arrow.hit);
        let rest = &arrows[first.iter().len()..];
        assert!(rest.iter().all(|arrow| !arrow.hit));
        let mut rest = Vec::from_iter(rest.iter().map(|arrow| arrow.corner.x));
        rest.sort();
        (first.map(|arrow| arrow.corner.x), rest)
    }

    #[test]
    fn an_arrow_is_four_segments_from_its_corner() {
        let corner = point([100, 200, 300]);
        let strokes = |out: i32, y| [[out, y, 0], [-out, y, 0], [0, y, out], [0, y, -out]];
        let (cyan, lime) = (Arrow { corner, hit: false }, Arrow { corner, hit: true });
        assert_eq!(cyan.strokes(), strokes(3072, -5120).map(point));
        assert_eq!(lime.strokes(), strokes(6144, -10240).map(point));
        assert_eq!((cyan.color(), lime.color()), ([0, 255, 255], [0, 255, 0]));
        // The ball reaches from the corner to the ends of the strokes, in scene units.
        assert_eq!(cyan.ball(), ([3.125, -73.75, 9.375], 125.0));
        assert_eq!(lime.ball(), ([3.125, -153.75, 9.375], 250.0));
    }

    #[test]
    fn the_pool_and_the_view_bound_the_arrows() {
        let (_, _, geometry) = walls();
        let mut arrows = Arrows::default();
        let choose = |arrows: &mut Arrows, frame: Frame| {
            drawn(arrows.choose(&geometry, &frame, |_, _| 0).unwrap())
        };
        let all = [320, 640, 960, 1280, 1600, 1920];
        // An arrow takes four records of the pool. The nearest to Buzz come first.
        for (free, room) in [(-1, 0), (3, 0), (4, 1), (7, 1), (8, 2), (23, 5), (2000, 6)] {
            let chosen = choose(&mut arrows, frame(0, free));
            assert_eq!(chosen, (None, all[..room].to_vec()), "{free}");
        }
        let mut far = frame(0, 8);
        far.buzz.x = 2000;
        assert_eq!(choose(&mut arrows, far), (None, vec![1600, 1920]));

        // The arrow of a hit comes first, and no other one is at its corner.
        let rest = vec![320, 960, 1280, 1600, 1920];
        assert_eq!(choose(&mut arrows, frame(1, 2000)), (Some(640), rest));
        assert_eq!(choose(&mut arrows, frame(1, 8)), (Some(640), vec![320]));
        assert_eq!(choose(&mut arrows, frame(1, 7)), (Some(640), vec![]));
        assert_eq!(choose(&mut arrows, frame(1, 4)), (Some(640), vec![]));
        assert_eq!(choose(&mut arrows, frame(1, 3)), (None, vec![]));

        // The game's test has a bit for each side of the view that a ball is outside of,
        // and another for each side that it meets. The arrow of a hit that is not in view
        // takes no room, and its corner gets no other arrow.
        let view = |middle: [f32; 3], radius| match (middle[0], radius) {
            (10.0, 125.0) => 0x10,
            (20.0, 250.0) => 0x4000,
            (30.0, 125.0) => 0x2A,
            _ => 0,
        };
        let chosen = arrows.choose(&geometry, &frame(1, 8), view);
        assert_eq!(drawn(chosen.unwrap()), (None, vec![960, 1280]));
    }

    #[test]
    fn the_arrow_of_a_hit_stays_for_45_ticks() {
        let (mut game, tree, mut geometry) = walls();
        let mut arrows = Arrows::default();
        // Whether a frame has the arrow of a hit. Its corner has the one or the other.
        let shows = |arrows: &mut Arrows, geometry: &Geometry, frame: Frame| {
            let (hit, rest) = drawn(arrows.choose(geometry, &frame, |_, _| 0).unwrap());
            assert_eq!(hit.is_none(), rest.contains(&640));
            hit.is_some()
        };
        let hit = |serial| frame(serial, 2000);
        // A hit that comes with the first frame has its arrow.
        assert!(shows(&mut Arrows::default(), &geometry, hit(1)));
        // Nothing while no hit has come, for a hit at a place that is no corner and for
        // one of a mesh that has no part in the corners.
        let mut others = [hit(0), hit(1), hit(2)];
        (others[1].hit.local.z, others[2].hit.mesh) = (161, 1);
        for other in others {
            assert!(!shows(&mut arrows, &geometry, other));
        }
        // 45 frames of one tick, and those in between while the game's pause holds them.
        let mut paused = hit(3);
        paused.paused = true;
        assert!((0..20).all(|_| shows(&mut arrows, &geometry, hit(3))));
        assert!((0..99).all(|_| shows(&mut arrows, &geometry, paused)));
        assert!((0..25).all(|_| shows(&mut arrows, &geometry, hit(3))));
        assert!(!shows(&mut arrows, &geometry, hit(3)));
        // 23 frames of two ticks.
        let mut fast = hit(4);
        fast.delta = 2;
        assert!((0..23).all(|_| shows(&mut arrows, &geometry, fast)));
        assert!(!shows(&mut arrows, &geometry, fast));

        // The arrow follows its mesh.
        assert!(shows(&mut arrows, &geometry, hit(5)));
        game.mesh(0, 7, tree, [0, -64, 0], 0);
        game.refresh(&mut geometry, 4096);
        let (corner, moved) = (point([640, -64, 160]), true);
        let chosen = arrows.choose(&geometry, &hit(5), |_, _| 0).unwrap();
        assert_eq!(chosen[0], Arrow { corner, hit: moved });
        // It ends for good in a frame in which its corner is none: at a clearance of 7,000
        // the floor hides every corner.
        game.refresh(&mut geometry, 7000);
        let chosen = arrows.choose(&geometry, &hit(5), |_, _| 0).unwrap();
        assert!(chosen.is_empty());
        game.refresh(&mut geometry, 4096);
        assert!(!shows(&mut arrows, &geometry, hit(5)));

        // The visit ends and the level is there again: the hit was of the visit before.
        game.transition = (1, 0);
        game.refresh(&mut geometry, 4096);
        let chosen = arrows.choose(&geometry, &hit(5), |_, _| 0).unwrap();
        assert!(chosen.is_empty());
        game.transition = (0, 0);
        game.refresh(&mut geometry, 4096);
        assert!(!shows(&mut arrows, &geometry, hit(5)));
        // So was a hit that comes with the frame in which a mesh is another one.
        assert!(shows(&mut arrows, &geometry, hit(6)));
        game.mesh(1, 6, tree, [0, 0, 99_999], 0);
        game.refresh(&mut geometry, 4096);
        assert!(!shows(&mut arrows, &geometry, hit(7)));
        assert!(!shows(&mut arrows, &geometry, hit(7)));

        // A restored save state has not had the last hit: its arrow ends, or never comes.
        game.mesh(1, 0, tree, [0; 3], 0);
        game.refresh(&mut geometry, 4096);
        assert!(!shows(&mut arrows, &geometry, hit(7)));
        assert!(shows(&mut arrows, &geometry, hit(8)));
        arrows.forget(hit(9).hit);
        assert!(!shows(&mut arrows, &geometry, hit(9)));
        // The hit of the first update after the restore has its arrow, also where the
        // restored level has other meshes.
        arrows.forget(hit(9).hit);
        game.mesh(1, 6, tree, [7, 0, 99_999], 0);
        game.refresh(&mut geometry, 4096);
        assert!(shows(&mut arrows, &geometry, hit(10)));
    }

    #[test]
    fn a_hit_that_gets_its_arrow_is_new_once() {
        let (mut game, tree, mut geometry) = walls();
        let mut arrows = Arrows::default();
        // Whether a frame brings a new hit.
        let new = |arrows: &mut Arrows, geometry: &Geometry, frame: Frame| {
            arrows.choose(geometry, &frame, |_, _| 0).unwrap();
            arrows.new_hit()
        };
        let hit = |serial| frame(serial, 2000);
        // New once, also when further frames were drawn before the question.
        assert!(!new(&mut arrows, &geometry, hit(0)));
        assert!(new(&mut arrows, &geometry, hit(1)));
        assert!(!new(&mut arrows, &geometry, hit(1)));
        arrows.choose(&geometry, &hit(2), |_, _| 0).unwrap();
        assert!(new(&mut arrows, &geometry, hit(2)));
        assert!(!arrows.new_hit());
        // A hit in each of two frames is new in both, also where the pool has no room
        // for its arrow or the arrow is not in view.
        assert!(new(&mut arrows, &geometry, hit(3)));
        assert!(new(&mut arrows, &geometry, frame(4, 0)));
        arrows.choose(&geometry, &hit(5), |_, _| 0x10).unwrap();
        assert!(arrows.new_hit());

        // Not new: a hit at a place that is no corner, and one at a corner that the
        // clearance hides, also once the clearance leaves the corner again.
        let mut other = hit(6);
        other.hit.local.z = 161;
        assert!(!new(&mut arrows, &geometry, other));
        game.refresh(&mut geometry, 7000);
        assert!(!new(&mut arrows, &geometry, hit(7)));
        game.refresh(&mut geometry, 4096);
        assert!(!new(&mut arrows, &geometry, hit(7)));
        // Nor a hit that comes with the frame in which a mesh is another one.
        game.mesh(1, 6, tree, [0, 0, 99_999], 0);
        game.refresh(&mut geometry, 4096);
        assert!(!new(&mut arrows, &geometry, hit(8)));

        // A restored save state has not had the hit from before it. The hit of the first
        // update after the restore is new.
        arrows.choose(&geometry, &hit(9), |_, _| 0).unwrap();
        arrows.forget(hit(9).hit);
        assert!(!arrows.new_hit());
        assert!(new(&mut arrows, &geometry, hit(10)));
    }
}
