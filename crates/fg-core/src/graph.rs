use serde::{Deserialize, Serialize};

/// Edge relationship kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EdgeKind {
    Calls,
    Types,
    Custom,
}

/// Optional metadata attached to a node.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NodeMeta {
    pub kind: String,
    pub file: String,
    pub signature: Option<String>,
    pub lines: Option<String>,
    /// Whether this node belongs to test code.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_test: bool,
    /// Functions contained in this module (populated by `collapse_by_module`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub functions: Vec<String>,
}

/// A node in the graph.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Node {
    pub id: usize,
    pub name: String,
    pub meta: NodeMeta,
    /// Cluster id assigned by clustering algorithm.
    pub cluster: usize,
    /// 3D coordinates after layout.
    pub x: f64,
    pub y: f64,
    pub z: f64,
    /// Velocity (used during simulation).
    #[serde(skip)]
    pub vx: f64,
    #[serde(skip)]
    pub vy: f64,
    #[serde(skip)]
    pub vz: f64,
}

/// A directed edge.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Edge {
    pub source: usize,
    pub target: usize,
    pub kind: EdgeKind,
}

/// Directed graph with nodes and edges.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

/// Determine if a file path belongs to test code.
pub fn is_test_path(path: &str) -> bool {
    let f = path.to_lowercase();
    f.contains("/tests/")
        || f.contains("/test/")
        || f.contains("_test.")
        || f.contains("test_")
        || f.contains("_spec.")
        || f.contains(".spec.")
        || f.contains(".test.")
}

impl Graph {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a node and return its id.
    pub fn add_node(&mut self, name: &str, meta: NodeMeta) -> usize {
        let id = self.nodes.len();
        self.nodes.push(Node {
            id,
            name: name.to_owned(),
            meta,
            cluster: id,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            vx: 0.0,
            vy: 0.0,
            vz: 0.0,
        });
        id
    }

    /// Add a directed edge between two node ids.
    pub fn add_edge(&mut self, source: usize, target: usize, kind: EdgeKind) {
        self.edges.push(Edge { source, target, kind });
    }

    /// Get all neighbor ids (both directions) for a node.
    pub fn neighbors(&self, id: usize) -> Vec<usize> {
        let mut result = Vec::new();
        for e in &self.edges {
            if e.source == id {
                result.push(e.target);
            }
            if e.target == id {
                result.push(e.source);
            }
        }
        result
    }

    /// Build full adjacency list for all nodes.
    pub fn adjacency(&self) -> Vec<Vec<usize>> {
        let mut adj = vec![Vec::new(); self.nodes.len()];
        for e in &self.edges {
            adj[e.source].push(e.target);
            adj[e.target].push(e.source);
        }
        adj
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// Filter graph to keep only code or only test nodes.
    ///
    /// `keep_test`: if `true`, keep test nodes; if `false`, keep non-test nodes.
    /// Edges referencing removed nodes are dropped.
    pub fn filter_test(&self, keep_test: bool) -> Graph {
        use std::collections::HashMap;

        let mut g = Graph::new();
        let mut old_to_new: HashMap<usize, usize> = HashMap::new();

        for (i, node) in self.nodes.iter().enumerate() {
            if node.meta.is_test == keep_test {
                let new_id = g.add_node(&node.name, node.meta.clone());
                old_to_new.insert(i, new_id);
            }
        }

        for edge in &self.edges {
            if let (Some(&s), Some(&t)) = (old_to_new.get(&edge.source), old_to_new.get(&edge.target)) {
                g.add_edge(s, t, edge.kind);
            }
        }

        g
    }

    /// Collapse nodes by `meta.file` so each module appears once.
    /// Node name becomes the file path, edges are deduplicated per module pair.
    pub fn collapse_by_module(&self) -> Graph {
        use std::collections::{BTreeSet, HashMap};

        // Map file -> new module index
        let mut file_to_idx: HashMap<&str, usize> = HashMap::new();
        let mut modules: Vec<String> = Vec::new();

        for node in &self.nodes {
            let file = node.meta.file.as_str();
            if !file_to_idx.contains_key(file) {
                let idx = modules.len();
                file_to_idx.insert(file, idx);
                modules.push(file.to_owned());
            }
        }

        // old node id -> module index
        let node_to_mod: Vec<usize> = self
            .nodes
            .iter()
            .map(|n| file_to_idx[n.meta.file.as_str()])
            .collect();

        // Collect function names per module
        let mut module_functions: Vec<Vec<String>> = vec![Vec::new(); modules.len()];
        for node in &self.nodes {
            let mod_idx = file_to_idx[node.meta.file.as_str()];
            module_functions[mod_idx].push(node.name.clone());
        }

        // Count test functions per module
        let mut module_test_count: Vec<usize> = vec![0; modules.len()];
        let mut module_total_count: Vec<usize> = vec![0; modules.len()];
        for node in &self.nodes {
            let mod_idx = file_to_idx[node.meta.file.as_str()];
            module_total_count[mod_idx] += 1;
            if node.meta.is_test {
                module_test_count[mod_idx] += 1;
            }
        }

        // Build module graph
        let mut g = Graph::new();
        for (i, module) in modules.iter().enumerate() {
            let short = module
                .rsplit_once('/')
                .map_or(module.as_str(), |(_, f)| f)
                .strip_suffix(".rs")
                .or_else(|| module.rsplit_once('.').map(|(base, _)| base))
                .unwrap_or(module);
            // A module is test if: file path is test-like, OR majority of functions are test.
            let is_test = is_test_path(module)
                || (module_total_count[i] > 0
                    && module_test_count[i] * 2 > module_total_count[i]);
            g.add_node(
                short,
                NodeMeta {
                    kind: "module".to_owned(),
                    file: module.clone(),
                    signature: None,
                    lines: None,
                    is_test,
                    functions: module_functions[i].clone(),
                },
            );
        }

        // Deduplicate edges between modules
        let mut seen: BTreeSet<(usize, usize, u8)> = BTreeSet::new();
        for e in &self.edges {
            let s = node_to_mod[e.source];
            let t = node_to_mod[e.target];
            if s == t {
                continue; // skip intra-module edges
            }
            let kind_id = match e.kind {
                EdgeKind::Calls => 0,
                EdgeKind::Types => 1,
                EdgeKind::Custom => 2,
            };
            if seen.insert((s, t, kind_id)) {
                g.add_edge(s, t, e.kind);
            }
        }

        g
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_nodes_and_edges() {
        let mut g = Graph::new();
        let a = g.add_node("fn_a", NodeMeta::default());
        let b = g.add_node("fn_b", NodeMeta::default());
        g.add_edge(a, b, EdgeKind::Calls);

        assert_eq!(g.node_count(), 2);
        assert_eq!(g.edge_count(), 1);
        assert_eq!(g.neighbors(a), vec![b]);
        assert_eq!(g.neighbors(b), vec![a]);
    }

    #[test]
    fn adjacency_list() {
        let mut g = Graph::new();
        let a = g.add_node("a", NodeMeta::default());
        let b = g.add_node("b", NodeMeta::default());
        let c = g.add_node("c", NodeMeta::default());
        g.add_edge(a, b, EdgeKind::Calls);
        g.add_edge(a, c, EdgeKind::Types);

        let adj = g.adjacency();
        assert_eq!(adj[a].len(), 2);
        assert_eq!(adj[b].len(), 1);
        assert_eq!(adj[c].len(), 1);
    }
}
