struct Camera { matrix: mat4x4<f32> }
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
@fragment fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let albedo=textureSample(images,image_sampler,in.uv,in.layer).rgb;
    return vec4<f32>(in.color*albedo,1.0);
}
@fragment fn fs_translucent(in: Out) -> @location(0) vec4<f32> {
    let albedo=textureSample(images,image_sampler,in.uv,in.layer).rgb;
    return vec4<f32>(in.color*albedo,0.38);
}
