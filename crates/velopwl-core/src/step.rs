//! M10: Zero-startup POP-seeded Load Step & Line Step large-signal transient verification engine.

use crate::netlist::Netlist;
use crate::pop::{solve_pop_with, PopOptions};
use crate::transient::run_transient_from;
use serde::{Deserialize, Serialize};
use std::time::Instant;
use velopwl_ir::{CircuitIR, Element, NumExpr, Waveform};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StepResponseRequest {
    /// "load" (parallel pulsed current sink on output node) or "line" (input Vsource voltage step)
    #[serde(default = "default_step_kind")]
    pub step_kind: String,
    /// Step magnitude: +A (additional load current) for "load", or +V (Vin delta) for "line"
    #[serde(default = "default_step_delta")]
    pub step_delta: f64,
    /// Pre-step steady-state baseline window (seconds)
    #[serde(default = "default_pre_time")]
    pub pre_time_s: f64,
    /// Step hold duration before returning to baseline (seconds)
    #[serde(default = "default_pulse_width")]
    pub pulse_width_s: f64,
    /// Post-step recovery observation window (seconds)
    #[serde(default = "default_post_time")]
    pub post_time_s: f64,
    /// Rise/fall edge duration of the step (seconds)
    #[serde(default = "default_edge_time")]
    pub edge_time_s: f64,
    /// Settling tolerance band in percent of baseline Vout (default 1.0%)
    #[serde(default = "default_settle_band_pct")]
    pub settle_band_pct: f64,
    /// Max waveform points returned (peak-preserving downsample)
    #[serde(default = "default_max_points")]
    pub max_points: usize,
}

fn default_step_kind() -> String {
    "load".into()
}
fn default_step_delta() -> f64 {
    1.0
}
fn default_pre_time() -> f64 {
    50e-6
}
fn default_pulse_width() -> f64 {
    300e-6
}
fn default_post_time() -> f64 {
    300e-6
}
fn default_edge_time() -> f64 {
    1e-6
}
fn default_settle_band_pct() -> f64 {
    1.0
}
fn default_max_points() -> usize {
    2400
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StepWaveform {
    pub t: Vec<f64>,
    pub vout: Vec<f64>,
    pub il: Vec<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StepResponseResult {
    pub converged: bool,
    pub step_kind: String,
    pub step_delta: f64,
    pub target_name: String,
    pub elapsed_ms: f64,
    pub vout_pre_v: f64,
    pub vout_settled_step_v: f64,
    pub undershoot_v: f64,
    pub undershoot_pct: f64,
    pub overshoot_v: f64,
    pub overshoot_pct: f64,
    pub settle_time_s: Option<f64>,
    pub recovery_overshoot_v: f64,
    pub recovery_undershoot_v: f64,
    pub recovery_settle_time_s: Option<f64>,
    pub il_peak_a: f64,
    pub il_min_a: f64,
    pub waveform: StepWaveform,
}

fn avg_in_window(t: &[f64], y: &[f64], t0: f64, t1: f64) -> Option<f64> {
    let mut area = 0.0_f64;
    let mut span = 0.0_f64;
    for i in 0..t.len().saturating_sub(1) {
        let start = t[i].max(t0);
        let end = t[i + 1].min(t1);
        if end <= start {
            continue;
        }
        let interpolate = |time: f64| {
            let fraction = (time - t[i]) / (t[i + 1] - t[i]);
            y[i] + fraction * (y[i + 1] - y[i])
        };
        area += 0.5 * (interpolate(start) + interpolate(end)) * (end - start);
        span += end - start;
    }
    if span > 0.0 {
        Some(area / span)
    } else {
        None
    }
}

fn calc_settle_time(
    t: &[f64],
    y: &[f64],
    t_edge: f64,
    t_end: f64,
    v_target: f64,
    band_v: f64,
    dwell: f64,
) -> Option<f64> {
    // Only a sample inside the band can establish recovery after an excursion.
    let mut settled = None;
    let mut outside = false;
    let mut last = t_edge;
    for (&time, &value) in t.iter().zip(y) {
        if time < t_edge || time > t_end {
            continue;
        }
        last = time;
        if !value.is_finite() || (value - v_target).abs() > band_v {
            outside = true;
            settled = None;
        } else if settled.is_none() {
            settled = Some(if outside { time - t_edge } else { 0.0 });
        }
    }
    // A partial final ripple cycle is insufficient evidence of recovery.
    settled.filter(|delay| last - t_edge - delay >= dwell)
}

fn peak_downsample_step(samples: &[crate::metrics::Sample], max_points: usize) -> StepWaveform {
    let n = samples.len();
    if max_points == 0 || n <= max_points {
        return StepWaveform {
            t: samples.iter().map(|s| s.t).collect(),
            vout: samples.iter().map(|s| s.vout).collect(),
            il: samples.iter().map(|s| s.il).collect(),
        };
    }
    let buckets = (max_points / 4).max(1);
    let bs = ((n + buckets - 1) / buckets).max(1);
    let mut idx = Vec::with_capacity(max_points + 4);
    for b in (0..n).step_by(bs) {
        let end = (b + bs).min(n);
        let mut vmin = b;
        let mut vmax = b;
        let mut imin = b;
        let mut imax = b;
        for i in b..end {
            if samples[i].vout < samples[vmin].vout {
                vmin = i;
            }
            if samples[i].vout > samples[vmax].vout {
                vmax = i;
            }
            if samples[i].il < samples[imin].il {
                imin = i;
            }
            if samples[i].il > samples[imax].il {
                imax = i;
            }
        }
        for k in [vmin, vmax, imin, imax] {
            idx.push(k);
        }
    }
    idx.sort_unstable();
    idx.dedup();
    StepWaveform {
        t: idx.iter().map(|&i| samples[i].t).collect(),
        vout: idx.iter().map(|&i| samples[i].vout).collect(),
        il: idx.iter().map(|&i| samples[i].il).collect(),
    }
}

pub fn run_step_response(
    base_ir: &CircuitIR,
    req: &StepResponseRequest,
) -> Result<StepResponseResult, String> {
    if !req.step_delta.is_finite()
        || req.step_delta == 0.0
        || !(5e-6..=10e-3).contains(&req.pre_time_s)
        || !(20e-6..=50e-3).contains(&req.pulse_width_s)
        || !(20e-6..=50e-3).contains(&req.post_time_s)
        || !(1e-9..=req.pulse_width_s * 0.25).contains(&req.edge_time_s)
        || !(0.1..=10.0).contains(&req.settle_band_pct)
    {
        return Err("阶跃参数越界，请检查幅值、脉宽、边沿与容差带".into());
    }
    let t_wall = Instant::now();
    let base_net = Netlist::from_ir(base_ir)?;
    let mut pop = solve_pop_with(&base_net, &PopOptions::default());
    if !pop.converged {
        let relaxed = PopOptions {
            tol: 5.0e-3,
            rel_tol: 1.0e-3,
            max_iter: 40,
            ..PopOptions::default()
        };
        let q = solve_pop_with(&base_net, &relaxed);
        if q.converged {
            pop = q;
        }
    }
    if !pop.converged {
        return Err(format!(
            "POP steady state did not converge (residual={:.3e}); stabilize circuit before running step response",
            pop.residual_norm
        ));
    }

    let pre = req.pre_time_s;
    let width = req.pulse_width_s;
    let post = req.post_time_s;
    let edge = req.edge_time_s;
    // Pulse width is the plateau duration. Recovery starts at the falling edge.
    let t_step_end = pre + edge + width;
    let total_t = t_step_end + edge + post;
    let kind = req.step_kind.trim().to_ascii_lowercase();

    if !matches!(kind.as_str(), "line" | "load") {
        return Err("阶跃类型必须为 load 或 line".into());
    }
    let mut step_ir = base_ir.clone();
    let gnd = step_ir.ground.clone();
    let out_node = base_net
        .node_names
        .get(base_net.output_node_index())
        .cloned()
        .unwrap_or_else(|| "vout".into());

    let target_name: String;
    if kind == "line" {
        let mut found = None;
        for e in &mut step_ir.elements {
            if let Element::Vsource { id, waveform, .. } = e {
                let up = id.to_ascii_uppercase();
                if up.contains("REF") || up.contains("CLK") || up.contains("PWM") {
                    continue;
                }
                if let Waveform::Dc { value } = waveform {
                    let v0 = crate::netlist::eval(value, &step_ir.parameters)?;
                    *waveform = Waveform::Pulse {
                        v1: v0,
                        v2: v0 + req.step_delta,
                        delay: pre,
                        rise: edge,
                        fall: edge,
                        width,
                        period: NumExpr::Number(total_t * 4.0),
                    };
                    found = Some(id.clone());
                    break;
                }
            }
        }
        target_name = found.ok_or_else(|| "no DC input Vsource found for line step".to_string())?;
    } else {
        // Default: parallel pulsed load current step on output node
        step_ir.elements.push(Element::Isource {
            id: "__ISTEP".into(),
            p: out_node.clone(),
            n: gnd,
            waveform: Waveform::Pulse {
                v1: 0.0,
                v2: req.step_delta,
                delay: pre,
                rise: edge,
                fall: edge,
                width,
                period: NumExpr::Number(total_t * 4.0),
            },
        });
        target_name = format!("I({out_node})");
    }

    // Ensure max_steps & tEnd accommodate the step window cleanly
    for a in &mut step_ir.analyses {
        if let velopwl_ir::Analysis::Transient(ta) = a {
            ta.t_start = 0.0;
            ta.t_end = total_t;
        }
    }

    let mut step_net = Netlist::from_ir(&step_ir)?;
    // At low ESR a triggered controller may need several timer/reset events
    // per h_max interval. Allow additional work without relaxing tolerances.
    if pop.triggered {
        let budget = step_net.options.max_steps;
        step_net.options.max_steps = budget.saturating_add(budget.min(250_000));
    }
    // Preserve trigger-entry latch, switch and comparator states. The added load
    // current source appends one device, with no new MNA branch or control state.
    let mut st0 = pop.steady_state;
    st0.t = 0.0;
    let count = step_net.devices.len();
    st0.diode_on.resize(count, false);
    st0.switch_on.resize(count, false);
    st0.cap_i.resize(count, 0.0);
    st0.ind_v.resize(count, 0.0);
    let (tr, _) = run_transient_from(&step_net, st0, total_t, true);
    if !tr.converged || tr.samples.len() < 4 {
        let reason = tr
            .diagnostics
            .first()
            .map(|d| d.message.as_str())
            .unwrap_or("insufficient samples");
        return Err(format!("step transient did not converge: {reason}"));
    }

    let ts: Vec<f64> = tr.samples.iter().map(|s| s.t).collect();
    let vs: Vec<f64> = tr.samples.iter().map(|s| s.vout).collect();
    let ils: Vec<f64> = tr.samples.iter().map(|s| s.il).collect();

    let vout_pre = avg_in_window(&ts, &vs, 0.0, pre).unwrap_or(pop.metrics.vout_avg);

    let vout_settled_step = avg_in_window(&ts, &vs, t_step_end - width * 0.2, t_step_end).unwrap_or(vout_pre);
    let vout_settled_post = avg_in_window(&ts, &vs, total_t - post * 0.2, total_t).unwrap_or(vout_pre);

    // Step phase through the start of the falling edge
    let mut vmin_step = f64::INFINITY;
    let mut vmax_step = f64::NEG_INFINITY;
    // Recovery phase includes the falling edge
    let mut vmin_rec = f64::INFINITY;
    let mut vmax_rec = f64::NEG_INFINITY;
    let mut il_peak = f64::NEG_INFINITY;
    let mut il_min = f64::INFINITY;

    for i in 0..ts.len() {
        il_peak = il_peak.max(ils[i]);
        il_min = il_min.min(ils[i]);
        if ts[i] >= pre && ts[i] <= t_step_end {
            vmin_step = vmin_step.min(vs[i]);
            vmax_step = vmax_step.max(vs[i]);
        } else if ts[i] > t_step_end {
            vmin_rec = vmin_rec.min(vs[i]);
            vmax_rec = vmax_rec.max(vs[i]);
        }
    }

    let ref_v = vout_pre.abs().max(0.1);
    let undershoot_v = (vout_pre - vmin_step).max(0.0);
    let overshoot_v = (vmax_step - vout_pre).max(0.0);
    let recovery_overshoot_v = (vmax_rec - vout_pre).max(0.0);
    let recovery_undershoot_v = (vout_pre - vmin_rec).max(0.0);

    let band_v = req.settle_band_pct / 100.0 * ref_v;
    let dwell = pop
        .period
        .or_else(|| base_net.switching_period())
        .unwrap_or_default();
    let settle_time_s = calc_settle_time(&ts, &vs, pre, t_step_end, vout_settled_step, band_v, dwell);
    let recovery_settle_time_s =
        calc_settle_time(&ts, &vs, t_step_end, total_t, vout_settled_post, band_v, dwell);

    Ok(StepResponseResult {
        converged: true,
        step_kind: if kind == "line" {
            "line".into()
        } else {
            "load".into()
        },
        step_delta: req.step_delta,
        target_name,
        elapsed_ms: t_wall.elapsed().as_secs_f64() * 1000.0,
        vout_pre_v: vout_pre,
        vout_settled_step_v: vout_settled_step,
        undershoot_v,
        undershoot_pct: undershoot_v / ref_v * 100.0,
        overshoot_v,
        overshoot_pct: overshoot_v / ref_v * 100.0,
        settle_time_s,
        recovery_overshoot_v,
        recovery_undershoot_v,
        recovery_settle_time_s,
        il_peak_a: il_peak,
        il_min_a: il_min,
        waveform: peak_downsample_step(&tr.samples, req.max_points),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_excludes_outside_samples_and_interpolates_edges() {
        assert_eq!(avg_in_window(&[0., 1., 2.], &[0., 2., 10.], 0.5, 1.), Some(1.5));
    }

    #[test]
    fn settling_requires_observed_reentry() {
        let measure = |y: &[f64]| calc_settle_time(&[0., 1., 2.], y, 0., 2.5, 5., 0.05, 1.);
        assert_eq!(measure(&[5., 4., 5.]), None);
        assert_eq!(measure(&[4., 5., 5.]), Some(1.));
        assert_eq!(measure(&[5., 5., 4.]), None);
        assert_eq!(measure(&[5., 5., 5.]), Some(0.));
    }
}
