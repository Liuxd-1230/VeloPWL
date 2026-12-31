//! velopwl-core — M1 PWL transient engine (netlist, MNA, BE/TR companions, event loop).

pub mod ac;
pub mod cancellation;
pub mod compensator;
pub mod design;
pub mod integrate;
pub mod metrics;
pub mod mna;
pub mod montecarlo;
pub mod netlist;
pub mod pop;
pub mod stability;
pub mod step;
pub mod transient;

pub use netlist::{Device, IntegrationMethod, Netlist, TransientOptions};
pub use transient::{run_transient, TransientResult};
