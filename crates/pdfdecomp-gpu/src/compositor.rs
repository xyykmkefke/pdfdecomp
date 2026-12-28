//! Headless wgpu compositor for the native shells.
//!
//! The web viewport renders the same vertex streams through WebGPU in the
//! browser. This module gives the Rust side a real GPU pipeline (solid quads,
//! textured page quads, portal frames and Bezier leaders) that can render to
//! an offscreen RGBA8 target and read the pixels back for tests or export.

use crate::{SolidVertex, TexVertex, SHADER_WGSL};
use bytemuck::cast_slice;

const SOLID_ATTRS: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4];
const TEX_ATTRS: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4];

pub struct CompositorInput<'a> {
    pub width: u32,
    pub height: u32,
    pub solid: &'a [SolidVertex],
    pub textured: &'a [TexVertex],
    pub texture_rgba: &'a [u8],
    pub texture_width: u32,
    pub texture_height: u32,
}

pub struct WgpuCompositor {
    device: wgpu::Device,
    queue: wgpu::Queue,
    solid_pipeline: wgpu::RenderPipeline,
    tex_pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform_buffer: wgpu::Buffer,
    format: wgpu::TextureFormat,
}

impl WgpuCompositor {
    pub fn new() -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .or_else(|| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: true,
            }))
        })
        .ok_or_else(|| "no wgpu adapter available".to_string())?;

        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("pdfdecomp-compositor"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .map_err(|err| format!("wgpu device request failed: {err}"))?;

        let format = wgpu::TextureFormat::Rgba8Unorm;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pdfdecomp-compositor-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER_WGSL.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pdfdecomp-compositor-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pdfdecomp-compositor-layout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let solid_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("pdfdecomp-solid-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: "vs_solid",
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<SolidVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &SOLID_ATTRS,
                }],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: "fs_solid",
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });

        let tex_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("pdfdecomp-tex-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: "vs_tex",
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<TexVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &TEX_ATTRS,
                }],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: "fs_tex",
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("pdfdecomp-compositor-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pdfdecomp-compositor-uniforms"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Ok(Self {
            device,
            queue,
            solid_pipeline,
            tex_pipeline,
            bind_group_layout,
            sampler,
            uniform_buffer,
            format,
        })
    }

    pub fn render(&self, input: &CompositorInput<'_>) -> Result<Vec<u8>, String> {
        let width = input.width.max(1);
        let height = input.height.max(1);
        let tex_w = input.texture_width.max(1);
        let tex_h = input.texture_height.max(1);
        let expected = (tex_w as usize) * (tex_h as usize) * 4;
        if input.texture_rgba.len() < expected {
            return Err(format!(
                "texture buffer too small: got {} bytes, need {expected}",
                input.texture_rgba.len()
            ));
        }

        let uniforms: [f32; 4] = [width as f32, height as f32, 0.0, 0.0];
        self.queue.write_buffer(&self.uniform_buffer, 0, cast_slice(&uniforms));

        let source_texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("pdfdecomp-source-texture"),
            size: wgpu::Extent3d {
                width: tex_w,
                height: tex_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let aligned_row = (tex_w * 4 + 255) & !255;
        let mut padded = vec![0u8; aligned_row as usize * tex_h as usize];
        for y in 0..tex_h as usize {
            let src = y * tex_w as usize * 4;
            let dst = y * aligned_row as usize;
            padded[dst..dst + tex_w as usize * 4]
                .copy_from_slice(&input.texture_rgba[src..src + tex_w as usize * 4]);
        }
        self.queue.write_texture(
            wgpu::ImageCopyTexture {
                texture: &source_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &padded,
            wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(aligned_row),
                rows_per_image: Some(tex_h),
            },
            wgpu::Extent3d {
                width: tex_w,
                height: tex_h,
                depth_or_array_layers: 1,
            },
        );

        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("pdfdecomp-compositor-bg"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(
                        &source_texture.create_view(&wgpu::TextureViewDescriptor::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });

        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("pdfdecomp-compositor-target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());

        let solid_buffer = if input.solid.is_empty() {
            None
        } else {
            Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("pdfdecomp-solid-vb"),
                size: (input.solid.len() * std::mem::size_of::<SolidVertex>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }))
        };
        if let Some(buffer) = &solid_buffer {
            self.queue.write_buffer(buffer, 0, cast_slice(input.solid));
        }
        let tex_buffer = if input.textured.is_empty() {
            None
        } else {
            Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("pdfdecomp-tex-vb"),
                size: (input.textured.len() * std::mem::size_of::<TexVertex>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }))
        };
        if let Some(buffer) = &tex_buffer {
            self.queue.write_buffer(buffer, 0, cast_slice(input.textured));
        }

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("pdfdecomp-compositor-encoder"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("pdfdecomp-compositor-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.09,
                            g: 0.11,
                            b: 0.14,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_bind_group(0, &bind_group, &[]);
            if let Some(buffer) = &solid_buffer {
                pass.set_pipeline(&self.solid_pipeline);
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..input.solid.len() as u32, 0..1);
            }
            if let Some(buffer) = &tex_buffer {
                pass.set_pipeline(&self.tex_pipeline);
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..input.textured.len() as u32, 0..1);
            }
        }

        let bytes_per_row = (width * 4 + 255) & !255;
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pdfdecomp-compositor-readback"),
            size: bytes_per_row as u64 * height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::ImageCopyTexture {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::ImageCopyBuffer {
                buffer: &readback,
                layout: wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|err| format!("readback channel closed: {err}"))?
            .map_err(|err| format!("readback map failed: {err}"))?;

        let mapped = slice.get_mapped_range();
        let mut out = vec![0u8; width as usize * height as usize * 4];
        for y in 0..height as usize {
            let src = y * bytes_per_row as usize;
            let dst = y * width as usize * 4;
            out[dst..dst + width as usize * 4]
                .copy_from_slice(&mapped[src..src + width as usize * 4]);
        }
        drop(mapped);
        readback.unmap();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::push_solid_quad;
    use crate::push_tex_quad;

    fn solid_quad(color: [f32; 4]) -> Vec<SolidVertex> {
        let mut out = Vec::new();
        push_solid_quad(&mut out, 0.0, 0.0, 32.0, 32.0, color);
        out
    }

    fn tex_quad() -> Vec<TexVertex> {
        let mut out = Vec::new();
        push_tex_quad(
            &mut out,
            0.0,
            0.0,
            32.0,
            32.0,
            [0.0, 0.0, 1.0, 1.0],
            [1.0, 1.0, 1.0, 1.0],
        );
        out
    }

    fn pixel(data: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * width + x) * 4) as usize;
        [data[i], data[i + 1], data[i + 2], data[i + 3]]
    }

    #[test]
    fn wgpu_compositor_draws_solid_and_textured_quads() {
        let compositor = match WgpuCompositor::new() {
            Ok(c) => c,
            Err(err) => {
                eprintln!("skipping wgpu test: {err}");
                return;
            }
        };
        let texture = vec![0u8, 0, 255, 255].repeat(4);
        let solid = solid_quad([1.0, 0.0, 0.0, 1.0]);
        let textured = tex_quad();
        let out = compositor
            .render(&CompositorInput {
                width: 32,
                height: 32,
                solid: &solid,
                textured: &textured,
                texture_rgba: &texture,
                texture_width: 2,
                texture_height: 2,
            })
            .expect("render");
        assert_eq!(out.len(), 32 * 32 * 4);
        let p = pixel(&out, 32, 16, 16);
        assert!(p[2] > 240 && p[0] < 16, "expected blue textured pixel, got {p:?}");

        let out_solid = compositor
            .render(&CompositorInput {
                width: 32,
                height: 32,
                solid: &solid,
                textured: &[],
                texture_rgba: &texture,
                texture_width: 2,
                texture_height: 2,
            })
            .expect("render solid");
        let p2 = pixel(&out_solid, 32, 16, 16);
        assert!(p2[0] > 240 && p2[2] < 16, "expected red solid pixel, got {p2:?}");
    }
}
