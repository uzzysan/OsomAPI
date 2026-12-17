use crate::failure::{truncate_names, InputIssue, Reason, Refusal, Side};
use anyhow::{bail, ensure, Context, Result};
use chrono::{NaiveDate, NaiveDateTime};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{collections::HashSet, fmt::Write, str::FromStr};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DataType {
    String,
    Integer,
    Decimal,
    Boolean,
    Date,
    Datetime,
    Json,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub name: String,
    pub data_type: DataType,
    #[serde(default)]
    pub format: String,
    #[serde(default = "yes")]
    pub required: bool,
}
fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    pub source: String,
    /// Saved `transform(value)` source. Empty keeps the typed cell unchanged.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub script: String,
    #[serde(flatten)]
    pub column: Field,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Engine {
    Sqlite,
    Postgres,
    Mysql,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Destination {
    pub engine: Engine,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    pub database: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password_env: String,
    pub table: String,
    #[serde(default)]
    pub create_table: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default = "json_format")]
    pub input_format: String,
    #[serde(default)]
    pub allow_extra_fields: bool,
    pub fields: Vec<Field>,
    pub mappings: Vec<Mapping>,
    pub destination: Destination,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub instructions: String,
    #[serde(default)]
    pub archive_raw: bool,
    #[serde(default = "raw_path")]
    pub raw_database: String,
    #[serde(default)]
    pub token_env: String,
}
fn json_format() -> String {
    "json".into()
}
fn raw_path() -> String {
    "data/raw.db".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub name: String,
    pub kind: String,
    pub base_url: String,
    pub model: String,
    #[serde(default)]
    pub api_key_env: String,
}

pub fn identifier(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && name
            .bytes()
            .enumerate()
            .all(|(i, c)| c == b'_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit()))
}
pub fn env_name(name: &str) -> bool {
    identifier(name)
}
pub fn validate_provider(p: &Provider) -> Result<()> {
    ensure!(identifier(&p.name), "Provider name must be an identifier");
    ensure!(
        [
            "openai",
            "openai_compatible",
            "anthropic",
            "ollama",
            "gemini"
        ]
        .contains(&p.kind.as_str()),
        "Unknown provider kind"
    );
    let url = reqwest::Url::parse(&p.base_url).context("Invalid provider URL")?;
    ensure!(
        ["http", "https"].contains(&url.scheme()) && url.host_str().is_some(),
        "Provider requires an HTTP(S) URL"
    );
    ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "Provider URL must not contain credentials, query or fragment"
    );
    ensure!(!p.model.trim().is_empty(), "Model is required");
    ensure!(
        p.api_key_env.is_empty() || env_name(&p.api_key_env),
        "Invalid API key environment reference"
    );
    ensure!(
        ["ollama", "openai_compatible"].contains(&p.kind.as_str()) || !p.api_key_env.is_empty(),
        "Cloud providers require an API key environment reference"
    );
    Ok(())
}

pub fn validate_endpoint(ep: &Endpoint) -> Result<()> {
    ensure!(
        identifier(&ep.name)
            && !["admin", "api", "healthz", "readyz", "assets", "favicon", "metrics"]
                .contains(&ep.name.as_str()),
        "Invalid or reserved endpoint name"
    );
    ensure!(
        ["json", "csv"].contains(&ep.input_format.as_str()),
        "Input format must be json or csv"
    );
    ensure!(
        !ep.fields.is_empty() && ep.fields.len() <= 128,
        "Specify 1–128 inbound fields"
    );
    ensure!(
        !ep.mappings.is_empty() && ep.mappings.len() <= 128,
        "Specify 1–128 destination columns"
    );
    ensure!(
        ep.token_env.is_empty() || env_name(&ep.token_env),
        "Invalid caller token environment reference"
    );
    let mut fields = HashSet::new();
    for f in &ep.fields {
        validate_field(f)?;
        ensure!(
            fields.insert(&f.name),
            "Duplicate inbound field: {}",
            f.name
        );
    }
    let mut columns = HashSet::new();
    for m in &ep.mappings {
        validate_field(&m.column)?;
        ensure!(
            identifier(&m.column.name),
            "Column names must be SQL identifiers"
        );
        ensure!(
            fields.contains(&m.source),
            "Unknown source field: {}",
            m.source
        );
        ensure!(
            columns.insert(if ep.destination.engine == Engine::Postgres {
                m.column.name.clone()
            } else {
                m.column.name.to_ascii_lowercase()
            }),
            "Duplicate destination column"
        );
        if let Err(err) = crate::transform::validate_script(&m.script) {
            bail!("Mapping script {:?}: {err}", m.source);
        }
    }
    ensure!(
        identifier(&ep.destination.table)
            && !ep.destination.table.to_ascii_lowercase().starts_with("_osom"),
        "Invalid or reserved table name"
    );
    ensure!(
        !ep.destination.database.trim().is_empty(),
        "Database name or SQLite path is required"
    );
    ensure!(
        !ep.archive_raw || !ep.raw_database.trim().is_empty(),
        "Raw archive database path is required"
    );
    if ep.destination.engine != Engine::Sqlite {
        ensure!(
            !ep.destination.host.trim().is_empty() && !ep.destination.username.is_empty(),
            "Database host and username are required"
        );
        ensure!(
            ep.destination.password_env.is_empty() || env_name(&ep.destination.password_env),
            "Invalid password environment reference"
        );
    }
    if let Some(p) = &ep.provider {
        ensure!(identifier(p), "Invalid provider reference");
    }
    Ok(())
}
fn validate_field(f: &Field) -> Result<()> {
    ensure!(
        !f.name.trim().is_empty() && f.name.len() <= 128,
        "Field name is required (max 128 characters)"
    );
    match f.data_type {
        DataType::Date | DataType::Datetime => {
            ensure!(
                !f.format.is_empty(),
                "Date fields need a strftime format, e.g. %Y-%m-%d"
            );
            ensure!(
                !chrono::format::StrftimeItems::new(&f.format)
                    .any(|v| matches!(v, chrono::format::Item::Error)),
                "Invalid date format"
            );
            let sample = NaiveDate::from_ymd_opt(2001, 11, 23).unwrap();
            let mut rendered = String::new();
            if f.data_type == DataType::Date {
                write!(&mut rendered, "{}", sample.format(&f.format)).map_err(|_| {
                    anyhow::anyhow!("Date format requires unsupported time or timezone fields")
                })?;
                ensure!(
                    NaiveDate::parse_from_str(&rendered, &f.format).ok() == Some(sample),
                    "Date format must preserve a complete date"
                );
            } else {
                let sample = sample.and_hms_opt(14, 35, 0).unwrap();
                write!(&mut rendered, "{}", sample.format(&f.format)).map_err(|_| {
                    anyhow::anyhow!("Datetime format must not contain timezone directives")
                })?;
                ensure!(
                    NaiveDateTime::parse_from_str(&rendered, &f.format).ok() == Some(sample),
                    "Datetime format must preserve date, hour and minute"
                );
            }
        }
        DataType::Decimal if !f.format.is_empty() => {
            let scale: u32 = f
                .format
                .parse()
                .context("Decimal format must be a scale from 0 to 18")?;
            ensure!(scale <= 18, "Decimal scale cannot exceed 18");
        }
        _ => ensure!(
            f.format.is_empty(),
            "Only date, datetime and decimal fields have format settings"
        ),
    }
    Ok(())
}

/// Canonical typed values are strings only for decimals/dates; conversions never silently truncate.
pub fn typed(value: &Value, field: &Field, coerce: bool) -> Result<Value> {
    if value.is_null() {
        ensure!(
            !field.required,
            "Required field {} is missing or null",
            field.name
        );
        return Ok(Value::Null);
    }
    let text = value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string());
    let bad = || anyhow::anyhow!("Field {} does not match {:?}", field.name, field.data_type);
    Ok(match field.data_type {
        DataType::String => {
            ensure!(
                value.is_string() || (coerce && !value.is_array() && !value.is_object()),
                "Field {} must be text",
                field.name
            );
            Value::String(text)
        }
        DataType::Integer => {
            if let Some(v) = value.as_i64() {
                Value::from(v)
            } else if coerce {
                Value::from(text.parse::<i64>().map_err(|_| bad())?)
            } else {
                return Err(bad());
            }
        }
        DataType::Boolean => {
            if let Some(v) = value.as_bool() {
                Value::from(v)
            } else if coerce {
                Value::from(text.parse::<bool>().map_err(|_| bad())?)
            } else {
                return Err(bad());
            }
        }
        DataType::Decimal => {
            ensure!(
                value.is_number() || value.is_string(),
                "Field {} must be decimal",
                field.name
            );
            // Exact parsing: a value that cannot be represented must fail here
            // instead of being rounded into something smaller or zero.
            let mut d = Decimal::from_str_exact(&text).map_err(|_| bad())?;
            if !field.format.is_empty() {
                let scale: u32 = field.format.parse()?;
                ensure!(
                    d.round_dp(scale) == d,
                    "Field {} exceeds decimal scale {}",
                    field.name,
                    scale
                );
                d.rescale(scale);
                ensure!(
                    d.scale() == scale,
                    "Field {} cannot represent the requested decimal scale exactly",
                    field.name
                );
            }
            Value::String(d.to_string())
        }
        DataType::Date => {
            let date = NaiveDate::parse_from_str(&text, &field.format).map_err(|_| bad())?;
            let formatted = date.format(&field.format).to_string();
            ensure!(
                formatted == text,
                "Field {} must match the date format exactly",
                field.name
            );
            Value::String(formatted)
        }
        DataType::Datetime => {
            let dt = NaiveDateTime::parse_from_str(&text, &field.format).map_err(|_| bad())?;
            let formatted = dt.format(&field.format).to_string();
            ensure!(
                formatted == text,
                "Field {} must match the datetime format exactly",
                field.name
            );
            Value::String(formatted)
        }
        DataType::Json => value.clone(),
    })
}

pub fn records(value: Value) -> Result<Vec<Value>> {
    let rows = if value.is_object() {
        vec![value]
    } else if let Value::Array(v) = value {
        v
    } else {
        return Err(InputIssue::new(Refusal::InvalidShape));
    };
    if rows.is_empty() || rows.len() > 10_000 {
        return Err(InputIssue::new(Refusal::RecordCount));
    }
    if !rows.iter().all(Value::is_object) {
        return Err(InputIssue::new(Refusal::InvalidShape));
    }
    Ok(rows)
}

// Only configured labels and a fixed reason may reach the admin activity log
// and the caller's failure report.
#[derive(Clone, Debug)]
pub(crate) struct MappingIssue {
    pub(crate) message: String,
    pub(crate) refusal: Refusal,
    pub(crate) label: Option<(Side, String)>,
    pub(crate) reason: Option<Reason>,
    pub(crate) row: Option<usize>,
    pub(crate) names: Vec<String>,
    // A failing transform is final: the value it should have produced does not
    // exist, so re-extraction by a language model cannot stand in for it.
    pub(crate) blocking: bool,
}

impl MappingIssue {
    pub(crate) fn blocking(&self) -> bool {
        self.blocking
    }
}

impl std::error::Error for MappingIssue {}

impl std::fmt::Display for MappingIssue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

fn script_issue(source: &str, column: &str, reason: &str) -> anyhow::Error {
    MappingIssue {
        message: format!("Mapping script {source:?} for {column:?}: {reason}"),
        blocking: true,
        refusal: Refusal::ScriptFailed,
        label: Some((Side::Inbound, source.to_owned())),
        reason: None,
        row: None,
        names: Vec::new(),
    }
    .into()
}

/// Column schema for the model prompt. Script source stays on the endpoint.
pub(crate) fn prompt_mappings(ep: &Endpoint) -> Vec<Value> {
    ep.mappings
        .iter()
        .map(|mapping| {
            serde_json::json!({
                "source": mapping.source,
                "name": mapping.column.name,
                "data_type": mapping.column.data_type,
                "format": mapping.column.format,
                "required": mapping.column.required,
            })
        })
        .collect()
}

fn map_value(
    value: &Value,
    field: &Field,
    coerce: bool,
    side: Side,
    row: usize,
) -> Result<Value> {
    // A null value only fails a required field, so every other failure is the value itself.
    let (reason, explanation) = if value.is_null() {
        (
            Reason::MissingRequired,
            "required value is missing or null",
        )
    } else {
        (
            Reason::InvalidValue,
            "expected the configured type and format",
        )
    };
    typed(value, field, coerce).map_err(|_| {
        MappingIssue {
            message: format!(
                "{} {:?}: {explanation}",
                match side {
                    Side::Inbound => "Inbound field",
                    Side::Column => "Destination column",
                },
                field.name
            ),
            blocking: false,
            refusal: match side {
                Side::Inbound => Refusal::FieldInvalid,
                Side::Column => Refusal::ColumnInvalid,
            },
            label: Some((side, field.name.clone())),
            reason: Some(reason),
            row: Some(row),
            names: Vec::new(),
        }
        .into()
    })
}

pub fn direct(ep: &Endpoint, raw: &[u8], content_type: &str) -> Result<Vec<Value>> {
    let mime = content_type.split(';').next().unwrap_or("").trim();
    let generic = ["", "application/octet-stream"].contains(&mime);
    let rows = match ep.input_format.as_str() {
        "json" => {
            if !(generic || mime == "application/json" || mime.ends_with("+json")) {
                return Err(InputIssue::new(Refusal::ContentTypeMismatch));
            }
            records(serde_json::from_slice(raw).map_err(|_| InputIssue::new(Refusal::InvalidJson))?)?
        }
        "csv" => {
            if !(generic || mime == "text/csv") {
                return Err(InputIssue::new(Refusal::ContentTypeMismatch));
            }
            let mut reader = csv::Reader::from_reader(raw);
            let headers = reader
                .headers()
                .map_err(|_| InputIssue::new(Refusal::InvalidCsv))?
                .clone();
            let unique: HashSet<_> = headers.iter().collect();
            if unique.len() != headers.len() {
                return Err(InputIssue::new(Refusal::DuplicateCsvHeader));
            }
            let mut rows = Vec::new();
            for record in reader.records() {
                let record = record.map_err(|_| InputIssue::new(Refusal::InvalidCsv))?;
                rows.push(Value::Object(
                    headers
                        .iter()
                        .zip(record.iter())
                        .map(|(k, v)| (k.to_owned(), Value::String(v.to_owned())))
                        .collect(),
                ));
                if rows.len() > 10_000 {
                    return Err(InputIssue::new(Refusal::RecordCount));
                }
            }
            if rows.is_empty() {
                return Err(InputIssue::new(Refusal::RecordCount));
            }
            rows
        }
        _ => return Err(InputIssue::new(Refusal::InvalidShape)),
    };
    let mut scripts = crate::transform::Pool::default();
    rows.into_iter()
        .enumerate()
        .map(|(position, row)| {
            convert_row(ep, &mut scripts, row, position + 1)
        })
        .collect()
}

fn convert_row(
    ep: &Endpoint,
    scripts: &mut crate::transform::Pool,
    row: Value,
    row_number: usize,
) -> Result<Value> {
    let obj = row.as_object().context("Expected record")?;
    if !ep.allow_extra_fields {
        let unknown: Vec<&str> = obj
            .keys()
            .filter(|key| !ep.fields.iter().any(|f| &f.name == *key))
            .map(String::as_str)
            .collect();
        if !unknown.is_empty() {
            return Err(MappingIssue {
                message: "Unexpected inbound fields".into(),
                blocking: false,
                refusal: Refusal::UnexpectedFields,
                label: None,
                reason: None,
                row: Some(row_number),
                names: truncate_names(unknown),
            }
            .into());
        }
        }
        let mut normalized = Map::new();
        for f in &ep.fields {
            normalized.insert(
                f.name.clone(),
                map_value(
                    obj.get(&f.name)
                        .filter(|value| {
                            ep.input_format != "csv"
                                || f.required
                                || value.as_str() != Some("")
                        })
                        .unwrap_or(&Value::Null),
                    f,
                    ep.input_format == "csv",
                    Side::Inbound,
                        row_number,
                )?,
            );
        }
        let mut mapped = Map::new();
        for m in &ep.mappings {
            let source = ep
                .fields
                .iter()
                .find(|f| f.name == m.source)
                .context("Missing source field")?;
            let mut v = normalized[&m.source].clone();
            if crate::transform::active(&m.script) {
                v = scripts.apply(&m.script, &v).map_err(|err| {
                    script_issue(&m.source, &m.column.name, &err.to_string())
                })?;
            } else if !v.is_null() && source.data_type == m.column.data_type {
                if source.data_type == DataType::Date {
                    v = Value::String(
                        NaiveDate::parse_from_str(v.as_str().unwrap(), &source.format)?
                            .format(&m.column.format)
                            .to_string(),
                    );
                } else if source.data_type == DataType::Datetime {
                    v = Value::String(
                        NaiveDateTime::parse_from_str(v.as_str().unwrap(), &source.format)?
                            .format(&m.column.format)
                            .to_string(),
                    );
                }
            }
            mapped.insert(
                m.column.name.clone(),
                map_value(&v, &m.column, true, Side::Column, row_number)?,
            );
    }
    Ok(Value::Object(mapped))
}

pub fn validate_output(ep: &Endpoint, value: Value) -> Result<Vec<Value>> {
    records(value)?
        .into_iter()
        .map(|row| {
            let obj = row.as_object().context("Expected output object")?;
            ensure!(
                obj.keys()
                    .all(|k| ep.mappings.iter().any(|m| &m.column.name == k)),
                "Unexpected output column"
            );
            let mut out = Map::new();
            for m in &ep.mappings {
                out.insert(
                    m.column.name.clone(),
                    typed(
                        obj.get(&m.column.name).unwrap_or(&Value::Null),
                        &m.column,
                        false,
                    )?,
                );
            }
            Ok(Value::Object(out))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(script: Option<&str>) -> Endpoint {
        let mut mapping = serde_json::json!({
            "source": "amount",
            "name": "total",
            "data_type": "integer",
            "required": true
        });
        if let Some(script) = script {
            mapping["script"] = script.into();
        }
        serde_json::from_value(serde_json::json!({
            "name": "orders",
            "fields": [{"name": "amount", "data_type": "integer", "required": true}],
            "mappings": [mapping],
            "destination": {"engine": "sqlite", "database": "data/results.db", "table": "orders"}
        }))
        .unwrap()
    }

    fn map_amount(script: Option<&str>, raw: &str) -> Result<Vec<Value>> {
        direct(&endpoint(script), raw.as_bytes(), "application/json")
    }

    #[test]
    fn empty_script_leaves_the_value_and_still_reformats_dates() {
        let rows = map_amount(None, r#"{"amount":7}"#).unwrap();
        assert_eq!(rows[0]["total"], 7);
        let mut spaced = endpoint(Some(" \n\t"));
        assert!(validate_endpoint(&spaced).is_ok());
        let rows = direct(&spaced, br#"{"amount":7}"#, "application/json").unwrap();
        assert_eq!(rows[0]["total"], 7);
        spaced.fields[0].data_type = DataType::Date;
        spaced.fields[0].format = "%d.%m.%Y".into();
        spaced.mappings[0].column.data_type = DataType::Date;
        spaced.mappings[0].column.format = "%Y-%m-%d".into();
        spaced.mappings[0].script.clear();
        let rows = direct(&spaced, br#"{"amount":"23.11.2001"}"#, "application/json").unwrap();
        assert_eq!(rows[0]["total"], "2001-11-23");
    }

    #[test]
    fn saved_mapping_without_script_still_loads() {
        let ep = endpoint(None);
        assert!(ep.mappings[0].script.is_empty());
        let text = serde_json::to_string(&ep.mappings).unwrap();
        assert!(!text.contains("script"));
    }

    #[test]
    fn prompt_omits_script_source() {
        let ep = endpoint(Some("def transform(value):\n    return value\n"));
        let text = serde_json::to_string(&prompt_mappings(&ep)).unwrap();
        assert!(!text.contains("transform"));
        assert!(text.contains("amount"));
        assert!(text.contains("total"));
    }

    #[cfg(any(feature = "hosted", not(windows)))]
    #[test]
    fn hosted_rejects_scripts_on_save_and_snapshot_execution() {
        let script = "def transform(value):\n    return value + 1";
        let validation = validate_endpoint(&endpoint(Some(script))).unwrap_err();
        assert!(validation.to_string().contains("amount"));
        assert!(validation.to_string().contains("disabled"));
        let error = map_amount(Some(script), r#"{"amount":7}"#).unwrap_err();
        assert!(error.downcast_ref::<MappingIssue>().is_some());
        assert!(error.to_string().contains("disabled"));
    }

    #[cfg(all(windows, not(feature = "hosted")))]
    #[test]
    fn validate_rejects_a_script_without_transform_and_an_oversized_script() {
        let mut ep = endpoint(Some("print(1)\n"));
        assert!(validate_endpoint(&ep).unwrap_err().to_string().contains("transform"));
        ep.mappings[0].script = "x".repeat(16_385);
        assert!(validate_endpoint(&ep).unwrap_err().to_string().contains("16384"));
    }

    #[cfg(all(windows, not(feature = "hosted")))]
    #[test]
    fn script_changes_each_cell_and_hides_service_env() {
        let script = "import os\ndef transform(value):\n    leaked = [name for name in os.environ if name.startswith('OSOM_') or any(part in name.upper() for part in ('TOKEN', 'SECRET', 'PASSWORD', 'CREDENTIAL'))]\n    return value + 1 if leaked == [] else leaked\n";
        let rows = map_amount(Some(script), r#"[{"amount":1},{"amount":2}]"#).unwrap();
        assert_eq!(rows[0]["total"], 2);
        assert_eq!(rows[1]["total"], 3);
    }

    #[cfg(all(windows, not(feature = "hosted")))]
    #[test]
    fn script_exception_names_the_mapped_field() {
        let err = map_amount(
            Some("def transform(value):\n    raise RuntimeError('bad cell')\n"),
            r#"{"amount":8675309}"#,
        )
        .unwrap_err();
        let issue = err.downcast_ref::<MappingIssue>().expect("field error");
        let text = issue.to_string();
        assert!(text.starts_with("Mapping script \"amount\" for \"total\":"));
        assert!(text.contains("RuntimeError"));
        // The exception message is not kept: it can quote the submitted cell.
        assert!(!text.contains("bad cell"));
        assert!(!text.contains("8675309"));
        assert!(issue.blocking());
    }

    #[cfg(all(windows, not(feature = "hosted")))]
    #[test]
    fn script_exception_cannot_carry_a_submitted_value() {
        let err = map_amount(
            Some("def transform(value):\n    raise ValueError(str(value))\n"),
            r#"{"amount":8675309}"#,
        )
        .unwrap_err();
        let text = err
            .downcast_ref::<MappingIssue>()
            .expect("field error")
            .to_string();
        assert!(text.contains("ValueError"));
        assert!(!text.contains("8675309"));
    }

    #[test]
    fn a_rejected_value_does_not_block_the_llm_fallback() {
        let mut ep = endpoint(None);
        ep.mappings[0].column.data_type = DataType::Date;
        ep.mappings[0].column.format = "%Y-%m-%d".into();
        let err = direct(&ep, br#"{"amount":7}"#, "application/json").unwrap_err();
        let issue = err.downcast_ref::<MappingIssue>().expect("field error");
        assert!(!issue.blocking());
    }

    #[test]
    fn decimal_precision_beyond_representation_is_rejected() {
        let ep: Endpoint = serde_json::from_value(serde_json::json!({
            "name": "orders",
            "fields": [{"name": "amount", "data_type": "decimal", "format": "2", "required": true}],
            "mappings": [{"source": "amount", "name": "total", "data_type": "decimal", "format": "2", "required": true}],
            "destination": {"engine": "sqlite", "database": "data/results.db", "table": "orders"}
        }))
        .unwrap();
        let rows = direct(&ep, br#"{"amount":"12.34"}"#, "application/json").unwrap();
        assert_eq!(rows[0]["total"], "12.34");
        // 30 decimal places cannot be represented exactly. Rounding it to zero
        // would pass the scale check and write a wrong amount.
        let tiny = br#"{"amount":"0.000000000000000000000000000001"}"#;
        let err = direct(&ep, tiny, "application/json").unwrap_err();
        let text = err
            .downcast_ref::<MappingIssue>()
            .expect("field error")
            .to_string();
        assert!(text.contains("Inbound field \"amount\""), "{text}");
    }

    #[cfg(all(windows, not(feature = "hosted")))]
    #[test]
    fn script_result_over_65536_bytes_is_a_field_error() {
        let err = map_amount(
            Some("def transform(value):\n    return 'x' * 70000\n"),
            r#"{"amount":1}"#,
        )
        .unwrap_err();
        let text = err.to_string();
        assert!(text.contains("Mapping script \"amount\" for \"total\":"));
        assert!(text.contains("65536"));
        assert!(!text.contains(&"x".repeat(80)));
    }

    #[cfg(all(windows, not(feature = "hosted")))]
    #[test]
    fn script_timeout_names_the_mapped_field() {
        let err = map_amount(
            Some("def transform(value):\n    while True:\n        pass\n"),
            r#"{"amount":1}"#,
        )
        .unwrap_err();
        let text = err.to_string();
        assert!(text.contains("Mapping script \"amount\" for \"total\":"));
        assert!(text.contains("timed out after 2 seconds"));
    }
}
