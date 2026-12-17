use anyhow::{Context, Result};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
    SqlitePool,
};
use std::{path::Path, time::Duration};

pub async fn open(path: &str) -> Result<SqlitePool> {
    if let Some(parent) = Path::new(path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
    {
        tokio::fs::create_dir_all(parent)
            .await
            .context("Cannot create database directory")?;
    }
    let opts = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_secs(10));
    Ok(SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(opts)
        .await?)
}

pub async fn migrate(db: &SqlitePool) -> Result<()> {
    sqlx::raw_sql("
        CREATE TABLE IF NOT EXISTS endpoints(name TEXT PRIMARY KEY, config TEXT NOT NULL, version INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS endpoint_versions(name TEXT NOT NULL, version INTEGER NOT NULL, config TEXT NOT NULL, changed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, PRIMARY KEY(name,version));
        CREATE TABLE IF NOT EXISTS providers(name TEXT PRIMARY KEY, config TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS jobs(
            id TEXT PRIMARY KEY, endpoint TEXT NOT NULL, snapshot TEXT NOT NULL, provider TEXT,
            state TEXT NOT NULL DEFAULT 'queued', route TEXT NOT NULL DEFAULT 'pending',
            payload BLOB, content_type TEXT NOT NULL, prepared TEXT, error TEXT,
            row_count INTEGER NOT NULL DEFAULT 0, attempts INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            token_hash TEXT NOT NULL, idempotency_key TEXT, request_hash TEXT NOT NULL,
            UNIQUE(endpoint,token_hash,idempotency_key));
        CREATE INDEX IF NOT EXISTS jobs_state ON jobs(state,created_at);
        CREATE TABLE IF NOT EXISTS events(
            id INTEGER PRIMARY KEY AUTOINCREMENT, job_id TEXT, endpoint TEXT NOT NULL,
            action TEXT NOT NULL, detail TEXT NOT NULL, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
    ").execute(db).await?;
    // Earlier databases predate caller-visible failure reports.
    let has_failure: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM pragma_table_info('jobs') WHERE name='failure'",
    )
    .fetch_one(db)
    .await?;
    if has_failure == 0 {
        sqlx::query("ALTER TABLE jobs ADD COLUMN failure TEXT")
            .execute(db)
            .await?;
    }
    // One service process owns a state DB. Destination receipts make resumed delivery idempotent.
    sqlx::query("UPDATE jobs SET state='queued' WHERE state='running'")
        .execute(db)
        .await?;
    Ok(())
}

pub async fn event(
    db: &SqlitePool,
    job: Option<&str>,
    endpoint: &str,
    action: &str,
    detail: &str,
) -> Result<()> {
    sqlx::query("INSERT INTO events(job_id,endpoint,action,detail) VALUES (?,?,?,?)")
        .bind(job)
        .bind(endpoint)
        .bind(action)
        .bind(detail)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn archive(
    path: &str,
    job: &str,
    endpoint: &str,
    mime: &str,
    payload: &[u8],
) -> Result<()> {
    let db = open(path).await?;
    let result = async {
        sqlx::query("CREATE TABLE IF NOT EXISTS raw_inputs(job_id TEXT PRIMARY KEY, endpoint TEXT NOT NULL, content_type TEXT NOT NULL, payload BLOB NOT NULL, received_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP)").execute(&db).await?;
        sqlx::query("INSERT OR IGNORE INTO raw_inputs(job_id,endpoint,content_type,payload) VALUES (?,?,?,?)")
            .bind(job).bind(endpoint).bind(mime).bind(payload).execute(&db).await?;
        Ok::<_,anyhow::Error>(())
    }.await;
    db.close().await;
    result
}
