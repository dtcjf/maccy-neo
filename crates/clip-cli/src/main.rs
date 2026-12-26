mod mcp;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use clip_core::SearchQuery;
use clip_ipc::{IpcRequest, IpcResponse, default_endpoint_path};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(name = "clip-cli", about = "CLI & benchmark client for Maccy-Neo clipd")]
struct Cli {
    /// Custom Unix socket path
    #[arg(long)]
    socket: Option<PathBuf>,

    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Check daemon health, clip count, and live RSS memory
    Ping,
    /// List recent clipboard items
    List {
        #[arg(short, long, default_value_t = 15)]
        limit: usize,
    },
    /// Search clipboard history (supports Chinese, pinyin, fuzzy, type:, app:)
    Search {
        query: String,
        #[arg(short, long, default_value_t = 15)]
        limit: usize,
    },
    /// Seed realistic mock items into clipd for Phase 0 benchmarking
    Seed {
        #[arg(default_value_t = 1000)]
        count: usize,
    },
    /// Run search latency benchmark against clipd
    Bench,
    /// Run retention cleanup & CAS garbage collection now
    Cleanup,
    /// Print active configuration (config.toml)
    Config,
    /// Inspect current Paste Stack items
    Stack,
    /// Run a read-only MCP (Model Context Protocol) stdio server for Claude/Cursor/Zed
    Mcp,
    /// macOS only: write a ConcealedType secret to NSPasteboard to verify privacy filtering
    TestConcealed,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let sock = cli.socket.unwrap_or_else(default_endpoint_path);

    let send = |req: IpcRequest| {
        let sock = sock.clone();
        async move {
            #[cfg(unix)]
            {
                clip_ipc::send_request_to(&sock, &req).await
            }
            #[cfg(windows)]
            {
                let _ = sock;
                clip_ipc::send_request(&req).await
            }
        }
    };

    match cli.cmd {
        Command::Ping => match send(IpcRequest::Ping).await? {
            IpcResponse::Pong {
                protocol_version,
                pid,
                rss_kb,
                clip_count,
                paused,
                ignored_privacy_count,
            } => {
                println!(
                    "clipd OK | proto=v{protocol_version} | pid={pid} | rss={:.2} MB ({rss_kb} KiB) | clips={clip_count} | paused={paused} | privacy_blocked={ignored_privacy_count}",
                    rss_kb as f64 / 1024.0
                );
            }
            other => bail!("unexpected response: {other:?}"),
        },
        Command::List { limit } => {
            let resp = send(IpcRequest::QueryClips(SearchQuery {
                limit,
                ..Default::default()
            }))
            .await?;
            print_clips(resp)?;
        }
        Command::Search { query, limit } => {
            let resp = send(IpcRequest::QueryClips(SearchQuery {
                query,
                limit,
                ..Default::default()
            }))
            .await?;
            print_clips(resp)?;
        }
        Command::Seed { count } => match send(IpcRequest::SeedMockData { count }).await? {
            IpcResponse::Seeded { count, elapsed_ms } => {
                println!("Seeded {count} items in {elapsed_ms:.1} ms");
            }
            other => bail!("unexpected response: {other:?}"),
        },
        Command::Bench => {
            let queries = [
                "",
                "jtb",
                "jiantieban",
                "剪贴板",
                "工具",
                "type:code Rust",
                "type:link github",
                "app:chrome github",
                "SELECT",
                "周报",
            ];
            let mut times = Vec::new();
            for q in queries {
                let resp = send(IpcRequest::QueryClips(SearchQuery {
                    query: q.into(),
                    limit: 50,
                    ..Default::default()
                }))
                .await?;
                if let IpcResponse::Clips(res) = resp {
                    println!(
                        "query={q:<18} -> {:>3} hits / {} total | {:.2} ms",
                        res.items.len(),
                        res.total_count,
                        res.query_ms
                    );
                    times.push(res.query_ms);
                }
            }
            times.sort_by(|a, b| a.total_cmp(b));
            if !times.is_empty() {
                let p50 = times[times.len() / 2];
                let p95 = times[((times.len() as f64) * 0.95).min((times.len() - 1) as f64) as usize];
                println!("Summary: P50={p50:.2} ms | P95={p95:.2} ms");
            }
        }
        Command::Cleanup => match send(IpcRequest::RunCleanup).await? {
            IpcResponse::Cleanup(rep) => {
                println!(
                    "Cleanup done: deleted_clips={}, removed_blobs={}, removed_thumbs={}, freed={} bytes",
                    rep.deleted_clips, rep.removed_blobs, rep.removed_thumbs, rep.freed_bytes
                );
            }
            other => bail!("unexpected response: {other:?}"),
        },
        Command::Config => match send(IpcRequest::GetConfig).await? {
            IpcResponse::Config(cfg) => {
                println!("{}", toml::to_string_pretty(&cfg)?);
            }
            other => bail!("unexpected response: {other:?}"),
        },
        Command::Stack => match send(IpcRequest::GetStack).await? {
            IpcResponse::Stack(st) => {
                println!(
                    "Paste Stack | active={} | mode={} | items={}",
                    st.active,
                    st.mode.label_zh(),
                    st.items.len()
                );
                for (i, entry) in st.items.iter().enumerate() {
                    let line = entry.preview.replace('\n', " ↵ ");
                    println!("  [{}] [{}] {}", i + 1, entry.kind.label_zh(), line);
                }
            }
            other => bail!("unexpected response: {other:?}"),
        },
        Command::Mcp => {
            mcp::run_mcp_stdio(&sock).await?;
        }
        Command::TestConcealed => {
            #[cfg(target_os = "macos")]
            {
                clip_platform::macos::write_concealed_marker_item("SUPER_SECRET_PASSWORD_12345")?;
                println!("Wrote concealed password item to macOS NSPasteboard.");
            }
            #[cfg(not(target_os = "macos"))]
            {
                println!("test-concealed is currently implemented for macOS NSPasteboard.");
            }
        }
    }
    Ok(())
}

fn print_clips(resp: IpcResponse) -> Result<()> {
    match resp {
        IpcResponse::Clips(res) => {
            println!(
                "Showing {} of {} clips ({:.2} ms):",
                res.items.len(),
                res.total_count,
                res.query_ms
            );
            for (idx, item) in res.items.iter().enumerate() {
                let one_line = item.preview_text.replace('\n', " ↵ ");
                let short: String = one_line.chars().take(72).collect();
                println!(
                    "  [{:>2}] #{} [{}] ({}) {}",
                    idx + 1,
                    item.id,
                    item.kind.label_zh(),
                    item.source_app_name,
                    short
                );
            }
            Ok(())
        }
        IpcResponse::Error { message } => bail!("clipd error: {message}"),
        other => bail!("unexpected response: {other:?}"),
    }
}
