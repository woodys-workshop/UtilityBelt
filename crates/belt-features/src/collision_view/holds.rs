//! What Buzz can hold on to, in the collision view: the swings, the poles and the ziplines
//! of a level, each as the volume that the game tests. The game has Buzz catch one while
//! his position is inside its volume: the point at his feet, 192 units below his sphere
//! against the level.
//!
//! The game holds each kind as a record of the level: points in units, two for each thing.

use std::collections::TryReserveError;

use super::level::world;
use super::volumes::{COVER, circle};
use super::{Shapes, color};
use crate::shadow_boxes::Point;

/// The bytes of the address of a record, which the game has for each kind in
/// `Toy2::Levels::g_recordData`: for the swings in its entry `SWINGS`, for the poles in the
/// next and for the ziplines in the one after. A level without a kind has 0 there, which
/// cannot be read.
pub const RECORD: usize = 4;
pub(super) const SWINGS: u32 = 60;

/// A record, `Toy2::Levels::RecordData`: where it has the number of its points and its
/// points, each a `Vector3I`.
const RECORD_COUNT: u32 = 0;
pub(crate) const RECORD_POINTS: u32 = 4;
pub(crate) const POINT: usize = size_of::<Point>();

/// The most points of a record that a frame reads. The levels have 74 at most.
pub(super) const POINTS: usize = 256;

// What the game's code has as constants, in world units.

/// A swing: how far beside its bar Buzz's position can be, and how far below it.
const SWING_BESIDE: f32 = 64.0;
const SWING_BELOW: f32 = 512.0;

/// A pole: the kind of one that Buzz cannot catch, the step to which the game cuts the
/// distances along X and Z, how far from the pole his position can be, which is the root
/// of 512 such steps, and how far below the pole's top and below its foot.
const POLE_OFF: i32 = 3;
const POLE_STEP: f32 = 8.0;
const POLE_REACH: f32 = 181.019_33;
const POLE_TOP: f32 = 432.0;
const POLE_FOOT: f32 = 240.0;

/// A zipline: how far beside the line Buzz's position can be, which is the root of 8,192,
/// how far past the ends of the line along a level axis, how far below the line, how far
/// below its lower end, where he hangs when he rides, and how far before its second end
/// the game stops catching him.
const ZIPLINE_BESIDE: f32 = 90.509_67;
const ZIPLINE_PAST: f32 = 64.0;
const ZIPLINE_BELOW: f32 = 624.0;
const ZIPLINE_HANG: f32 = 496.0;
const ZIPLINE_END: f32 = 200.0;

/// Red, green and blue of a swing, of a pole and of a zipline.
const SWING: [u8; 3] = [170, 255, 0];
const POLE: [u8; 3] = [255, 90, 200];
const ZIPLINE: [u8; 3] = [150, 110, 255];

/// Adds the volumes of a level's swings, poles and ziplines to the shapes of a frame.
/// `swings` is where the game has the address of the record of the swings, and `read`
/// copies game memory from an address into the bytes and says whether it could. A record
/// that cannot be read has no volumes.
pub fn add(
    shapes: &mut Shapes,
    swings: u32,
    mut read: impl FnMut(u32, &mut [u8]) -> bool,
) -> Result<(), TryReserveError> {
    let kinds = [swing, pole, zipline];
    let mut points = [[0; POINT]; POINTS];
    for (record, kind) in (SWINGS..).zip(kinds) {
        for pair in pairs(swings, record, &mut read, &mut points) {
            if let [Some(first), Some(second)] = pair.map(|point| Point::read(&point)) {
                kind(shapes, first, second)?;
            }
        }
    }
    Ok(())
}

/// The points of a record two by two, as the game takes them, read into `points`. The
/// record is the entry `record` of the game's table of the records, and `swings` is where
/// the game has the entry `SWINGS`.
pub(super) fn pairs(
    swings: u32,
    record: u32,
    mut read: impl FnMut(u32, &mut [u8]) -> bool,
    points: &mut [[u8; POINT]; POINTS],
) -> &[[[u8; POINT]; 2]] {
    let entry = record.wrapping_sub(SWINGS).wrapping_mul(RECORD as u32);
    let (mut address, mut count) = ([0; RECORD], [0; 2]);
    if !read(swings.wrapping_add(entry), &mut address) {
        return &[];
    }
    let record = u32::from_le_bytes(address);
    if !read(record.wrapping_add(RECORD_COUNT), &mut count) {
        return &[];
    }
    let count = usize::from(u16::from_le_bytes(count)).min(POINTS);
    let points = points.get_mut(..count).unwrap_or_default();
    let bytes = points.as_flattened_mut();
    if bytes.is_empty() || !read(record.wrapping_add(RECORD_POINTS), bytes) {
        return &[];
    }
    points.as_chunks().0
}

/// Adds a swing: a bar from its first point to its second, at the height of the first. Its
/// volume is a box below the bar.
fn swing(shapes: &mut Shapes, from: Point, to: Point) -> Result<(), TryReserveError> {
    let ([x1, top, z1], [x2, _, z2]) = (world(from), world(to));
    let (x, z) = (x2 - x1, z2 - z1);
    let length = (x * x + z * z).sqrt();
    if length == 0.0 {
        return Ok(());
    }
    // To the side of the bar, on the level.
    let (x, z) = (SWING_BESIDE * z / length, -SWING_BESIDE * x / length);
    let bottom = top + SWING_BELOW;
    let section = |[at_x, at_z]: [f32; 2]| {
        let (left, right) = ([at_x - x, at_z - z], [at_x + x, at_z + z]);
        [(left, top), (right, top), (right, bottom), (left, bottom)].map(|([x, z], y)| [x, y, z])
    };
    tube(shapes, &[section([x1, z1]), section([x2, z2])], SWING)
}

/// Adds a pole: its foot, and its kind and its height in the X and the Y of its second
/// point. Its volume is an upright cylinder. The game cuts the distances along X and Z to
/// whole steps toward smaller numbers, so the cylinder is half a step beside the pole.
fn pole(shapes: &mut Shapes, foot: Point, second: Point) -> Result<(), TryReserveError> {
    let (kind, height) = (second.x, second.y as f32 / 32.0);
    let [x, foot, z] = world(foot);
    let (top, bottom) = (foot - height + POLE_TOP, foot + POLE_FOOT);
    if kind == POLE_OFF || top > bottom {
        return Ok(());
    }
    let (x, z) = (x + POLE_STEP / 2.0, z + POLE_STEP / 2.0);
    let around = circle().map(|(sin, cos)| [x + POLE_REACH * cos, z + POLE_REACH * sin]);
    let section = |y: f32| around.map(|[x, z]| [x, y, z]);
    tube(shapes, &[section(top), section(bottom)], POLE)
}

/// Adds a zipline: a line from its first point to its second, along which Buzz rides. Its
/// volume hangs below the line, from `ZIPLINE_PAST` before the first point to
/// `ZIPLINE_END` before the second: the game stops Buzz there and lets him fall to where
/// he hangs.
///
/// The game measures on the level axis on which Buzz is farther from the line's first
/// point: it takes the point of the line at his place on that axis, and his distance from
/// it along the other axis. Away from the first point that is the axis that the line
/// follows more, and the volume reaches `ZIPLINE_BESIDE` to each side on the other one.
/// Near the first point it is narrower.
fn zipline(shapes: &mut Shapes, from: Point, to: Point) -> Result<(), TryReserveError> {
    let ([x1, y1, z1], [x2, y2, z2]) = (world(from), world(to));
    let (x, y, z) = (x2 - x1, y2 - y1, z2 - z1);
    let length = (x * x + y * y + z * z).sqrt();
    // How far the line goes on the axis that it follows more, and on the other axis
    // where it starts and how far it runs.
    let along_x = x.abs() >= z.abs();
    let (reach, start, run) = if along_x {
        (x.abs(), z1, z)
    } else {
        (z.abs(), x1, x)
    };
    if length <= ZIPLINE_END || reach == 0.0 {
        return Ok(());
    }
    let (first, last) = (-ZIPLINE_PAST / reach, 1.0 - ZIPLINE_END / length);
    // What the game leaves to each side where it measures along the line's own axis.
    let narrow = ZIPLINE_BESIDE * run.abs() / reach;
    // The game asks that Buzz is no farther than `ZIPLINE_PAST` past the ends of the
    // line on each level axis, and no lower than where he hangs at its lower end.
    let (least, most) = (start.min(start + run), start.max(start + run));
    let (least, most) = (least - ZIPLINE_PAST, most + ZIPLINE_PAST);
    let lowest = y1.max(y2) + ZIPLINE_HANG;
    // The corners of the volume at a part of the line. To a side Buzz can be as far from
    // the first point as he is along the line's axis, or `narrow` from the line, and no
    // farther from the line than `ZIPLINE_BESIDE`.
    let section = |part: f32| {
        let (x, top, z) = (x1 + part * x, y1 + part * y, z1 + part * z);
        let bottom = (top + ZIPLINE_BELOW).min(lowest);
        let (beside, along) = (start + part * run, (part * reach).abs());
        let low = (start - along).min(beside - narrow);
        let low = low.max(beside - ZIPLINE_BESIDE).max(least);
        let high = (start + along).max(beside + narrow);
        let high = high.min(beside + ZIPLINE_BESIDE).min(most);
        let corner = |side: f32, y: f32| if along_x { [x, y, side] } else { [side, y, z] };
        [(low, top), (high, top), (high, bottom), (low, bottom)].map(|(side, y)| corner(side, y))
    };
    // The parts of the line at which a side or the bottom of the volume can bend: where
    // two of these bounds are equal, to both sides of the first point, and where a
    // number that changes along the line by `step` reaches a target.
    let (toward, away) = (reach - run.abs(), reach + run.abs());
    let [a, b, c, d] = [
        narrow / away,
        narrow / toward,
        ZIPLINE_BESIDE / away,
        ZIPLINE_BESIDE / toward,
    ];
    let [e, f] = [most - start, start - least].map(|past| past / reach);
    let part = |target: f32, from: f32, step: f32| match step {
        0.0 => 0.0,
        step => (target - from) / step,
    };
    let [g, h, i, j] = [
        most - ZIPLINE_BESIDE,
        least + ZIPLINE_BESIDE,
        most - narrow,
        least + narrow,
    ]
    .map(|side| part(side, start, run));
    let bottom = part(lowest - ZIPLINE_BELOW, y1, y);
    let parts = [
        first, last, bottom, a, b, c, d, e, f, -a, -b, -c, -d, -e, -f, g, h, i, j,
    ];
    // Not `clamp`, which has a panic for bounds out of order.
    let mut parts = parts.map(|part| part.max(first).min(last));
    parts.sort_by(f32::total_cmp);
    tube(shapes, &parts.map(section), ZIPLINE)
}

/// Adds a tube of one color to the shapes, from its sections, each the corners around it:
/// its sides from each section to the next, and its two ends. The faces let through what
/// is behind them, and the edges of the ends and four edges along the tube are lines.
pub(super) fn tube<const N: usize>(
    shapes: &mut Shapes,
    sections: &[[[f32; 3]; N]],
    rgb: [u8; 3],
) -> Result<(), TryReserveError> {
    let (face, edge) = (color(rgb, 1.0, COVER), color(rgb, 1.0, 255));
    for (from, to) in sections.iter().zip(sections.iter().skip(1)) {
        for ((a, b), (c, d)) in around(from).zip(around(to)) {
            shapes.triangle([a, b, c], face)?;
            shapes.triangle([b, d, c], face)?;
        }
        // Four edges along the tube: those of a box.
        for (a, c) in from.iter().zip(to).step_by((N / 4).max(1)) {
            shapes.line([*a, *c], edge)?;
        }
    }
    // An end is a fan of triangles around its first corner.
    for end in [sections.first(), sections.last()].into_iter().flatten() {
        for (a, b) in around(end) {
            shapes.line([a, b], edge)?;
        }
        let mut corners = end.iter().copied();
        let Some(first) = corners.next() else {
            continue;
        };
        for (b, c) in corners.clone().zip(corners.skip(1)) {
            shapes.triangle([first, b, c], face)?;
        }
    }
    Ok(())
}

/// Each corner of a section with the next one around it.
fn around<const N: usize>(
    section: &[[f32; 3]; N],
) -> impl Iterator<Item = ([f32; 3], [f32; 3])> + '_ {
    let corners = section.iter().copied();
    corners.clone().zip(corners.cycle().skip(1))
}

#[cfg(test)]
mod tests {
    use belt_data::{Primitive, TypeRef};

    use super::super::Vertex;
    use super::super::tests::{SWINGS_AT, damaged_record, extent, memory, random, reader, record};
    use super::*;
    use crate::shadow_boxes::tests::field as type_field;

    /// The shapes of a level with these three records, each with the count of its points.
    fn shapes(records: [&[[i32; 3]]; 3]) -> Shapes {
        let records = records.map(|points| record(points.len() as u16, points));
        made(&records)
    }

    /// The shapes of a level whose three records have these bytes: those of the swings, of
    /// the poles and of the ziplines. A record without bytes is one that the level lacks:
    /// the game has 0 as its address.
    fn made(records: &[Vec<u8>; 3]) -> Shapes {
        let kinds = (SWINGS..).zip(records.iter().cloned());
        let held = Vec::from_iter(kinds.filter(|(_, bytes)| !bytes.is_empty()));
        let mut shapes = Shapes::default();
        add(&mut shapes, SWINGS_AT, reader(&memory(&held))).unwrap();
        shapes
    }

    fn close(found: [[f32; 2]; 3], expected: [[f32; 2]; 3]) -> bool {
        let pairs = found.as_flattened().iter().zip(expected.as_flattened());
        pairs
            .clone()
            .all(|(found, expected)| (found - expected).abs() < 0.01)
    }

    #[test]
    fn a_swing_is_a_box_below_its_bar() {
        // A bar of 200 world units along X, 100 above the level's origin. Its second point
        // has another height, which the game does not read.
        let bar = [[0, -3200, 0], [6400, -9999, 0]];
        let swing = shapes([&bar, &[], &[]]);
        let box_below = [[0.0, 200.0], [-100.0, 412.0], [-64.0, 64.0]];
        assert!(close(extent(&swing.triangles), box_below));
        assert!(close(extent(&swing.lines), box_below));
        // Four sides and two ends, of two triangles each, and twelve edges.
        assert_eq!((swing.triangles.len(), swing.lines.len()), (3 * 12, 2 * 12));
        let (face, edge) = (color(SWING, 1.0, COVER), color(SWING, 1.0, 255));
        assert!(swing.triangles.iter().all(|vertex| vertex.color == face));
        assert!(swing.lines.iter().all(|vertex| vertex.color == edge));
        // A bar that goes across both axes has its box turned with it: 64 to each side.
        let bar = [[0, 0, 0], [9600, 0, 12800]];
        let swing = shapes([&bar, &[], &[]]);
        let turned = [[-51.2, 351.2], [0.0, 512.0], [-38.4, 438.4]];
        assert!(close(extent(&swing.triangles), turned));
        // A bar without a length has no box, and the bars of a record are its pairs.
        assert!(shapes([&[[5, 5, 5]; 2], &[], &[]]).triangles.is_empty());
        let three = [bar, bar, bar].concat();
        assert_eq!(shapes([&three, &[], &[]]).triangles.len(), 3 * 3 * 12);
        assert_eq!(shapes([&three[..5], &[], &[]]).triangles.len(), 2 * 3 * 12);
    }

    #[test]
    fn a_pole_is_a_cylinder_half_a_step_beside_it() {
        // A pole of 1,000 world units, whose foot is 200 below the level's origin.
        let (foot, height) = ([3200, 6400, -3200], 32000);
        let pole = shapes([&[], &[foot, [0, height, 77]], &[]]);
        // From 432 below its top to 240 below its foot, 181.02 around the place half a
        // step beside it.
        let around = [
            [104.0 - 181.02, 104.0 + 181.02],
            [-368.0, 440.0],
            [-96.0 - 181.02, -96.0 + 181.02],
        ];
        assert!(close(extent(&pole.triangles), around));
        for vertex in pole.triangles.iter().chain(&pole.lines) {
            let [x, y, z] = vertex.position;
            let from = ((x - 104.0).powi(2) + (z + 96.0).powi(2)).sqrt();
            assert!((from - 181.02).abs() < 0.01 && (y == -368.0 || y == 440.0));
        }
        // 16 sides of two triangles, two ends of 14, four edges along and 16 around each
        // end.
        assert_eq!((pole.triangles.len(), pole.lines.len()), (3 * 60, 2 * 36));
        let (face, edge) = (color(POLE, 1.0, COVER), color(POLE, 1.0, 255));
        assert!(pole.triangles.iter().all(|vertex| vertex.color == face));
        assert!(pole.lines.iter().all(|vertex| vertex.color == edge));

        // The game takes no hold of a pole of the kind 3, and of one too short for its test.
        let drawn = |kind, height| {
            shapes([&[], &[foot, [kind, height, 0]], &[]])
                .triangles
                .len()
        };
        assert_eq!(
            [0, 1, 2, 3, 4].map(|kind| drawn(kind, height)),
            [180, 180, 180, 0, 180]
        );
        assert_eq!([6143, 6144].map(|height| drawn(0, height)), [0, 180]);
    }

    /// The sections of the one zipline of some shapes, each as its four corners, from the
    /// lines along its volume.
    fn sections(zipline: &Shapes) -> Vec<[[f32; 3]; 4]> {
        let (along, _) = zipline.lines.split_at(zipline.lines.len() - 2 * 8);
        let spans = Vec::from_iter(along.chunks(8));
        let corners =
            |span: &[Vertex], end: usize| [0, 1, 2, 3].map(|side| span[2 * side + end].position);
        let last = corners(spans.last().unwrap(), 1);
        Vec::from_iter(spans.iter().map(|span| corners(span, 0)).chain([last]))
    }

    #[test]
    fn a_zipline_is_a_volume_that_hangs_below_its_line() {
        // A line that goes 1,000 world units along X, 300 along Z and 400 down, from the
        // origin. Its volume has its sides along Z, the axis that the line follows less.
        let line = [[0, 0, 0], [32000, 12800, 9600]];
        let zipline = shapes([&[], &[], &line]);
        let found = sections(&zipline);
        let section = |part: f32, sides: [f32; 2], bottom: f32| {
            let (x, top) = (1000.0 * part, 400.0 * part);
            let [low, high] = sides;
            [(low, top), (high, top), (high, bottom), (low, bottom)].map(|(z, y)| [x, y, z])
        };
        // It starts 64 before the first point, where Buzz is as far from that point along
        // X as he is along Z at its sides, and ends 200 before the second point of the
        // line, which is 1,118.03 long.
        let last = 1.0 - 200.0 / 1_250_000_f32.sqrt();
        // Behind the first point it reaches 90.51 to each side of the line and to 624
        // below it, and from 0.68 of the line on to 496 below its lower end.
        let sides = |part: f32| [300.0 * part - 90.51, 300.0 * part + 90.51];
        let expected = [
            (0, section(-0.064, [-64.0, 64.0], -25.6 + 624.0)),
            // Where the side that the line runs to starts to grow: 27.15 from the line,
            // the slope's share of 90.51, with Buzz 20.89 along X and as far along Z.
            (8, section(0.020_887, [-20.887, 33.419], 632.355)),
            // 64 along X the other side is 64 past the first point, and stays there.
            (10, section(0.064, [-64.0, 64.0], 25.6 + 624.0)),
            (13, section(0.1293, sides(0.1293), 51.72 + 624.0)),
            (15, section(0.68, sides(0.68), 896.0)),
            (18, section(last, sides(last), 896.0)),
        ];
        assert_eq!(found.len(), 19);
        for (at, expected) in expected {
            let apart = found[at].as_flattened().iter().zip(expected.as_flattened());
            let apart = apart.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(apart < 0.02, "{at}: {:?} {expected:?}", found[at]);
        }
        // A side never comes nearer to the line than the slope's share of the reach, and
        // never goes farther than the reach or than 64 past the ends of the line.
        for section in &found {
            let [[x, _, low], [_, _, high], ..] = *section;
            let (below, above) = (0.3 * x - low, high - 0.3 * x);
            assert!((27.15..90.52).contains(&below) && (27.15..90.52).contains(&above));
            assert!(low >= -64.0 && high <= 364.0);
        }
        // 18 spans of four sides and two ends, of two triangles each, and four edges
        // along each span and around each end.
        assert_eq!(
            (zipline.triangles.len(), zipline.lines.len()),
            (3 * 148, 2 * 80)
        );
        let (face, edge) = (color(ZIPLINE, 1.0, COVER), color(ZIPLINE, 1.0, 255));
        assert!(zipline.triangles.iter().all(|vertex| vertex.color == face));
        assert!(zipline.lines.iter().all(|vertex| vertex.color == edge));

        // A level line along Z has its volume to 496 below it. At its first point the
        // volume has no width, 64 before and behind it 64 to each side, and no more
        // farther on: so far past the ends of the line the game looks.
        let level = shapes([&[], &[], &[[0, 320, 0], [0, 320, 32000]]]);
        let volume = [[-64.0, 64.0], [10.0, 506.0], [-64.0, 800.0]];
        assert!(close(extent(&level.triangles), volume));
        let widths = sections(&level).into_iter();
        let widths = widths.map(|[[low, _, z], [high, ..], ..]| (z, high - low));
        let widths = Vec::from_iter(widths.filter(|(z, _)| [-64.0, 0.0, 64.0, 800.0].contains(z)));
        assert!(widths.contains(&(0.0, 0.0)), "{widths:?}");
        assert!(widths.iter().all(|(z, width)| *z == 0.0 || *width == 128.0));
        // A line that goes up has the first point as its lower end.
        let up = shapes([&[], &[], &[[0, 0, 0], [32000, -12800, 0]]]);
        let last = 1.0 - 200.0 / 1_160_000_f32.sqrt();
        let volume = [
            [-64.0, 1000.0 * last],
            [-400.0 * last, 496.0],
            [-64.0, 64.0],
        ];
        assert!(close(extent(&up.triangles), volume));
        // The game catches Buzz on no line of 200 world units or less, and on none that
        // goes straight up.
        let drawn = |to| shapes([&[], &[], &[[0, 0, 0], to]]).triangles.len();
        let lines = [[6400, 0, 0], [6432, 0, 0], [0, 32000, 0], [32, 32000, 0]];
        assert_eq!(lines.map(drawn), [0, 444, 0, 444]);
    }

    #[test]
    fn the_records_of_a_level() {
        let bar = [[0, 0, 0], [6400, 0, 0]];
        let pole = [[0, 0, 0], [0, 32000, 0]];
        let line = [[0, 0, 0], [32000, 0, 0]];
        // Each kind from its own record, the swings first.
        let all = shapes([&bar, &pole, &line]);
        assert_eq!(all.triangles.len(), 3 * (12 + 60 + 148));
        let colors = [(0, SWING), (36, POLE), (216, ZIPLINE)];
        for (at, rgb) in colors {
            assert_eq!(all.triangles[at].color, color(rgb, 1.0, COVER));
        }
        // A level without a kind has no record of it, and a record can be empty.
        assert_eq!(shapes([&[], &pole, &[]]).triangles.len(), 3 * 60);
        let empty = [record(0, &[]), record(0, &pole), record(1, &line)];
        assert!(made(&empty).triangles.is_empty());
        // A record that cannot be read to the end of its points has no volumes, and
        // neither has one whose address cannot be read.
        let cut = [record(4, &bar), Vec::new(), Vec::new()];
        assert!(made(&cut).triangles.is_empty());
        let mut nowhere = Shapes::default();
        add(&mut nowhere, SWINGS_AT, |_, _| false).unwrap();
        assert!(nowhere.triangles.is_empty() && nowhere.lines.is_empty());
        // The points behind the most that a frame reads are left out.
        let many = Vec::from_iter(bar.into_iter().cycle().take(2 * POINTS));
        let cut = [record(2 * POINTS as u16, &many), Vec::new(), Vec::new()];
        assert_eq!(made(&cut).triangles.len(), POINTS / 2 * 3 * 12);
    }

    /// The agent must not end the game for what the game holds, whatever that is.
    #[test]
    fn the_volumes_are_made_from_damaged_records() {
        let random = random();
        for _ in 0..20_000 {
            let shapes = made(&[(); 3].map(|()| damaged_record(&random)));
            assert_eq!((shapes.triangles.len() % 3, shapes.lines.len() % 2), (0, 0));
        }
    }

    #[test]
    fn layouts_of_the_type_table() {
        let table = belt_data::type_table();
        let record = "Toy2::Levels::RecordData";
        let count = (RECORD_COUNT as usize, TypeRef::Primitive(Primitive::U16));
        assert_eq!(type_field(&table, record, "recordCount"), count);
        let points = TypeRef::Array {
            array: Box::new(TypeRef::Named("Vector3I".into())),
            length: 0,
        };
        assert_eq!(
            type_field(&table, record, "data"),
            (RECORD_POINTS as usize, points)
        );
        assert_eq!(table.types["Vector3I"].size as usize, POINT);
        // The game has the address of the record of each kind in a table of pointers.
        // Ten executables have it with 128 entries, and their tables lack it.
        let pointer = TypeRef::Pointer {
            pointer: Box::new(TypeRef::Named(record.into())),
        };
        assert_eq!(table.size_of(&pointer) as usize, RECORD);
        let records = TypeRef::Array {
            array: Box::new(pointer),
            length: 96,
        };
        let tables = belt_data::symbol_tables();
        let held = tables
            .iter()
            .filter_map(|symbols| symbols.symbols.get("Toy2::Levels::g_recordData"));
        let held = Vec::from_iter(held.map(|symbol| symbol.ty.as_ref()));
        assert_eq!(held, [Some(&records); 4]);
    }
}
