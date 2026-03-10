use std::path::{Path, PathBuf};
use std::process::Command;

use fg_core::{Graph, LayoutConfig, force_layout_3d, label_propagation, load_jsonl};

/// Index a project directory with v-hnsw and return the DB path.
fn ensure_indexed(project_dir: &Path) -> PathBuf {
    let db_path = project_dir.join(".v-hnsw-code.db");

    // Always run update to get latest state
    eprintln!("Indexing {}...", project_dir.display());
    let status = Command::new("v-hnsw")
        .args(["add", db_path.to_str().unwrap(), project_dir.to_str().unwrap()])
        .status()
        .expect("Failed to run v-hnsw. Is it installed?");

    if !status.success() {
        panic!("v-hnsw indexing failed");
    }

    db_path
}

/// Export the call graph from an indexed DB to a temp JSONL file, then load it.
fn export_graph(db_path: &Path) -> Graph {
    let export_path = std::env::temp_dir().join("fg-export.jsonl");

    let status = Command::new("v-hnsw")
        .args([
            "export",
            db_path.to_str().unwrap(),
            "--output",
            export_path.to_str().unwrap(),
        ])
        .status()
        .expect("Failed to run v-hnsw export");

    if !status.success() {
        panic!("v-hnsw export failed");
    }

    load_jsonl(&export_path).expect("Failed to load exported JSONL")
}

/// Find the web/ directory for serving static files.
fn find_web_dir() -> PathBuf {
    // Try relative to the executable first.
    if let Ok(exe) = std::env::current_exe() {
        // exe is in target/release/ — web dir is at crates/fg-wgpu/web/
        // Walk up to find the workspace root.
        let mut dir = exe.parent().map(Path::to_path_buf);
        for _ in 0..5 {
            if let Some(d) = &dir {
                let candidate = d.join("crates").join("fg-wgpu").join("web");
                if candidate.is_dir() {
                    return candidate;
                }
                let candidate = d.join("web");
                if candidate.is_dir() {
                    return candidate;
                }
                dir = d.parent().map(Path::to_path_buf);
            }
        }
    }

    // Fallback: relative to CWD.
    let cwd_web = PathBuf::from("crates/fg-wgpu/web");
    if cwd_web.is_dir() {
        return cwd_web;
    }
    let cwd_web = PathBuf::from("web");
    if cwd_web.is_dir() {
        return cwd_web;
    }

    eprintln!("Warning: web/ directory not found. Static files won't be served.");
    PathBuf::from("web")
}

fn main() {
    env_logger::init();

    let args: Vec<String> = std::env::args().collect();

    // Check for --serve mode.
    if args.iter().any(|a| a == "--serve") {
        let port = args
            .iter()
            .position(|a| a == "--port")
            .and_then(|i| args.get(i + 1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(3000);

        let web_dir = find_web_dir();
        fg_wgpu::serve::start(port, web_dir);
        return;
    }

    if args.len() < 2 {
        eprintln!("Usage: fg-view <project-dir> [--module] [--function]");
        eprintln!("       fg-view --serve [--port 3000]");
        eprintln!();
        eprintln!("  Native:  fg-view <project-dir>");
        eprintln!("  Browser: fg-view --serve");
        std::process::exit(1);
    }

    let project_dir = PathBuf::from(&args[1]);
    if !project_dir.is_dir() {
        eprintln!("Error: {} is not a directory", project_dir.display());
        std::process::exit(1);
    }

    let function_mode = args.iter().any(|a| a == "--function");

    // 1. Index project (or update existing index)
    let db_path = ensure_indexed(&project_dir);

    // 2. Export call graph
    let mut graph = export_graph(&db_path);
    eprintln!(
        "Exported {} chunks, {} edges",
        graph.node_count(),
        graph.edge_count()
    );

    // 3. Collapse to module level (default) unless --function
    if !function_mode {
        graph = graph.collapse_by_module();
        eprintln!(
            "Collapsed to {} modules, {} edges",
            graph.node_count(),
            graph.edge_count()
        );
    }

    // 4. Cluster + layout
    let k = label_propagation(&mut graph, 20);
    eprintln!("Found {k} clusters");

    let config = LayoutConfig::default();
    force_layout_3d(&mut graph, &config);
    eprintln!("Layout complete — launching viewer");

    // 5. Launch native wgpu viewer
    fg_wgpu::app::run(graph);
}
