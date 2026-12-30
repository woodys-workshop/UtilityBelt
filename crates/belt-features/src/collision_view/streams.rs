//! The air streams in the collision view: where the code of Elevator Hop lifts Buzz or
//! pushes him along X, and where that of Airport Infiltration pushes him. The level's code
//! tests his position, the point at his feet, against a cylinder that starts at the first
//! of two points of a record, and moves him away from that point along the cylinder's
//! axis. It cuts every coordinate to steps of 8 world units, so its answer changes within
//! a step of the volume that the view draws.
//!
//! A stream runs only while a number of the level's code says so, which a frame reads.

use std::collections::TryReserveError;

use super::holds::{POINT, POINTS, pairs, tube};
use super::level::{Sources, number};
use super::volumes::{HARMLESS, circle};
use super::{Shapes, color};
use crate::shadow_boxes::Point;

/// The level files of the two levels.
const ELEVATOR_HOP: i32 = 10;
const AIRPORT_INFILTRATION: i32 = 13;

/// A step of the level's tests, in world units: the points of these records are in world
/// units, and the code divides each of their coordinates by this, toward 0.
const STEP: i32 = 8;

/// The strength above which the blower of Elevator Hop and a pair of engines of Airport
/// Infiltration push, the strength that the two pairs of engines have together, and the
/// sector in which the level's code tests the engines.
const RUNS: i32 = 32;
const FULL: i32 = 128;
const ENGINES: i32 = 4;

/// The fan of Elevator Hop lifts as high as its strength says, of `WHOLE`. A stream that
/// has no strength runs with this.
const WHOLE: i32 = 4096;

/// A kind of stream, as the level's code tests it.
#[derive(Clone, Copy)]
struct Stream {
    /// The type of the record with its points, two for a stream.
    record: u32,
    /// Whether it lifts Buzz. Otherwise it pushes him along X.
    lifts: bool,
    /// Whether it moves him toward larger numbers on its axis.
    onward: bool,
    /// How far from its axis Buzz's position can be, in steps.
    radius: i32,
    /// Its length is the steps from its second point to its first less this, which is
    /// below 0 for a stream that moves Buzz toward larger numbers.
    short: i32,
}

/// Elevator Hop: the lifts above the fan of the boss, a lift behind a switch or one that
/// always runs, and the blower, which pushes toward larger X.
const FAN: Stream = Stream {
    record: 8,
    lifts: true,
    onward: false,
    radius: 160,
    short: 192,
};
const LIFT: Stream = Stream { radius: 96, ..FAN };
const BLOWER: Stream = Stream {
    record: 2,
    lifts: false,
    onward: true,
    radius: 192,
    short: 32,
};
/// Airport Infiltration: an engine, which pushes toward smaller X.
const ENGINE: Stream = Stream {
    record: 1,
    onward: false,
    radius: 256,
    ..BLOWER
};

/// Adds the air streams of a level that run in this frame to its shapes. `at` has where
/// the game has the address of the record of the swings, an entry of its table of the
/// records, and the numbers of the two levels' code: for Elevator Hop the strength of the
/// fan, the bits of the two switches and the strength of the blower, and for Airport
/// Infiltration the strength of the engines, whether their sector is visible, and the
/// sector of the frame. `read` copies game memory from an address into the bytes and says
/// whether it could. A number that cannot be read is 0.
pub fn add(
    shapes: &mut Shapes,
    file: i32,
    at: &Sources,
    mut read: impl FnMut(u32, &mut [u8]) -> bool,
) -> Result<(), TryReserveError> {
    let swings = at.swings;
    let [fan, switches, blower, engines, visible, sector] = at.fans;
    let mut long = |address| number(&mut read, address).unwrap_or(0);
    if file == ELEVATOR_HOP {
        let (fan, switches, blower) = (long(fan), long(switches), long(blower));
        let on = |runs: bool| if runs { WHOLE } else { 0 };
        let lifts = [(10, switches & 1 != 0), (1, switches & 2 != 0), (0, true)];
        let lifts = lifts.map(|(record, runs)| (Stream { record, ..LIFT }, on(runs)));
        let streams = [(FAN, fan), (BLOWER, on(blower > RUNS))];
        for (stream, strength) in streams.into_iter().chain(lifts) {
            stream.add(shapes, swings, &mut read, |_| strength)?;
        }
    } else if file == AIRPORT_INFILTRATION {
        let (strength, sector) = (long(engines), long(sector));
        // The byte of a sector's visibility, with what is behind it.
        let tested = long(visible) & 0xFF != 0 && sector == ENGINES;
        // The level's code gives the first pair of engines `FULL` less its number as
        // the strength, the second the number, and so on in turn.
        let runs = |pair: usize| {
            let first = pair.is_multiple_of(2);
            let strength = if first {
                FULL.wrapping_sub(strength)
            } else {
                strength
            };
            if tested && strength > RUNS { WHOLE } else { 0 }
        };
        ENGINE.add(shapes, swings, &mut read, runs)?;
    }
    Ok(())
}

impl Stream {
    /// Adds the streams of this kind that a level's record has, each as a cylinder from
    /// its first point along its axis, in the color of what pushes Buzz and does not
    /// hurt him, with arrows along the axis that point where it moves him. `strength`
    /// says for each stream of the record how much of its length it has, of `WHOLE`.
    fn add(
        self,
        shapes: &mut Shapes,
        swings: u32,
        read: impl FnMut(u32, &mut [u8]) -> bool,
        strength: impl Fn(usize) -> i32,
    ) -> Result<(), TryReserveError> {
        let mut points = [[0; POINT]; POINTS];
        let streams = pairs(swings, self.record, read, &mut points);
        for (index, pair) in streams.iter().enumerate() {
            let [Some(first), Some(second)] = pair.map(|point| Point::read(&point)) else {
                continue;
            };
            let along = |point: Point| if self.lifts { point.y } else { point.x };
            let length = along(first) / STEP - along(second) / STEP - self.short;
            let length = length.wrapping_mul(strength(index)) / WHOLE;
            // The level's code asks that Buzz is on the side of the first point to which
            // the stream moves him.
            if length == 0 || (length < 0) != self.onward {
                continue;
            }
            // The points of these records are in world units.
            let [x, y, z] = [first.x, first.y, first.z].map(|part| part as f32);
            let (from, radius) = (if self.lifts { y } else { x }, (STEP * self.radius) as f32);
            let to = from - STEP as f32 * length as f32;
            // A place of the stream: along its axis, and beside it on the two other axes.
            let place = |along: f32, [first, second]: [f32; 2]| {
                if self.lifts {
                    [x + first, along, z + second]
                } else {
                    [along, y + first, z + second]
                }
            };
            let section =
                |along: f32| circle().map(|(sin, cos)| place(along, [radius * cos, radius * sin]));
            tube(shapes, &[section(from), section(to)], HARMLESS)?;
            // One arrow for every two radii of the stream, and one more.
            let count = length.unsigned_abs() / (2 * self.radius.unsigned_abs()).max(1);
            arrows(shapes, [from, to], count as usize + 1, radius / 4.0, place)?;
        }
        Ok(())
    }
}

/// The most arrows of a stream: the longest of the levels has 32.
const ARROWS: usize = 64;

/// Adds arrows of equal length along the axis of a stream, one behind the other from its
/// start to its end, each with a head of four lines.
fn arrows(
    shapes: &mut Shapes,
    [from, to]: [f32; 2],
    count: usize,
    head: f32,
    place: impl Fn(f32, [f32; 2]) -> [f32; 3],
) -> Result<(), TryReserveError> {
    let edge = color(HARMLESS, 1.0, 255);
    let count = count.min(ARROWS);
    let step = (to - from) / count as f32;
    let back = if to < from { -head } else { head };
    for arrow in 1..=count {
        let (tail, tip) = (from + step * (arrow - 1) as f32, from + step * arrow as f32);
        shapes.line([place(tail, [0.0; 2]), place(tip, [0.0; 2])], edge)?;
        for beside in [[head, 0.0], [-head, 0.0], [0.0, head], [0.0, -head]] {
            shapes.line([place(tip - back, beside), place(tip, [0.0; 2])], edge)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use belt_data::{Primitive, TypeRef};

    use super::super::holds::{RECORD, SWINGS};
    use super::super::tests::{
        SWINGS_AT, damaged_number, damaged_record, extent, memory, positions, random, reader,
        record,
    };
    use super::super::volumes::COVER;
    use super::*;
    use crate::shadow_boxes::tests::field as type_field;

    /// Where the game of a test has the six numbers of the two levels' code.
    const NUMBERS: u32 = 0x0052_FC00;

    /// The points of the streams of Elevator Hop and of Airport Infiltration, as the
    /// levels have them, in world units: a lift above the fan, the lift that always runs,
    /// a push of the blower, and the two pairs of engines.
    const ABOVE_FAN: [[i32; 3]; 2] = [[-2000, -55_675, 1750], [-2000, -58_250, 1750]];
    const LIFT_UP: [[i32; 3]; 2] = [[-6750, -48_200, 0], [-6750, -59_000, 0]];
    const PUSH: [[i32; 3]; 2] = [[-8250, -18_250, 5750], [-6850, -18_250, 5750]];
    const PAIRS: [[i32; 3]; 4] = [
        [14_225, -11_500, -8000],
        [6575, -11_500, -8000],
        [14_225, -7500, -8000],
        [5750, -7500, -8000],
    ];

    /// The shapes of a level whose records of these types have these bytes, with the six
    /// numbers of the levels' code.
    fn made(file: i32, records: &[(u32, Vec<u8>)], numbers: [i32; 6]) -> Shapes {
        let numbers = numbers.map(i32::to_le_bytes);
        let mut memory = memory(records);
        memory.push((NUMBERS, numbers.as_flattened().to_vec()));
        let at = Sources {
            swings: SWINGS_AT,
            fans: [0, 1, 2, 3, 4, 5].map(|number| NUMBERS + 4 * number),
            ..Sources::default()
        };
        let mut shapes = Shapes::default();
        add(&mut shapes, file, &at, reader(&memory)).unwrap();
        shapes
    }

    /// The shapes of a level with records of these points.
    fn shapes(file: i32, records: &[(u32, &[[i32; 3]])], numbers: [i32; 6]) -> Shapes {
        let records = records.iter();
        let records = records.map(|(kind, points)| (*kind, record(points.len() as u16, points)));
        made(file, &Vec::from_iter(records), numbers)
    }

    /// The vertices of a tube's faces and of its lines, without the arrows.
    const TUBE: (usize, usize) = (3 * 60, 2 * 36);

    #[test]
    fn a_lift_is_a_cylinder_above_its_first_point() {
        // The lift of Elevator Hop that always runs: 768 world units around its first
        // point, from that point up to 1,536 below its second.
        let lift = shapes(ELEVATOR_HOP, &[(0, &LIFT_UP)], [0; 6]);
        let around = [[-7518.0, -5982.0], [-57_464.0, -48_200.0], [-768.0, 768.0]];
        assert_eq!(extent(&lift.triangles), around);
        for vertex in &lift.triangles {
            let [x, y, z] = vertex.position;
            let from = ((x + 6750.0).powi(2) + z.powi(2)).sqrt();
            assert!((from - 768.0).abs() < 0.01 && (y == -48_200.0 || y == -57_464.0));
        }
        // Seven arrows of five lines along its axis, each 1,323.4 long, with the tip up
        // and a head of 192 that opens downward.
        assert_eq!(
            (lift.triangles.len(), lift.lines.len()),
            (TUBE.0, TUBE.1 + 2 * 35)
        );
        let arrows = &lift.lines[TUBE.1..];
        for (number, arrow) in arrows.chunks(10).enumerate() {
            let places = positions(arrow);
            let tip = [-6750.0, -48_200.0 - 9264.0 * (number + 1) as f32 / 7.0, 0.0];
            let tail = [-6750.0, -48_200.0 - 9264.0 * number as f32 / 7.0, 0.0];
            assert_eq!([places[0], places[1]], [tail, tip]);
            let barbs = [[192.0, 0.0], [-192.0, 0.0], [0.0, 192.0], [0.0, -192.0]];
            for (line, [x, z]) in places[2..].chunks(2).zip(barbs) {
                assert_eq!(line, [[-6750.0 + x, tip[1] + 192.0, z], tip]);
            }
        }
        let (face, edge) = (color(HARMLESS, 1.0, COVER), color(HARMLESS, 1.0, 255));
        assert!(lift.triangles.iter().all(|vertex| vertex.color == face));
        assert!(lift.lines.iter().all(|vertex| vertex.color == edge));
        // A lift whose second point is no more than 192 steps above its first has no
        // volume, and neither has one that points down.
        let drawn = |second: i32| {
            let points = [[0, 4000, 0], [0, second, 0]];
            shapes(ELEVATOR_HOP, &[(0, &points)], [0; 6])
                .triangles
                .len()
        };
        assert_eq!([2464, 2463, 5600].map(drawn), [0, TUBE.0, 0]);
    }

    #[test]
    fn the_lifts_of_elevator_hop_run_by_the_level_s_numbers() {
        let records: [(u32, &[[i32; 3]]); 4] = [
            (8, &ABOVE_FAN),
            (10, &LIFT_UP),
            (1, &LIFT_UP),
            (0, &LIFT_UP),
        ];
        let lifts = |fan: i32, switches: i32| {
            let shapes = shapes(ELEVATOR_HOP, &records, [fan, switches, 0, 0, 0, 0]);
            shapes.triangles.len() / TUBE.0
        };
        // The one that always runs, the two behind the bits of the switches, and the
        // fan while it has a strength.
        assert_eq!(
            [0, 1, 2, 3, 4, 7].map(|switches| lifts(0, switches)),
            [1, 2, 2, 3, 1, 3]
        );
        assert_eq!([1, 4096, -1].map(|fan| lifts(fan, 0)), [1, 2, 1]);
        // The fan lifts 1,280 world units around its point, and as high as its strength
        // says: 130 steps at the full strength, cut to whole steps.
        for (fan, steps) in [
            (4096, 130),
            (2048, 65),
            (512, 16),
            (100, 3),
            (32, 1),
            (31, 0),
        ] {
            let only: [(u32, &[[i32; 3]]); 1] = [(8, &ABOVE_FAN)];
            let fan = shapes(ELEVATOR_HOP, &only, [fan, 0, 0, 0, 0, 0]);
            let top = -55_675.0 - 8.0 * steps as f32;
            let around = [[-3280.0, -720.0], [top, -55_675.0], [470.0, 3030.0]];
            match steps {
                0 => assert!(fan.triangles.is_empty()),
                _ => assert_eq!((steps, extent(&fan.triangles)), (steps, around)),
            }
        }
    }

    #[test]
    fn the_blower_pushes_along_x_while_it_runs() {
        // From the first point toward larger X, to 256 world units past the second,
        // 1,536 around.
        let push = |blower: i32| shapes(ELEVATOR_HOP, &[(2, &PUSH)], [0, 0, blower, 0, 0, 0]);
        let blown = push(33);
        let along = [[-8250.0, -6594.0], [-19_786.0, -16_714.0], [4214.0, 7286.0]];
        assert_eq!(extent(&blown.triangles), along);
        // One arrow, whose head opens toward the first point.
        assert_eq!(
            (blown.triangles.len(), blown.lines.len()),
            (TUBE.0, TUBE.1 + 2 * 5)
        );
        let arrow = positions(&blown.lines[TUBE.1..]);
        let (tail, tip) = ([-8250.0, -18_250.0, 5750.0], [-6594.0, -18_250.0, 5750.0]);
        assert_eq!([arrow[0], arrow[1]], [tail, tip]);
        assert_eq!(
            [arrow[2], arrow[3]],
            [[-6594.0 - 384.0, -18_250.0 + 384.0, 5750.0], tip]
        );
        // It runs above a strength of 32.
        let runs = [0, 32, 33, 128, -1].map(|blower| !push(blower).triangles.is_empty());
        assert_eq!(runs, [false, false, true, true, false]);
        // A push whose second point is behind its first has no volume.
        let back = [PUSH[1], PUSH[0]];
        let back = shapes(ELEVATOR_HOP, &[(2, &back)], [0, 0, 128, 0, 0, 0]);
        assert!(back.triangles.is_empty());
    }

    #[test]
    fn the_engines_of_airport_infiltration_push_in_turn() {
        // The engines that push, each as the heights between which its cylinder is, by
        // the level's number, the byte of the sector's visibility, and the sector.
        let engines = |strength: i32, visible: i32, sector: i32| {
            let numbers = [0, 0, 0, strength, visible, sector];
            let shapes = shapes(AIRPORT_INFILTRATION, &[(1, &PAIRS)], numbers);
            let tubes = shapes.triangles.chunks(TUBE.0);
            Vec::from_iter(tubes.map(|tube| extent(tube)[1].map(|y| y as i32 + 2048)))
        };
        // Each pushes from its first point toward smaller X, to 32 steps before its
        // second, 2,048 around.
        let both = shapes(AIRPORT_INFILTRATION, &[(1, &PAIRS)], [0, 0, 0, 64, 1, 4]);
        let first = [
            [6825.0, 14_225.0],
            [-13_548.0, -9452.0],
            [-10_048.0, -5952.0],
        ];
        let second = [[6001.0, 14_225.0], [-9548.0, -5452.0], [-10_048.0, -5952.0]];
        let tubes = Vec::from_iter(both.triangles.chunks(TUBE.0).map(extent));
        assert_eq!(tubes, [first, second]);
        // The first has 128 less the level's number as its strength and the second the
        // number: each runs above 32.
        let (upper, lower) = ([-11_500, -7404], [-7500, -3404]);
        assert_eq!(engines(0, 1, 4), [upper]);
        assert_eq!(engines(32, 1, 4), [upper]);
        assert_eq!(engines(33, 1, 4), [upper, lower]);
        assert_eq!(engines(95, 1, 4), [upper, lower]);
        assert_eq!(engines(96, 1, 4), [lower]);
        assert_eq!(engines(128, 1, 4), [lower]);
        // Only in the sector of the engines, and while that sector is visible, which is
        // one byte of the game's.
        assert_eq!(engines(64, 1, 3), Vec::<[i32; 2]>::new());
        assert_eq!(engines(64, 0, 4), Vec::<[i32; 2]>::new());
        assert_eq!(engines(64, 0x100, 4), Vec::<[i32; 2]>::new());
        assert_eq!(engines(64, 0x1FF, 4).len(), 2);
    }

    #[test]
    fn the_streams_of_a_level() {
        // No other level has streams, whatever its records and the numbers are.
        let records: [(u32, &[[i32; 3]]); 5] = [
            (8, &ABOVE_FAN),
            (10, &LIFT_UP),
            (1, &LIFT_UP),
            (0, &LIFT_UP),
            (2, &PUSH),
        ];
        let numbers = [4096, 3, 128, 64, 1, 4];
        for file in [1, 2, 9, 11, 12, 14, 15, 0, -1] {
            let none = shapes(file, &records, numbers);
            assert!(none.triangles.is_empty() && none.lines.is_empty(), "{file}");
        }
        // Elevator Hop has its record 1 as a lift, and Airport Infiltration as engines:
        // the points of a lift are no engine, and those of the engines no lift.
        assert_eq!(
            shapes(ELEVATOR_HOP, &records, numbers).triangles.len(),
            5 * TUBE.0
        );
        assert!(
            shapes(AIRPORT_INFILTRATION, &records, numbers)
                .triangles
                .is_empty()
        );
        let engines: [(u32, &[[i32; 3]]); 1] = [(1, &PAIRS)];
        let pushes = shapes(AIRPORT_INFILTRATION, &engines, numbers);
        assert_eq!(pushes.triangles.len(), 2 * TUBE.0);
        assert!(shapes(ELEVATOR_HOP, &engines, numbers).triangles.is_empty());
        // A level without a record of a type has 0 as its address, and numbers that
        // cannot be read are 0: the lift that always runs is there all the same.
        let alone: [(u32, &[[i32; 3]]); 1] = [(0, &LIFT_UP)];
        let mut nowhere = Shapes::default();
        let at = Sources {
            swings: SWINGS_AT,
            ..Sources::default()
        };
        let memory = memory(&[(0, record(2, &LIFT_UP))]);
        add(&mut nowhere, ELEVATOR_HOP, &at, reader(&memory)).unwrap();
        assert_eq!(
            nowhere.triangles,
            shapes(ELEVATOR_HOP, &alone, [0; 6]).triangles
        );
    }

    /// The agent must not end the game for what the game holds, whatever that is.
    #[test]
    fn the_streams_are_made_from_damaged_records() {
        let random = random();
        for _ in 0..20_000 {
            let records = [8, 10, 1, 0, 2].map(|kind| (kind, damaged_record(&random)));
            let file = [ELEVATOR_HOP, AIRPORT_INFILTRATION][random(2)];
            let numbers = [(); 6].map(|()| damaged_number(&random));
            let shapes = made(file, &records, numbers);
            assert_eq!((shapes.triangles.len() % 3, shapes.lines.len() % 2), (0, 0));
        }
    }

    #[test]
    fn layouts_of_the_type_table() {
        // The numbers of the two levels' code have 32 bits in every executable, and the
        // visibility of a sector is the first byte of its entry.
        let long = Some(&TypeRef::Primitive(Primitive::I32));
        let names = [
            "Toy2::ElevatorHop::g_bossFanSpeed",
            "Toy2::ElevatorHop::g_activeFlags",
            "Toy2::ElevatorHop::g_fanSpeed",
            "Toy2::AirportInfiltration::g_fanSpeed",
            "Toy2::g_curSectorCopy2",
        ];
        let sectors = TypeRef::Array {
            array: Box::new(TypeRef::Named("Toy2::Levels::DatContents".into())),
            length: 20,
        };
        for symbols in belt_data::symbol_tables() {
            for name in names {
                assert_eq!(symbols.symbols[name].ty.as_ref(), long, "{name}");
            }
            let held = symbols.symbols["Toy2::Levels::g_datContents"].ty.as_ref();
            assert_eq!(held, Some(&sectors));
        }
        let table = belt_data::type_table();
        let visible = (0, TypeRef::Primitive(Primitive::U8));
        assert_eq!(
            type_field(&table, "Toy2::Levels::DatContents", "visibility"),
            visible
        );
        // A stream's record is one of the table of the records, whose entries are
        // addresses, `SWINGS` entries before that of the swings at most.
        let pointer = TypeRef::Pointer {
            pointer: Box::new(TypeRef::Named("Toy2::Levels::RecordData".into())),
        };
        assert_eq!(table.size_of(&pointer) as usize, RECORD);
        assert!(
            [FAN, LIFT, BLOWER, ENGINE]
                .iter()
                .all(|stream| stream.record <= SWINGS)
        );
    }
}
