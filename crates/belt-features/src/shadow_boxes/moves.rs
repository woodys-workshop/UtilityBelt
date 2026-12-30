//! The moves of Buzz's sphere that are tried at a wall corner: on each of them the game
//! takes the corner for a floor although the sphere does not come to it.

use std::array;
use std::f64::consts::TAU;
use std::ops::RangeInclusive;
use std::sync::LazyLock;

use super::{Vector, cross, dot, sub, sum};

/// The game sweeps the corners of a face while the sphere's middle is this far in front
/// of the face's plane, at the start of a pass or at its asked end. It takes a hit whose
/// direction is in front of the face, or behind it by less than this of a length of one.
const SWEPT: RangeInclusive<f64> = 1744.0..=4256.0;
const BEHIND: f64 = 1.0 / 512.0;

/// The radius of the ball that the game sweeps a corner as, and how far beyond the asked
/// end of a move it takes a hit of the ball, for a line that grazes it.
const BALL: f64 = 4064.0;
const REACH: f64 = 4096.0;

/// The kinds of the moves: a rise from below and beside the corner, and a level move whose
/// line passes the corner on either side. Each is the elevation of the place where the
/// line enters the corner's ball, the roll of the line around the direction to that place,
/// in degrees, and the units of a pass.
const KINDS: [(f64, f64, f64); 3] = [
    (32.0, 90.0, 2040.0),
    (38.0, 45.0, 1600.0),
    (38.0, 135.0, 1600.0),
];

/// The bearings that each kind is tried in, the angle between the line of a move and the
/// direction to where it enters the ball, in degrees, and how much of the reach beyond its
/// end a move uses.
const BEARINGS: usize = 16;
const SLANT: f64 = 84.0;
const PART: f64 = 0.95;

/// A move of the sphere's middle, from the corner: where it starts, where it asks to end
/// in one pass, and the direction to where its line enters the corner's ball.
struct Move {
    start: Vector,
    end: Vector,
    entry: Vector,
}

/// The moves, made at their first use. The sines, the cosines and the rounding are those
/// of the crate `libm`: the agent calls no function of the C runtime's mathematics, which
/// would run on the x87 as the game has it.
static MOVES: LazyLock<[[Move; BEARINGS]; KINDS.len()]> = LazyLock::new(|| {
    KINDS.map(|(elevation, roll, pass)| {
        array::from_fn(|bearing| {
            let (az_sine, az_cosine) = libm::sincos(bearing as f64 * TAU / BEARINGS as f64);
            let (up, level) = libm::sincos(elevation.to_radians());
            let entry = [level * az_cosine, -up, level * az_sine];
            // Across the entry and level, and across both.
            let across = [-az_sine, 0.0, az_cosine];
            let along = cross(entry, across);
            let (roll_sine, roll_cosine) = libm::sincos(roll.to_radians());
            let side = sum(scaled(across, roll_cosine), scaled(along, roll_sine));
            let (slant_sine, slant_cosine) = libm::sincos(SLANT.to_radians());
            let line = sub(scaled(side, slant_sine), scaled(entry, slant_cosine));
            let beyond = PART * (REACH - BALL * slant_cosine);
            let start = sub(scaled(entry, BALL), scaled(line, pass + beyond));
            let start = start.map(libm::rint);
            let end = sum(start, scaled(line, pass).map(libm::rint));
            Move { start, end, entry }
        })
    })
});

fn scaled(a: Vector, by: f64) -> Vector {
    a.map(|part| part * by)
}

// A set of moves is a bit of a `u64` for each.
const _: () = assert!(KINDS.len() * BEARINGS <= u64::BITS as usize);

/// The moves on which the game sweeps the corners of a wall that looks along `looks`: the
/// sphere's middle is `SWEPT` in front of the wall at the start or at the end, and the
/// line enters the ball of a corner in front of the wall.
pub(super) fn swept(looks: Vector) -> u64 {
    let length = dot(looks, looks).sqrt();
    let unit = looks.map(|part| part / length);
    let moves = MOVES.as_flattened().iter().enumerate();
    let swept = moves.filter(|(_, tried)| {
        let ahead = |place| SWEPT.contains(&dot(place, unit));
        (ahead(tried.start) || ahead(tried.end)) && dot(tried.entry, unit) > -BEHIND
    });
    swept.fold(0, |all, (index, _)| all | 1 << index)
}

/// Where some moves start, from the corner.
pub(super) fn starts(moves: u64) -> impl Iterator<Item = Vector> {
    let all = MOVES.as_flattened().iter().enumerate();
    let moves = all.filter(move |(index, _)| moves >> index & 1 != 0);
    moves.map(|(_, tried)| tried.start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_moves_have_their_starts_and_steps() {
        // A rise from -X and -Z, the first level move and the last one: where each starts
        // and what it asks to move by.
        let moves = MOVES.as_flattened();
        let ways = [&moves[10], &moves[16], &moves[47]];
        let ways = ways.map(|tried| (tried.start, sub(tried.end, tried.start)));
        let rise = ([-4843.0, 2202.0, -4843.0], [888.0, -1608.0, 888.0]);
        let level = ([5824.0, -10.0, -3578.0], [-825.0, -784.0, 1125.0]);
        let last = ([6750.0, -10.0, 1077.0], [-1192.0, -784.0, -724.0]);
        assert_eq!(ways, [rise, level, last]);
        // A hit is a floor where its direction is more than 30 degrees above level.
        assert!(moves.iter().all(|tried| tried.entry[1] < -0.5));
    }

    #[test]
    fn a_wall_is_swept_from_beside_it() {
        // An upright wall on 12 moves, whichever way it looks: on a rise at 45 and at 67.5
        // degrees from head on, and not head on.
        let walls = [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
        ];
        assert_eq!(walls.map(|looks| swept(looks).count_ones()), [12; 4]);
        assert_eq!(swept([16384.0, 0.0, 0.0]) & 0xFFFF, 0b0110_0000_0000_1100);
        let starts = Vec::from_iter(starts(0b1100));
        assert_eq!(starts, [[4843.0, 2202.0, 4843.0], [2621.0, 2202.0, 6328.0]]);
        // A wall that looks down by 60 degrees or more on none: the game takes no corner
        // of such a wall for a floor.
        assert_eq!(swept([0.5, 0.866, 0.0]), 0);
        // The first rise, which starts 6,850 units from the corner and ends 5,594 from it,
        // with the sphere's middle that far in front of a wall at its start or at its end.
        let rise = |ahead: f64, of: f64| {
            let cosine = ahead / of;
            swept([cosine, 0.0, (1.0 - cosine * cosine).sqrt()]) & 1
        };
        assert_eq!([1743.9, 1744.1].map(|ahead| rise(ahead, 6850.0)), [0, 1]);
        assert_eq!([4255.9, 4256.1].map(|ahead| rise(ahead, 5594.0)), [1, 0]);
    }
}
