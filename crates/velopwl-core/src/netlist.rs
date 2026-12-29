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

#[derive(Debug, Clone, Copy, PartialEq)]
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SwitchControlSpec {
    Clock(ClockSpec),
    Signal { signal: usize, vth: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SignalRef {
    Signal(usize),
    Node(usize),
}

#[derive(Clone, Debug)]
pub enum ControlBlock {
    Sawtooth {
        id: String,
        out: usize,
        freq: f64,
        amp: f64,
        offset: f64,
        phase_deg: f64,
    },
    Summer {
        id: String,
        out: usize,
        ins: Vec<SignalRef>,
        weights: Vec<f64>,
    },
    Gain {
        id: String,
        out: usize,
        inp: SignalRef,
        k: f64,
    },
    Limiter {
        id: String,
        out: usize,
        inp: SignalRef,
        lo: f64,
        hi: f64,
    },
    Integrator {
        id: String,
        out: usize,
        inp: SignalRef,
        k: f64,
        ic: f64,
    },
    Comparator {
        id: String,
        out: usize,
        inp: SignalRef,
        inn: SignalRef,
        voh: f64,
        vol: f64,
        hyst: f64,
    },
}

impl ControlBlock {
    pub fn id(&self) -> &str {
        match self {
            ControlBlock::Sawtooth { id, .. }
            | ControlBlock::Summer { id, .. }
            | ControlBlock::Gain { id, .. }
            | ControlBlock::Limiter { id, .. }
            | ControlBlock::Integrator { id, .. }
            | ControlBlock::Comparator { id, .. } => id,
        }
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
        control: SwitchControlSpec,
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
    pub signals: Vec<String>,
    pub controls: Vec<ControlBlock>,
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

        let signal_index: HashMap<&str, usize> = ir
            .signals
            .iter()
            .enumerate()
            .map(|(i, s)| (s.as_str(), i))
            .collect();
        let sref = |s: &str| -> Result<SignalRef, String> {
            if let Some(i) = signal_index.get(s) {
                Ok(SignalRef::Signal(*i))
            } else if let Some(i) = index.get(s) {
                Ok(SignalRef::Node(*i))
            } else {
                Err(format!("unknown signal/node reference: {s}"))
            }
        };
        let sout = |s: &str| -> Result<usize, String> {
            signal_index
                .get(s)
                .copied()
                .ok_or_else(|| format!("unknown output signal: {s}"))
        };
        let mut controls: Vec<ControlBlock> = Vec::new();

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
                    let ctrl = match control {
                        SwitchControl::Clock {
                            freq,
                            duty,
                            phase_deg,
                        } => SwitchControlSpec::Clock(ClockSpec::from_freq(
                            eval(freq, &ir.parameters)?,
                            eval(duty, &ir.parameters)?,
                            *phase_deg,
                        )?),
                        SwitchControl::Signal { signal, vth } => SwitchControlSpec::Signal {
                            signal: *signal_index
                                .get(signal.as_str())
                                .ok_or_else(|| format!("{id}: unknown control signal {signal}"))?,
                            vth: *vth,
                        },
                    };
                    devices.push(Device::PwlSwitch {
                        id: id.clone(),
                        a: ni(p)?,
                        b: ni(n)?,
                        r_on: eval(&on.r, &ir.parameters)?,
                        r_off: eval(&off.r, &ir.parameters)?,
                        control: ctrl,
                    });
                }
                Element::Sawtooth {
                    id,
                    out,
                    freq,
                    amp,
                    offset,
                    phase_deg,
                } => {
                    controls.push(ControlBlock::Sawtooth {
                        id: id.clone(),
                        out: sout(out)?,
                        freq: eval(freq, &ir.parameters)?,
                        amp: eval(amp, &ir.parameters)?,
                        offset: *offset,
                        phase_deg: *phase_deg,
                    });
                }
                Element::Summer {
                    id,
                    out,
                    ins: ii,
                    weights,
                } => {
                    let mut refs = Vec::new();
                    for s in ii {
                        refs.push(sref(s)?);
                    }
                    controls.push(ControlBlock::Summer {
                        id: id.clone(),
                        out: sout(out)?,
                        ins: refs,
                        weights: weights.clone(),
                    });
                }
                Element::Gain { id, out, input, k } => {
                    controls.push(ControlBlock::Gain {
                        id: id.clone(),
                        out: sout(out)?,
                        inp: sref(input)?,
                        k: eval(k, &ir.parameters)?,
                    });
                }
                Element::Limiter {
                    id,
                    out,
                    input,
                    lo,
                    hi,
                } => {
                    controls.push(ControlBlock::Limiter {
                        id: id.clone(),
                        out: sout(out)?,
                        inp: sref(input)?,
                        lo: eval(lo, &ir.parameters)?,
                        hi: eval(hi, &ir.parameters)?,
                    });
                }
                Element::Integrator {
                    id,
                    out,
                    input,
                    k,
                    ic,
                } => {
                    controls.push(ControlBlock::Integrator {
                        id: id.clone(),
                        out: sout(out)?,
                        inp: sref(input)?,
                        k: eval(k, &ir.parameters)?,
                        ic: *ic,
                    });
                }
                Element::Comparator {
                    id,
                    out,
                    inp,
                    inn,
                    voh,
                    vol,
                    hyst,
                } => {
                    controls.push(ControlBlock::Comparator {
                        id: id.clone(),
                        out: sout(out)?,
                        inp: sref(inp)?,
                        inn: sref(inn)?,
                        voh: *voh,
                        vol: *vol,
                        hyst: *hyst,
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
            signals: ir.signals.clone(),
            controls,
        })
    }

    pub fn node_voltage(&self, x: &[f64], node: usize) -> f64 {
        if node == self.ground {
            0.0
        } else {
            x[self.node_vars[node].unwrap()]
        }
    }

    pub fn signal_ref_value(&self, r: SignalRef, x: &[f64], y: &[f64]) -> f64 {
        match r {
            SignalRef::Signal(i) => y.get(i).copied().unwrap_or(f64::NAN),
            SignalRef::Node(n) => self.node_voltage(x, n),
        }
    }

    pub fn eval_signals(&self, x: &[f64], t: f64, integrator_y: &[f64], comp_high: &[bool]) -> Vec<f64> {
        let mut y = vec![f64::NAN; self.signals.len()];
        for (bi, b) in self.controls.iter().enumerate() {
            match b {
                ControlBlock::Sawtooth {
                    out,
                    freq,
                    amp,
                    offset,
                    phase_deg,
                    ..
                } => {
                    let period = 1.0 / *freq;
                    let ph = phase_deg / 360.0 * period;
                    let frac = (t - ph).rem_euclid(period) / period;
                    y[*out] = *offset + *amp * frac;
                }
                ControlBlock::Integrator { out, .. } => {
                    y[*out] = integrator_y.get(bi).copied().unwrap_or(0.0);
                }
                ControlBlock::Comparator { out, voh, vol, .. } => {
                    y[*out] = if comp_high.get(bi).copied().unwrap_or(false) {
                        *voh
                    } else {
                        *vol
                    };
                }
                _ => {}
            }
        }
        for _ in 0..(self.controls.len() + 2) {
            let mut changed = false;
            for b in &self.controls {
                match b {
                    ControlBlock::Summer {
                        out, ins, weights, ..
                    } => {
                        if y[*out].is_nan() {
                            let mut ok = true;
                            let mut s = 0.0;
                            for (k, r) in ins.iter().enumerate() {
                                let v = self.signal_ref_value(*r, x, &y);
                                if v.is_nan() {
                                    ok = false;
                                    break;
                                }
                                s += weights.get(k).copied().unwrap_or(0.0) * v;
                            }
                            if ok {
                                y[*out] = s;
                                changed = true;
                            }
                        }
                    }
                    ControlBlock::Gain { out, inp, k, .. } => {
                        if y[*out].is_nan() {
                            let v = self.signal_ref_value(*inp, x, &y);
                            if !v.is_nan() {
                                y[*out] = *k * v;
                                changed = true;
                            }
                        }
                    }
                    ControlBlock::Limiter { out, inp, lo, hi, .. } => {
                        if y[*out].is_nan() {
                            let v = self.signal_ref_value(*inp, x, &y);
                            if !v.is_nan() {
                                y[*out] = v.clamp(*lo, *hi);
                                changed = true;
                            }
                        }
                    }
                    _ => {}
                }
            }
            if !changed {
                break;
            }
        }
        y
    }

    pub fn comparator_indices(&self) -> Vec<usize> {
        self.controls
            .iter()
            .enumerate()
            .filter_map(|(i, b)| matches!(b, ControlBlock::Comparator { .. }).then_some(i))
            .collect()
    }
    pub fn integrator_indices(&self) -> Vec<usize> {
        self.controls
            .iter()
            .enumerate()
            .filter_map(|(i, b)| matches!(b, ControlBlock::Integrator { .. }).then_some(i))
            .collect()
    }

    pub fn next_clock_edge_after(&self, t: f64) -> Option<f64> {
        let mut best: Option<f64> = None;
        for d in &self.devices {
            if let Device::PwlSwitch {
                control: SwitchControlSpec::Clock(clock),
                ..
            } = d
            {
                if let Some(e) = clock.next_edge_after(t) {
                    best = Some(best.map_or(e, |b| b.min(e)));
                }
            }
        }
        for c in &self.controls {
            if let ControlBlock::Sawtooth { freq, phase_deg, .. } = c {
                let period = 1.0 / *freq;
                let ph = phase_deg / 360.0 * period;
                let k0 = ((t - ph) / period).floor() as i64;
                let mut e_best: Option<f64> = None;
                for k in (k0 - 1)..=(k0 + 2) {
                    let e = ph + (k as f64) * period;
                    if e > t + 1.0e-12 * period {
                        e_best = Some(e_best.map_or(e, |b| b.min(e)));
                    }
                }
                if let Some(e) = e_best {
                    best = Some(best.map_or(e, |b| b.min(e)));
                }
            }
        }
        best
    }

    pub fn switching_period(&self) -> Option<f64> {
        if let Some(p) = self.devices.iter().find_map(|d| match d {
            Device::PwlSwitch {
                control: SwitchControlSpec::Clock(clock),
                ..
            } => Some(clock.period),
            _ => None,
        }) {
            return Some(p);
        }
        self.controls.iter().find_map(|c| {
            if let ControlBlock::Sawtooth { freq, .. } = c {
                Some(1.0 / *freq)
            } else {
                None
            }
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
