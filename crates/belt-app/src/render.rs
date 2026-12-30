//! The picture of the map: the scene of a level, and over it bodies that the level shows
//! through, drawn with the window's own `wgpu` device inside the render pass of `egui`,
//! through a paint callback, with the depth buffer of that pass.

use std::iter;
use std::sync::Arc;

use eframe::egui::PaintCallbackInfo;
use eframe::egui_wgpu::{CallbackResources, CallbackTrait, ScreenDescriptor};
use wgpu::util::{BufferInitDescriptor, DeviceExt, TextureDataOrder};

use crate::scene::{IDENTITY, Matrix, Scene, TEXTURE_SIDE, Vertex};

/// The sizes of a texture: its own, and four smaller copies down to 16 by 16 pixels, with
/// which it does not flicker in the distance. A texture holds many pictures, and copies
/// smaller than these would blend them.
const SIZES: u32 = 5;

/// What the callback draws with. The renderer of `egui` keeps it.
struct Picture {
    /// The pipeline of the level, which hides what is behind it, and that of the bodies,
    /// which are blended over it.
    pipeline: wgpu::RenderPipeline,
    blended: wgpu::RenderPipeline,
    /// The view of the frame.
    view: wgpu::Buffer,
    sampler: wgpu::Sampler,
    /// The corners of the bodies of the frame, with room for the most that a frame has had.
    bodies: wgpu::Buffer,
    /// The scene that was drawn last.
    drawn: Option<Buffers>,
}

/// A scene in buffers and one array texture.
struct Buffers {
    scene: Arc<Scene>,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    /// What does not move, then each linked instance, with the matrix of its frame.
    instances: wgpu::Buffer,
    /// The view, the textures and their sampler, for each of the two pipelines.
    bind_groups: [wgpu::BindGroup; 2],
}

/// Creates the pipeline of the map for the window, once, when the window is created.
pub fn register(context: &eframe::CreationContext<'_>) {
    // The app draws with wgpu alone, so the window has a render state.
    let Some(state) = &context.wgpu_render_state else {
        return;
    };
    let device = &state.device;
    let shader = device.create_shader_module(wgpu::include_wgsl!("map.wgsl"));
    // A vertex of the scene, and the matrix of its instance.
    let vertex = wgpu::vertex_attr_array![
        0 => Float32x3, 1 => Float32x2, 2 => Unorm8x4, 3 => Uint32, 4 => Uint32
    ];
    let instance = wgpu::vertex_attr_array![
        5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4
    ];
    // A pipeline with the fragment shader `entry`. One that blends leaves the depth buffer
    // as it is, so that a body hides neither the level nor another body.
    let pipeline = |entry, blend: Option<wgpu::BlendState>| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("map"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &vertex,
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<Matrix>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &instance,
                    }),
                ],
            },
            primitive: Default::default(),
            // The depth buffer of the window's render pass, which `depth_buffer = 32` asks
            // for.
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(blend.is_none()),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: state.target_format,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let view = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("map view"),
        // The matrix and the cut, as the shader has them.
        size: 80,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    });
    let picture = Picture {
        pipeline: pipeline("fragment", None),
        blended: pipeline("blended", Some(wgpu::BlendState::ALPHA_BLENDING)),
        view,
        sampler,
        bodies: bodies(device, 0),
        drawn: None,
    };
    state.renderer.write().callback_resources.insert(picture);
}

/// A buffer for the corners of the bodies of a frame, with room for this many bytes.
fn bodies(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("map bodies"),
        size,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Buffers {
    /// Puts a scene into buffers and its textures into the layers of one texture.
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        picture: &Picture,
        scene: &Arc<Scene>,
    ) -> Self {
        let buffer = |usage, contents| {
            device.create_buffer_init(&BufferInitDescriptor {
                label: Some("map"),
                contents,
                usage,
            })
        };
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("map instances"),
            size: (size_of::<Matrix>() * (1 + scene.linked.len())) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // An array texture has at least one layer.
        let blank = [vec![0; (4 * TEXTURE_SIDE * TEXTURE_SIDE) as usize]];
        let textures = match &scene.textures[..] {
            [] => &blank[..],
            textures => textures,
        };
        let mut pixels = Vec::new();
        for texture in textures {
            let mut copy = texture.clone();
            for size in 0..SIZES {
                pixels.extend_from_slice(&copy);
                copy = halve(&copy, (TEXTURE_SIDE >> size) as usize);
            }
        }
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("map textures"),
                size: wgpu::Extent3d {
                    width: TEXTURE_SIDE,
                    height: TEXTURE_SIDE,
                    depth_or_array_layers: textures.len() as u32,
                },
                mip_level_count: SIZES,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            TextureDataOrder::LayerMajor,
            &pixels,
        );
        let layers = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        // A pipeline takes a bind group of its own layout alone.
        let bind_group = |pipeline: &wgpu::RenderPipeline| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("map"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: picture.view.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&layers),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&picture.sampler),
                    },
                ],
            })
        };
        Self {
            scene: scene.clone(),
            vertices: buffer(
                wgpu::BufferUsages::VERTEX,
                bytemuck::cast_slice(&scene.vertices),
            ),
            indices: buffer(
                wgpu::BufferUsages::INDEX,
                bytemuck::cast_slice(&scene.indices),
            ),
            instances,
            bind_groups: [&picture.pipeline, &picture.blended].map(bind_group),
        }
    }
}

/// A square picture of `side` by `side` pixels at half its side. A pixel is the mean of four,
/// each weighted by its alpha, so that a texel that the game keys out does not darken its
/// neighbours.
fn halve(pixels: &[u8], side: usize) -> Vec<u8> {
    let mut half = Vec::with_capacity(pixels.len() / 4);
    for row in 0..side / 2 {
        for column in 0..side / 2 {
            let first = 2 * (row * side + column);
            let four = [0, 1, side, side + 1].map(|next| &pixels[4 * (first + next)..][..4]);
            let alpha: u32 = four.iter().map(|pixel| u32::from(pixel[3])).sum();
            for part in 0..3 {
                let weighted = |pixel: &&[u8]| u32::from(pixel[part]) * u32::from(pixel[3]);
                half.push((four.iter().map(weighted).sum::<u32>() / alpha.max(1)) as u8);
            }
            half.push((alpha / 4) as u8);
        }
    }
    half
}

/// What the callback draws in one frame.
pub struct Frame {
    /// The scene, which goes into buffers when a frame first has it.
    pub scene: Arc<Scene>,
    /// The matrix from the level to clip space, column by column.
    pub view: [[f32; 4]; 4],
    /// What is above this height is left out. Y points down.
    pub cut: f32,
    /// The matrix of each linked instance of the scene in this frame. Nothing while the game
    /// hides the instance.
    pub matrices: Vec<Option<Matrix>>,
    /// The bodies, which the level shows through and hides where it is in front of them:
    /// triangles of three corners each, in the level's space. They are drawn in their
    /// order, and none hides another.
    pub bodies: Vec<Vertex>,
}

impl CallbackTrait for Frame {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(picture) = resources.get_mut::<Picture>() else {
            return Vec::new();
        };
        let buffers = match picture.drawn.take() {
            Some(buffers) if Arc::ptr_eq(&buffers.scene, &self.scene) => buffers,
            _ => Buffers::new(device, queue, picture, &self.scene),
        };
        queue.write_buffer(&picture.view, 0, bytemuck::bytes_of(&self.view));
        queue.write_buffer(&picture.view, 64, bytemuck::bytes_of(&self.cut));
        // The buffer has room for the linked instances of its scene.
        let linked = self.matrices.iter().take(buffers.scene.linked.len());
        let linked = linked.map(|matrix| matrix.unwrap_or_default());
        let instances = Vec::from_iter(iter::once(IDENTITY).chain(linked));
        queue.write_buffer(&buffers.instances, 0, bytemuck::cast_slice(&instances));
        let corners: &[u8] = bytemuck::cast_slice(&self.bodies);
        if picture.bodies.size() < corners.len() as u64 {
            picture.bodies = bodies(device, corners.len() as u64);
        }
        queue.write_buffer(&picture.bodies, 0, corners);
        picture.drawn = Some(buffers);
        Vec::new()
    }

    fn paint(
        &self,
        _info: PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let Some(picture) = resources.get::<Picture>() else {
            return;
        };
        let Some(buffers) = &picture.drawn else {
            return;
        };
        // wgpu takes no empty buffer.
        if buffers.scene.indices.is_empty() {
            return;
        }
        pass.set_pipeline(&picture.pipeline);
        pass.set_bind_group(0, &buffers.bind_groups[0], &[]);
        pass.set_vertex_buffer(0, buffers.vertices.slice(..));
        pass.set_vertex_buffer(1, buffers.instances.slice(..));
        pass.set_index_buffer(buffers.indices.slice(..), wgpu::IndexFormat::Uint32);
        // What does not move, then each linked instance that the game does not hide.
        pass.draw_indexed(0..buffers.scene.fixed, 0, 0..1);
        let linked = buffers.scene.linked.iter().zip(&self.matrices);
        for (instance, (linked, matrix)) in (1..).zip(linked) {
            if matrix.is_some() {
                pass.draw_indexed(linked.clone(), 0, instance..instance + 1);
            }
        }
        // The bodies, over the level, where their corners have them: with the instance of
        // what does not move. wgpu takes no empty buffer for them either.
        if !self.bodies.is_empty() {
            pass.set_pipeline(&picture.blended);
            pass.set_bind_group(0, &buffers.bind_groups[1], &[]);
            pass.set_vertex_buffer(0, picture.bodies.slice(..));
            pass.draw(0..self.bodies.len() as u32, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_a_picture() {
        // Two by two pixels: red, a keyed-out green, and two blue ones of which one is partly
        // see-through.
        let pixels = [
            [240, 0, 0, 255],
            [0, 255, 0, 0],
            [0, 0, 100, 255],
            [0, 0, 200, 85],
        ];
        // The green one has no part in the colour, and the alpha is the mean of the four.
        assert_eq!(halve(pixels.as_flattened(), 2), [102, 0, 71, 148]);
        // Four rows of four pixels become two rows of two, each from its own square.
        let rows = [[1, 1, 2, 2], [1, 1, 2, 2], [3, 3, 4, 4], [3, 3, 4, 4]];
        let pixels = Vec::from_iter(rows.as_flattened().iter().flat_map(|&grey| [grey; 4]));
        assert_eq!(halve(&pixels, 4), [[1; 4], [2; 4], [3; 4], [4; 4]].concat());
    }
}
