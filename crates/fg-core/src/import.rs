/// Import function-level call graph from v-hnsw export JSONL.
///
/// Parses the structured text field of each chunk to extract:
/// name, file, kind, signature, calls, types.
/// Resolves call/type references by name to build edges.
/// Removes isolated nodes (no edges).
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::path::Path;

use crate::graph::{EdgeKind, Graph, NodeMeta};

/// Parsed chunk from v-hnsw export.
struct Chunk {
    name: String,
    file: String,
    kind: String,
    lines: Option<String>,
    signature: Option<String>,
    calls: Vec<String>,
    types: Vec<String>,
    is_test: bool,
}

/// Determine if a chunk represents test code based on file path and kind.
fn is_test_code(file: &str, kind: &str) -> bool {
    crate::graph::is_test_path(file) || kind == "test"
}

/// Parse a single v-hnsw text field into a `Chunk`.
fn parse_text(text: &str) -> Chunk {
    let lines_vec: Vec<&str> = text.lines().collect();
    let first_line = lines_vec.first().copied().unwrap_or("");

    // [kind] pub? Name
    let kind = first_line
        .strip_prefix('[')
        .and_then(|s| s.split_once(']'))
        .map_or_else(|| "unknown".to_owned(), |(k, _)| k.to_owned());

    let name = first_line
        .split_once("] ")
        .map(|(_, rest)| rest.trim_start_matches("pub ").trim())
        .unwrap_or(first_line)
        .to_owned();

    let mut file = String::new();
    let mut line_range = None;
    let mut signature = None;
    let mut calls = Vec::new();
    let mut types = Vec::new();

    for line in &lines_vec[1..] {
        if let Some(rest) = line.strip_prefix("File: ") {
            // File: .\crates\foo\src\bar.rs:10-20
            let rest = rest.trim_start_matches(".\\").trim_start_matches("./");
            if let Some((path, range)) = rest.rsplit_once(':') {
                file = path.replace('\\', "/");
                if range.contains('-') {
                    line_range = Some(range.to_owned());
                }
            } else {
                file = rest.replace('\\', "/");
            }
        } else if let Some(rest) = line.strip_prefix("Signature: ") {
            signature = Some(rest.trim().to_owned());
        } else if let Some(rest) = line.strip_prefix("Calls: ") {
            calls = rest.split(',').map(|s| s.trim().to_owned()).collect();
        } else if let Some(rest) = line.strip_prefix("Types: ") {
            types = rest.split(',').map(|s| s.trim().to_owned()).collect();
        }
    }

    let is_test = is_test_code(&file, &kind);
    Chunk { name, file, kind, lines: line_range, signature, calls, types, is_test }
}

/// Resolve a call/type name to a chunk index.
fn resolve(
    call: &str,
    name_to_idx: &HashMap<String, usize>,
    short_to_idx: &HashMap<String, usize>,
) -> Option<usize> {
    let lower = call.to_lowercase();
    if let Some(&idx) = name_to_idx.get(&lower) {
        return Some(idx);
    }
    let short = lower.rsplit_once("::").map_or(lower.as_str(), |(_, s)| s);
    let short = if short.contains('.') {
        short.rsplit_once('.').map_or(short, |(_, s)| s)
    } else {
        short
    };
    short_to_idx.get(short).copied()
}

/// Load a v-hnsw export JSONL file and build a `Graph`.
///
/// Each line is `{"text": "...", ...}`. Only the `text` field is used.
/// Returns `Err` on I/O or JSON parse errors.
pub fn load_jsonl(path: &Path) -> io::Result<Graph> {
    let content = std::fs::read_to_string(path)?;
    parse_jsonl(&content).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Parse JSONL string directly (for WASM / in-memory use).
///
/// Each line: `{"text":"..."}`. Returns a `Graph` with resolved edges.
pub fn parse_jsonl(input: &str) -> Result<Graph, String> {
    let mut chunks = Vec::new();
    for line in input.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let obj: serde_json::Value = serde_json::from_str(line)
            .map_err(|e| format!("JSON parse: {e}"))?;
        let text = obj.get("text").and_then(|v| v.as_str()).unwrap_or("");
        chunks.push(parse_text(text));
    }
    Ok(build_graph(chunks))
}

/// Build a `Graph` from parsed chunks.
fn build_graph(chunks: Vec<Chunk>) -> Graph {
    // Name resolution indices
    let mut name_to_idx: HashMap<String, usize> = HashMap::new();
    let mut short_to_idx: HashMap<String, usize> = HashMap::new();

    for (i, c) in chunks.iter().enumerate() {
        let key = c.name.to_lowercase();
        name_to_idx.insert(key.clone(), i);
        let short = key.rsplit_once("::").map_or(key.as_str(), |(_, s)| s);
        short_to_idx.entry(short.to_owned()).or_insert(i);
    }

    // Build edges, track connected nodes
    let mut raw_edges: BTreeSet<(usize, usize, u8)> = BTreeSet::new(); // u8: 0=Calls, 1=Types
    let mut connected: BTreeSet<usize> = BTreeSet::new();

    for (src, c) in chunks.iter().enumerate() {
        for call in &c.calls {
            if let Some(tgt) = resolve(call, &name_to_idx, &short_to_idx) {
                if tgt != src {
                    raw_edges.insert((src, tgt, 0));
                    connected.insert(src);
                    connected.insert(tgt);
                }
            }
        }
        for ty in &c.types {
            if let Some(tgt) = resolve(ty, &name_to_idx, &short_to_idx) {
                if tgt != src {
                    raw_edges.insert((src, tgt, 1));
                    connected.insert(src);
                    connected.insert(tgt);
                }
            }
        }
    }

    // Compact index: old chunk idx -> new node idx
    let connected_vec: Vec<usize> = connected.into_iter().collect();
    let mut old_to_new: BTreeMap<usize, usize> = BTreeMap::new();
    for (new_idx, &old_idx) in connected_vec.iter().enumerate() {
        old_to_new.insert(old_idx, new_idx);
    }

    // Build graph
    let mut graph = Graph::new();

    for &old_idx in &connected_vec {
        let c = &chunks[old_idx];
        graph.add_node(
            &c.name,
            NodeMeta {
                kind: c.kind.clone(),
                file: c.file.clone(),
                signature: c.signature.clone(),
                lines: c.lines.clone(),
                is_test: c.is_test,
                functions: Vec::new(),
            },
        );
    }

    for (src, tgt, kind_id) in &raw_edges {
        if let (Some(&s), Some(&t)) = (old_to_new.get(src), old_to_new.get(tgt)) {
            let kind = if *kind_id == 0 { EdgeKind::Calls } else { EdgeKind::Types };
            graph.add_edge(s, t, kind);
        }
    }

    graph
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_text_basic() {
        let text = "[function] pub Foo::bar\n\
                     File: .\\crates\\core\\src\\lib.rs:10-20\n\
                     Signature: pub fn bar(&self) -> Result<()>\n\
                     Calls: baz, qux\n\
                     Types: Error, String";
        let c = parse_text(text);
        assert_eq!(c.name, "Foo::bar");
        assert_eq!(c.kind, "function");
        assert_eq!(c.file, "crates/core/src/lib.rs");
        assert_eq!(c.lines.as_deref(), Some("10-20"));
        assert_eq!(c.calls, vec!["baz", "qux"]);
        assert_eq!(c.types, vec!["Error", "String"]);
    }

    #[test]
    fn build_graph_resolves_calls() {
        let chunks = vec![
            Chunk {
                name: "Foo::run".to_owned(),
                file: "src/foo.rs".to_owned(),
                kind: "function".to_owned(),
                lines: None,
                signature: None,
                calls: vec!["Bar::exec".to_owned()],
                types: vec![],
                is_test: false,
            },
            Chunk {
                name: "Bar::exec".to_owned(),
                file: "src/bar.rs".to_owned(),
                kind: "function".to_owned(),
                lines: None,
                signature: None,
                calls: vec![],
                types: vec![],
                is_test: false,
            },
        ];

        let graph = build_graph(chunks);
        assert_eq!(graph.node_count(), 2);
        assert_eq!(graph.edge_count(), 1);
        assert_eq!(graph.edges[0].kind, EdgeKind::Calls);
    }

    #[test]
    fn isolated_nodes_excluded() {
        let chunks = vec![
            Chunk {
                name: "A".to_owned(),
                file: "a.rs".to_owned(),
                kind: "function".to_owned(),
                lines: None,
                signature: None,
                calls: vec!["B".to_owned()],
                types: vec![],
                is_test: false,
            },
            Chunk {
                name: "B".to_owned(),
                file: "b.rs".to_owned(),
                kind: "function".to_owned(),
                lines: None,
                signature: None,
                calls: vec![],
                types: vec![],
                is_test: false,
            },
            Chunk {
                name: "Isolated".to_owned(),
                file: "c.rs".to_owned(),
                kind: "function".to_owned(),
                lines: None,
                signature: None,
                calls: vec![],
                types: vec![],
                is_test: false,
            },
        ];

        let graph = build_graph(chunks);
        // "Isolated" has no edges, should be excluded
        assert_eq!(graph.node_count(), 2);
    }
}
