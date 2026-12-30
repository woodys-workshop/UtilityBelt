// The picture of the map: the texture times the vertex colour, as the game draws its level,
// and over the level the bodies that it shows through.

struct View {
    // From the level to clip space.
    matrix: mat4x4f,
    // Of the level, what is above this height is thrown away. Y points down.
    cut: f32,
};

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var textures: texture_2d_array<f32>;
@group(0) @binding(2) var smooth_sampler: sampler;

struct Vertex {
    @location(0) position: vec3f,
    @location(1) uv: vec2f,
    @location(2) colour: vec4f,
    @location(3) layer: u32,
    @location(4) two_sided: u32,
    // The matrix of the instance as the game holds it: its rows are the columns here.
    @location(5) x: vec4f,
    @location(6) y: vec4f,
    @location(7) z: vec4f,
    @location(8) origin: vec4f,
};

struct Varying {
    @builtin(position) clip: vec4f,
    @location(0) uv: vec2f,
    @location(1) colour: vec4f,
    @location(2) @interpolate(flat) layer: u32,
    @location(3) @interpolate(flat) two_sided: u32,
    @location(4) height: f32,
};

@vertex
fn vertex(in: Vertex) -> Varying {
    let place = mat4x4f(in.x, in.y, in.z, in.origin) * vec4f(in.position, 1.0);
    return Varying(view.matrix * place, in.uv, in.colour, in.layer, in.two_sided, place.y);
}

// The colour of a pixel and how much of it covers what is behind it.
fn pixel(in: Varying, front: bool) -> vec4f {
    let layers = textureNumLayers(textures);
    var texel = textureSample(textures, smooth_sampler, in.uv, min(in.layer, layers - 1));
    // A vertex without a texture names no layer: its colour alone is drawn.
    if in.layer >= layers {
        texel = vec4f(1.0);
    }
    // Thrown away: the far side of a face that is not two-sided, and a texel that the game
    // keys out.
    if (!front && in.two_sided == 0u) || texel.a < 0.5 {
        discard;
    }
    return vec4f(in.colour.rgb * texel.rgb, in.colour.a);
}

// The level, which hides what is behind it.
@fragment
fn fragment(in: Varying, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let colour = pixel(in, front).rgb;
    if in.height < view.cut {
        discard;
    }
    return vec4f(colour, 1.0);
}

// A body, which the level shows through. The cut leaves it whole.
@fragment
fn blended(in: Varying, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    return pixel(in, front);
}
