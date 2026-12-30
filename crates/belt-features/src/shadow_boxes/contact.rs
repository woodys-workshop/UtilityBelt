//! The observer of the hits: it tells when a wall corner has given Buzz a floor contact
//! from beyond the radius of his sphere. The numbers that tell this exist only while an
//! update runs, so the agent's handlers give the observer what seven calls of the game's
//! collision code see, in the game's order:
//!
//! ```text
//! footing_starts                 Buzz's footing, once in an update
//!   substep_starts               the substep of a body, once or more
//!     corner                     each of the four sweeps of a corner of a face
//!     walls                      the sweep of the wall segments, the last of a substep
//!   substep_ends
//! footing_ends
//! ```

use super::{Hit, Point, dot, sub, vector};

/// The bits of a contact surface that number its mesh, and its bit for a hit on an edge or
/// a corner of a face.
const MESH: i32 = 0x7FF;
const EDGE_HIT: i32 = 0x2000;

/// Where a hit was, as a query of the game's sweeps and the collision state of a body hold
/// it: the contact surface and the address of the face.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Contact {
    pub surface: i32,
    pub face: u32,
}

impl Contact {
    /// The contact that the game holds in the first 8 of these bytes.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let ([surface, face, ..], _) = bytes.as_chunks::<4>() else {
            return None;
        };
        let (surface, face) = (i32::from_le_bytes(*surface), u32::from_le_bytes(*face));
        Some(Self { surface, face })
    }
}

/// A sweep of a corner as the game's function gets it. The function shifts the two ends in
/// place, so they are read before it runs.
#[derive(Clone, Copy, Debug)]
pub struct Sweep {
    /// The address of the query that the sweep is a part of.
    pub query: u32,
    /// The two ends of the way of the sphere's middle, from the corner.
    pub start: Point,
    pub end: Point,
    /// The radius of the sphere.
    pub radius: i32,
    /// The best fraction of the query before the sweep.
    pub best: i32,
}

/// A substep of Buzz's first body.
#[derive(Default)]
struct Step {
    /// The last corner whose sweep lowered the best fraction of its query from beyond the
    /// radius: the address of the query, the fraction, and the corner from the origin of
    /// its mesh.
    query: u32,
    fraction: i32,
    local: Point,
    /// The hit of that corner, where it has won the substep.
    winner: Contact,
}

/// The observer from call to call.
#[derive(Default)]
pub struct Observer {
    /// The substep of Buzz's first body that is under way.
    step: Option<Step>,
    /// The mesh and the corner of the floor that the substeps of the footing under way
    /// have ended on, where a corner beyond the radius has won it.
    footing: Option<(i32, Point)>,
    hit: Hit,
}

impl Observer {
    /// The last hit.
    pub fn hit(&self) -> Hit {
        self.hit
    }

    /// Before Buzz's footing.
    pub fn footing_starts(&mut self) {
        self.footing = None;
    }

    /// Before the substep of a body. `first` says whether the body is Buzz's first.
    pub fn substep_starts(&mut self, first: bool) {
        self.step = first.then(Step::default);
    }

    /// After a sweep of a corner. `result` is that of the game's function, which is 1 for
    /// a hit. `origin` is where the query starts, from the origin of the mesh, and `best`
    /// the best fraction of the query after the sweep.
    pub fn corner(&mut self, sweep: &Sweep, result: u32, origin: Point, best: i32) {
        if let Some(step) = &mut self.step
            && result == 1
            && best < sweep.best
            && outside_radius(sweep.start, sweep.end, sweep.radius)
        {
            (step.query, step.fraction) = (sweep.query, best);
            step.local = Point {
                x: origin.x.wrapping_sub(sweep.start.x),
                y: origin.y.wrapping_sub(sweep.start.y),
                z: origin.z.wrapping_sub(sweep.start.z),
            };
        }
    }

    /// After the sweep of the wall segments. `result` is that of the game's function,
    /// which is 0 for no hit. `best` is the best fraction of the query and `hit` what the
    /// query holds as its hit.
    pub fn walls(&mut self, query: u32, result: u32, best: i32, hit: Contact) {
        // Every sweep that hits lowers the best fraction. A fraction that is the corner's
        // after the last sweep is of no later hit.
        if let Some(step) = &mut self.step
            && result == 0
            && (step.query, step.fraction) == (query, best)
            && hit.surface & !MESH == EDGE_HIT
        {
            step.winner = hit;
        }
    }

    /// After the substep. `result` is that of the game's function, which is 1 for a floor,
    /// and `state` the contact that the collision state of the body holds.
    pub fn substep_ends(&mut self, result: u32, state: Contact) {
        let Some(step) = self.step.take() else {
            return;
        };
        // A later floor replaces the one before. A substep that ends on no floor leaves
        // Buzz with the floor contact of the one before.
        if result == 1 {
            let won = step.winner.face != 0 && step.winner == state;
            self.footing = won.then_some((state.surface & MESH, step.local));
        }
    }

    /// After Buzz's footing. `contact` is his floor contact, which the footing can still
    /// take away after the substeps.
    pub fn footing_ends(&mut self, contact: u16) {
        if let Some((mesh, local)) = self.footing.take()
            && contact != 0
        {
            let serial = self.hit.serial.wrapping_add(1);
            self.hit = Hit {
                serial,
                mesh,
                local,
            };
        }
    }
}

/// Whether the way from `start` to `end` stays farther than `radius` from the place that
/// both are measured from.
fn outside_radius(start: Point, end: Point, radius: i32) -> bool {
    let (a, b) = (vector(start), vector(end));
    let way = sub(b, a);
    // How far along the way its nearest place is, times the length of the way.
    let along = -dot(a, way);
    let reach = f64::from(radius) * f64::from(radius);
    if along <= 0.0 {
        return dot(a, a) > reach;
    }
    let length = dot(way, way);
    if along >= length {
        return dot(b, b) > reach;
    }
    // Between the ends, the nearest place is |a|² - along² / length away, squared.
    (dot(a, a) - reach) * length > along * along
}

#[cfg(test)]
mod tests {
    use super::super::tests::point;
    use super::*;

    /// The query of the tests, and the hit of a corner of mesh 9.
    const QUERY: u32 = 0x0019_F0E8;
    const CORNER: Contact = Contact {
        surface: EDGE_HIT | 9,
        face: 0x0060_07A4,
    };

    /// What the calls of one substep see. In `WON` a corner of mesh 9 at (640, 0, 160) wins
    /// the substep of Buzz's first body from 5,000 units away: the one sweep that hits
    /// lowers the best fraction to 9,000, no wall segment is hit, and the substep ends on
    /// the corner as a floor.
    #[derive(Clone, Copy)]
    struct Substep {
        first: bool,
        /// The sweep of the corner, its result, and the best fraction of the query after it.
        sweep: Sweep,
        hit: u32,
        best: i32,
        /// The result of the sweep of the wall segments, and after it the query, its best
        /// fraction and its hit.
        walls: u32,
        after: (u32, i32, Contact),
        /// The result of the substep, and the contact of the body's collision state.
        result: u32,
        state: Contact,
    }

    const WON: Substep = Substep {
        first: true,
        sweep: sweep([5000, 0, -400], [5000, 0, 400], i32::MAX),
        hit: 1,
        best: 9000,
        walls: 0,
        after: (QUERY, 9000, CORNER),
        result: 1,
        state: CORNER,
    };

    /// A sweep of the query of the tests with a radius of 4,064.
    const fn sweep(start: [i32; 3], end: [i32; 3], best: i32) -> Sweep {
        let ([x, y, z], [a, b, c]) = (start, end);
        Sweep {
            query: QUERY,
            start: Point { x, y, z },
            end: Point { x: a, y: b, z: c },
            radius: 4064,
            best,
        }
    }

    /// Where the query starts for a sweep of the corner at (640, 0, 160).
    fn origin(sweep: &Sweep) -> Point {
        let Point { x, y, z } = sweep.start;
        point([640 + x, y, 160 + z])
    }

    impl Substep {
        fn run(&self, observer: &mut Observer) {
            observer.substep_starts(self.first);
            observer.corner(&self.sweep, self.hit, origin(&self.sweep), self.best);
            let (query, best, hit) = self.after;
            observer.walls(query, self.walls, best, hit);
            observer.substep_ends(self.result, self.state);
        }
    }

    /// The hit after a footing of these substeps that leaves Buzz a floor contact.
    fn footing(substeps: &[Substep]) -> Hit {
        let mut observer = Observer::default();
        observer.footing_starts();
        for substep in substeps {
            substep.run(&mut observer);
        }
        observer.footing_ends(1);
        observer.hit()
    }

    /// The hit of `WON`.
    fn won(serial: u32) -> Hit {
        Hit {
            serial,
            mesh: 9,
            local: point([640, 0, 160]),
        }
    }

    #[test]
    fn a_way_stays_outside_a_radius() {
        let outside = |start, end| outside_radius(point(start), point(end), 4064);
        // The nearest place of the way is its start, its end, or a place between them.
        for x in [4065, 5000, 300_000] {
            assert!(outside([x, 0, 0], [x, 0, 800]), "{x}");
            assert!(outside([x, 0, -800], [x, 0, 0]), "{x}");
            assert!(outside([x, 0, -400], [x, 0, 400]), "{x}");
            assert!(outside([x, 0, 0], [x, 0, 0]), "{x}");
        }
        for x in [4064, 0, -4064] {
            assert!(!outside([x, 0, 0], [x, 0, 800]), "{x}");
            assert!(!outside([x, 0, -800], [x, 0, 0]), "{x}");
            assert!(!outside([x, 0, -400], [x, 0, 400]), "{x}");
            assert!(!outside([x, 0, 0], [x, 0, 0]), "{x}");
        }
        // A way through the ball, and one whose end is in it.
        assert!(!outside([-9000, 100, 0], [9000, 100, 0]));
        assert!(!outside([-9000, 100, 0], [-4000, 100, 0]));
        assert!(outside([-9000, 100, 0], [-4100, 100, 0]));
    }

    #[test]
    fn a_corner_that_wins_from_beyond_the_radius_is_a_hit() {
        assert_eq!(footing(&[WON]), won(1));
        // The corner is where the query starts, less the start of the sweep.
        let mut above = WON;
        above.sweep = sweep([0, -6000, 0], [900, -6000, 0], i32::MAX);
        assert_eq!(footing(&[above]), won(1));

        // No hit: the sweep misses, it does not lower the best fraction, or the way of
        // the sphere comes within the radius.
        let mut missed = WON;
        missed.hit = 0;
        let mut later = WON;
        later.sweep.best = 9000;
        let mut inside = WON;
        inside.sweep = sweep([4064, 0, -400], [4064, 0, 400], i32::MAX);
        for substep in [missed, later, inside] {
            assert_eq!(footing(&[substep]), Hit::default());
        }
    }

    #[test]
    fn the_last_corner_of_a_substep_counts() {
        // A second corner of the mesh, at (640, 0, 960), lowers the best fraction again.
        let second = sweep([5000, 0, -1200], [5000, 0, -400], 9000);
        let near = sweep([4000, 0, -1200], [4000, 0, -400], 9000);
        let substep = |second: &Sweep, state| {
            let mut observer = Observer::default();
            observer.footing_starts();
            observer.substep_starts(true);
            observer.corner(&WON.sweep, 1, origin(&WON.sweep), 9000);
            observer.corner(second, 1, origin(&WON.sweep), 8000);
            observer.walls(QUERY, 0, 8000, state);
            observer.substep_ends(1, state);
            observer.footing_ends(1);
            observer.hit()
        };
        let other = Contact {
            surface: EDGE_HIT | 9,
            face: CORNER.face + 0x2C,
        };
        assert_eq!(substep(&second, other).local, point([640, 0, 960]));
        // From within the radius it takes the substep from the first corner, as a floor
        // that is no hit.
        assert_eq!(substep(&near, other), Hit::default());
    }

    #[test]
    fn a_later_sweep_of_the_substep_replaces_the_corner() {
        // A wall segment is hit. A face lowers the best fraction, or another query has
        // it.
        let mut segment = WON;
        segment.walls = 1;
        let mut lower = WON;
        lower.after.1 = 8999;
        let mut other = WON;
        other.after.0 = QUERY + 4;
        for substep in [segment, lower, other] {
            assert_eq!(footing(&[substep]), Hit::default());
        }
        // The hit of the query, which the substep ends on, is on the plane of a face, or
        // has another bit beside that of an edge or a corner.
        for surface in [9, 0x4000 | 9, 0x4000 | EDGE_HIT | 9] {
            let mut plane = WON;
            (plane.after.2.surface, plane.state.surface) = (surface, surface);
            assert_eq!(footing(&[plane]), Hit::default());
        }

        // The substep ends on another floor than the corner's, or on no floor.
        let mut face = WON;
        face.state.face += 0x2C;
        let mut mesh = WON;
        mesh.state.surface = EDGE_HIT | 10;
        let mut wall = WON;
        wall.result = 2;
        let mut nothing = WON;
        nothing.result = 0;
        for substep in [face, mesh, wall, nothing] {
            assert_eq!(footing(&[substep]), Hit::default());
        }
    }

    #[test]
    fn the_last_floor_of_a_footing_counts() {
        // A substep without a corner that ends on a floor.
        let mut floor = WON;
        (floor.hit, floor.after.1) = (0, 7000);
        // Substeps that end on a wall and on nothing leave the floor contact as it is.
        let mut wall = floor;
        wall.result = 2;
        let mut nothing = floor;
        nothing.result = 0;
        assert_eq!(footing(&[WON, floor]), Hit::default());
        assert_eq!(footing(&[floor, WON]), won(1));
        assert_eq!(footing(&[WON, wall, nothing]), won(1));
        assert_eq!(footing(&[WON, floor, wall]), Hit::default());
        // No corner has won a floor whose contact is all zeros: that of a collision state
        // that the agent cannot read.
        let mut unread = floor;
        unread.state = Contact::default();
        assert_eq!(footing(&[unread]), Hit::default());

        // The substeps of another body than Buzz's first tell nothing.
        let mut body = WON;
        body.first = false;
        assert_eq!(footing(&[body]), Hit::default());
        assert_eq!(footing(&[WON, body]), won(1));

        // Nor does a substep before the footing begins.
        let mut observer = Observer::default();
        WON.run(&mut observer);
        observer.footing_starts();
        observer.footing_ends(1);
        assert_eq!(observer.hit(), Hit::default());
    }

    #[test]
    fn a_hit_needs_the_floor_contact_and_counts_the_serial() {
        let mut observer = Observer::default();
        let mut update = |contact, substeps: &[Substep]| {
            observer.footing_starts();
            for substep in substeps {
                substep.run(&mut observer);
            }
            observer.footing_ends(contact);
            observer.hit()
        };
        // The footing takes the floor contact away, or leaves either of its two bytes.
        assert_eq!(update(0, &[WON]), Hit::default());
        assert_eq!(update(0x0100, &[WON]), won(1));
        // A footing without a hit leaves the last one, also where it has no substep.
        assert_eq!(update(1, &[]), won(1));
        let mut other = WON;
        (other.after.2.surface, other.state.surface) = (EDGE_HIT | 300, EDGE_HIT | 300);
        let hit = update(0x0101, &[other]);
        assert_eq!((hit.serial, hit.mesh, hit.local), (2, 300, won(0).local));
        assert_eq!(update(1, &[WON]), won(3));
    }

    #[test]
    fn the_stool_of_als_space_land() {
        // What the game's code sees in two moves at the front stool of Al's Space Land, in
        // the emulator controls of the mod's author. Both end on a corner of the stool as
        // a floor in their first substep and on nothing in their second. One passes the
        // corner 4,944 units away, the other 3,449.
        let stool = Contact {
            surface: 0x2009,
            face: 0x0061_117C,
        };
        let nothing = Contact {
            surface: -1,
            face: 0x0005_95DA,
        };
        let update = |start, end, origin, best| {
            let sweep = Sweep {
                best: i32::MAX,
                ..sweep(start, end, 0)
            };
            let mut observer = Observer::default();
            observer.footing_starts();
            observer.substep_starts(true);
            observer.corner(&sweep, 1, point(origin), best);
            observer.walls(QUERY, 0, best, stool);
            observer.substep_ends(1, stool);
            observer.substep_starts(true);
            observer.walls(QUERY, 0, i32::MAX, nothing);
            observer.substep_ends(0, stool);
            observer.footing_ends(1);
            observer.hit()
        };
        let (start, end) = ([-4408, -2506, -2495], [-3524, -2548, -2352]);
        let far = update(start, end, [-16792, -14730, -11455], 2404);
        assert_eq!((far.serial, far.mesh), (1, 9));
        assert_eq!(far.local, point([-12384, -12224, -8960]));
        let (start, end) = ([-1607, -3400, -1915], [-1607, -2376, -1915]);
        let near = update(start, end, [-13991, -15624, -10875], 193);
        assert_eq!(near, Hit::default());
    }

    #[test]
    fn a_contact_is_two_numbers_of_four_bytes() {
        let bytes = [0x09, 0x20, 0, 0, 0xA4, 0x07, 0x60, 0, 0xFF];
        assert_eq!(Contact::read(&bytes), Some(CORNER));
        assert_eq!(Contact::read(&bytes[..7]), None);
    }
}
