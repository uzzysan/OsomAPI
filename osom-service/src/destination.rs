use crate::model::{DataType, Destination, Endpoint, Engine};
use anyhow::{ensure, Context, Result};
use chrono::{NaiveDate, NaiveDateTime};
use serde_json::Value;
use sqlx::{
    mysql::MySqlConnectOptions, postgres::PgConnectOptions, sqlite::SqliteConnectOptions, Row,
};
use std::{str::FromStr, time::Duration};

fn quote(name: &str, engine: &Engine) -> String {
    if *engine == Engine::Mysql {
        format!("`{name}`")
    } else {
        format!("\"{name}\"")
    }
}
fn column_type(ty: &DataType, format: &str, engine: &Engine) -> String {
    match (ty, engine) {
        (DataType::Integer, _) => "BIGINT".into(),
        (DataType::Boolean, _) => "BOOLEAN".into(),
        (DataType::Decimal, Engine::Sqlite) => "TEXT".into(),
        (DataType::Decimal, _) => format!(
            "DECIMAL(65,{})",
            if format.is_empty() { "28" } else { format }
        ),
        (DataType::Date, _) => "DATE".into(),
        (DataType::Datetime, Engine::Postgres) => "TIMESTAMP".into(),
        (DataType::Datetime, _) => "DATETIME".into(),
        (DataType::Json, Engine::Postgres) => "JSONB".into(),
        (DataType::Json, Engine::Mysql) => "JSON".into(),
        _ => "TEXT".into(),
    }
}
fn create_sql(ep: &Endpoint) -> String {
    let cols = ep
        .mappings
        .iter()
        .map(|m| {
            format!(
                "{} {}{}",
                quote(&m.column.name, &ep.destination.engine),
                column_type(
                    &m.column.data_type,
                    &m.column.format,
                    &ep.destination.engine
                ),
                if m.column.required { " NOT NULL" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "CREATE TABLE IF NOT EXISTS {} ({cols}){}",
        quote(&ep.destination.table, &ep.destination.engine),
        if ep.destination.engine == Engine::Mysql {
            " ENGINE=InnoDB"
        } else {
            ""
        }
    )
}
fn insert_sql(ep: &Endpoint) -> String {
    let cols = ep
        .mappings
        .iter()
        .map(|m| quote(&m.column.name, &ep.destination.engine))
        .collect::<Vec<_>>()
        .join(",");
    let args = (1..=ep.mappings.len())
        .map(|i| {
            if ep.destination.engine == Engine::Postgres {
                format!("${i}")
            } else {
                "?".into()
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "INSERT INTO {} ({cols}) VALUES ({args})",
        quote(&ep.destination.table, &ep.destination.engine)
    )
}
fn password(d: &Destination) -> Result<String> {
    if d.password_env.is_empty() {
        Ok(String::new())
    } else {
        std::env::var(&d.password_env).context("Database password environment variable is missing")
    }
}

/// Receipt and rows commit together. A resumed job cannot append the same batch twice.
pub async fn write(ep: &Endpoint, job: &str, rows: &[Value]) -> Result<()> {
    // Revalidate identifiers and numeric scales even for restored job snapshots.
    crate::model::validate_endpoint(ep)?;
    match ep.destination.engine {
        Engine::Sqlite => {
            let opts = SqliteConnectOptions::new()
                .filename(&ep.destination.database)
                .create_if_missing(true)
                .busy_timeout(Duration::from_secs(10));
            let pool = sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(opts)
                .await?;
            let result = write_sqlite(&pool, ep, job, rows).await;
            pool.close().await;
            result
        }
        Engine::Postgres => {
            let d = &ep.destination;
            let opts = PgConnectOptions::new()
                .host(&d.host)
                .port(if d.port == 0 { 5432 } else { d.port })
                .database(&d.database)
                .username(&d.username)
                .password(&password(d)?);
            let pool = sqlx::postgres::PgPoolOptions::new()
                .max_connections(1)
                .acquire_timeout(Duration::from_secs(10))
                .connect_with(opts)
                .await?;
            let result = write_postgres(&pool, ep, job, rows).await;
            pool.close().await;
            result
        }
        Engine::Mysql => {
            let d = &ep.destination;
            let opts = MySqlConnectOptions::new()
                .host(&d.host)
                .port(if d.port == 0 { 3306 } else { d.port })
                .database(&d.database)
                .username(&d.username)
                .password(&password(d)?);
            let pool = sqlx::mysql::MySqlPoolOptions::new()
                .max_connections(1)
                .acquire_timeout(Duration::from_secs(10))
                .connect_with(opts)
                .await?;
            let result = write_mysql(&pool, ep, job, rows).await;
            pool.close().await;
            result
        }
    }
}

macro_rules! writer {
    ($name:ident, $pool:ty, $db:ty, $decimal:expr, $json:expr, $prepare:ident) => {
        async fn $name(pool: &$pool, ep: &Endpoint, job: &str, rows: &[Value]) -> Result<()> {
            // DDL precedes transaction because MySQL DDL implicitly commits.
            let receipt_ddl = if ep.destination.engine == Engine::Mysql {
                "CREATE TABLE IF NOT EXISTS _osom_receipts (job_id VARCHAR(36) PRIMARY KEY) ENGINE=InnoDB"
            } else {"CREATE TABLE IF NOT EXISTS _osom_receipts (job_id VARCHAR(36) PRIMARY KEY)"};
            sqlx::query(receipt_ddl)
            .execute(pool)
            .await?;
            if ep.destination.create_table {
                sqlx::query(sqlx::AssertSqlSafe(create_sql(ep))).execute(pool).await?;
            }
            $prepare(pool,ep,rows).await?;
            let mut tx = pool.begin().await?;
            let receipt = match ep.destination.engine {
                Engine::Postgres => {
                    "INSERT INTO _osom_receipts(job_id) VALUES ($1) ON CONFLICT DO NOTHING"
                }
                Engine::Mysql => "INSERT IGNORE INTO _osom_receipts(job_id) VALUES (?)",
                Engine::Sqlite => "INSERT OR IGNORE INTO _osom_receipts(job_id) VALUES (?)",
            };
            let inserted = sqlx::query(receipt)
                .bind(job)
                .execute(&mut *tx)
                .await?
                .rows_affected();
            if inserted == 0 {
                tx.rollback().await?;
                return Ok(());
            }
            let statement = insert_sql(ep);
            for row in rows {
                let mut q = sqlx::query::<$db>(sqlx::AssertSqlSafe(statement.as_str()));
                for m in &ep.mappings {
                    let v = &row[&m.column.name];
                    q = match m.column.data_type {
                        DataType::Integer => q.bind(v.as_i64()),
                        DataType::Boolean => q.bind(v.as_bool()),
                        DataType::Decimal => q.bind(($decimal)(v)?),
                        DataType::Date => q.bind(
                            v.as_str()
                                .map(|s| NaiveDate::parse_from_str(s, &m.column.format))
                                .transpose()?,
                        ),
                        DataType::Datetime => q.bind(
                            v.as_str()
                                .map(|s| NaiveDateTime::parse_from_str(s, &m.column.format))
                                .transpose()?,
                        ),
                        DataType::Json => q.bind(($json)(v)),
                        DataType::String => q.bind(v.as_str()),
                    };
                }
                q.execute(&mut *tx).await?;
            }
            tx.commit().await?;
            Ok(())
        }
    };
}
fn decimal(v: &Value) -> Result<Option<rust_decimal::Decimal>> {
    v.as_str()
        .map(rust_decimal::Decimal::from_str_exact)
        .transpose()
        .map_err(Into::into)
}
fn decimal_text(v: &Value) -> Result<Option<String>> {
    Ok(v.as_str().map(str::to_owned))
}
fn json(v: &Value) -> Option<sqlx::types::Json<Value>> {
    if v.is_null() {
        None
    } else {
        Some(sqlx::types::Json(v.clone()))
    }
}
fn json_text(v: &Value) -> Option<String> {
    if v.is_null() {
        None
    } else {
        Some(v.to_string())
    }
}
writer!(
    write_sqlite,
    sqlx::SqlitePool,
    sqlx::Sqlite,
    decimal_text,
    json_text,
    prepare_sqlite
);
writer!(
    write_postgres,
    sqlx::PgPool,
    sqlx::Postgres,
    decimal,
    json,
    prepare_postgres
);
writer!(
    write_mysql,
    sqlx::MySqlPool,
    sqlx::MySql,
    decimal,
    json,
    prepare_mysql
);

async fn prepare_sqlite(_: &sqlx::SqlitePool, _: &Endpoint, _: &[Value]) -> Result<()> {
    Ok(())
}
fn check_scale(column: &str, scale: Option<i64>, rows: &[Value]) -> Result<()> {
    if let Some(scale) = scale {
        for row in rows {
            if let Some(value) = row[column].as_str() {
                let number = rust_decimal::Decimal::from_str_exact(value).map_err(|_| {
                    anyhow::anyhow!("Destination decimal column cannot represent the value")
                })?;
                ensure!(
                    i64::from(number.normalize().scale()) <= scale,
                    "Destination decimal column would round the value"
                );
            }
        }
    }
    Ok(())
}
async fn prepare_postgres(pool: &sqlx::PgPool, ep: &Endpoint, rows: &[Value]) -> Result<()> {
    for m in ep
        .mappings
        .iter()
        .filter(|m| m.column.data_type == DataType::Decimal)
    {
        let scale=sqlx::query("SELECT numeric_scale::BIGINT AS scale FROM information_schema.columns WHERE table_schema=current_schema() AND table_name=$1 AND column_name=$2")
            .bind(&ep.destination.table).bind(&m.column.name).fetch_optional(pool).await?;
        if let Some(r) = scale {
            check_scale(&m.column.name, r.get("scale"), rows)?;
        }
    }
    Ok(())
}
async fn prepare_mysql(pool: &sqlx::MySqlPool, ep: &Endpoint, rows: &[Value]) -> Result<()> {
    sqlx::query("SET SESSION sql_mode = CONCAT(@@sql_mode, ',STRICT_ALL_TABLES')")
        .execute(pool)
        .await?;
    for table in [ep.destination.table.as_str(), "_osom_receipts"] {
        let engine:Option<String>=sqlx::query_scalar("SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME=?").bind(table).fetch_optional(pool).await?;
        ensure!(
            engine.as_deref() == Some("InnoDB"),
            "MySQL destination and receipt tables must use InnoDB"
        );
    }
    for m in ep
        .mappings
        .iter()
        .filter(|m| m.column.data_type == DataType::Decimal)
    {
        let scale=sqlx::query("SELECT CAST(NUMERIC_SCALE AS SIGNED) AS scale FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=DATABASE() AND TABLE_NAME=? AND COLUMN_NAME=?")
            .bind(&ep.destination.table).bind(&m.column.name).fetch_optional(pool).await?;
        if let Some(r) = scale {
            check_scale(&m.column.name, r.get("scale"), rows)?;
        }
    }
    Ok(())
}
