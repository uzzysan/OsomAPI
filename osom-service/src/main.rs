use anyhow::{Context, Result};
use fs2::FileExt;
use osom_service::{worker, App};
use std::{net::SocketAddr, time::Duration};

#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "osom_service=info".into()),
        )
        .init();
    let token = std::env::var("OSOM_ADMIN_TOKEN")
        .context("Set OSOM_ADMIN_TOKEN in .env (at least 24 characters)")?;
    let path = std::env::var("OSOM_STATE_DB").unwrap_or_else(|_| "data/service.db".into());
    if let Some(parent) = std::path::Path::new(&path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(format!("{path}.lock"))?;
    lock.try_lock_exclusive()
        .context("Another service instance is using this state database")?;
    let address: SocketAddr = format!(
        "{}:{}",
        std::env::var("OSOM_HOST").unwrap_or_else(|_| "127.0.0.1".into()),
        std::env::var("OSOM_PORT").unwrap_or_else(|_| "8080".into())
    )
    .parse()
    .context("Invalid OSOM_HOST/OSOM_PORT")?;
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .context("Cannot bind configured service address")?;
    let mut app = App::open(&path, &token).await?;
    app.retention_days = std::env::var("OSOM_RETENTION_DAYS")
        .unwrap_or_else(|_| "30".into())
        .parse()?;
    anyhow::ensure!(app.retention_days > 0, "Retention must be at least one day");
    let limit: usize = std::env::var("OSOM_MAX_BODY_BYTES")
        .unwrap_or_else(|_| "2097152".into())
        .parse()?;
    anyhow::ensure!(limit > 0, "Body limit must be positive");
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let worker_task = tokio::spawn(worker(app.clone(), shutdown_rx));
    let housekeeping = app.clone();
    let purge_task = tokio::spawn(async move {
        loop {
            if osom_service::purge(&housekeeping).await.is_err() {
                tracing::error!("Retention purge failed");
            }
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    });
    tracing::info!(address=%address,"Service listening; open /admin to configure endpoints");
    axum::serve(listener, app.router(limit))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    let _ = shutdown_tx.send(true);
    worker_task.await?;
    purge_task.abort();
    app.db.close().await;
    drop(lock);
    Ok(())
}
