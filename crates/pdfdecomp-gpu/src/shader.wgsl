struct Uniforms {
  resolution: vec2<f32>,
  pad: vec2<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var tex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct VSOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
  @location(1) color: vec4<f32>,
};

@vertex
fn vs_solid(@location(0) pos: vec2<f32>, @location(1) color: vec4<f32>) -> VSOut {
  var out: VSOut;
  let ndc = vec2<f32>(pos.x / u.resolution.x * 2.0 - 1.0, 1.0 - pos.y / u.resolution.y * 2.0);
  out.pos = vec4<f32>(ndc, 0.0, 1.0);
  out.uv = vec2<f32>(0.0, 0.0);
  out.color = color;
  return out;
}

@fragment
fn fs_solid(in: VSOut) -> @location(0) vec4<f32> {
  return in.color;
}

@vertex
fn vs_tex(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) color: vec4<f32>) -> VSOut {
  var out: VSOut;
  let ndc = vec2<f32>(pos.x / u.resolution.x * 2.0 - 1.0, 1.0 - pos.y / u.resolution.y * 2.0);
  out.pos = vec4<f32>(ndc, 0.0, 1.0);
  out.uv = uv;
  out.color = color;
  return out;
}

@fragment
fn fs_tex(in: VSOut) -> @location(0) vec4<f32> {
  return textureSample(tex, samp, in.uv) * in.color;
}
