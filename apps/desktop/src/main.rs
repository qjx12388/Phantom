use std::path::PathBuf;
use std::time::Instant;

use clap::Parser;
use phantom_app::{AppEvent, LaunchOptions, PhantomApp};
use phantom_vt::Terminal;
use winit::event_loop::EventLoop;

#[derive(Parser)]
#[command(
    name = "phantom",
    about = "Phantom ultra-low-resource GPU terminal with real-time E2EE sync"
)]
struct Cli {
    /// Path to config file (Ghostty key=value or TOML; defaults to ~/.config/phantom/config.toml or Ghostty config)
    #[arg(long)]
    config: Option<PathBuf>,

    /// Print the active configuration in Ghostty format and exit
    #[arg(long)]
    show_config: bool,

    /// Theme name override (e.g. ghostty, tokyonight-night, catppuccin-mocha, dracula, nord, rose-pine)
    #[arg(long)]
    theme: Option<String>,

    /// Sync daemon address (QUIC host:port or ws://host:port)
    #[arg(long)]
    connect: Option<String>,

    /// Attach directly to a multiplexed phantomd session ID
    #[arg(long)]
    attach: Option<u64>,

    /// Connect directly to a configured SSH profile name
    #[arg(long)]
    ssh: Option<String>,

    /// Override shell executable
    #[arg(long)]
    shell: Option<String>,

    /// Run quick built-in VT parser throughput & memory check and exit
    #[arg(long)]
    bench_vt: bool,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let cli = Cli::parse();
    if cli.bench_vt {
        run_quick_vt_bench();
        return Ok(());
    }
    if cli.show_config {
        print!(
            "{}",
            phantom_app::format_effective_config(cli.config.as_deref(), cli.theme.as_deref())
        );
        return Ok(());
    }

    let event_loop = EventLoop::<AppEvent>::with_user_event().build()?;
    let opts = LaunchOptions {
        config_path: cli.config,
        theme_override: cli.theme,
        connect_addr: cli.connect,
        attach_session: cli.attach,
        ssh_profile: cli.ssh,
        shell_override: cli.shell,
    };
    PhantomApp::run_with_event_loop(event_loop, opts)
}

fn run_quick_vt_bench() {
    let payload = vec![b'P'; 32 * 1024 * 1024];
    let mut term = Terminal::with_scrollback(120, 40, 256, 0);
    let t0 = Instant::now();
    for chunk in payload.chunks(65536) {
        term.feed(chunk);
    }
    let dt = t0.elapsed().as_secs_f64();
    println!(
        "phantom --bench-vt: 32 MiB dense ASCII at {:.1} MB/s ({:.3} s)",
        32.0 / dt,
        dt
    );
}
