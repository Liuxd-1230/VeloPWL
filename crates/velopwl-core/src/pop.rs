//! M2-a: POP (periodic operating point) solver by shooting + damped Newton.

use crate::metrics::{Metrics, Sample};
use crate::mna::MnaSystem;
use crate::netlist::{ControlBlock, Device, Netlist};
use crate::transient::{
    detect_primary_trigger, initial_state, run_transient_from, run_transient_until_trigger, PopTrigger, State,
};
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
    pub period: Option<f64>,
    pub triggered: bool,
    pub trigger: Option<PopTrigger>,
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

/// Build a State at time t0 whose dynamic states equal x_vec while preserving the exact
/// discrete trigger-entry mode (comparator/latch/switch states) of a Poincare section template.
pub fn state_from_vec_like(net: &Netlist, x_vec: &[f64], template: &State, t0: f64) -> State {
    let mut st = State {
        t: t0,
        x: vec![0.0; net.n_x],
        diode_on: template.diode_on.clone(),
        switch_on: template.switch_on.clone(),
        cap_i: vec![0.0; net.devices.len()],
        ind_v: vec![0.0; net.devices.len()],
        integrator_y: vec![0.0; net.controls.len()],
        comp_high: template.comp_high.clone(),
        dt_in_high: template.dt_in_high.clone(),
        dt_edge_time: template
            .dt_edge_time
            .iter()
            .map(|edge| t0 + (edge - template.t))
            .collect(),
        comp_x: vec![[0.0; 3]; net.controls.len()],
    };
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
    // Sync algebraic node voltages (vout, vref, vin behind ESR/Vsource) so step-0 comparator
    // evaluations see true physical potentials instead of 0.0 V.
    if let Some(xc) = crate::transient::solve_linear(
        net,
        &st,
        net.options.h_min,
        crate::netlist::IntegrationMethod::BackwardEuler,
    ) {
        for i in 0..net.n_v {
            if st.x[i] == 0.0 {
                st.x[i] = xc[i];
            }
        }
    }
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
    let y = vec_from_state(net, &st_end);
    if !all_finite(&y) {
        return None;
    }
    Some(y)
}

/// Infinity-norm that refuses to hide NaN/Inf. `f64::max` drops NaN, so an
/// all-NaN residual would otherwise evaluate to 0 and look converged.
fn inf_norm(v: &[f64]) -> f64 {
    let mut n = 0.0_f64;
    for &b in v {
        if !b.is_finite() {
            return f64::INFINITY;
        }
        n = n.max(b.abs());
    }
    n
}

fn finite_scale(v: &[f64]) -> f64 {
    let mut n = 1.0_f64;
    for &b in v {
        if !b.is_finite() {
            return f64::INFINITY;
        }
        n = n.max(b.abs());
    }
    n
}

fn all_finite(v: &[f64]) -> bool {
    v.iter().all(|x| x.is_finite())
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

/// Solve (Phi - I) dx = -residual and backtrack. The trigger map returns
/// its measured period alongside the residual, the fixed-time map returns ().
fn newton_step<T>(
    x: &[f64],
    f: &[f64],
    phi: &[Vec<f64>],
    trials: i32,
    evaluate: impl Fn(&[f64]) -> Option<(Vec<f64>, T)>,
) -> Option<(Vec<f64>, f64, T)> {
    let mut system = MnaSystem::new(x.len());
    for (i, row) in phi.iter().enumerate() {
        for (j, value) in row.iter().enumerate() {
            system.add(i, j, value - if i == j { 1.0 } else { 0.0 });
        }
        system.z[i] = -f[i];
    }
    let delta = system.solve()?;
    let norm = inf_norm(f);
    for k in 0..trials {
        let alpha = 0.5_f64.powi(k);
        let candidate: Vec<_> = x.iter().zip(&delta).map(|(a, d)| a + alpha * d).collect();
        if let Some((residual, extra)) = evaluate(&candidate) {
            if inf_norm(&residual) < norm {
                return Some((candidate, alpha, extra));
            }
        }
    }
    None
}

pub fn solve_pop(net: &Netlist) -> PopResult {
    solve_pop_with(net, &PopOptions::default())
}

fn poincare_map_triggered(
    net: &Netlist,
    x_vec: &[f64],
    template: &State,
    trig: PopTrigger,
    max_dt: f64,
) -> Option<(Vec<f64>, f64, State)> {
    let st = state_from_vec_like(net, x_vec, template, 0.0);
    let (res, st_end, dt_opt) = run_transient_until_trigger(net, st, max_dt, false, trig);
    if !res.converged {
        return None;
    }
    let dt = dt_opt?;
    let y = vec_from_state(net, &st_end);
    if !all_finite(&y) || !dt.is_finite() {
        return None;
    }
    Some((y, dt, st_end))
}

fn monodromy_triggered(
    net: &Netlist,
    x: &[f64],
    template: &State,
    trig: PopTrigger,
    max_dt: f64,
) -> Option<Vec<Vec<f64>>> {
    let ns = x.len();
    let mut phi = vec![vec![0.0; ns]; ns];
    for j in 0..ns {
        let eps = (1.0e-5 * x[j].abs()).max(1.0e-5);
        let mut xp = x.to_vec();
        xp[j] += eps;
        let mut xm = x.to_vec();
        xm[j] -= eps;
        let (pp, _, _) = poincare_map_triggered(net, &xp, template, trig, max_dt)?;
        let (pm, _, _) = poincare_map_triggered(net, &xm, template, trig, max_dt)?;
        for i in 0..ns {
            phi[i][j] = (pp[i] - pm[i]) / (2.0 * eps);
        }
    }
    Some(phi)
}

fn solve_triggered_pop(net: &Netlist, opt: &PopOptions, start: Instant) -> PopResult {
    let empty_fail = |code: &str, msg: String| PopResult {
        converged: false,
        iterations: 0,
        residual_norm: f64::NAN,
        period: None,
        triggered: true,
        trigger: None,
        steady_state_vec: vec![],
        steady_state: initial_state(net),
        monodromy_phi: vec![],
        one_cycle_samples: vec![],
        one_cycle_probe_names: vec![],
        one_cycle_probe_series: vec![],
        one_cycle_events: vec![],
        one_cycle_diode_toggles: 0,
        metrics: Metrics::default(),
        diagnostics: vec![Diagnostic::error(code, msg)],
        warmup_cycles: 0,
        elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
    };

    if net.comparator_indices().is_empty() {
        return empty_fail(
            "POP-NO-CLOCK",
            "no PwlSwitch clock period or trigger comparator".into(),
        );
    }

    // Fast warm-up transient to settle onto the self-oscillating limit cycle and detect trigger
    let mut warm_net = net.clone();
    if warm_net.options.h_max > 25e-9 {
        warm_net.options.h_max = 25e-9;
    }
    let mut detected: Option<(usize, f64, State)> = None;
    let mut last_warm_diag = String::new();
    for t_warm in [
        net.options.t_end.clamp(80e-6, 250e-6),
        net.options.t_end.clamp(400e-6, 1.5e-3),
    ] {
        let est_steps = ((t_warm / warm_net.options.h_max).ceil() as u64)
            .saturating_mul(6)
            .saturating_add(50_000);
        warm_net.options.max_steps = warm_net.options.max_steps.max(est_steps);
        let (wres, wend) = run_transient_from(&warm_net, initial_state(&warm_net), t_warm, false);
        let comp_edges = wres.events.iter().filter(|e| e.kind == "comp" && e.to_on).count();
        last_warm_diag = format!(
            "t_warm={t_warm:.2e} converged={} steps={} events={} comp_rising={}",
            wres.converged,
            wres.stats.steps,
            wres.events.len(),
            comp_edges
        );
        if std::env::var("POP_TRACE").is_ok() {
            eprintln!("TRIG_WARM: {last_warm_diag}");
        }
        if wres.converged {
            if let Some((bi, t_est)) = detect_primary_trigger(&warm_net, &wres.events) {
                if std::env::var("POP_TRACE").is_ok() {
                    eprintln!(
                        "TRIG_DETECT: comp_idx={bi} t_est={t_est:.3e} f_est={:.1}Hz",
                        1.0 / t_est
                    );
                }
                detected = Some((bi, t_est, wend));
                break;
            }
        }
    }
    let Some((comp_idx, t_est, warm_end)) = detected else {
        return empty_fail(
            "POP-NO-CLOCK",
            format!("no fixed clock and no periodic self-oscillating trigger detected ({last_warm_diag})"),
        );
    };

    // Capture a clean trigger-entry state right on a fresh rising edge of `comp_idx`
    let cap_trig = PopTrigger {
        comp_idx,
        to_on: true,
        min_dt: 0.0,
    };
    let cap_end = warm_end.t + (3.5 * t_est).max(1e-6);
    let (_, mut template_st, cap_dt) = run_transient_until_trigger(net, warm_end, cap_end, false, cap_trig);
    if std::env::var("POP_TRACE").is_ok() {
        eprintln!(
            "TRIG_CAP: cap_dt={:?} x0={:?}",
            cap_dt,
            vec_from_state(net, &template_st)
        );
    }
    if cap_dt.is_none() {
        return empty_fail(
            "POP-TRIGGER-MISS",
            "failed to lock onto self-oscillating trigger edge".into(),
        );
    }

    let trig = PopTrigger {
        comp_idx,
        to_on: true,
        min_dt: (0.2 * t_est).max(net.options.h_min * 10.0),
    };
    let max_dt = (4.0 * t_est).max(2e-6);
    let ns = state_dim(net);
    let mut x = vec_from_state(net, &template_st);
    let mut t_period = t_est;
    let mut warmup_used = 0u32;

    // A few triggered free-run cycles to land tightly on the Poincare section
    for _ in 0..opt.warmup_cycles.min(6) {
        if let Some((y, dt, st_next)) = poincare_map_triggered(net, &x, &template_st, trig, max_dt) {
            x = y;
            t_period = dt;
            template_st = st_next;
            warmup_used += 1;
        }
    }

    let mut iterations = 0u32;
    let mut phi = vec![vec![0.0; ns]; ns];
    let mut residual_norm = f64::INFINITY;
    let mut converged = false;

    loop {
        let Some((p_x, dt, st_next)) = poincare_map_triggered(net, &x, &template_st, trig, max_dt) else {
            break;
        };
        t_period = dt;
        let f: Vec<f64> = p_x.iter().zip(&x).map(|(a, b)| a - b).collect();
        let nrm = inf_norm(&f);
        residual_norm = nrm;
        let xscale = finite_scale(&x);
        if nrm.is_finite() && nrm <= opt.tol && nrm / xscale <= opt.rel_tol {
            template_st = st_next;
            converged = true;
            break;
        }
        if !nrm.is_finite() {
            break;
        }
        if iterations >= opt.max_iter {
            break;
        }

        let Some(p) = monodromy_triggered(net, &x, &template_st, trig, max_dt) else {
            // Fall back to triggered free-run contraction
            x = p_x;
            template_st = st_next;
            warmup_used += 1;
            iterations += 1;
            continue;
        };
        phi = p;
        let step = newton_step(&x, &f, &phi, 5, |xt| {
            let (pt, period, _) = poincare_map_triggered(net, xt, &template_st, trig, max_dt)?;
            Some((pt.iter().zip(xt).map(|(a, b)| a - b).collect(), period))
        });
        iterations += 1;
        if let Some((next, _, period)) = step {
            x = next;
            t_period = period;
        } else {
            x = p_x;
            template_st = st_next;
            warmup_used += 1;
        }
    }

    if let Some((p_x, dt, _)) = poincare_map_triggered(net, &x, &template_st, trig, max_dt) {
        t_period = dt;
        let f: Vec<f64> = p_x.iter().zip(&x).map(|(a, b)| a - b).collect();
        residual_norm = inf_norm(&f);
    }
    if !residual_norm.is_finite() {
        converged = false;
    }
    if let Some(p) = monodromy_triggered(net, &x, &template_st, trig, max_dt) {
        phi = p;
    }

    let st_ss = state_from_vec_like(net, &x, &template_st, 0.0);
    let (last, _, dt_final) = run_transient_until_trigger(
        net,
        state_from_vec_like(net, &x, &template_st, 0.0),
        max_dt,
        true,
        trig,
    );
    if let Some(dtf) = dt_final {
        t_period = dtf;
    }
    let mut diagnostics = Vec::new();
    if !converged {
        diagnostics.push(Diagnostic::error(
            "POP-NOT-CONVERGED",
            format!("Triggered POP did not converge: residual={residual_norm:e}, iterations={iterations}"),
        ));
    }

    PopResult {
        converged,
        iterations,
        residual_norm,
        period: Some(t_period),
        triggered: true,
        trigger: Some(trig),
        steady_state_vec: x,
        steady_state: st_ss,
        monodromy_phi: phi,
        one_cycle_samples: last.samples,
        one_cycle_probe_names: last.probe_names,
        one_cycle_probe_series: last.probe_series,
        one_cycle_events: last.events,
        one_cycle_diode_toggles: last.stats.diode_toggles,
        metrics: last.metrics,
        diagnostics,
        warmup_cycles: warmup_used,
        elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
    }
}

pub fn solve_pop_with(net: &Netlist, opt: &PopOptions) -> PopResult {
    let start = Instant::now();
    let period = match net.switching_period() {
        Some(p) => p,
        None => return solve_triggered_pop(net, opt, start),
    };
    let t0 = net.options.t_start;
    let ns = state_dim(net);
    let mut x = vec![0.0; ns];
    let mut diagnostics = Vec::new();
    let mut warmup_used = 0u32;
    // A cold, zeroed compensator can leave Newton trapped on the saturated
    // branch. Advance the physical ICs continuously before sampling the map.
    // Bound this extra work for high-frequency designs and skip it for open loops.
    if opt.warmup_cycles > 0
        && net
            .controls
            .iter()
            .any(|c| matches!(c, ControlBlock::Compensator { .. }))
    {
        let cycles = (1.28e-3 / period).round().clamp(8.0, 256.0) as u32;
        let (tr, end) = run_transient_from(net, initial_state(net), t0 + f64::from(cycles) * period, false);
        if tr.converged {
            x = vec_from_state(net, &end);
            warmup_used = cycles;
        }
    }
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
        let xscale = finite_scale(&x);
        if nrm.is_finite() && nrm <= opt.tol && nrm / xscale <= opt.rel_tol {
            converged = true;
            break;
        }
        if !nrm.is_finite() {
            break;
        }
        if iterations >= opt.max_iter {
            break;
        }

        let Some(p) = monodromy(net, &x, t0) else {
            break;
        };
        phi = p;
        let step = newton_step(&x, &f, &phi, 8, |xt| Some((residual(net, xt, t0)?, ())));
        let accepted = step.is_some();
        let mut accepted_alpha = 0.0;
        if let Some((next, alpha, ())) = step {
            x = next;
            accepted_alpha = alpha;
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
    if !residual_norm.is_finite() {
        converged = false;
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
        period: Some(period),
        triggered: false,
        trigger: None,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inf_norm_rejects_nan_and_inf_instead_of_reporting_zero() {
        assert_eq!(inf_norm(&[0.0, -2.5, 1.0]), 2.5);
        assert!(inf_norm(&[f64::NAN, f64::NAN, f64::NAN]).is_infinite());
        assert!(inf_norm(&[1.0, f64::NAN]).is_infinite());
        assert!(inf_norm(&[f64::INFINITY]).is_infinite());
        assert!(inf_norm(&[f64::NEG_INFINITY, 0.0]).is_infinite());
        // The old f64::max fold treated an all-NaN residual as 0.0 (false convergence).
        let dropped = [f64::NAN, f64::NAN].iter().fold(0.0_f64, |a, b| a.max(b.abs()));
        assert_eq!(dropped, 0.0);
        assert!(!inf_norm(&[f64::NAN, f64::NAN]).is_finite());
    }
}
