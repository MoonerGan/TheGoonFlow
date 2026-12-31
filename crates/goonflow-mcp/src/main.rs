//! The sidecar's front door (#134).
//!
//! stdout is the protocol and nothing else, so everything said about this process goes to stderr —
//! including `--where`, a diagnostic that prints where the pointer file was looked for and what was
//! found there.

use goonflow_mcp::pointer;
use goonflow_mcp::server::Server;
use goonflow_mcp::session::Session;
use std::path::PathBuf;

const USAGE: &str = "\
goonflow-mcp — the MCP sidecar for a running GoonFlow app

  goonflow-mcp [--pointer <file or folder>]     serve MCP on stdio (one message per line)
  goonflow-mcp --where                          print the pointer file's path and what it says
  goonflow-mcp --help | --version

Where the pointer file is looked for, in order: --pointer, $GOONFLOW_MCP_POINTER, then
<folder this exe sits in>\\<the app's data folder>\\mcp.json.";

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        eprintln!("{USAGE}");
        std::process::exit(0);
    }
    if args.iter().any(|a| a == "--version") {
        eprintln!(
            "goonflow-mcp {} (MCP protocol {})",
            env!("CARGO_PKG_VERSION"),
            goonflow_mcp::server::PROTOCOL_LATEST
        );
        std::process::exit(0);
    }

    let from_env = std::env::var("GOONFLOW_MCP_POINTER")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let path = pointer::location(
        pointer::pointer_arg(&args).as_deref(),
        from_env.as_deref(),
        &exe_dir(),
    );

    if args.iter().any(|a| a == "--where") {
        match Session::probe(&path) {
            Ok(found) => {
                let listed = goonflow_mcp::commands::listed(Some(&found)).len();
                eprintln!(
                    "pointer file: {} port {} pid {} written {} — {listed} of {} commands allowed",
                    path.display(),
                    found.port,
                    found.pid,
                    found.written,
                    goonflow_mcp::commands::all().len()
                );
                std::process::exit(0);
            }
            Err(fault) => {
                eprintln!("pointer file: {} — {}", path.display(), fault.sentence());
                std::process::exit(1);
            }
        }
    }

    // One line of context for whoever launched this: the path is the first thing a person needs
    // when the answer is "the app is not reachable".
    eprintln!("goonflow-mcp: pointer file {}", path.display());

    let mut server = Server::new(Session::new(path));
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    tokio::pin!(stdout);
    if let Err(e) = server.serve(stdin, &mut stdout).await {
        // The client's pipe going away is the normal end of a session, not a failure worth an
        // error code: there is nobody left to read it.
        eprintln!("goonflow-mcp: stdio ended: {e}");
        std::process::exit(1);
    }
}

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}
