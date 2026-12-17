mod destination;
pub mod failure;
pub mod model;
mod provider;
mod store;
#[cfg_attr(any(feature = "hosted", not(windows)), path = "transform_disabled.rs")]
mod transform;
mod ui;

use anyhow::{ensure, Context};
use failure::{Failed, InputIssue, Refusal};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use model::{Endpoint, Provider};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use std::{sync::Arc, time::Duration};
use subtle::ConstantTimeEq;
use tokio::sync::Notify;

#[derive(Clone)]
pub struct App {
    pub db: SqlitePool,
    admin_hash: String,
    pub client: reqwest::Client,
    wake: Arc<Notify>,
    pub retention_days: u32,
}

pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
impl App {
    pub async fn open(path: &str, admin_token: &str) -> anyhow::Result<Self> {
        ensure!(
            admin_token.len() >= 24,
            "OSOM_ADMIN_TOKEN must contain at least 24 characters"
        );
        let db = store::open(path).await?;
        store::migrate(&db).await?;
        Ok(Self {
            db,
            admin_hash: hash(admin_token.as_bytes()),
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(90))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            wake: Arc::new(Notify::new()),
            retention_days: 30,
        })
    }
    pub fn router(&self, max_body: usize) -> Router {
        Router::new()
            .route(
                "/",
                get(|| async { axum::response::Redirect::to("/admin") }),
            )
            .route("/admin", get(|| async { Html(ui::page()) }))
            .route(
                "/assets/admin.js",
                get(|| async {
                    (
                        [("content-type", "text/javascript; charset=utf-8")],
                        include_str!("admin.js"),
                    )
                }),
            )
            .route(
                "/assets/admin.css",
                get(|| async {
                    (
                        [("content-type", "text/css; charset=utf-8")],
                        include_str!("admin.css"),
                    )
                }),
            )
            .route(
                "/assets/osom.svg",
                get(|| async { ([("content-type", "image/svg+xml")], include_str!("osom.svg")) }),
            )
            .route("/healthz", get(|| async { Json(json!({"status":"ok"})) }))
            .route("/readyz", get(ready))
            .route("/api/endpoints", get(list_endpoints))
            .route(
                "/api/endpoints/{name}",
                get(get_endpoint).put(save_endpoint).delete(delete_endpoint),
            )
            .route("/api/providers", get(list_providers))
            .route(
                "/api/providers/{name}",
                axum::routing::put(save_provider).delete(delete_provider),
            )
            .route("/api/capabilities", get(capabilities))
            .route("/api/jobs", get(list_jobs))
            .route("/api/jobs/{id}", get(get_job))
            .route("/api/jobs/{id}/retry", post(retry_job))
            .route("/api/events", get(list_events))
            .route("/{name}", post(ingest))
            .layer(DefaultBodyLimit::max(max_body))
            .layer(axum::middleware::from_fn(response_headers))
            .with_state(self.clone())
    }
    fn admin(&self, headers: &HeaderMap) -> Result<(), ApiError> {
        if secure_eq(&self.admin_hash, &token_hash(headers)) {
            Ok(())
        } else {
            Err(ApiError(
                StatusCode::UNAUTHORIZED,
                "Admin token required".into(),
            ))
        }
    }
}
async fn response_headers(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let mut response = next.run(request).await;
    let h = response.headers_mut();
    h.insert("cache-control", "no-store".parse().unwrap());
    h.insert("x-content-type-options", "nosniff".parse().unwrap());
    h.insert("content-security-policy", "default-src 'self'; script-src 'self'; style-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'".parse().unwrap());
    response
}
fn secure_eq(a: &str, b: &str) -> bool {
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}
fn token_hash(h: &HeaderMap) -> String {
    hash(
        h.get("authorization")
            .and_then(|s| s.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            .unwrap_or("")
            .as_bytes(),
    )
}
pub struct ApiError(StatusCode, String);
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error":self.1}))).into_response()
    }
}
impl From<sqlx::Error> for ApiError {
    fn from(_: sqlx::Error) -> Self {
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "State database operation failed".into(),
        )
    }
}
async fn capabilities(State(app): State<App>, h: HeaderMap) -> Result<Json<Value>, ApiError> {
    app.admin(&h)?;
    Ok(Json(json!({"python_transforms": cfg!(not(any(feature = "hosted", not(windows))))})))
}
fn invalid(e: impl std::fmt::Display) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, e.to_string())
}
fn internal() -> ApiError {
    ApiError(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Stored configuration is invalid".into(),
    )
}
async fn ready(State(app): State<App>) -> Result<Json<Value>, ApiError> {
    sqlx::query("SELECT 1").execute(&app.db).await?;
    Ok(Json(json!({"status":"ready"})))
}

async fn list_endpoints(State(app): State<App>, h: HeaderMap) -> Result<Json<Value>, ApiError> {
    app.admin(&h)?;
    let rows = sqlx::query("SELECT config,version FROM endpoints ORDER BY name")
        .fetch_all(&app.db)
        .await?;
    let values: Result<Vec<_>, _> = rows
        .iter()
        .map(|r| {
            serde_json::from_str::<Value>(r.get::<&str, _>("config"))
                .map(|v| json!({"config":v,"version":r.get::<i64,_>("version")}))
        })
        .collect();
    Ok(Json(json!(values.map_err(|_| internal())?)))
}
async fn get_endpoint(
    State(app): State<App>,
    h: HeaderMap,
    Path(name): Path<String>,
) -> Result<Json<Value>, ApiError> {
    app.admin(&h)?;
    let row = sqlx::query("SELECT config,version FROM endpoints WHERE name=?")
        .bind(name)
        .fetch_optional(&app.db)
        .await?
        .ok_or(ApiError(StatusCode::NOT_FOUND, "Endpoint not found".into()))?;
    Ok(Json(
        json!({"config":serde_json::from_str::<Value>(row.get::<&str,_>("config")).map_err(|_|internal())?,"version":row.get::<i64,_>("version")}),
    ))
}
async fn save_endpoint(
    State(app): State<App>,
    h: HeaderMap,
    Path(name): Path<String>,
    Json(ep): Json<Endpoint>,
) -> Result<Json<Value>, ApiError> {
    app.admin(&h)?;
    if ep.name != name {
        return Err(invalid("Endpoint name must match the URL"));
    }
    model::validate_endpoint(&ep).map_err(invalid)?;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(p) = &ep.provider {
        if sqlx::query("SELECT name FROM providers WHERE name=?")
            .bind(p)
            .fetch_optional(&mut *tx)
            .await?
            .is_none()
        {
            return Err(invalid("Selected provider does not exist"));
        }
    }
    let config = serde_json::to_string(&ep).map_err(|_| internal())?;
    let row=sqlx::query("INSERT INTO endpoints(name,config,version) VALUES (?,?,COALESCE((SELECT MAX(version)+1 FROM endpoint_versions WHERE name=?),1)) ON CONFLICT(name) DO UPDATE SET config=excluded.config,version=endpoints.version+1 RETURNING version")
        .bind(&name).bind(&config).bind(&name).fetch_one(&mut *tx).await?;
    let version: i64 = row.get(0);
    sqlx::query("INSERT INTO endpoint_versions(name,version,config) VALUES (?,?,?)")
        .bind(&name)
        .bind(version)
        .bind(config)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO events(endpoint,action,detail) VALUES (?,'endpoint_saved',?)")
        .bind(&name)
        .bind(format!("version {version}"))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(json!({"name":name,"version":version})))
}
async fn delete_endpoint(
    State(app): State<App>,
    h: HeaderMap,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    app.admin(&h)?;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let n = sqlx::query("DELETE FROM endpoints WHERE name=?")
        .bind(&name)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "Endpoint not found".into()));
    }
    sqlx::query("INSERT INTO events(endpoint,action,detail) VALUES (?,'endpoint_deleted','Existing jobs retain their snapshot')").bind(&name).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn list_providers(State(app): State<App>, h: HeaderMap) -> Result<Json<Value>, ApiError> {
    app.admin(&h)?;
    let rows = sqlx::query("SELECT config FROM providers ORDER BY name")
        .fetch_all(&app.db)
        .await?;
    let values: Result<Vec<Value>, _> = rows
        .iter()
        .map(|r| serde_json::from_str(r.get::<&str, _>(0)))
        .collect();
    Ok(Json(json!(values.map_err(|_| internal())?)))
}
async fn save_provider(
    State(app): State<App>,
    h: HeaderMap,
    Path(name): Path<String>,
    Json(p): Json<Provider>,
) -> Result<StatusCode, ApiError> {
    app.admin(&h)?;
    if p.name != name {
        return Err(invalid("Provider name must match URL"));
    }
    model::validate_provider(&p).map_err(invalid)?;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("INSERT INTO providers(name,config) VALUES (?,?) ON CONFLICT(name) DO UPDATE SET config=excluded.config").bind(&name).bind(serde_json::to_string(&p).map_err(|_|internal())?).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO events(endpoint,action,detail) VALUES ('','provider_saved',?)")
        .bind(name)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn delete_provider(
    State(app): State<App>,
    h: HeaderMap,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    app.admin(&h)?;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let used = sqlx::query("SELECT 1 FROM endpoints WHERE json_extract(config,'$.provider')=?")
        .bind(&name)
        .fetch_optional(&mut *tx)
        .await?;
    if used.is_some() {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "Provider is referenced by an endpoint".into(),
        ));
    }
    let n = sqlx::query("DELETE FROM providers WHERE name=?")
        .bind(&name)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(ApiError(StatusCode::NOT_FOUND, "Provider not found".into()));
    }
    sqlx::query("INSERT INTO events(endpoint,action,detail) VALUES ('','provider_deleted',?)")
        .bind(name)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

fn job_json(r: &sqlx::sqlite::SqliteRow, failure: Option<Value>) -> Value {
    json!({"id":r.get::<String,_>("id"),"endpoint":r.get::<String,_>("endpoint"),"state":r.get::<String,_>("state"),"route":r.get::<String,_>("route"),"error":r.get::<Option<String>,_>("error"),"rows":r.get::<i64,_>("row_count"),"attempts":r.get::<i64,_>("attempts"),"created_at":r.get::<String,_>("created_at"),"updated_at":r.get::<String,_>("updated_at"),"failure":failure})
}
async fn list_jobs(State(app): State<App>, h: HeaderMap) -> Result<Json<Value>, ApiError> {
    app.admin(&h)?;
    let rows = sqlx::query("SELECT * FROM jobs ORDER BY created_at DESC,rowid DESC LIMIT 200")
        .fetch_all(&app.db)
        .await?;
    let jobs = rows
        .iter()
        .map(|row| job_json(row, failure(row)))
        .collect::<Vec<_>>();
    Ok(Json(json!(jobs)))
}
async fn get_job(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let row = sqlx::query("SELECT id,endpoint,state,route,error,failure,row_count,attempts,created_at,updated_at,token_hash FROM jobs WHERE id=?")
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or(ApiError(StatusCode::NOT_FOUND, "Job not found".into()))?;
    let caller = token_hash(&h);
    if !secure_eq(&caller, &app.admin_hash) && !secure_eq(&caller, row.get::<&str, _>("token_hash"))
    {
        return Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "Job belongs to another caller".into(),
        ));
    }
    let report = failure::<failure::CallerFailure>(&row).map(|facts| json!(facts.into_report()));
    Ok(Json(job_json(&row, report)))
}
fn failure<T: serde::de::DeserializeOwned>(r: &sqlx::sqlite::SqliteRow) -> Option<T> {
    serde_json::from_str(r.get::<Option<String>, _>("failure").as_deref()?).ok()
}
async fn list_events(State(app): State<App>, h: HeaderMap) -> Result<Json<Value>, ApiError> {
    app.admin(&h)?;
    let rows = sqlx::query("SELECT * FROM events ORDER BY id DESC LIMIT 200")
        .fetch_all(&app.db)
        .await?;
    Ok(Json(json!(rows.iter().map(|r|json!({"job_id":r.get::<Option<String>,_>("job_id"),"endpoint":r.get::<String,_>("endpoint"),"action":r.get::<String,_>("action"),"detail":r.get::<String,_>("detail"),"created_at":r.get::<String,_>("created_at")})).collect::<Vec<_>>())))
}
async fn retry_job(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    app.admin(&h)?;
    let endpoint: Option<String> = sqlx::query_scalar(
        "UPDATE jobs SET state='queued',error=NULL,failure=NULL,updated_at=CURRENT_TIMESTAMP WHERE id=? AND state='failed' AND (payload IS NOT NULL OR prepared IS NOT NULL) RETURNING endpoint",
    )
    .bind(&id)
    .fetch_optional(&app.db)
    .await?;
    let Some(endpoint) = endpoint else {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "Only retained failed jobs can be retried".into(),
        ));
    };
    store::event(&app.db, Some(&id), &endpoint, "retry_requested", "")
        .await
        .map_err(|_| internal())?;
    app.wake.notify_one();
    Ok(StatusCode::ACCEPTED)
}

async fn ingest(
    State(app): State<App>,
    Path(name): Path<String>,
    h: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let row = sqlx::query("SELECT config FROM endpoints WHERE name=?")
        .bind(&name)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ApiError(StatusCode::NOT_FOUND, "Endpoint not found".into()))?;
    let config: String = row.get(0);
    let ep: Endpoint = serde_json::from_str(&config).map_err(|_| internal())?;
    let caller = token_hash(&h);
    let allowed = secure_eq(&caller, &app.admin_hash)
        || (!ep.token_env.is_empty()
            && std::env::var(&ep.token_env)
                .ok()
                .filter(|v| v.len() >= 24)
                .is_some_and(|t| secure_eq(&caller, &hash(t.as_bytes()))));
    if !allowed {
        tx.rollback().await?;
        store::event(&app.db, None, &name, "rejected", "Unauthorized caller")
            .await
            .map_err(|_| internal())?;
        return Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "Valid endpoint bearer token required".into(),
        ));
    }
    if !ep.enabled {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "Endpoint is disabled".into(),
        ));
    }
    if body.is_empty() {
        return Err(invalid("Empty request body"));
    }
    let mime = h
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let key = h
        .get("idempotency-key")
        .map(|v| v.to_str().map(str::to_owned))
        .transpose()
        .map_err(invalid)?;
    if key.as_ref().is_some_and(|k| k.is_empty() || k.len() > 128) {
        return Err(invalid("Idempotency-Key must contain 1–128 characters"));
    }
    let mut fingerprint = Sha256::new();
    fingerprint.update(mime.as_bytes());
    fingerprint.update([0]);
    fingerprint.update(&body);
    let request_hash = format!("{:x}", fingerprint.finalize());
    if let Some(key) = &key {
        if let Some(r)=sqlx::query("SELECT id,request_hash FROM jobs WHERE endpoint=? AND token_hash=? AND idempotency_key=?").bind(&name).bind(&caller).bind(key).fetch_optional(&mut *tx).await? {
            if r.get::<&str,_>("request_hash")!=request_hash{return Err(ApiError(StatusCode::CONFLICT,"Idempotency key was used with different input".into()));}
            let id:String=r.get("id");return Ok((StatusCode::ACCEPTED,Json(json!({"job_id":id,"status_url":format!("/api/jobs/{id}")}))));
        }
    }
    let provider = if let Some(p) = &ep.provider {
        sqlx::query("SELECT config FROM providers WHERE name=?")
            .bind(p)
            .fetch_optional(&mut *tx)
            .await?
            .map(|r| r.get::<String, _>(0))
    } else {
        None
    };
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO jobs(id,endpoint,snapshot,provider,payload,content_type,token_hash,idempotency_key,request_hash) VALUES (?,?,?,?,?,?,?,?,?)")
        .bind(&id).bind(&name).bind(config).bind(provider).bind(body.as_ref()).bind(mime).bind(caller).bind(key).bind(request_hash).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO events(job_id,endpoint,action,detail) VALUES (?,?,'accepted','Durably queued')").bind(&id).bind(name).execute(&mut *tx).await?;
    tx.commit().await?;
    app.wake.notify_one();
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"job_id":id,"status_url":format!("/api/jobs/{id}")})),
    ))
}

pub async fn worker(app: App, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    loop {
        if *shutdown.borrow() {
            break;
        }
        match process_next(&app).await {
            Ok(true) => continue,
            Ok(false) => {}
            Err(_) => {
                tracing::error!("Worker state operation failed; recovering unfinished work");
                // The binary holds an exclusive process lock and runs exactly one worker.
                // If final-state persistence failed, a destination receipt protects replay.
                let _ = sqlx::query("UPDATE jobs SET state='queued' WHERE state='running'")
                    .execute(&app.db)
                    .await;
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
        tokio::select! {_ = app.wake.notified()=>{},_ = tokio::time::sleep(Duration::from_millis(250))=>{},_ = shutdown.changed()=>{break;}}
    }
}

pub async fn process_next(app: &App) -> anyhow::Result<bool> {
    let row=sqlx::query("UPDATE jobs SET state='running',attempts=attempts+1,updated_at=CURRENT_TIMESTAMP WHERE id=(SELECT id FROM jobs WHERE state='queued' ORDER BY created_at,rowid LIMIT 1) RETURNING *").fetch_optional(&app.db).await?;
    let Some(row) = row else { return Ok(false) };
    let id: String = row.get("id");
    let endpoint: String = row.get("endpoint");
    let snapshot: Option<Endpoint> = serde_json::from_str(row.get::<&str, _>("snapshot")).ok();
    let result = process_job(app, &row).await;
    match result {
        Ok(count) => {
            let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
            sqlx::query("UPDATE jobs SET state='succeeded',row_count=?,error=NULL,payload=NULL,prepared=NULL,updated_at=CURRENT_TIMESTAMP WHERE id=?").bind(count as i64).bind(&id).execute(&mut *tx).await?;
            sqlx::query(
                "INSERT INTO events(job_id,endpoint,action,detail) VALUES (?,?,'succeeded',?)",
            )
            .bind(&id)
            .bind(&endpoint)
            .bind(format!("{count} rows committed"))
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            tracing::info!(job_id=%id,endpoint=%endpoint,rows=count,"Job succeeded");
        }
        Err(e) => {
            // Only sanitized stage errors enter history and reports, never
            // provider bodies or DB errors.
            let detail = e.to_string();
            let report = e
                .downcast_ref::<Failed>()
                .map(|failed| failed.report.clone())
                .unwrap_or_else(|| failure::Report::from_error(&e, snapshot.as_ref()));
            let diagnostic = e
                .downcast_ref::<Failed>()
                .and_then(|failed| failed.detail.clone())
                .unwrap_or_else(|| detail.clone());
            let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
            sqlx::query(
                "UPDATE jobs SET state='failed',error=?,failure=?,updated_at=CURRENT_TIMESTAMP WHERE id=?",
            )
            .bind(&detail)
            .bind(report.to_json())
            .bind(&id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO events(job_id,endpoint,action,detail) VALUES (?,?,'failed',?)",
            )
            .bind(&id)
            .bind(&endpoint)
            .bind(
                diagnostic,
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            tracing::warn!(job_id=%id,endpoint=%endpoint,error=%detail,"Job failed");
        }
    }
    Ok(true)
}
async fn process_job(app: &App, row: &sqlx::sqlite::SqliteRow) -> anyhow::Result<usize> {
    let ep: Endpoint = serde_json::from_str(row.get::<&str, _>("snapshot"))
        .context("Invalid endpoint snapshot")?;
    let id: &str = row.get("id");
    let raw: Option<Vec<u8>> = row.get("payload");
    if ep.archive_raw {
        if let Some(raw) = &raw {
            store::archive(&ep.raw_database, id, &ep.name, row.get("content_type"), raw)
                .await
                .map_err(|_| InputIssue::new(Refusal::ArchiveFailed).context("Raw archive write failed; input is retained for retry"))?;
        }
    }
    let prepared: Option<String> = row.get("prepared");
    let rows = if let Some(prepared) = prepared {
        serde_json::from_str::<Vec<Value>>(&prepared)?
    } else {
        let raw = raw.context("Input no longer retained")?;
        let (rows, route) = match model::direct(&ep, &raw, row.get("content_type")) {
            Ok(rows) => (rows, "direct"),
            Err(validation) => {
                // A saved transform that raised is not an extraction problem:
                // letting a model resubmit the row would ship values the
                // operator never configured and hide a broken script.
                if validation
                    .downcast_ref::<model::MappingIssue>()
                    .is_some_and(|issue| issue.blocking())
                {
                    sqlx::query("UPDATE jobs SET route='direct' WHERE id=?")
                        .bind(id)
                        .execute(&app.db)
                        .await?;
                    return Err(Failed::wrap(
                        validation,
                        &ep,
                        "Mapping script failed; the LLM fallback cannot replace the configured transformation",
                    ));
                }
                let p: Option<String> = row.get("provider");
                sqlx::query("UPDATE jobs SET route=? WHERE id=?")
                    .bind(if p.is_some() { "llm" } else { "rejected" })
                    .bind(id)
                    .execute(&app.db)
                    .await?;
                let Some(provider_snapshot) = p else {
                    return Err(Failed::wrap(
                        validation,
                        &ep,
                        "Input does not match the inbound schema and no LLM fallback is configured",
                    ));
                };
                let p: Provider = serde_json::from_str(&provider_snapshot)?;
                ensure!(
                    raw.len() <= 256 * 1024,
                    "Input exceeds the 256 KiB LLM fallback limit"
                );
                let mut feedback = validation.to_string();
                let mut extracted = None;
                for _ in 0..2 {
                    let value=provider::extract(&app.client,&p,&ep,&raw,&feedback).await.map_err(|_| InputIssue::new(Refusal::LlmUnavailable).context("LLM request failed; check provider URL, credentials, model and availability"))?;
                    let validated = serde_json::from_str(&value)
                        .map_err(|_| anyhow::anyhow!("Return valid JSON without prose"))
                        .and_then(|v| model::validate_output(&ep, v));
                    match validated {
                        Ok(rows) => {
                            extracted = Some(rows);
                            break;
                        }
                        Err(e) => feedback = e.to_string(),
                    }
                }
                (
                    extracted.ok_or_else(|| InputIssue::new(Refusal::LlmInvalidOutput).context("LLM output failed destination validation after corrective retry"))?,
                    "llm",
                )
            }
        };
        sqlx::query("UPDATE jobs SET prepared=?,route=?,updated_at=CURRENT_TIMESTAMP WHERE id=?")
            .bind(serde_json::to_string(&rows)?)
            .bind(route)
            .bind(id)
            .execute(&app.db)
            .await?;
        store::event(&app.db, Some(id), &ep.name, "prepared", route).await?;
        rows
    };
    let mut delivered = false;
    for attempt in 0..3 {
        if destination::write(&ep, id, &rows).await.is_ok() {
            delivered = true;
            break;
        }
        if attempt < 2 {
            tokio::time::sleep(Duration::from_millis(250 * (1 << attempt))).await;
        }
    }
    if !delivered {
        return Err(InputIssue::new(Refusal::DestinationUnavailable).context(
            "Database delivery failed after 3 attempts; mapped rows retained for retry. Check connection, table, column types and permissions",
        ));
    }
    Ok(rows.len())
}

pub async fn purge(app: &App) -> anyhow::Result<()> {
    let age = format!("-{} days", app.retention_days);
    sqlx::query(
        "DELETE FROM jobs WHERE state IN ('succeeded','failed') AND updated_at < datetime('now',?)",
    )
    .bind(&age)
    .execute(&app.db)
    .await?;
    sqlx::query("DELETE FROM events WHERE created_at < datetime('now',?)")
        .bind(age)
        .execute(&app.db)
        .await?;
    Ok(())
}
