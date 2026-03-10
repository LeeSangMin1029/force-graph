use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use fg_core::{LayoutConfig, force_layout_3d, label_propagation, load_jsonl};
use tiny_http::{Header, Response, Server};

/// In-memory cache: (project_path, mode, filter) → JSON string.
struct GraphCache {
    entries: HashMap<String, String>,
}

impl GraphCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    fn key(project: &str, function_mode: bool, filter: &str) -> String {
        format!(
            "{}|{}|{}",
            project,
            if function_mode { "fn" } else { "mod" },
            filter
        )
    }

    fn get(&self, project: &str, function_mode: bool, filter: &str) -> Option<&str> {
        self.entries
            .get(&Self::key(project, function_mode, filter))
            .map(String::as_str)
    }

    fn put(&mut self, project: &str, function_mode: bool, filter: &str, json: String) {
        self.entries
            .insert(Self::key(project, function_mode, filter), json);
    }

    fn invalidate(&mut self, project: &str) {
        self.entries
            .retain(|k, _| !k.starts_with(&format!("{project}|")));
    }
}

/// Start the HTTP server for browser-based graph viewing.
pub fn start(port: u16, web_dir: PathBuf) {
    let addr = format!("0.0.0.0:{port}");
    let server = Server::http(&addr).expect("failed to start HTTP server");

    eprintln!("Force Graph server at http://localhost:{port}");
    eprintln!("Web dir: {}", web_dir.display());

    // Auto-open browser on Windows.
    let url = format!("http://localhost:{port}");
    let _ = Command::new("cmd")
        .args(["/C", "start", &url])
        .spawn();

    let cache = Mutex::new(GraphCache::new());

    for mut request in server.incoming_requests() {
        let url = request.url().to_owned();

        // Parse query string for GET requests.
        let (path, query) = url
            .split_once('?')
            .map_or((url.as_str(), ""), |(p, q)| (p, q));

        match path {
            "/" => serve_file(&web_dir, "index.html", request),
            "/api/graph" => {
                let project_path = parse_query_param(query, "path")
                    .or_else(|| {
                        let mut body = String::new();
                        std::io::Read::read_to_string(&mut request.as_reader(), &mut body).ok();
                        parse_json_field(&body, "path")
                    });

                match project_path {
                    Some(p) => {
                        let reindex = parse_query_param(query, "reindex")
                            .is_some_and(|v| v == "1");
                        let function_mode = parse_query_param(query, "mode")
                            .is_some_and(|v| v == "function");
                        let filter = parse_query_param(query, "filter")
                            .unwrap_or_default();
                        handle_graph(
                            request,
                            &p,
                            reindex,
                            function_mode,
                            &filter,
                            &cache,
                        );
                    }
                    None => {
                        let r = Response::from_string("{\"error\":\"missing path parameter\"}")
                            .with_header(json_header())
                            .with_status_code(400);
                        let _ = request.respond(r);
                    }
                }
            }
            _ => {
                // Serve static files (strip leading /).
                let file_path = &path[1..];
                serve_file(&web_dir, file_path, request);
            }
        }
    }
}

fn json_header() -> Header {
    Header::from_bytes("Content-Type", "application/json").unwrap()
}

fn content_type_for(path: &str) -> &'static str {
    if path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if path.ends_with(".js") {
        "application/javascript"
    } else if path.ends_with(".wasm") {
        "application/wasm"
    } else if path.ends_with(".css") {
        "text/css"
    } else {
        "application/octet-stream"
    }
}

fn serve_file(web_dir: &Path, rel_path: &str, request: tiny_http::Request) {
    let file_path = web_dir.join(rel_path);

    match std::fs::read(&file_path) {
        Ok(data) => {
            let ct = content_type_for(rel_path);
            let header = Header::from_bytes("Content-Type", ct).unwrap();
            let no_cache = Header::from_bytes(
                "Cache-Control",
                "no-cache, no-store, must-revalidate",
            )
            .unwrap();
            let r = Response::from_data(data)
                .with_header(header)
                .with_header(no_cache);
            let _ = request.respond(r);
        }
        Err(_) => {
            let r = Response::from_string("404 Not Found").with_status_code(404);
            let _ = request.respond(r);
        }
    }
}

fn parse_query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(url_decode(v));
            }
        }
    }
    None
}

fn url_decode(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let mut chars = s.bytes();
    while let Some(b) = chars.next() {
        if b == b'%' {
            let hi = chars.next().unwrap_or(b'0');
            let lo = chars.next().unwrap_or(b'0');
            let val = hex_val(hi) * 16 + hex_val(lo);
            result.push(val as char);
        } else if b == b'+' {
            result.push(' ');
        } else {
            result.push(b as char);
        }
    }
    result
}

fn hex_val(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => 0,
    }
}

fn parse_json_field(json: &str, key: &str) -> Option<String> {
    let pattern = format!("\"{key}\"");
    let idx = json.find(&pattern)?;
    let rest = &json[idx + pattern.len()..];
    let rest = rest.trim_start().strip_prefix(':')?;
    let rest = rest.trim_start().strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_owned())
}

fn handle_graph(
    request: tiny_http::Request,
    project_path: &str,
    force_reindex: bool,
    function_mode: bool,
    filter: &str,
    cache: &Mutex<GraphCache>,
) {
    let project_dir = PathBuf::from(project_path);

    if !project_dir.is_dir() {
        let msg = format!("{{\"error\":\"not a directory: {project_path}\"}}");
        let r = Response::from_string(msg)
            .with_header(json_header())
            .with_status_code(400);
        let _ = request.respond(r);
        return;
    }

    // Re-index invalidates cache.
    if force_reindex {
        if let Ok(mut c) = cache.lock() {
            c.invalidate(project_path);
        }
    }

    // Check cache first (unless re-indexing).
    if !force_reindex {
        if let Ok(c) = cache.lock() {
            if let Some(json) = c.get(project_path, function_mode, filter) {
                eprintln!("Cache hit for {project_path} (mode={}, filter={filter})",
                    if function_mode { "function" } else { "module" });
                let r = Response::from_string(json).with_header(json_header());
                let _ = request.respond(r);
                return;
            }
        }
    }

    // Index the project (skip if DB already exists, unless forced).
    let db_path = project_dir.join(".v-hnsw-code.db");

    if force_reindex || !db_path.exists() {
        eprintln!("Indexing {}...", project_dir.display());

        let status = Command::new("v-hnsw")
            .args([
                "add",
                db_path.to_str().unwrap_or_default(),
                project_dir.to_str().unwrap_or_default(),
            ])
            .status();

        if status.map_or(true, |s| !s.success()) {
            let r = Response::from_string("{\"error\":\"v-hnsw indexing failed\"}")
                .with_header(json_header())
                .with_status_code(500);
            let _ = request.respond(r);
            return;
        }
    } else {
        eprintln!("Using existing index for {}", project_dir.display());
    }

    // Export call graph.
    let export_path = std::env::temp_dir().join("fg-export.jsonl");
    let status = Command::new("v-hnsw")
        .args([
            "export",
            db_path.to_str().unwrap_or_default(),
            "--output",
            export_path.to_str().unwrap_or_default(),
        ])
        .status();

    if status.map_or(true, |s| !s.success()) {
        let r = Response::from_string("{\"error\":\"v-hnsw export failed\"}")
            .with_header(json_header())
            .with_status_code(500);
        let _ = request.respond(r);
        return;
    }

    let graph = match load_jsonl(&export_path) {
        Ok(g) => g,
        Err(e) => {
            let msg = format!("{{\"error\":\"failed to load graph: {e}\"}}");
            let r = Response::from_string(msg)
                .with_header(json_header())
                .with_status_code(500);
            let _ = request.respond(r);
            return;
        }
    };

    eprintln!(
        "Exported {} chunks, {} edges",
        graph.node_count(),
        graph.edge_count()
    );

    // Collapse to module level (unless function mode).
    let mut graph = if function_mode {
        graph
    } else {
        graph.collapse_by_module()
    };

    // Filter by test/code if requested.
    if filter == "test" {
        graph = graph.filter_test(true);
    } else if filter == "code" {
        graph = graph.filter_test(false);
    }

    let mode_str = if function_mode { "function" } else { "module" };
    eprintln!(
        "Processed to {} nodes, {} edges (mode={mode_str}, filter={filter})",
        graph.node_count(),
        graph.edge_count()
    );

    // Cluster + layout.
    let k = label_propagation(&mut graph, 20);
    eprintln!("Found {k} clusters");
    force_layout_3d(&mut graph, &LayoutConfig::default());

    // Serialize to JSON.
    let json = match serde_json::to_string(&graph) {
        Ok(j) => j,
        Err(e) => {
            let msg = format!("{{\"error\":\"serialization failed: {e}\"}}");
            let r = Response::from_string(msg)
                .with_header(json_header())
                .with_status_code(500);
            let _ = request.respond(r);
            return;
        }
    };

    // Cache the result.
    if let Ok(mut c) = cache.lock() {
        c.put(project_path, function_mode, filter, json.clone());
    }

    let r = Response::from_string(json).with_header(json_header());
    let _ = request.respond(r);
    eprintln!("Graph sent to client");
}
