use std::net::SocketAddr;
use std::path::PathBuf;

use clap::{Parser, Subcommand};
use phantom_sync::{DeviceIdentity, PeerTrust, SyncMessage, connect_quic};
use phantomd::{DaemonConfig, print_pairing_info, start_daemon};

#[derive(Parser)]
#[command(
    name = "phantomd",
    about = "Phantom persistent session mux & E2EE real-time sync daemon"
)]
struct Cli {
    #[arg(long)]
    data_dir: Option<PathBuf>,

    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the daemon listening on QUIC and WebSocket endpoints
    Run {
        #[arg(long, default_value = "127.0.0.1:7420")]
        quic_addr: SocketAddr,
        #[arg(long, default_value = "127.0.0.1:7421")]
        ws_addr: SocketAddr,
    },
    /// Show this host's Ed25519 pairing fingerprint and public key
    Pair,
    /// Query daemon status and active sessions
    Status {
        #[arg(long, default_value = "127.0.0.1:7420")]
        addr: SocketAddr,
    },
    /// List active multiplexed terminal sessions
    Sessions {
        #[arg(long, default_value = "127.0.0.1:7420")]
        addr: SocketAddr,
    },
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();
    let default_cfg = DaemonConfig::default();
    let data_dir = cli.data_dir.unwrap_or(default_cfg.data_dir);

    match cli.cmd {
        Command::Run { quic_addr, ws_addr } => {
            let handle = start_daemon(DaemonConfig {
                quic_addr,
                ws_addr,
                data_dir,
                trust: PeerTrust::AcceptAnySigned,
            })
            .await?;
            println!(
                "phantomd running | QUIC={} | WS={} | fingerprint={}",
                handle.quic_addr,
                handle.ws_addr,
                handle.identity.fingerprint()
            );
            tokio::signal::ctrl_c().await?;
        }
        Command::Pair => {
            let info = print_pairing_info(&data_dir).map_err(|e| e.to_string())?;
            println!("{info}");
        }
        Command::Status { addr } | Command::Sessions { addr } => {
            let id = DeviceIdentity::load_or_generate(&data_dir.join("cli-identity.key"))?;
            let mut sess = connect_quic(addr, &id, &PeerTrust::AcceptAnySigned).await?;
            sess.conn.send(SyncMessage::ListSessionsReq)?;
            while let Some(msg) = sess.rx.recv().await {
                if let SyncMessage::ListSessionsResp { sessions } = msg {
                    println!(
                        "Connected to phantomd ({addr}) | active sessions: {}",
                        sessions.len()
                    );
                    for s in sessions {
                        println!(
                            "  #{} '{}' ({}x{}, attached={}, title='{}')",
                            s.session_id, s.name, s.cols, s.rows, s.attached_clients, s.title
                        );
                    }
                    break;
                }
            }
        }
    }

    Ok(())
}
