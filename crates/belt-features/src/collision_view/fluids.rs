//! The fluids in the collision view: the sand, the cement, the balls and the water in
//! which Buzz is slow. The game has a fluid as a type and the height of its surface, which
//! the code of a level sets in every update by where Buzz is, and gives him the flag of a
//! fluid while his position is below a height: the point at his feet. The view draws that
//! height as a sheet, where the level's code has the fluid.

use std::collections::TryReserveError;

use super::level::SPAN;
use super::{Shapes, color};

/// The type of water, `Toy2::Buzz::g_currentFluidType`: Buzz is in it from `DEEP` units
/// below its surface on. In a fluid of another type he is from the surface on.
const WATER: i32 = 1;
const DEEP: i32 = 0x2000;

/// For a fluid that the level's code sets at every X or Z.
const ANY: [i32; 2] = [i32::MIN, i32::MAX];

/// A fluid as the code of a level has it: the level file, the type, the height of the
/// surface, and the bounds of Buzz's X and of his Z between which the code sets the fluid,
/// all in units.
type Fluid = (i32, i32, i32, [i32; 2], [i32; 2]);

/// The fluids of the levels.
const FLUIDS: [Fluid; 6] = [
    // Andy's Neighborhood: the sand pit, and the pool.
    (2, 2, 6144, [-149_248, i32::MAX], ANY),
    (2, WATER, 17_408, [i32::MIN, -149_248], ANY),
    // Construction Yard: the wet cement.
    (4, 2, -31_352, [-378_881, 90_015], [-538_392, -69_160]),
    // Alleys and Gullies: the water of the gullies, and beside it a surface that is
    // below the plane where Buzz dies.
    (5, WATER, 0x1_0000, ANY, [i32::MIN, 996_000]),
    (5, WATER, 0x7_0000, ANY, [996_000, i32::MAX]),
    // Al's Space Land: the ball pit.
    (8, 3, -33_280, [209_422, 366_094], [158_154, 302_474]),
];

/// The water of Al's Penthouse rises and falls: the level's code has a height of its
/// own, `Toy2::AlsPenthouse::g_waterLevel`, and no water while that is 0. The surface is
/// that height plus `BATH`, at every X and Z.
const PENTHOUSE: i32 = 11;
const BATH: i32 = 0x2_EA18;

/// Red, green and blue of a fluid, and how much its one sheet covers of what is behind
/// it, of 255.
const FLUID: [u8; 3] = [40, 40, 240];
const COVER: u8 = 0x80;

/// Adds the fluids of a level to the shapes of a frame: for each a sheet at the height
/// below which Buzz is in it, between the bounds of the level's code and no farther from
/// the camera than a picture shows, with a line along each of its sides. `water` is the
/// height of the water in the code of Al's Penthouse.
pub fn add(
    shapes: &mut Shapes,
    file: i32,
    [eye_x, _, eye_z]: [f32; 3],
    water: Option<i32>,
) -> Result<(), TryReserveError> {
    let fixed = FLUIDS.into_iter().filter(|(level, ..)| *level == file);
    let fixed = fixed.map(|(_, kind, surface, x, z)| (kind, surface, x, z));
    let bath = water.filter(|water| file == PENTHOUSE && *water != 0);
    let bath = bath.map(|water| (WATER, water.wrapping_add(BATH), ANY, ANY));
    // The bounds on an axis in world units, and no farther from the camera than `SPAN`.
    let span = |[low, high]: [i32; 2], eye: f32| {
        let (low, high) = (low as f32 / 32.0, high as f32 / 32.0);
        [low.max(eye - SPAN), high.min(eye + SPAN)]
    };
    for (kind, surface, x, z) in fixed.chain(bath) {
        let deep = if kind == WATER { DEEP } else { 0 };
        let y = surface.wrapping_add(deep) as f32 / 32.0;
        let ([x1, x2], [z1, z2]) = (span(x, eye_x), span(z, eye_z));
        if x1 < x2 && z1 < z2 {
            let corners = [[x1, y, z1], [x2, y, z1], [x2, y, z2], [x1, y, z2]];
            let [a, b, c, d] = corners;
            shapes.triangle([a, b, d], color(FLUID, 1.0, COVER))?;
            shapes.triangle([c, d, b], color(FLUID, 1.0, COVER))?;
            for (from, to) in corners.into_iter().zip(corners.into_iter().cycle().skip(1)) {
                shapes.line([from, to], color(FLUID, 1.0, 255))?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use belt_data::{Primitive, TypeRef};

    use super::super::tests::extent;
    use super::*;

    /// The sheets of a level for a camera: each as its bounds on X, its height and its
    /// bounds on Z, from its two triangles.
    fn sheets(file: i32, eye: [f32; 3], water: Option<i32>) -> Vec<([f32; 2], f32, [f32; 2])> {
        let mut shapes = Shapes::default();
        add(&mut shapes, file, eye, water).unwrap();
        assert_eq!(shapes.lines.len(), shapes.triangles.len() / 6 * 8);
        let face = color(FLUID, 1.0, COVER);
        assert!(shapes.triangles.iter().all(|vertex| vertex.color == face));
        let edge = color(FLUID, 1.0, 255);
        assert!(shapes.lines.iter().all(|vertex| vertex.color == edge));
        let sheets = shapes.triangles.chunks(6).map(|sheet| {
            let [x, [y, level], z] = extent(sheet);
            assert_eq!(y, level);
            (x, y, z)
        });
        sheets.collect()
    }

    #[test]
    fn a_fluid_is_a_sheet_where_the_level_s_code_has_it() {
        let far = |eye: f32| [eye - SPAN, eye + SPAN];
        let world = |units: [i32; 2]| units.map(|units| units as f32 / 32.0);
        // The cement of Construction Yard has four sides and its sheet at the surface,
        // 979.75 world units above the level's origin.
        let (x, z) = (world([-378_881, 90_015]), world([-538_392, -69_160]));
        assert_eq!(sheets(4, [0.0; 3], None), [(x, -979.75, z)]);
        // So have the balls of Al's Space Land, wherever the camera is.
        let (x, z) = (world([209_422, 366_094]), world([158_154, 302_474]));
        let eye = [9000.0, 375_000.0, -20_000.0];
        assert_eq!(sheets(8, eye, None), [(x, -1040.0, z)]);
        // Andy's Neighborhood has sand on one side of an X and water on the other. Buzz
        // is in water from 256 world units below its surface on.
        let eye = [500.0, -300.0, 70.0];
        let sand = ([-4664.0, 500.0 + SPAN], 192.0, far(70.0));
        let pool = ([500.0 - SPAN, -4664.0], 544.0 + 256.0, far(70.0));
        assert_eq!(sheets(2, eye, None), [sand, pool]);
        // Alleys and Gullies has its water up to a Z, and a surface far below behind it.
        let water = (far(0.0), 2048.0 + 256.0, [-SPAN, 31_125.0]);
        let below = (far(0.0), 14_336.0 + 256.0, [31_125.0, SPAN]);
        assert_eq!(sheets(5, [0.0; 3], None), [water, below]);
        // A sheet that is farther from the camera than a picture shows is left out.
        assert_eq!(sheets(5, [0.0, 0.0, -110_000.0], None).len(), 1);
        assert_eq!(sheets(4, [150_000.0, 0.0, 0.0], None), []);
        // The other levels have none, whatever the code of Al's Penthouse holds.
        for file in [1, 3, 6, 7, 9, 10, 12, 13, 14, 15, 0, 16, -1] {
            assert_eq!(sheets(file, [0.0; 3], Some(-32_000)), [], "{file}");
        }
    }

    #[test]
    fn the_water_of_al_s_penthouse_has_its_height_in_the_level_s_code() {
        let everywhere = [-SPAN, SPAN];
        // The surface is 191,000 units plus the level's height, and Buzz is in the water
        // from 8,192 units below it on.
        let at = |water: i32| {
            (
                everywhere,
                (191_000 + water + 8192) as f32 / 32.0,
                everywhere,
            )
        };
        for water in [-64, -16_000, -95_999] {
            assert_eq!(sheets(11, [0.0; 3], Some(water)), [at(water)], "{water}");
        }
        // No water while the height is 0, and none where it cannot be read.
        assert_eq!(sheets(11, [0.0; 3], Some(0)), []);
        assert_eq!(sheets(11, [0.0; 3], None), []);
        // Whatever the game holds there.
        for water in [i32::MIN, i32::MAX, 1] {
            assert_eq!(sheets(11, [f32::NAN, 0.0, 1.0e30], Some(water)).len(), 0);
            assert_eq!(sheets(11, [0.0; 3], Some(water)).len(), 1);
        }
    }

    #[test]
    fn layouts_of_the_type_table() {
        // The height of the water is a number of 32 bits in every executable.
        for symbols in belt_data::symbol_tables() {
            let water = symbols.symbols["Toy2::AlsPenthouse::g_waterLevel"]
                .ty
                .as_ref();
            assert_eq!(water, Some(&TypeRef::Primitive(Primitive::I32)));
        }
    }
}
