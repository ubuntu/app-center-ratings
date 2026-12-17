// Copyright 2024 Canonical Ltd.
// See LICENSE file for licensing details.

use ratings::{Config, Context, db::check_db_conn, grpc::run_server};
use std::{backtrace::Backtrace, io::stdout, panic};
use tracing::{info, subscriber::set_global_default};
use tracing_subscriber::{EnvFilter, FmtSubscriber};

fn install_panic_hook() {
    panic::set_hook(Box::new(|panic| {
        let thread = std::thread::current();
        let location = panic.location();
        let backtrace = Backtrace::capture();
        // Bypass RUST_LOG and omit the payload: dependency panics can carry sensitive data.
        eprintln!(
            "{}",
            serde_json::json!({
                "level": "ERROR",
                "message": "Ratings panicked",
                "thread": thread.name(),
                "file": location.map(|loc| loc.file()),
                "line_number": location.map(|loc| loc.line()),
                "column": location.map(|loc| loc.column()),
                "backtrace": (backtrace.status() == std::backtrace::BacktraceStatus::Captured)
                    .then(|| backtrace.to_string()),
            })
        );
    }));
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    install_panic_hook();
    run()
}

#[tokio::main]
async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let subscriber = FmtSubscriber::builder()
        .with_env_filter(EnvFilter::from_default_env())
        .with_writer(stdout)
        .json()
        .flatten_event(true)
        .with_span_list(true)
        .with_current_span(false)
        .with_file(true)
        .with_line_number(true)
        .with_thread_ids(true)
        .finish();

    set_global_default(subscriber).expect("unable to set a global tracing subscriber");

    info!("loading application context");
    let ctx = Context::new(Config::load()?)?;

    info!("checking DB connectivity");
    check_db_conn().await?; // Ensure that the migrations run before server start

    info!("starting server");
    run_server(ctx).await?;

    Ok(())
}
