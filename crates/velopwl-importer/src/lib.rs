//! velopwl-importer — open-text SPICE/SIMPLIS import + Datasheet-to-PWL fitting (M3-b).

pub mod datasheet;
pub mod spice;

pub use datasheet::{fit_datasheet, DatasheetSpec};
pub use spice::import_spice;
