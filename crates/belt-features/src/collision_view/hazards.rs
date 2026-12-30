//! The scenery: what the game's code tests against Buzz's position with the game's
//! distance test, `Nu3D::Math::IsWithinDistance(first, second, steps)`, as the train and
//! the cannons of Al's Penthouse, the end of an enemy's beam and the other places whose
//! touch hurts or pushes him. A handler at each such call copies the call while the update
//! runs, and the frame of that update makes a sphere of each copy, around the place that
//! is not Buzz's: the test holds while his position is within the number of steps of it.
//! The test cuts each of its three distances to whole steps, so it holds in the cubes of
//! one step whose middles are inside the sphere: a touch begins within 7 world units of
//! the sphere's surface. The beam of the buggy boss of Al's Space Land hurts in a slice
//! of its sphere, which is its shape.

use std::array;
use std::collections::TryReserveError;
use std::f64::consts::FRAC_PI_2;

use super::level::world;
use super::volumes::{ACTOR_YAW, ARM, COVER, Ellipsoid, HARMLESS, HURTS, sin_cos};
use super::{Shapes, color};
use crate::shadow_boxes::Point;

/// The bytes that a handler copies of a place that a call of the test names: its three
/// numbers in units, and what is behind them, which for the place of an actor are its
/// pitch and its yaw.
pub const PLACE: usize = 16;

/// The bytes of the bits of the destroyed cannons, `Toy2::AlsPenthouse::g_cannonFlags`.
pub const DESTROYED: usize = 4;

/// At the call of a cannon, the slot of the cannon's bit, counted from the first argument
/// of the test: the fourth argument of the function that holds the call.
pub const BIT: usize = 17;

/// The most calls of an update that the view keeps. No level makes more than 8: the six
/// points and the beam of Toy Barn Encounter with its pod robot, the eight pod robots of
/// Construction Yard, or the two lasers, the five pod robots and the boss of Al's Space
/// Land.
pub const MOST: usize = 16;

/// The steps within which the sparks of Andy's House hurt. The level's code passes 640 to
/// the test and hurts where the answer, the square of the distance in steps plus 1, is
/// below 900.
const SPARKS: i32 = 30;

/// The beam of the buggy boss of Al's Space Land: the boss's code makes the test only
/// while Buzz's position is less than this many world units above the boss's, and hurts
/// him only where the angle from the boss to him, on the ground plane, is within this
/// many angle units of the boss's yaw.
const ABOVE: f32 = 128.0;
const BESIDE: i16 = 32;

/// The steps of the arc that ends the slice of a beam, from its top to its lowest point.
const ARC: usize = 8;

/// A step of the test, in world units: the test cuts each of the three distances to
/// steps of 256 units.
const STEP: f32 = 8.0;

/// A call of the game's distance test that the view takes, by what the game's code tests
/// against Buzz's position there. A touch costs him health where no line says otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Test {
    /// Al's Penthouse: the train, whose touch pushes him, and a cannon, whose touch
    /// hurts, and pushes once the cannon is destroyed.
    Train,
    Cannon,
    /// Andy's House: the sparks in the garage, which hurt within fewer steps than the
    /// call passes.
    Sparks,
    /// Al's Space Land: the end of a laser.
    Laser,
    /// Tarmac Trouble: the three wheels of the aeroplane.
    FirstWheel,
    SecondWheel,
    ThirdWheel,
    /// Slime Time: the boss.
    SlimeBoss,
    /// Toy Barn Encounter: a point before one of the six that circle the boss, whose
    /// touch pushes, and the end of the boss's beam.
    BarnPoint,
    BarnBeam,
    /// The end of a pod robot's beam, and the beam of the buggy boss of Al's Space Land,
    /// which hurts in a slice of its sphere.
    PodBeam,
    BuggyBeam,
}

/// The calls that the view takes, in the order of the request's addresses.
pub const TESTS: [Test; 12] = [
    Test::Train,
    Test::Cannon,
    Test::Sparks,
    Test::Laser,
    Test::FirstWheel,
    Test::SecondWheel,
    Test::ThirdWheel,
    Test::SlimeBoss,
    Test::BarnPoint,
    Test::BarnBeam,
    Test::PodBeam,
    Test::BuggyBeam,
];

/// A call of the test as its handler copies it: the address behind the call instruction,
/// the two addresses of the call, each with the place that it points to, the number of
/// steps, and the word of the game's stack `BIT` slots above the first argument.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Call {
    pub back: u32,
    pub places: [(u32, [u8; PLACE]); 2],
    pub steps: u32,
    pub word: u32,
}

impl Call {
    /// Which of the calls that the view takes it is, by their addresses.
    fn test(&self, tests: &[u32; TESTS.len()]) -> Option<Test> {
        // A call instruction has five bytes.
        let site = self.back.wrapping_sub(5);
        let known = TESTS.iter().zip(tests).find(|(_, at)| **at == site);
        known.map(|(test, _)| *test)
    }
}

/// The calls of one update, `MOST` at most. A list that nothing has emptied keeps none:
/// its calls would be those of many updates.
#[derive(Debug, Default)]
pub struct Calls {
    calls: [Call; MOST],
    count: usize,
    emptied: bool,
}

impl Calls {
    /// Before an update, and whenever the tests of the last one no longer hold.
    pub fn clear(&mut self) {
        (self.count, self.emptied) = (0, true);
    }

    /// Keeps a call. One that does not fit is left out.
    pub fn add(&mut self, call: Call) {
        if self.emptied
            && let Some(free) = self.calls.get_mut(self.count)
        {
            *free = call;
            self.count += 1;
        }
    }

    fn kept(&self) -> impl Iterator<Item = &Call> {
        self.calls.iter().take(self.count)
    }
}

/// What a frame draws of a call.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hazard {
    /// Buzz is touched while his position is inside it, and inside its slice where it
    /// has one.
    pub sphere: Ellipsoid,
    pub slice: Option<Slice>,
    /// Whether a touch costs him health.
    pub hurts: bool,
}

impl Hazard {
    /// Red, green and blue of its shape, which are those of the body of an actor: red
    /// where a touch costs Buzz health, and orange where it only pushes him.
    pub fn color(&self) -> [u8; 3] {
        if self.hurts { HURTS } else { HARMLESS }
    }

    /// Adds its shape to the shapes of a frame: the sphere, or its slice of the sphere.
    pub fn add(&self, shapes: &mut Shapes) -> Result<(), TryReserveError> {
        let [reach, ..] = self.sphere.half;
        match self.slice {
            Some(slice) => slice.add(shapes, reach, self.color()),
            None => self.sphere.add(shapes, self.color()),
        }
    }
}

/// The part of a sphere in which a beam hurts: an upright slice from the place of the
/// actor that shoots, in world units, along its yaw, below a height above that place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slice {
    pub apex: [f32; 3],
    pub yaw: i16,
}

impl Slice {
    /// Adds the slice of a sphere of a radius to the shapes of a frame: its two sides,
    /// its top and its end on the sphere, which let through what is behind them, with
    /// their edges.
    fn add(self, shapes: &mut Shapes, reach: f32, rgb: [u8; 3]) -> Result<(), TryReserveError> {
        let [x, y, z] = self.apex;
        let top = [x, y - ABOVE, z];
        // The end in an upright plane through the apex, as how far out and how far down
        // each point is: from the height of the top down to the point below the apex.
        let first = libm::asin(f64::from((-ABOVE / reach).max(-1.0)));
        let arc: [_; ARC + 1] = array::from_fn(|step| {
            let turn = first + (FRAC_PI_2 - first) * (step as f64 / ARC as f64);
            let (sin, cos) = libm::sincos(turn);
            (reach * cos as f32, y + reach * sin as f32)
        });
        let side = |beside: i16| {
            let (sin, cos) = sin_cos(self.yaw.wrapping_add(beside));
            arc.map(|(out, down)| [x + out * sin as f32, down, z + out * cos as f32])
        };
        let (left, right) = (side(-BESIDE), side(BESIDE));
        let (face, edge) = (color(rgb, 1.0, COVER), color(rgb, 1.0, 255));
        let steps = |side: [[f32; 3]; ARC + 1]| side.into_iter().zip(side.into_iter().skip(1));
        for side in [left, right] {
            for (from, to) in steps(side) {
                shapes.triangle([top, from, to], face)?;
                shapes.line([from, to], edge)?;
            }
        }
        for ((a, b), (c, d)) in steps(left).zip(steps(right)) {
            shapes.triangle([a, c, b], face)?;
            shapes.triangle([c, d, b], face)?;
        }
        let ([left, ..], [right, ..]) = (left, right);
        shapes.triangle([top, left, right], face)?;
        for line in [[top, left], [top, right], [left, right]] {
            shapes.line(line, edge)?;
        }
        Ok(())
    }
}

/// The spheres of the calls of an update. `tests` has the addresses of the calls that the
/// view takes, `buzz` that of Buzz's position, and `destroyed` the bits of the destroyed
/// cannons. A call from another place, one without Buzz's position and one without steps
/// has none.
pub fn hazards<'a>(
    calls: &'a Calls,
    tests: &'a [u32; TESTS.len()],
    buzz: u32,
    destroyed: u32,
) -> impl Iterator<Item = Hazard> + 'a {
    calls.kept().filter_map(move |call| {
        let test = call.test(tests)?;
        let [(first, here), (second, there)] = call.places;
        // The test cuts each distance from the second place to the first to whole steps,
        // toward smaller numbers. So the places of the first for which it holds are
        // around a point half a step beyond the second, and those of the second around
        // one half a step short of the first.
        let (place, beyond) = match (first == buzz, second == buzz) {
            (true, false) => (there, STEP / 2.0),
            (false, true) => (here, -STEP / 2.0),
            _ => return None,
        };
        let at = world(Point::read(&place)?);
        let steps = match test {
            Test::Sparks => SPARKS,
            _ => i32::try_from(call.steps).ok()?,
        };
        let yaw = place.get(ACTOR_YAW..)?.first_chunk().copied();
        let slice = |yaw| Slice {
            apex: at,
            yaw: i16::from_le_bytes(yaw),
        };
        (steps > 0).then(|| Hazard {
            sphere: Ellipsoid {
                centre: at.map(|part| part + beyond),
                half: [steps as f32 * STEP; 3],
                yaw: 0,
            },
            slice: yaw.filter(|_| test == Test::BuggyBeam).map(slice),
            hurts: match test {
                Test::Train | Test::BarnPoint => false,
                Test::Cannon => call.word & destroyed == 0,
                _ => true,
            },
        })
    })
}

/// The two segments of the cross at Buzz's position, in units, which the tests of this
/// module are against: flat, with its arms between X and Z, where the cross at his chest
/// has an arm along each axis.
pub fn cross([x, y, z]: [i32; 3]) -> [[[f32; 3]; 2]; 2] {
    let [x, y, z] = world(Point { x, y, z });
    [
        [[x - ARM, y, z - ARM], [x + ARM, y, z + ARM]],
        [[x - ARM, y, z + ARM], [x + ARM, y, z - ARM]],
    ]
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use belt_data::{Primitive, TypeRef};

    use super::*;

    /// The addresses of the calls of a request, of Buzz's position and of another place.
    const SITES: [u32; TESTS.len()] = [
        0x0042_8E8C,
        0x0042_9604,
        0x0041_7CEC,
        0x0042_2FD8,
        0x0042_DECF,
        0x0042_DF59,
        0x0042_DFD9,
        0x0041_AC30,
        0x0042_4788,
        0x0042_538E,
        0x0040_6891,
        0x0042_2822,
    ];
    const BUZZ: u32 = 0x0052_F300;
    const THERE: u32 = 0x0052_FD98;

    /// The copy of a place: its three numbers, and zeros behind them.
    fn place(numbers: [i32; 3]) -> [u8; PLACE] {
        let mut place = [0; PLACE];
        for (bytes, number) in place.chunks_mut(4).zip(numbers) {
            bytes.copy_from_slice(&number.to_le_bytes());
        }
        place
    }

    /// The copy of the place of an actor with a yaw.
    fn actor(numbers: [i32; 3], yaw: i16) -> [u8; PLACE] {
        let mut place = place(numbers);
        place[ACTOR_YAW..].copy_from_slice(&yaw.to_le_bytes());
        place
    }

    /// The address of the call of a test, among those of the request.
    fn site(test: Test) -> u32 {
        SITES[TESTS.iter().position(|known| *known == test).unwrap()]
    }

    /// A call of a test, with Buzz's position first.
    fn call(test: Test, at: [i32; 3], steps: u32) -> Call {
        Call {
            back: site(test) + 5,
            places: [(BUZZ, place([1, 2, 3])), (THERE, place(at))],
            steps,
            word: 0,
        }
    }

    /// The list of an update that has no call yet.
    fn emptied() -> Calls {
        let mut calls = Calls::default();
        calls.clear();
        calls
    }

    /// The sphere of one call, if it has one.
    fn one(call: Call, destroyed: u32) -> Option<Hazard> {
        let mut calls = emptied();
        calls.add(call);
        let found: Vec<_> = hazards(&calls, &SITES, BUZZ, destroyed).collect();
        assert!(found.len() <= 1);
        found.first().copied()
    }

    #[test]
    fn the_calls_of_an_update_are_kept_up_to_the_most() {
        let steps = |calls: &Calls| calls.kept().map(|call| call.steps).collect::<Vec<_>>();
        // Nothing has emptied the list before an update: it keeps no call.
        let mut calls = Calls::default();
        calls.add(call(Test::Train, [0; 3], 7));
        assert!(steps(&calls).is_empty());
        calls.clear();
        for number in 1..=MOST as u32 + 3 {
            calls.add(call(Test::Train, [0; 3], number));
        }
        assert_eq!(steps(&calls), (1..=MOST as u32).collect::<Vec<_>>());
        assert_eq!(hazards(&calls, &SITES, BUZZ, 0).count(), MOST);
        calls.clear();
        assert_eq!(hazards(&calls, &SITES, BUZZ, 0).count(), 0);
        calls.add(call(Test::Train, [0; 3], 7));
        assert_eq!(steps(&calls), [7]);
    }

    /// The train as the game has it in the update of its touch.
    #[test]
    fn the_sphere_of_the_train_is_around_its_place() {
        let hazard = one(call(Test::Train, [-484_885, 112_000, 475_076], 48), 0).unwrap();
        let sphere = Ellipsoid {
            centre: [-15_148.656, 3504.0, 14_850.125],
            half: [384.0; 3],
            yaw: 0,
        };
        let train = Hazard {
            sphere,
            slice: None,
            hurts: false,
        };
        assert_eq!((hazard, hazard.color()), (train, HARMLESS));
    }

    /// The game's test, as `Nu3D::Math::IsWithinDistance` has it.
    fn within(first: [i32; 3], second: [i32; 3], steps: i32) -> bool {
        let apart = first.iter().zip(second).map(|(a, b)| ((a - b) >> 8).pow(2));
        apart.sum::<i32>() < steps * steps
    }

    #[test]
    fn a_touch_begins_within_7_world_units_of_the_sphere_s_surface() {
        let (there, steps) = ([-484_885, 112_000, 475_076], 48);
        // Where Buzz stood in that update, 383.4 world units from the place.
        assert!(within([-472_914, 112_063, 472_387], there, steps));
        let directions = [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, -1.0],
            [0.6, 0.0, 0.8],
            [-0.36, 0.48, -0.8],
            [0.577, -0.577, 0.578],
            [-0.979, -0.19, 0.073],
        ];
        // Buzz's position on lines through the place, from 43 to 53 steps away, as the
        // first place of the test and as the second.
        for direction in directions {
            for away in (11_000..13_600).step_by(7) {
                let buzz: [i32; 3] = std::array::from_fn(|axis| {
                    there[axis] + (direction[axis] * f64::from(away)).round() as i32
                });
                let first = Call {
                    places: [(BUZZ, place(buzz)), (THERE, place(there))],
                    ..call(Test::Train, there, steps as u32)
                };
                let [here, place] = first.places;
                let second = Call {
                    places: [place, here],
                    ..first
                };
                let touches = [within(buzz, there, steps), within(there, buzz, steps)];
                for (call, touches) in [first, second].into_iter().zip(touches) {
                    let sphere = one(call, 0).unwrap().sphere;
                    let apart = buzz.iter().zip(sphere.centre).map(|(buzz, centre)| {
                        (f64::from(*buzz) / 32.0 - f64::from(centre)).powi(2)
                    });
                    let inside = apart.sum::<f64>().sqrt() - f64::from(sphere.half[0]);
                    let near = if touches { inside < 7.0 } else { inside > -7.0 };
                    assert!(near, "{buzz:?} {touches} {inside}");
                }
            }
        }
    }

    #[test]
    fn the_place_is_the_one_that_is_not_buzz_s() {
        // The sparks of Andy's House: the place first, and 30 steps where the game passes 640.
        let at = [750_812, 147_262, -418_634];
        let sparks = Call {
            back: site(Test::Sparks) + 5,
            places: [(0x0019_F000, place(at)), (BUZZ, place([9, 9, 9]))],
            steps: 640,
            word: 0,
        };
        let hazard = one(sparks, 0).unwrap();
        assert_eq!(
            hazard.sphere.centre,
            at.map(|part| part as f32 / 32.0 - 4.0)
        );
        assert_eq!(hazard.sphere.half, [240.0; 3]);
        assert!(hazard.hurts);
        assert_eq!(hazard.color(), HURTS);
    }

    #[test]
    fn each_call_hurts_or_pushes() {
        for test in TESTS {
            let hazard = one(call(test, [0; 3], 50), 0).unwrap();
            // The train and the point of Toy Barn Encounter push.
            let pushes = matches!(test, Test::Train | Test::BarnPoint);
            assert_eq!(hazard.hurts, !pushes, "{test:?}");
            // The beam of the buggy boss alone is a slice of its sphere.
            assert_eq!(hazard.slice.is_some(), test == Test::BuggyBeam, "{test:?}");
            // Each has the steps of its call, but for the sparks.
            let steps = if test == Test::Sparks { 240.0 } else { 400.0 };
            assert_eq!(hazard.sphere.half[0], steps, "{test:?}");
        }
    }

    #[test]
    fn a_destroyed_cannon_pushes() {
        let cannon = Call {
            word: 4,
            ..call(Test::Cannon, [-496_576, 136_096, -207_968], 50)
        };
        let hurts = |call, destroyed| one(call, destroyed).unwrap().hurts;
        assert!(hurts(cannon, 0) && hurts(cannon, 0x3B));
        assert!(!hurts(cannon, 4) && !hurts(cannon, 0x3F));
        // The word above another call is no bit of a cannon.
        let laser = Call {
            word: 4,
            ..call(Test::Laser, [0; 3], 25)
        };
        assert!(hurts(laser, 4));
    }

    #[test]
    fn what_is_no_test_of_buzz_has_no_sphere() {
        let train = call(Test::Train, [0; 3], 48);
        let [buzz, there] = train.places;
        let none = [
            // From a place that the view does not take, and a byte beside one that it does.
            Call {
                back: 0x0044_10C1,
                ..train
            },
            Call {
                back: train.back + 1,
                ..train
            },
            // Without Buzz's position, and with it twice.
            Call {
                places: [there, there],
                ..train
            },
            Call {
                places: [buzz, buzz],
                ..train
            },
            // Without steps, and with a number that is none.
            Call { steps: 0, ..train },
            Call {
                steps: u32::MAX,
                ..train
            },
        ];
        for call in none {
            assert_eq!(one(call, 0), None, "{call:?}");
        }
    }

    /// A boss and a shot from the game: the game stops hurting between 32 and 33 angle
    /// units beside the boss's yaw, between 131,022 and 131,023 units along it, and 4,096
    /// units above the boss.
    #[test]
    fn the_beam_of_the_buggy_boss_is_a_slice_of_its_sphere() {
        let (boss, yaw) = ([-352_064, 189, 304_096], 1761);
        let beam = Call {
            places: [(BUZZ, place([1, 2, 3])), (THERE, actor(boss, yaw))],
            ..call(Test::BuggyBeam, boss, 512)
        };
        let hazard = one(beam, 0).unwrap();
        let apex = boss.map(|part| part as f32 / 32.0);
        assert_eq!(hazard.slice, Some(Slice { apex, yaw }));
        assert_eq!(hazard.sphere.half, [4096.0; 3]);
        assert!(hazard.hurts);
        let mut shapes = Shapes::default();
        hazard.add(&mut shapes).unwrap();
        // Two sides of eight steps, an end of two triangles a step, and a top.
        assert_eq!(shapes.triangles.len(), 3 * (2 * ARC + 2 * ARC + 1));
        assert_eq!(shapes.lines.len(), 2 * (2 * ARC + 3));
        // Every corner is on the surface of what the game tests: on the axis at the top,
        // or as far from the boss as the sphere reaches, not above the top, and 32 angle
        // units beside the yaw.
        let side = f64::from(BESIDE) * TAU / 4096.0;
        for vertex in shapes.triangles.iter().chain(&shapes.lines) {
            let [x, y, z] = [0, 1, 2].map(|part| f64::from(vertex.position[part] - apex[part]));
            assert!(y >= -f64::from(ABOVE) - 0.01, "{vertex:?}");
            let out = x.hypot(z);
            if out < 0.01 {
                assert!(
                    (y + 128.0).abs() < 0.01 || (y - 4096.0).abs() < 0.5,
                    "{vertex:?}"
                );
                continue;
            }
            assert!((out.hypot(y) - 4096.0).abs() < 0.5, "{vertex:?}");
            let beside = x.atan2(z) - f64::from(yaw) * TAU / 4096.0;
            assert!((beside.abs() - side).abs() < 1e-4, "{vertex:?}");
        }
        // Another call has its whole sphere, whatever is behind its place.
        let pod = Call {
            places: beam.places,
            ..call(Test::PodBeam, boss, 25)
        };
        assert_eq!(one(pod, 0).unwrap().slice, None);
    }

    #[test]
    fn the_cross_at_buzz_s_position_lies_flat() {
        let cross = cross([3200, -640, 64_000]);
        let flat = [
            [[78.0, -20.0, 1978.0], [122.0, -20.0, 2022.0]],
            [[78.0, -20.0, 2022.0], [122.0, -20.0, 1978.0]],
        ];
        assert_eq!(cross, flat);
    }

    #[test]
    fn layouts_of_the_type_table() {
        let table = belt_data::type_table();
        // The copy of an actor's place ends with the actor's yaw.
        assert_eq!(ACTOR_YAW + size_of::<i16>(), PLACE);
        for symbols in belt_data::symbol_tables() {
            let destroyed = symbols.symbols["Toy2::AlsPenthouse::g_cannonFlags"]
                .ty
                .as_ref();
            assert_eq!(destroyed, Some(&TypeRef::Primitive(Primitive::I32)));
            assert_eq!(table.size_of(destroyed.unwrap()) as usize, DESTROYED);
        }
    }
}
