//! This build never links the local process runner, including for saved jobs.

use anyhow::{bail, ensure, Result};
use serde_json::Value;

const DISABLED: &str = "Python transforms are disabled in this build";

pub fn active(script: &str) -> bool {
    !script.trim().is_empty()
}

pub fn validate_script(script: &str) -> Result<()> {
    ensure!(!active(script), DISABLED);
    Ok(())
}

#[derive(Default)]
pub struct Pool;

impl Pool {
    pub fn apply(&mut self, _script: &str, _value: &Value) -> Result<Value> {
        bail!(DISABLED)
    }
}
