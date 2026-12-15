//! JSON Schema generated from the Rust types, written next to the config for AI agents.

pub fn config_schema_json() -> String {
    let schema = schemars::schema_for!(crate::model::Config);
    serde_json::to_string_pretty(&schema).unwrap_or_default() + "\n"
}
