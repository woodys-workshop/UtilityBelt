//! The collision view: what Buzz collides with, drawn in the game's picture in the place
//! of what the game draws there, or over it. Each part of the view makes [`Shapes`] in the
//! game's world, from the bytes that the agent's feature module reads in a frame or, for
//! the [`hazards`], in an update, and the module has the game draw them.
//!
//! The level is [`level::Faces`]: the faces of the collision meshes, the infinite walls,
//! the [`holds`], which are the volumes of what Buzz can hold on to, the [`fluids`] and
//! the air [`streams`]. The [`volumes`] are the bodies of the actors, Buzz's sphere with
//! the cross at his chest, the spheres of the pickups, and the volumes of the particles
//! that the game tests against Buzz. The [`hazards`] are the scenery: what the game's
//! code tests against Buzz's position by itself, with the cross at that point.

pub mod fluids;
pub mod hazards;
pub mod holds;
pub mod level;
pub mod streams;
pub mod volumes;

use std::collections::TryReserveError;

/// The bytes of the number that tells whether the game renders in software,
/// `Renderer::g_isSoftwareRendering`. The view draws nothing while it is not 0.
pub const SOFTWARE: usize = 4;

/// A vertex as the game's drawing device takes it: a place in world units, of which one
/// is 32 units, and a color as alpha, red, green and blue from the highest byte down.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Vertex {
    pub position: [f32; 3],
    pub color: u32,
}

/// The format of a [`Vertex`] for Direct3D: `D3DFVF_XYZ | D3DFVF_DIFFUSE`.
pub const FORMAT: u32 = 0x042;

/// What the game draws for a part of the view: triangles, three vertices each, and lines,
/// two vertices each.
#[derive(Default)]
pub struct Shapes {
    pub triangles: Vec<Vertex>,
    pub lines: Vec<Vertex>,
}

impl Shapes {
    pub fn clear(&mut self) {
        self.triangles.clear();
        self.lines.clear();
    }

    /// Adds a triangle of one color.
    pub fn triangle(&mut self, corners: [[f32; 3]; 3], color: u32) -> Result<(), TryReserveError> {
        self.triangles.try_reserve(corners.len())?;
        let vertices = corners.map(|position| Vertex { position, color });
        self.triangles.extend(vertices);
        Ok(())
    }

    /// Adds a line of one color.
    pub fn line(&mut self, ends: [[f32; 3]; 2], color: u32) -> Result<(), TryReserveError> {
        self.lines.try_reserve(ends.len())?;
        self.lines
            .extend(ends.map(|position| Vertex { position, color }));
        Ok(())
    }
}

/// The color of a vertex: red, green and blue, each darkened by a shade from 0 to 1, and
/// an alpha, which is 255 for a color that hides what is behind it.
pub fn color(rgb: [u8; 3], shade: f32, alpha: u8) -> u32 {
    let [red, green, blue] = rgb.map(|part| (f32::from(part) * shade) as u32);
    u32::from(alpha) << 24 | red.min(255) << 16 | green.min(255) << 8 | blue.min(255)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::mem::offset_of;

    use belt_data::{Primitive, TypeRef};

    use super::*;
    pub use crate::shadow_boxes::tests::random;

    /// The places of some vertices, and their colors.
    pub fn positions(vertices: &[Vertex]) -> Vec<[f32; 3]> {
        Vec::from_iter(vertices.iter().map(|vertex| vertex.position))
    }

    pub fn colors(vertices: &[Vertex]) -> Vec<u32> {
        Vec::from_iter(vertices.iter().map(|vertex| vertex.color))
    }

    /// The least and the most of the places of some vertices along X, Y and Z.
    pub fn extent(vertices: &[Vertex]) -> [[f32; 2]; 3] {
        [0, 1, 2].map(|axis| {
            let along = vertices.iter().map(|vertex| vertex.position[axis]);
            along.fold([f32::MAX, f32::MIN], |[low, high], at| {
                [low.min(at), high.max(at)]
            })
        })
    }

    /// A record of a level with a count and these points.
    pub fn record(count: u16, points: &[[i32; 3]]) -> Vec<u8> {
        let header = [count, 60].map(u16::to_le_bytes);
        let points = points.as_flattened().iter();
        let points = Vec::from_iter(points.flat_map(|part| part.to_le_bytes()));
        [header.as_flattened(), &points].concat()
    }

    /// A number of a damaged record: one that a part of the view tests for, one of 20
    /// bits around 0, or any.
    pub fn damaged_number(random: &impl Fn(usize) -> usize) -> i32 {
        let tested = [0, 1, 3, 33, 4096, 6144, i32::MAX, i32::MIN, -1, 0x4000];
        match random(3) {
            0 => tested[random(tested.len())],
            1 => random(1 << 20) as i32 - (1 << 19),
            _ => random(usize::MAX) as i32,
        }
    }

    /// A damaged record: up to eight points of such numbers behind a count of up to 11,
    /// cut off anywhere.
    pub fn damaged_record(random: &impl Fn(usize) -> usize) -> Vec<u8> {
        let point = |_| [(); 3].map(|()| damaged_number(random));
        let points = Vec::from_iter((0..random(9)).map(point));
        let mut record = record(random(12) as u16, &points);
        record.truncate(random(2 * record.len() + 1));
        record
    }

    /// Where the game of a test has its table of the records, the address of the record
    /// of the swings in it, and the records.
    const TABLE: u32 = 0x0055_9C70;
    pub const SWINGS_AT: u32 = TABLE + 4 * holds::SWINGS;
    const RECORDS: u32 = 0x005D_4000;

    /// The memory of a game whose records of these types have these bytes, as addresses
    /// with bytes: its table of the records, where a type without a record has 0, and
    /// the records.
    pub fn memory(records: &[(u32, Vec<u8>)]) -> Vec<(u32, Vec<u8>)> {
        let mut table = [0_u32; 63];
        for (kind, _) in records {
            table[*kind as usize] = RECORDS + 0x1000 * kind;
        }
        let table = Vec::from_iter(table.iter().flat_map(|entry| entry.to_le_bytes()));
        let records = records.iter();
        let records = records.map(|(kind, bytes)| (RECORDS + 0x1000 * kind, bytes.clone()));
        [(TABLE, table)].into_iter().chain(records).collect()
    }

    /// Copies the memory of a game that has these bytes at these addresses, and nothing
    /// else.
    pub fn reader(memory: &[(u32, Vec<u8>)]) -> impl Fn(u32, &mut [u8]) -> bool + '_ {
        move |address, bytes| {
            let found = memory.iter().find_map(|(at, held)| {
                held.get(address.checked_sub(*at)? as usize..)?
                    .get(..bytes.len())
            });
            found.is_some_and(|found| {
                bytes.copy_from_slice(found);
                true
            })
        }
    }

    #[test]
    fn a_vertex_is_a_place_and_a_color() {
        // As Direct3D reads the format: three floats and the color, without padding.
        let offsets = (offset_of!(Vertex, position), offset_of!(Vertex, color));
        assert_eq!((offsets, size_of::<Vertex>()), ((0, 12), 16));
    }

    #[test]
    fn a_color_has_its_shade_and_its_alpha() {
        assert_eq!(color([255, 128, 0], 1.0, 255), 0xFFFF_8000);
        assert_eq!(color([200, 100, 50], 0.5, 0x50), 0x5064_3219);
        // A shade outside its range gives a color all the same.
        assert_eq!(color([200, 100, 50], 2.0, 0), 0x00FF_C864);
        assert_eq!(color([200, 100, 50], -1.0, 1), 0x0100_0000);
        assert_eq!(color([200, 100, 50], f32::NAN, 1), 0x0100_0000);
    }

    #[test]
    fn layouts_of_the_type_table() {
        let table = belt_data::type_table();
        for symbols in belt_data::symbol_tables() {
            let software = symbols.symbols["Renderer::g_isSoftwareRendering"]
                .ty
                .as_ref();
            assert_eq!(software, Some(&TypeRef::Primitive(Primitive::I32)));
            assert_eq!(table.size_of(software.unwrap()) as usize, SOFTWARE);
        }
    }
}
