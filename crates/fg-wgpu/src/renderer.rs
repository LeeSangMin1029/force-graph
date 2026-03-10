/// Stable GPU plumbing: struct, buffer creation, camera upload, render pass.
///
/// All tunable logic (node sizing, colors, highlight, hit-test) lives in
/// `scene.rs` so you never need to touch this file for visual tweaks.

use fg_core::Graph;
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use crate::color::pseudo_random;
use crate::geometry::{EdgeVertex, NodeInstance, StarInstance, QUAD_INDICES, QUAD_VERTICES};
use crate::pipeline::{self, CameraBindings};
// Re-export NodeInfo so app.rs can use `crate::renderer::NodeInfo`.
pub use crate::scene::NodeInfo;
use crate::scene::{
    self, STAR_COUNT,
    build_edge_verts, build_node_infos, build_node_instances, compute_degrees,
    highlight_edges, highlight_nodes,
};

// ---------------------------------------------------------------------------
// Renderer
// ---------------------------------------------------------------------------

/// Core rendering state for the 3D force-directed graph.
///
/// Manages pipelines, vertex/instance buffers, and the camera uniform
/// for nodes (instanced billboard quads), edges (`LineList`), and
/// background star particles.
pub struct GraphRenderer {
    // Node pipeline
    node_pipeline: wgpu::RenderPipeline,
    node_instance_buf: wgpu::Buffer,
    node_quad_vb: wgpu::Buffer,
    node_quad_ib: wgpu::Buffer,
    node_count: u32,

    // Edge pipeline
    edge_pipeline: wgpu::RenderPipeline,
    edge_vertex_buf: wgpu::Buffer,
    edge_vertex_count: u32,

    // Star pipeline
    star_pipeline: wgpu::RenderPipeline,
    star_instance_buf: wgpu::Buffer,
    star_quad_vb: wgpu::Buffer,
    star_quad_ib: wgpu::Buffer,
    star_count: u32,

    // Camera uniform
    camera: CameraBindings,

    // Scene data (owned here, logic in scene.rs)
    node_infos: Vec<NodeInfo>,
    base_instances: Vec<NodeInstance>,
    base_edge_verts: Vec<EdgeVertex>,
    edge_endpoints: Vec<(usize, usize)>,
}

impl GraphRenderer {
    /// Build the renderer from a laid-out graph.
    pub fn new(
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        sample_count: u32,
        graph: &Graph,
    ) -> Self {
        // ---- Pipelines ---------------------------------------------------------
        let camera = CameraBindings::new(device);
        let node_pipeline =
            pipeline::create_node_pipeline(device, &camera.pipeline_layout, format, sample_count);
        let edge_pipeline =
            pipeline::create_edge_pipeline(device, &camera.pipeline_layout, format, sample_count);
        let star_pipeline =
            pipeline::create_star_pipeline(device, &camera.pipeline_layout, format, sample_count);

        // ---- Quad buffers ------------------------------------------------------
        let make_quad_buffers = |label: &str| {
            let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(&format!("{label}_quad_vb")),
                contents: bytemuck::cast_slice(&QUAD_VERTICES),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(&format!("{label}_quad_ib")),
                contents: bytemuck::cast_slice(&QUAD_INDICES),
                usage: wgpu::BufferUsages::INDEX,
            });
            (vb, ib)
        };

        // ---- Scene data (delegated to scene.rs) --------------------------------
        let degrees = compute_degrees(graph);
        let max_degree = degrees.iter().copied().max().unwrap_or(1);

        let node_instances = build_node_instances(graph, &degrees, max_degree);
        let node_instance_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("node_instance_buf"),
            contents: bytemuck::cast_slice(&node_instances),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });
        let (node_quad_vb, node_quad_ib) = make_quad_buffers("node");
        #[expect(clippy::cast_precision_loss, reason = "node count fits in f32")]
        let node_count = graph.node_count() as u32;

        let (edge_verts, edge_endpoints) = build_edge_verts(graph, &degrees, max_degree);
        let edge_vertex_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("edge_vertex_buf"),
            contents: bytemuck::cast_slice(&edge_verts),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });
        #[expect(clippy::cast_precision_loss, reason = "edge vertex count fits in f32")]
        let edge_vertex_count = edge_verts.len() as u32;

        // ---- Stars -------------------------------------------------------------
        let star_instances: Vec<StarInstance> = (0..STAR_COUNT)
            .map(|i| {
                let base = i * 3;
                let x = (pseudo_random(base) - 0.5) * 2000.0;
                let y = (pseudo_random(base + 1) - 0.5) * 2000.0;
                let z = (pseudo_random(base + 2) - 0.5) * 2000.0;
                let brightness = 0.2 + pseudo_random(base + 100) * 0.8;
                StarInstance {
                    position: [x, y, z],
                    brightness,
                }
            })
            .collect();
        let star_instance_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("star_instance_buf"),
            contents: bytemuck::cast_slice(&star_instances),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let (star_quad_vb, star_quad_ib) = make_quad_buffers("star");

        // ---- Node info ---------------------------------------------------------
        let node_infos = build_node_infos(graph, &degrees);

        Self {
            node_pipeline,
            node_instance_buf,
            node_quad_vb,
            node_quad_ib,
            node_count,

            edge_pipeline,
            edge_vertex_buf,
            edge_vertex_count,

            star_pipeline,
            star_instance_buf,
            star_quad_vb,
            star_quad_ib,
            star_count: STAR_COUNT,

            camera,

            node_infos,
            base_instances: node_instances,
            base_edge_verts: edge_verts,
            edge_endpoints,
        }
    }

    // ---- Camera ----------------------------------------------------------------

    /// Upload the view-projection and view matrices to the camera uniform.
    pub fn update_camera(
        &self,
        queue: &wgpu::Queue,
        vp_matrix: &Mat4,
        view_matrix: &Mat4,
    ) {
        let mut data = [0u8; 128];
        data[..64].copy_from_slice(bytemuck::cast_slice(&vp_matrix.to_cols_array()));
        data[64..].copy_from_slice(bytemuck::cast_slice(&view_matrix.to_cols_array()));
        queue.write_buffer(&self.camera.uniform_buf, 0, &data);
    }

    // ---- Accessors (delegate to scene data) ------------------------------------

    pub fn node_info(&self, index: usize) -> Option<&NodeInfo> {
        self.node_infos.get(index)
    }

    pub fn node_count_val(&self) -> usize {
        self.node_infos.len()
    }

    pub fn hit_test(&self, ray_origin: Vec3, ray_dir: Vec3) -> Option<usize> {
        scene::hit_test(&self.node_infos, ray_origin, ray_dir)
    }

    // ---- Live color update ------------------------------------------------------

    /// Rebuild node instance colors from the global color settings.
    pub fn rebuild_colors(&mut self, queue: &wgpu::Queue, graph: &Graph) {
        let degrees = compute_degrees(graph);
        let max_degree = degrees.iter().copied().max().unwrap_or(1);
        self.base_instances = build_node_instances(graph, &degrees, max_degree);
        queue.write_buffer(
            &self.node_instance_buf,
            0,
            bytemuck::cast_slice(&self.base_instances),
        );
    }

    // ---- Highlight (delegate to scene.rs) --------------------------------------

    pub fn set_highlight(&mut self, queue: &wgpu::Queue, selected: Option<usize>) {
        let instances = highlight_nodes(&self.base_instances, &self.node_infos, selected);
        queue.write_buffer(&self.node_instance_buf, 0, bytemuck::cast_slice(&instances));

        let edge_verts = highlight_edges(&self.base_edge_verts, &self.edge_endpoints, selected);
        queue.write_buffer(&self.edge_vertex_buf, 0, bytemuck::cast_slice(&edge_verts));
    }

    // ---- Render pass -----------------------------------------------------------

    /// Record draw commands: edges (back) -> stars -> nodes (front).
    pub fn render<'a>(&'a self, rpass: &mut wgpu::RenderPass<'a>) {
        rpass.set_pipeline(&self.edge_pipeline);
        rpass.set_bind_group(0, &self.camera.bind_group, &[]);
        rpass.set_vertex_buffer(0, self.edge_vertex_buf.slice(..));
        rpass.draw(0..self.edge_vertex_count, 0..1);

        rpass.set_pipeline(&self.star_pipeline);
        rpass.set_bind_group(0, &self.camera.bind_group, &[]);
        rpass.set_vertex_buffer(0, self.star_quad_vb.slice(..));
        rpass.set_vertex_buffer(1, self.star_instance_buf.slice(..));
        rpass.set_index_buffer(self.star_quad_ib.slice(..), wgpu::IndexFormat::Uint16);
        rpass.draw_indexed(0..6, 0, 0..self.star_count);

        rpass.set_pipeline(&self.node_pipeline);
        rpass.set_bind_group(0, &self.camera.bind_group, &[]);
        rpass.set_vertex_buffer(0, self.node_quad_vb.slice(..));
        rpass.set_vertex_buffer(1, self.node_instance_buf.slice(..));
        rpass.set_index_buffer(self.node_quad_ib.slice(..), wgpu::IndexFormat::Uint16);
        rpass.draw_indexed(0..6, 0, 0..self.node_count);
    }
}
