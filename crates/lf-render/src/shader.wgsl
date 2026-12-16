// SPDX-License-Identifier: GPL-3.0-or-later
// Board triangles in board units, one colour and depth per layer.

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

@vertex
fn vs_main(@location(0) position: vec2<f32>) -> @builtin(position) vec4<f32> {
    let p = (position - view.center) * view.scale;
    return vec4<f32>(p, layer.depth, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return layer.color;
}
