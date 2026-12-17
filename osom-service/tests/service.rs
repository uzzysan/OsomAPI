use axum::{routing::post, Json, Router};
use osom_service::{model::Endpoint, App};
use serde_json::{json, Value};
use sqlx::Row;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tempfile::TempDir;

#[tokio::test]
async fn concurrent_submissions_worker_and_retention() {
    let t = TestApp::new().await;
    t.save(&t.endpoint()).await;
    let (shutdown, rx) = tokio::sync::watch::channel(false);
    let worker = tokio::spawn(osom_service::worker(t.app.clone(), rx));
    let mut tasks = Vec::new();
    for _ in 0..12 {
        let client = t.client.clone();
        let url = t.url.clone();
        tasks.push(tokio::spawn(async move {
            client
                .post(format!("{url}/orders"))
                .bearer_auth(TOKEN)
                .header("content-type", "application/json")
                .header("idempotency-key", "concurrent")
                .body(valid())
                .send()
                .await
                .unwrap()
        }));
    }
    let mut ids = std::collections::HashSet::new();
    for task in tasks {
        let r = task.await.unwrap();
        let status = r.status();
        let body = r.text().await.unwrap();
        assert_eq!(status, 202, "{body}");
        let v: Value = serde_json::from_str(&body).unwrap();
        ids.insert(v["job_id"].as_str().unwrap().to_owned());
    }
    assert_eq!(ids.len(), 1);
    let id = ids.iter().next().unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let j = t.job(id).await;
            if j["state"] == "succeeded" {
                break;
            }
            assert_ne!(j["state"], "failed", "{j}");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await
        }
    })
    .await
    .unwrap();
    shutdown.send(true).unwrap();
    worker.await.unwrap();
    assert!(!t.dir.path().join("raw.db").exists());
    sqlx::query("UPDATE jobs SET updated_at=datetime('now','-31 days')")
        .execute(&t.app.db)
        .await
        .unwrap();
    sqlx::query("UPDATE events SET created_at=datetime('now','-31 days')")
        .execute(&t.app.db)
        .await
        .unwrap();
    osom_service::purge(&t.app).await.unwrap();
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs")
        .fetch_one(&t.app.db)
        .await
        .unwrap();
    assert_eq!(n, 0);
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM events")
        .fetch_one(&t.app.db)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn malformed_llm_json_gets_corrective_retry() {
    let t = TestApp::new().await;
    let (url, calls, mock) = mock_provider(vec![
        "Here is some prose, not JSON",
        r#"[{"customer_name":"Ada","order_date":"2026-10-05","total":"12.30"}]"#,
    ])
    .await;
    configure_provider(&t, &url).await;
    let mut ep = t.endpoint();
    ep["provider"] = json!("local");
    t.save(&ep).await;
    let s = t.submit("unexpected text", "text/plain", None).await;
    assert_eq!(t.run(&s).await["state"], "succeeded");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    mock.abort();
}

#[tokio::test]
async fn scoped_caller_cannot_read_admin_or_other_jobs() {
    let t = TestApp::new().await;
    let mut ep = t.endpoint();
    const CALLER: &str = "isolated-caller-token-more-than-24-chars";
    std::env::set_var("OSOM_TEST_CALLER_SCOPED", CALLER);
    ep["token_env"] = json!("OSOM_TEST_CALLER_SCOPED");
    t.save(&ep).await;
    let r = t
        .client
        .post(format!("{}/orders", t.url))
        .bearer_auth(CALLER)
        .header("content-type", "application/json")
        .body(valid())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 202);
    let j: Value = r.json().await.unwrap();
    let id = j["job_id"].as_str().unwrap();
    assert_eq!(
        t.client
            .get(format!("{}/api/jobs/{id}", t.url))
            .bearer_auth(CALLER)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        t.client
            .get(format!("{}/api/jobs/{id}", t.url))
            .bearer_auth("different-token")
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        t.client
            .get(format!("{}/api/endpoints", t.url))
            .bearer_auth(CALLER)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    // Poll an older job containing private diagnostics with a non-admin token.
    let stored = json!({"code":"column_invalid", "field":"private_column",
        "names":["private_input"], "message":"private_column", "row":3,
        "reason":"invalid_value", "extra":"private_metadata"});
    sqlx::query("UPDATE jobs SET state='failed',failure=? WHERE id=?")
        .bind(stored.to_string())
        .bind(id)
        .execute(&t.app.db)
        .await
        .unwrap();
    let polled: Value = t
        .client
        .get(format!("{}/api/jobs/{id}", t.url))
        .bearer_auth(CALLER)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!polled.to_string().contains("private_"));
    assert_eq!(polled["failure"]["row"], 3);
    assert_eq!(polled["failure"]["code"], "column_invalid");
    ep["enabled"] = json!(false);
    t.save(&ep).await;
    assert_eq!(
        t.client
            .post(format!("{}/orders", t.url))
            .bearer_auth(CALLER)
            .body(valid())
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    std::env::remove_var("OSOM_TEST_CALLER_SCOPED");
}

#[tokio::test]
#[ignore = "Requires disposable PostgreSQL on 15432, MySQL on 13306 and OSOM_TEST_DB_PASSWORD"]
async fn remote_database_destinations_store_native_types() {
    for engine in ["postgres", "mysql"] {
        let t = TestApp::new().await;
        let mut ep = t.endpoint();
        let table = format!("t_{}", uuid::Uuid::new_v4().simple());
        ep["destination"] = json!({"engine":engine,"host":"127.0.0.1","port":if engine=="postgres"{15432}else{13306},"database":"osom_test","username":if engine=="postgres"{"postgres"}else{"root"},"password_env":"OSOM_TEST_DB_PASSWORD","table":table,"create_table":true});
        ep["fields"].as_array_mut().unwrap().extend([
            json!({"name":"active","data_type":"boolean"}),
            json!({"name":"count","data_type":"integer"}),
            json!({"name":"extra","data_type":"json"}),
        ]);
        ep["mappings"].as_array_mut().unwrap().extend([
            json!({"source":"active","name":"active","data_type":"boolean"}),
            json!({"source":"count","name":"quantity","data_type":"integer"}),
            json!({"source":"extra","name":"extra","data_type":"json"}),
        ]);
        t.save(&ep).await;
        let s=t.submit(r#"{"customer":"O'Reilly","day":"05.10.2026","amount":"12.30","active":true,"count":7,"extra":{"note":"kept"}}"#,"application/json",None).await;
        let j = t.run(&s).await;
        assert_eq!(j["state"], "succeeded", "{engine}: {j}");
        let password = std::env::var("OSOM_TEST_DB_PASSWORD").unwrap();
        if engine == "postgres" {
            let pool = sqlx::postgres::PgPoolOptions::new()
                .connect_with(
                    sqlx::postgres::PgConnectOptions::new()
                        .host("127.0.0.1")
                        .port(15432)
                        .username("postgres")
                        .password(&password)
                        .database("osom_test"),
                )
                .await
                .unwrap();
            let r = sqlx::query(sqlx::AssertSqlSafe(format!("SELECT * FROM {table}")))
                .fetch_one(&pool)
                .await
                .unwrap();
            assert_eq!(r.get::<String, _>("customer_name"), "O'Reilly");
            assert!(r.get::<bool, _>("active"));
            assert_eq!(r.get::<i64, _>("quantity"), 7);
            assert_eq!(
                r.get::<rust_decimal::Decimal, _>("total").to_string(),
                "12.30"
            );
            assert_eq!(
                r.get::<chrono::NaiveDate, _>("order_date").to_string(),
                "2026-10-05"
            );
            assert_eq!(
                r.get::<sqlx::types::Json<Value>, _>("extra").0,
                json!({"note":"kept"})
            );
            pool.close().await;
        } else {
            let pool = sqlx::mysql::MySqlPoolOptions::new()
                .connect_with(
                    sqlx::mysql::MySqlConnectOptions::new()
                        .host("127.0.0.1")
                        .port(13306)
                        .username("root")
                        .password(&password)
                        .database("osom_test"),
                )
                .await
                .unwrap();
            let r = sqlx::query(sqlx::AssertSqlSafe(format!("SELECT * FROM {table}")))
                .fetch_one(&pool)
                .await
                .unwrap();
            assert_eq!(r.get::<String, _>("customer_name"), "O'Reilly");
            assert!(r.get::<bool, _>("active"));
            assert_eq!(r.get::<i64, _>("quantity"), 7);
            assert_eq!(
                r.get::<rust_decimal::Decimal, _>("total").to_string(),
                "12.30"
            );
            assert_eq!(
                r.get::<chrono::NaiveDate, _>("order_date").to_string(),
                "2026-10-05"
            );
            assert_eq!(
                r.get::<sqlx::types::Json<Value>, _>("extra").0,
                json!({"note":"kept"})
            );
            pool.close().await;
        }
        // Existing destination has scale 2. A wider mapping must not silently round.
        ep["fields"][2]["format"] = json!("3");
        ep["mappings"][2]["format"] = json!("3");
        t.save(&ep).await;
        let s=t.submit(r#"{"customer":"Ada","day":"05.10.2026","amount":"12.345","active":true,"count":7,"extra":{}}"#,"application/json",None).await;
        let j = t.run(&s).await;
        assert_eq!(j["state"], "failed", "{engine}: {j}");
        assert_eq!(j["route"], "direct");
    }
}

const TOKEN: &str = "test-admin-token-at-least-24-characters";
struct TestApp {
    app: App,
    url: String,
    client: reqwest::Client,
    server: tokio::task::JoinHandle<()>,
    dir: TempDir,
}
impl Drop for TestApp {
    fn drop(&mut self) {
        self.server.abort();
    }
}
impl TestApp {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let app = App::open(dir.path().join("state.db").to_str().unwrap(), TOKEN)
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let router = app.router(4096);
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self {
            app,
            url,
            client: reqwest::Client::new(),
            server,
            dir,
        }
    }
    fn endpoint(&self) -> Value {
        json!({"name":"orders","input_format":"json","fields":[{"name":"customer","data_type":"string","required":true},{"name":"day","data_type":"date","format":"%d.%m.%Y","required":true},{"name":"amount","data_type":"decimal","format":"2","required":true}],"mappings":[{"source":"customer","name":"customer_name","data_type":"string","required":true},{"source":"day","name":"order_date","data_type":"date","format":"%Y-%m-%d","required":true},{"source":"amount","name":"total","data_type":"decimal","format":"2","required":true}],"destination":{"engine":"sqlite","database":self.dir.path().join("results.db"),"table":"orders","create_table":true},"raw_database":self.dir.path().join("raw.db")})
    }
    async fn put(&self, path: &str, value: &Value) -> reqwest::Response {
        self.client
            .put(format!("{}{path}", self.url))
            .bearer_auth(TOKEN)
            .json(value)
            .send()
            .await
            .unwrap()
    }
    async fn save(&self, value: &Value) {
        let r = self.put("/api/endpoints/orders", value).await;
        let status = r.status();
        let body = r.text().await.unwrap();
        assert_eq!(status, 200, "{body}");
    }
    async fn submit(&self, data: &str, mime: &str, key: Option<&str>) -> Value {
        let mut r = self
            .client
            .post(format!("{}/orders", self.url))
            .bearer_auth(TOKEN)
            .header("content-type", mime)
            .body(data.to_owned());
        if let Some(k) = key {
            r = r.header("idempotency-key", k);
        }
        let r = r.send().await.unwrap();
        let status = r.status();
        let text = r.text().await.unwrap();
        assert_eq!(status, 202, "{text}");
        serde_json::from_str(&text).unwrap()
    }
    async fn job(&self, id: &str) -> Value {
        self.client
            .get(format!("{}/api/jobs/{id}", self.url))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }
    async fn run(&self, submitted: &Value) -> Value {
        assert!(osom_service::process_next(&self.app).await.unwrap());
        self.job(submitted["job_id"].as_str().unwrap()).await
    }
    async fn result_db(&self) -> sqlx::SqlitePool {
        sqlx::sqlite::SqlitePoolOptions::new()
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(self.dir.path().join("results.db")),
            )
            .await
            .unwrap()
    }
}
fn valid() -> &'static str {
    r#"{"customer":"Ada","day":"05.10.2026","amount":"12.30"}"#
}

async fn mock_provider(
    responses: Vec<&'static str>,
) -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let router = Router::new().route(
        "/chat/completions",
        post(move |Json(body): Json<Value>| {
            let count = count.clone();
            let responses = responses.clone();
            async move {
                assert!(body["messages"][0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("Expected inbound fields"));
                assert!(body["messages"][0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("Desired output fields"));
                let i = count
                    .fetch_add(1, Ordering::SeqCst)
                    .min(responses.len() - 1);
                Json(json!({"choices":[{"message":{"content":responses[i]}}]}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (url, calls, task)
}
async fn configure_provider(t: &TestApp, url: &str) {
    let r = t
        .put(
            "/api/providers/local",
            &json!({"name":"local","kind":"openai_compatible","base_url":url,"model":"scripted"}),
        )
        .await;
    assert_eq!(r.status(), 204, "{}", r.text().await.unwrap());
}

#[tokio::test]
async fn direct_mapping_skips_llm_archives_exact_bytes_and_purges_working_payload() {
    let t = TestApp::new().await;
    let (url, calls, mock) = mock_provider(vec!["invalid"]).await;
    configure_provider(&t, &url).await;
    let mut ep = t.endpoint();
    ep["provider"] = json!("local");
    ep["archive_raw"] = json!(true);
    t.save(&ep).await;
    let submitted = t.submit(valid(), "application/json", None).await;
    let job = t.run(&submitted).await;
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["route"], "direct");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let db = t.result_db().await;
    let row = sqlx::query("SELECT customer_name,order_date,total FROM orders")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>(0), "Ada");
    assert_eq!(row.get::<String, _>(1), "2026-10-05");
    assert_eq!(row.get::<String, _>(2), "12.30");
    let archive = sqlx::sqlite::SqlitePoolOptions::new()
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(t.dir.path().join("raw.db")),
        )
        .await
        .unwrap();
    let raw: Vec<u8> = sqlx::query_scalar("SELECT payload FROM raw_inputs")
        .fetch_one(&archive)
        .await
        .unwrap();
    assert_eq!(raw, valid().as_bytes());
    let row = sqlx::query("SELECT payload,prepared FROM jobs")
        .fetch_one(&t.app.db)
        .await
        .unwrap();
    assert!(row.get::<Option<Vec<u8>>, _>(0).is_none());
    assert!(row.get::<Option<String>, _>(1).is_none());
    assert!(job.get("records").is_none());
    mock.abort();
    db.close().await;
    archive.close().await;
}

#[tokio::test]
async fn fallback_repairs_once_and_validates_before_delivery() {
    let t = TestApp::new().await;
    let (url, calls, mock) = mock_provider(vec![
        r#"[{"customer_name":"Ada","order_date":"bad","total":"12.30"}]"#,
        r#"[{"customer_name":"Ada","order_date":"2026-10-05","total":"12.30"}]"#,
    ])
    .await;
    configure_provider(&t, &url).await;
    let mut ep = t.endpoint();
    ep["provider"] = json!("local");
    t.save(&ep).await;
    let s = t
        .submit(
            "Customer Ada paid 12.30 on October 5, 2026",
            "text/plain",
            None,
        )
        .await;
    let j = t.run(&s).await;
    assert_eq!(j["state"], "succeeded", "{j}");
    assert_eq!(j["route"], "llm");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    mock.abort();
}

#[tokio::test]
async fn bad_llm_output_fails_without_writing_rows_and_is_logged() {
    let t = TestApp::new().await;
    let (url, calls, mock) = mock_provider(vec![
        r#"[{"customer_name":"Ada","order_date":"2026-02-30","total":"12.30"}]"#,
    ])
    .await;
    configure_provider(&t, &url).await;
    let mut ep = t.endpoint();
    ep["provider"] = json!("local");
    ep["archive_raw"] = json!(true);
    t.save(&ep).await;
    let s = t.submit("unstructured input", "text/plain", None).await;
    let j = t.run(&s).await;
    assert_eq!(j["state"], "failed");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(j["failure"]["code"], "llm_invalid_output");
    assert_eq!(j["failure"]["retryable"], false);
    assert!(!t.dir.path().join("results.db").exists());
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM events WHERE action='failed'")
        .fetch_one(&t.app.db)
        .await
        .unwrap();
    assert_eq!(count, 1);
    assert!(t.dir.path().join("raw.db").exists());
    mock.abort();
}

#[tokio::test]
async fn idempotency_auth_crud_snapshot_and_recovery() {
    let t = TestApp::new().await;
    t.save(&t.endpoint()).await;
    assert_eq!(
        t.client
            .get(format!("{}/api/endpoints", t.url))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        t.client
            .post(format!("{}/orders", t.url))
            .body(valid())
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let s = t.submit(valid(), "application/json", Some("one")).await;
    let again = t.submit(valid(), "application/json", Some("one")).await;
    assert_eq!(s, again);
    let conflict = t
        .client
        .post(format!("{}/orders", t.url))
        .bearer_auth(TOKEN)
        .header("content-type", "application/json")
        .header("idempotency-key", "one")
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(conflict.status(), 409);
    let mut changed = t.endpoint();
    changed["destination"]["table"] = json!("other_table");
    t.save(&changed).await;
    let reopened = App::open(t.dir.path().join("state.db").to_str().unwrap(), TOKEN)
        .await
        .unwrap();
    assert!(osom_service::process_next(&reopened).await.unwrap());
    let db = t.result_db().await;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM orders")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(n, 1);
    let versions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM endpoint_versions")
        .fetch_one(&t.app.db)
        .await
        .unwrap();
    assert_eq!(versions, 2);
    let res = t
        .client
        .delete(format!("{}/api/endpoints/orders", t.url))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 204);
    assert_eq!(
        t.client
            .post(format!("{}/orders", t.url))
            .bearer_auth(TOKEN)
            .body(valid())
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    db.close().await;
    reopened.db.close().await;
}

#[tokio::test]
async fn csv_types_and_invalid_batch_are_all_or_nothing() {
    let t = TestApp::new().await;
    let mut ep = t.endpoint();
    ep["input_format"] = json!("csv");
    t.save(&ep).await;
    let s = t
        .submit(
            "customer,day,amount\nAda,05.10.2026,12.30\nBob,06.10.2026,5.00\n",
            "text/csv",
            None,
        )
        .await;
    assert_eq!(t.run(&s).await["rows"], 2);
    let s = t
        .submit(
            "customer,day,amount\nValid,05.10.2026,1.00\nBad,31.02.2026,2.00\n",
            "text/csv",
            None,
        )
        .await;
    assert_eq!(t.run(&s).await["state"], "failed");
    let db = t.result_db().await;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM orders")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(n, 2);
    db.close().await;
}

#[tokio::test]
async fn delivery_retry_uses_checkpoint_and_receipt_prevents_duplicates() {
    let t = TestApp::new().await;
    let (url, calls, mock) = mock_provider(vec![
        r#"[{"customer_name":"Ada","order_date":"2026-10-05","total":"12.30"}]"#,
    ])
    .await;
    configure_provider(&t, &url).await;
    let mut ep = t.endpoint();
    ep["provider"] = json!("local");
    ep["destination"]["create_table"] = json!(false);
    t.save(&ep).await;
    let s = t.submit("Some invoice", "text/plain", None).await;
    let j = t.run(&s).await;
    assert_eq!(j["state"], "failed");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let db = t.result_db().await;
    sqlx::query("CREATE TABLE orders(customer_name TEXT,order_date TEXT,total TEXT)")
        .execute(&db)
        .await
        .unwrap();
    let id = s["job_id"].as_str().unwrap();
    let checkpoint: String = sqlx::query_scalar("SELECT prepared FROM jobs WHERE id=?")
        .bind(id)
        .fetch_one(&t.app.db)
        .await
        .unwrap();
    let r = t
        .client
        .post(format!("{}/api/jobs/{id}/retry", t.url))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 202);
    assert_eq!(t.run(&s).await["state"], "succeeded");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    // Simulate a crash after destination commit but before marking the job successful.
    sqlx::query("UPDATE jobs SET state='queued',prepared=? WHERE id=?")
        .bind(checkpoint)
        .bind(id)
        .execute(&t.app.db)
        .await
        .unwrap();
    assert_eq!(t.run(&s).await["state"], "succeeded");
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM orders")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(n, 1);
    mock.abort();
    db.close().await;
}

#[tokio::test]
async fn configuration_guards_body_limit_and_ui_are_available() {
    let t = TestApp::new().await;
    let mut ep = t.endpoint();
    ep["destination"]["table"] = json!("orders; DROP TABLE jobs");
    assert_eq!(t.put("/api/endpoints/orders", &ep).await.status(), 400);
    let mut ep = t.endpoint();
    ep["fields"][1]["format"] = json!("%Q");
    assert_eq!(t.put("/api/endpoints/orders", &ep).await.status(), 400);
    for format in ["%Y", "%H:%M", "%Y-%m-%d %z"] {
        let mut ep = t.endpoint();
        ep["fields"][1]["format"] = json!(format);
        assert_eq!(
            t.put("/api/endpoints/orders", &ep).await.status(),
            400,
            "Unsafe date format {format}"
        );
    }
    t.save(&t.endpoint()).await;
    let r = t
        .client
        .post(format!("{}/orders", t.url))
        .bearer_auth(TOKEN)
        .body("x".repeat(4097))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 413);
    let html = t
        .client
        .get(format!("{}/admin", t.url))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(html.contains("Inbound fields"));
    assert!(html.contains("/assets/admin.js"));
    assert!(html.contains("/assets/osom.svg"));
    let icon = t.client.get(format!("{}/assets/osom.svg", t.url)).send().await.unwrap();
    assert_eq!(icon.status(), 200);
    assert_eq!(icon.headers()["content-type"], "image/svg+xml");
    assert!(icon.text().await.unwrap().starts_with("<svg"));
    assert!(!html.contains(TOKEN));
    let mut ep: Endpoint = serde_json::from_value(t.endpoint()).unwrap();
    ep.fields[2].format = "2".into();
    assert!(osom_service::model::direct(
        &ep,
        br#"{"customer":"A","day":"05.10.2026","amount":"12.345"}"#,
        "application/json"
    )
    .is_err());
}

#[tokio::test]
async fn mapping_labels_stay_in_admin_events_and_values_stay_private() {
    let service = TestApp::new().await;
    service.save(&service.endpoint()).await;
    let submitted = service
        .submit(
            r#"{"customer":"PRIVATE","day":"PRIVATE","amount":"12.30"}"#,
            "application/json",
            None,
        )
        .await;
    let job = service.run(&submitted).await;
    assert_eq!(job["state"], "failed");
    assert!(job["failure"].get("field").is_none());
    assert!(!job.to_string().contains("day"));
    assert!(!job.to_string().contains("PRIVATE"));
    let events: Vec<Value> = service
        .client
        .get(format!("{}/api/events", service.url))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let failure = events
        .iter()
        .find(|event| event["action"] == "failed")
        .unwrap();
    assert_eq!(failure["job_id"], submitted["job_id"]);
    assert!(failure["detail"]
        .as_str()
        .unwrap()
        .contains("Inbound field \"day\""));
    assert!(!failure.to_string().contains("PRIVATE"));
}
#[tokio::test]
async fn callers_receive_a_structured_failure_without_values_or_secrets() {
    let t = TestApp::new().await;
    t.save(&t.endpoint()).await;

    // A later record fails; keep its position without naming the missing field.
    let submitted = t
        .submit(
            r#"[{"customer":"PRIVATE","day":"05.10.2026","amount":"12.30"},{"customer":"PRIVATE","day":"05.10.2026"}]"#,
            "application/json",
            None,
        )
        .await;
    let job = t.run(&submitted).await;
    assert_eq!(job["state"], "failed");
    assert_eq!(
        job["failure"],
        json!({
            "code": "field_invalid",
            "message": "An inbound value does not satisfy the configured field.",
            "retryable": false,
            "side": "inbound",
            "reason": "missing_required",
            "row": 2
        })
    );
    assert!(!job.to_string().contains("PRIVATE"));
    assert!(!job.to_string().contains("amount"));

    // The inbound value is valid; the destination column refuses its precision.
    let mut ep = t.endpoint();
    ep["mappings"][2]["format"] = json!("0");
    t.save(&ep).await;
    let submitted = t.submit(valid(), "application/json", None).await;
    let job = t.run(&submitted).await;
    assert_eq!(job["failure"]["code"], "column_invalid");
    assert_eq!(job["failure"]["side"], "column");
    assert!(job["failure"].get("field").is_none());
    assert!(!job.to_string().contains("total"));
    assert_eq!(job["failure"]["reason"], "invalid_value");
    assert_eq!(job["failure"]["row"], 1);
    assert!(!job["failure"].to_string().contains("12.30"));

    // Unexpected keys can themselves be private or match destination names.
    let submitted = t
        .submit(
            r#"{"customer":"PRIVATE","day":"05.10.2026","amount":"12.30","bonus":"PRIVATE"}"#,
            "application/json",
            None,
        )
        .await;
    let job = t.run(&submitted).await;
    assert_eq!(job["failure"]["code"], "unexpected_fields");
    assert!(job["failure"].get("names").is_none());
    assert!(!job.to_string().contains("bonus"));
    assert!(!job["failure"].to_string().contains("PRIVATE"));

    for (body, mime, code) in [
        (r#"{"customer":"#, "application/json", "invalid_json"),
        (valid(), "text/csv", "content_type_mismatch"),
        ("[]", "application/json", "record_count"),
        ("42", "application/json", "invalid_shape"),
    ] {
        let submitted = t.submit(body, mime, None).await;
        let job = t.run(&submitted).await;
        assert_eq!(job["failure"]["code"], code, "{body}");
        assert_eq!(job["failure"]["retryable"], false);
        assert!(job["failure"].get("field").is_none());
        assert!(job["failure"].get("row").is_none());
    }

    // Only the accepting caller or the admin reads a failure.
    let id = submitted["job_id"].as_str().unwrap();
    let status = t
        .client
        .get(format!("{}/api/jobs/{id}", t.url))
        .bearer_auth("another-caller-token-long-enough")
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, 401);
}

#[tokio::test]
async fn unavailable_services_report_a_retryable_failure_and_retry_clears_it() {
    let t = TestApp::new().await;
    let mut ep = t.endpoint();
    ep["destination"]["database"] =
        json!(t.dir.path().join("missing").join("results.db").join("rows"));
    t.save(&ep).await;
    let submitted = t.submit(valid(), "application/json", None).await;
    let job = t.run(&submitted).await;
    assert_eq!(job["state"], "failed");
    assert_eq!(job["failure"]["code"], "destination_unavailable");
    assert_eq!(job["failure"]["retryable"], true);
    let id = submitted["job_id"].as_str().unwrap();
    let retry = t
        .client
        .post(format!("{}/api/jobs/{id}/retry", t.url))
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(retry.status(), 202);
    let queued: Value = t.job(id).await;
    assert_eq!(queued["state"], "queued");
    assert!(queued["failure"].is_null());
    assert!(queued["error"].is_null());
}

#[tokio::test]
async fn capabilities_state_whether_python_runs_and_need_the_admin_token() {
    let t = TestApp::new().await;
    t.put(
        "/api/providers/unreachable",
        &json!({"name":"unreachable","kind":"openai_compatible","base_url":"http://127.0.0.1:9","model":"none"}),
    )
    .await;
    let mut ep = t.endpoint();
    ep["provider"] = json!("unreachable");
    t.save(&ep).await;
    let submitted = t.submit("unstructured input", "text/plain", None).await;
    let job = t.run(&submitted).await;
    assert_eq!(job["state"], "failed");
    assert_eq!(job["failure"]["code"], "llm_unavailable");
    assert_eq!(job["failure"]["retryable"], true);
    let url = format!("{}/api/capabilities", t.url);
    let status = t.client.get(&url).send().await.unwrap().status();
    assert_eq!(status, 401);
    let capabilities: Value = t
        .client
        .get(&url)
        .bearer_auth(TOKEN)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        capabilities,
        json!({"python_transforms": cfg!(not(any(feature = "hosted", not(windows))))})
    );
}
