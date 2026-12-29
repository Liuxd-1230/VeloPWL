//! Numeric expression (v0.1: literal number or a single "$name" parameter reference).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum NumExpr {
    Number(f64),
    Param(String),
}

impl NumExpr {
    pub fn eval(&self, params: &BTreeMap<String, f64>) -> Result<f64, String> {
        match self {
            NumExpr::Number(v) => Ok(*v),
            NumExpr::Param(raw) => {
                let name = raw.strip_prefix('$').unwrap_or(raw.as_str());
                params
                    .get(name)
                    .copied()
                    .ok_or_else(|| format!("unknown parameter: {}", raw))
            }
        }
    }

    pub fn param_name(&self) -> Option<&str> {
        match self {
            NumExpr::Param(raw) => Some(raw.strip_prefix('$').unwrap_or(raw.as_str())),
            NumExpr::Number(_) => None,
        }
    }
}

impl From<f64> for NumExpr {
    fn from(v: f64) -> Self {
        NumExpr::Number(v)
    }
}
