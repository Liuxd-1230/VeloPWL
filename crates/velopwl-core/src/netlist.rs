//! Compile CircuitIR -> indexed netlist for transient, POP, and AC engines.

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

#[derive(Debug, Clone)]
pub enum WaveformSpec {
    Dc(f64),
    Pwl {
        points: Vec<(f64, f64)>,
        repeat: bool,
    },
    Sin {
        offset: f64,
        amplitude: f64,
        freq: f64,
        phase_deg: f64,
    },
    Pulse {
        v1: f64,
        v2: f64,
        delay: f64,
        rise: f64,
        fall: f64,
        width: f64,
        period: f64,
    },
}

impl WaveformSpec {
    pub fn eval(&self, t: f64) -> f64 {
        match self {
            WaveformSpec::Dc(v) => *v,
            WaveformSpec::Sin {
                offset,
                amplitude,
                freq,
                phase_deg,
            } => {
                let ph = phase_deg.to_radians();
                offset + amplitude * (2.0 * std::f64::consts::PI * freq * t + ph).sin()
            }
            WaveformSpec::Pwl { points, repeat } => {
                if points.is_empty() {
                    return 0.0;
                }
                if points.len() == 1 {
                    return points[0].1;
                }
                let t0 = points[0].0;
                let t_last = points[points.len() - 1].0;
                let mut tau = t;
                if *repeat && t_last > t0 && tau >= t0 {
                    tau = t0 + (tau - t0).rem_euclid(t_last - t0);
                }
                if tau <= t0 {
                    return points[0].1;
                }
                if tau >= t_last {
                    return points[points.len() - 1].1;
                }
                for w in points.windows(2) {
                    let (x0, y0) = w[0];
                    let (x1, y1) = w[1];
                    if tau >= x0 && tau <= x1 {
                        if (x1 - x0).abs() <= 1e-18 {
                            return y1;
                        }
                        let frac = (tau - x0) / (x1 - x0);
                        return y0 + frac * (y1 - y0);
                    }
                }
                points[points.len() - 1].1
            }
            WaveformSpec::Pulse {
                v1,
                v2,
                delay,
                rise,
                fall,
                width,
                period,
            } => {
                if t < *delay {
                    return *v1;
                }
                let tr = rise.max(0.0);
                let tf = fall.max(0.0);
                let pw = width.max(0.0);
                let mut u = t - *delay;
                if *period > 0.0 {
                    u = u.rem_euclid(*period);
                    if u > *period * (1.0 - 1e-12) {
                        u = 0.0;
                    }
                }
                if tr > 0.0 && u < tr {
                    return v1 + (v2 - v1) * (u / tr);
                }
                if u < tr + pw {
                    return *v2;
                }
                if tf > 0.0 && u < tr + pw + tf {
                    return v2 + (v1 - v2) * ((u - tr - pw) / tf);
                }
                *v1
            }
        }
    }

    pub fn dc_or_t0(&self) -> f64 {
        self.eval(0.0)
    }

    pub fn offset_by(&mut self, delta: f64) {
        match self {
            WaveformSpec::Dc(v) => *v += delta,
            WaveformSpec::Sin { offset, .. } => *offset += delta,
            WaveformSpec::Pwl { points, .. } => {
                for p in points {
                    p.1 += delta;
                }
            }
            WaveformSpec::Pulse { v1, v2, .. } => {
                *v1 += delta;
                *v2 += delta;
            }
        }
    }

    /// Next breakpoint / edge strictly after t so piecewise-linear and pulse sources
    /// hit exact corners without numerical ringing.
    pub fn next_edge_after(&self, t: f64) -> Option<f64> {
        let eps = 1e-13_f64.max(t.abs() * 1e-12);
        match self {
            WaveformSpec::Dc(_) | WaveformSpec::Sin { .. } => None,
            WaveformSpec::Pwl { points, repeat } => {
                if points.is_empty() {
                    return None;
                }
                let t0 = points[0].0;
                let t_last = points[points.len() - 1].0;
                if !*repeat || t_last <= t0 {
                    points.iter().map(|p| p.0).find(|&x| x > t + eps)
                } else {
                    let per = t_last - t0;
                    let k0 = ((t - t0) / per).floor().max(0.0) as i64;
                    let mut best: Option<f64> = None;
                    for k in k0..=(k0 + 2) {
                        for &(px, _) in points {
                            let e = px + (k as f64) * per;
                            if e > t + eps {
                                best = Some(best.map_or(e, |b| b.min(e)));
                            }
                        }
                    }
                    best
                }
            }
            WaveformSpec::Pulse {
                delay,
                rise,
                fall,
                width,
                period,
                ..
            } => {
                let tr = rise.max(0.0);
                let tf = fall.max(0.0);
                let pw = width.max(0.0);
                let offsets = [0.0, tr, tr + pw, tr + pw + tf];
                if *period <= 0.0 {
                    let mut best: Option<f64> = None;
                    for o in offsets {
                        let e = delay + o;
                        if e > t + eps {
                            best = Some(best.map_or(e, |b| b.min(e)));
                        }
                    }
                    best
                } else {
                    let k0 = ((t - delay) / period).floor().max(0.0) as i64;
                    let mut best: Option<f64> = None;
                    for k in k0..=(k0 + 2) {
                        let base = delay + (k as f64) * period;
                        for o in offsets {
                            let e = base + o;
                            if e > t + eps {
                                best = Some(best.map_or(e, |b| b.min(e)));
                            }
                        }
                    }
                    best
                }
            }
        }
    }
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
                    best = Some(best.map_or(e, |b| b.min(e)));
                }
            }
        }
        best
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SwitchControlSpec {
    Clock(ClockSpec),
    Signal { source: SignalRef, vth: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SignalRef {
    Signal(usize),
    Node(usize),
    BranchCurrent(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogicOp {
    And,
    Or,
    Nand,
    Nor,
    Xor,
    Not,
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
    Logic {
        id: String,
        op: LogicOp,
        out: usize,
        ins: Vec<SignalRef>,
        vth: f64,
        voh: f64,
        vol: f64,
    },
    SrLatch {
        id: String,
        out: usize,
        out_bar: Option<usize>,
        set: SignalRef,
        reset: SignalRef,
        vth: f64,
        voh: f64,
        vol: f64,
        init_high: bool,
    },
    Deadtime {
        id: String,
        inp: SignalRef,
        out_hi: usize,
        out_lo: usize,
        t_dead: f64,
        vth: f64,
        voh: f64,
        vol: f64,
    },
    Compensator {
        id: String,
        out: usize,
        vref: SignalRef,
        vfb: SignalRef,
        order: u8, // 1 = Type I, 2 = Type II, 3 = Type III
        omega_i: f64,
        omega_z1: f64,
        omega_p1: f64,
        omega_z2: f64,
        omega_p2: f64,
        lo: f64,
        hi: f64,
        ic: f64,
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
            | ControlBlock::Comparator { id, .. }
            | ControlBlock::Logic { id, .. }
            | ControlBlock::SrLatch { id, .. }
            | ControlBlock::Deadtime { id, .. }
            | ControlBlock::Compensator { id, .. } => id,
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
        i_sat: Option<f64>,
        l_sat: Option<f64>,
    },
    Vsource {
        id: String,
        a: usize,
        b: usize,
        branch: usize,
        waveform: WaveformSpec,
    },
    Isource {
        id: String,
        a: usize,
        b: usize,
        waveform: WaveformSpec,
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
        t_rise: f64,
        t_fall: f64,
        c_oss: f64,
    },
    Vcvs {
        id: String,
        cp: usize,
        cn: usize,
        a: usize,
        b: usize,
        gain: f64,
        branch: usize,
    },
    Vccs {
        id: String,
        cp: usize,
        cn: usize,
        a: usize,
        b: usize,
        gain: f64,
    },
    IdealTransformer {
        id: String,
        p1: usize,
        n1: usize,
        p2: usize,
        n2: usize,
        n_ratio: f64,
        branch: usize,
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
            | Device::PwlSwitch { id, .. }
            | Device::Vcvs { id, .. }
            | Device::Vccs { id, .. }
            | Device::IdealTransformer { id, .. } => id,
        }
    }
}

#[derive(Clone, Debug)]
pub enum ProbeTarget {
    NodeVoltage(usize),
    DeviceCurrent(usize),
    SignalValue(usize),
}

#[derive(Clone, Debug)]
pub struct CompiledProbe {
    pub name: String,
    pub target: ProbeTarget,
}

#[derive(Clone, Debug)]
pub struct AcSourceMeta {
    pub id: String,
    pub p: usize,
    pub n: usize,
    pub is_current: bool,
    pub ac_mag: f64,
    pub ac_phase_deg: f64,
}

#[derive(Clone, Debug)]
pub struct BodeProbeMeta {
    pub id: String,
    pub num: SignalRef,
    pub den: SignalRef,
    pub num_name: String,
    pub den_name: String,
    pub source: Option<String>,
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
    pub probes: Vec<CompiledProbe>,
    pub ac_sources: Vec<AcSourceMeta>,
    pub bode_probes: Vec<BodeProbeMeta>,
}

pub(crate) fn eval(e: &velopwl_ir::NumExpr, params: &std::collections::BTreeMap<String, f64>) -> Result<f64, String> {
    e.eval(params)
}

fn compile_waveform(
    wf: &Waveform,
    params: &std::collections::BTreeMap<String, f64>,
) -> Result<WaveformSpec, String> {
    match wf {
        Waveform::Dc { value } => Ok(WaveformSpec::Dc(eval(value, params)?)),
        Waveform::Pwl { points, repeat } => Ok(WaveformSpec::Pwl {
            points: points.iter().map(|p| (p.x, p.y)).collect(),
            repeat: *repeat,
        }),
        Waveform::Sin {
            offset,
            amplitude,
            freq,
            phase_deg,
        } => Ok(WaveformSpec::Sin {
            offset: *offset,
            amplitude: eval(amplitude, params)?,
            freq: eval(freq, params)?,
            phase_deg: *phase_deg,
        }),
        Waveform::Pulse {
            v1,
            v2,
            delay,
            rise,
            fall,
            width,
            period,
        } => Ok(WaveformSpec::Pulse {
            v1: *v1,
            v2: *v2,
            delay: *delay,
            rise: *rise,
            fall: *fall,
            width: *width,
            period: eval(period, params)?,
        }),
    }
}

impl Netlist {
    pub fn from_ir(ir: &CircuitIR) -> Result<Self, String> {
        // Pass 1: collect all explicit IR nodes plus any internal parasitic nodes (ESR / ESL / DCR)
        // so that all node voltage variables occupy 0..n_v before branch currents occupy n_v..n_x.
        let mut node_names = ir.nodes.clone();
        let ground = node_names
            .iter()
            .position(|n| n == &ir.ground)
            .ok_or_else(|| format!("ground {} not in nodes", ir.ground))?;

        let mut cap_parasitics: HashMap<String, (Option<usize>, Option<usize>, f64, f64)> =
            HashMap::new();
        let mut ind_parasitics: HashMap<String, (Option<usize>, f64)> = HashMap::new();
        let mut tx_parasitics: HashMap<String, (Option<usize>, Option<usize>, f64, f64)> =
            HashMap::new();

        for e in &ir.elements {
            match e {
                Element::Capacitor { id, esr, esl, .. } => {
                    let esr_v = match esr {
                        Some(ex) => eval(ex, &ir.parameters)?,
                        None => 0.0,
                    };
                    let esl_v = match esl {
                        Some(ex) => eval(ex, &ir.parameters)?,
                        None => 0.0,
                    };
                    let esl_node = if esl_v > 0.0 {
                        let idx = node_names.len();
                        node_names.push(format!("__int_{id}_esl"));
                        Some(idx)
                    } else {
                        None
                    };
                    let esr_node = if esr_v > 0.0 {
                        let idx = node_names.len();
                        node_names.push(format!("__int_{id}_esr"));
                        Some(idx)
                    } else {
                        None
                    };
                    if esr_v > 0.0 || esl_v > 0.0 {
                        cap_parasitics.insert(id.clone(), (esl_node, esr_node, esr_v, esl_v));
                    }
                }
                Element::Inductor { id, dcr, .. } => {
                    let dcr_v = match dcr {
                        Some(ex) => eval(ex, &ir.parameters)?,
                        None => 0.0,
                    };
                    if dcr_v > 0.0 {
                        let idx = node_names.len();
                        node_names.push(format!("__int_{id}_dcr"));
                        ind_parasitics.insert(id.clone(), (Some(idx), dcr_v));
                    }
                }
                Element::Transformer { id, lk, dcr, .. } => {
                    let lk_v = match lk {
                        Some(ex) => eval(ex, &ir.parameters)?,
                        None => 0.0,
                    };
                    let dcr_v = match dcr {
                        Some(ex) => eval(ex, &ir.parameters)?,
                        None => 0.0,
                    };
                    let dcr_node = if dcr_v > 0.0 {
                        let idx = node_names.len();
                        node_names.push(format!("__int_{id}_dcr"));
                        Some(idx)
                    } else {
                        None
                    };
                    let lk_node = if lk_v > 0.0 {
                        let idx = node_names.len();
                        node_names.push(format!("__int_{id}_lk"));
                        Some(idx)
                    } else {
                        None
                    };
                    if dcr_v > 0.0 || lk_v > 0.0 {
                        tx_parasitics.insert(id.clone(), (dcr_node, lk_node, dcr_v, lk_v));
                    }
                }
                _ => {}
            }
        }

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
        let mut controls: Vec<ControlBlock> = Vec::new();
        let mut devices: Vec<Device> = Vec::new();
        let mut ac_sources: Vec<AcSourceMeta> = Vec::new();
        let mut bode_probes: Vec<BodeProbeMeta> = Vec::new();
        let mut next_branch = n_v;

        // Pass 2a: Compile all electrical devices first so branch indices are known for current-sense i(dev)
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
                Element::Capacitor { id, p, n, c, ic, .. } => {
                    let mut cur = ni(p)?;
                    let nb = ni(n)?;
                    if let Some(&(esl_node, esr_node, esr_v, esl_v)) = cap_parasitics.get(id) {
                        if let Some(mid_esl) = esl_node {
                            let b = next_branch;
                            next_branch += 1;
                            devices.push(Device::Inductor {
                                id: format!("{id}__esl"),
                                a: cur,
                                b: mid_esl,
                                l: esl_v,
                                ic: 0.0,
                                branch: b,
                                i_sat: None,
                                l_sat: None,
                            });
                            cur = mid_esl;
                        }
                        if let Some(mid_esr) = esr_node {
                            devices.push(Device::Resistor {
                                id: format!("{id}__esr"),
                                a: cur,
                                b: mid_esr,
                                g: 1.0 / esr_v,
                            });
                            cur = mid_esr;
                        }
                    }
                    devices.push(Device::Capacitor {
                        id: id.clone(),
                        a: cur,
                        b: nb,
                        c: eval(c, &ir.parameters)?,
                        ic: *ic,
                    });
                }
                Element::Inductor {
                    id,
                    p,
                    n,
                    l,
                    ic,
                    i_sat,
                    l_sat,
                    ..
                } => {
                    let na = ni(p)?;
                    let nb = ni(n)?;
                    let isat_v = match i_sat {
                        Some(ex) => Some(eval(ex, &ir.parameters)?),
                        None => None,
                    };
                    let lsat_v = match l_sat {
                        Some(ex) => Some(eval(ex, &ir.parameters)?),
                        None => None,
                    };
                    if let Some(&(Some(mid_dcr), dcr_v)) = ind_parasitics.get(id) {
                        let b = next_branch;
                        next_branch += 1;
                        devices.push(Device::Inductor {
                            id: id.clone(),
                            a: na,
                            b: mid_dcr,
                            l: eval(l, &ir.parameters)?,
                            ic: *ic,
                            branch: b,
                            i_sat: isat_v,
                            l_sat: lsat_v,
                        });
                        devices.push(Device::Resistor {
                            id: format!("{id}__dcr"),
                            a: mid_dcr,
                            b: nb,
                            g: 1.0 / dcr_v,
                        });
                    } else {
                        let b = next_branch;
                        next_branch += 1;
                        devices.push(Device::Inductor {
                            id: id.clone(),
                            a: na,
                            b: nb,
                            l: eval(l, &ir.parameters)?,
                            ic: *ic,
                            branch: b,
                            i_sat: isat_v,
                            l_sat: lsat_v,
                        });
                    }
                }
                Element::Vsource { id, p, n, waveform } => {
                    let wf = compile_waveform(waveform, &ir.parameters)?;
                    let b = next_branch;
                    next_branch += 1;
                    devices.push(Device::Vsource {
                        id: id.clone(),
                        a: ni(p)?,
                        b: ni(n)?,
                        branch: b,
                        waveform: wf,
                    });
                }
                Element::Isource { id, p, n, waveform } => {
                    let wf = compile_waveform(waveform, &ir.parameters)?;
                    devices.push(Device::Isource {
                        id: id.clone(),
                        a: ni(p)?,
                        b: ni(n)?,
                        waveform: wf,
                    });
                }
                Element::AcSource {
                    id,
                    p,
                    n,
                    source_type,
                    ac_mag,
                    ac_phase_deg,
                } => {
                    let na = ni(p)?;
                    let nb = ni(n)?;
                    let mag = ac_mag.abs().max(1e-12);
                    let is_current = source_type.eq_ignore_ascii_case("current");
                    if is_current {
                        // 0 A DC open circuit -> zero impact on DC/transient/POP; perturbed during AC
                        devices.push(Device::Isource {
                            id: id.clone(),
                            a: na,
                            b: nb,
                            waveform: WaveformSpec::Dc(0.0),
                        });
                    } else {
                        // 0 V DC short circuit -> zero impact on DC/transient/POP (SIMPLIS AC_SOURCE)
                        let b = next_branch;
                        next_branch += 1;
                        devices.push(Device::Vsource {
                            id: id.clone(),
                            a: na,
                            b: nb,
                            branch: b,
                            waveform: WaveformSpec::Dc(0.0),
                        });
                    }
                    ac_sources.push(AcSourceMeta {
                        id: id.clone(),
                        p: na,
                        n: nb,
                        is_current,
                        ac_mag: mag,
                        ac_phase_deg: *ac_phase_deg,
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
                    t_rise,
                    t_fall,
                    c_oss,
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
                        SwitchControl::Signal { signal, vth } => {
                            let source = if let Some(&si) = signal_index.get(signal.as_str()) {
                                SignalRef::Signal(si)
                            } else if let Some(&node_i) = index.get(signal.as_str()) {
                                SignalRef::Node(node_i)
                            } else {
                                return Err(format!("{id}: unknown control signal {signal}"));
                            };
                            SwitchControlSpec::Signal { source, vth: *vth }
                        }
                    };
                    let tr_v = match t_rise {
                        Some(ex) => eval(ex, &ir.parameters)?,
                        None => 0.0,
                    };
                    let tf_v = match t_fall {
                        Some(ex) => eval(ex, &ir.parameters)?,
                        None => 0.0,
                    };
                    let coss_v = match c_oss {
                        Some(ex) => eval(ex, &ir.parameters)?,
                        None => 0.0,
                    };
                    devices.push(Device::PwlSwitch {
                        id: id.clone(),
                        a: ni(p)?,
                        b: ni(n)?,
                        r_on: eval(&on.r, &ir.parameters)?,
                        r_off: eval(&off.r, &ir.parameters)?,
                        control: ctrl,
                        t_rise: tr_v,
                        t_fall: tf_v,
                        c_oss: coss_v,
                    });
                }
                Element::Vcvs {
                    id,
                    cp,
                    cn,
                    p,
                    n,
                    gain,
                } => {
                    let b = next_branch;
                    next_branch += 1;
                    devices.push(Device::Vcvs {
                        id: id.clone(),
                        cp: ni(cp)?,
                        cn: ni(cn)?,
                        a: ni(p)?,
                        b: ni(n)?,
                        gain: eval(gain, &ir.parameters)?,
                        branch: b,
                    });
                }
                Element::Vccs {
                    id,
                    cp,
                    cn,
                    p,
                    n,
                    gain,
                } => {
                    devices.push(Device::Vccs {
                        id: id.clone(),
                        cp: ni(cp)?,
                        cn: ni(cn)?,
                        a: ni(p)?,
                        b: ni(n)?,
                        gain: eval(gain, &ir.parameters)?,
                    });
                }
                Element::Transformer {
                    id,
                    p1,
                    n1,
                    p2,
                    n2,
                    n_ratio,
                    lm,
                    ic,
                    ..
                } => {
                    let mut core_p1 = ni(p1)?;
                    let na1 = ni(n1)?;
                    let np2 = ni(p2)?;
                    let nn2 = ni(n2)?;
                    if let Some(&(dcr_node, lk_node, dcr_v, lk_v)) = tx_parasitics.get(id) {
                        if let Some(mid_dcr) = dcr_node {
                            devices.push(Device::Resistor {
                                id: format!("{id}__dcr"),
                                a: core_p1,
                                b: mid_dcr,
                                g: 1.0 / dcr_v,
                            });
                            core_p1 = mid_dcr;
                        }
                        if let Some(mid_lk) = lk_node {
                            let b_lk = next_branch;
                            next_branch += 1;
                            devices.push(Device::Inductor {
                                id: format!("{id}__lk"),
                                a: core_p1,
                                b: mid_lk,
                                l: lk_v,
                                ic: 0.0,
                                branch: b_lk,
                                i_sat: None,
                                l_sat: None,
                            });
                            core_p1 = mid_lk;
                        }
                    }
                    // Magnetizing inductance Lm across core primary (also serves as i(TX) state!)
                    let b_lm = next_branch;
                    next_branch += 1;
                    devices.push(Device::Inductor {
                        id: id.clone(),
                        a: core_p1,
                        b: na1,
                        l: eval(lm, &ir.parameters)?,
                        ic: *ic,
                        branch: b_lm,
                        i_sat: None,
                        l_sat: None,
                    });
                    // Ideal turns-ratio transformer coupling 1 : n_ratio
                    let b_tx = next_branch;
                    next_branch += 1;
                    devices.push(Device::IdealTransformer {
                        id: format!("{id}__ideal"),
                        p1: core_p1,
                        n1: na1,
                        p2: np2,
                        n2: nn2,
                        n_ratio: eval(n_ratio, &ir.parameters)?,
                        branch: b_tx,
                    });
                }
                _ => {}
            }
        }

        // Build branch lookup for current-sense references i(L1), i(TX1), i(V1)
        let mut branch_by_id: HashMap<&str, usize> = HashMap::new();
        for d in &devices {
            match d {
                Device::Inductor { id, branch, .. }
                | Device::Vsource { id, branch, .. }
                | Device::Vcvs { id, branch, .. }
                | Device::IdealTransformer { id, branch, .. } => {
                    branch_by_id.insert(id.as_str(), *branch);
                }
                _ => {}
            }
        }
        let sref = |s: &str| -> Result<SignalRef, String> {
            if let Some(inner) = s.strip_prefix("i(").and_then(|x| x.strip_suffix(')')) {
                if let Some(&b) = branch_by_id.get(inner.trim()) {
                    return Ok(SignalRef::BranchCurrent(b));
                }
                return Err(format!("unknown branch current reference: {s}"));
            }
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

        // Pass 2b: Compile all control & digital logic blocks
        for e in &ir.elements {
            match e {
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
                Element::And {
                    id,
                    out,
                    ins: ii,
                    vth,
                    voh,
                    vol,
                } => {
                    let mut refs = Vec::new();
                    for s in ii {
                        refs.push(sref(s)?);
                    }
                    controls.push(ControlBlock::Logic {
                        id: id.clone(),
                        op: LogicOp::And,
                        out: sout(out)?,
                        ins: refs,
                        vth: *vth,
                        voh: *voh,
                        vol: *vol,
                    });
                }
                Element::Or {
                    id,
                    out,
                    ins: ii,
                    vth,
                    voh,
                    vol,
                } => {
                    let mut refs = Vec::new();
                    for s in ii {
                        refs.push(sref(s)?);
                    }
                    controls.push(ControlBlock::Logic {
                        id: id.clone(),
                        op: LogicOp::Or,
                        out: sout(out)?,
                        ins: refs,
                        vth: *vth,
                        voh: *voh,
                        vol: *vol,
                    });
                }
                Element::Nand {
                    id,
                    out,
                    ins: ii,
                    vth,
                    voh,
                    vol,
                } => {
                    let mut refs = Vec::new();
                    for s in ii {
                        refs.push(sref(s)?);
                    }
                    controls.push(ControlBlock::Logic {
                        id: id.clone(),
                        op: LogicOp::Nand,
                        out: sout(out)?,
                        ins: refs,
                        vth: *vth,
                        voh: *voh,
                        vol: *vol,
                    });
                }
                Element::Nor {
                    id,
                    out,
                    ins: ii,
                    vth,
                    voh,
                    vol,
                } => {
                    let mut refs = Vec::new();
                    for s in ii {
                        refs.push(sref(s)?);
                    }
                    controls.push(ControlBlock::Logic {
                        id: id.clone(),
                        op: LogicOp::Nor,
                        out: sout(out)?,
                        ins: refs,
                        vth: *vth,
                        voh: *voh,
                        vol: *vol,
                    });
                }
                Element::Xor {
                    id,
                    out,
                    ins: ii,
                    vth,
                    voh,
                    vol,
                } => {
                    let mut refs = Vec::new();
                    for s in ii {
                        refs.push(sref(s)?);
                    }
                    controls.push(ControlBlock::Logic {
                        id: id.clone(),
                        op: LogicOp::Xor,
                        out: sout(out)?,
                        ins: refs,
                        vth: *vth,
                        voh: *voh,
                        vol: *vol,
                    });
                }
                Element::Not {
                    id,
                    out,
                    input,
                    vth,
                    voh,
                    vol,
                } => {
                    controls.push(ControlBlock::Logic {
                        id: id.clone(),
                        op: LogicOp::Not,
                        out: sout(out)?,
                        ins: vec![sref(input)?],
                        vth: *vth,
                        voh: *voh,
                        vol: *vol,
                    });
                }
                Element::SrLatch {
                    id,
                    out,
                    out_bar,
                    set,
                    reset,
                    vth,
                    voh,
                    vol,
                    init_high,
                } => {
                    let ob = match out_bar {
                        Some(s) => Some(sout(s)?),
                        None => None,
                    };
                    controls.push(ControlBlock::SrLatch {
                        id: id.clone(),
                        out: sout(out)?,
                        out_bar: ob,
                        set: sref(set)?,
                        reset: sref(reset)?,
                        vth: *vth,
                        voh: *voh,
                        vol: *vol,
                        init_high: *init_high,
                    });
                }
                Element::Deadtime {
                    id,
                    input,
                    out_hi,
                    out_lo,
                    t_dead,
                    vth,
                    voh,
                    vol,
                } => {
                    controls.push(ControlBlock::Deadtime {
                        id: id.clone(),
                        inp: sref(input)?,
                        out_hi: sout(out_hi)?,
                        out_lo: sout(out_lo)?,
                        t_dead: eval(t_dead, &ir.parameters)?,
                        vth: *vth,
                        voh: *voh,
                        vol: *vol,
                    });
                }
                Element::Compensator {
                    id,
                    out,
                    vref,
                    vfb,
                    comp_type,
                    f_ugf,
                    f_z1,
                    f_p1,
                    f_z2,
                    f_p2,
                    lo,
                    hi,
                    ic,
                    ..
                } => {
                    let tau2 = 2.0 * std::f64::consts::PI;
                    let order = match comp_type.as_str() {
                        "type1" => 1,
                        "type3" => 3,
                        _ => 2,
                    };
                    let wi = tau2 * eval(f_ugf, &ir.parameters)?;
                    let wz1 = match f_z1 {
                        Some(ex) => tau2 * eval(ex, &ir.parameters)?,
                        None => tau2 * 1_000.0,
                    };
                    let wp1 = match f_p1 {
                        Some(ex) => tau2 * eval(ex, &ir.parameters)?,
                        None => tau2 * 20_000.0,
                    };
                    let wz2 = match f_z2 {
                        Some(ex) => tau2 * eval(ex, &ir.parameters)?,
                        None => tau2 * 1_500.0,
                    };
                    let wp2 = match f_p2 {
                        Some(ex) => tau2 * eval(ex, &ir.parameters)?,
                        None => tau2 * 40_000.0,
                    };
                    controls.push(ControlBlock::Compensator {
                        id: id.clone(),
                        out: sout(out)?,
                        vref: sref(vref)?,
                        vfb: sref(vfb)?,
                        order,
                        omega_i: wi,
                        omega_z1: wz1,
                        omega_p1: wp1,
                        omega_z2: wz2,
                        omega_p2: wp2,
                        lo: eval(lo, &ir.parameters)?,
                        hi: eval(hi, &ir.parameters)?,
                        ic: *ic,
                    });
                }
                Element::BodeProbe {
                    id,
                    num,
                    den,
                    source,
                } => {
                    bode_probes.push(BodeProbeMeta {
                        id: id.clone(),
                        num: sref(num)?,
                        den: sref(den)?,
                        num_name: num.clone(),
                        den_name: den.clone(),
                        source: source.clone(),
                    });
                }
                _ => {}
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

        let dev_index: HashMap<&str, usize> = devices
            .iter()
            .enumerate()
            .map(|(i, d)| (d.id(), i))
            .collect();
        let mut probes = Vec::new();
        for p in &ta.probes {
            let s = p.trim();
            if let Some(inner) = s.strip_prefix("v(").and_then(|x| x.strip_suffix(')')) {
                if let Some(&ni) = index.get(inner.trim()) {
                    probes.push(CompiledProbe {
                        name: s.to_string(),
                        target: ProbeTarget::NodeVoltage(ni),
                    });
                }
            } else if let Some(inner) = s.strip_prefix("i(").and_then(|x| x.strip_suffix(')')) {
                if let Some(&di) = dev_index.get(inner.trim()) {
                    probes.push(CompiledProbe {
                        name: s.to_string(),
                        target: ProbeTarget::DeviceCurrent(di),
                    });
                }
            } else if let Some(inner) = s.strip_prefix("s(").and_then(|x| x.strip_suffix(')')) {
                if let Some(&si) = signal_index.get(inner.trim()) {
                    probes.push(CompiledProbe {
                        name: s.to_string(),
                        target: ProbeTarget::SignalValue(si),
                    });
                }
            } else if let Some(&si) = signal_index.get(s) {
                probes.push(CompiledProbe {
                    name: format!("s({s})"),
                    target: ProbeTarget::SignalValue(si),
                });
            }
        }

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
            probes,
            ac_sources,
            bode_probes,
        })
    }

    pub fn find_ac_source(&self, id: &str) -> Option<&AcSourceMeta> {
        self.ac_sources.iter().find(|s| s.id == id)
    }

    pub fn primary_bode_probe(&self) -> Option<&BodeProbeMeta> {
        self.bode_probes.first()
    }

    pub fn find_bode_probe(&self, id: &str) -> Option<&BodeProbeMeta> {
        self.bode_probes.iter().find(|p| p.id == id)
    }

    pub fn input_vsource_id(&self) -> Option<String> {
        let is_ac = |id: &str| self.ac_sources.iter().any(|a| a.id == id);
        for pref in ["V1", "VIN", "V_IN", "VS", "VBUS"] {
            if let Some(d) = self.devices.iter().find(|d| match d {
                Device::Vsource { id, .. } => id.eq_ignore_ascii_case(pref) && !is_ac(id),
                _ => false,
            }) {
                return Some(d.id().to_string());
            }
        }
        self.devices.iter().find_map(|d| match d {
            Device::Vsource { id, .. }
                if !is_ac(id) && !id.to_ascii_uppercase().contains("REF") =>
            {
                Some(id.clone())
            }
            _ => None,
        })
    }

    pub fn node_voltage(&self, x: &[f64], node: usize) -> f64 {
        if node == self.ground {
            0.0
        } else {
            x[self.node_vars[node].unwrap()]
        }
    }

    /// Resolve output node: prefer "vout"/"vo"/"out", otherwise the last capacitor's non-ground terminal,
    /// otherwise the last non-ground node.
    pub fn output_node_index(&self) -> usize {
        for cand in ["vout", "vo", "out"] {
            if let Some(i) = self
                .node_names
                .iter()
                .position(|n| n.eq_ignore_ascii_case(cand))
            {
                if i != self.ground {
                    return i;
                }
            }
        }
        for d in self.devices.iter().rev() {
            if let Device::Capacitor { a, b, .. } = d {
                if *a != self.ground && !self.node_names[*a].starts_with("__int_") {
                    return *a;
                }
                if *b != self.ground && !self.node_names[*b].starts_with("__int_") {
                    return *b;
                }
            }
        }
        (0..self.node_names.len())
            .rev()
            .find(|&i| i != self.ground && !self.node_names[i].starts_with("__int_"))
            .unwrap_or(0)
    }

    pub fn signal_ref_value(&self, r: SignalRef, x: &[f64], y: &[f64]) -> f64 {
        match r {
            SignalRef::Signal(i) => y.get(i).copied().unwrap_or(f64::NAN),
            SignalRef::Node(n) => self.node_voltage(x, n),
            SignalRef::BranchCurrent(b) => x.get(b).copied().unwrap_or(0.0),
        }
    }

    pub fn eval_signals(&self, x: &[f64], t: f64, integrator_y: &[f64], comp_high: &[bool]) -> Vec<f64> {
        self.eval_signals_full(x, t, integrator_y, comp_high, &[], &[], &[])
    }

    pub fn eval_signals_full(
        &self,
        x: &[f64],
        t: f64,
        integrator_y: &[f64],
        comp_high: &[bool],
        dt_in_high: &[bool],
        dt_edge_time: &[f64],
        comp_x: &[[f64; 3]],
    ) -> Vec<f64> {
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
                ControlBlock::SrLatch {
                    out,
                    out_bar,
                    voh,
                    vol,
                    ..
                } => {
                    let q = comp_high.get(bi).copied().unwrap_or(false);
                    y[*out] = if q { *voh } else { *vol };
                    if let Some(qb) = out_bar {
                        y[*qb] = if q { *vol } else { *voh };
                    }
                }
                ControlBlock::Deadtime {
                    out_hi,
                    out_lo,
                    t_dead,
                    voh,
                    vol,
                    ..
                } => {
                    let in_hi = dt_in_high.get(bi).copied().unwrap_or(false);
                    let edge_t = dt_edge_time.get(bi).copied().unwrap_or(f64::NEG_INFINITY);
                    let ready = t >= edge_t + *t_dead - 1e-13;
                    y[*out_hi] = if in_hi && ready { *voh } else { *vol };
                    y[*out_lo] = if !in_hi && ready { *voh } else { *vol };
                }
                ControlBlock::Compensator {
                    out,
                    order,
                    omega_z1,
                    omega_p1,
                    omega_z2,
                    omega_p2,
                    lo,
                    hi,
                    ic,
                    ..
                } => {
                    let cx = comp_x.get(bi).copied().unwrap_or([*ic, *ic, *ic]);
                    let y0 = cx[0];
                    let y_raw = if *order <= 1 {
                        y0
                    } else {
                        let k1 = *omega_p1 / (*omega_z1).max(1e-12);
                        let y1 = k1 * y0 + (1.0 - k1) * cx[1];
                        if *order == 2 {
                            y1
                        } else {
                            let k2 = *omega_p2 / (*omega_z2).max(1e-12);
                            k2 * y1 + (1.0 - k2) * cx[2]
                        }
                    };
                    y[*out] = safe_bound_clamp(y_raw, *lo, *hi);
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
                                y[*out] = safe_bound_clamp(v, *lo, *hi);
                                changed = true;
                            }
                        }
                    }
                    ControlBlock::Logic {
                        op,
                        out,
                        ins,
                        vth,
                        voh,
                        vol,
                        ..
                    } => {
                        if y[*out].is_nan() {
                            let mut ok = true;
                            let mut bits = Vec::with_capacity(ins.len());
                            for r in ins {
                                let v = self.signal_ref_value(*r, x, &y);
                                if v.is_nan() {
                                    ok = false;
                                    break;
                                }
                                bits.push(v > *vth);
                            }
                            if ok {
                                let res = match op {
                                    LogicOp::And => !bits.is_empty() && bits.iter().all(|&b| b),
                                    LogicOp::Or => bits.iter().any(|&b| b),
                                    LogicOp::Nand => !(bits.iter().all(|&b| b) && !bits.is_empty()),
                                    LogicOp::Nor => !bits.iter().any(|&b| b),
                                    LogicOp::Xor => bits.iter().filter(|&&b| b).count() % 2 == 1,
                                    LogicOp::Not => !bits.first().copied().unwrap_or(false),
                                };
                                y[*out] = if res { *voh } else { *vol };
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

    pub fn eval_device_current(
        &self,
        dev_idx: usize,
        x: &[f64],
        t: f64,
        diode_on: &[bool],
        switch_on: &[bool],
        cap_i: &[f64],
    ) -> f64 {
        match &self.devices[dev_idx] {
            Device::Resistor { a, b, g, .. } => (self.node_voltage(x, *a) - self.node_voltage(x, *b)) * g,
            Device::Capacitor { .. } => cap_i.get(dev_idx).copied().unwrap_or(0.0),
            Device::Inductor { branch, .. } => x[*branch],
            Device::Vsource { branch, .. } => x[*branch],
            Device::Isource { waveform, .. } => waveform.eval(t),
            Device::Diode {
                anode,
                cathode,
                vf,
                ron,
                roff,
                ..
            } => {
                let v = self.node_voltage(x, *anode) - self.node_voltage(x, *cathode);
                let mut i = v / *roff;
                if diode_on.get(dev_idx).copied().unwrap_or(false) {
                    i += (v - *vf) / *ron;
                }
                i
            }
            Device::PwlSwitch {
                a, b, r_on, r_off, ..
            } => {
                let v = self.node_voltage(x, *a) - self.node_voltage(x, *b);
                let r = if switch_on.get(dev_idx).copied().unwrap_or(false) {
                    *r_on
                } else {
                    *r_off
                };
                v / r
            }
            Device::Vcvs { branch, .. } => x[*branch],
            Device::Vccs { cp, cn, gain, .. } => {
                (self.node_voltage(x, *cp) - self.node_voltage(x, *cn)) * gain
            }
            Device::IdealTransformer { branch, .. } => x[*branch],
        }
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
            match d {
                Device::PwlSwitch {
                    control: SwitchControlSpec::Clock(clock),
                    ..
                } => {
                    if let Some(e) = clock.next_edge_after(t) {
                        best = Some(best.map_or(e, |b| b.min(e)));
                    }
                }
                Device::Vsource { waveform, .. } | Device::Isource { waveform, .. } => {
                    if let Some(e) = waveform.next_edge_after(t) {
                        best = Some(best.map_or(e, |b| b.min(e)));
                    }
                }
                _ => {}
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
        if let Some(p) = self.controls.iter().find_map(|c| {
            if let ControlBlock::Sawtooth { freq, .. } = c {
                Some(1.0 / *freq)
            } else {
                None
            }
        }) {
            return Some(p);
        }
        self.devices.iter().find_map(|d| match d {
            Device::Vsource {
                waveform: WaveformSpec::Pulse { period, .. },
                ..
            } if *period > 0.0 => Some(*period),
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

/// Clamp that never panics on NaN bounds or `lo > hi`.
pub(crate) fn safe_bound_clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if !v.is_finite() {
        return v;
    }
    if !lo.is_finite() || !hi.is_finite() {
        return v;
    }
    if lo <= hi {
        v.clamp(lo, hi)
    } else {
        v.clamp(hi, lo)
    }
}

