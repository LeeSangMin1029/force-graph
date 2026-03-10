/// Label Propagation community detection.
///
/// Each node starts with its own label. Iteratively, each node adopts
/// the most frequent label among its neighbors. Converges to communities
/// of densely connected nodes.
///
/// O(k * E) where k = iterations (typically 5-20).
///
/// Reference: Raghavan et al. "Near linear time algorithm to detect
/// community structures in large-scale networks" (2007).
use super::graph::Graph;

/// Run Label Propagation and assign `node.cluster` for each node.
///
/// Returns the number of distinct clusters found.
pub fn label_propagation(graph: &mut Graph, max_iterations: usize) -> usize {
    let n = graph.node_count();
    if n == 0 {
        return 0;
    }

    // Initialize: each node is its own cluster
    for node in &mut graph.nodes {
        node.cluster = node.id;
    }

    let adj = graph.adjacency();

    // Synchronous update: compute all new labels from the previous state,
    // then apply all at once. This prevents directional propagation bias
    // where one community's label "floods" through bridge edges.
    for _ in 0..max_iterations {
        let mut changed = false;
        let mut new_labels = vec![0usize; n];

        for i in 0..n {
            if adj[i].is_empty() {
                new_labels[i] = graph.nodes[i].cluster;
                continue;
            }
            new_labels[i] = most_frequent_label(&adj[i], &graph.nodes);
        }

        for i in 0..n {
            if new_labels[i] != graph.nodes[i].cluster {
                graph.nodes[i].cluster = new_labels[i];
                changed = true;
            }
        }

        if !changed {
            break;
        }
    }

    // Normalize cluster ids to 0..k-1
    normalize_clusters(graph)
}

/// Find the most frequent cluster label among neighbors.
/// Ties broken by smallest label (deterministic).
fn most_frequent_label(neighbors: &[usize], nodes: &[super::graph::Node]) -> usize {
    let mut counts: Vec<(usize, usize)> = Vec::new(); // (label, count)

    for &neighbor_id in neighbors {
        let label = nodes[neighbor_id].cluster;
        if let Some(entry) = counts.iter_mut().find(|(l, _)| *l == label) {
            entry.1 += 1;
        } else {
            counts.push((label, 1));
        }
    }

    counts
        .iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        .map(|(label, _)| *label)
        .unwrap_or(0)
}

/// Remap cluster ids to contiguous 0..k-1 range.
/// Returns number of clusters.
fn normalize_clusters(graph: &mut Graph) -> usize {
    let mut seen: Vec<usize> = graph.nodes.iter().map(|n| n.cluster).collect();
    seen.sort_unstable();
    seen.dedup();

    for node in &mut graph.nodes {
        // Safe: label guaranteed in `seen`
        node.cluster = seen.iter().position(|&l| l == node.cluster).unwrap_or(0);
    }

    seen.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{EdgeKind, NodeMeta};

    #[test]
    fn two_cliques_get_two_clusters() {
        let mut g = Graph::new();
        // Clique 1: 0-1-2 fully connected
        for i in 0..3 {
            g.add_node(&format!("a{i}"), NodeMeta::default());
        }
        g.add_edge(0, 1, EdgeKind::Calls);
        g.add_edge(1, 2, EdgeKind::Calls);
        g.add_edge(0, 2, EdgeKind::Calls);

        // Clique 2: 3-4-5 fully connected
        for i in 0..3 {
            g.add_node(&format!("b{i}"), NodeMeta::default());
        }
        g.add_edge(3, 4, EdgeKind::Calls);
        g.add_edge(4, 5, EdgeKind::Calls);
        g.add_edge(3, 5, EdgeKind::Calls);

        // Single bridge edge
        g.add_edge(2, 3, EdgeKind::Calls);

        let k = label_propagation(&mut g, 20);

        // Should find 2 communities (or at most 3 if bridge node is ambiguous)
        assert!(k >= 2, "expected >= 2 clusters, got {k}");

        // Nodes within each clique should share a cluster
        assert_eq!(g.nodes[0].cluster, g.nodes[1].cluster);
        assert_eq!(g.nodes[3].cluster, g.nodes[4].cluster);
    }

    #[test]
    fn isolated_nodes_get_own_cluster() {
        let mut g = Graph::new();
        g.add_node("x", NodeMeta::default());
        g.add_node("y", NodeMeta::default());
        // No edges

        let k = label_propagation(&mut g, 10);
        assert_eq!(k, 2);
        assert_ne!(g.nodes[0].cluster, g.nodes[1].cluster);
    }

    #[test]
    fn empty_graph() {
        let mut g = Graph::new();
        assert_eq!(label_propagation(&mut g, 10), 0);
    }
}
