//! M2-a: POP (periodic operating point) solver by shooting + damped Newton.

use crate::metrics::{Metrics, Sample};
use crate::mna::MnaSystem;
use crate::netlist::{ControlBlock, Device, Netlist};
use crate::transient::{initial_state, run_transient_from, State};
use std::time::Instant;
use velopwl_ir::Diagnostic;

#[derive(Clone, Debug)]
pub struct PopOptions {
    pub tol: f64,
    pub rel_tol: f64,
    pub max_iter: u32,
    pub warmup_cycles: u32,
}

impl Default for PopOptions {
    fn default() -> Self {
        Self {
            tol: 1e-7,
            rel_tol: 1e-6,
            max_iter: 30,
            warmup_cycles: 4,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PopResult {
    pub converged: bool,
    pub iterations: u32,
    pub residual_norm: f64,
    pub steady_state_vec: Vec<f64>,
    pub steady_state: State,
    pub monodromy_phi: Vec<Vec<f64>>,
    pub one_cycle_samples: Vec<Sample>,
    pub one_cycle_probe_names: Vec<String>,
    pub one_cycle_probe_series: Vec<Vec<f64>>,
    pub one_cycle_events: Vec<crate::transient::EventRecord>,
    pub one_cycle_diode_toggles: u64,
    pub metrics: Metrics,
    pub diagnostics: Vec<Diagnostic>,
    pub warmup_cycles: u32,
    pub elapsed_ms: f64,
}

#[derive(Clone, Copy, Debug)]
pub enum StateSlot {
    Capacitor(usize),
    Inductor(usize),
    Integrator(usize),
    Compensator(usize, usize),
}

/// Deterministic state-vector layout: scan net.devices in order, append each
/// Capacitor voltage and each Inductor current, then control Integrator & Compensator states.
pub fn state_layout(net: &Netlist) -> Vec<StateSlot> {
    let mut v = Vec::new();
    for (i, d) in net.devices.iter().enumerate() {
        match d {
            Device::Capacitor { .. } => v.push(StateSlot::Capacitor(i)),
            Device::Inductor { .. } => v.push(StateSlot::Inductor(i)),
            _ => {}
        }
    }
    for (i, c) in net.controls.iter().enumerate() {
        match c {
            ControlBlock::Integrator { .. } => v.push(StateSlot::Integrator(i)),
            ControlBlock::Compensator { order, .. } => {
                let n_st = (*order as usize).clamp(1, 3);
                for k in 0..n_st {
                    v.push(StateSlot::Compensator(i, k));
                }
            }
            _ => {}
        }
    }
    v
}

pub fn state_dim(net: &Netlist) -> usize {
    state_layout(net).len()
}

pub fn state_labels(net: &Netlist) -> Vec<String> {
    state_layout(net)
        .iter()
        .map(|s| match s {
            StateSlot::Capacitor(i) => format!("vC:{}", net.devices[*i].id()),
            StateSlot::Inductor(i) => format!("iL:{}", net.devices[*i].id()),
            StateSlot::Integrator(i) => format!("yInt:{}", net.controls[*i].id()),
            StateSlot::Compensator(i, k) => format!("xComp{}:{}", k, net.controls[*i].id()),
        })
        .collect()
}

/// Extract dynamic state vector in deterministic layout order.
pub fn vec_from_state(net: &Netlist, st: &State) -> Vec<f64> {
    let mut out = Vec::new();
    for s in state_layout(net) {
        match s {
            StateSlot::Capacitor(i) => {
                if let Device::Capacitor { a, b, .. } = &net.devices[i] {
                    out.push(net.node_voltage(&st.x, *a) - net.node_voltage(&st.x, *b));
                }
            }
            StateSlot::Inductor(i) => {
                if let Device::Inductor { branch, .. } = &net.devices[i] {
                    out.push(st.x[*branch]);
                }
            }
            StateSlot::Integrator(i) => out.push(st.integrator_y.get(i).copied().unwrap_or(0.0)),
            StateSlot::Compensator(i, k) => out.push(st.comp_x.get(i).map(|a| a[k]).unwrap_or(0.0)),
        }
    }
    out
}

fn set_cap_voltages(net: &Netlist, x: &mut [f64], x_vec: &[f64]) {
    let slots = state_layout(net);
    let nn = net.node_names.len();
    let mut pot: Vec<Option<f64>> = vec![None; nn];
    pot[net.ground] = Some(0.0);
    let mut caps: Vec<(usize, usize, f64)> = Vec::new();
    for (k, s) in slots.iter().enumerate() {
        if let StateSlot::Capacitor(i) = s {
            if let Device::Capacitor { a, b, .. } = &net.devices[*i] {
                caps.push((*a, *b, x_vec[k]));
            }
        }
    }
    for _ in 0..(caps.len() + 2) * 2 {
        for &(a, b, vc) in &caps {
            match (pot[a], pot[b]) {
                (Some(va), None) => pot[b] = Some(va - vc),
                (None, Some(vb)) => pot[a] = Some(vb + vc),
                (None, None) => {
                    pot[a] = Some(0.0);
                    pot[b] = Some(-vc);
                }
                _ => {}
            }
        }
    }
    for i in 0..nn {
        if i != net.ground {
            if let Some(vi) = pot[i] {
                if let Some(v) = net.node_vars[i] {
                    x[v] = vi;
                }
            }
        }
    }
}

/// Build a State at time t0 whose dynamic states equal x_vec
/// ([all capacitor voltages, all inductor currents] in net.devices order).
pub fn state_from_vec(net: &Netlist, x_vec: &[f64], t0: f64) -> State {
    let mut st = initial_state(net);
    st.t = t0;
    st.x = vec![0.0; net.n_x];
    set_cap_voltages(net, &mut st.x, x_vec);
    for (k, s) in state_layout(net).iter().enumerate() {
        match s {
            StateSlot::Inductor(i) => {
                if let Device::Inductor { branch, .. } = &net.devices[*i] {
                    st.x[*branch] = x_vec[k];
                }
            }
            StateSlot::Integrator(i) => {
                st.integrator_y[*i] = x_vec[k];
            }
            StateSlot::Compensator(i, slot) => {
                st.comp_x[*i][*slot] = x_vec[k];
            }
            _ => {}
        }
    }
    for (i, d) in net.devices.iter().enumerate() {
        if let Device::Diode { .. } = d {
            st.diode_on[i] = false;
        }
    }
    crate::transient::initialize_control_state(net, &mut st);
    st
}

/// One-period Poincare map P(x) = vec_from_state(run_transient_from(x, t0+T)).
pub fn poincare_map(net: &Netlist, x_vec: &[f64], t0: f64) -> Option<Vec<f64>> {
    let period = net.switching_period()?;
    let st = state_from_vec(net, x_vec, t0);
    let (res, st_end) = run_transient_from(net, st, t0 + period, false);
    if !res.converged {
        return None;
    }
    Some(vec_from_state(net, &st_end))
}

fn inf_norm(v: &[f64]) -> f64 {
    v.iter().fold(0.0_f64, |a, b| a.max(b.abs()))
}

fn residual(net: &Netlist, x: &[f64], t0: f64) -> Option<Vec<f64>> {
    let p = poincare_map(net, x, t0)?;
    Some(p.iter().zip(x).map(|(a, b)| a - b).collect())
}

fn monodromy(net: &Netlist, x: &[f64], t0: f64) -> Option<Vec<Vec<f64>>> {
    let ns = x.len();
    let mut phi = vec![vec![0.0; ns]; ns];
    for j in 0..ns {
        let eps = (1.0e-6 * x[j].abs()).max(1.0e-6);
        let mut xp = x.to_vec();
        xp[j] += eps;
        let mut xm = x.to_vec();
        xm[j] -= eps;
        let pp = poincare_map(net, &xp, t0)?;
        let pm = poincare_map(net, &xm, t0)?;
        for i in 0..ns {
            phi[i][j] = (pp[i] - pm[i]) / (2.0 * eps);
        }
    }
    Some(phi)
}

fn solve_dense(a: &Vec<Vec<f64>>, b: &Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    let mut m = MnaSystem::new(n);
    for i in 0..n {
        for j in 0..n {
            m.add(i, j, a[i][j]);
        }
        m.z[i] = b[i];
    }
    m.solve()
}

pub fn solve_pop(net: &Netlist) -> PopResult {
    solve_pop_with(net, &PopOptions::default())
}

pub fn solve_pop_with(net: &Netlist, opt: &PopOptions) -> PopResult {
    let start = Instant::now();
    let period = match net.switching_period() {
        Some(p) => p,
        None => {
            return PopResult {
                converged: false,
                iterations: 0,
                residual_norm: f64::NAN,
                steady_state_vec: vec![],
                steady_state: initial_state(net),
                monodromy_phi: vec![],
                one_cycle_samples: vec![],
                one_cycle_probe_names: vec![],
                one_cycle_probe_series: vec![],
                one_cycle_events: vec![],
                one_cycle_diode_toggles: 0,
                metrics: Metrics::default(),
                diagnostics: vec![Diagnostic::error("POP-NO-CLOCK", "no PwlSwitch clock period")],
                warmup_cycles: 0,
                elapsed_ms: 0.0,
            };
        }
    };
    let t0 = net.options.t_start;
    let ns = state_dim(net);
    let mut x = vec![0.0; ns];
    let mut diagnostics = Vec::new();
    let mut warmup_used = 0u32;
    for _ in 0..opt.warmup_cycles {
        if let Some(y) = poincare_map(net, &x, t0) {
            x = y;
            warmup_used += 1;
        }
    }

    let mut iterations = 0u32;
    let mut phi = vec![vec![0.0; ns]; ns];
    let mut residual_norm = f64::INFINITY;
    let mut converged = false;

    loop {
        let Some(f) = residual(net, &x, t0) else {
            break;
        };
        let nrm = inf_norm(&f);
        residual_norm = nrm;
        if std::env::var("POP_TRACE").is_ok() {
            eprintln!("POPTRACE it={} nrm={:.3e} x={:?}", iterations, nrm, x);
        }
        let xscale = x.iter().fold(1.0_f64, |a, b| a.max(b.abs()));
        if nrm <= opt.tol && nrm / xscale <= opt.rel_tol {
            converged = true;
            break;
        }
        if iterations >= opt.max_iter {
            break;
        }

        let Some(p) = monodromy(net, &x, t0) else {
            break;
        };
        phi = p.clone();
        let mut jmat = vec![vec![0.0; ns]; ns];
        for i in 0..ns {
            for j in 0..ns {
                jmat[i][j] = phi[i][j] - if i == j { 1.0 } else { 0.0 };
            }
        }
        let rhs: Vec<f64> = f.iter().map(|v| -v).collect();
        let Some(delta) = solve_dense(&jmat, &rhs) else {
            // singular Jacobian: free-run a few cycles and retry Newton
            for _ in 0..3 {
                if let Some(y) = poincare_map(net, &x, t0) {
                    x = y;
                    warmup_used += 1;
                }
            }
            iterations += 1;
            continue;
        };
        let mut accepted = false;
        let mut accepted_alpha = 0.0_f64;
        for alpha in [1.0_f64, 0.5, 0.25, 0.125, 0.0625, 0.03125, 0.015625, 0.0078125] {
            let xt: Vec<f64> = x.iter().zip(&delta).map(|(a, d)| a + alpha * d).collect();
            if let Some(fnew) = residual(net, &xt, t0) {
                if inf_norm(&fnew) < nrm {
                    x = xt;
                    accepted = true;
                    accepted_alpha = alpha;
                    break;
                }
            }
        }
        iterations += 1;
        if std::env::var("POP_TRACE").is_ok() {
            eprintln!(
                "POPTRACE step it={} accepted={} alpha={}",
                iterations, accepted, accepted_alpha
            );
        }
        if !accepted {
            for _ in 0..3 {
                if let Some(y) = poincare_map(net, &x, t0) {
                    x = y;
                    warmup_used += 1;
                }
            }
        }
    }

    // refresh residual / phi at final x
    if let Some(f) = residual(net, &x, t0) {
        residual_norm = inf_norm(&f);
    }
    if let Some(p) = monodromy(net, &x, t0) {
        phi = p;
    }

    let st_ss = state_from_vec(net, &x, t0);
    let (last, _) = run_transient_from(net, state_from_vec(net, &x, t0), t0 + period, true);
    let metrics = last.metrics.clone();
    let one_cycle_samples = last.samples.clone();
    let one_cycle_probe_names = last.probe_names.clone();
    let one_cycle_probe_series = last.probe_series.clone();
    let one_cycle_events = last.events.clone();
    let one_cycle_diode_toggles = last.stats.diode_toggles;

    if !converged {
        diagnostics.push(Diagnostic::error(
            "POP-NOT-CONVERGED",
            format!("POP did not converge: residual={residual_norm:e}, iterations={iterations}"),
        ));
    }
    PopResult {
        converged,
        iterations,
        residual_norm,
        steady_state_vec: x,
        steady_state: st_ss,
        monodromy_phi: phi,
        one_cycle_samples,
        one_cycle_probe_names,
        one_cycle_probe_series,
        one_cycle_events,
        one_cycle_diode_toggles,
        metrics,
        diagnostics,
        warmup_cycles: warmup_used,
        elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
    }
}
