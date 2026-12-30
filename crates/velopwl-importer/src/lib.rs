//! velopwl-importer — open-text SPICE/SIMPLIS import + Datasheet-to-PWL fitting (M3-b).

pub mod datasheet;
pub mod export;
pub mod spice;

pub use datasheet::{fit_datasheet, DatasheetSpec};
pub use export::{export_ltspice_asc, export_spice_netlist, ExportedNetlist};
pub use spice::import_spice;
