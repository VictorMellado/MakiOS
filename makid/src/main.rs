// SPDX-License-Identifier: GPL-3.0-or-later
//! makid — MakiOS daemon.
//!
//! Bridges the MakiOS UI with libvirt (KVM/QEMU). Future home of the Session
//! Manager and the resource-profile engine.

mod api;
mod battery;
mod config;
mod console;
mod devices;
mod displays;
mod engine;
mod error;
mod host;
mod libvirt;
mod media;
mod network;
mod performance;
mod resources;
mod security;
mod sessions;
mod stealth;
mod system;
mod xml;

use std::sync::Arc;

use axum::middleware;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "makid=info,tower_http=warn".into()))
        .init();

    let cfg = config::Config::from_env()?;
    tracing::info!("makid {} · libvirt {}", env!("CARGO_PKG_VERSION"), cfg.libvirt_uri);

    let listen = cfg.listen;
    let ui_dir = cfg.ui_dir.clone();
    let allowed = Arc::new(cfg.allowed_hosts.clone());
    let sessions = sessions::SessionManager::load(&cfg.state_dir);
    let performance = performance::Performance::load(&cfg.state_dir);
    let media =
        media::MediaManager::new(cfg.iso_dirs.first().cloned().unwrap_or_else(|| "/var/lib/libvirt/isos".into()));
    let system = system::System::new(cfg.power);
    let state = Arc::new(api::AppState {
        libvirt: libvirt::Libvirt::new(cfg),
        sessions,
        system,
        network: network::Network::new(),
        battery: battery::Battery::new(),
        engine: engine::Engine::default(),
        performance,
        media,
        devices: devices::Devices::new(),
        cpu: Default::default(),
    });

    // Warm up: report libvirt problems at start instead of on the first request.
    {
        let s = state.clone();
        match tokio::task::spawn_blocking(move || s.libvirt.host_info()).await? {
            Ok(h) => tracing::info!("conectado a libvirt {} en {} (KVM: {})", h.libvirt_version, h.hostname, h.kvm),
            Err(e) => tracing::warn!("libvirt no disponible todavía: {e}"),
        }
    }

    tokio::spawn(engine::Engine::run(state.clone()));

    let mut app = api::router().with_state(state);
    if let Some(dir) = ui_dir {
        let index = dir.join("index.html");
        app = app.fallback_service(ServeDir::new(&dir).fallback(ServeFile::new(index)));
        tracing::info!("sirviendo la interfaz desde {}", dir.display());
    }
    let app = app.layer(middleware::from_fn_with_state(allowed, security::guard)).layer(TraceLayer::new_for_http());

    let listener = tokio::net::TcpListener::bind(listen).await?;
    tracing::info!("escuchando en http://{listen}");
    axum::serve(listener, app).with_graceful_shutdown(shutdown_signal()).await?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM handler");
    tokio::select! {
        _ = ctrl_c => {},
        _ = term.recv() => {},
    }
    tracing::info!("cerrando makid");
}
