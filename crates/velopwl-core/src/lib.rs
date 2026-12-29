//! velopwl-core — numerical engine (M0: skeleton only; M1 will add MNA/PWL transient).
//! This crate intentionally has no GUI or I/O dependencies.

pub use velopwl_ir::{validate, CircuitIR, Diagnostic};

/// M0 placeholder so downstream crates can already depend on the engine package.
pub fn engine_status() -> &'static str {
    "M0 skeleton: transient solver lands in M1"
}
