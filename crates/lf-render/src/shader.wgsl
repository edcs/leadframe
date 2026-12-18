// SPDX-License-Identifier: GPL-3.0-or-later
// Board triangles in board units, one colour and depth per layer.

struct View {
    // The board point at the viewport centre, in board units.
    center: vec2<f32>,
    // Board units to clip space, along X and Y (Y flipped: the board's Y points down; X
    // flipped too when the board is seen from the back).
    scale: vec2<f32>,
    // Half a pixel in board units: the least a stroke vertex lies from its centre line.
    half_px: f32,
    // WebGL2 wants a uniform's size a multiple of 16 bytes.
    _pad0: f32,
    _pad1: vec2<f32>,
};

struct Layer {
    color: vec4<f32>,
    depth: f32,
};

@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(0) var<uniform> layer: Layer;

// `offset` is the vertex's offset from its stroke's centre line in micrometres (a pair of
// half floats), zero for a fill; a mesh of fills alone binds a buffer of zeros. As KiCad's GAL
// widens a line to `u_minLinePixelWidth`, a stroke thinner than a pixel is pushed out to half
// a pixel each side.
@vertex
fn vs_main(
    @location(0) position: vec2<f32>,
    @location(1) offset_um: vec2<f32>,
) -> @builtin(position) vec4<f32> {
    let offset = offset_um * 1000.0;
    let reach = length(offset);
    var at = position;
    if (reach > 0.0 && reach < view.half_px) {
        at = position + offset * (view.half_px / reach - 1.0);
    }
    let p = (at - view.center) * view.scale;
    return vec4<f32>(p, layer.depth, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return layer.color;
}

// A ratsnest line's vertex: a point on the line in board units, and the vertex's offset from it
// in pixels, which the view's pixel size turns into board units, so the line keeps its width
// through a zoom without being built again.
@vertex
fn vs_ratsnest(
    @location(0) position: vec2<f32>,
    @location(1) side_px: vec2<f32>,
) -> @builtin(position) vec4<f32> {
    let at = position + side_px * (2.0 * view.half_px);
    let p = (at - view.center) * view.scale;
    return vec4<f32>(p, layer.depth, 1.0);
}
