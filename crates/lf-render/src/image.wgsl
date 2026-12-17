// SPDX-License-Identifier: GPL-3.0-or-later
// Reference images: a textured quad in board units, at its layer's depth, its alpha scaled by
// the image's opacity and its layer colour's alpha.

struct View {
    // The board point at the viewport centre, in board units.
    center: vec2<f32>,
    // Board units to clip space, along X and Y (Y flipped: the board's Y points down).
    scale: vec2<f32>,
};

struct Layer {
    color: vec4<f32>,
    depth: f32,
};

@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(0) var<uniform> layer: Layer;
@group(2) @binding(0) var pixels: texture_2d<f32>;
@group(2) @binding(1) var pixel_sampler: sampler;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) opacity: f32,
};

@vertex
fn vs_main(
    @location(0) position: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) opacity: f32,
) -> Out {
    let p = (position - view.center) * view.scale;
    var out: Out;
    out.position = vec4<f32>(p, layer.depth, 1.0);
    out.uv = uv;
    out.opacity = opacity;
    return out;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let c = textureSample(pixels, pixel_sampler, in.uv);
    return vec4<f32>(c.rgb, c.a * in.opacity * layer.color.a);
}
