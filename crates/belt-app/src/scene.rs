//! The drawn scene of the level that is played: the meshes and the textures that the game
//! holds on its heap behind `NGNLoader::g_ngnImage`, fetched over several frames and decoded
//! for the map.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::ops::Range;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};

use crate::cli;
use crate::link::{self, Link};
use crate::memory::Memory;
use crate::model::{Model, integer};
use crate::world::{Fields, Kind, Level, READING};

/// The side of every texture of a scene, in pixels.
pub const TEXTURE_SIDE: u32 = 256;
/// In place of a texture, for a vertex that has none: its colour alone is drawn.
pub const NO_TEXTURE: u32 = u32::MAX;

/// A fetch reads at most this many bytes, which one message holds beside what the other
/// panels read, in at most this many rounds. The largest level takes 5 MB and 34 rounds.
const LIMIT: u64 = 12 << 20;
const ROUNDS: u32 = 100;
/// The tile of the coin's sheet that shows the coin from the front.
const COIN_TILE: usize = 4;
/// The roofs that the map opens: what it leaves out of a level while the game's current
/// sector, `Toy2::g_curSector`, is a given one, so that a view from above looks in. A line
/// has the level file, the sector, and the lowest and the highest corner of a box in world
/// units: the roof is the triangles inside the box that no link moves.
const ROOFS: &[(i32, i32, [i32; 3], [i32; 3])] = &[
    // Construction Yard: the roof of the shed, while the game's camera is inside.
    (4, 2, [1000, -7600, 12000], [13000, -7400, 20000]),
];

/// Why a fetch has failed. While one is under way, the reason is that of the level state:
/// `Reading the level`.
pub const UNREADABLE: &str = "The drawn scene cannot be read";
const CHANGED: &str = "The drawn scene changed while it was read";
const TOO_LARGE: &str = "The drawn scene is larger than the map reads";
const NO_SHAPE: &str = "The drawn scene has an instance without a shape";
const NO_END: &str = "The drawn scene has a chain of primitives that does not end";
const NO_ENTRY: &str = "The drawn scene names an entry outside a table of the game";
const NOT_LOADED: &str = "The drawn scene names a texture that is not loaded";
const OTHER_SIZE: &str = "The drawn scene has a texture that is not 256 by 256 pixels";
const NO_VERTEX: &str = "The drawn scene has a triangle outside its vertices";
const NO_SHEET: &str = "The sheet of the coin names no texture";

/// A matrix, row by row as the game holds it: a point times the matrix, as a row vector, is
/// where the matrix puts the point.
pub type Matrix = [[f32; 4]; 4];
/// The matrix of what is where its vertices have it.
pub const IDENTITY: Matrix = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// The near layer of the drawn scene, as the map draws it. Places are in world units, and Y
/// points down.
#[derive(Debug, Default, PartialEq)]
pub struct Scene {
    /// How many instances the near layer has.
    pub instances: usize,
    /// The vertices of the instances that no link moves, placed in the level, then those of
    /// each linked instance as its shape has them.
    pub vertices: Vec<Vertex>,
    /// Triangles: three places in `vertices` each.
    pub indices: Vec<u32>,
    /// How many of the indices draw what is always drawn: the instances that no link moves,
    /// without the roofs.
    pub fixed: u32,
    /// The triangles in `indices` of each instance that a link moves, such as a door, a lift
    /// or the model of a pickup, and behind these those of each roof, which its vertices
    /// have where it is.
    pub linked: Vec<Range<u32>>,
    /// For each roof, the sector in which the map leaves it out.
    pub roofs: Vec<i32>,
    /// The textures that the vertices name, and the sheet of the coin. Each has `TEXTURE_SIDE`
    /// by `TEXTURE_SIDE` pixels of red, green, blue and alpha, the top row first.
    pub textures: Vec<Vec<u8>>,
    /// The picture of a coin, in a level that has coins.
    pub coin: Option<Tile>,
}

/// A vertex, as a vertex buffer holds it.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    /// Its place in its texture, from 0 to 1.
    pub uv: [f32; 2],
    /// Red, green, blue and alpha. A pixel is the texture times this colour.
    pub colour: [u8; 4],
    /// The place of its texture in `Scene::textures`, or `NO_TEXTURE`.
    pub texture: u32,
    /// 1 if both sides of its face are drawn, 0 if only the front is.
    pub two_sided: u32,
}

/// A tile of a sprite sheet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
    /// The place of the sheet in `Scene::textures`.
    pub texture: usize,
    /// Its top left and its bottom right corner in the sheet, from 0 to 1.
    pub uv: [[f32; 2]; 2],
}

/// The fetch of the drawn scene: reads it once for each load of a level, in rounds, through
/// the read of each frame.
pub struct Fetch {
    /// The address and the size of each global.
    pointer: (u32, u32),
    materials: (u32, u32),
    textures: (u32, u32),
    sheets: (u32, u32),
    /// The fields that are read of each struct.
    image: Fields<6>,
    primitive: Fields<5>,
    header: Fields<3>,
    vertex: Fields<9>,
    instance: Fields<3>,
    material: Fields<2>,
    texture: Fields<2>,
    node: Fields<3>,
    sheet: Fields<3>,
    tile: Fields<2>,
    /// The bits of an instance that the game does not draw and of one that a link moves, and
    /// the bits of a material whose meshes have two sides, and whose meshes the map leaves out.
    hidden: i32,
    linked: i32,
    two_sided: i32,
    left_out: i32,
    state: State,
}

/// How far a fetch has come.
#[derive(Default)]
struct State {
    /// The visit of the level whose scene is read.
    visit: u32,
    /// What the scene is read with: its address and the bytes of its header. A load changes
    /// one of them.
    key: Option<(u32, Vec<u8>)>,
    /// The ranges that are read, with their bytes, and those that the next read is asked for.
    read: BTreeMap<(u32, u32), Vec<u8>>,
    asked: RefCell<BTreeSet<(u32, u32)>>,
    /// How many reads, ranges and bytes the fetch has taken.
    rounds: u32,
    ranges: u32,
    bytes: u64,
    /// The scene that the frame before decoded, which the key of this frame confirms.
    pending: Option<Scene>,
    /// The scene, and the address of each of its linked instances.
    scene: Option<Arc<Scene>>,
    moving: Vec<u32>,
    /// Why the last fetch failed, until one has the scene.
    failed: Option<&'static str>,
}

/// Why a walk of the scene ends without it.
enum Stop {
    /// It has asked for ranges that the fetch has not read.
    Asked,
    /// The scene is not one that the map draws.
    Failed(&'static str),
}

/// A primitive that the map draws: where its vertices and its indices are, the number of
/// its texture, and whether it has two sides.
struct Mesh {
    vertices: (u32, u32),
    indices: (u32, u32),
    texture: i32,
    two_sided: bool,
}

impl Fetch {
    /// Resolves the names that the fetch needs. The error names the one that is missing.
    pub fn new(model: &Model) -> Result<Self, String> {
        let image = [
            ".primitives",
            ".primCount",
            ".dynamicScalers[0]",
            ".shapeCounts[0]",
            ".textureEntries[0].textureDataIndex",
            ".textureEntries[1].textureDataIndex",
        ];
        let primitive = [
            ".listNext",
            ".materialIndex",
            ".patchVerts.vertexCount",
            ".patchVerts.data.vertices",
            ".header",
        ];
        let vertex = [
            ".position.x",
            ".position.y",
            ".position.z",
            ".coords.x",
            ".coords.y",
            ".diffuse.r",
            ".diffuse.g",
            ".diffuse.b",
            ".diffuse.a",
        ];
        let (instance, material) = ("Nu3D::Link::DynamicScaler", "Nu3D::Material");
        Ok(Self {
            pointer: model.range("NGNLoader::g_ngnImage")?,
            materials: model.range("Nu3D::g_materialFreeList")?,
            textures: model.range("NGNLoader::g_textureDataFreeList")?,
            sheets: model.range("Renderer::g_spriteSheets")?,
            image: Fields::new(model, "NGNLoader::NGNImage", image)?,
            primitive: Fields::new(model, "Nu3D::Primitive", primitive)?,
            header: Fields::new(
                model,
                "Nu3D::Primitive::Header",
                [".drawType", ".indexCount", ".indices"],
            )?,
            vertex: Fields::new(model, "Nu3D::Vertex", vertex)?,
            instance: Fields::new(
                model,
                instance,
                [".transformMatrix._11", ".shapeId", ".flags"],
            )?,
            material: Fields::new(model, material, [".texDataIndex", ".metadata"])?,
            texture: Fields::new(
                model,
                "NGNLoader::NGNTextureData",
                [".textureIndex", ".bmpDataNode"],
            )?,
            node: Fields::new(
                model,
                "Nu3D::BmpDataNode",
                [".texData", ".textureWidth", ".textureHeight"],
            )?,
            sheet: Fields::new(
                model,
                "Renderer::SpriteSheet",
                [".texIndex", ".tileWidth", ".tileHeight"],
            )?,
            tile: Fields::new(model, "Renderer::SpriteSheet::Tile", [".x", ".y"])?,
            hidden: bits(model, instance, ".flags", &["hidden"])?,
            linked: bits(model, instance, ".flags", &["linked"])?,
            two_sided: bits(model, material, ".metadata", &["two_sided"])?,
            left_out: bits(model, material, ".metadata", &["additive", "subtractive"])?,
            state: State::default(),
        })
    }

    /// Once per frame while a level is played: asks the frame's read for what the fetch
    /// needs next. Returns the scene of the level with the matrix of each of its linked
    /// instances in this frame, which is nothing while the game hides the instance, or the
    /// reason why there is no scene.
    pub fn step(
        &mut self,
        memory: &Memory,
        level: &Level,
    ) -> Result<(Arc<Scene>, Vec<Option<Matrix>>), String> {
        // A fetch is of one visit. A scene that is whole stays, also over a death, after
        // which the game plays on in it.
        if level.visit != self.state.visit {
            if self.state.scene.is_none() {
                self.restart(None);
            }
            self.state.visit = level.visit;
        }
        // The address of the scene and its header are read on every frame.
        let pointer = memory.get(self.pointer.0, self.pointer.1);
        let key = pointer.and_then(|pointer| {
            let image = integer(pointer, false) as u32;
            Ok((image, memory.get(image, self.image.size as u32)?))
        });
        let (image, header) = match key {
            Ok(key) => key,
            // The read of this frame did not hold them.
            Err("") => return Err(self.reason()),
            Err(_) => return Err(self.restart(Some(UNREADABLE))),
        };
        // A load gives the game another scene. What was read of the one before is dropped,
        // and a fetch that was not through has failed.
        let other = |key: &(u32, Vec<u8>)| (key.0, key.1.as_slice()) != (image, header);
        if self.state.key.as_ref().is_some_and(other) {
            let failed = self.state.scene.is_none().then_some(CHANGED);
            self.restart(failed);
        }
        if self.state.key.is_none() {
            self.state.key = Some((image, header.to_vec()));
            // The pointer and the header took a read each.
            (self.state.rounds, self.state.ranges) = (2, 2);
            self.state.bytes = u64::from(self.pointer.1) + header.len() as u64;
        }
        // The key of this frame was read after the last round, so the scene is whole.
        if let Some(scene) = self.state.pending.take() {
            self.state.scene = Some(Arc::new(scene));
        }
        if self.state.scene.is_none()
            && let Err(failed) = self.advance(memory, level, header)
        {
            return Err(self.restart(Some(failed)));
        }

        // The matrix of each linked instance in this frame. An instance that the read of this
        // frame does not hold is not drawn.
        let size = self.instance.size as u32;
        let instances = self.state.moving.iter();
        let matrices = instances.map(|&address| self.matrix_of(memory.get(address, size).ok()?));
        let matrices = matrices.collect();
        let scene = self.state.scene.clone().ok_or_else(|| self.reason())?;
        Ok((scene, matrices))
    }

    /// Why there is no scene.
    fn reason(&self) -> String {
        self.state.failed.unwrap_or(READING).into()
    }

    /// Drops what was read, so that a fetch starts anew. Returns the reason, which is that
    /// of a failed fetch until one has the scene.
    fn restart(&mut self, failed: Option<&'static str>) -> String {
        let visit = self.state.visit;
        self.state = State {
            visit,
            failed,
            ..State::default()
        };
        self.reason()
    }

    /// Takes the ranges that the step before asked for from the read of this frame, then
    /// asks for those of the next round, or decodes the scene when it has them all. The
    /// error is the reason why the fetch has failed.
    fn advance(
        &mut self,
        memory: &Memory,
        level: &Level,
        header: &[u8],
    ) -> Result<(), &'static str> {
        for (address, length) in self.state.asked.take() {
            match memory.last(address, length) {
                Ok(bytes) => {
                    self.state.read.insert((address, length), bytes.to_vec());
                    self.state.ranges += 1;
                    self.state.bytes += u64::from(length);
                }
                // The read did not hold the range: the walk asks for it again.
                Err("") => {}
                Err(_) => return Err(UNREADABLE),
            }
        }
        match self.walk(level, header) {
            Ok((scene, moving)) => {
                self.state.read.clear();
                (self.state.pending, self.state.moving) = (Some(scene), moving);
            }
            Err(Stop::Failed(reason)) => return Err(reason),
            Err(Stop::Asked) => {
                let asked = self.state.asked.borrow();
                let bytes = asked.iter().map(|range| u64::from(range.1)).sum::<u64>();
                if self.state.bytes + bytes > LIMIT || self.state.rounds >= ROUNDS {
                    return Err(TOO_LARGE);
                }
                for &(address, length) in asked.iter() {
                    memory.want(address, length);
                }
                self.state.rounds += 1;
            }
        }
        Ok(())
    }

    /// The bytes of a range of the scene. One that the fetch has not read is asked for.
    fn one(&self, (address, length): (u32, u32)) -> Result<&[u8], Stop> {
        // Nothing is read for an empty range, which a read may not answer.
        if length == 0 {
            return Ok(&[]);
        }
        match self.state.read.get(&(address, length)) {
            Some(bytes) => Ok(bytes),
            None => {
                self.state.asked.borrow_mut().insert((address, length));
                Err(Stop::Asked)
            }
        }
    }

    /// The bytes of each range. Every range that is not read is asked for before the first
    /// of them ends the walk.
    fn all(&self, ranges: impl IntoIterator<Item = (u32, u32)>) -> Result<Vec<&[u8]>, Stop> {
        let found = Vec::from_iter(ranges.into_iter().map(|range| self.one(range)));
        found.into_iter().collect()
    }

    /// Walks the scene with the ranges that are read. A walk that needs more of them asks
    /// for them and ends: these are the ranges of the next round. A walk that has them all
    /// returns the scene and the address of each of its linked instances.
    fn walk(&self, level: &Level, header: &[u8]) -> Result<(Scene, Vec<u32>), Stop> {
        let [heads, shapes, near, near_count, ..] = self.image.values(header);

        // The tables of the shapes and of the instances of the near layer, and for a level
        // with coins the address of their sheet.
        let mut pickups = level.pickups.iter();
        let coin = pickups.find(|pickup| pickup.kind == Kind::Coin);
        let sheet = coin.map(|coin| entry(self.sheets, 4, i32::from(coin.link)));
        let sheet = sheet.transpose()?.map(|range| self.one(range));
        let heads = self.one((heads as u32, length(shapes, 4)?));
        let table = self.one((near as u32, length(near_count, self.instance.size)?));
        let (heads, table, sheet) = (heads?, table?, sheet.transpose()?);

        let (heads, _) = heads.as_chunks();
        // Each instance of the near layer: its address, the first primitive of its shape,
        // whether a link moves it, and its bytes.
        let mut instances = Vec::new();
        for (index, bytes) in table.chunks_exact(self.instance.size).enumerate() {
            let [_, shape, flags] = self.instance.values(bytes);
            let head = usize::try_from(shape)
                .ok()
                .and_then(|shape| heads.get(shape));
            let head = u32::from_le_bytes(*head.ok_or(Stop::Failed(NO_SHAPE))?);
            let address = (near as u32).wrapping_add((index * self.instance.size) as u32);
            instances.push((address, head, flags & self.linked != 0, bytes));
        }

        // The primitives of these shapes. A shape is a chain of them, one for each of its
        // materials, and a round reads one link of every chain.
        let mut primitives = BTreeMap::new();
        let mut round = BTreeSet::from_iter(instances.iter().map(|&(_, head, ..)| head));
        round.remove(&0);
        while !round.is_empty() {
            let ranges = round.iter().map(|&at| (at, self.primitive.size as u32));
            let mut next = BTreeSet::new();
            for (&at, bytes) in round.iter().zip(self.all(ranges)?) {
                let primitive = self.primitive.values(bytes);
                primitives.insert(at, primitive);
                next.insert(primitive[0] as u32);
            }
            next.remove(&0);
            // A chain that led back to a primitive that is read would not end.
            if next.iter().any(|at| primitives.contains_key(at)) {
                return Err(Stop::Failed(NO_END));
            }
            round = next;
        }

        // The header and the material of each primitive, and the sheet of the coin.
        let headers = primitives.values().map(|&[.., header]| header as u32);
        let headers = self.all(headers.map(|header| (header, self.header.size as u32)));
        let mut ranges = BTreeMap::new();
        for &[_, material, ..] in primitives.values() {
            ranges.insert(
                material,
                entry(self.materials, self.material.size, material)?,
            );
        }
        let materials = self.all(ranges.values().copied());
        let tiles = (self.sheet.size + (COIN_TILE + 1) * self.tile.size) as u32;
        let sheet = sheet.map(|at| self.one((integer(at, false) as u32, tiles)));
        let (headers, materials, sheet) = (headers?, materials?, sheet.transpose()?);
        let materials = materials
            .into_iter()
            .map(|bytes| self.material.values(bytes));
        let materials = BTreeMap::from_iter(ranges.into_keys().zip(materials));

        // The vertices and the indices of the primitives that the map draws: the lists of
        // triangles, which leaves out the billboards, without the meshes that the game adds
        // to the picture or takes from it.
        let mut meshes = BTreeMap::new();
        for ((&at, &[_, material, count, vertices, _]), header) in primitives.iter().zip(headers) {
            let [draw_type, index_count, indices] = self.header.values(header);
            let [texture, word] = materials[&material];
            if draw_type == 0 && word & self.left_out == 0 {
                let mesh = Mesh {
                    vertices: (vertices as u32, length(count, self.vertex.size)?),
                    indices: (indices as u32, length(index_count, 2)?),
                    texture,
                    two_sided: word & self.two_sided != 0,
                };
                meshes.insert(at, mesh);
            }
        }
        let geometry = meshes.values();
        let geometry = self.all(geometry.flat_map(|mesh| [mesh.vertices, mesh.indices]));
        // The textures that these meshes name, where 0 stands for none, and that of the
        // coin. The entry of a texture in the game's table is the one before its number.
        let coin = sheet.map(|sheet| self.coin(header, sheet)).transpose()?;
        let mut numbers = BTreeSet::from_iter(meshes.values().map(|mesh| mesh.texture));
        numbers.extend(coin.map(|(number, _)| number));
        numbers.remove(&0);
        let entries = numbers.iter().map(|number| number.wrapping_sub(1));
        let entries = entries.map(|index| entry(self.textures, self.texture.size, index));
        let entries = self.all(entries.collect::<Result<Vec<_>, _>>()?);
        let (_, entries) = (geometry?, entries?);

        // The node of each texture, then its pixels.
        let mut nodes = Vec::new();
        for (&number, entry) in numbers.iter().zip(entries) {
            let [index, node] = self.texture.values(entry);
            if index != number {
                return Err(Stop::Failed(NOT_LOADED));
            }
            nodes.push((node as u32, self.node.size as u32));
        }
        let mut pixels = Vec::new();
        for node in self.all(nodes)? {
            let [data, width, height] = self.node.values(node);
            if [width, height] != [TEXTURE_SIDE as i32; 2] {
                return Err(Stop::Failed(OTHER_SIZE));
            }
            pixels.push((data as u32, 4 * TEXTURE_SIDE * TEXTURE_SIDE));
        }
        let pixels = self.all(pixels)?;

        // Everything is read. A texture has its place in the scene by its number.
        let layers = BTreeMap::from_iter(numbers.iter().copied().zip(0..));
        let mut scene = Scene {
            instances: instances.len(),
            textures: pixels.into_iter().map(rgba).collect(),
            coin: coin.map(|(number, uv)| Tile {
                texture: layers[&number] as usize,
                uv,
            }),
            ..Scene::default()
        };
        // The meshes of a shape, placed by a matrix or as the shape has them.
        let shape = |scene: &mut Scene, head: u32, matrix: Option<Matrix>| {
            let mut at = head;
            while let Some(&[next, ..]) = primitives.get(&at) {
                if let Some(mesh) = meshes.get(&at) {
                    let layer = layers.get(&mesh.texture).copied();
                    self.decode(scene, mesh, layer.unwrap_or(NO_TEXTURE), matrix)?;
                }
                at = next as u32;
            }
            Ok(())
        };
        // First the instances that no link moves, without those that the game hides.
        for &(_, head, linked, bytes) in &instances {
            if let (false, Some(matrix)) = (linked, self.matrix_of(bytes)) {
                shape(&mut scene, head, Some(matrix))?;
            }
        }
        // The triangles of the level's roofs come out of what is always drawn. A triangle
        // is of the roof whose box holds its three corners.
        let roofs = Vec::from_iter(ROOFS.iter().filter(|(file, ..)| *file == level.file));
        let inside = |place: [f32; 3], low: &[i32; 3], high: &[i32; 3]| {
            (0..3).all(|axis| low[axis] as f32 <= place[axis] && place[axis] <= high[axis] as f32)
        };
        let roof_of = |triangle: &[u32; 3]| {
            let corners = triangle.map(|corner| scene.vertices[corner as usize].position);
            let holds =
                |(_, _, low, high): &&_| corners.iter().all(|place| inside(*place, low, high));
            roofs.iter().position(holds)
        };
        let (mut drawn, mut taken) = (Vec::new(), vec![Vec::<u32>::new(); roofs.len()]);
        for triangle in scene.indices.as_chunks::<3>().0 {
            match roof_of(triangle) {
                Some(roof) => taken[roof].extend(triangle),
                None => drawn.extend(triangle),
            }
        }
        scene.indices = drawn;
        scene.fixed = scene.indices.len() as u32;
        // Then each linked instance, as its shape has it: its matrix is that of each frame.
        let mut moving = Vec::new();
        for &(address, head, linked, _) in &instances {
            if linked {
                let first = scene.indices.len() as u32;
                shape(&mut scene, head, None)?;
                scene.linked.push(first..scene.indices.len() as u32);
                moving.push(address);
            }
        }
        // And each roof, with the sector that opens it.
        for ((_, sector, ..), roof) in roofs.iter().zip(taken) {
            let first = scene.indices.len() as u32;
            scene.indices.extend(roof);
            scene.linked.push(first..scene.indices.len() as u32);
            scene.roofs.push(*sector);
        }
        Ok((scene, moving))
    }

    /// Adds the triangles of a mesh to the scene, with their vertices placed by a matrix or
    /// as the mesh has them.
    fn decode(
        &self,
        scene: &mut Scene,
        mesh: &Mesh,
        texture: u32,
        matrix: Option<Matrix>,
    ) -> Result<(), Stop> {
        let float = |bits: i32| f32::from_bits(bits as u32);
        let base = scene.vertices.len() as u32;
        for [x, y, z, u, v, r, g, b, a] in self.vertex.rows(self.one(mesh.vertices)?) {
            let position = [x, y, z].map(float);
            scene.vertices.push(Vertex {
                position: matrix.map_or(position, |matrix| place(&matrix, position)),
                uv: [u, v].map(float),
                colour: [r, g, b, a].map(|part| part as u8),
                texture,
                two_sided: u32::from(mesh.two_sided),
            });
        }
        let count = scene.vertices.len() as u32 - base;
        // Three indices of 16 bits are a triangle.
        let (indices, _) = self.one(mesh.indices)?.as_chunks();
        for index in indices.as_chunks::<3>().0.as_flattened() {
            let index = u32::from(u16::from_le_bytes(*index));
            if index >= count {
                return Err(Stop::Failed(NO_VERTEX));
            }
            scene.indices.push(base + index);
        }
        // A shape in several instances is decoded for each, so the scene has a limit too.
        let size = size_of::<Vertex>() * scene.vertices.len() + 4 * scene.indices.len();
        if size as u64 > LIMIT {
            return Err(Stop::Failed(TOO_LARGE));
        }
        Ok(())
    }

    /// The matrix of an instance, unless the game hides the instance.
    fn matrix_of(&self, instance: &[u8]) -> Option<Matrix> {
        let ([_, _, flags], [matrix, ..]) = (self.instance.values(instance), &self.instance.ranges);
        // The matrix is 16 floats, from its first number on.
        let rows = &instance[matrix.start..][..size_of::<Matrix>()];
        (flags & self.hidden == 0).then(|| bytemuck::pod_read_unaligned(rows))
    }

    /// The number of the texture of the coin's sheet, and the corners of the tile of a coin
    /// in it, from the header of the scene and the bytes of the sheet.
    fn coin(&self, header: &[u8], sheet: &[u8]) -> Result<(i32, [[f32; 2]; 2]), Stop> {
        let [texture, width, height] = self.sheet.values(sheet);
        let tile = self.sheet.size + COIN_TILE * self.tile.size;
        let [x, y] = self.tile.values(&sheet[tile..]);
        // The sheet names an entry of the scene's table of textures, which has the number.
        let [.., first, second] = &self.image.ranges;
        let entry = usize::try_from(texture).ok();
        let entry = entry.map(|entry| first.start + entry * (second.start - first.start));
        let number = entry.and_then(|at| header.get(at..at + first.len()));
        let number = number.map(|bytes| integer(bytes, true) as i32);
        let number = number.filter(|number| *number != 0);
        let number = number.ok_or(Stop::Failed(NO_SHEET))?;
        // The corners are in pixels, and the fields that hold them have no sign.
        let corner = |x: i32, y: i32| [x, y].map(|part| part as f32 / TEXTURE_SIDE as f32);
        let [x, y, width, height] = [x, y, width, height].map(|part| i32::from(part as u8));
        Ok((number, [corner(x, y), corner(x + width, y + height)]))
    }
}

/// The length of `count` values of `size` bytes, unless a fetch does not read that much.
fn length(count: i32, size: usize) -> Result<u32, Stop> {
    let length = u64::try_from(count).ok().map(|count| count * size as u64);
    match length {
        Some(length) if length <= LIMIT => Ok(length as u32),
        _ => Err(Stop::Failed(TOO_LARGE)),
    }
}

/// The range of an entry of a table of the game, from the range of the table and the size
/// of an entry.
fn entry(table: (u32, u32), size: usize, index: i32) -> Result<(u32, u32), Stop> {
    let size = size as u32;
    let start = u32::try_from(index).ok();
    match start.and_then(|index| index.checked_mul(size)) {
        Some(start) if start.saturating_add(size) <= table.1 => Ok((table.0 + start, size)),
        _ => Err(Stop::Failed(NO_ENTRY)),
    }
}

/// Where a matrix puts a point.
pub fn place(matrix: &Matrix, [x, y, z]: [f32; 3]) -> [f32; 3] {
    let [to_x, to_y, to_z, origin] = matrix;
    [0, 1, 2].map(|axis| x * to_x[axis] + y * to_y[axis] + z * to_z[axis] + origin[axis])
}

/// The pixels of a texture as red, green, blue and alpha, the top row first. The game holds
/// them as blue, green, red and alpha, the bottom row first.
fn rgba(pixels: &[u8]) -> Vec<u8> {
    let (rows, _) = pixels.as_chunks::<{ 4 * TEXTURE_SIDE as usize }>();
    let pixels = rows.iter().rev().flat_map(|row| row.as_chunks().0);
    let pixels = pixels.flat_map(|&[blue, green, red, alpha]| [red, green, blue, alpha]);
    pixels.collect()
}

/// The bits with these names in the flag set that the values files give a field of a struct.
pub fn bits(model: &Model, ty: &str, field: &str, names: &[&str]) -> Result<i32, String> {
    let named = model.named(ty)?;
    let scalars = model.scalars(&named);
    let flags = scalars.iter().find(|(path, ..)| path == field);
    let mut mask = 0;
    for name in names {
        let bits = flags.and_then(|(.., flags)| model.mask(flags, name).ok());
        mask |= bits.ok_or_else(|| format!("no bit {name} of {ty}{field}"))?;
    }
    Ok(mask as i32)
}

/// The `scene` command: prints what a fetch holds of the drawn scene of the level that is
/// played, or fails with the reason why there is no level or no scene.
pub fn command(game: &mut cli::Game<'_>, _: &[String]) -> cli::Result<()> {
    let (model, mut out) = (game.model()?, io::stdout());
    for (name, number) in fetched(game.link, model)? {
        writeln!(out, "{name}={number}")?;
    }
    Ok(())
}

/// The `dump` command: writes a memory dump of the game. The reads of the fetch follow the
/// image, if a level is played and the fetch has its scene.
pub fn dump(game: &mut cli::Game<'_>, args: &[String]) -> cli::Result<()> {
    let model = game.model();
    link::dump(game.link, game.identity, &args[0], |link| {
        model.is_ok_and(|model| fetched(link, model).is_ok())
    })
}

/// Reads the level as the `world` command does, then steps a fetch through the link, with
/// one request for each round. Returns what the fetch holds, under the names of the `scene`
/// command.
fn fetched(link: &mut dyn Link, model: &Model) -> cli::Result<[(&'static str, u64); 8]> {
    let level = cli::level(link, model)?;
    let mut fetch = Fetch::new(model)?;
    let (scene, _) = Memory::default().until(link, |memory| fetch.step(memory, &level))?;
    Ok([
        ("level_file", level.file as u64),
        ("instances", scene.instances as u64),
        ("linked", (scene.linked.len() - scene.roofs.len()) as u64),
        ("triangles", scene.indices.len() as u64 / 3),
        ("textures", scene.textures.len() as u64),
        ("rounds", fetch.state.rounds.into()),
        ("ranges", fetch.state.ranges.into()),
        ("bytes", fetch.state.bytes),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::tests::Game;
    use crate::model::tests::us;
    use crate::world::Pickup;

    // Where the parts of the scene are. Primitive 2 has its header at HEADERS + 0x200, and
    // its vertices and its indices likewise.
    const IMAGE: u32 = 0x0200_0000;
    const HEADS: u32 = 0x0200_1000;
    const INSTANCES: u32 = 0x0200_2000;
    const NODE: u32 = 0x0200_4000;
    const SHEET: u32 = 0x0200_5000;
    const PIXELS: u32 = 0x0210_0000;
    const PRIMITIVES: u32 = 0x0300_0000;
    const HEADERS: u32 = 0x0310_0000;
    const VERTICES: u32 = 0x0320_0000;
    const INDICES: u32 = 0x0330_0000;
    /// Room for a longer table of instances.
    const MANY: u32 = 0x0400_0000;
    /// The number of the one texture, and the link of the coins.
    const TEXTURE: i32 = 3;
    const COIN: u8 = 16;
    /// A quarter turn around Y, which takes +X to +Z, and then 100 along X.
    const MATRIX: [[f32; 4]; 4] = [
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0, 0.0],
        [100.0, 0.0, 0.0, 1.0],
    ];

    /// A fetch, and a game with a small scene of two instances. The shape of the first has
    /// three primitives: one with a texture, one without a texture and with two sides, and
    /// one that the game adds to the picture. The second instance is linked, and its shape
    /// has a primitive with the texture and a billboard.
    fn scene() -> (Fetch, Game) {
        let fetch = Fetch::new(&us()).unwrap();
        let mut game = Game::default();
        let size = |size: usize| size as u32;
        game.write(fetch.pointer.0, &IMAGE.to_le_bytes());
        let image = [HEADS as i32, 2, INSTANCES as i32, 2, 0, 0];
        game.put(IMAGE, &fetch.image, image);
        // The sheet of the coin names entry 5 of the scene's table of textures.
        let [.., first, second] = &fetch.image.ranges;
        let entry = first.start + 5 * (second.start - first.start);
        game.write(IMAGE + size(entry), &TEXTURE.to_le_bytes());
        let heads = [PRIMITIVES, PRIMITIVES + 0x300].map(u32::to_le_bytes);
        game.write(HEADS, &heads.concat());

        let second = INSTANCES + size(fetch.instance.size);
        for (at, shape, flags) in [(INSTANCES, 0, 0), (second, 1, fetch.linked)] {
            game.put(at, &fetch.instance, [0, shape, flags]);
            let [matrix, ..] = &fetch.instance.ranges;
            game.write(at + size(matrix.start), bytemuck::bytes_of(&MATRIX));
        }

        // Each primitive: the next of its chain, its material and its draw type.
        let primitives = [(1, 7, 0), (2, 8, 0), (0, 9, 0), (4, 7, 0), (0, 7, 4)];
        for (number, (next, material, draw_type)) in (0..).zip(primitives) {
            let at = |part: u32| part + 0x100 * number;
            let next = if next == 0 {
                0
            } else {
                PRIMITIVES + 0x100 * next
            };
            let primitive = [next, material, 3, at(VERTICES), at(HEADERS)];
            game.put(
                at(PRIMITIVES),
                &fetch.primitive,
                primitive.map(|part| part as i32),
            );
            let header = [draw_type, 3, at(INDICES) as i32];
            game.put(at(HEADERS), &fetch.header, header);
            game.write(at(INDICES), &[0_u16, 1, 2].map(u16::to_le_bytes).concat());
            // Three corners in the plane of X and Y, at the height of the primitive's
            // number. Each has its own place in the texture and its own colour.
            for (corner, [x, y]) in (0..).zip([[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]) {
                let numbers = [x, y, number as f32, x / 2.0, y / 4.0];
                let [x, y, z, u, v] = numbers.map(|number: f32| number.to_bits() as i32);
                let [r, g, b, a] = [10, 20, 30, 200].map(|part| part + corner);
                let at = at(VERTICES) + corner as u32 * size(fetch.vertex.size);
                game.put(at, &fetch.vertex, [x, y, z, u, v, r, g, b, a]);
            }
        }
        let material = |index: u32| fetch.materials.0 + index * size(fetch.material.size);
        game.put(material(7), &fetch.material, [TEXTURE, 0]);
        game.put(material(8), &fetch.material, [0, fetch.two_sided]);
        game.put(material(9), &fetch.material, [TEXTURE, fetch.left_out]);

        // The texture: its entry in the game's table, its node and its pixels, which
        // start with the bottom row and end with the top row.
        let entry = fetch.textures.0 + (TEXTURE as u32 - 1) * size(fetch.texture.size);
        game.put(entry, &fetch.texture, [TEXTURE, NODE as i32]);
        let side = TEXTURE_SIDE as i32;
        game.put(NODE, &fetch.node, [PIXELS as i32, side, side]);
        let mut pixels = vec![9; 4 * (TEXTURE_SIDE * TEXTURE_SIDE) as usize];
        pixels[..4].copy_from_slice(&[5, 6, 7, 8]);
        pixels[4 * 256 * 255..][..4].copy_from_slice(&[1, 2, 3, 4]);
        game.write(PIXELS, &pixels);
        // The sheet of the coin: tiles of 31 by 31 pixels, the fifth at 128 and 192.
        game.write(fetch.sheets.0 + 4 * u32::from(COIN), &SHEET.to_le_bytes());
        game.write(SHEET, &vec![0; fetch.sheet.size + 5 * fetch.tile.size]);
        game.put(SHEET, &fetch.sheet, [5, 31, 31]);
        let tile = SHEET + size(fetch.sheet.size + COIN_TILE * fetch.tile.size);
        game.put(tile, &fetch.tile, [128, 192]);
        (fetch, game)
    }

    /// A visit of a level with a coin.
    fn level(visit: u32) -> Level {
        let coin = Pickup {
            index: 0,
            kind: Kind::Coin,
            position: None,
            radius: 17,
            link: COIN,
            flags: 0,
        };
        Level {
            visit,
            pickups: vec![coin],
            ..Level::default()
        }
    }

    /// Steps a fetch until it has the scene or has failed, with a read after each step:
    /// a fetch sends the game nothing else. Returns the number of steps, or the reason.
    fn run(fetch: &mut Fetch, memory: &mut Memory, game: &mut Game) -> Result<u32, String> {
        for step in 1.. {
            match fetch.step(memory, &level(1)) {
                Ok(_) => return Ok(step),
                Err(reason) if reason != READING => return Err(reason),
                Err(_) => memory.read(game).unwrap(),
            }
            assert!(game.sent.is_empty());
        }
        unreachable!()
    }

    #[test]
    fn fetches_a_scene() {
        let (mut fetch, mut game) = scene();
        let mut memory = Memory::default();
        // A read each for the pointer, the header, the tables, three links of the chains,
        // the headers with the materials, the vertices with the indices, the node and the
        // pixels, and one more for the key after them.
        assert_eq!(run(&mut fetch, &mut memory, &mut game), Ok(12));
        let State {
            rounds,
            ranges,
            bytes,
            ..
        } = fetch.state;
        assert_eq!((rounds, ranges), (10, 28));
        let scene = fetch.state.scene.as_ref().unwrap();

        // Three triangles are drawn: not the one that the game adds to the picture, and
        // not the billboard. The two of the first instance are placed, and the one of the
        // linked instance is as its shape has it.
        assert_eq!((scene.instances, scene.fixed), (2, 6));
        assert_eq!(scene.indices, [0, 1, 2, 3, 4, 5, 6, 7, 8]);
        let places = scene.vertices.iter().map(|vertex| vertex.position);
        let expected = [
            [100.0, 0.0, 0.0],
            [100.0, 0.0, 1.0],
            [100.0, 1.0, 0.0],
            [99.0, 0.0, 0.0],
            [99.0, 0.0, 1.0],
            [99.0, 1.0, 0.0],
            [0.0, 0.0, 3.0],
            [1.0, 0.0, 3.0],
            [0.0, 1.0, 3.0],
        ];
        assert_eq!(Vec::from_iter(places), expected);
        let second = Vertex {
            position: [100.0, 0.0, 1.0],
            uv: [0.5, 0.0],
            colour: [11, 21, 31, 201],
            texture: 0,
            two_sided: 0,
        };
        assert_eq!(scene.vertices[1], second);
        let sides = scene.vertices.iter();
        let sides = Vec::from_iter(sides.map(|vertex| (vertex.texture, vertex.two_sided)));
        assert_eq!(
            sides,
            [[(0, 0); 3], [(NO_TEXTURE, 1); 3], [(0, 0); 3]].concat()
        );
        let ([linked], [texture]) = (&scene.linked[..], &scene.textures[..]) else {
            panic!()
        };
        assert_eq!(*linked, 6..9);

        // The texture has its top row first, and red before blue. The coin's tile is in it.
        assert_eq!(texture.len(), 4 * 256 * 256);
        assert_eq!(texture[..8], [3, 2, 1, 4, 9, 9, 9, 9]);
        assert_eq!(texture[4 * 256 * 255..][..4], [7, 6, 5, 8]);
        let uv = [[0.5, 0.75], [159.0 / 256.0, 223.0 / 256.0]];
        assert_eq!(scene.coin, Some(Tile { texture: 0, uv }));

        // Every range was asked for once, apart from the pointer and the header, which
        // every frame reads, and the linked instance, which follows the game.
        let mut asked = BTreeMap::new();
        for range in game.reads.iter().flatten() {
            *asked.entry(*range).or_insert(0) += 1;
        }
        let size = fetch.instance.size as u32;
        let key = [fetch.pointer, (IMAGE, fetch.image.size as u32)];
        let frame = [key[0], key[1], (INSTANCES + size, size)];
        assert_eq!(asked.len(), 29);
        let fetched = asked.iter().filter(|(range, _)| !frame.contains(range));
        assert!(fetched.clone().all(|(_, count)| *count == 1), "{asked:?}");
        let length = fetched.map(|(range, _)| u64::from(range.1)).sum::<u64>();
        assert_eq!(bytes, u64::from(key[0].1 + key[1].1) + length);
    }

    #[test]
    fn a_roof_comes_out_of_what_is_always_drawn() {
        let (mut fetch, mut game) = scene();
        // The first instance in Construction Yard, where a matrix puts the first of its two
        // triangles into the roof of the shed and the second far behind it.
        let stretched: Matrix = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 10_000.0, 0.0],
            [5000.0, -7500.0, 15_000.0, 1.0],
        ];
        let [matrix, ..] = &fetch.instance.ranges;
        game.write(
            INSTANCES + matrix.start as u32,
            bytemuck::bytes_of(&stretched),
        );
        let yard = Level {
            file: 4,
            ..level(1)
        };
        let fetched = Memory::default().until(&mut game, |memory| fetch.step(memory, &yard));
        let (scene, _) = fetched.unwrap();
        // The fetch sent the game nothing but its reads.
        assert!(game.sent.is_empty());
        // One triangle is always drawn. Behind it are that of the linked instance and that
        // of the roof, which sector 2 opens.
        assert_eq!((scene.fixed, &scene.roofs[..]), (3, &[2][..]));
        assert_eq!(scene.linked, [3..6, 6..9]);
        assert_eq!(scene.indices, [3, 4, 5, 6, 7, 8, 0, 1, 2]);
        assert_eq!(scene.vertices[0].position, [5000.0, -7500.0, 15_000.0]);
    }

    #[test]
    fn a_scene_follows_the_game() {
        let (mut fetch, mut game) = scene();
        let mut memory = Memory::default();
        run(&mut fetch, &mut memory, &mut game).unwrap();
        let size = fetch.instance.size as u32;
        let (second, flags) = (INSTANCES + size, fetch.instance.ranges[2].start as u32);
        let frame = vec![
            fetch.pointer,
            (IMAGE, fetch.image.size as u32),
            (second, size),
        ];

        // A finished fetch reads the key and the linked instance and nothing more, also
        // when another visit begins in the same scene. After the first of these frames the
        // game hides the instance.
        game.reads.clear();
        for (visit, matrix) in [(1, Some(MATRIX)), (2, None), (2, None)] {
            memory.read(&mut game).unwrap();
            let (scene, matrices) = fetch.step(&memory, &level(visit)).unwrap();
            assert_eq!((matrices, scene.fixed), (vec![matrix], 6));
            let hidden = (fetch.hidden | fetch.linked) as u8;
            game.write(second + flags, &[hidden]);
        }
        assert_eq!(game.reads, [frame.clone(), frame.clone(), frame]);

        // A load: the scene goes with the header that it was read with, and the fetch
        // starts anew.
        game.write(IMAGE + fetch.image.size as u32 - 1, &[1]);
        memory.read(&mut game).unwrap();
        assert_eq!(fetch.step(&memory, &level(1)), Err(READING.into()));
        memory.read(&mut game).unwrap();
        assert_eq!(run(&mut fetch, &mut memory, &mut game), Ok(9));
    }

    #[test]
    fn a_fetch_that_fails() {
        // The reason of the fetch, and what is wrong with the scene.
        type Damage = fn(&Fetch, &mut Game);
        let cases: [(&str, Damage); 14] = [
            // No scene, vertices that cannot be read, and pixels that cannot.
            (UNREADABLE, |fetch, game| {
                game.write(fetch.pointer.0, &[0; 4])
            }),
            (UNREADABLE, |_, game| {
                game.bytes.remove(&(VERTICES + 0x100));
            }),
            (UNREADABLE, |_, game| {
                game.bytes.remove(&(PIXELS + 1000));
            }),
            // More shapes than a fetch reads, a negative count of indices, a chain with
            // more primitives than a fetch has rounds, and a shape of 3,000 vertices in more
            // instances than a scene holds.
            (TOO_LARGE, |fetch, game| {
                let image = [HEADS as i32, i32::MAX, INSTANCES as i32, 2, 0, 0];
                game.put(IMAGE, &fetch.image, image);
            }),
            (TOO_LARGE, |fetch, game| {
                game.put(HEADERS + 0x300, &fetch.header, [0, -3, INDICES as i32]);
            }),
            (TOO_LARGE, |fetch, game| {
                // The third primitive leads to 115 more, behind the five of the scene.
                for number in [2].into_iter().chain(5..120) {
                    let next = PRIMITIVES + 0x100 * (number + 1).max(5);
                    let primitive = [next, 9, 3, VERTICES, HEADERS].map(|part| part as i32);
                    game.put(PRIMITIVES + 0x100 * number, &fetch.primitive, primitive);
                }
            }),
            (TOO_LARGE, |fetch, game| {
                game.write(VERTICES, &vec![0; 3000 * fetch.vertex.size]);
                let primitive = [PRIMITIVES + 0x100, 7, 3000, VERTICES, HEADERS];
                let primitive = primitive.map(|part| part as i32);
                game.put(PRIMITIVES, &fetch.primitive, primitive);
                for instance in 0..160 {
                    let at = MANY + instance * fetch.instance.size as u32;
                    game.put(at, &fetch.instance, [0; 3]);
                }
                let image = [HEADS as i32, 2, MANY as i32, 160, 0, 0];
                game.put(IMAGE, &fetch.image, image);
            }),
            // An instance of a third shape, and a chain that leads back to its start.
            (NO_SHAPE, |fetch, game| {
                game.put(INSTANCES, &fetch.instance, [0, 2, 0])
            }),
            (NO_END, |fetch, game| {
                let primitive = [PRIMITIVES as i32, 9, 3, VERTICES as i32, HEADERS as i32];
                game.put(PRIMITIVES + 0x200, &fetch.primitive, primitive);
            }),
            // A material beyond the game's table, and a texture whose entry is not in use.
            (NO_ENTRY, |fetch, game| {
                let primitive = [0, 3000, 3, VERTICES as i32, HEADERS as i32];
                game.put(PRIMITIVES + 0x200, &fetch.primitive, primitive);
            }),
            (NOT_LOADED, |fetch, game| {
                let entry = fetch.textures.0 + 2 * fetch.texture.size as u32;
                game.put(entry, &fetch.texture, [0, NODE as i32]);
            }),
            (OTHER_SIZE, |fetch, game| {
                game.put(NODE, &fetch.node, [PIXELS as i32, 128, 128]);
            }),
            // An index beyond the three vertices, and a sheet beyond the scene's textures.
            (NO_VERTEX, |_, game| game.write(INDICES + 0x300, &[3, 0])),
            (NO_SHEET, |fetch, game| {
                game.put(SHEET, &fetch.sheet, [64, 31, 31])
            }),
        ];
        for (reason, damage) in cases {
            let (mut fetch, mut game) = scene();
            damage(&fetch, &mut game);
            let failed = run(&mut fetch, &mut Memory::default(), &mut game);
            assert_eq!(failed, Err(reason.into()));
            assert!(fetch.state.scene.is_none() && fetch.state.read.is_empty());
        }
    }

    #[test]
    fn a_scene_that_changes_during_a_fetch() {
        let (mut fetch, mut game) = scene();
        let mut memory = Memory::default();
        let mut step = |fetch: &mut Fetch, game: &mut Game, visit| {
            let reason = fetch.step(&memory, &level(visit)).err();
            memory.read(game).unwrap();
            reason
        };
        // The header reads differently after the last round, whose bytes the eleventh step
        // has: the scene that it decodes from them is dropped.
        for _ in 0..10 {
            assert_eq!(step(&mut fetch, &mut game, 2).as_deref(), Some(READING));
        }
        game.write(IMAGE + fetch.image.size as u32 - 1, &[1]);
        assert_eq!(step(&mut fetch, &mut game, 2).as_deref(), Some(READING));
        assert!(fetch.state.pending.is_some());
        assert_eq!(step(&mut fetch, &mut game, 2).as_deref(), Some(CHANGED));
        // The reason stays while the next fetch is under way.
        for _ in 0..5 {
            assert_eq!(step(&mut fetch, &mut game, 2).as_deref(), Some(CHANGED));
        }

        // Another visit begins before that fetch is through: it starts anew.
        assert_eq!(fetch.state.rounds, 8);
        assert_eq!(step(&mut fetch, &mut game, 1).as_deref(), Some(READING));
        assert_eq!(fetch.state.rounds, 3);
        // A frame without a step, as while the panel is not shown: what the fetch asked for
        // comes and goes. It reads the key anew, in two frames, and asks again.
        memory.read(&mut game).unwrap();
        assert_eq!(run(&mut fetch, &mut memory, &mut game), Ok(9 + 3));
    }
}
