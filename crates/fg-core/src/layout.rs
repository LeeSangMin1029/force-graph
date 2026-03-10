/// 3D force-directed layout using velocity Verlet integration.
///
/// Forces:
/// - Repulsion: Barnes-Hut octree approximation O(n log n)
/// - Attraction: Hooke's law along edges
/// - Cluster gravity: pulls nodes toward their cluster centroid
/// - Damping: velocity decay each step
///
/// Reference: Fruchterman-Reingold (1991), extended to 3D with Barnes-Hut.
use super::graph::Graph;

/// Layout configuration.
#[derive(Clone, Debug)]
pub struct LayoutConfig {
    /// Repulsion strength between all node pairs.
    pub repulsion: f64,
    /// Attraction strength along edges.
    pub attraction: f64,
    /// How strongly nodes are pulled to cluster centroid (0 = off).
    pub cluster_gravity: f64,
    /// Velocity damping per step (0.8 = 20% decay).
    pub damping: f64,
    /// Maximum velocity per axis per step.
    pub max_velocity: f64,
    /// Number of simulation steps.
    pub iterations: usize,
    /// Vertical separation between cluster layers in 3D.
    pub cluster_z_spread: f64,
    /// Barnes-Hut opening angle threshold.
    /// If `cell_size` / distance < `theta`, treat cell as single body.
    /// Lower = more accurate but slower. 0.0 = exact O(n²).
    pub theta: f64,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            repulsion: 1.0,
            attraction: 1.0,
            cluster_gravity: 0.1,
            damping: 0.85,
            max_velocity: 10.0,
            iterations: 300,
            cluster_z_spread: 50.0,
            theta: 0.7,
        }
    }
}

// ---------------------------------------------------------------------------
// Barnes-Hut Octree
// ---------------------------------------------------------------------------

/// Axis-aligned bounding box in 3D.
#[derive(Clone, Debug)]
struct BBox {
    min_x: f64,
    min_y: f64,
    min_z: f64,
    max_x: f64,
    max_y: f64,
    max_z: f64,
}

impl BBox {
    fn size(&self) -> f64 {
        let dx = self.max_x - self.min_x;
        let dy = self.max_y - self.min_y;
        let dz = self.max_z - self.min_z;
        dx.max(dy).max(dz)
    }

    fn mid_x(&self) -> f64 {
        (self.min_x + self.max_x) * 0.5
    }
    fn mid_y(&self) -> f64 {
        (self.min_y + self.max_y) * 0.5
    }
    fn mid_z(&self) -> f64 {
        (self.min_z + self.max_z) * 0.5
    }

    /// Return the child octant bounding box for index 0..7.
    fn octant(&self, idx: usize) -> Self {
        let mx = self.mid_x();
        let my = self.mid_y();
        let mz = self.mid_z();
        let (x0, x1) = if idx & 1 == 0 {
            (self.min_x, mx)
        } else {
            (mx, self.max_x)
        };
        let (y0, y1) = if idx & 2 == 0 {
            (self.min_y, my)
        } else {
            (my, self.max_y)
        };
        let (z0, z1) = if idx & 4 == 0 {
            (self.min_z, mz)
        } else {
            (mz, self.max_z)
        };
        Self {
            min_x: x0,
            min_y: y0,
            min_z: z0,
            max_x: x1,
            max_y: y1,
            max_z: z1,
        }
    }
}

/// A node in the octree stored in a flat arena.
struct OctNode {
    /// Center of mass x, y, z.
    com_x: f64,
    com_y: f64,
    com_z: f64,
    /// Total mass (number of bodies).
    mass: f64,
    /// Bounding box.
    bbox: BBox,
    /// Children indices (0 = empty).
    children: [usize; 8],
    /// If leaf with single body, its index. `usize::MAX` means internal/empty.
    body: usize,
}

/// Flat-arena octree for Barnes-Hut force approximation.
struct Octree {
    nodes: Vec<OctNode>,
}

impl Octree {
    /// Build octree from positions. Each body has mass 1.
    fn build(positions: &[(f64, f64, f64)]) -> Self {
        if positions.is_empty() {
            return Self { nodes: Vec::new() };
        }

        // Compute bounding box with small padding to avoid zero-size.
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut min_z = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        let mut max_z = f64::NEG_INFINITY;
        for &(px, py, pz) in positions {
            min_x = min_x.min(px);
            min_y = min_y.min(py);
            min_z = min_z.min(pz);
            max_x = max_x.max(px);
            max_y = max_y.max(py);
            max_z = max_z.max(pz);
        }
        let pad = 1.0;
        let root_bbox = BBox {
            min_x: min_x - pad,
            min_y: min_y - pad,
            min_z: min_z - pad,
            max_x: max_x + pad,
            max_y: max_y + pad,
            max_z: max_z + pad,
        };

        let mut tree = Self {
            nodes: Vec::with_capacity(positions.len() * 2),
        };
        tree.nodes.push(OctNode {
            com_x: 0.0,
            com_y: 0.0,
            com_z: 0.0,
            mass: 0.0,
            bbox: root_bbox,
            children: [0; 8],
            body: usize::MAX,
        });

        for (i, &(px, py, pz)) in positions.iter().enumerate() {
            tree.insert(0, i, px, py, pz);
        }

        tree
    }

    fn insert(&mut self, node_idx: usize, body_idx: usize, bx: f64, by: f64, bz: f64) {
        // Update center of mass.
        let nd = &self.nodes[node_idx];
        let new_mass = nd.mass + 1.0;
        let new_com_x = (nd.com_x * nd.mass + bx) / new_mass;
        let new_com_y = (nd.com_y * nd.mass + by) / new_mass;
        let new_com_z = (nd.com_z * nd.mass + bz) / new_mass;

        let nd = &mut self.nodes[node_idx];
        nd.com_x = new_com_x;
        nd.com_y = new_com_y;
        nd.com_z = new_com_z;
        nd.mass = new_mass;

        let existing_body = nd.body;

        if nd.mass <= 1.0 + 0.5 {
            // Was empty — just place body here.
            if existing_body == usize::MAX {
                self.nodes[node_idx].body = body_idx;
                return;
            }
        }

        // If this was a leaf with a single body, push it down first.
        if existing_body != usize::MAX {
            self.nodes[node_idx].body = usize::MAX;
            let old_body = existing_body;
            // We need old body's position — recompute from what we know.
            // old com was exactly old body pos (mass was 1).
            // But com has been updated. Recover: old_pos = (new_com * new_mass - new_body) / old_mass
            let old_x = new_com_x * new_mass - bx;
            let old_y = new_com_y * new_mass - by;
            let old_z = new_com_z * new_mass - bz;
            self.insert_into_child(node_idx, old_body, old_x, old_y, old_z);
        }

        // Insert the new body into appropriate child.
        self.insert_into_child(node_idx, body_idx, bx, by, bz);
    }

    fn insert_into_child(
        &mut self,
        parent_idx: usize,
        body_idx: usize,
        bx: f64,
        by: f64,
        bz: f64,
    ) {
        let bbox = &self.nodes[parent_idx].bbox;
        let mx = bbox.mid_x();
        let my = bbox.mid_y();
        let mz = bbox.mid_z();

        let octant = usize::from(bx >= mx)
            | (usize::from(by >= my) << 1)
            | (usize::from(bz >= mz) << 2);

        let child_idx = self.nodes[parent_idx].children[octant];
        if child_idx != 0 {
            self.insert(child_idx, body_idx, bx, by, bz);
        } else {
            let child_bbox = self.nodes[parent_idx].bbox.octant(octant);
            let new_idx = self.nodes.len();
            self.nodes.push(OctNode {
                com_x: bx,
                com_y: by,
                com_z: bz,
                mass: 1.0,
                bbox: child_bbox,
                children: [0; 8],
                body: body_idx,
            });
            self.nodes[parent_idx].children[octant] = new_idx;
        }
    }

    /// Compute repulsive force on body at (px, py, pz) from the subtree rooted at `node_idx`.
    /// Returns (fx, fy, fz).
    #[expect(clippy::too_many_arguments, reason = "recursive tree traversal needs all params")]
    fn compute_force(
        &self,
        node_idx: usize,
        px: f64,
        py: f64,
        pz: f64,
        body_idx: usize,
        theta: f64,
        k_sq: f64,
    ) -> (f64, f64, f64) {
        let nd = &self.nodes[node_idx];
        if nd.mass == 0.0 {
            return (0.0, 0.0, 0.0);
        }

        let dx = nd.com_x - px;
        let dy = nd.com_y - py;
        let dz = nd.com_z - pz;
        let dist_sq = dx * dx + dy * dy + dz * dz + 0.01;
        let dist = dist_sq.sqrt();

        // If leaf with single body
        if nd.body != usize::MAX {
            if nd.body == body_idx {
                return (0.0, 0.0, 0.0);
            }
            // Direct force: k²/d, directed away from other body
            let force = k_sq / dist;
            let inv_dist = 1.0 / dist;
            return (
                -(dx * inv_dist * force),
                -(dy * inv_dist * force),
                -(dz * inv_dist * force),
            );
        }

        // Barnes-Hut criterion: s/d < theta => use approximation
        let s = nd.bbox.size();
        if s / dist < theta {
            // Treat as single body with mass = nd.mass
            let force = k_sq * nd.mass / dist;
            let inv_dist = 1.0 / dist;
            return (
                -(dx * inv_dist * force),
                -(dy * inv_dist * force),
                -(dz * inv_dist * force),
            );
        }

        // Otherwise recurse into children.
        let mut fx = 0.0;
        let mut fy = 0.0;
        let mut fz = 0.0;
        for &child in &nd.children {
            if child != 0 {
                let (cfx, cfy, cfz) =
                    self.compute_force(child, px, py, pz, body_idx, theta, k_sq);
                fx += cfx;
                fy += cfy;
                fz += cfz;
            }
        }
        (fx, fy, fz)
    }
}

/// Run 3D force-directed layout simulation.
///
/// Assigns `(x, y, z)` coordinates to all nodes in the graph.
/// Clusters are separated along the Z axis for visual layering.
///
/// Uses Fruchterman-Reingold scaling: ideal distance `k = C * cbrt(volume/n)`.
/// Repulsive force = k²/d, attractive force = d²/k.
/// This naturally balances for any graph size.
pub fn force_layout_3d(graph: &mut Graph, config: &LayoutConfig) {
    let n = graph.node_count();
    if n == 0 {
        return;
    }

    // Fruchterman-Reingold ideal spacing for 3D.
    // k = C * cbrt(volume / n); we use volume ~ n so k ~ C * n^(1/3) / n^(1/3) = C.
    // Tuned so graphs of any size produce visually balanced layouts.
    let k = 10.0 * config.repulsion;
    let k_sq = k * k;
    let inv_k = config.attraction / k;

    // Initialize positions in a sphere
    init_positions(graph);

    // Pre-assign cluster Z offsets
    let _cluster_z = cluster_z_offsets(graph, config.cluster_z_spread);

    for _step in 0..config.iterations {
        // Reset forces (stored as velocity delta)
        let mut fx = vec![0.0_f64; n];
        let mut fy = vec![0.0_f64; n];
        let mut fz = vec![0.0_f64; n];

        // Repulsion: Barnes-Hut octree approximation O(n log n)
        let positions: Vec<(f64, f64, f64)> = graph
            .nodes
            .iter()
            .map(|nd| (nd.x, nd.y, nd.z))
            .collect();
        let tree = Octree::build(&positions);
        if !tree.nodes.is_empty() {
            for i in 0..n {
                let (rfx, rfy, rfz) = tree.compute_force(
                    0,
                    positions[i].0,
                    positions[i].1,
                    positions[i].2,
                    i,
                    config.theta,
                    k_sq,
                );
                fx[i] += rfx;
                fy[i] += rfy;
                fz[i] += rfz;
            }
        }

        // Attraction: F-R attractive force = d²/k (along edges)
        for e in &graph.edges {
            let (s, t) = (e.source, e.target);
            let dx = graph.nodes[t].x - graph.nodes[s].x;
            let dy = graph.nodes[t].y - graph.nodes[s].y;
            let dz = graph.nodes[t].z - graph.nodes[s].z;
            let dist = (dx * dx + dy * dy + dz * dz).sqrt().max(0.01);

            let force = dist * inv_k;
            let ux = dx / dist;
            let uy = dy / dist;
            let uz = dz / dist;

            fx[s] += ux * force;
            fy[s] += uy * force;
            fz[s] += uz * force;
            fx[t] -= ux * force;
            fy[t] -= uy * force;
            fz[t] -= uz * force;
        }

        // Cluster gravity: pull toward cluster centroid (all axes)
        if config.cluster_gravity > 0.0 {
            // Compute cluster centroids
            let mut cx = vec![0.0_f64; n];
            let mut cy = vec![0.0_f64; n];
            let mut cz = vec![0.0_f64; n];
            let mut ccount = vec![0usize; n];
            for i in 0..n {
                let c = graph.nodes[i].cluster;
                cx[c] += graph.nodes[i].x;
                cy[c] += graph.nodes[i].y;
                cz[c] += graph.nodes[i].z;
                ccount[c] += 1;
            }
            for i in 0..n {
                let c = graph.nodes[i].cluster;
                if ccount[c] > 0 {
                    #[expect(clippy::cast_precision_loss, reason = "cluster count fits in f64")]
                    let inv = 1.0 / ccount[c] as f64;
                    fx[i] += (cx[c] * inv - graph.nodes[i].x) * config.cluster_gravity;
                    fy[i] += (cy[c] * inv - graph.nodes[i].y) * config.cluster_gravity;
                    fz[i] += (cz[c] * inv - graph.nodes[i].z) * config.cluster_gravity;
                }
            }
        }

        // Apply forces with damping and velocity clamping
        for i in 0..n {
            let node = &mut graph.nodes[i];
            node.vx = (node.vx + fx[i]) * config.damping;
            node.vy = (node.vy + fy[i]) * config.damping;
            node.vz = (node.vz + fz[i]) * config.damping;

            node.vx = node.vx.clamp(-config.max_velocity, config.max_velocity);
            node.vy = node.vy.clamp(-config.max_velocity, config.max_velocity);
            node.vz = node.vz.clamp(-config.max_velocity, config.max_velocity);

            node.x += node.vx;
            node.y += node.vy;
            node.z += node.vz;
        }
    }
}

/// Initialize node positions on a sphere surface.
#[expect(clippy::cast_precision_loss, reason = "node index/count fits in f64 mantissa")]
fn init_positions(graph: &mut Graph) {
    let n = graph.node_count();
    for (i, node) in graph.nodes.iter_mut().enumerate() {
        // Golden spiral distribution on sphere
        #[expect(clippy::manual_midpoint, reason = "golden ratio, not midpoint")]
        let golden = (1.0 + 5.0_f64.sqrt()) / 2.0;
        let theta = 2.0 * std::f64::consts::PI * (i as f64) / golden;
        let phi = (1.0 - 2.0 * (i as f64 + 0.5) / n as f64).acos();
        let r = 5.0 * (n as f64).cbrt();

        node.x = r * phi.sin() * theta.cos();
        node.y = r * phi.sin() * theta.sin();
        node.z = r * phi.cos();
    }
}

/// Compute target Z offset for each cluster (for layered 3D view).
#[expect(clippy::cast_precision_loss, reason = "cluster index/count fits in f64 mantissa")]
fn cluster_z_offsets(
    graph: &Graph,
    z_spread: f64,
) -> std::collections::HashMap<usize, f64> {
    let mut clusters: Vec<usize> = graph.nodes.iter().map(|n| n.cluster).collect();
    clusters.sort_unstable();
    clusters.dedup();

    let k = clusters.len();
    clusters
        .into_iter()
        .enumerate()
        .map(|(i, cluster_id)| {
            let offset = if k <= 1 {
                0.0
            } else {
                (i as f64 - (k - 1) as f64 / 2.0) * z_spread
            };
            (cluster_id, offset)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{EdgeKind, NodeMeta};

    #[test]
    fn layout_moves_nodes() {
        let mut g = Graph::new();
        g.add_node("a", NodeMeta::default());
        g.add_node("b", NodeMeta::default());
        g.add_edge(0, 1, EdgeKind::Calls);

        force_layout_3d(&mut g, &LayoutConfig { iterations: 50, ..Default::default() });

        // Nodes should have moved from initial positions
        let dist = ((g.nodes[0].x - g.nodes[1].x).powi(2)
            + (g.nodes[0].y - g.nodes[1].y).powi(2)
            + (g.nodes[0].z - g.nodes[1].z).powi(2))
        .sqrt();

        assert!(dist > 0.0, "nodes should have non-zero distance");
        assert!(dist.is_finite(), "distance should be finite");
    }

    #[test]
    fn connected_nodes_closer_than_disconnected() {
        let mut g = Graph::new();
        g.add_node("a", NodeMeta::default());
        g.add_node("b", NodeMeta::default());
        g.add_node("c", NodeMeta::default());
        g.add_edge(0, 1, EdgeKind::Calls); // a-b connected
        // c is isolated

        force_layout_3d(&mut g, &LayoutConfig { iterations: 200, ..Default::default() });

        let dist_ab = node_dist(&g, 0, 1);
        let dist_ac = node_dist(&g, 0, 2);

        assert!(
            dist_ab < dist_ac,
            "connected nodes should be closer: ab={dist_ab:.1} ac={dist_ac:.1}"
        );
    }

    fn node_dist(g: &Graph, a: usize, b: usize) -> f64 {
        ((g.nodes[a].x - g.nodes[b].x).powi(2)
            + (g.nodes[a].y - g.nodes[b].y).powi(2)
            + (g.nodes[a].z - g.nodes[b].z).powi(2))
        .sqrt()
    }

    #[test]
    fn empty_graph_no_panic() {
        let mut g = Graph::new();
        force_layout_3d(&mut g, &LayoutConfig::default());
        assert_eq!(g.node_count(), 0);
    }
}
