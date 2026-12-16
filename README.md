# OsomAPI — configurable data ingestion service

Run an HTTP service with a web interface for defining endpoints, inbound fields,
database column mappings, and optional LLM fallback. Matching JSON/CSV data is
mapped directly into SQLite, PostgreSQL or MySQL. Nonmatching text can be interpreted
by a cloud or local LLM, then validated before insertion.

## Start the service

```powershell
Copy-Item .env.example .env
# Edit .env: set a random OSOM_ADMIN_TOKEN and the desired OSOM_PORT.
cargo run -p osom-service
```

Open **http://127.0.0.1:8080/admin**, sign in using `OSOM_ADMIN_TOKEN`, and add an
endpoint. An endpoint named `invoices` receives data at `POST /invoices`.

- Rust/Dioxus administration: add, edit, disable and delete endpoints and LLM connections.
- Explicit inbound field types/formats and destination column mappings.
- Durable asynchronous jobs, configuration snapshots, idempotency and delivery retries.
- Optional exact raw-input archive in a local SQLite file.
- Success/failure history and structured operational logs.
- Credentials remain in environment variables / `.env`.

See **[Service guide](docs/SERVICE.md)** for setup, authentication, provider settings,
database requirements, request examples, tests and current limits. This implements
the revised October 2026 requirements; [DESIGN.md](docs/DESIGN.md) records the earlier
broader proposal.

## Legacy CLI reference

The sections below describe the original `osom-api` command-line program, which
remains available separately. Its configuration does not configure the new service.

OsomAPI is a Rust-based application that enables data processing across multiple input formats (JSON, XML, CSV, PDF) using Large Language Models (LLMs). The application offers flexible LLM provider configuration, customizable output schema definitions, and versatile output formatting and storage options.

## Key Features

- **Multi-format Parsing** – Native support for JSON, XML, CSV, and PDF files with automatic format & magic-byte detection
- **Multi-Endpoint API Server & Web UI** – Built-in Axum HTTP server and responsive browser dashboard with visual schema building, input field inspection, and live testing
- **Flexible LLM Configuration** – Choose between local models (Ollama) and cloud providers (OpenAI GPT, Google Gemini, Anthropic Claude, GitHub Copilot) with exponential backoff retries
- **Customizable Output Schema** – Fine-grained control over structure, data types, date/decimal formats, and case normalization
- **Multiple Output Destinations** – Export to JSON, XML, SQLite, PostgreSQL, or MySQL databases
- **Batch Processing** – Process entire directories of incoming documents into a single consolidated output
- **Comprehensive Logging** – Powered by `tracing` for seamless observability and debugging

## Quick Start

### Prerequisites

- [Rust](https://rustup.rs/) (latest stable version)
- For local models: [Ollama](https://ollama.com/) installed and running
- For cloud models: A valid API key for the chosen provider

### Installation

```bash
git clone <repo-url>
cd osom-api
cargo build --release
```

### Running the Web UI & API Server

Launch the standalone HTTP server with embedded web dashboard:
```bash
cargo run --bin osom-api -- --serve
```
Then open [http://localhost:8080](http://localhost:8080) in your browser to visually manage endpoints, inspect sample files, build schemas, and test prompts.

### CLI Mode (Batch or Single File)

Process a file directly through the CLI:
```bash
cargo run --bin osom-api -- --input sample_input.csv --config config.toml
```

Process a directory of files in batch mode:
```bash
cargo run --bin osom-api -- --input ./incoming/ --config config.toml -p "*.csv" -o results.json
```

### Useful CLI Options

- `--serve`: Run the HTTP REST API server and embedded Web UI dashboard (default if `--input` omitted).
- `--host <HOST>`: Server bind host (default: `0.0.0.0`).
- `--port <PORT>`: Server listen port (default: `8080`).
- `--dry-run`: View the generated prompt without calling the LLM.
- `-o, --output <path>`: Override destination file path defined in configuration.
- `-p, --pattern <pattern>`: Filter files when scanning a directory (e.g. `*.csv`, `*.pdf`).

## Example Configuration

```toml
[llm]
provider = "ollama"
model = "llama3"
url = "http://localhost:11434"

[output]
[output.schema]
name = "invoices"
case_normalization = "lower"

[[output.schema.fields]]
name = "invoice_number"
type = "string"
required = true
description = "Invoice identification number"

[[output.schema.fields]]
name = "issue_date"
type = { type = "date", format = "%Y-%m-%d" }
required = true
description = "Invoice issue date"

[[output.schema.fields]]
name = "total_amount"
type = { type = "decimal", precision = 19, scale = 2 }
required = true
description = "Invoice total gross amount"

[[output.schema.fields]]
name = "contractor"
type = { type = "object", fields = [
    { name = "name", type = "string", required = true },
    { name = "tax_id", type = "string", required = true }
]}
required = true

[output.destination]
type = "json"
path = "results.json"
pretty = true

[settings]
request_timeout_secs = 120
max_retries = 3
log_level = "info"
```

## Project Structure

```
osom-api/
├── Cargo.toml              # Workspace root
├── osom-api/               # Main application binary (CLI + processing pipeline)
├── osom-config/            # Configuration management (TOML/JSON loading and validation)
├── osom-parser/            # Multi-format input parsers (JSON, XML, CSV, PDF)
├── osom-llm/               # LLM clients (Ollama, OpenAI, Gemini, Claude, Copilot)
├── osom-schema/            # Output schema definition, formatting, and validation
├── osom-writer/            # Output writers (JSON, XML, SQLite)
└── docs/                   # Detailed documentation
```

## Documentation

- [Architecture](docs/ARCHITECTURE.md) – Technical overview and architecture decisions
- [Configuration](docs/CONFIG.md) – Comprehensive configuration reference
- [Usage Guide](docs/USAGE.md) – User guide and execution examples

## License

MIT
