use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A Capability as the engine describes it in its catalog.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CapabilityDesc {
    pub id: String,
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    pub input_schema: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Value>,
    pub effects: Effects,
    #[serde(default)]
    pub idempotent: bool,
    #[serde(default)]
    pub examples: Vec<Example>,
    #[serde(default)]
    pub docs: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effects {
    ReadOnly,
    Mutating,
    Destructive,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Example {
    pub args: Value,
    #[serde(default)]
    pub note: String,
}
