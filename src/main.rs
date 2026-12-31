mod auth;
mod backup;
mod backup_schedule;
mod db;
mod dev;
mod domain;
mod growth_percentiles;
mod i18n;
mod importer;
mod jobs;
mod mcp;
mod oauth;
mod passkeys;
mod push;
mod reminders;
mod storage;
mod version;
mod web;

use std::error::Error;
use std::net::SocketAddr;

use tokio::signal;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    if let Err(err) = run().await {
        tracing::error!(error = %err, "startup failed");
        eprintln!("openberry: {err}");
        std::process::exit(1);
    }
}

/// Listen address: `BIND_ADDR` wins for local/Docker runs, then `PORT`
/// (set by Vercel and other container platforms), then the local default.
fn bind_addr() -> String {
    if let Ok(bind) = std::env::var("BIND_ADDR") {
        if !bind.trim().is_empty() {
            return bind;
        }
    }
    if let Ok(port) = std::env::var("PORT") {
        if !port.trim().is_empty() {
            return format!("0.0.0.0:{}", port.trim());
        }
    }
    "0.0.0.0:3000".to_string()
}

async fn run() -> Result<(), Box<dyn Error>> {
    i18n::init_from_env().map_err(std::io::Error::other)?;
    let db = db::Db::connect_from_env().await.map_err(|err| {
        format!("{err}. Check TURSO_DATABASE_URL and TURSO_AUTH_TOKEN.")
    })?;
    tracing::info!(url = %db.label, remote = db.remote, "database ready");

    if dev::enabled() {
        dev::spawn_watcher();
    }

    let state = web::AppState::new(db).map_err(std::io::Error::other)?;
    jobs::spawn_worker(state.db.clone());
    backup_schedule::spawn_worker(state.db.clone());
    if let Some(push_config) = state.push.clone() {
        push::spawn_worker(state.db.clone(), push_config);
        reminders::spawn_worker(state.db.clone());
    }
    let app = web::router(state);

    let bind = bind_addr();
    let addr: SocketAddr = bind
        .parse()
        .map_err(|err| format!("invalid bind address {bind:?}: {err}"))?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(address = %addr, "listening on http://{addr}");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sigterm) =
            signal::unix::signal(signal::unix::SignalKind::terminate())
        {
            sigterm.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutdown signal received");
}
