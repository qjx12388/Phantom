use std::time::Instant;

use phantom_app::cli::{CliOutcome, run_cli_args};
use phantom_app::{AppEvent, PhantomApp};
use phantom_vt::Terminal;
use winit::event_loop::EventLoop;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    match run_cli_args(&raw_args) {
        CliOutcome::Exit {
            code,
            stdout,
            stderr,
        } => {
            if !stdout.is_empty() {
                print!("{stdout}");
            }
            if !stderr.is_empty() {
                eprint!("{stderr}");
            }
            if code != 0 {
                std::process::exit(code);
            }
            Ok(())
        }
        CliOutcome::Run {
            opts,
            ghostty_args,
            exec_command,
            startup_action,
            bench_vt,
        } => {
            if bench_vt {
                run_quick_vt_bench();
                return Ok(());
            }
            let event_loop = EventLoop::<AppEvent>::with_user_event().build()?;
            PhantomApp::run_with_cli(event_loop, opts, ghostty_args, exec_command, startup_action)
        }
    }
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
