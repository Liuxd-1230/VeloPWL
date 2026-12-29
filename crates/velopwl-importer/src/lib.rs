//! velopwl-importer — open model importers (M3). M0 skeleton.

pub fn importer_status() -> &'static str {
    "M0 skeleton: SIMPLIS/SPICE importers land in M3"
}

pub use velopwl_ir::CircuitIR as ImportedCircuitIR;
