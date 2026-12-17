//! Stored diagnostics for admin history and a narrower report for job polling.

use crate::model::{Endpoint, MappingIssue};
use anyhow::Error;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    ContentTypeMismatch,
    InvalidJson,
    InvalidCsv,
    DuplicateCsvHeader,
    InvalidShape,
    RecordCount,
    UnexpectedFields,
    FieldInvalid,
    ColumnInvalid,
    ScriptFailed,
    LlmUnavailable,
    LlmInvalidOutput,
    DestinationUnavailable,
    ArchiveFailed,
    InternalError,
}

impl Refusal {
    fn message(self) -> &'static str {
        match self {
            Self::ContentTypeMismatch => {
                "The Content-Type header does not match the endpoint input format."
            }
            Self::InvalidJson => "The request body is not valid JSON.",
            Self::InvalidCsv => "The request body is not valid CSV.",
            Self::DuplicateCsvHeader => "The CSV header row repeats a column name.",
            Self::InvalidShape => {
                "Send one object or an array of objects; every record must be an object."
            }
            Self::RecordCount => "Send between 1 and 10,000 records.",
            Self::UnexpectedFields => {
                "The request has fields the endpoint does not define. Remove them or allow extra fields."
            }
            Self::FieldInvalid => "An inbound value does not satisfy the configured field.",
            Self::ColumnInvalid => {
                "A mapped value does not satisfy the configured destination column."
            }
            Self::ScriptFailed => {
                "The configured transform script failed, so the row was not written."
            }
            Self::LlmUnavailable => "The configured language model could not be reached.",
            Self::LlmInvalidOutput => {
                "The language model did not return data that matches the destination columns."
            }
            Self::DestinationUnavailable => {
                "The destination database could not be written. Mapped rows are kept for a retry."
            }
            Self::ArchiveFailed => {
                "The original request could not be archived. The input is kept for a retry."
            }
            Self::InternalError => "The request could not be processed. Contact the operator.",
        }
    }

    fn retryable(self) -> bool {
        matches!(
            self,
            Self::LlmUnavailable | Self::DestinationUnavailable | Self::ArchiveFailed
        )
    }

    fn side(self) -> Option<Side> {
        match self {
            Self::FieldInvalid | Self::ScriptFailed => Some(Side::Inbound),
            Self::ColumnInvalid => Some(Side::Column),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    MissingRequired,
    InvalidValue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Inbound,
    Column,
}

/// Read only typed facts from storage, including for jobs saved before redaction.
/// Never pass stored labels, unexpected keys or free text through to callers.
#[derive(Deserialize)]
pub(crate) struct CallerFailure {
    code: Refusal,
    reason: Option<Reason>,
    row: Option<usize>,
}

impl CallerFailure {
    pub(crate) fn into_report(self) -> Report {
        Report {
            code: self.code,
            message: self.code.message(),
            retryable: self.code.retryable(),
            side: self.code.side(),
            reason: self.reason,
            row: self.row,
            field: None,
            names: Vec::new(),
        }
    }
}

/// Stored diagnostics, including labels for the admin-only history.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    pub code: Refusal,
    pub message: &'static str,
    pub retryable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    /// Record position inside the request, counted from 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<usize>,
    /// Caller key names, only for `unexpected_fields`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
}

/// Refusal of the whole request: the root error before any stage adds context.
#[derive(Debug)]
pub(crate) struct InputIssue {
    pub refusal: Refusal,
    pub names: Vec<String>,
}

impl std::fmt::Display for InputIssue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.refusal.message())
    }
}
impl std::error::Error for InputIssue {}

impl InputIssue {
    pub(crate) fn new(refusal: Refusal) -> Error {
        Error::new(Self {
            refusal,
            names: Vec::new(),
        })
    }

    pub(crate) fn unexpected(names: Vec<String>) -> Error {
        Error::new(Self {
            refusal: Refusal::UnexpectedFields,
            names,
        })
    }
}

/// Caller keys listed for an unexpected-field refusal.
pub(crate) const NAME_LIMIT: usize = 5;
const NAME_LENGTH: usize = 64;

pub(crate) fn truncate_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut shown: Vec<String> = names
        .into_iter()
        .map(|name| name.chars().take(NAME_LENGTH).collect())
        .collect();
    shown.sort();
    shown.dedup();
    shown.truncate(NAME_LIMIT);
    shown
}

impl Report {
    /// Reads the error a stage returned. A label is kept only when the
    /// endpoint defines it; anything the stage did not classify stays internal.
    pub fn from_error(error: &Error, endpoint: Option<&Endpoint>) -> Self {
        let issue = error
            .downcast_ref::<MappingIssue>()
            .map(|issue| (issue.refusal, issue.label.as_ref(), issue.reason, issue.row, &issue.names))
            .or_else(|| {
                error
                    .downcast_ref::<InputIssue>()
                    .map(|issue| (issue.refusal, None, None, None, &issue.names))
            });
        let Some((code, label, reason, row, names)) = issue else {
            return Self::internal();
        };
        let side = code.side();
        let field = label
            .filter(|(label_side, _)| Some(*label_side) == side)
            .map(|(_, label)| label)
            .filter(|label| match (side, endpoint) {
                (Some(Side::Inbound), Some(endpoint)) => {
                    endpoint.fields.iter().any(|field| &field.name == *label)
                }
                (Some(Side::Column), Some(endpoint)) => {
                    endpoint.mappings.iter().any(|mapping| &mapping.column.name == *label)
                }
                _ => false,
            })
            .cloned();
        Self {
            code,
            message: code.message(),
            retryable: code.retryable(),
            side,
            field,
            reason,
            row,
            names: names.clone(),
        }
    }

    fn internal() -> Self {
        Self {
            code: Refusal::InternalError,
            message: Refusal::InternalError.message(),
            retryable: false,
            side: None,
            field: None,
            reason: None,
            row: None,
            names: Vec::new(),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("A report always serialises")
    }
}

/// The outermost context of a failed job. It carries the stored report, the
/// operator summary and the label diagnostic for the activity log.
#[derive(Debug)]
pub(crate) struct Failed {
    pub report: Report,
    pub summary: String,
    pub detail: Option<String>,
}

impl Failed {
    pub(crate) fn wrap(error: Error, endpoint: &Endpoint, summary: impl Into<String>) -> Error {
        let detail = error
            .downcast_ref::<MappingIssue>()
            .map(ToString::to_string);
        let report = Report::from_error(&error, Some(endpoint));
        error.context(Self {
            report,
            summary: summary.into(),
            detail,
        })
    }
}

impl std::fmt::Display for Failed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;
    use serde_json::json;

    fn endpoint() -> Endpoint {
        serde_json::from_value(json!({
            "name": "orders",
            "fields": [{"name": "amount", "data_type": "integer"}],
            "mappings": [{"source": "amount", "name": "total", "data_type": "integer"}],
            "destination": {"engine": "sqlite", "database": "results.db", "table": "orders"}
        }))
        .unwrap()
    }

    fn field_issue(label: &str, row: Option<usize>) -> Error {
        Error::new(field_error(label, row))
    }

    fn field_error(label: &str, row: Option<usize>) -> MappingIssue {
        MappingIssue {
            message: "Inbound field \"amount\"".into(),
            blocking: false,
            refusal: Refusal::FieldInvalid,
            label: Some((Side::Inbound, label.into())),
            reason: Some(Reason::MissingRequired),
            row,
            names: Vec::new(),
        }
    }

    #[test]
    fn a_report_names_only_configured_labels_and_its_position() {
        let error = field_issue("amount", Some(3)).context("Input does not match the schema");
        let report = Report::from_error(&error, Some(&endpoint()));
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            json!({
                "code": "field_invalid",
                "message": "An inbound value does not satisfy the configured field.",
                "retryable": false,
                "side": "inbound",
                "field": "amount",
                "reason": "missing_required",
                "row": 3
            })
        );
        let error = InputIssue::unexpected(vec!["bonus".into()]).context("Input does not match");
        let report = Report::from_error(&error, Some(&endpoint()));
        assert_eq!(report.code, Refusal::UnexpectedFields);
        assert_eq!(report.names, ["bonus"]);
        assert_eq!(report.row, None);
    }

    #[test]
    fn an_unconfigured_label_and_an_unknown_error_are_dropped() {
        for (error, code, expected_field) in [
            (field_issue("SECRET_LABEL", None), Refusal::FieldInvalid, None),
            (anyhow::anyhow!("secret value leaked"), Refusal::InternalError, None),
        ] {
            let report = Report::from_error(&error, Some(&endpoint()));
            assert_eq!(report.code, code);
            assert_eq!(report.field, expected_field);
            assert_eq!(report.row, None);
            assert!(!serde_json::to_string(&report).unwrap().contains("secret"));
        }
        let report = Report::from_error(&field_issue("amount", None), None);
        assert_eq!(report.code, Refusal::FieldInvalid);
        assert_eq!(report.field, None);
    }

    #[test]
    fn only_infrastructure_refusals_are_retryable_and_names_are_bounded() {
        for refusal in [
            Refusal::LlmUnavailable,
            Refusal::DestinationUnavailable,
            Refusal::ArchiveFailed,
        ] {
            assert!(refusal.retryable());
        }
        assert!(!Refusal::ScriptFailed.retryable());
        let names: Vec<String> = ["b", "a", "a", "c", "d", "e", "f"]
            .iter()
            .map(|name| name.to_string())
            .collect();
        assert_eq!(
            truncate_names(names.iter().map(String::as_str)),
            ["a", "b", "c", "d", "e"]
        );
        let long: String = "ź".repeat(NAME_LENGTH + 10);
        assert_eq!(truncate_names([long.as_str()])[0].chars().count(), NAME_LENGTH);
    }
}
