//! Event-driven PWL transient solver (M1-b/M1-c).

use crate::integrate::{cap_companion, cap_current, ind_branch_terms};
use crate::metrics::{self, Metrics, Sample};
use crate::mna::{stamp_conductance, MnaSystem};
use crate::netlist::{Device, IntegrationMethod, Netlist};
use velopwl_ir::Diagnostic;

#[derive(Clone, Debug)]
pub struct State {
    pub t: f64,
    pub x: Vec<f64>,
    pub diode_on: Vec<bool>,
    pub switch_on: Vec<bool>,
    pub cap_i: Vec<f64>,
    pub ind_v: Vec<f64>,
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
}

fn volt(net: &Netlist, x: &[f64], n: usize) -> f64 {
    net.node_voltage(x, n)
}

fn initial_state(net: &Netlist) -> State {
    let mut x = vec![0.0; net.n_x];
    for d in &net.devices {
        if let Device::Inductor { ic, branch, .. } = d {
            x[*branch] = *ic;
        }
    }
    let mut switch_on = vec![false; net.devices.len()];
    for (i, d) in net.devices.iter().enumerate() {
        if let Device::PwlSwitch { clock, .. } = d {
            switch_on[i] = clock.is_on_after(net.options.t_start);
        }
    }
    State {
        t: net.options.t_start,
        x,
        diode_on: vec![false; net.devices.len()],
        switch_on,
        cap_i: vec![0.0; net.devices.len()],
        ind_v: vec![0.0; net.devices.len()],
    }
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
            Device::Inductor { a, b, l, branch, .. } => {
                let ip = st.x[*branch];
                let vp = st.ind_v[idx];
                let (leff, rhs) = ind_branch_terms(*l, h, method, ip, vp);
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
                a, b, branch, value, ..
            } => {
                if let Some(i) = net.node_vars[*a] {
                    m.add(i, *branch, 1.0);
                    m.add(*branch, i, 1.0);
                }
                if let Some(i) = net.node_vars[*b] {
                    m.add(i, *branch, -1.0);
                    m.add(*branch, i, -1.0);
                }
                m.rhs(*branch, *value);
            }
            Device::Isource { a, b, value, .. } => {
                if let Some(i) = net.node_vars[*a] {
                    m.rhs(i, -value);
                }
                if let Some(i) = net.node_vars[*b] {
                    m.rhs(i, *value);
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
    st.x = xnew.to_vec();
    st.t = t_new;
}

/// LCP at a discrete event point: enumerate active sets over the small diode count (k<=16)
/// on the event-after first-step BE companion network (h_restart); never assemble at h=0.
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
    let total = 1usize << k;
    let mut feasible: Vec<(usize, Vec<bool>)> = Vec::new();
    for mask in 0..total {
        let mut cand = st.clone();
        for (j, &i) in dis.iter().enumerate() {
            cand.diode_on[i] = ((mask >> j) & 1) == 1;
        }
        let Some(x) = solve_linear(net, &cand, h_restart, IntegrationMethod::BackwardEuler) else {
            continue;
        };
        let mut ok = true;
        for (j, &i) in dis.iter().enumerate() {
            let on = ((mask >> j) & 1) == 1;
            let g = diode_value(net, &x, i, on);
            if on {
                if g < -1e-9 {
                    ok = false;
                }
            } else {
                if g > 1e-9 {
                    ok = false;
                }
            }
        }
        if ok {
            let dist = (0..k)
                .filter(|&j| (((mask >> j) & 1) == 1) != preferred.get(j).copied().unwrap_or(false))
                .count();
            feasible.push((dist, dis.iter().map(|&i| cand.diode_on[i]).collect()));
        }
    }
    stats.total_mode_pivots += total as u64;
    stats.max_mode_pivots = stats.max_mode_pivots.max(total as u32);
    feasible.sort_by_key(|(d, _)| *d);
    feasible.into_iter().next().map(|(_, m)| m)
}

pub fn run_transient(net: &Netlist) -> TransientResult {
    let opt = &net.options;
    let mut stats = SolveStats::default();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut events: Vec<EventRecord> = Vec::new();
    let mut samples: Vec<Sample> = Vec::new();
    let mut st = initial_state(net);

    let vout_node = net
        .node_names
        .iter()
        .position(|n| n == "vout")
        .unwrap_or(net.node_names.len() - 1);
    let il_branch = net
        .devices
        .iter()
        .find_map(|d| {
            if let Device::Inductor { branch, .. } = d {
                Some(*branch)
            } else {
                None
            }
        })
        .unwrap_or(0);
    let vsrc_branch = net
        .devices
        .iter()
        .find_map(|d| {
            if let Device::Vsource { branch, .. } = d {
                Some(*branch)
            } else {
                None
            }
        })
        .unwrap_or(0);
    let d = net.diode_indices();

    let pref: Vec<bool> = d.iter().map(|&i| st.diode_on[i]).collect();
    if let Some(m) = solve_lcp_modes(net, &st, opt.h_init.max(opt.h_min), &pref, &mut stats) {
        for (j, &i) in d.iter().enumerate() {
            st.diode_on[i] = m[j];
        }
    }
    samples.push(Sample {
        t: st.t,
        vout: volt(net, &st.x, vout_node),
        il: st.x[il_branch],
        iin: st.x[vsrc_branch],
    });

    let mut method = IntegrationMethod::BackwardEuler;
    let mut h = opt.h_init.clamp(opt.h_min, opt.h_max);

    while st.t < opt.t_end - 0.5 * opt.h_min {
        if stats.steps > opt.max_steps {
            diagnostics.push(Diagnostic::error(
                "NUM-MAX-STEPS",
                format!("MAX_STEPS {} exceeded at t={}", opt.max_steps, st.t),
            ));
            return TransientResult {
                converged: false,
                metrics: Metrics::default(),
                stats,
                events,
                diagnostics,
                samples,
            };
        }
        let edge = net.next_clock_edge_after(st.t);
        let mut hstep = h.min(opt.h_max);
        let mut reaches_edge = false;
        if let Some(te) = edge {
            let rem = te - st.t;
            if rem <= hstep + 1e-15 {
                hstep = rem;
                reaches_edge = true;
            }
        }
        if hstep < opt.h_min {
            hstep = opt.h_min;
        }

        let Some(xnew) = solve_linear(net, &st, hstep, method) else {
            stats.rejected_steps += 1;
            h = (h * 0.25).max(opt.h_min);
            continue;
        };

        let mut best: Option<(f64, usize, bool)> = None;
        for &i in &d {
            let on = st.diode_on[i];
            let g0 = diode_value(net, &st.x, i, on);
            let g1 = diode_value(net, &xnew, i, on);
            let v_eps = 1e-9_f64;
            let i_eps = 1e-9_f64;
            let hit = if on {
                g0 > i_eps && g1 < -i_eps
            } else {
                g0 < -v_eps && g1 > v_eps
            };
            if hit {
                let frac = (g0 / (g0 - g1)).clamp(0.0, 1.0);
                let tau = st.t + hstep * frac;
                if best.map_or(true, |(bt, _, _)| tau < bt) {
                    best = Some((tau, i, !on));
                }
            }
        }

        if let Some((tau0, dev, new_on)) = best {
            let on_before = st.diode_on[dev];
            let g0 = diode_value(net, &st.x, dev, on_before);
            let mut hpart = (tau0 - st.t).max(opt.h_min);
            for _ in 0..3 {
                let xp = solve_linear(net, &st, hpart, method).unwrap_or_else(|| xnew.clone());
                let gp = diode_value(net, &xp, dev, on_before);
                if g0 == gp {
                    break;
                }
                let hnext = hpart * g0 / (g0 - gp);
                if !(hnext > 0.0 && hnext < hstep + 1e-18) {
                    break;
                }
                if (hnext - hpart).abs() < 1e-18 {
                    break;
                }
                hpart = hnext;
            }
            let tau = st.t + hpart;
            let xpart = solve_linear(net, &st, hpart, method).unwrap_or_else(|| xnew.clone());
            commit_step(net, &mut st, &xpart, tau, hpart, method);
            stats.steps += 1;
            if method == IntegrationMethod::BackwardEuler {
                stats.be_steps += 1;
            } else {
                stats.tr_steps += 1;
            }

            let h_restart = (opt.h_max / 4.0).clamp(opt.h_min, opt.h_max);
            let before_diode = st.diode_on.clone();
            let mut pref: Vec<bool> = d.iter().map(|&i| st.diode_on[i]).collect();
            if let Some(j) = d.iter().position(|&i| i == dev) {
                pref[j] = new_on;
            }
            if let Some(m) = solve_lcp_modes(net, &st, h_restart, &pref, &mut stats) {
                for (j, &i) in d.iter().enumerate() {
                    st.diode_on[i] = m[j];
                }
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
            samples.push(Sample {
                t: st.t,
                vout: volt(net, &st.x, vout_node),
                il: st.x[il_branch],
                iin: st.x[vsrc_branch],
            });
            continue;
        }

        let t_new = if reaches_edge { edge.unwrap() } else { st.t + hstep };
        commit_step(net, &mut st, &xnew, t_new, hstep, method);
        stats.steps += 1;
        if method == IntegrationMethod::BackwardEuler {
            stats.be_steps += 1;
        } else {
            stats.tr_steps += 1;
        }
        samples.push(Sample {
            t: st.t,
            vout: volt(net, &st.x, vout_node),
            il: st.x[il_branch],
            iin: st.x[vsrc_branch],
        });

        if reaches_edge {
            let te = t_new;
            for (i, dd) in net.devices.iter().enumerate() {
                if let Device::PwlSwitch { clock, .. } = dd {
                    st.switch_on[i] = clock.is_on_after(te);
                }
            }
            let h_restart = (opt.h_max / 4.0).clamp(opt.h_min, opt.h_max);
            let before_diode = st.diode_on.clone();
            let pref: Vec<bool> = d.iter().map(|&i| st.diode_on[i]).collect();
            if let Some(m) = solve_lcp_modes(net, &st, h_restart, &pref, &mut stats) {
                for (j, &i) in d.iter().enumerate() {
                    st.diode_on[i] = m[j];
                }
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
        } else {
            if method == IntegrationMethod::BackwardEuler {
                method = IntegrationMethod::Trapezoidal;
                h = (h * 2.0).min(opt.h_max);
            } else {
                h = (h * 1.5).min(opt.h_max);
            }
        }
    }

    let period = net.switching_period();
    let mets = metrics::compute(&samples, period, opt.metrics_window_cycles);
    TransientResult {
        converged: diagnostics.is_empty(),
        metrics: mets,
        stats,
        events,
        diagnostics,
        samples,
    }
}
