//! `geirs-mock [--scenarios DIR] [--host 127.0.0.1] [--port 0]`
//!
//! Loads every scenario file of the directory and serves them (see the
//! library docs for the protocol). Prints one line,
//! `geirs-mock listening on http://<addr>`, once it accepts connections;
//! runners read the address from it. Stops on Ctrl-C, or when stdin closes
//! with `--exit-on-stdin-close` (runners pass it, so a runner that dies does
//! not leave the mock behind).

#![forbid(unsafe_code)]

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Parser;
use geirs_mock::{Mock, router};

#[derive(Debug, Parser)]
#[command(name = "geirs-mock", version, about = "Serves conformance scenarios")]
struct Args {
    /// Directory of scenario files (default: the repository's
    /// `conformance/scenarios`).
    #[arg(long)]
    scenarios: Option<PathBuf>,
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    /// 0 picks a free port.
    #[arg(long, default_value_t = 0)]
    port: u16,
    /// Stop when stdin reaches end of file.
    #[arg(long)]
    exit_on_stdin_close: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let dir = args
        .scenarios
        .unwrap_or_else(geirs_testkit::scenario::scenarios_dir);
    let files: Vec<_> = geirs_testkit::scenario::load_dir(&dir)
        .map_err(anyhow::Error::msg)?
        .into_iter()
        .map(|(_, f)| f)
        .collect();
    let mock = Arc::new(Mock::new(&files));
    let listener = tokio::net::TcpListener::bind((args.host.as_str(), args.port))
        .await
        .context("binding")?;
    let addr = listener.local_addr()?;
    {
        let mut out = std::io::stdout().lock();
        writeln!(out, "geirs-mock listening on http://{addr}")?;
        out.flush()?;
    }
    eprintln!("{} scenario(s) from {}", mock.ids().len(), dir.display());
    let watch_stdin = args.exit_on_stdin_close;
    axum::serve(listener, router(mock))
        .with_graceful_shutdown(async move {
            let stdin_closed = async move {
                if watch_stdin {
                    let _ = tokio::task::spawn_blocking(|| {
                        let mut buf = String::new();
                        while std::io::stdin().read_line(&mut buf).is_ok_and(|n| n > 0) {
                            buf.clear();
                        }
                    })
                    .await;
                } else {
                    std::future::pending::<()>().await;
                }
            };
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                () = stdin_closed => {}
            }
        })
        .await?;
    Ok(())
}
