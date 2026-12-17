# Endpoint mapping service

Run `osom-service` as a separate binary. Its admin console, database and routes
are independent of the existing `osom-api` CLI and embedded HTTP server.
Choose different ports if running both.

## Start

1. Copy `.env.example` to `.env` in the repository root.
2. Set `OSOM_ADMIN_TOKEN` to a random token of at least 24 characters. For example,
   generate one in PowerShell with `[guid]::NewGuid().ToString('N')`.
3. Set `OSOM_PORT` (default 8080), then run `cargo run -p osom-service`.
4. Open `http://127.0.0.1:8080/admin` and enter the admin token.

For deployment, build `cargo build --release -p osom-service` and run
`target/release/osom-service.exe` on Windows (without `.exe` on Linux) from a
directory containing `.env`. The executable embeds the web assets: no Node,
WASM build tools, or separate UI server are required. The UI is rendered by
Rust/Dioxus with a small JavaScript form/API bridge.

Run one process per state database. An exclusive file lock prevents a second
binary from opening the same state DB. Use a process manager such as systemd
or a Windows service wrapper for automatic startup/restart; this change does
not register a machine-wide Windows service.

`OSOM_HOST` defaults to loopback. To receive traffic from other machines, configure
the bind address and put the service behind an HTTPS reverse proxy. API tokens
must not travel over unencrypted public networks. Secrets are read from process
environment / `.env` at startup; restart after rotating them. `.env` is ignored by Git.

## Configure an endpoint

Search for a route to edit it, or use **Add endpoint** for a new one.
The editor checks names, repeated sources, column collisions and format settings.
Select a message in the error summary to focus the affected control. The server
performs final validation, including a date round trip. An empty column means
**Validation only**. Entering a new column copies the source type, format and
requirement once. Adjust the output independently before saving.

Configure the following settings.

- **Name**: creates `POST /<name>` immediately. Letters, digits and underscores;
  first character must be a letter or underscore. Built-in names are reserved.
- **Inbound format**: JSON object/array or CSV with a header row.
- **Inbound fields**: names, types, required status and date/decimal formats.
- **Mappings**: source field → destination column, type, format and required status.
  A source can feed multiple columns. Leave its column blank to validate a field
  without writing it. Unknown source fields and duplicate column names are rejected.
  Each mapped field can store one Python script. The endpoint stores the script text.
  An empty script copies the cell through, including a date or datetime reformat.
- **Database**: SQLite file, or PostgreSQL/MySQL host, port, database, username and
  password *environment variable name*. The database itself must exist for remote
  engines. SQLite parent directories must exist. Use **Create table if missing**
  to create a destination table, or leave it off for an existing table.
- **LLM fallback**: optional saved connection. Matching input never calls an LLM.
- **Raw archive**: optional SQLite file specific to this endpoint. The service
  creates its parent directory and saves the untouched request bytes as BLOB
  documents with job ID, endpoint and Content-Type in `raw_inputs`.
- **Caller token environment variable**: a separate token of at least 24 characters.
  Empty means admin-only access. The admin token can call all endpoints.

Edits apply to new requests. Accepted jobs snapshot the endpoint and provider
configuration, including mapping and destination. Deleting an endpoint stops new
requests; previously accepted jobs still finish. History versions are retained in
`endpoint_versions`. A provider referenced by an endpoint cannot be deleted.

Types are `string`, `integer` (signed 64-bit), `decimal`, `boolean`, `date`,
`datetime` (without timezone), and `json`. Missing/null optional fields become SQL
NULL; required fields cannot be null. Extra fields are rejected unless explicitly
allowed. JSON input uses native numbers/booleans; CSV strings are converted strictly.
Decimal strings are recommended to preserve exact precision. Decimal format is
the allowed scale, 0–18; excess fractional digits fail rather than silently round.
Dates use strftime patterns, e.g. inbound `%d.%m.%Y` → destination `%Y-%m-%d`.
Native SQL DATE/TIMESTAMP columns store date values, not a display pattern; format
preferences control parsing and mapping. SQLite decimals are stored as exact text.
JSON fields store an entire JSON value in one column; nested field-path mapping is
not implemented.

### Cell script

A mapped field may define this function. `value` is the current input cell. `return`
replaces the output column. The editor and an uploaded `.py` file are two ways to
enter that same text. The panel shows this contract before the first line is written:

```python
def transform(value):
    return value
```

An integer stays a number, true and false stay booleans, and a decimal, date, datetime
or plain string stays text. An optional empty cell is `null`. A json cell is passed
through unchanged. The script receives only that cell. It does not receive credentials
or the service environment. Do not print the result; the return value is the cell.

An exception fails that field. History records `Mapping script "<source>" for "<column>": …`
and the console focuses the script. Limits: 16384 bytes of script, 15 seconds to start
the interpreter, 2 seconds per cell after it is ready, and 65536 bytes of result.
The service runs the script locally through `uv` (`python -I`, no project, no config,
no env file, offline). This is the operator's own code on their own service.

## Add an LLM connection

**LLM connections → Add connection** supports:

| Kind | Base URL example | Credential reference |
| --- | --- | --- |
| OpenAI | `https://api.openai.com/v1` | `OPENAI_API_KEY` |
| Anthropic | `https://api.anthropic.com/v1` | `ANTHROPIC_API_KEY` |
| Google Gemini | `https://generativelanguage.googleapis.com/v1beta` | `GEMINI_API_KEY` |
| Ollama | `http://127.0.0.1:11434` | Usually empty |
| OpenAI-compatible | `http://127.0.0.1:1234/v1` | As required by the server |

Specify a model available on that connection. Credential values are never stored
in endpoint/provider documents. The admin UI stores its token only in page memory;
reload or **Lock console** requires signing in again.

## Request flow and guarantees

1. Authenticate the caller; enforce the body limit (2 MiB by default).
2. Snapshot configuration and durably queue the original payload in the state DB.
   Return `202 {"job_id":"…","status_url":"/api/jobs/…"}`.
3. The worker optionally archives the raw bytes, validates the input, and maps it.
4. If direct validation/mapping fails, invoke the configured LLM with both the
   expected input fields and desired destination columns. Without a fallback the
   job fails. Fallback accepts UTF-8 text up to 256 KiB; binary/PDF extraction and
   oversized document chunking are not implemented in this service.
5. Validate every LLM-produced record before writing. Malformed JSON or invalid
   output gets one corrective prompt, then fails. Provider transport failures
   fail the job and can be retried from the admin interface.
6. Checkpoint mapped rows before database delivery. Insert the whole batch and
   a unique job receipt in one destination transaction. Retry delivery up to three
   times with backoff. Manual retries reuse the checkpoint and original settings.
7. Mark success only after commit. Remove working payload and mapped rows; retain
   job metadata and audit events. Raw archives remain at their configured location.

`Idempotency-Key` is optional, scoped to endpoint + caller, and deduplicates while
the job is retained. Reusing the key for different bytes/Content-Type returns 409.
Destination receipt table `_osom_receipts` prevents duplicate batches if the process
stops after commit and before recording success. The destination account needs
CREATE TABLE for that receipt table (or a DBA must precreate it), plus INSERT/SELECT
as needed. MySQL tables must use a transactional engine (InnoDB). Existing tables
must have compatible column types and constraints; the service does not alter them.

One worker bounds LLM/database concurrency to one. Jobs survive restarts. A crash
before checkpointing an LLM result can repeat that LLM call. Receipts apply to the
same job ID, not separate submissions without an idempotency key. Keep receipts as
long as jobs might be retried. There is no multi-instance worker coordination.

## Send data and inspect attempts

Example for an endpoint named `invoices`:

```powershell
$headers = @{ Authorization = "Bearer <caller-token>"; 'Idempotency-Key' = 'invoice-001' }
$job = Invoke-RestMethod -Method Post -Uri http://127.0.0.1:8080/invoices `
  -Headers $headers -ContentType application/json `
  -Body '{"invoice_number":"INV-001","issue_date":"05.10.2026","total":"125.50"}'
Invoke-RestMethod -Uri ("http://127.0.0.1:8080" + $job.status_url) -Headers $headers
```

**Attempt history** shows the latest 200 jobs and events, success/failure, direct
versus LLM routing, row counts and safe error messages. Failed retained jobs have
a **Retry original** button. Retries reuse the accepted configuration. Submit a
fresh request for new settings. **History** in the endpoint editor filters jobs
by name. The state filter applies to requests only. **Review mapping** opens
the current version. When the related failure event is still in the latest 200,
the console can show a configured field or column and its expected type for a
direct conversion failure. No submitted values are included in this diagnostic.
Results themselves are delivered only to the destination database.
`GET /api/jobs/<id>` permits the accepting caller or admin. Configuration, full
history and retries require the admin token.

### Failure reports for callers

A failed job returns a `failure` object next to the existing `error` string, which
is unchanged. Existing clients can ignore it. A report is built from a fixed set
of values and never contains submitted values, provider replies, connection
details or environment variable names. `GET /api/jobs/{id}` omits configured
field and column names and does not echo unexpected keys, even for older jobs
or when polled with an admin token. Use the job ID and record number to ask
an operator for help. Only admin history and events include mapping labels.

| Field | Meaning |
| --- | --- |
| `code` | One of the codes below |
| `message` | A fixed sentence for the code |
| `retryable` | `true` when waiting or sending the same request again can succeed |
| `side` | `inbound` for input or `column` for destination validation, without a name |
| `reason` | `missing_required` or `invalid_value` |
| `row` | Position of the record in the request, counted from 1 |

| Code | When | Retryable |
| --- | --- | --- |
| `content_type_mismatch` | The Content-Type does not suit the endpoint input format | no |
| `invalid_json`, `invalid_csv` | The body cannot be parsed | no |
| `duplicate_csv_header` | The CSV header repeats a column name | no |
| `invalid_shape` | The body is not an object or array of objects | no |
| `record_count` | Fewer than 1 or more than 10,000 records | no |
| `unexpected_fields` | Keys the endpoint does not define, when extra fields are not allowed | no |
| `field_invalid` | An inbound value fails its configured field | no |
| `column_invalid` | A mapped value fails its destination column | no |
| `script_failed` | A transform script raised (desktop builds only) | no |
| `llm_unavailable` | The language model could not be reached | yes |
| `llm_invalid_output` | The language model did not return valid rows | no |
| `destination_unavailable` | The destination database refused the write | yes |
| `archive_failed` | The raw archive could not be written | yes |
| `internal_error` | Anything else; the operator has to look | no |

Jobs run after the `202` response, so poll `status_url` until `state` is
`succeeded` or `failed`. The first bad record is reported; the whole request is
all-or-nothing. With an `Idempotency-Key`, the same key and body return the same
job, including its failure. Send a corrected body under a new key. Only the
endpoint caller token or the admin token can read a report.

### Console settings

The language button shows the language you can switch to (PL or EN). The theme
selector offers Auto (follow the system), Light and Dark. Explicit choices override
the system theme. Both settings are saved only in this browser. The console asks
`GET /api/capabilities` (admin token) whether this build runs Python. On a build
that does not, the script editor says so and a saved script must be cleared before
the endpoint can be saved.

The state DB retains failed inputs/checkpoints for retry. An hourly purge removes
terminal jobs and events older than `OSOM_RETENTION_DAYS` (default 30). Queued/running
jobs are not purged. Raw archives, configuration versions and destination receipts
are intentionally outside this purge; manage their retention separately. Protect
state/archive files with OS permissions and disk encryption appropriate to the data.

Health checks: `GET /healthz` (process), `GET /readyz` (state DB). Structured logs go
to stdout. Shutdown with Ctrl+C finishes the active job. Output records, raw payloads
and credential values are excluded from API job status and operational logs.

## Verification

```text
node --test osom-service/tests/admin.test.cjs
cargo test --workspace
cargo clippy -p osom-service --all-targets -- -D warnings
cargo fmt -p osom-service --check
```

HTTP tests use temporary SQLite files and local scripted LLM servers; no real LLM
account is charged. They cover auth, CRUD, mapping, fallback correction, invalid
output, raw archives, idempotency, concurrency, version snapshots, restart recovery,
checkpoint retries, receipts and retention. The ignored remote database test can be
run against disposable PostgreSQL/MySQL instances:

```powershell
# PostgreSQL: localhost:15432, database osom_test, user postgres
# MySQL: localhost:13306, database osom_test, user root
$env:OSOM_TEST_DB_PASSWORD = '<test-database-password>'
cargo test -p osom-service remote_database_destinations_store_native_types -- --ignored
```

The original planned blob destinations, SharePoint, webhooks, multi-user admin
accounts, cloud secret vaults, per-provider concurrency pools and Postgres-backed
service state are not part of this implementation. PostgreSQL/MySQL are supported
as result destinations; service configuration/queue/history use local SQLite.
