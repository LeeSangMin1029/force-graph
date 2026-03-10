/// Shader sources and pipeline construction helpers.

use crate::geometry::{
    EdgeVertex, NodeInstance, QuadVertex, StarInstance,
    additive_blend, alpha_blend,
};

pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

// ---------------------------------------------------------------------------
// Shaders (WGSL)
// ---------------------------------------------------------------------------

pub const NODE_SHADER: &str = r"
struct CameraUniform {
    vp: mat4x4<f32>,
    view: mat4x4<f32>,
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

struct QuadInput {
    @location(0) offset: vec2<f32>,
};

struct InstanceInput {
    @location(1) position: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) size: f32,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
};

// Maximum angular half-size (half / depth). Controls the largest a node
// can appear on screen regardless of zoom.  0.03 ≈ ~36 px radius at 1080p.
const MAX_ANGULAR: f32 = 0.03;

@vertex
fn vs_main(quad: QuadInput, inst: InstanceInput) -> VsOut {
    // View-space depth (positive = in front of camera, RH convention).
    let depth = -(camera.view[0].z * inst.position.x
                + camera.view[1].z * inst.position.y
                + camera.view[2].z * inst.position.z
                + camera.view[3].z);
    // Clamp world-space half-size so angular size stays bounded.
    let max_half = MAX_ANGULAR * max(depth, 0.1);
    let half = min(inst.size * 0.5, max_half);

    // Extract right/up from view matrix (transposed rotation part).
    let right = vec3<f32>(camera.view[0].x, camera.view[1].x, camera.view[2].x);
    let up    = vec3<f32>(camera.view[0].y, camera.view[1].y, camera.view[2].y);
    let world_pos = inst.position
        + right * (quad.offset.x * half)
        + up    * (quad.offset.y * half);

    var out: VsOut;
    out.clip_pos = camera.vp * vec4<f32>(world_pos, 1.0);
    out.color = inst.color;
    out.uv = quad.offset;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let dist = length(in.uv);
    if dist > 1.0 {
        discard;
    }
    if dist > 1.0 {
        discard;
    }
    // Glowing dot: bright white core, color-tinted glow fading to edge.
    let glow = 1.0 - dist;                               // linear 1→0
    let bright = glow * glow * glow;                      // sharp bright core
    let col = mix(in.color.rgb, vec3<f32>(1.0), bright);  // white center → color edge
    let alpha = glow * glow * in.color.a;                 // quadratic fade
    return vec4<f32>(col, alpha);
}
";

pub const EDGE_SHADER: &str = r"
struct CameraUniform {
    vp: mat4x4<f32>,
    view: mat4x4<f32>,
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(@location(0) position: vec3<f32>, @location(1) color: vec4<f32>) -> VsOut {
    var out: VsOut;
    out.clip_pos = camera.vp * vec4<f32>(position, 1.0);
    out.color = color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return in.color;
}
";

pub const STAR_SHADER: &str = r"
struct CameraUniform {
    vp: mat4x4<f32>,
    view: mat4x4<f32>,
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

struct QuadInput {
    @location(0) offset: vec2<f32>,
};

struct InstanceInput {
    @location(1) position: vec3<f32>,
    @location(2) brightness: f32,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) brightness: f32,
    @location(1) uv: vec2<f32>,
};

@vertex
fn vs_main(quad: QuadInput, inst: InstanceInput) -> VsOut {
    let size = 0.3 + inst.brightness * 0.7;
    let half = size * 0.5;
    let right = vec3<f32>(camera.view[0].x, camera.view[1].x, camera.view[2].x);
    let up    = vec3<f32>(camera.view[0].y, camera.view[1].y, camera.view[2].y);
    let world_pos = inst.position
        + right * (quad.offset.x * half)
        + up    * (quad.offset.y * half);

    var out: VsOut;
    out.clip_pos = camera.vp * vec4<f32>(world_pos, 1.0);
    out.brightness = inst.brightness;
    out.uv = quad.offset;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let dist = length(in.uv);
    if dist > 1.0 {
        discard;
    }
    let glow = 1.0 - dist;
    let alpha = glow * glow * in.brightness * 0.6;
    return vec4<f32>(0.7, 0.8, 1.0, alpha);
}
";

// ---------------------------------------------------------------------------
// Pipeline builders
// ---------------------------------------------------------------------------

/// Shared camera bind group layout + bind group + pipeline layout.
pub struct CameraBindings {
    pub bind_group: wgpu::BindGroup,
    pub uniform_buf: wgpu::Buffer,
    pub pipeline_layout: wgpu::PipelineLayout,
}

impl CameraBindings {
    pub fn new(device: &wgpu::Device) -> Self {
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera_uniform"),
            size: 128, // two Mat4 (vp + view)
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("camera_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(128),
                },
                count: None,
            }],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("camera_bg"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("graph_pipeline_layout"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });

        Self {
            bind_group,
            uniform_buf,
            pipeline_layout,
        }
    }
}

/// Create the node render pipeline (instanced billboard quads, additive blend).
pub fn create_node_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    sample_count: u32,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("node_shader"),
        source: wgpu::ShaderSource::Wgsl(NODE_SHADER.into()),
    });

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("node_pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[
                wgpu::VertexBufferLayout {
                    array_stride: size_of::<QuadVertex>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2],
                },
                wgpu::VertexBufferLayout {
                    array_stride: size_of::<NodeInstance>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        1 => Float32x3,
                        2 => Float32x4,
                        3 => Float32,
                    ],
                },
            ],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(additive_blend()),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(depth_stencil(false)),
        multisample: multisample(sample_count),
        multiview: None,
        cache: None,
    })
}

/// Create the edge render pipeline (LineList, additive blend).
pub fn create_edge_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    sample_count: u32,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("edge_shader"),
        source: wgpu::ShaderSource::Wgsl(EDGE_SHADER.into()),
    });

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("edge_pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[wgpu::VertexBufferLayout {
                array_stride: size_of::<EdgeVertex>() as wgpu::BufferAddress,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x3,
                    1 => Float32x4,
                ],
            }],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(additive_blend()),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::LineList,
            front_face: wgpu::FrontFace::Ccw,
            ..Default::default()
        },
        depth_stencil: Some(depth_stencil(false)),
        multisample: multisample(sample_count),
        multiview: None,
        cache: None,
    })
}

/// Create the star render pipeline (instanced billboard quads, alpha blend).
pub fn create_star_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    sample_count: u32,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("star_shader"),
        source: wgpu::ShaderSource::Wgsl(STAR_SHADER.into()),
    });

    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("star_pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[
                wgpu::VertexBufferLayout {
                    array_stride: size_of::<QuadVertex>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2],
                },
                wgpu::VertexBufferLayout {
                    array_stride: size_of::<StarInstance>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        1 => Float32x3,
                        2 => Float32,
                    ],
                },
            ],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(alpha_blend()),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(depth_stencil(false)),
        multisample: multisample(sample_count),
        multiview: None,
        cache: None,
    })
}

// ---------------------------------------------------------------------------
// Shared pipeline state helpers
// ---------------------------------------------------------------------------

fn depth_stencil(write: bool) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: DEPTH_FORMAT,
        depth_write_enabled: write,
        depth_compare: wgpu::CompareFunction::LessEqual,
        stencil: wgpu::StencilState::default(),
        bias: wgpu::DepthBiasState::default(),
    }
}

fn multisample(count: u32) -> wgpu::MultisampleState {
    wgpu::MultisampleState {
        count,
        mask: !0,
        alpha_to_coverage_enabled: false,
    }
}
