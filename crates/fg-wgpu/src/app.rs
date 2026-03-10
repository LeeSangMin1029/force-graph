use std::sync::Arc;

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowAttributes, WindowId};

use crate::camera::OrbitCamera;
use crate::gpu::GpuContext;
use crate::renderer::GraphRenderer;

const ROTATE_SENSITIVITY: f32 = 0.005;
const ZOOM_SENSITIVITY: f32 = 0.1;

/// Active rendering state, initialised once the window is created.
struct AppState {
    window: Arc<Window>,
    gpu: GpuContext,
    renderer: GraphRenderer,
    camera: OrbitCamera,
    cursor_pos: Option<(f64, f64)>,
    last_mouse: Option<(f64, f64)>,
    dragging: bool,
    panning: bool,
    mouse_press_pos: Option<(f64, f64)>,
    selected_node: Option<usize>,
    /// Throttle counter for hover hit-testing (used on wasm32 only).
    #[cfg_attr(not(target_arch = "wasm32"), expect(dead_code))]
    hover_counter: u32,
    /// Camera distance at initialization for zoom percentage (used on wasm32 only).
    #[cfg_attr(not(target_arch = "wasm32"), expect(dead_code))]
    initial_distance: f32,
    /// Tracks color generation for live color updates.
    color_gen: u32,
    #[cfg(not(target_arch = "wasm32"))]
    last_frame: std::time::Instant,
    #[cfg(target_arch = "wasm32")]
    last_frame: f64, // performance.now() in ms
}

impl AppState {
    fn now_secs(&self) -> f32 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let now = std::time::Instant::now();
            now.duration_since(self.last_frame).as_secs_f32()
        }
        #[cfg(target_arch = "wasm32")]
        {
            let now = web_sys::window()
                .and_then(|w| w.performance())
                .map_or(0.0, |p| p.now());
            #[expect(clippy::cast_possible_truncation, reason = "dt is small")]
            let dt = ((now - self.last_frame) / 1000.0) as f32;
            dt
        }
    }

    fn update_timestamp(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.last_frame = std::time::Instant::now();
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.last_frame = web_sys::window()
                .and_then(|w| w.performance())
                .map_or(0.0, |p| p.now());
        }
    }
}

/// Top-level application that owns the graph data and defers GPU init to `resumed`.
pub struct App {
    graph: fg_core::Graph,
    state: Option<AppState>,
}

impl App {
    pub fn new(graph: fg_core::Graph) -> Self {
        Self { graph, state: None }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let mut attrs = WindowAttributes::default()
            .with_title("Force Graph 3D");

        #[cfg(not(target_arch = "wasm32"))]
        {
            attrs = attrs.with_inner_size(LogicalSize::new(1600, 900));
        }

        #[cfg(target_arch = "wasm32")]
        {
            use winit::platform::web::WindowAttributesExtWebSys;
            // Attach to existing canvas#graph in the HTML page.
            let canvas = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.get_element_by_id("graph"))
                .and_then(|e| {
                    use wasm_bindgen::JsCast;
                    e.dyn_into::<web_sys::HtmlCanvasElement>().ok()
                });
            if let Some(canvas) = canvas {
                attrs = attrs.with_canvas(Some(canvas));
            }
        }

        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("failed to create window"),
        );

        // On native use pollster, on web use spawn_local to init async.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let gpu = pollster::block_on(GpuContext::new(window.clone()));
            self.finish_init(window, gpu);
        }

        #[cfg(target_arch = "wasm32")]
        {
            // We need to move pieces into the async block.
            // Since ApplicationHandler is sync, we use a shared pointer trick.
            // For simplicity, do a blocking-ish approach with spawn_local.
            let win = window.clone();
            // Store window early so we can request_redraw later.
            let graph_clone = self.graph.clone();
            let state_ptr = &mut self.state as *mut Option<AppState>;
            // SAFETY: spawn_local runs synchronously on the microtask queue,
            // and we only access state_ptr within the same event loop tick.
            wasm_bindgen_futures::spawn_local(async move {
                let gpu = GpuContext::new(win.clone()).await;
                let renderer = GraphRenderer::new(
                    &gpu.device,
                    &gpu.queue,
                    gpu.surface_format.add_srgb_suffix(),
                    gpu.sample_count,
                    &graph_clone,
                );
                let graph_bounds = compute_graph_bounds(&graph_clone);
                let mut camera = OrbitCamera::new(graph_bounds);
                camera.resize(gpu.size.width, gpu.size.height);

                let initial_distance = camera.distance;
                let app_state = AppState {
                    window: win.clone(),
                    gpu,
                    renderer,
                    camera,
                    cursor_pos: None,
                    last_mouse: None,
                    dragging: false,
                    panning: false,
                    mouse_press_pos: None,
                    selected_node: None,
                    hover_counter: 0,
                    color_gen: 0,
                    initial_distance,
                    last_frame: web_sys::window()
                        .and_then(|w| w.performance())
                        .map_or(0.0, |p| p.now()),
                };
                unsafe { *state_ptr = Some(app_state); }
                win.request_redraw();
            });
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _id: WindowId,
        event: WindowEvent,
    ) {
        let Some(state) = self.state.as_mut() else {
            return;
        };

        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }

            #[cfg(not(target_arch = "wasm32"))]
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed =>
            {
                if event.logical_key == Key::Named(NamedKey::Escape) {
                    event_loop.exit();
                }
            }

            WindowEvent::Resized(new_size) => {
                state.gpu.resize(new_size);
                state.camera.resize(new_size.width, new_size.height);
            }

            WindowEvent::MouseInput {
                state: btn_state,
                button,
                ..
            } => {
                let pressed = btn_state == ElementState::Pressed;
                match button {
                    MouseButton::Left => {
                        if pressed {
                            state.mouse_press_pos = state.last_mouse;
                            state.dragging = true;
                            state.camera.auto_rotate = false;
                        } else {
                            state.dragging = false;
                            // Detect click (not drag) — mouse moved < 5px.
                            if let (Some((px, py)), Some((rx, ry))) =
                                (state.mouse_press_pos, state.last_mouse)
                            {
                                let dist_sq = (rx - px) * (rx - px) + (ry - py) * (ry - py);
                                if dist_sq < 25.0 {
                                    handle_click(state, rx, ry);
                                }
                            }
                            state.mouse_press_pos = None;
                        }
                    }
                    MouseButton::Middle => {
                        state.panning = pressed;
                    }
                    _ => {}
                }
                if !pressed {
                    state.last_mouse = None;
                }
            }

            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = (position.x, position.y);

                if let Some((lx, ly)) = state.last_mouse {
                    #[expect(
                        clippy::cast_possible_truncation,
                        reason = "mouse deltas are small enough for f32"
                    )]
                    let (dx, dy) = ((x - lx) as f32, (y - ly) as f32);

                    if state.dragging {
                        state
                            .camera
                            .rotate(dx * ROTATE_SENSITIVITY, dy * ROTATE_SENSITIVITY);
                    }
                    if state.panning {
                        state.camera.pan(dx, dy);
                    }
                }

                state.cursor_pos = Some((x, y));
                state.last_mouse = Some((x, y));

                // Hover tooltip: throttled hit test every 4th cursor event
                #[cfg(target_arch = "wasm32")]
                {
                    state.hover_counter = state.hover_counter.wrapping_add(1);
                    if !state.dragging && !state.panning && state.hover_counter % 4 == 0 {
                        hover_hit_test(state, x, y);
                    }
                }
            }

            WindowEvent::MouseWheel { delta, .. } => {
                let scroll = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(pos) => {
                        #[expect(
                            clippy::cast_possible_truncation,
                            reason = "pixel scroll delta fits in f32"
                        )]
                        let v = pos.y as f32;
                        v / 50.0
                    }
                };
                let zoom_amount = scroll * state.camera.distance * ZOOM_SENSITIVITY;
                state.camera.zoom(zoom_amount);
            }

            WindowEvent::RedrawRequested => {
                // Check if node color changed via JS set_node_color().
                let cgen = crate::color::node_color_generation();
                if cgen != state.color_gen {
                    state.color_gen = cgen;
                    state.renderer.rebuild_colors(&state.gpu.queue, &self.graph);
                }

                let dt = state.now_secs();
                state.update_timestamp();

                state.camera.update(dt);

                let vp = state.camera.view_projection();
                let view = state.camera.view_matrix();
                state
                    .renderer
                    .update_camera(&state.gpu.queue, &vp, &view);

                let surface_texture = match state.gpu.surface.get_current_texture() {
                    Ok(tex) => tex,
                    Err(wgpu::SurfaceError::Timeout) => return,
                    Err(e) => {
                        log::error!("surface error: {e}");
                        return;
                    }
                };

                let target = surface_texture.texture.create_view(
                    &wgpu::TextureViewDescriptor {
                        format: Some(state.gpu.surface_format.add_srgb_suffix()),
                        ..Default::default()
                    },
                );

                let mut encoder = state
                    .gpu
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("frame_encoder"),
                    });

                {
                    let mut rpass =
                        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("main_pass"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: &state.gpu.msaa_texture,
                                resolve_target: Some(&target),
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                    store: wgpu::StoreOp::Discard,
                                },
                            })],
                            depth_stencil_attachment: Some(
                                wgpu::RenderPassDepthStencilAttachment {
                                    view: &state.gpu.depth_texture,
                                    depth_ops: Some(wgpu::Operations {
                                        load: wgpu::LoadOp::Clear(1.0),
                                        store: wgpu::StoreOp::Discard,
                                    }),
                                    stencil_ops: None,
                                },
                            ),
                            timestamp_writes: None,
                            occlusion_query_set: None,
                        });

                    state.renderer.render(&mut rpass);
                }

                state.gpu.queue.submit(std::iter::once(encoder.finish()));
                #[cfg(not(target_arch = "wasm32"))]
                state.window.pre_present_notify();
                surface_texture.present();

                // Update zoom indicator
                #[cfg(target_arch = "wasm32")]
                update_zoom_indicator(state);

                state.window.request_redraw();
            }

            _ => {}
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl App {
    fn finish_init(&mut self, window: Arc<Window>, gpu: GpuContext) {
        let renderer = GraphRenderer::new(
            &gpu.device,
            &gpu.queue,
            gpu.surface_format,
            gpu.sample_count,
            &self.graph,
        );

        let graph_bounds = compute_graph_bounds(&self.graph);
        let mut camera = OrbitCamera::new(graph_bounds);
        camera.resize(gpu.size.width, gpu.size.height);

        let initial_distance = camera.distance;
        self.state = Some(AppState {
            window: window.clone(),
            gpu,
            renderer,
            camera,
            cursor_pos: None,
            last_mouse: None,
            dragging: false,
            panning: false,
            mouse_press_pos: None,
            selected_node: None,
            hover_counter: 0,
            color_gen: 0,
            initial_distance,
            last_frame: std::time::Instant::now(),
        });

        window.request_redraw();
    }
}

/// Compute the approximate bounding-sphere radius of the graph from the origin.
pub fn compute_graph_bounds(graph: &fg_core::Graph) -> f32 {
    let max_dist_sq = graph
        .nodes
        .iter()
        .map(|n| n.x * n.x + n.y * n.y + n.z * n.z)
        .fold(0.0_f64, f64::max);

    #[expect(
        clippy::cast_possible_truncation,
        reason = "graph bounds are within f32 range for rendering"
    )]
    let bounds = max_dist_sq.sqrt() as f32;

    bounds.max(1.0)
}

/// Run the interactive 3D graph viewer (native entry point).
#[cfg(not(target_arch = "wasm32"))]
pub fn run(graph: fg_core::Graph) {
    let event_loop = EventLoop::new().expect("failed to create event loop");
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App::new(graph);
    event_loop.run_app(&mut app).expect("event loop error");
}

/// Handle a click on the graph canvas.
fn handle_click(state: &mut AppState, x: f64, y: f64) {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "screen coords fit in f32"
    )]
    let (sx, sy) = (x as f32, y as f32);
    #[expect(
        clippy::cast_precision_loss,
        reason = "window size fits in f32"
    )]
    let (w, h) = (state.gpu.size.width as f32, state.gpu.size.height as f32);

    let (ray_origin, ray_dir) = state.camera.screen_to_ray(sx, sy, w, h);
    let hit = state.renderer.hit_test(ray_origin, ray_dir);

    if hit == state.selected_node && hit.is_some() {
        // Click same node again -> deselect.
        state.selected_node = None;
        state.renderer.set_highlight(&state.gpu.queue, None);
    } else {
        state.selected_node = hit;
        state.renderer.set_highlight(&state.gpu.queue, hit);
    }

    // Update UI.
    update_sidebar(state);
}

/// Update sidebar / info display based on current selection.
fn update_sidebar(state: &AppState) {
    match state.selected_node {
        Some(idx) => {
            if let Some(info) = state.renderer.node_info(idx) {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    eprintln!("--- Selected: {} ---", info.name);
                    eprintln!("  File: {}", info.file);
                    eprintln!("  Kind: {}", info.kind);
                    if !info.functions.is_empty() {
                        eprintln!("  Functions ({}):", info.functions.len());
                        for f in &info.functions {
                            eprintln!("    - {f}");
                        }
                    }
                    eprintln!("  Connections: {}", info.neighbors.len());
                }
                #[cfg(target_arch = "wasm32")]
                {
                    update_sidebar_dom(info);
                }
            }
        }
        None => {
            #[cfg(not(target_arch = "wasm32"))]
            eprintln!("--- Deselected ---");
            #[cfg(target_arch = "wasm32")]
            hide_sidebar_dom();
        }
    }
}

/// Update the sidebar DOM element (wasm32 only).
#[cfg(target_arch = "wasm32")]
fn update_sidebar_dom(info: &crate::renderer::NodeInfo) {
    use std::fmt::Write;

    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };

    let sidebar = match document.get_element_by_id("sidebar") {
        Some(el) => el,
        None => return,
    };

    let mut html = String::new();
    let _ = write!(html, "<h3>{}</h3>", info.name);
    let _ = write!(html, "<div class=\"meta\">📁 {}</div>", info.file);
    let _ = write!(html, "<div class=\"meta\">🏷 {}</div>", info.kind);
    let _ = write!(
        html,
        "<div class=\"meta\">🔗 {} connections</div>",
        info.neighbors.len()
    );

    if !info.functions.is_empty() {
        let _ = write!(
            html,
            "<div class=\"fn-header\">Functions ({})</div><ul class=\"fn-list\">",
            info.functions.len()
        );
        for f in &info.functions {
            let _ = write!(html, "<li>{f}</li>");
        }
        let _ = write!(html, "</ul>");
    }

    sidebar.set_inner_html(&html);
    let _ = sidebar
        .class_list()
        .add_1("visible");
}

/// Hide the sidebar DOM element (wasm32 only).
#[cfg(target_arch = "wasm32")]
fn hide_sidebar_dom() {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    if let Some(sidebar) = document.get_element_by_id("sidebar") {
        let _ = sidebar.class_list().remove_1("visible");
    }
}

/// Perform a hover hit test and update the tooltip DOM element.
#[cfg(target_arch = "wasm32")]
fn hover_hit_test(state: &AppState, x: f64, y: f64) {
    #[expect(clippy::cast_possible_truncation, reason = "screen coords fit in f32")]
    let (sx, sy) = (x as f32, y as f32);
    #[expect(clippy::cast_precision_loss, reason = "window size fits in f32")]
    let (w, h) = (state.gpu.size.width as f32, state.gpu.size.height as f32);

    let (ray_origin, ray_dir) = state.camera.screen_to_ray(sx, sy, w, h);
    let hit = state.renderer.hit_test(ray_origin, ray_dir);

    match hit {
        Some(idx) => {
            if let Some(info) = state.renderer.node_info(idx) {
                show_tooltip(&info.name, x, y);
            }
        }
        None => hide_tooltip(),
    }
}

#[cfg(target_arch = "wasm32")]
fn show_tooltip(name: &str, x: f64, y: f64) {
    use wasm_bindgen::JsCast;

    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let Some(el) = document.get_element_by_id("tooltip") else {
        return;
    };
    el.set_inner_html(name);
    let style = el.unchecked_ref::<web_sys::HtmlElement>().style();
    let _ = style.set_property("left", &format!("{:.0}px", x + 15.0));
    let _ = style.set_property("top", &format!("{:.0}px", y + 15.0));
    let _ = style.set_property("display", "block");
}

#[cfg(target_arch = "wasm32")]
fn hide_tooltip() {
    use wasm_bindgen::JsCast;

    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    if let Some(el) = document.get_element_by_id("tooltip") {
        let _ = el
            .unchecked_ref::<web_sys::HtmlElement>()
            .style()
            .set_property("display", "none");
    }
}

/// Update the zoom level indicator in the `#info` DOM element.
#[cfg(target_arch = "wasm32")]
fn update_zoom_indicator(state: &AppState) {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let Some(el) = document.get_element_by_id("info") else {
        return;
    };

    // Zoom percentage: initial_distance / current_distance * 100
    #[expect(
        clippy::cast_possible_truncation,
        reason = "zoom percentage is small enough for i32"
    )]
    let zoom_pct = (state.initial_distance / state.camera.distance * 100.0) as i32;

    // Get existing project name from projName element
    let proj_name = document
        .get_element_by_id("projName")
        .map_or_else(String::new, |e| e.inner_html());

    el.set_inner_html(&format!("{proj_name} — {zoom_pct}% zoom"));
}

/// Run the interactive 3D graph viewer (web entry point).
#[cfg(target_arch = "wasm32")]
pub fn run(graph: fg_core::Graph) {
    let event_loop = EventLoop::new().expect("failed to create event loop");
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App::new(graph);
    event_loop.run_app(&mut app).expect("event loop error");
}
