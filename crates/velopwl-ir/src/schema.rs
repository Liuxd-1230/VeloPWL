//! JSON Schema generation (schemars) for CircuitIR.

pub fn circuit_ir_schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(crate::model::CircuitIR)).unwrap_or_default()
}
