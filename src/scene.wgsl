struct Camera { matrix: mat4x4<f32>, viewport: vec4<f32> }
@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var images: texture_2d_array<f32>;
@group(1) @binding(1) var image_sampler: sampler;
struct Out { @builtin(position) position: vec4<f32>, @location(0) color: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) @interpolate(flat) layer: i32 }
@vertex fn vs_main(@location(0) position: vec3<f32>, @location(1) color: vec3<f32>, @location(2) uv: vec2<f32>, @location(3) layer: f32) -> Out {
    var out: Out;
    out.position = camera.matrix * vec4<f32>(position, 1.0);
    out.color = color; out.uv = uv; out.layer = i32(layer);
    return out;
}
// Screen-space quad-expanded line segments. Each line pair is expanded on the
// CPU into two independent triangles; the vertex shader offsets both sides by
// half the requested pixel width along the screen-space normal, giving 1..=5 px
// lines on backends whose native line primitive is fixed at 1 px. Line
// fragments use the plain edge colour (no texture/uv sampling).
struct LineOut { @builtin(position) position: vec4<f32>, @location(0) color: vec3<f32> }
@vertex fn vs_line(@location(0) position: vec3<f32>, @location(1) other: vec3<f32>, @location(2) color: vec3<f32>, @location(3) side: f32) -> LineOut {
    var out: LineOut;
    let clip_a = camera.matrix * vec4<f32>(position, 1.0);
    let clip_b = camera.matrix * vec4<f32>(other, 1.0);
    let wa = max(abs(clip_a.w), 1e-6);
    let wb = max(abs(clip_b.w), 1e-6);
    let ndc_a = clip_a.xy / wa;
    let ndc_b = clip_b.xy / wb;
    let viewport = max(camera.viewport.xy, vec2<f32>(1.0, 1.0));
    let dir_px = (ndc_b - ndc_a) * viewport * 0.5;
    let len_px = length(dir_px);
    let dir = select(vec2<f32>(1.0, 0.0), dir_px / max(len_px, 1e-5), len_px > 1e-5);
    let normal = vec2<f32>(-dir.y, dir.x);
    let half_px = max(camera.viewport.z, 1.0) * 0.5;
    let offset_ndc = normal * (side * half_px) * 2.0 / viewport;
    out.position = vec4<f32>(clip_a.xy + offset_ndc * clip_a.w, clip_a.z, clip_a.w);
    out.color = color;
    return out;
}
@fragment fn fs_line(in: LineOut) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}
@fragment fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let albedo=textureSample(images,image_sampler,in.uv,in.layer).rgb;
    return vec4<f32>(in.color*albedo,1.0);
}
// Hidden Line occlusion pass: opaque paper-white solid faces so hidden edges
// are depth-rejected and only visible outlines remain.
@fragment fn fs_white(in: Out) -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 1.0, 1.0, 1.0);
}
@fragment fn fs_translucent(in: Out) -> @location(0) vec4<f32> {
    let albedo=textureSample(images,image_sampler,in.uv,in.layer).rgb;
    return vec4<f32>(in.color*albedo,0.38);
}
