//! Event-driven PWL transient solver (M1-b/M1-c).

use crate::integrate::{cap_companion, cap_current, ind_branch_terms};
use crate::metrics::{self, Metrics, PowerSample, Sample};
use crate::mna::{stamp_conductance, MnaSystem};
use crate::netlist::{ControlBlock, Device, IntegrationMethod, Netlist, ProbeTarget, SwitchControlSpec};
use velopwl_ir::Diagnostic;

#[derive(Clone, Debug)]
pub struct State {
    pub t: f64,
    pub x: Vec<f64>,
    pub diode_on: Vec<bool>,
    pub switch_on: Vec<bool>,
    pub cap_i: Vec<f64>,
    pub ind_v: Vec<f64>,
    pub integrator_y: Vec<f64>,
    pub comp_high: Vec<bool>,
    pub dt_in_high: Vec<bool>,
    pub dt_edge_time: Vec<f64>,
    pub comp_x: Vec<[f64; 3]>,
}

#[derive(Clone, Debug, Default)]
pub struct SolveStats {
    pub steps: u64,
    pub be_steps: u64,
    pub tr_steps: u64,
    pub events: u64,
    pub lcp_calls: u64,
    pub total_mode_pivots: u64,
    pub max_mode_pivots: u32,
    pub rejected_steps: u64,
    pub diode_toggles: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct PopTrigger {
    pub comp_idx: usize,
    pub to_on: bool,
    pub min_dt: f64,
}

#[derive(Clone, Debug)]
pub struct EventRecord {
    pub time: f64,
    pub kind: String,
    pub device: usize,
    pub to_on: bool,
}

#[derive(Clone, Debug)]
pub struct TransientResult {
    pub converged: bool,
    pub metrics: Metrics,
    pub stats: SolveStats,
    pub events: Vec<EventRecord>,
    pub diagnostics: Vec<Diagnostic>,
    pub samples: Vec<Sample>,
    pub probe_names: Vec<String>,
    pub probe_series: Vec<Vec<f64>>,
}

fn volt(net: &Netlist, x: &[f64], n: usize) -> f64 {
    net.node_voltage(x, n)
}

/// `f64::clamp` panics when bounds are NaN or `lo > hi`. Keep the solver alive
/// and let the caller surface a diagnostic instead.
fn safe_clamp(x: f64, lo: f64, hi: f64) -> f64 {
    if !x.is_finite() {
        return if lo.is_finite() { lo } else { 0.0 };
    }
    if !lo.is_finite() || !hi.is_finite() {
        return x;
    }
    if lo <= hi {
        x.clamp(lo, hi)
    } else {
        x.clamp(hi, lo)
    }
}

fn abort_transient(
    stats: SolveStats,
    events: Vec<EventRecord>,
    mut diagnostics: Vec<Diagnostic>,
    samples: Vec<Sample>,
    probe_names: Vec<String>,
    probe_series: Vec<Vec<f64>>,
    st: State,
    code: &str,
    message: String,
) -> (TransientResult, State, Option<f64>) {
    diagnostics.push(Diagnostic::error(code, message));
    (
        TransientResult {
            converged: false,
            metrics: Metrics::default(),
            stats,
            events,
            diagnostics,
            samples,
            probe_names,
            probe_series,
        },
        st,
        None,
    )
}

/// Exhaustive complementary-mode search is 2^k. Above this, use mode iteration.
pub const LCP_ENUM_MAX_DIODES: usize = 16;
const MAX_CONSECUTIVE_REJECTS: u64 = 24;

pub fn initial_state(net: &Netlist) -> State {
    let mut x = vec![0.0; net.n_x];
    for d in &net.devices {
        if let Device::Inductor { ic, branch, .. } = d {
            x[*branch] = *ic;
        }
    }
    for d in &net.devices {
        if let Device::Capacitor { a, b, ic, .. } = d {
            if *ic != 0.0 {
                let va = net.node_vars[*a];
                let vb = net.node_vars[*b];
                match (va, vb) {
                    (Some(ia), None) => x[ia] = *ic,
                    (None, Some(ib)) => x[ib] = -*ic,
                    (Some(ia), Some(ib)) => x[ia] = x[ib] + *ic,
                    _ => {}
                }
            }
        }
    }
    let mut integrator_y = vec![0.0; net.controls.len()];
    let mut comp_high = vec![false; net.controls.len()];
    let mut comp_x = vec![[0.0; 3]; net.controls.len()];
    for (i, c) in net.controls.iter().enumerate() {
        match c {
            ControlBlock::Integrator { ic, .. } => integrator_y[i] = *ic,
            ControlBlock::SrLatch { init_high, .. } => comp_high[i] = *init_high,
            ControlBlock::Compensator { ic, .. } => comp_x[i] = [*ic, *ic, *ic],
            _ => {}
        }
    }
    let mut st = State {
        t: net.options.t_start,
        x,
        diode_on: vec![false; net.devices.len()],
        switch_on: vec![false; net.devices.len()],
        cap_i: vec![0.0; net.devices.len()],
        ind_v: vec![0.0; net.devices.len()],
        integrator_y,
        comp_high,
        dt_in_high: vec![false; net.controls.len()],
        dt_edge_time: vec![f64::NEG_INFINITY; net.controls.len()],
        comp_x,
    };
    initialize_control_state(net, &mut st);
    st
}

/// Recompute comparator discrete outputs from algebraic signals (init/timing-edge helpers),
/// then propagate the comparator output signals into all SwitchControl::Signal switches.
pub fn initialize_control_state(net: &Netlist, st: &mut State) {
    for (i, d) in net.devices.iter().enumerate() {
        if let Device::PwlSwitch {
            control: SwitchControlSpec::Clock(clock),
            ..
        } = d
        {
            st.switch_on[i] = clock.is_on_after(st.t);
        }
    }
    for _ in 0..2 {
        let y = net.eval_signals_full(
            &st.x,
            st.t,
            &st.integrator_y,
            &st.comp_high,
            &st.dt_in_high,
            &st.dt_edge_time,
            &st.comp_x,
        );
        for bi in net.comparator_indices() {
            if let ControlBlock::Comparator { inp, inn, hyst, .. } = &net.controls[bi] {
                let diff = net.signal_ref_value(*inp, &st.x, &y) - net.signal_ref_value(*inn, &st.x, &y);
                st.comp_high[bi] = diff > *hyst * 0.5;
            }
        }
    }
    // Initialize deadtime input state at st.t (treat t=t_start as rising/falling deadtime edge when active)
    let y0 = net.eval_signals_full(
        &st.x,
        st.t,
        &st.integrator_y,
        &st.comp_high,
        &st.dt_in_high,
        &st.dt_edge_time,
        &st.comp_x,
    );
    for (bi, b) in net.controls.iter().enumerate() {
        if let ControlBlock::Deadtime { inp, vth, t_dead, .. } = b {
            let v = net.signal_ref_value(*inp, &st.x, &y0);
            st.dt_in_high[bi] = v > *vth;
            st.dt_edge_time[bi] = if *t_dead > 0.0 { st.t } else { f64::NEG_INFINITY };
        }
    }
    sync_signal_switches(net, st);
}

pub fn next_deadtime_edge_after(net: &Netlist, st: &State, t: f64) -> Option<f64> {
    let mut best: Option<f64> = None;
    for (bi, b) in net.controls.iter().enumerate() {
        if let ControlBlock::Deadtime { t_dead, .. }
        | ControlBlock::SrLatch {
            min_off_time: t_dead, ..
        } = b
        {
            let et = st.dt_edge_time.get(bi).copied().unwrap_or(f64::NEG_INFINITY);
            if et.is_finite() && *t_dead > 0.0 {
                let ready_t = et + *t_dead;
                if ready_t > t + 1e-13 {
                    best = Some(best.map_or(ready_t, |cur| cur.min(ready_t)));
                }
            }
        }
    }
    best
}

pub fn sync_signal_switches(net: &Netlist, st: &mut State) {
    // Update SR latches & Deadtime input edge detectors, then evaluate combinational logic
    for _ in 0..3 {
        let y = net.eval_signals_full(
            &st.x,
            st.t,
            &st.integrator_y,
            &st.comp_high,
            &st.dt_in_high,
            &st.dt_edge_time,
            &st.comp_x,
        );
        let mut changed = false;
        for (bi, b) in net.controls.iter().enumerate() {
            match b {
                ControlBlock::SrLatch {
                    set,
                    reset,
                    vth,
                    min_off_time,
                    ..
                } => {
                    let s_hi = net.signal_ref_value(*set, &st.x, &y) > *vth;
                    let r_hi = net.signal_ref_value(*reset, &st.x, &y) > *vth;
                    if r_hi && st.comp_high[bi] {
                        st.dt_edge_time[bi] = st.t;
                    }
                    let hold = st.t < st.dt_edge_time[bi] + min_off_time;
                    let next = if r_hi || hold {
                        false
                    } else if s_hi {
                        true
                    } else {
                        st.comp_high[bi]
                    };
                    if next != st.comp_high[bi] {
                        st.comp_high[bi] = next;
                        changed = true;
                    }
                }
                ControlBlock::Deadtime { inp, vth, .. } => {
                    let in_hi = net.signal_ref_value(*inp, &st.x, &y) > *vth;
                    if in_hi != st.dt_in_high[bi] {
                        st.dt_in_high[bi] = in_hi;
                        st.dt_edge_time[bi] = st.t;
                        changed = true;
                    }
                }
                _ => {}
            }
        }
        if !changed {
            break;
        }
    }
    let y = net.eval_signals_full(
        &st.x,
        st.t,
        &st.integrator_y,
        &st.comp_high,
        &st.dt_in_high,
        &st.dt_edge_time,
        &st.comp_x,
    );
    for (i, d) in net.devices.iter().enumerate() {
        if let Device::PwlSwitch {
            control: SwitchControlSpec::Signal { source, vth },
            ..
        } = d
        {
            st.switch_on[i] = net.signal_ref_value(*source, &st.x, &y) > *vth;
        }
    }
}

/// Comparator state after a timing edge (sawtooth reset / clock edge): hysteresis-aware.
pub fn refresh_comparators_after_edge(net: &Netlist, st: &mut State) {
    let y = net.eval_signals_full(
        &st.x,
        st.t,
        &st.integrator_y,
        &st.comp_high,
        &st.dt_in_high,
        &st.dt_edge_time,
        &st.comp_x,
    );
    for bi in net.comparator_indices() {
        if let ControlBlock::Comparator { inp, inn, hyst, .. } = &net.controls[bi] {
            let diff = net.signal_ref_value(*inp, &st.x, &y) - net.signal_ref_value(*inn, &st.x, &y);
            if st.comp_high[bi] {
                if diff < -*hyst * 0.5 {
                    st.comp_high[bi] = false;
                }
            } else if diff > *hyst * 0.5 {
                st.comp_high[bi] = true;
            }
        }
    }
    sync_signal_switches(net, st);
}

fn next_integrator_y(
    net: &Netlist,
    st: &State,
    xnew: &[f64],
    tnew: f64,
    h: f64,
    method: IntegrationMethod,
) -> Vec<f64> {
    let mut iy = st.integrator_y.clone();
    let sy0 = net.eval_signals_full(
        &st.x,
        st.t,
        &st.integrator_y,
        &st.comp_high,
        &st.dt_in_high,
        &st.dt_edge_time,
        &st.comp_x,
    );
    let sy1 = net.eval_signals_full(
        xnew,
        tnew,
        &st.integrator_y,
        &st.comp_high,
        &st.dt_in_high,
        &st.dt_edge_time,
        &st.comp_x,
    );
    for (bi, c) in net.controls.iter().enumerate() {
        if let ControlBlock::Integrator { inp, k, .. } = c {
            let u0 = net.signal_ref_value(*inp, &st.x, &sy0);
            let u1 = net.signal_ref_value(*inp, xnew, &sy1);
            iy[bi] = match method {
                IntegrationMethod::BackwardEuler => st.integrator_y[bi] + h * *k * u1,
                IntegrationMethod::Trapezoidal => st.integrator_y[bi] + 0.5 * h * *k * (u0 + u1),
            };
        }
    }
    iy
}

fn next_comp_x(
    net: &Netlist,
    st: &State,
    xnew: &[f64],
    tnew: f64,
    h: f64,
    method: IntegrationMethod,
) -> Vec<[f64; 3]> {
    let mut cx = st.comp_x.clone();
    if !net
        .controls
        .iter()
        .any(|c| matches!(c, ControlBlock::Compensator { .. }))
    {
        return cx;
    }
    let sy0 = net.eval_signals_full(
        &st.x,
        st.t,
        &st.integrator_y,
        &st.comp_high,
        &st.dt_in_high,
        &st.dt_edge_time,
        &st.comp_x,
    );
    let sy1 = net.eval_signals_full(
        xnew,
        tnew,
        &st.integrator_y,
        &st.comp_high,
        &st.dt_in_high,
        &st.dt_edge_time,
        &st.comp_x,
    );
    for (bi, c) in net.controls.iter().enumerate() {
        if let ControlBlock::Compensator {
            vref,
            vfb,
            order,
            omega_i,
            omega_z1,
            omega_p1,
            omega_p2,
            lo,
            hi,
            ..
        } = c
        {
            let e0 = net.signal_ref_value(*vref, &st.x, &sy0) - net.signal_ref_value(*vfb, &st.x, &sy0);
            let e1 = net.signal_ref_value(*vref, xnew, &sy1) - net.signal_ref_value(*vfb, xnew, &sy1);
            let prev = st.comp_x.get(bi).copied().unwrap_or([0.0; 3]);
            let mut x0 = match method {
                IntegrationMethod::BackwardEuler => prev[0] + h * *omega_i * e1,
                IntegrationMethod::Trapezoidal => prev[0] + 0.5 * h * *omega_i * (e0 + e1),
            };
            let span = (*hi - *lo).abs().max(1.0);
            x0 = safe_clamp(x0, *lo - 0.5 * span, *hi + 0.5 * span);
            let mut x1 = prev[1];
            let mut x2 = prev[2];
            if *order >= 2 {
                let a1 = h * *omega_p1;
                x1 = match method {
                    IntegrationMethod::BackwardEuler => (prev[1] + a1 * x0) / (1.0 + a1),
                    IntegrationMethod::Trapezoidal => {
                        let ha = 0.5 * a1;
                        ((1.0 - ha) * prev[1] + ha * (prev[0] + x0)) / (1.0 + ha)
                    }
                };
                if *order >= 3 {
                    let k1 = *omega_p1 / (*omega_z1).max(1e-12);
                    let y1_prev = k1 * prev[0] + (1.0 - k1) * prev[1];
                    let y1_new = k1 * x0 + (1.0 - k1) * x1;
                    let a2 = h * *omega_p2;
                    x2 = match method {
                        IntegrationMethod::BackwardEuler => (prev[2] + a2 * y1_new) / (1.0 + a2),
                        IntegrationMethod::Trapezoidal => {
                            let ha = 0.5 * a2;
                            ((1.0 - ha) * prev[2] + ha * (y1_prev + y1_new)) / (1.0 + ha)
                        }
                    };
                }
            }
            cx[bi] = [x0, x1, x2];
        }
    }
    cx
}

fn diode_value(net: &Netlist, x: &[f64], idx: usize, on: bool) -> f64 {
    if let Device::Diode {
        anode,
        cathode,
        vf,
        ron,
        ..
    } = &net.devices[idx]
    {
        let v = volt(net, x, *anode) - volt(net, x, *cathode);
        if on {
            (v - *vf) / *ron
        } else {
            v - *vf
        }
    } else {
        0.0
    }
}

/// Assemble and solve one fixed-mode linear step (no LCP, no mode iteration).
pub fn solve_linear(net: &Netlist, st: &State, h: f64, method: IntegrationMethod) -> Option<Vec<f64>> {
    let t_eval = st.t + h;
    let mut m = MnaSystem::new(net.n_x);
    for (idx, d) in net.devices.iter().enumerate() {
        match d {
            Device::Resistor { a, b, g, .. } => {
                stamp_conductance(&mut m, net.node_vars[*a], net.node_vars[*b], *g);
            }
            Device::Capacitor { a, b, c, .. } => {
                let vp = volt(net, &st.x, *a) - volt(net, &st.x, *b);
                let (g, ieq) = cap_companion(*c, h, method, vp, st.cap_i[idx]);
                stamp_conductance(&mut m, net.node_vars[*a], net.node_vars[*b], g);
                if let Some(i) = net.node_vars[*a] {
                    m.rhs(i, ieq);
                }
                if let Some(i) = net.node_vars[*b] {
                    m.rhs(i, -ieq);
                }
            }
            Device::Inductor {
                a,
                b,
                l,
                branch,
                i_sat,
                l_sat,
                ..
            } => {
                let ip = st.x[*branch];
                let vp = st.ind_v[idx];
                let l_inst = match (i_sat, l_sat) {
                    (Some(isat), Some(lsat)) if *isat > 0.0 => {
                        let r = ip.abs() / *isat;
                        let r4 = r * r * r * r;
                        *lsat + (*l - *lsat) / (1.0 + r4)
                    }
                    _ => *l,
                };
                let (leff, rhs) = ind_branch_terms(l_inst, h, method, ip, vp);
                if let Some(i) = net.node_vars[*a] {
                    m.add(i, *branch, 1.0);
                    m.add(*branch, i, 1.0);
                }
                if let Some(i) = net.node_vars[*b] {
                    m.add(i, *branch, -1.0);
                    m.add(*branch, i, -1.0);
                }
                m.add(*branch, *branch, -leff);
                m.rhs(*branch, rhs);
            }
            Device::Vsource {
                a,
                b,
                branch,
                waveform,
                ..
            } => {
                let value = waveform.eval(t_eval);
                if let Some(i) = net.node_vars[*a] {
                    m.add(i, *branch, 1.0);
                    m.add(*branch, i, 1.0);
                }
                if let Some(i) = net.node_vars[*b] {
                    m.add(i, *branch, -1.0);
                    m.add(*branch, i, -1.0);
                }
                m.rhs(*branch, value);
            }
            Device::Isource { a, b, waveform, .. } => {
                let value = waveform.eval(t_eval);
                if let Some(i) = net.node_vars[*a] {
                    m.rhs(i, -value);
                }
                if let Some(i) = net.node_vars[*b] {
                    m.rhs(i, value);
                }
            }
            Device::Vcvs {
                cp,
                cn,
                a,
                b,
                gain,
                branch,
                ..
            } => {
                if let Some(i) = net.node_vars[*a] {
                    m.add(i, *branch, 1.0);
                    m.add(*branch, i, 1.0);
                }
                if let Some(i) = net.node_vars[*b] {
                    m.add(i, *branch, -1.0);
                    m.add(*branch, i, -1.0);
                }
                if let Some(i) = net.node_vars[*cp] {
                    m.add(*branch, i, -*gain);
                }
                if let Some(i) = net.node_vars[*cn] {
                    m.add(*branch, i, *gain);
                }
            }
            Device::Vccs {
                cp, cn, a, b, gain, ..
            } => {
                if let Some(ra) = net.node_vars[*a] {
                    if let Some(ccp) = net.node_vars[*cp] {
                        m.add(ra, ccp, *gain);
                    }
                    if let Some(ccn) = net.node_vars[*cn] {
                        m.add(ra, ccn, -*gain);
                    }
                }
                if let Some(rb) = net.node_vars[*b] {
                    if let Some(ccp) = net.node_vars[*cp] {
                        m.add(rb, ccp, -*gain);
                    }
                    if let Some(ccn) = net.node_vars[*cn] {
                        m.add(rb, ccn, *gain);
                    }
                }
            }
            Device::Diode {
                anode,
                cathode,
                vf,
                ron,
                roff,
                ..
            } => {
                let goff = 1.0 / *roff;
                stamp_conductance(&mut m, net.node_vars[*anode], net.node_vars[*cathode], goff);
                if st.diode_on[idx] {
                    let gon = 1.0 / *ron;
                    stamp_conductance(&mut m, net.node_vars[*anode], net.node_vars[*cathode], gon);
                    let i_rhs = gon * *vf;
                    if let Some(i) = net.node_vars[*anode] {
                        m.rhs(i, i_rhs);
                    }
                    if let Some(i) = net.node_vars[*cathode] {
                        m.rhs(i, -i_rhs);
                    }
                }
            }
            Device::PwlSwitch {
                a, b, r_on, r_off, ..
            } => {
                let g = if st.switch_on[idx] {
                    1.0 / r_on
                } else {
                    1.0 / r_off
                };
                stamp_conductance(&mut m, net.node_vars[*a], net.node_vars[*b], g);
            }
            Device::IdealTransformer {
                p1,
                n1,
                p2,
                n2,
                n_ratio,
                branch,
                ..
            } => {
                // Ideal 1 : n_ratio transformer:
                // KCL: I1 = -n*I2 into p1 (out of n1), I2 into p2 (out of n2)
                // KVL: (Vp2 - Vn2) - n*(Vp1 - Vn1) = 0
                if let Some(i) = net.node_vars[*p1] {
                    m.add(i, *branch, -*n_ratio);
                    m.add(*branch, i, -*n_ratio);
                }
                if let Some(i) = net.node_vars[*n1] {
                    m.add(i, *branch, *n_ratio);
                    m.add(*branch, i, *n_ratio);
                }
                if let Some(i) = net.node_vars[*p2] {
                    m.add(i, *branch, 1.0);
                    m.add(*branch, i, 1.0);
                }
                if let Some(i) = net.node_vars[*n2] {
                    m.add(i, *branch, -1.0);
                    m.add(*branch, i, -1.0);
                }
            }
        }
    }
    m.solve()
}

fn commit_step(net: &Netlist, st: &mut State, xnew: &[f64], t_new: f64, h: f64, method: IntegrationMethod) {
    for (idx, d) in net.devices.iter().enumerate() {
        if let Device::Capacitor { a, b, c, .. } = d {
            let v0 = volt(net, &st.x, *a) - volt(net, &st.x, *b);
            let v1 = volt(net, xnew, *a) - volt(net, xnew, *b);
            st.cap_i[idx] = cap_current(*c, h, method, v1, v0, st.cap_i[idx]);
        }
    }
    for (idx, d) in net.devices.iter().enumerate() {
        if let Device::Inductor { a, b, .. } = d {
            st.ind_v[idx] = volt(net, xnew, *a) - volt(net, xnew, *b);
        }
    }
    let iy_new = next_integrator_y(net, st, xnew, t_new, h, method);
    let cx_new = next_comp_x(net, st, xnew, t_new, h, method);
    st.integrator_y = iy_new;
    st.comp_x = cx_new;
    st.x = xnew.to_vec();
    st.t = t_new;
    if net
        .controls
        .iter()
        .any(|c| matches!(c, ControlBlock::SrLatch { .. } | ControlBlock::Deadtime { .. }))
    {
        sync_signal_switches(net, st);
    }
}

fn diode_mode_feasible(net: &Netlist, x: &[f64], dis: &[usize], mode: &[bool]) -> bool {
    for (j, &i) in dis.iter().enumerate() {
        let on = mode.get(j).copied().unwrap_or(false);
        let g = diode_value(net, x, i, on);
        if !g.is_finite() {
            return false;
        }
        if on {
            if g < -1e-9 {
                return false;
            }
        } else if g > 1e-9 {
            return false;
        }
    }
    true
}

fn apply_diode_mode(st: &State, dis: &[usize], mode: &[bool]) -> State {
    let mut cand = st.clone();
    for (j, &i) in dis.iter().enumerate() {
        cand.diode_on[i] = mode.get(j).copied().unwrap_or(false);
    }
    cand
}

/// Complementary pivoting / mode iteration for diode counts too large to enumerate.
fn solve_lcp_iterative(
    net: &Netlist,
    st: &State,
    h_restart: f64,
    preferred: &[bool],
    stats: &mut SolveStats,
    dis: &[usize],
) -> Option<Vec<bool>> {
    let k = dis.len();
    let mut mode: Vec<bool> = (0..k)
        .map(|j| preferred.get(j).copied().unwrap_or(false))
        .collect();
    let max_iter = (8 * k).clamp(16, 256);
    let mut seen: Vec<Vec<bool>> = Vec::new();
    for _ in 0..max_iter {
        if seen.iter().any(|m| m == &mode) {
            return None;
        }
        seen.push(mode.clone());
        let cand = apply_diode_mode(st, dis, &mode);
        stats.total_mode_pivots += 1;
        stats.max_mode_pivots = stats.max_mode_pivots.max(1);
        let Some(x) = solve_linear(net, &cand, h_restart, IntegrationMethod::BackwardEuler) else {
            return None;
        };
        if diode_mode_feasible(net, &x, dis, &mode) {
            return Some(mode);
        }
        let mut flipped = false;
        for (j, &i) in dis.iter().enumerate() {
            let on = mode[j];
            let g = diode_value(net, &x, i, on);
            if on && g < -1e-9 {
                mode[j] = false;
                flipped = true;
            } else if !on && g > 1e-9 {
                mode[j] = true;
                flipped = true;
            }
        }
        if !flipped {
            return None;
        }
    }
    None
}

/// LCP at a discrete event point: enumerate active sets over the small diode count (k<=16)
/// on the event-after first-step BE companion network (h_restart); never assemble at h=0.
/// Larger diode counts use complementary mode iteration instead of `1 << k` (which panics
/// for k >= 64 and explodes well before that).
pub fn solve_lcp_modes(
    net: &Netlist,
    st: &State,
    h_restart: f64,
    preferred: &[bool],
    stats: &mut SolveStats,
) -> Option<Vec<bool>> {
    let dis = net.diode_indices();
    let k = dis.len();
    if k == 0 {
        return Some(Vec::new());
    }
    stats.lcp_calls += 1;
    if k > LCP_ENUM_MAX_DIODES {
        return solve_lcp_iterative(net, st, h_restart, preferred, stats, &dis);
    }
    let total = 1usize << k;
    let mut feasible: Vec<(usize, Vec<bool>)> = Vec::new();
    for mask in 0..total {
        let mode: Vec<bool> = (0..k).map(|j| ((mask >> j) & 1) == 1).collect();
        let cand = apply_diode_mode(st, &dis, &mode);
        let Some(x) = solve_linear(net, &cand, h_restart, IntegrationMethod::BackwardEuler) else {
            continue;
        };
        if diode_mode_feasible(net, &x, &dis, &mode) {
            let dist = (0..k)
                .filter(|&j| mode[j] != preferred.get(j).copied().unwrap_or(false))
                .count();
            feasible.push((dist, mode));
        }
    }
    stats.total_mode_pivots += total as u64;
    stats.max_mode_pivots = stats.max_mode_pivots.max(total as u32);
    feasible.sort_by_key(|(d, _)| *d);
    feasible.into_iter().next().map(|(_, m)| m)
}

fn bracket_cross_h(
    net: &Netlist,
    st: &State,
    dev: usize,
    on: bool,
    g0: f64,
    g1: f64,
    hstep: f64,
    method: IntegrationMethod,
) -> f64 {
    let mut lo = 0.0_f64;
    let mut hi = hstep;
    let mut glo = g0;
    let mut ghi = g1;
    let mut best = hstep;
    let mut bestabs = f64::INFINITY;
    for _ in 0..8 {
        let len = hi - lo;
        if len <= 1e-18 {
            break;
        }
        let denom = glo - ghi;
        let mut h = if denom.abs() > 0.0 {
            lo + len * glo / denom
        } else {
            lo + 0.5 * len
        };
        if !h.is_finite() || h <= lo + 0.05 * len || h >= hi - 0.05 * len {
            h = lo + 0.5 * len;
        }
        let Some(xh) = solve_linear(net, st, h, method) else {
            break;
        };
        let gh = diode_value(net, &xh, dev, on);
        if gh.abs() < bestabs {
            bestabs = gh.abs();
            best = h;
        }
        if gh.abs() <= 1e-14 {
            return h;
        }
        if (gh > 0.0) == (glo > 0.0) {
            lo = h;
            glo = gh;
        } else {
            hi = h;
            ghi = gh;
        }
    }
    if bestabs.is_finite() {
        best
    } else {
        lo + 0.5 * (hi - lo)
    }
}

fn comparator_gap_at(
    net: &Netlist,
    st: &State,
    bi: usize,
    high: bool,
    x: &[f64],
    t: f64,
    iy: &[f64],
    cx: &[[f64; 3]],
) -> f64 {
    if let ControlBlock::Comparator { inp, inn, hyst, .. } = &net.controls[bi] {
        let y = net.eval_signals_full(x, t, iy, &st.comp_high, &st.dt_in_high, &st.dt_edge_time, cx);
        let d = net.signal_ref_value(*inp, x, &y) - net.signal_ref_value(*inn, x, &y);
        let thr = if high { -*hyst * 0.5 } else { *hyst * 0.5 };
        d - thr
    } else {
        0.0
    }
}

fn bracket_comp_h(
    net: &Netlist,
    st: &State,
    bi: usize,
    high: bool,
    g0: f64,
    g1: f64,
    hstep: f64,
    method: IntegrationMethod,
) -> f64 {
    let mut lo = 0.0_f64;
    let mut hi = hstep;
    let mut glo = g0;
    let mut ghi = g1;
    let mut best = hstep;
    let mut bestabs = f64::INFINITY;
    for _ in 0..30 {
        let len = hi - lo;
        if len <= 1e-18 {
            break;
        }
        let denom = glo - ghi;
        let mut h = if denom.abs() > 0.0 {
            lo + len * glo / denom
        } else {
            lo + 0.5 * len
        };
        if !h.is_finite() || h <= lo + 0.05 * len || h >= hi - 0.05 * len {
            h = lo + 0.5 * len;
        }
        let xh = match solve_linear(net, st, h, method) {
            Some(x) => x,
            None => break,
        };
        let iy1 = next_integrator_y(net, st, &xh, st.t + h, h, method);
        let cx1 = next_comp_x(net, st, &xh, st.t + h, h, method);
        let gh = comparator_gap_at(net, st, bi, high, &xh, st.t + h, &iy1, &cx1);
        if gh.abs() < bestabs {
            bestabs = gh.abs();
            best = h;
        }
        if gh.abs() <= 1e-14 {
            return h;
        }
        if (gh > 0.0) == (glo > 0.0) {
            lo = h;
            glo = gh;
        } else {
            hi = h;
            ghi = gh;
        }
    }
    if bestabs.is_finite() {
        best
    } else {
        lo + 0.5 * (hi - lo)
    }
}

fn record_point(
    net: &Netlist,
    st: &State,
    x: &[f64],
    t: f64,
    vout_node: usize,
    il_branch: Option<usize>,
    vsrc_branch: Option<usize>,
    samples: &mut Vec<Sample>,
    power_samples: &mut Vec<PowerSample>,
    probe_series: &mut [Vec<f64>],
) {
    let vout = volt(net, x, vout_node);
    let il = il_branch.map(|b| x[b]).unwrap_or(0.0);
    let iin = vsrc_branch.map(|b| x[b]).unwrap_or(0.0);
    samples.push(Sample { t, vout, il, iin });

    let mut p_in = 0.0;
    let mut p_out = 0.0;
    let mut p_sw = 0.0;
    let mut p_diode = 0.0;
    let mut p_r_other = 0.0;
    for (idx, d) in net.devices.iter().enumerate() {
        match d {
            Device::Vsource { id, a, b, branch, .. } => {
                if !id.to_ascii_uppercase().contains("REF") {
                    let v = volt(net, x, *a) - volt(net, x, *b);
                    p_in += -v * x[*branch];
                }
            }
            Device::Resistor { id, a, b, g } => {
                let v = volt(net, x, *a) - volt(net, x, *b);
                let p = v * v * g;
                let is_parasitic = id.contains("__esr") || id.contains("__dcr");
                if !is_parasitic
                    && ((*a == vout_node && *b == net.ground) || (*b == vout_node && *a == net.ground))
                {
                    p_out += p;
                } else {
                    p_r_other += p;
                }
            }
            Device::Isource { a, b, waveform, .. } => {
                let v = volt(net, x, *a) - volt(net, x, *b);
                let p = v * waveform.eval(t);
                if *a == vout_node || *b == vout_node {
                    p_out += p;
                } else {
                    p_in += -p;
                }
            }
            Device::PwlSwitch { a, b, .. } => {
                let v = volt(net, x, *a) - volt(net, x, *b);
                let i = net.eval_device_current(idx, x, t, &st.diode_on, &st.switch_on, &st.cap_i);
                p_sw += (v * i).max(0.0);
            }
            Device::Diode { anode, cathode, .. } => {
                let v = volt(net, x, *anode) - volt(net, x, *cathode);
                let i = net.eval_device_current(idx, x, t, &st.diode_on, &st.switch_on, &st.cap_i);
                p_diode += (v * i).max(0.0);
            }
            _ => {}
        }
    }
    power_samples.push(PowerSample {
        t,
        p_in,
        p_out,
        p_sw,
        p_diode,
        p_r_other,
    });

    if !net.probes.is_empty() {
        let sig_vals = if net
            .probes
            .iter()
            .any(|p| matches!(p.target, ProbeTarget::SignalValue(_)))
        {
            Some(net.eval_signals_full(
                x,
                t,
                &st.integrator_y,
                &st.comp_high,
                &st.dt_in_high,
                &st.dt_edge_time,
                &st.comp_x,
            ))
        } else {
            None
        };
        for (pi, probe) in net.probes.iter().enumerate() {
            let val = match probe.target {
                ProbeTarget::NodeVoltage(n) => volt(net, x, n),
                ProbeTarget::DeviceCurrent(di) => {
                    net.eval_device_current(di, x, t, &st.diode_on, &st.switch_on, &st.cap_i)
                }
                ProbeTarget::SignalValue(si) => sig_vals
                    .as_ref()
                    .and_then(|v| v.get(si).copied())
                    .unwrap_or(f64::NAN),
            };
            probe_series[pi].push(val);
        }
    }
}

pub fn run_transient_from(
    net: &Netlist,
    st: State,
    t_end: f64,
    record_samples: bool,
) -> (TransientResult, State) {
    let (res, st_end, _) = run_transient_from_inner(net, st, t_end, record_samples, None);
    (res, st_end)
}

pub fn run_transient_until_trigger(
    net: &Netlist,
    st: State,
    t_end: f64,
    record_samples: bool,
    trigger: PopTrigger,
) -> (TransientResult, State, Option<f64>) {
    run_transient_from_inner(net, st, t_end, record_samples, Some(trigger))
}

fn run_transient_from_inner(
    net: &Netlist,
    mut st: State,
    t_end: f64,
    record_samples: bool,
    trigger: Option<PopTrigger>,
) -> (TransientResult, State, Option<f64>) {
    let t_start_run = st.t;
    let mut triggered_dt: Option<f64> = None;
    let opt = &net.options;
    let mut stats = SolveStats::default();
    let diagnostics: Vec<Diagnostic> = Vec::new();
    let mut events: Vec<EventRecord> = Vec::new();
    let mut samples: Vec<Sample> = Vec::new();
    let mut power_samples: Vec<PowerSample> = Vec::new();
    let mut sw_energy_events: Vec<(f64, f64)> = Vec::new();
    let has_dyn_sw = net.devices.iter().any(|d| {
        matches!(
            d,
            Device::PwlSwitch {
                t_rise,
                t_fall,
                c_oss,
                ..
            } if *t_rise > 0.0 || *t_fall > 0.0 || *c_oss > 0.0
        )
    });
    let probe_names: Vec<String> = net.probes.iter().map(|p| p.name.clone()).collect();
    let mut probe_series: Vec<Vec<f64>> = vec![Vec::new(); probe_names.len()];

    let vout_node = net.output_node_index();
    let il_branch = net
        .devices
        .iter()
        .find_map(|d| {
            if let Device::Inductor { id, branch, .. } = d {
                if !id.contains("__esl") {
                    Some(*branch)
                } else {
                    None
                }
            } else {
                None
            }
        })
        .or_else(|| {
            net.devices.iter().find_map(|d| {
                if let Device::Inductor { branch, .. } = d {
                    Some(*branch)
                } else {
                    None
                }
            })
        });
    let vsrc_branch = net
        .devices
        .iter()
        .find_map(|d| {
            if let Device::Vsource { id, branch, .. } = d {
                if !id.to_ascii_uppercase().contains("REF") {
                    Some(*branch)
                } else {
                    None
                }
            } else {
                None
            }
        })
        .or_else(|| {
            net.devices.iter().find_map(|d| {
                if let Device::Vsource { branch, .. } = d {
                    Some(*branch)
                } else {
                    None
                }
            })
        });
    let d = net.diode_indices();

    let pref: Vec<bool> = d.iter().map(|&i| st.diode_on[i]).collect();
    if let Some(m) = solve_lcp_modes(net, &st, opt.h_init.max(opt.h_min), &pref, &mut stats) {
        for (j, &i) in d.iter().enumerate() {
            st.diode_on[i] = m[j];
        }
    } else if d.len() > LCP_ENUM_MAX_DIODES {
        return abort_transient(
            stats,
            events,
            diagnostics,
            samples,
            probe_names,
            probe_series,
            st,
            "NUM-LCP-UNSUPPORTED",
            format!(
                "diode LCP failed for k={} (enumeration capped at {}; iterative mode search did not converge)",
                d.len(),
                LCP_ENUM_MAX_DIODES
            ),
        );
    }
    // Fill only unassigned (0.0) algebraic node voltages (e.g. internal __int_* parasitic nodes
    // or nodes behind series ESR/DCR resistors) while keeping explicitly initialized capacitor IC
    // nodes exact to machine precision.
    let mut x0_consistent = st.x.clone();
    let has_unassigned_node = (0..net.n_v).any(|i| x0_consistent[i] == 0.0);
    if has_unassigned_node && st.x.iter().any(|&v| v.abs() > 1e-12) {
        if let Some(xc) = solve_linear(net, &st, opt.h_min, IntegrationMethod::BackwardEuler) {
            for i in 0..net.n_v {
                if x0_consistent[i] == 0.0 {
                    x0_consistent[i] = xc[i];
                }
            }
        }
    }
    if record_samples {
        record_point(
            net,
            &st,
            &x0_consistent,
            st.t,
            vout_node,
            il_branch,
            vsrc_branch,
            &mut samples,
            &mut power_samples,
            &mut probe_series,
        );
    }

    if !opt.h_min.is_finite()
        || !opt.h_max.is_finite()
        || !opt.h_init.is_finite()
        || !(opt.h_min > 0.0)
        || opt.h_max < opt.h_min
        || !t_end.is_finite()
    {
        return abort_transient(
            stats,
            events,
            diagnostics,
            samples,
            probe_names,
            probe_series,
            st,
            "NUM-BAD-STEP",
            format!(
                "invalid transient step bounds: h_init={} h_min={} h_max={} t_end={}",
                opt.h_init, opt.h_min, opt.h_max, t_end
            ),
        );
    }

    let mut method = IntegrationMethod::BackwardEuler;
    // Automatically tighten max step when a high-frequency Type II/III Compensator is present
    // to prevent step-size beat aliasing across switching/comparator edges.
    let has_comp_block = net
        .controls
        .iter()
        .any(|c| matches!(c, ControlBlock::Compensator { order, .. } if *order >= 2));
    let h_max_eff = if has_comp_block {
        let mut lim = opt.h_max;
        if let Some(p) = net.switching_period() {
            lim = lim.min((p / 60.0).max(opt.h_min));
        }
        lim.max(opt.h_min)
    } else {
        opt.h_max
    };
    let mut h = safe_clamp(opt.h_init, opt.h_min, h_max_eff);
    let mut consecutive_rejects = 0u64;
    let diode_count = d.len();

    let cancellation = crate::cancellation::Token::current();
    while st.t < t_end {
        if stats.steps % 64 == 0 && cancellation.as_ref().is_some_and(|c| c.cancelled()) {
            return abort_transient(
                stats,
                events,
                diagnostics,
                samples,
                probe_names,
                probe_series,
                st,
                "NUM-CANCELLED",
                "Simulation cancelled".into(),
            );
        }
        if stats.steps > opt.max_steps {
            let t_now = st.t;
            return abort_transient(
                stats,
                events,
                diagnostics,
                samples,
                probe_names,
                probe_series,
                st,
                "NUM-MAX-STEPS",
                format!("MAX_STEPS {} exceeded at t={}", opt.max_steps, t_now),
            );
        }
        if stats.rejected_steps > opt.max_steps {
            let t_now = st.t;
            return abort_transient(
                stats,
                events,
                diagnostics,
                samples,
                probe_names,
                probe_series,
                st,
                "NUM-MAX-REJECTS",
                format!(
                    "rejected-step limit {} exceeded at t={} (likely a singular MNA matrix)",
                    opt.max_steps, t_now
                ),
            );
        }
        let rem_end = t_end - st.t;
        let mut edge = net.next_clock_edge_after(st.t).filter(|&te| te <= t_end + 1e-15);
        if let Some(dte) = next_deadtime_edge_after(net, &st, st.t).filter(|&te| te <= t_end + 1e-15) {
            edge = Some(edge.map_or(dte, |b| b.min(dte)));
        }
        let mut hstep = h.min(h_max_eff).min(rem_end);
        let mut reaches_edge = false;
        if let Some(te) = edge {
            let rem = te - st.t;
            if rem <= hstep + 1e-15 {
                hstep = rem;
                reaches_edge = true;
            }
        }
        let mut reaches_end = false;
        if hstep >= rem_end - 1e-15 {
            hstep = rem_end;
            reaches_end = true;
        }
        if hstep < opt.h_min && !reaches_edge && !reaches_end {
            hstep = opt.h_min;
        }

        let Some(xnew) = solve_linear(net, &st, hstep, method) else {
            stats.rejected_steps += 1;
            consecutive_rejects += 1;
            let at_floor = hstep <= opt.h_min * (1.0 + 1e-12) || h <= opt.h_min * (1.0 + 1e-12);
            if at_floor || consecutive_rejects >= MAX_CONSECUTIVE_REJECTS {
                let t_now = st.t;
                return abort_transient(
                    stats,
                    events,
                    diagnostics,
                    samples,
                    probe_names,
                    probe_series,
                    st,
                    "NUM-SINGULAR",
                    format!(
                        "linear solve failed at t={:.6e} with h={:.6e} after {} consecutive rejected steps (singular matrix from floating nodes or conflicting ideal sources)",
                        t_now, hstep, consecutive_rejects
                    ),
                );
            }
            h = (h * 0.25).max(opt.h_min);
            continue;
        };
        consecutive_rejects = 0;
        if xnew.iter().any(|v| !v.is_finite()) {
            stats.rejected_steps += 1;
            consecutive_rejects += 1;
            if consecutive_rejects >= MAX_CONSECUTIVE_REJECTS || hstep <= opt.h_min * (1.0 + 1e-12) {
                let t_now = st.t;
                return abort_transient(
                    stats,
                    events,
                    diagnostics,
                    samples,
                    probe_names,
                    probe_series,
                    st,
                    "NUM-NONFINITE",
                    format!("non-finite linear solution at t={:.6e} h={:.6e}", t_now, hstep),
                );
            }
            h = (h * 0.25).max(opt.h_min);
            continue;
        }

        // Embedded BE/TR difference on energy-storage states. Avoid algebraic
        // jumps at switching edges, which are handled by the event bracketer.
        let mut growth = 1.5;
        if let Some(tol) = opt
            .lte_rel_tol
            .filter(|_| method == IntegrationMethod::Trapezoidal && !reaches_edge)
        {
            if let Some(be) = solve_linear(net, &st, hstep, IntegrationMethod::BackwardEuler) {
                let mut error = 0.0_f64;
                for device in &net.devices {
                    let (a, b) = match device {
                        Device::Capacitor { a, b, .. } => (
                            volt(net, &xnew, *a) - volt(net, &xnew, *b),
                            volt(net, &be, *a) - volt(net, &be, *b),
                        ),
                        Device::Inductor { branch, .. } => (xnew[*branch], be[*branch]),
                        _ => continue,
                    };
                    error = error.max((a - b).abs() / (1e-8 + tol * a.abs().max(b.abs())));
                }
                growth = (0.9 / error.sqrt()).clamp(0.2, 1.5);
                if error > 1.0 && hstep > opt.h_min * 1.001 {
                    stats.rejected_steps += 1;
                    h = (hstep * growth).max(opt.h_min);
                    continue;
                }
            }
        }
        let mut best: Option<(f64, usize, bool, f64)> = None;
        for &i in &d {
            let on = st.diode_on[i];
            let g0 = diode_value(net, &st.x, i, on);
            let g1 = diode_value(net, &xnew, i, on);
            let v_eps = 1e-9_f64;
            let i_eps = 1e-9_f64;
            let hit = if on { g1 < -i_eps } else { g1 > v_eps };
            if hit {
                let hpart = if (g0 > 0.0) != (g1 > 0.0) && g0.abs() > 1e-9 {
                    bracket_cross_h(net, &st, i, on, g0, g1, hstep, method)
                } else {
                    opt.h_min
                };
                let tau = st.t + hpart;
                if best.map_or(true, |(bt, _, _, _)| tau < bt) {
                    best = Some((tau, i, !on, hpart));
                }
            }
        }

        let mut best_comp: Option<(f64, usize, bool, f64)> = None;
        let comps = net.comparator_indices();
        if !comps.is_empty() {
            let iy1 = next_integrator_y(net, &st, &xnew, st.t + hstep, hstep, method);
            let cx1 = next_comp_x(net, &st, &xnew, st.t + hstep, hstep, method);
            let sy0 = net.eval_signals_full(
                &st.x,
                st.t,
                &st.integrator_y,
                &st.comp_high,
                &st.dt_in_high,
                &st.dt_edge_time,
                &st.comp_x,
            );
            let sy1 = net.eval_signals_full(
                &xnew,
                st.t + hstep,
                &iy1,
                &st.comp_high,
                &st.dt_in_high,
                &st.dt_edge_time,
                &cx1,
            );
            for &bi in &comps {
                if let ControlBlock::Comparator { inp, inn, hyst, .. } = &net.controls[bi] {
                    let d0 =
                        net.signal_ref_value(*inp, &st.x, &sy0) - net.signal_ref_value(*inn, &st.x, &sy0);
                    let d1 =
                        net.signal_ref_value(*inp, &xnew, &sy1) - net.signal_ref_value(*inn, &xnew, &sy1);
                    let high = st.comp_high[bi];
                    let thr = if high { -*hyst * 0.5 } else { *hyst * 0.5 };
                    let g0 = d0 - thr;
                    let g1 = d1 - thr;
                    let crossed = if high {
                        g1 < 0.0 && g0 >= 0.0
                    } else {
                        g1 > 0.0 && g0 <= 0.0
                    };
                    // Recover zero-hysteresis comparators when bracket landing left g0 within 1e-5
                    // of the threshold on the opposite side and the signal then drives decisively away.
                    let near_zero_escape = if high {
                        g0 < 0.0 && g0 >= -1e-5 && g1 < -1e-5
                    } else {
                        g0 > 0.0 && g0 <= 1e-5 && g1 > 1e-5
                    };
                    if crossed || near_zero_escape {
                        let hpart = if crossed && g0.abs() > 1e-9 && (g0 > 0.0) != (g1 > 0.0) {
                            bracket_comp_h(net, &st, bi, high, g0, g1, hstep, method)
                        } else {
                            opt.h_min
                        };
                        let tau = st.t + hpart;
                        if best_comp.map_or(true, |(bt, _, _, _)| tau < bt) {
                            best_comp = Some((tau, bi, !high, hpart));
                        }
                    }
                }
            }
        }

        if let Some((_tc, bi, new_high, hpart)) = best_comp {
            if best.as_ref().map_or(true, |(bt, _, _, _)| _tc < *bt) {
                let tau = st.t + hpart;
                let xpart = solve_linear(net, &st, hpart, method).unwrap_or_else(|| xnew.clone());
                commit_step(net, &mut st, &xpart, tau, hpart, method);
                stats.steps += 1;
                if method == IntegrationMethod::BackwardEuler {
                    stats.be_steps += 1;
                } else {
                    stats.tr_steps += 1;
                }
                // Record tau- point BEFORE toggling comparator/switch/diode modes!
                if record_samples {
                    record_point(
                        net,
                        &st,
                        &st.x,
                        st.t,
                        vout_node,
                        il_branch,
                        vsrc_branch,
                        &mut samples,
                        &mut power_samples,
                        &mut probe_series,
                    );
                }
                let prev_sw = if has_dyn_sw {
                    Some(st.switch_on.clone())
                } else {
                    None
                };
                let prev_x = if has_dyn_sw { Some(st.x.clone()) } else { None };
                st.comp_high[bi] = new_high;
                sync_signal_switches(net, &mut st);
                let h_restart = safe_clamp(h_max_eff / 4.0, opt.h_min, h_max_eff);
                let before_diode = st.diode_on.clone();
                let pref: Vec<bool> = d.iter().map(|&i| st.diode_on[i]).collect();
                if let Some(m) = solve_lcp_modes(net, &st, h_restart, &pref, &mut stats) {
                    for (j, &i) in d.iter().enumerate() {
                        st.diode_on[i] = m[j];
                    }
                } else if diode_count > LCP_ENUM_MAX_DIODES {
                    return abort_transient(
                        stats,
                        events,
                        diagnostics,
                        samples,
                        probe_names,
                        probe_series,
                        st,
                        "NUM-LCP-UNSUPPORTED",
                        format!(
                            "diode LCP failed for k={} (enumeration capped at {}; iterative mode search did not converge)",
                            diode_count, LCP_ENUM_MAX_DIODES
                        ),
                    );
                }
                for &i in &d {
                    if before_diode[i] != st.diode_on[i] {
                        stats.diode_toggles += 1;
                    }
                }
                events.push(EventRecord {
                    time: tau,
                    kind: "comp".into(),
                    device: bi,
                    to_on: new_high,
                });
                stats.events += 1;
                method = IntegrationMethod::BackwardEuler;
                h = h_restart;
                let xp_opt = if record_samples || has_dyn_sw {
                    solve_linear(net, &st, opt.h_min, IntegrationMethod::BackwardEuler)
                } else {
                    None
                };
                if let (Some(psw), Some(px), Some(xp)) = (&prev_sw, &prev_x, &xp_opt) {
                    record_switch_transitions(net, psw, px, &st, xp, tau, &mut sw_energy_events);
                }
                if record_samples {
                    if let Some(xp) = xp_opt {
                        record_point(
                            net,
                            &st,
                            &xp,
                            tau,
                            vout_node,
                            il_branch,
                            vsrc_branch,
                            &mut samples,
                            &mut power_samples,
                            &mut probe_series,
                        );
                    }
                }
                if let Some(trig) = trigger {
                    if bi == trig.comp_idx && new_high == trig.to_on {
                        let dt = tau - t_start_run;
                        if dt >= trig.min_dt {
                            triggered_dt = Some(dt);
                            break;
                        }
                    }
                }
                continue;
            }
        }

        if let Some((_tau0, dev, new_on, hpart)) = best {
            let tau = st.t + hpart;
            let xpart = solve_linear(net, &st, hpart, method).unwrap_or_else(|| xnew.clone());
            commit_step(net, &mut st, &xpart, tau, hpart, method);
            stats.steps += 1;
            if method == IntegrationMethod::BackwardEuler {
                stats.be_steps += 1;
            } else {
                stats.tr_steps += 1;
            }
            // Record tau- point BEFORE toggling diode mode!
            if record_samples {
                record_point(
                    net,
                    &st,
                    &st.x,
                    st.t,
                    vout_node,
                    il_branch,
                    vsrc_branch,
                    &mut samples,
                    &mut power_samples,
                    &mut probe_series,
                );
            }

            let h_restart = safe_clamp(h_max_eff / 4.0, opt.h_min, h_max_eff);
            let before_diode = st.diode_on.clone();
            let mut pref: Vec<bool> = d.iter().map(|&i| st.diode_on[i]).collect();
            if let Some(j) = d.iter().position(|&i| i == dev) {
                pref[j] = new_on;
            }
            if let Some(m) = solve_lcp_modes(net, &st, h_restart, &pref, &mut stats) {
                for (j, &i) in d.iter().enumerate() {
                    st.diode_on[i] = m[j];
                }
            } else if diode_count > LCP_ENUM_MAX_DIODES {
                return abort_transient(
                    stats,
                    events,
                    diagnostics,
                    samples,
                    probe_names,
                    probe_series,
                    st,
                    "NUM-LCP-UNSUPPORTED",
                    format!(
                        "diode LCP failed for k={} (enumeration capped at {}; iterative mode search did not converge)",
                        diode_count, LCP_ENUM_MAX_DIODES
                    ),
                );
            }
            for &i in &d {
                if before_diode[i] != st.diode_on[i] {
                    stats.diode_toggles += 1;
                }
            }
            events.push(EventRecord {
                time: tau,
                kind: "diode".into(),
                device: dev,
                to_on: new_on,
            });
            stats.events += 1;
            method = IntegrationMethod::BackwardEuler;
            h = h_restart;
            continue;
        }

        let mut t_new = if reaches_edge { edge.unwrap() } else { st.t + hstep };
        if reaches_end {
            t_new = t_end;
        }
        commit_step(net, &mut st, &xnew, t_new, hstep, method);
        stats.steps += 1;
        if method == IntegrationMethod::BackwardEuler {
            stats.be_steps += 1;
        } else {
            stats.tr_steps += 1;
        }
        if record_samples {
            record_point(
                net,
                &st,
                &st.x,
                st.t,
                vout_node,
                il_branch,
                vsrc_branch,
                &mut samples,
                &mut power_samples,
                &mut probe_series,
            );
        }

        if reaches_edge {
            let te = t_new;
            let prev_sw = if has_dyn_sw {
                Some(st.switch_on.clone())
            } else {
                None
            };
            let prev_x = if has_dyn_sw { Some(st.x.clone()) } else { None };
            for (i, dd) in net.devices.iter().enumerate() {
                if let Device::PwlSwitch {
                    control: SwitchControlSpec::Clock(clock),
                    ..
                } = dd
                {
                    st.switch_on[i] = clock.is_on_after(te);
                }
            }
            refresh_comparators_after_edge(net, &mut st);
            let h_restart = safe_clamp(h_max_eff / 4.0, opt.h_min, h_max_eff);
            let before_diode = st.diode_on.clone();
            let pref: Vec<bool> = d.iter().map(|&i| st.diode_on[i]).collect();
            if let Some(m) = solve_lcp_modes(net, &st, h_restart, &pref, &mut stats) {
                for (j, &i) in d.iter().enumerate() {
                    st.diode_on[i] = m[j];
                }
            } else if diode_count > LCP_ENUM_MAX_DIODES {
                return abort_transient(
                    stats,
                    events,
                    diagnostics,
                    samples,
                    probe_names,
                    probe_series,
                    st,
                    "NUM-LCP-UNSUPPORTED",
                    format!(
                        "diode LCP failed for k={} (enumeration capped at {}; iterative mode search did not converge)",
                        diode_count, LCP_ENUM_MAX_DIODES
                    ),
                );
            }
            for &i in &d {
                if before_diode[i] != st.diode_on[i] {
                    stats.diode_toggles += 1;
                }
            }
            events.push(EventRecord {
                time: te,
                kind: "clock".into(),
                device: usize::MAX,
                to_on: false,
            });
            stats.events += 1;
            method = IntegrationMethod::BackwardEuler;
            h = h_restart;
            let xp_opt = if record_samples || has_dyn_sw {
                solve_linear(net, &st, opt.h_min, IntegrationMethod::BackwardEuler)
            } else {
                None
            };
            if let (Some(psw), Some(px), Some(xp)) = (&prev_sw, &prev_x, &xp_opt) {
                record_switch_transitions(net, psw, px, &st, xp, te, &mut sw_energy_events);
            }
            if record_samples {
                if let Some(xp) = xp_opt {
                    record_point(
                        net,
                        &st,
                        &xp,
                        te,
                        vout_node,
                        il_branch,
                        vsrc_branch,
                        &mut samples,
                        &mut power_samples,
                        &mut probe_series,
                    );
                }
            }
        } else {
            if method == IntegrationMethod::BackwardEuler {
                method = IntegrationMethod::Trapezoidal;
                h = (h * 2.0).min(h_max_eff);
            } else {
                h = (h * growth).clamp(opt.h_min, h_max_eff);
            }
        }
    }

    let period = net
        .switching_period()
        .or(triggered_dt)
        .or_else(|| detect_switching_period_from_parts(net, &events, &samples));
    let mut mets = metrics::compute_with_power(&samples, &power_samples, period, opt.metrics_window_cycles);
    if has_dyn_sw && !sw_energy_events.is_empty() && samples.len() >= 2 {
        let end = samples[samples.len() - 1].t;
        let first = samples[0].t;
        let win = period
            .map(|p| (p * opt.metrics_window_cycles as f64).min(end - first))
            .unwrap_or(end - first);
        let start = end - win;
        let dt_win = (end - start).max(1e-12);
        let e_tot: f64 = sw_energy_events
            .iter()
            .filter(|(t, _)| *t >= start - 1e-15 && *t <= end + 1e-15)
            .map(|(_, e)| *e)
            .sum();
        let p_sw_dyn = (e_tot / dt_win).max(0.0);
        if p_sw_dyn > 0.0 {
            mets.loss_breakdown.switch_sw_w = p_sw_dyn;
            mets.p_loss_w += p_sw_dyn;
            if mets.efficiency_valid {
                let p_in_eff = mets.p_in_w + p_sw_dyn;
                if p_in_eff > 1e-12 {
                    mets.efficiency_pct = (mets.p_out_w / p_in_eff * 100.0).clamp(0.0, 100.0);
                }
            }
        }
    }
    (
        TransientResult {
            converged: diagnostics.is_empty(),
            metrics: mets,
            stats,
            events,
            diagnostics,
            samples,
            probe_names,
            probe_series,
        },
        st,
        triggered_dt,
    )
}

/// Detect the primary self-oscillating switching trigger comparator and natural switching period
/// from comparator rising-edge events (used by both Triggered POP and transient window slicing).
pub fn detect_primary_trigger(net: &Netlist, events: &[EventRecord]) -> Option<(usize, f64)> {
    use std::collections::BTreeMap;
    let mut by_comp: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
    for ev in events {
        if ev.kind == "comp" && ev.to_on {
            by_comp.entry(ev.device).or_default().push(ev.time);
        }
    }
    // Prefer a comparator whose output directly drives an SrLatch.set (e.g. CMP_FB in ACOT/COT)
    // or drives a PwlSwitch directly; tie-break by clean steady-state edge count.
    let mut best: Option<(i32, usize, f64)> = None;
    for (bi, times) in by_comp {
        if times.len() < 4 {
            continue;
        }
        let start = times.len() / 2;
        let tail = &times[start..];
        let mut dts: Vec<f64> = tail
            .windows(2)
            .map(|w| w[1] - w[0])
            .filter(|&dt| dt.is_finite() && dt > 1e-10)
            .collect();
        if dts.len() < 2 {
            continue;
        }
        dts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let med = dts[dts.len() / 2];
        if !(med > 1e-10) {
            continue;
        }
        let comp_out = match net.controls.get(bi) {
            Some(ControlBlock::Comparator { out, .. }) => Some(*out),
            _ => None,
        };
        let mut score = 0i32;
        if let Some(sig) = comp_out {
            // Driving SrLatch.set is the canonical turn-on trigger in COT/ACOT
            if net.controls.iter().any(|c| {
                matches!(c, ControlBlock::SrLatch { set: crate::netlist::SignalRef::Signal(s), .. } if *s == sig)
            }) {
                score += 100;
            }
            // Directly driving a PwlSwitch
            if net.devices.iter().any(|d| {
                matches!(
                    d,
                    Device::PwlSwitch {
                        control: SwitchControlSpec::Signal {
                            source: crate::netlist::SignalRef::Signal(signal),
                            ..
                        },
                        ..
                    } if *signal == sig
                )
            }) {
                score += 50;
            }
        }
        // Prefer lower jitter
        let spread = (dts[dts.len() - 1] - dts[0]) / med;
        if spread < 0.05 {
            score += 20;
        }
        score += (times.len().min(30)) as i32;
        if best.map_or(true, |(bs, _, _)| score > bs) {
            best = Some((score, bi, med));
        }
    }
    best.map(|(_, bi, per)| (bi, per))
}

pub fn detect_switching_period_from_parts(
    net: &Netlist,
    events: &[EventRecord],
    samples: &[Sample],
) -> Option<f64> {
    if let Some((_, per)) = detect_primary_trigger(net, events) {
        return Some(per);
    }
    // Fallback: midpoint rising-edge crossings of inductor current i(L) in the last 50% of samples
    if samples.len() < 20 {
        return None;
    }
    let tail = &samples[samples.len() / 2..];
    let mut imin = f64::INFINITY;
    let mut imax = f64::NEG_INFINITY;
    for s in tail {
        imin = imin.min(s.il);
        imax = imax.max(s.il);
    }
    if !(imax - imin > 1e-6) {
        return None;
    }
    let mid = 0.5 * (imin + imax);
    let mut crossings = Vec::new();
    for w in tail.windows(2) {
        if w[0].il <= mid && w[1].il > mid && w[1].t > w[0].t {
            let frac = (mid - w[0].il) / (w[1].il - w[0].il);
            crossings.push(w[0].t + frac * (w[1].t - w[0].t));
        }
    }
    if crossings.len() < 3 {
        return None;
    }
    let mut dts: Vec<f64> = crossings
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|&dt| dt.is_finite() && dt > 1e-10)
        .collect();
    if dts.is_empty() {
        return None;
    }
    dts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some(dts[dts.len() / 2])
}

pub fn detect_switching_period(net: &Netlist, res: &TransientResult) -> Option<f64> {
    net.switching_period()
        .or_else(|| detect_switching_period_from_parts(net, &res.events, &res.samples))
}

fn record_switch_transitions(
    net: &Netlist,
    prev_sw: &[bool],
    prev_x: &[f64],
    st_after: &State,
    post_x: &[f64],
    t: f64,
    out: &mut Vec<(f64, f64)>,
) {
    for (idx, d) in net.devices.iter().enumerate() {
        if let Device::PwlSwitch {
            a,
            b,
            t_rise,
            t_fall,
            c_oss,
            ..
        } = d
        {
            if *t_rise <= 0.0 && *t_fall <= 0.0 && *c_oss <= 0.0 {
                continue;
            }
            let was_on = prev_sw.get(idx).copied().unwrap_or(false);
            let now_on = st_after.switch_on.get(idx).copied().unwrap_or(false);
            if was_on == now_on {
                continue;
            }
            let e_sw = if !was_on && now_on {
                // Turn-on: switching overlap + Coss discharge loss
                let v_off = (volt(net, prev_x, *a) - volt(net, prev_x, *b)).abs();
                let i_on = net
                    .eval_device_current(
                        idx,
                        post_x,
                        t,
                        &st_after.diode_on,
                        &st_after.switch_on,
                        &st_after.cap_i,
                    )
                    .abs();
                0.5 * v_off * i_on * *t_rise + 0.5 * *c_oss * v_off * v_off
            } else {
                // Turn-off: switching overlap loss
                let i_on = net
                    .eval_device_current(idx, prev_x, t, &st_after.diode_on, prev_sw, &st_after.cap_i)
                    .abs();
                let v_off = (volt(net, post_x, *a) - volt(net, post_x, *b)).abs();
                0.5 * v_off * i_on * *t_fall
            };
            if e_sw.is_finite() && e_sw > 0.0 {
                out.push((t, e_sw));
            }
        }
    }
}

pub fn run_transient(net: &Netlist) -> TransientResult {
    run_transient_from(net, initial_state(net), net.options.t_end, true).0
}
