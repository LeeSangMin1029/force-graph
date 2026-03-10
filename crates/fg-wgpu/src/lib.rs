pub mod app;
pub mod camera;
pub mod color;
pub mod geometry;
pub mod gpu;
pub mod pipeline;
pub mod renderer;
pub mod scene;

#[cfg(not(target_arch = "wasm32"))]
pub mod serve;

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

/// Set node color (RGB + glow alpha) from JS. Values 0.0..1.0.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn set_node_color(r: f32, g: f32, b: f32, alpha: f32) {
    color::set_node_color(r, g, b, alpha);
}

/// WASM entry point for pre-processed graph (already laid out by server).
///
/// Skips clustering and layout since the server already did it.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn start_ready(graph_json: &str) {
    console_error_panic_hook::set_once();
    console_log::init_with_level(log::Level::Warn).ok();

    let graph: fg_core::Graph =
        serde_json::from_str(graph_json).expect("invalid graph JSON");

    app::run(graph);
}

/// WASM entry point for JSONL input (v-hnsw export).
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn start_jsonl(jsonl_text: &str) {
    console_error_panic_hook::set_once();
    console_log::init_with_level(log::Level::Warn).ok();

    let mut graph = fg_core::parse_jsonl(jsonl_text).expect("invalid JSONL");

    fg_core::label_propagation(&mut graph, 20);
    fg_core::force_layout_3d(&mut graph, &fg_core::LayoutConfig::default());

    app::run(graph);
}
