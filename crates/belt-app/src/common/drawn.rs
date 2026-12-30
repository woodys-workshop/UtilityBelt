//! The instances of the scene that a frame draws where the game does not walk through its
//! portals: the game's scan of the grid cells around the camera, repeated on the frame's
//! read for the readout `Drawn object count`.

use crate::memory::Memory;
use crate::model::{Model, integer};
use crate::scene::{UNREADABLE, bits};
use crate::world::Fields;

/// The level files that the game draws with both layers open to the camera's far plane
/// and with 30 cells: Slime Time and Toy Barn Encounter.
const OPEN: [i32; 2] = [3, 9];
/// Level file 2, Andy's Neighborhood, where the game scans the grid while the camera is
/// above a height, in units: the first one while the drawn sector is 3, else the second.
const NEIGHBORHOOD: (i32, [i32; 2]) = (2, [-104_000, -74_000]);
/// The most bytes that the scan reads of a table of the scene, eight times the instances
/// of the largest layer of a level. A header that names more is not a scene's.
const MOST: u32 = 1 << 20;

/// The address and the header of a scene, and the radius of each of its shapes.
type Shapes = Option<(u32, Vec<u8>, Vec<f32>)>;

/// The reader of the scan. It keeps the radii of the scene that is loaded.
pub struct Scan {
    /// `NGNLoader::g_ngnImage`, the level file, the current and the drawn sector, and the Y
    /// of the camera.
    globals: [(u32, u32); 5],
    /// The depths of the far layer's far and near plane and of the near layer's, where the
    /// far layer starts and where the near layer ends, and the squared distances inside
    /// which the near layer and outside which the far layer is drawn.
    cuts: [(u32, u32); 8],
    /// Whether the game draws the far layer and the near layer.
    layers: [(u32, u32); 2],
    /// The camera that the level's picture is made with, and of it the rows of its matrix
    /// without their last number, which are its three axes and its position, the angle
    /// of its view upward and the height of the picture over its width.
    camera: (u32, u32),
    view: Fields<14>,
    /// Of the scene's header and of an instance: what the scan reads.
    image: Fields<15>,
    instance: Fields<10>,
    /// Where a primitive has the radius of its bounding sphere, and the bit `hidden` of an
    /// instance's flags.
    radius: u32,
    hidden: i32,
    shapes: Shapes,
}

impl Scan {
    /// Resolves the names that the scan needs. The error names the one that is missing.
    pub fn new(model: &Model) -> Result<Self, String> {
        let range = |place: &str| model.range(place);
        let camera = |name: &str| range(&format!("Nu3D::Camera::{name}"));
        let instance = "Nu3D::Link::DynamicScaler";
        let radius = Fields::new(model, "Nu3D::Primitive", [".boundSphereRadius"])?;
        Ok(Self {
            globals: [
                range("NGNLoader::g_ngnImage")?,
                range("Toy2::g_levelFileIndex")?,
                range("Toy2::g_curSector")?,
                range("Toy2::g_curSectorCopy1")?,
                range("Toy2::Camera::g_activeCameraTransform.pos.y")?,
            ],
            cuts: [
                camera("g_farLayerFarZ")?,
                camera("g_farLayerNearZ")?,
                camera("g_cameraFarZ")?,
                camera("g_cameraNearZ")?,
                camera("g_farLayerViewportLR")?,
                camera("g_cameraViewportTB")?,
                range("Renderer::g_nearRenderDistance")?,
                range("Renderer::g_farRenderDistance")?,
            ],
            layers: [
                camera("g_farLayerRendering")?,
                camera("g_nearLayerEnabled")?,
            ],
            camera: camera("g_secondaryCamera")?,
            image: Fields::new(
                model,
                "NGNLoader::NGNImage",
                [
                    ".primitives",
                    ".primCount",
                    ".dynamicScalers[0]",
                    ".dynamicScalers[1]",
                    ".shapeCounts[0]",
                    ".shapeCounts[1]",
                    ".spacialGrid[0]",
                    ".spacialGrid[1]",
                    ".worldMinX",
                    ".worldMinZ",
                    ".gridWidth",
                    ".gridHeight",
                    ".cellWidthInWorldUnits",
                    ".cellHeightInWorldUnits",
                    ".portalEntryCount",
                ],
            )?,
            instance: Fields::new(
                model,
                instance,
                [
                    ".cellHead",
                    ".translation.x",
                    ".translation.y",
                    ".translation.z",
                    ".shapeId",
                    ".boundsCenterWorld.x",
                    ".boundsCenterWorld.y",
                    ".boundsCenterWorld.z",
                    ".flags",
                    ".gscaleType",
                ],
            )?,
            view: Fields::new(
                model,
                "Nu3D::Camera::CameraInstance",
                [
                    ".matrix._11",
                    ".matrix._12",
                    ".matrix._13",
                    ".matrix._21",
                    ".matrix._22",
                    ".matrix._23",
                    ".matrix._31",
                    ".matrix._32",
                    ".matrix._33",
                    ".matrix._41",
                    ".matrix._42",
                    ".matrix._43",
                    ".fovRadians",
                    ".aspectHOverW",
                ],
            )?,
            radius: radius.ranges[0].start as u32,
            hidden: bits(model, instance, ".flags", &["hidden"])?,
            shapes: None,
        })
    }

    /// How many instances of the scene the frame of the last read drew by the scan of the
    /// grid, or nothing for a frame that the game drew through its portals. The reason is
    /// empty while the read does not hold what the scan needs: the next frame's does.
    ///
    /// The game scans in a level without portals, with the camera in no sector, in the
    /// two level files of `OPEN`, and high above Andy's Neighborhood (the decompilation,
    /// `Toy2::RenderGame` and `Nu3D::Scene::RenderWorldGeometry`). The scan draws an
    /// instance that is not hidden, whose cell is among those around the camera's, whose
    /// centre is inside the near distance or outside the far distance of its layer, and
    /// whose bounding sphere reaches into the camera's view between the cuts of its layer.
    pub fn drawn(&mut self, memory: &Memory) -> Result<Option<u32>, String> {
        let get = |(address, length): (u32, u32)| memory.get(address, length);
        let whole = |range| get(range).map(|bytes| integer(bytes, true) as i32);
        let float = |bits: i32| f32::from_bits(bits as u32);
        // Every range is asked for before the first that is missing ends the frame.
        let (globals, cuts) = (self.globals.map(whole), self.cuts.map(whole));
        let (layers, camera) = (self.layers.map(whole), get(self.camera));
        let [image, file, sector, drawn_sector, height] = globals;
        let (image, file, height) = (image? as u32, file?, height?);
        let (sector, drawn_sector) = (sector?, drawn_sector?);
        // Without a scene the game draws none.
        if image == 0 {
            return Ok(Some(0));
        }
        let header = get((image, self.image.size as u32)).map_err(unreadable)?;
        let [
            primitives,
            shapes,
            near,
            far,
            near_count,
            far_count,
            grid @ ..,
            portals,
        ] = self.image.values(header);
        let [
            near_grid,
            far_grid,
            min_x,
            min_z,
            width,
            rows,
            cell_x,
            cell_z,
        ] = grid;
        // How many cells the scan goes from the camera's cell in the near and in the far
        // layer.
        let open = OPEN.contains(&file);
        let (neighborhood, heights) = NEIGHBORHOOD;
        let reach = if open {
            [30, 30]
        } else if file == neighborhood && height < heights[usize::from(drawn_sector != 3)] {
            [15, 30]
        } else if portals == 0 || sector < 0 {
            [15, 20]
        } else {
            return Ok(None);
        };
        // A table of the scene, from its address, the number of its entries and their size.
        // One without entries is not read: on the results screen of a level the header
        // behind the scene's address has no instances, no shapes and no grid.
        let table = |address: i32, count: i32, size: u32| {
            let length = (count.max(0) as u32).checked_mul(size);
            match length.filter(|length| *length <= MOST) {
                Some(0) => Ok(&[][..]),
                Some(length) => get((address as u32, length)).map_err(unreadable),
                None => Err(UNREADABLE),
            }
        };
        // The instances of a layer, which are none while the game does not draw the layer.
        let size = self.instance.size as u32;
        let [far_enabled, near_enabled] = layers;
        let instances = |address: i32, count: i32, enabled: Result<i32, _>| match enabled {
            Ok(0) => Ok(&[][..]),
            Ok(_) => table(address, count, size),
            Err(reason) => Err(reason),
        };
        let arrays = [
            instances(near, near_count, near_enabled),
            instances(far, far_count, far_enabled),
        ];
        // The table of the shapes has the address of the first primitive of each.
        let shapes = || table(primitives, shapes, 4);
        let radii = radii(
            &mut self.shapes,
            memory,
            (image, header),
            shapes,
            self.radius,
        );
        let [
            far_far,
            far_near,
            near_far,
            near_near,
            far_from,
            near_to,
            within,
            beyond,
        ] = cuts.map(|cut| cut.map(float));
        let view = self.view.values(camera?).map(float);
        let (axes, position) = ([&view[..3], &view[3..6], &view[6..9]], &view[9..12]);
        // The tangents of half the view upward and across.
        let top = (view[12] * 0.5).tan();
        let side = top / view[13];
        // The camera's cell: the game cuts the quotient toward zero, and draws nothing
        // from outside the grid.
        let cell = [
            (position[0] - float(min_x)) / float(cell_x),
            (position[2] - float(min_z)) / float(cell_z),
        ];
        let cell = cell.map(|cell| cell as i32);
        if !(0..width).contains(&cell[0]) || !(0..rows).contains(&cell[1]) {
            return Ok(Some(0));
        }
        // The depths between which each layer is drawn.
        let depths = match open {
            true => [(near_near?, near_far?), (far_near?, far_far?)],
            false => [
                (near_near?, near_far?.min(near_to?)),
                (far_near?.max(far_from?), far_far?),
            ],
        };
        let (within, beyond, radii) = (within?, beyond?, radii?);
        let mut drawn = 0;
        for (layer, (instances, grid)) in arrays.into_iter().zip([near_grid, far_grid]).enumerate()
        {
            let ((from, to), reach) = (depths[layer], reach[layer]);
            for instance in self.instance.rows(instances?) {
                let [
                    head,
                    x,
                    y,
                    z,
                    shape,
                    centre_x,
                    centre_y,
                    centre_z,
                    flags,
                    kind,
                ] = instance;
                // An instance outside the grid has no cell.
                let index = (head as u32).wrapping_sub(grid as u32) / 4;
                let at = [index % width as u32, index / width as u32];
                let around = |axis: usize| {
                    (cell[axis] - reach..cell[axis] + reach).contains(&(at[axis] as i32))
                };
                if kind != layer as i32
                    || flags & self.hidden != 0
                    || head == 0
                    || !around(0)
                    || !around(1)
                {
                    continue;
                }
                let centre = [(x, centre_x), (y, centre_y), (z, centre_z)];
                let offset = [0, 1, 2].map(|axis| {
                    let (place, centre) = centre[axis];
                    float(place) + float(centre) - position[axis]
                });
                let along = |axis: &[f32]| (0..3).map(|at| offset[at] * axis[at]).sum::<f32>();
                let distance = along(&offset);
                let in_distance = match layer {
                    0 => distance < within,
                    _ => distance > beyond,
                };
                // How far the centre is outside each plane of the view: the two cuts, the
                // sides, and top and bottom. A shape without a primitive is not drawn.
                let radius = radii.get(shape as usize).copied().unwrap_or(f32::NAN);
                let [across, upward, depth] = axes.map(along);
                let outside = [
                    from - depth,
                    depth - to,
                    (across.abs() - side * depth) / side.hypot(1.0),
                    (upward.abs() - top * depth) / top.hypot(1.0),
                ];
                if in_distance && outside.iter().all(|&plane| plane <= radius) {
                    drawn += 1;
                }
            }
        }
        Ok(Some(drawn))
    }
}

/// Why the scan has no part of the scene: nothing while the part is on its way, and else the
/// reason of the Map panel, as for a memory dump without the scene.
fn unreadable(reason: &str) -> &'static str {
    match reason {
        "" => "",
        _ => UNREADABLE,
    }
}

/// The radius of the bounding sphere of each shape of a scene, by the number of the shape.
/// They are read once for a scene, which is another one when its address or its header has
/// changed. The reason is empty while the read does not hold them.
fn radii<'a, 'b>(
    shapes: &'a mut Shapes,
    memory: &'b Memory,
    (image, header): (u32, &[u8]),
    table: impl FnOnce() -> Result<&'b [u8], &'b str>,
    radius: u32,
) -> Result<&'a [f32], String> {
    let same = |(address, bytes, _): &(u32, Vec<u8>, Vec<f32>)| {
        (*address, bytes.as_slice()) == (image, header)
    };
    if !shapes.as_ref().is_some_and(same) {
        // A shape without a primitive has no radius.
        let radius = |pointer: &[u8; 4]| match u32::from_le_bytes(*pointer) {
            0 => Ok(f32::NAN),
            primitive => {
                let bytes = memory.get(primitive.wrapping_add(radius), 4);
                Ok(f32::from_bits(
                    integer(bytes.map_err(unreadable)?, false) as u32
                ))
            }
        };
        // Every radius is asked for before the first that is missing ends the frame.
        let radii = Vec::from_iter(table()?.as_chunks().0.iter().map(radius));
        let radii = radii.into_iter().collect::<Result<_, &str>>()?;
        *shapes = Some((image, header.to_vec(), radii));
    }
    Ok(shapes.as_ref().map_or(&[], |(.., radii)| radii))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::tests::Game;
    use crate::model::tests::us;

    /// Writes a number of four bytes, or the bits of a float.
    fn write(game: &mut Game, address: u32, number: i32) {
        game.write(address, &number.to_le_bytes());
    }

    /// What the scan counts, once the reads hold what it asks for: the globals, the
    /// header, the instances with the table of the shapes, and the radii. The scan sends
    /// the game nothing but its reads.
    fn counted(game: &mut Game, scan: &mut Scan) -> Result<Option<u32>, String> {
        let drawn = Memory::default().until(game, |memory| scan.drawn(memory));
        assert!(game.sent.is_empty());
        drawn.map_err(|reason| reason.to_string())
    }

    // Where the parts of the scene are. The primitive of shape 2 is at PRIMITIVES + 0x200.
    const IMAGE: u32 = 0x0200_0000;
    const NEAR: u32 = 0x0210_0000;
    const FAR: u32 = 0x0220_0000;
    const NEAR_GRID: u32 = 0x0230_0000;
    const FAR_GRID: u32 = 0x0240_0000;
    const TABLE: u32 = 0x0250_0000;
    const PRIMITIVES: u32 = 0x0260_0000;
    /// The camera: in the first cell of a grid of 20 by 20 cells of 1,000 world units,
    /// which starts at -1,000 on both axes.
    const CAMERA: [f32; 3] = [-500.0, 0.0, -500.0];
    /// The radii of the shapes 0 to 3.
    const RADII: [f32; 4] = [10.0, 100.0, 2000.0, 13000.0];

    fn bits(number: f32) -> i32 {
        number.to_bits() as i32
    }

    /// A scan, and a game in a level without portals. The camera looks along +Z with a
    /// view that is as high as deep and twice as wide. The near layer is drawn from a depth
    /// of 50 to 12,000 and the far layer from 10,000 to 48,000. An instance is given as its
    /// place from the camera, its shape, and what else it has: `h` for hidden, `c` for no
    /// cell, `l` for the other layer.
    fn level() -> (Scan, Game) {
        let (scan, mut game) = (Scan::new(&us()).unwrap(), Game::default());
        let near = [
            // In front of the camera, and behind it.
            ([0.0, 0.0, 500.0], 0, ""),
            ([0.0, 0.0, -40.0], 0, ""),
            // 13 outside the right side of the view, which a radius of 100 reaches. 14 above it.
            ([1030.0, 0.0, 500.0], 0, ""),
            ([1030.0, 0.0, 500.0], 1, ""),
            ([0.0, -520.0, 500.0], 0, ""),
            // Hidden, in no cell, and of the other layer.
            ([0.0, 0.0, 600.0], 0, "h"),
            ([0.0, 0.0, 700.0], 0, "c"),
            ([0.0, 0.0, 800.0], 0, "l"),
            // In column 15, which the 15 cells of the near layer do not reach, and in 14.
            ([14600.0, 0.0, 8000.0], 0, ""),
            ([13600.0, 0.0, 8000.0], 0, ""),
            // 50 behind the end of the near layer, and 5.
            ([0.0, 0.0, 12050.0], 0, ""),
            ([0.0, 0.0, 12005.0], 0, ""),
            // 21,400 from the camera, where the near layer is drawn within 20,000.
            ([14000.0, 11000.0, 11900.0], 0, ""),
        ];
        let far = [
            // 2,000 and 1,000 before the start of the far layer.
            ([14600.0, 0.0, 8000.0], 2, ""),
            ([0.0, 0.0, 9000.0], 0, ""),
            // 900 and 1,100 from the camera, where the far layer is drawn beyond 1,000.
            ([0.0, 0.0, 900.0], 3, ""),
            ([0.0, 0.0, 1100.0], 3, ""),
        ];
        let globals = [IMAGE as i32, 14, 0, 0, 0];
        for ((address, _), number) in scan.globals.iter().zip(globals) {
            write(&mut game, *address, number);
        }
        let cuts = [48000.0, 40.0, 48000.0, 50.0, 10000.0, 12000.0, 4e8, 1e6];
        for ((address, _), cut) in scan.cuts.iter().zip(cuts) {
            write(&mut game, *address, bits(cut));
        }
        for (address, _) in scan.layers {
            write(&mut game, address, 1);
        }
        let [x, y, z] = CAMERA.map(bits);
        let (one, zero) = (bits(1.0), 0);
        let view = [
            one,
            zero,
            zero,
            zero,
            one,
            zero,
            zero,
            zero,
            one,
            x,
            y,
            z,
            bits(std::f32::consts::FRAC_PI_2),
            bits(0.5),
        ];
        game.put(scan.camera.0, &scan.view, view);
        let header = [
            TABLE as i32,
            RADII.len() as i32,
            NEAR as i32,
            FAR as i32,
            near.len() as i32,
            far.len() as i32,
            NEAR_GRID as i32,
            FAR_GRID as i32,
            bits(-1000.0),
            bits(-1000.0),
            20,
            20,
            bits(1000.0),
            bits(1000.0),
            0,
        ];
        game.put(IMAGE, &scan.image, header);
        for (shape, radius) in RADII.into_iter().enumerate() {
            let primitive = PRIMITIVES + 0x100 * shape as u32;
            write(&mut game, TABLE + 4 * shape as u32, primitive as i32);
            write(&mut game, primitive + scan.radius, bits(radius));
        }
        let layers = [(NEAR, NEAR_GRID, &near[..]), (FAR, FAR_GRID, &far[..])];
        for (layer, (array, grid, instances)) in layers.into_iter().enumerate() {
            for (at, (place, shape, other)) in instances.iter().enumerate() {
                // Half of the place is the instance's and half the centre of its sphere.
                let half = [0, 1, 2].map(|axis| (place[axis] + CAMERA[axis]) / 2.0);
                let cell = [half[0], half[2]].map(|half| (2.0 * half + 1000.0) as u32 / 1000);
                let head = match other.contains('c') {
                    true => 0,
                    false => grid + 4 * (cell[1] * 20 + cell[0]),
                };
                let [x, y, z] = half.map(bits);
                let hidden = if other.contains('h') { scan.hidden } else { 0 };
                let kind = (layer != 0) != other.contains('l');
                let instance = [head as i32, x, y, z, *shape, x, y, z, hidden, kind.into()];
                let address = array + (at * scan.instance.size) as u32;
                game.put(address, &scan.instance, instance);
            }
        }
        (scan, game)
    }

    #[test]
    fn the_scan_of_the_grid() {
        let (mut scan, mut game) = level();
        // Four instances of the near layer and two of the far layer. The scan asks for every
        // range that it can name before the first that is missing ends its frame: four reads.
        assert_eq!(counted(&mut game, &mut scan), Ok(Some(6)));
        assert_eq!(game.reads.len(), 4);
        // A layer that the game does not draw.
        let [(far, _), (near, _)] = scan.layers;
        write(&mut game, far, 0);
        assert_eq!(counted(&mut game, &mut scan), Ok(Some(4)));
        write(&mut game, far, 1);
        write(&mut game, near, 0);
        assert_eq!(counted(&mut game, &mut scan), Ok(Some(2)));
        write(&mut game, near, 1);

        // With portals the game walks through them, unless the camera is in no sector.
        let portals = IMAGE + scan.image.ranges[14].start as u32;
        let [
            (pointer, _),
            (file, _),
            (sector, _),
            (drawn_sector, _),
            (height, _),
        ] = scan.globals;
        write(&mut game, portals, 3);
        write(&mut game, sector, 1);
        assert_eq!(counted(&mut game, &mut scan), Ok(None));
        write(&mut game, sector, -1);
        assert_eq!(counted(&mut game, &mut scan), Ok(Some(6)));
        // Andy's Neighborhood is scanned from above a height, which is another one while
        // the drawn sector is 3.
        write(&mut game, sector, 1);
        write(&mut game, file, 2);
        for (drawn, limit) in [(1, -74_000), (3, -104_000)] {
            write(&mut game, drawn_sector, drawn);
            write(&mut game, height, limit);
            assert_eq!(counted(&mut game, &mut scan), Ok(None));
            write(&mut game, height, limit - 1);
            assert_eq!(counted(&mut game, &mut scan), Ok(Some(6)));
        }
        // Slime Time is scanned over 30 cells, and its layers are open: the near layer
        // has its instances in column 15 and behind 12,000, and the far layer the one
        // before 10,000.
        write(&mut game, file, 3);
        assert_eq!(counted(&mut game, &mut scan), Ok(Some(9)));
        write(&mut game, file, 14);
        write(&mut game, sector, -1);

        // The radii are those of the scene: they are read again for another header. With
        // a radius of 100, shape 0 reaches into the view from behind the camera, from
        // beside it, from above it and from behind the end of the near layer.
        write(&mut game, PRIMITIVES + scan.radius, bits(100.0));
        assert_eq!(counted(&mut game, &mut scan), Ok(Some(6)));
        write(&mut game, portals, 0);
        assert_eq!(counted(&mut game, &mut scan), Ok(Some(10)));

        // A scene that the read does not hold, as a memory dump without it.
        write(&mut game, pointer, 0x0300_0000);
        assert_eq!(counted(&mut game, &mut scan), Err(UNREADABLE.into()));
        write(&mut game, pointer, IMAGE as i32);

        // Nothing is drawn from outside the grid, and nothing without a scene.
        let x = scan.camera.0 + scan.view.ranges[9].start as u32;
        write(&mut game, x, bits(-2500.0));
        assert_eq!(counted(&mut game, &mut scan), Ok(Some(0)));
        write(&mut game, pointer, 0);
        assert_eq!(counted(&mut game, &mut scan), Ok(Some(0)));
        // A header without instances, shapes and a grid, as the results screen of a level
        // has behind the scene's address: nothing of it is read, and nothing is drawn.
        write(&mut game, pointer, IMAGE as i32);
        write(&mut game, x, bits(CAMERA[0]));
        game.put(IMAGE, &scan.image, [0; 15]);
        assert_eq!(counted(&mut game, &mut scan), Ok(Some(0)));
    }
}
