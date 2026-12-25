//! Ask a language server about a file, the way nit does, and print the answers:
//!
//! ```text
//! cargo run --example intel -- <checkout> <path> <line> <col>
//! ```
//!
//! `NIT_LSP_RECORD=<file>` runs the server through `NIT_LSP_PROXY` (a script that logs every frame).

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use nit_lsp::code_intel::CodeIntel;
use nit_lsp::{self as lsp, Command, Lsp};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [root, path, line, col] = &args[..] else {
        eprintln!("usage: intel <checkout> <path> <line> <col>");
        return;
    };
    let (line, col): (u32, u32) = (line.parse().unwrap_or(1), col.parse().unwrap_or(0));
    let connect = match (
        std::env::var("NIT_LSP_RECORD"),
        std::env::var("NIT_LSP_PROXY"),
    ) {
        (Ok(log), Ok(proxy)) => {
            let spawn = lsp::spawn();
            Arc::new(move |command: &Command, root: &Path| {
                let mut args = vec![
                    proxy.clone(),
                    log.clone(),
                    command.program.display().to_string(),
                ];
                args.extend(command.args.iter().cloned());
                spawn(
                    &Command {
                        program: "python3".into(),
                        args,
                        version_arg: command.version_arg,
                        env: command.env.clone(),
                    },
                    root,
                )
            }) as lsp::Connect
        }
        _ => lsp::spawn(),
    };
    let server = Lsp::with_connect(lsp::typescript(), Path::new(root), connect);
    println!("probe: {:?}", server.probe().await);
    let t = Instant::now();
    println!(
        "start: {:?} ({} ms)",
        server.start(std::time::Duration::from_secs(20)).await,
        t.elapsed().as_millis()
    );
    let t = Instant::now();
    println!(
        "definition: {:?} ({} ms, first)",
        server.definition(path, line, col).await,
        t.elapsed().as_millis()
    );
    let t = Instant::now();
    println!(
        "definition: {:?} ({} ms, again)",
        server.definition(path, line, col).await,
        t.elapsed().as_millis()
    );
    let t = Instant::now();
    println!(
        "references: {:?} ({} ms)",
        server.references(path, line, col).await,
        t.elapsed().as_millis()
    );
    let t = Instant::now();
    let symbols = server.document_symbols(path).await;
    println!("symbols: {symbols:?} ({} ms)", t.elapsed().as_millis());
    drop(server);
    lsp::stop_all();
}
