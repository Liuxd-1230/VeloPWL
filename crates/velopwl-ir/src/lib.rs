//! velopwl-ir — VeloPWL CircuitIR 0.1.0: data model + structural validation.
//!
//! Zero solver dependency, zero I/O.  JSON Schema is generated from the same serde types
//! via schemars (see schema::circuit_ir_schema).

pub mod diagnostics;
pub mod edit;
pub mod model;
pub mod params;
pub mod pwl;
pub mod schema;
pub mod validate;

pub use diagnostics::{Diagnostic, Severity};
pub use model::*;
pub use params::NumExpr;
pub use validate::validate;
