//! Runs a saved `transform(value)` in a short-lived Python process.
//! The child receives one JSON cell on stdin and nothing else from the service.

use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread::{self, JoinHandle},
    time::Duration,
};

pub const SCRIPT_LIMIT: usize = 16_384;
pub const RESULT_LIMIT: usize = 65_536;
const START_TIMEOUT: Duration = Duration::from_secs(15);
const CELL_TIMEOUT: Duration = Duration::from_secs(2);
const LINE_CAP: usize = RESULT_LIMIT + 64;

pub fn active(script: &str) -> bool {
    !script.trim().is_empty()
}

pub fn validate_script(script: &str) -> Result<()> {
    if !active(script) {
        return Ok(());
    }
    ensure!(
        script.len() <= SCRIPT_LIMIT,
        "Mapping script exceeds 16384 bytes"
    );
    ensure!(
        declares_transform(script),
        "Mapping script must define transform(value)"
    );
    Ok(())
}

fn declares_transform(script: &str) -> bool {
    script.lines().any(|line| {
        let Some(rest) = line.trim().strip_prefix("def") else {
            return false;
        };
        let Some(rest) = rest.trim_start().strip_prefix("transform") else {
            return false;
        };
        rest.trim_start().starts_with('(')
    })
}

#[derive(Default)]
pub struct Pool {
    sessions: HashMap<String, Session>,
    scratch: Option<PathBuf>,
    next_id: u32,
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.sessions.clear();
        if let Some(path) = self.scratch.take() {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

impl Pool {
    pub fn apply(&mut self, script: &str, value: &Value) -> Result<Value> {
        self.ready(script)?;
        let mut line = serde_json::to_vec(value).context("cell value is not valid JSON")?;
        line.push(b'\n');
        let sent = {
            let stdin = self
                .sessions
                .get_mut(script)
                .and_then(|session| session.stdin.as_mut());
            match stdin {
                Some(stdin) => stdin.write_all(&line).and_then(|_| stdin.flush()),
                None => Err(std::io::Error::other("transform process stopped")),
            }
        };
        if let Err(err) = sent {
            self.sessions.remove(script);
            return Err(err).context("transform process stopped");
        }
        let response = self
            .sessions
            .get(script)
            .context("transform process stopped")?
            .wait_line(CELL_TIMEOUT, "transform timed out after 2 seconds");
        let line = match response {
            Ok(line) => line,
            Err(err) => {
                self.sessions.remove(script);
                return Err(err);
            }
        };
        match cell_result(&line) {
            Ok(value) => Ok(value),
            Err(err) => Err(err),
        }
    }

    fn ready(&mut self, script: &str) -> Result<()> {
        if self.sessions.contains_key(script) {
            return Ok(());
        }
        ensure!(
            script.len() <= SCRIPT_LIMIT,
            "Mapping script exceeds 16384 bytes"
        );
        let session = self.spawn(script)?;
        self.sessions.insert(script.to_owned(), session);
        let started = self
            .sessions
            .get(script)
            .context("transform process stopped")?
            .wait_line(START_TIMEOUT, "transform did not start within 15 seconds");
        let line = match started {
            Ok(line) => line,
            Err(err) => {
                // Startup text may keep the Python traceback: it runs before the
                // first cell is read, so it cannot contain submitted values.
                let detail = self
                    .sessions
                    .get(script)
                    .map(|session| session.stderr_text())
                    .unwrap_or_default();
                self.sessions.remove(script);
                if detail.is_empty() {
                    return Err(err);
                }
                bail!("{}", clip(&detail));
            }
        };
        if line == "READY" {
            return Ok(());
        }
        let err = startup_message(&line);
        self.sessions.remove(script);
        Err(err)
    }

    fn spawn(&mut self, script: &str) -> Result<Session> {
        let uv = find_uv().context("uv is not available")?;
        let dir = self.workdir()?;
        std::fs::write(dir.join("runner.py"), RUNNER).context("cannot prepare the script runner")?;
        std::fs::write(dir.join("user.py"), script).context("cannot prepare the script runner")?;
        let directory = dir.to_string_lossy().to_string();
        let mut command = Command::new(uv);
        command
            .current_dir(&dir)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .args([
                "run",
                "--no-project",
                "--no-config",
                "--no-env-file",
                "--offline",
                "--quiet",
                "--no-python-downloads",
                "--directory",
                &directory,
                "--",
                "python",
                "-I",
                "runner.py",
            ]);
        for (key, value) in child_env() {
            command.env(key, value);
        }
        command.env("UV_OFFLINE", "1");
        command.env("UV_NO_ENV_FILE", "1");
        command.env("UV_NO_CONFIG", "1");
        command.env("UV_PYTHON_DOWNLOADS", "never");
        hide_console(&mut command);
        let mut child = command.spawn().context("uv is not available")?;
        let stdin = child.stdin.take().context("transform process did not start")?;
        let stdout = child.stdout.take().context("transform process did not start")?;
        let stderr = child.stderr.take().context("transform process did not start")?;
        let (notes, stdout_thread) = pump(stdout);
        let (stderr_text, stderr_thread) = drain(stderr);
        Ok(Session {
            child,
            stdin: Some(stdin),
            notes,
            stderr_text,
            stdout_thread: Some(stdout_thread),
            stderr_thread: Some(stderr_thread),
        })
    }

    fn workdir(&mut self) -> Result<PathBuf> {
        if self.scratch.is_none() {
            let path = std::env::temp_dir().join(format!("osom-transform-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).context("cannot prepare the script runner")?;
            self.scratch = Some(path);
        }
        self.next_id += 1;
        let dir = self
            .scratch
            .as_ref()
            .unwrap()
            .join(self.next_id.to_string());
        std::fs::create_dir_all(&dir).context("cannot prepare the script runner")?;
        Ok(dir)
    }
}

struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    notes: Receiver<Note>,
    stderr_text: std::sync::Arc<std::sync::Mutex<String>>,
    stdout_thread: Option<JoinHandle<()>>,
    stderr_thread: Option<JoinHandle<()>>,
}

impl Session {
    fn wait_line(&self, timeout: Duration, timed_out: &str) -> Result<String> {
        match self.notes.recv_timeout(timeout) {
            Ok(Note::Line(line)) => Ok(line),
            Ok(Note::TooBig) => bail!("result exceeds 65536 bytes"),
            Ok(Note::Closed) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                bail!("transform process stopped")
            }
            Err(mpsc::RecvTimeoutError::Timeout) => bail!("{timed_out}"),
        }
    }

    fn stderr_text(&self) -> String {
        self.stderr_text.lock().ok().map(|text| text.clone()).unwrap_or_default()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stdin.take();
        stop(&mut self.child);
        if let Some(handle) = self.stdout_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.stderr_thread.take() {
            let _ = handle.join();
        }
    }
}

enum Note {
    Line(String),
    TooBig,
    Closed,
}

fn pump(stdout: impl Read + Send + 'static) -> (Receiver<Note>, JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let note = match read_line(&mut reader) {
                Ok(Some(line)) => Note::Line(line),
                Ok(None) => Note::TooBig,
                Err(_) => Note::Closed,
            };
            let stop = matches!(note, Note::TooBig | Note::Closed);
            if tx.send(note).is_err() || stop {
                break;
            }
        }
    });
    (rx, handle)
}

fn drain(stderr: impl Read + Send + 'static) -> (std::sync::Arc<std::sync::Mutex<String>>, JoinHandle<()>) {
    let text = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let store = std::sync::Arc::clone(&text);
    let handle = thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        let mut chunk = [0_u8; 256];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    if let Ok(mut guard) = store.lock() {
                        if guard.chars().count() < 300 {
                            guard.push_str(&String::from_utf8_lossy(&chunk[..count]));
                            let trimmed = clip(&guard);
                            *guard = trimmed;
                        }
                    }
                }
            }
        }
    });
    (text, handle)
}

fn read_line(reader: &mut BufReader<impl Read>) -> std::io::Result<Option<String>> {
    let mut buf = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "closed",
            ));
        }
        if let Some(pos) = available.iter().position(|byte| *byte == b'\n') {
            if buf.len() + pos > LINE_CAP {
                return Ok(None);
            }
            buf.extend_from_slice(&available[..pos]);
            reader.consume(pos + 1);
            let text = String::from_utf8_lossy(&buf).trim().to_owned();
            return Ok(Some(text));
        }
        if buf.len() + available.len() > LINE_CAP {
            return Ok(None);
        }
        let count = available.len();
        buf.extend_from_slice(available);
        reader.consume(count);
    }
}

fn cell_result(line: &str) -> Result<Value> {
    let value: Value = serde_json::from_str(line).context("result is not valid JSON")?;
    if let Some(message) = value.get("err").and_then(Value::as_str) {
        bail!("{}", clip(message));
    }
    value.get("ok").cloned().context("result is not valid JSON")
}

fn startup_message(line: &str) -> anyhow::Error {
    if let Ok(value) = serde_json::from_str::<Value>(line) {
        if let Some(message) = value.get("err").and_then(Value::as_str) {
            return anyhow::anyhow!("{}", clip(message));
        }
    }
    anyhow::anyhow!("transform process did not start")
}

fn clip(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(300).collect()
}

fn child_env() -> Vec<(String, String)> {
    const KEEP: &[&str] = &[
        "PATH",
        "PATHEXT",
        "SYSTEMROOT",
        "SYSTEMDRIVE",
        "WINDIR",
        "TEMP",
        "TMP",
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "HOME",
        "APPDATA",
        "LOCALAPPDATA",
        "PROGRAMDATA",
        "COMSPEC",
    ];
    KEEP.iter()
        .filter(|name| !banned(name))
        .filter_map(|name| {
            std::env::var(name)
                .ok()
                .filter(|value| !value.is_empty())
                .map(|value| ((*name).to_owned(), value))
        })
        .collect()
}

fn banned(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.starts_with("OSOM_")
        || ["TOKEN", "SECRET", "PASSWORD", "KEY", "CREDENTIAL"]
            .iter()
            .any(|part| upper.contains(part))
}

fn find_uv() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            for name in ["uv.exe", "uv"] {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let candidate = PathBuf::from(home).join(".local").join("bin").join("uv.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn stop(child: &mut Child) {
    let pid = child.id().to_string();
    let _ = Command::new("taskkill")
        .args(["/F", "/T", "/PID", &pid])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

fn hide_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    command.creation_flags(CREATE_NO_WINDOW);
}

const RUNNER: &str = r#"import json, sys, io

REAL_OUT = sys.stdout
sys.stdout = io.StringIO()

def emit(payload):
    REAL_OUT.write(json.dumps(payload, ensure_ascii=False, separators=(",", ":")) + "\n")
    REAL_OUT.flush()

def fail(message):
    emit({"err": " ".join(str(message).split())[:300]})

try:
    source = open("user.py", encoding="utf-8").read()
    namespace = {"__name__": "osom_transform"}
    exec(compile(source, "user.py", "exec"), namespace)
except Exception as exc:
    fail("%s: %s" % (type(exc).__name__, exc))
    sys.exit(1)

transform = namespace.get("transform")
if not callable(transform):
    fail("transform is not callable")
    sys.exit(1)

class Discard(io.TextIOBase):
    def write(self, text):
        return len(text)

sys.stdout = Discard()
REAL_OUT.write("READY\n")
REAL_OUT.flush()

RESULT_LIMIT = 65536

for line in sys.stdin:
    if not line.strip():
        continue
    try:
        value = json.loads(line)
        result = transform(value)
        encoded = json.dumps(result, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    except Exception as exc:
        # Only the exception type leaves the runner. Messages such as
        # "invalid literal for int() ...: '<cell>'" embed the submitted value,
        # and this text is persisted in the admin activity log.
        fail(type(exc).__name__)
        continue
    if len(encoded.encode("utf-8")) > RESULT_LIMIT:
        fail("result exceeds 65536 bytes")
        continue
    REAL_OUT.write('{"ok":' + encoded + "}\n")
    REAL_OUT.flush()
"#;
