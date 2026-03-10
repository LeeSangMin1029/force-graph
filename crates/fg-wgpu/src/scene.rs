/// Scene-level tuning: node sizing, edge alpha, highlight effects, hit-testing.
///
/// This module contains all the "artistic" parameters and logic that
/// change frequently during development.  The stable GPU plumbing
/// lives in `renderer.rs`.

use fg_core::Graph;
use glam::Vec3;

use crate::color::degree_color;
use crate::geometry::{EdgeVertex, NodeInstance};

// ---------------------------------------------------------------------------
// Tunable constants
// ---------------------------------------------------------------------------

/// Node visual size: 2x from small dots.
pub const NODE_SIZE_UNIFORM: f32 = 1.4;

/// Hit-test radius = visual_size * 0.5, clamped to this.
pub const HIT_RADIUS_MAX: f32 = 2.0;
/// Pick radius multiplier (larger → easier to click).
pub const PICK_RADIUS_MULT: f32 = 2.5;

/// Edge opacity — very faint, barely visible like Three.js reference.
pub const EDGE_ALPHA_MIN: f32 = 0.015;
pub const EDGE_ALPHA_MAX: f32 = 0.035;

/// Number of background star particles.
pub const STAR_COUNT: u32 = 1500;

// ---------------------------------------------------------------------------
// Highlight parameters
// ---------------------------------------------------------------------------

/// Selected node: color blend toward white.
const HIGHLIGHT_COLOR_BOOST: f32 = 0.5;
/// Selected node: size multiplier.
const HIGHLIGHT_SIZE_MULT: f32 = 1.4;
/// Neighbor node: size multiplier.
const NEIGHBOR_SIZE_MULT: f32 = 1.15;
/// Non-connected node: color multiplier (dimming).
const DIM_COLOR_MULT: f32 = 0.06;
/// Non-connected node: size multiplier.
const DIM_SIZE_MULT: f32 = 0.4;
/// Connected edge alpha when highlighted.
const HIGHLIGHT_EDGE_ALPHA: f32 = 0.5;
/// Non-connected edge dimming multipliers.
const DIM_EDGE_COLOR_MULT: f32 = 0.05;
const DIM_EDGE_ALPHA: f32 = 0.01;

// ---------------------------------------------------------------------------
// Node info (hit-testing / UI metadata)
// ---------------------------------------------------------------------------

/// Per-node metadata stored for hit-testing and UI display.
#[derive(Clone, Debug)]
pub struct NodeInfo {
    pub position: Vec3,
    pub radius: f32,
    pub name: String,
    pub file: String,
    pub kind: String,
    pub functions: Vec<String>,
    pub neighbors: Vec<usize>,
}

// ---------------------------------------------------------------------------
// Scene data builders
// ---------------------------------------------------------------------------

/// Compute the degree (number of connected edges) for each node.
pub fn compute_degrees(graph: &Graph) -> Vec<u32> {
    let mut degrees = vec![0u32; graph.node_count()];
    for edge in &graph.edges {
        degrees[edge.source] += 1;
        degrees[edge.target] += 1;
    }
    degrees
}

/// Compute visual size for a node (uniform for all).
pub fn node_size(_degree: f32) -> f32 {
    NODE_SIZE_UNIFORM
}

/// Compute hit-test radius for a node (uniform for all).
pub fn hit_radius(_degree: f32) -> f32 {
    (NODE_SIZE_UNIFORM * 0.5 * PICK_RADIUS_MULT).min(HIT_RADIUS_MAX)
}

/// Build node instance data from graph + degrees.
#[expect(clippy::cast_precision_loss, reason = "node degree fits in f32")]
pub fn build_node_instances(graph: &Graph, degrees: &[u32], max_degree: u32) -> Vec<NodeInstance> {
    graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, node)| {
            let degree = degrees[i] as f32;
            let size = node_size(degree);
            let rgb = degree_color(degrees[i], max_degree, node.cluster);
            let alpha = crate::color::node_glow_alpha();
            NodeInstance {
                position: [node.x as f32, node.y as f32, node.z as f32],
                color: [rgb[0], rgb[1], rgb[2], alpha],
                size,
            }
        })
        .collect()
}

/// Build edge vertex data from graph + degrees.
#[expect(clippy::cast_precision_loss, reason = "degree fits in f32")]
pub fn build_edge_verts(
    graph: &Graph,
    degrees: &[u32],
    max_degree: u32,
) -> (Vec<EdgeVertex>, Vec<(usize, usize)>) {
    let mut verts: Vec<EdgeVertex> = Vec::with_capacity(graph.edge_count() * 2);
    let mut endpoints: Vec<(usize, usize)> = Vec::with_capacity(graph.edge_count());

    // Exact Three.js edge color: 0x1133aa with additive blending.
    const EDGE_COLOR: [f32; 3] = [0.067, 0.2, 0.667];

    for edge in &graph.edges {
        endpoints.push((edge.source, edge.target));
        let src = &graph.nodes[edge.source];
        let tgt = &graph.nodes[edge.target];

        let importance = ((degrees[edge.source] + degrees[edge.target]) as f32
            / (2.0 * max_degree as f32))
            .sqrt();
        let alpha = EDGE_ALPHA_MIN + importance * (EDGE_ALPHA_MAX - EDGE_ALPHA_MIN);

        verts.push(EdgeVertex {
            position: [src.x as f32, src.y as f32, src.z as f32],
            color: [EDGE_COLOR[0], EDGE_COLOR[1], EDGE_COLOR[2], alpha],
        });
        verts.push(EdgeVertex {
            position: [tgt.x as f32, tgt.y as f32, tgt.z as f32],
            color: [EDGE_COLOR[0], EDGE_COLOR[1], EDGE_COLOR[2], alpha],
        });
    }

    (verts, endpoints)
}

/// Build per-node info for hit-testing and UI.
pub fn build_node_infos(graph: &Graph, degrees: &[u32]) -> Vec<NodeInfo> {
    let adj = graph.adjacency();
    graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, node)| {
            #[expect(clippy::cast_precision_loss, reason = "degree fits in f32")]
            let radius = hit_radius(degrees[i] as f32);
            NodeInfo {
                position: Vec3::new(node.x as f32, node.y as f32, node.z as f32),
                radius,
                name: node.name.clone(),
                file: node.meta.file.clone(),
                kind: node.meta.kind.clone(),
                functions: node.meta.functions.clone(),
                neighbors: adj[i].clone(),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Hit testing
// ---------------------------------------------------------------------------

/// Ray-sphere hit test against all nodes.
///
/// Returns the index of the closest hit node, or `None`.
pub fn hit_test(node_infos: &[NodeInfo], ray_origin: Vec3, ray_dir: Vec3) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;

    for (i, info) in node_infos.iter().enumerate() {
        let oc = ray_origin - info.position;
        let a = ray_dir.dot(ray_dir);
        let b = 2.0 * oc.dot(ray_dir);
        let pick_radius = info.radius * PICK_RADIUS_MULT;
        let c = oc.dot(oc) - pick_radius * pick_radius;
        let discriminant = b * b - 4.0 * a * c;

        if discriminant >= 0.0 {
            let t = (-b - discriminant.sqrt()) / (2.0 * a);
            if t > 0.0 {
                if best.map_or(true, |(_, best_t)| t < best_t) {
                    best = Some((i, t));
                }
            }
        }
    }

    best.map(|(i, _)| i)
}

// ---------------------------------------------------------------------------
// Highlight
// ---------------------------------------------------------------------------

/// Compute highlighted node instances.
pub fn highlight_nodes(
    base: &[NodeInstance],
    node_infos: &[NodeInfo],
    selected: Option<usize>,
) -> Vec<NodeInstance> {
    match selected {
        None => base.to_vec(),
        Some(sel) => {
            let neighbors = &node_infos[sel].neighbors;
            base.iter()
                .enumerate()
                .map(|(i, inst)| {
                    if i == sel {
                        NodeInstance {
                            color: [
                                (inst.color[0] * HIGHLIGHT_COLOR_BOOST + HIGHLIGHT_COLOR_BOOST)
                                    .min(1.0),
                                (inst.color[1] * HIGHLIGHT_COLOR_BOOST + HIGHLIGHT_COLOR_BOOST)
                                    .min(1.0),
                                (inst.color[2] * HIGHLIGHT_COLOR_BOOST + HIGHLIGHT_COLOR_BOOST)
                                    .min(1.0),
                                inst.color[3],
                            ],
                            size: inst.size * HIGHLIGHT_SIZE_MULT,
                            ..*inst
                        }
                    } else if neighbors.contains(&i) {
                        NodeInstance {
                            size: inst.size * NEIGHBOR_SIZE_MULT,
                            ..*inst
                        }
                    } else {
                        NodeInstance {
                            color: [
                                inst.color[0] * DIM_COLOR_MULT,
                                inst.color[1] * DIM_COLOR_MULT,
                                inst.color[2] * DIM_COLOR_MULT,
                                inst.color[3],
                            ],
                            size: inst.size * DIM_SIZE_MULT,
                            ..*inst
                        }
                    }
                })
                .collect()
        }
    }
}

/// Compute highlighted edge vertices.
pub fn highlight_edges(
    base_verts: &[EdgeVertex],
    endpoints: &[(usize, usize)],
    selected: Option<usize>,
) -> Vec<EdgeVertex> {
    match selected {
        None => base_verts.to_vec(),
        Some(sel) => endpoints
            .iter()
            .enumerate()
            .flat_map(|(i, &(src, tgt))| {
                let base_src = base_verts[i * 2];
                let base_tgt = base_verts[i * 2 + 1];
                let connected = src == sel || tgt == sel;
                if connected {
                    vec![
                        EdgeVertex {
                            color: [
                                base_src.color[0],
                                base_src.color[1],
                                base_src.color[2],
                                HIGHLIGHT_EDGE_ALPHA,
                            ],
                            ..base_src
                        },
                        EdgeVertex {
                            color: [
                                base_tgt.color[0],
                                base_tgt.color[1],
                                base_tgt.color[2],
                                HIGHLIGHT_EDGE_ALPHA,
                            ],
                            ..base_tgt
                        },
                    ]
                } else {
                    vec![
                        EdgeVertex {
                            color: [
                                base_src.color[0] * DIM_EDGE_COLOR_MULT,
                                base_src.color[1] * DIM_EDGE_COLOR_MULT,
                                base_src.color[2] * DIM_EDGE_COLOR_MULT,
                                DIM_EDGE_ALPHA,
                            ],
                            ..base_src
                        },
                        EdgeVertex {
                            color: [
                                base_tgt.color[0] * DIM_EDGE_COLOR_MULT,
                                base_tgt.color[1] * DIM_EDGE_COLOR_MULT,
                                base_tgt.color[2] * DIM_EDGE_COLOR_MULT,
                                DIM_EDGE_ALPHA,
                            ],
                            ..base_tgt
                        },
                    ]
                }
            })
            .collect(),
    }
}
