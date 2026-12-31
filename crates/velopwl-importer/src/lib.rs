//! velopwl-importer — open-text SPICE/SIMPLIS import + Datasheet-to-PWL fitting (M3-b).

pub mod asc_export;
pub mod datasheet;
pub mod export;
pub mod schematic_geom;
pub mod si;
pub mod spice;
pub mod spice_expr;
pub mod sxsch;
pub mod sxsch_export;

pub use datasheet::{fit_datasheet, DatasheetSpec};
pub use export::{export_ltspice_asc, export_spice_netlist, ExportedNetlist};
pub use spice::import_spice;
pub use sxsch::{export_sxsch, import_sxsch, is_sxsch_content};
