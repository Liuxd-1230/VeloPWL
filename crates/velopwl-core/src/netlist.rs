//! Compile CircuitIR -> indexed netlist for the M1 transient engine.

use std::collections::HashMap;
use velopwl_ir::{Analysis, CircuitIR, Element, SwitchControl, Waveform};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrationMethod {
    BackwardEuler,
    Trapezoidal,
}

#[derive(Debug, Clone)]
pub struct TransientOptions {
    pub t_start: f64,
    pub t_end: f64,
    pub h_init: f64,
    pub h_min: f64,
    pub h_max: f64,
    pub metrics_window_cycles: u32,
    pub probes: Vec<String>,
    pub max_steps: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct ClockSpec {
    pub period: f64,
    pub duty: f64,
    pub phase: f64, // seconds
}

impl ClockSpec {
    pub fn from_freq(freq: f64, duty: f64, phase_deg: f64) -> Result<Self, String> {
        if !(freq > 0.0) {
            return Err("clock freq must be > 0".into());
        }
        if !(0.0 < duty && duty < 1.0) {
            return Err("clock duty must be in (0,1)".into());
        }
        let period = 1.0 / freq;
        Ok(Self {
            period,
            duty,
            phase: phase_deg / 360.0 * period,
        })
    }

    /// State of the clock for the interval starting just after time t.
    pub fn is_on_after(&self, t: f64) -> bool {
        let mut u = (t - self.phase).rem_euclid(self.period);
        // snap floating remainders right at a period boundary back to u=0
        if u > self.period * (1.0 - 1.0e-9) {
            u = 0.0;
        }
        // exactly on the falling edge (u == duty*period) is already OFF
        if (u - self.duty * self.period).abs() < 1.0e-9 * self.period {
            return false;
        }
        u + 1.0e-12 * self.period < self.duty * self.period
    }

    /// Next clock edge strictly after t, computed from an integer cycle index
    /// (never by accumulating floating point steps).
    pub fn next_edge_after(&self, t: f64) -> Option<f64> {
        let k0 = ((t - self.phase) / self.period).floor() as i64;
        let mut best: Option<f64> = None;
        for k in (k0 - 1)..=(k0 + 2) {
            let e_on = self.phase + (k as f64) * self.period;
            let e_off = e_on + self.duty * self.period;
            for e in [e_on, e_off] {
                if e > t + 1.0e-12 * self.period {
                    best = Some(match best {
                        Some(b) => b.min(e),
                        None => e,
                    });
                }
            }
        }
        best
    }
}

#[derive(Debug, Clone)]
pub enum Device {
    Resistor {
        id: String,
        a: usize,
        b: usize,
        g: f64,
    },
    Capacitor {
        id: String,
        a: usize,
        b: usize,
        c: f64,
        ic: f64,
    },
    Inductor {
        id: String,
        a: usize,
        b: usize,
        l: f64,
        ic: f64,
        branch: usize,
    },
    Vsource {
        id: String,
        a: usize,
        b: usize,
        branch: usize,
        value: f64,
    },
    Isource {
        id: String,
        a: usize,
        b: usize,
        value: f64,
    },
    Diode {
        id: String,
        anode: usize,
        cathode: usize,
        vf: f64,
        ron: f64,
        roff: f64,
    },
    PwlSwitch {
        id: String,
        a: usize,
        b: usize,
        r_on: f64,
        r_off: f64,
        clock: ClockSpec,
    },
}

impl Device {
    pub fn id(&self) -> &str {
        match self {
            Device::Resistor { id, .. }
            | Device::Capacitor { id, .. }
            | Device::Inductor { id, .. }
            | Device::Vsource { id, .. }
            | Device::Isource { id, .. }
            | Device::Diode { id, .. }
            | Device::PwlSwitch { id, .. } => id,
        }
    }
}

#[derive(Clone)]
pub struct Netlist {
    pub node_names: Vec<String>,
    pub ground: usize,
    pub node_vars: Vec<Option<usize>>,
    pub n_v: usize,
    pub n_x: usize,
    pub devices: Vec<Device>,
    pub options: TransientOptions,
}

fn eval(e: &velopwl_ir::NumExpr, params: &std::collections::BTreeMap<String, f64>) -> Result<f64, String> {
    e.eval(params)
}

impl Netlist {
    pub fn from_ir(ir: &CircuitIR) -> Result<Self, String> {
        let node_names = ir.nodes.clone();
        let ground = node_names
            .iter()
            .position(|n| n == &ir.ground)
            .ok_or_else(|| format!("ground {} not in nodes", ir.ground))?;
        let mut node_vars: Vec<Option<usize>> = vec![None; node_names.len()];
        let mut n_v = 0usize;
        for i in 0..node_names.len() {
            if i != ground {
                node_vars[i] = Some(n_v);
                n_v += 1;
            }
        }
        let index: HashMap<&str, usize> = node_names
            .iter()
            .enumerate()
            .map(|(i, n)| (n.as_str(), i))
            .collect();
        let ni = |s: &str| -> Result<usize, String> {
            index.get(s).copied().ok_or_else(|| format!("unknown node {s}"))
        };

        let mut devices: Vec<Device> = Vec::new();
        let mut next_branch = n_v;
        for e in &ir.elements {
            match e {
                Element::Resistor { id, p, n, r } => {
                    let rv = eval(r, &ir.parameters)?;
                    devices.push(Device::Resistor {
                        id: id.clone(),
                        a: ni(p)?,
                        b: ni(n)?,
                        g: 1.0 / rv,
                    });
                }
                Element::Capacitor { id, p, n, c, ic } => {
                    devices.push(Device::Capacitor {
                        id: id.clone(),
                        a: ni(p)?,
                        b: ni(n)?,
                        c: eval(c, &ir.parameters)?,
                        ic: *ic,
                    });
                }
                Element::Inductor { id, p, n, l, ic } => {
                    let b = next_branch;
                    next_branch += 1;
                    devices.push(Device::Inductor {
                        id: id.clone(),
                        a: ni(p)?,
                        b: ni(n)?,
                        l: eval(l, &ir.parameters)?,
                        ic: *ic,
                        branch: b,
                    });
                }
                Element::Vsource { id, p, n, waveform } => {
                    let value = match waveform {
                        Waveform::Dc { value } => eval(value, &ir.parameters)?,
                        _ => return Err(format!("{id}: only dc vsource supported in M1")),
                    };
                    let b = next_branch;
                    next_branch += 1;
                    devices.push(Device::Vsource {
                        id: id.clone(),
                        a: ni(p)?,
                        b: ni(n)?,
                        branch: b,
                        value,
                    });
                }
                Element::Isource { id, p, n, waveform } => {
                    let value = match waveform {
                        Waveform::Dc { value } => eval(value, &ir.parameters)?,
                        _ => return Err(format!("{id}: only dc isource supported in M1")),
                    };
                    devices.push(Device::Isource {
                        id: id.clone(),
                        a: ni(p)?,
                        b: ni(n)?,
                        value,
                    });
                }
                Element::Diode {
                    id,
                    anode,
                    cathode,
                    vf,
                    ron,
                    roff,
                } => {
                    devices.push(Device::Diode {
                        id: id.clone(),
                        anode: ni(anode)?,
                        cathode: ni(cathode)?,
                        vf: eval(vf, &ir.parameters)?,
                        ron: eval(ron, &ir.parameters)?,
                        roff: eval(roff, &ir.parameters)?,
                    });
                }
                Element::PwlSwitch {
                    id,
                    p,
                    n,
                    on,
                    off,
                    control,
                } => {
                    let clock = match control {
                        SwitchControl::Clock {
                            freq,
                            duty,
                            phase_deg,
                        } => ClockSpec::from_freq(
                            eval(freq, &ir.parameters)?,
                            eval(duty, &ir.parameters)?,
                            *phase_deg,
                        )?,
                        SwitchControl::Signal { .. } => {
                            return Err(format!("{id}: signal-controlled switch is M2"))
                        }
                    };
                    devices.push(Device::PwlSwitch {
                        id: id.clone(),
                        a: ni(p)?,
                        b: ni(n)?,
                        r_on: eval(&on.r, &ir.parameters)?,
                        r_off: eval(&off.r, &ir.parameters)?,
                        clock,
                    });
                }
                _ => return Err(format!("element kind not supported by M1 transient: {}", e.id())),
            }
        }

        let ta = ir
            .analyses
            .iter()
            .find_map(|a| match a {
                Analysis::Transient(t) => Some(t),
                _ => None,
            })
            .ok_or_else(|| "no transient analysis".to_string())?;
        let base_steps = ((ta.t_end - ta.t_start) / ta.h_max).ceil().max(0.0) as u64;
        let max_steps = base_steps.saturating_mul(4).saturating_add(20_000);
        let options = TransientOptions {
            t_start: ta.t_start,
            t_end: ta.t_end,
            h_init: ta.h_init,
            h_min: ta.h_min,
            h_max: ta.h_max,
            metrics_window_cycles: ta.metrics_window_cycles,
            probes: ta.probes.clone(),
            max_steps,
        };

        Ok(Self {
            node_names,
            ground,
            node_vars,
            n_v,
            n_x: next_branch,
            devices,
            options,
        })
    }

    pub fn node_voltage(&self, x: &[f64], node: usize) -> f64 {
        if node == self.ground {
            0.0
        } else {
            x[self.node_vars[node].unwrap()]
        }
    }

    pub fn next_clock_edge_after(&self, t: f64) -> Option<f64> {
        let mut best: Option<f64> = None;
        for d in &self.devices {
            if let Device::PwlSwitch { clock, .. } = d {
                if let Some(e) = clock.next_edge_after(t) {
                    best = Some(match best {
                        Some(b) => b.min(e),
                        None => e,
                    });
                }
            }
        }
        best
    }

    pub fn switching_period(&self) -> Option<f64> {
        self.devices.iter().find_map(|d| match d {
            Device::PwlSwitch { clock, .. } => Some(clock.period),
            _ => None,
        })
    }

    pub fn diode_indices(&self) -> Vec<usize> {
        self.devices
            .iter()
            .enumerate()
            .filter_map(|(i, d)| matches!(d, Device::Diode { .. }).then_some(i))
            .collect()
    }
    pub fn switch_indices(&self) -> Vec<usize> {
        self.devices
            .iter()
            .enumerate()
            .filter_map(|(i, d)| matches!(d, Device::PwlSwitch { .. }).then_some(i))
            .collect()
    }
    pub fn inductor_indices(&self) -> Vec<usize> {
        self.devices
            .iter()
            .enumerate()
            .filter_map(|(i, d)| matches!(d, Device::Inductor { .. }).then_some(i))
            .collect()
    }
    pub fn capacitor_indices(&self) -> Vec<usize> {
        self.devices
            .iter()
            .enumerate()
            .filter_map(|(i, d)| matches!(d, Device::Capacitor { .. }).then_some(i))
            .collect()
    }
}
