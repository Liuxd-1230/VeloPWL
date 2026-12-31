//! M8: Parallel Monte Carlo / Tolerance & Worst-Case Corner analysis engine.

use crate::ac::{sweep_control_to_output, sweep_loop_gain, AcOptions};
use crate::netlist::Netlist;
use crate::pop::{solve_pop_with, PopOptions};
use crate::stability::analyze_stability;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Instant;
use velopwl_ir::CircuitIR;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamTolerance {
    pub param: String,
    pub tolerance_pct: f64,
    #[serde(default = "default_dist")]
    pub distribution: String, // "gaussian" (3-sigma = tolerance_pct) | "uniform"
}

fn default_dist() -> String {
    "gaussian".to_string()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonteCarloSpecs {
    pub vout_min: Option<f64>,
    pub vout_max: Option<f64>,
    pub max_ripple_pp: Option<f64>,
    pub min_efficiency_pct: Option<f64>,
    pub min_phase_margin_deg: Option<f64>,
    #[serde(default)]
    pub require_stable: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonteCarloRequest {
    pub tolerances: Vec<ParamTolerance>,
    #[serde(default = "default_samples")]
    pub samples: usize,
    #[serde(default = "default_seed")]
    pub seed: u64,
    #[serde(default)]
    pub include_stability: bool,
    #[serde(default, alias = "acSourceId", alias = "source_id")]
    pub source_id: Option<String>,
    #[serde(default)]
    pub specs: MonteCarloSpecs,
}

fn default_samples() -> usize {
    40
}
fn default_seed() -> u64 {
    20260101
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatSummary {
    pub count: usize,
    pub mean: f64,
    pub std: f64,
    pub min: f64,
    pub p05: f64,
    pub p50: f64,
    pub p95: f64,
    pub max: f64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonteCarloSample {
    pub index: usize,
    pub params: BTreeMap<String, f64>,
    pub converged: bool,
    pub passed: bool,
    pub mode: String,
    pub vout_avg: f64,
    pub vout_ripple_pp: f64,
    pub efficiency_pct: f64,
    pub floquet_stable: Option<bool>,
    pub subharmonic_risk: Option<bool>,
    pub worst_phase_margin_deg: Option<f64>,
    pub fail_reasons: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonteCarloResult {
    pub total_samples: usize,
    pub converged_count: usize,
    pub pass_count: usize,
    pub yield_pct: f64,
    pub elapsed_ms: f64,
    pub vout_stats: Option<StatSummary>,
    pub ripple_stats: Option<StatSummary>,
    pub efficiency_stats: Option<StatSummary>,
    pub phase_margin_stats: Option<StatSummary>,
    pub worst_vout_sample: Option<MonteCarloSample>,
    pub worst_ripple_sample: Option<MonteCarloSample>,
    pub samples: Vec<MonteCarloSample>,
}

struct Rng64(u64);
impl Rng64 {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed })
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn uniform_01(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }
    fn standard_normal(&mut self) -> f64 {
        let u1 = self.uniform_01().max(1e-12);
        let u2 = self.uniform_01();
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    }
}

fn summarize(mut vals: Vec<f64>) -> Option<StatSummary> {
    vals.retain(|v| v.is_finite());
    if vals.is_empty() {
        return None;
    }
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = vals.len();
    let mean = vals.iter().sum::<f64>() / (n as f64);
    let var = vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / (n as f64);
    let pct = |p: f64| -> f64 {
        let idx = ((p * ((n - 1) as f64)).round() as usize).min(n - 1);
        vals[idx]
    };
    Some(StatSummary {
        count: n,
        mean,
        std: var.sqrt(),
        min: vals[0],
        p05: pct(0.05),
        p50: pct(0.50),
        p95: pct(0.95),
        max: vals[n - 1],
    })
}

fn infer_reference_source(ir: &CircuitIR) -> String {
    let gnd = ir.ground.as_str();
    // 1) Topology-first: find a DC Vsource whose non-ground node directly feeds a Compensator.vref,
    //    Summer input, or Comparator input (works regardless of whether the user named it VREF or VSET!).
    let mut ctrl_ref_nodes: Vec<&str> = Vec::new();
    for e in &ir.elements {
        match e {
            velopwl_ir::Element::Compensator { vref, .. } => ctrl_ref_nodes.push(vref.as_str()),
            velopwl_ir::Element::Summer { ins, .. } => {
                for s in ins {
                    ctrl_ref_nodes.push(s.as_str());
                }
            }
            velopwl_ir::Element::Comparator { inp, inn, .. } => {
                ctrl_ref_nodes.push(inp.as_str());
                ctrl_ref_nodes.push(inn.as_str());
            }
            _ => {}
        }
    }
    if let Some(id) = ir.elements.iter().find_map(|e| match e {
        velopwl_ir::Element::Vsource { id, p, n, .. } => {
            let sig_node = if p != gnd { p.as_str() } else { n.as_str() };
            if ctrl_ref_nodes.contains(&sig_node) {
                Some(id.clone())
            } else {
                None
            }
        }
        _ => None,
    }) {
        return id;
    }
    // 2) Fallback: ID containing "REF"
    ir.elements
        .iter()
        .find_map(|e| match e {
            velopwl_ir::Element::Vsource { id, .. } if id.to_ascii_uppercase().contains("REF") => {
                Some(id.clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| "VREF".to_string())
}

pub fn run_monte_carlo(ir: &CircuitIR, req: &MonteCarloRequest) -> Result<MonteCarloResult, String> {
    let n_samples = req.samples.clamp(2, 500);
    if req.tolerances.is_empty() {
        return Err("tolerances must be non-empty".into());
    }
    for tol in &req.tolerances {
        if !ir.parameters.contains_key(&tol.param) {
            return Err(format!("unknown parameter in tolerances: {}", tol.param));
        }
    }

    let t0 = Instant::now();
    // Pre-generate deterministic parameter corners sequentially so rayon execution is 100% reproducible
    let mut rng = Rng64::new(req.seed);
    let mut draws: Vec<BTreeMap<String, f64>> = Vec::with_capacity(n_samples);
    for _ in 0..n_samples {
        let mut m = BTreeMap::new();
        for tol in &req.tolerances {
            let nom = ir.parameters[&tol.param];
            let frac = (tol.tolerance_pct.abs() / 100.0).min(0.9);
            let v = if frac == 0.0 {
                // Exact nominal preservation for 0% tolerance (including negative and zero values)
                nom
            } else {
                let rel = if tol.distribution.eq_ignore_ascii_case("uniform") {
                    (rng.uniform_01() * 2.0 - 1.0) * frac
                } else {
                    // 3-sigma = tolerance_pct, truncated at ±3.5 sigma
                    (rng.standard_normal() / 3.0).clamp(-1.15, 1.15) * frac
                };
                nom * (1.0 + rel)
            };
            m.insert(tol.param.clone(), v);
        }
        draws.push(m);
    }

    let has_ctrl = ir.elements.iter().any(|e| {
        matches!(
            e,
            velopwl_ir::Element::Comparator { .. }
                | velopwl_ir::Element::Sawtooth { .. }
                | velopwl_ir::Element::Compensator { .. }
        )
    });
    let ref_id = req
        .source_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| infer_reference_source(ir));

    let need_ac = req.include_stability || req.specs.min_phase_margin_deg.is_some();

    let token = crate::cancellation::Token::current();
    let samples: Vec<MonteCarloSample> = draws
        .par_iter()
        .enumerate()
        .filter(|_| !token.as_ref().is_some_and(|t| t.cancelled()))
        .map(|(index, drawn)| {
            let _scope = token.as_ref().map(|t| t.enter());
            let mut cir = ir.clone();
            for (k, &v) in drawn {
                cir.parameters.insert(k.clone(), v);
            }
            let diags = velopwl_ir::validate(&cir);
            if !diags.is_empty() {
                return MonteCarloSample {
                    index,
                    params: drawn.clone(),
                    converged: false,
                    passed: false,
                    mode: String::new(),
                    vout_avg: f64::NAN,
                    vout_ripple_pp: f64::NAN,
                    efficiency_pct: f64::NAN,
                    floquet_stable: Some(false),
                    subharmonic_risk: None,
                    worst_phase_margin_deg: None,
                    fail_reasons: diags.into_iter().map(|d| d.message).collect(),
                };
            }
            let net = match Netlist::from_ir(&cir) {
                Ok(n) => n,
                Err(e) => {
                    return MonteCarloSample {
                        index,
                        params: drawn.clone(),
                        converged: false,
                        passed: false,
                        mode: String::new(),
                        vout_avg: f64::NAN,
                        vout_ripple_pp: f64::NAN,
                        efficiency_pct: f64::NAN,
                        floquet_stable: Some(false),
                        subharmonic_risk: None,
                        worst_phase_margin_deg: None,
                        fail_reasons: vec![e],
                    };
                }
            };
            let mut pop = solve_pop_with(&net, &PopOptions::default());
            if !pop.converged {
                let q = solve_pop_with(
                    &net,
                    &PopOptions {
                        tol: 5e-3,
                        rel_tol: 1e-3,
                        ..PopOptions::default()
                    },
                );
                if q.converged {
                    pop = q;
                }
            }

            let mut floquet_stable = None;
            let mut subharmonic_risk = None;
            let mut worst_pm = None;

            if pop.converged && (req.include_stability || req.specs.require_stable || need_ac) {
                let ac_opt = AcOptions {
                    points_per_decade: 20,
                    ..AcOptions::default()
                };
                let ac_res = if need_ac {
                    if has_ctrl {
                        Some(("loop_gain", sweep_loop_gain(&net, &pop, &ref_id, &ac_opt)))
                    } else {
                        Some(("gvd", sweep_control_to_output(&net, &pop, &ac_opt)))
                    }
                } else {
                    None
                };
                let rep = analyze_stability(
                    &net,
                    &pop,
                    ac_res.as_ref().map(|(m, a)| (*m, a)),
                );
                floquet_stable = Some(rep.floquet_stable);
                subharmonic_risk = Some(rep.subharmonic_risk);
                worst_pm = rep.ac_summary.and_then(|a| a.worst_phase_margin_deg);
            }

            let mut fails = Vec::new();
            if !pop.converged {
                fails.push(format!("POP 未收敛，残差 {:.3e}", pop.residual_norm));
            } else {
                if let Some(vmin) = req.specs.vout_min {
                    if pop.metrics.vout_avg < vmin {
                        fails.push(format!("vout {:.4}V < min {:.4}V", pop.metrics.vout_avg, vmin));
                    }
                }
                if let Some(vmax) = req.specs.vout_max {
                    if pop.metrics.vout_avg > vmax {
                        fails.push(format!("vout {:.4}V > max {:.4}V", pop.metrics.vout_avg, vmax));
                    }
                }
                if let Some(rmax) = req.specs.max_ripple_pp {
                    if pop.metrics.vout_ripple_pp > rmax {
                        fails.push(format!(
                            "ripple {:.4}V > max {:.4}V",
                            pop.metrics.vout_ripple_pp, rmax
                        ));
                    }
                }
                if let Some(emin) = req.specs.min_efficiency_pct {
                    if pop.metrics.efficiency_pct < emin {
                        fails.push(format!(
                            "eff {:.2}% < min {:.2}%",
                            pop.metrics.efficiency_pct, emin
                        ));
                    }
                }
                if let Some(pm_min) = req.specs.min_phase_margin_deg {
                    match worst_pm {
                        Some(pm) if pm < pm_min => {
                            fails.push(format!("PM {:.1}deg < min {:.1}deg", pm, pm_min));
                        }
                        Some(_) => {}
                        None => {
                            fails.push(format!(
                                "PM unavailable (AC sweep via '{ref_id}' did not yield phase margin for min {pm_min:.1}deg)"
                            ));
                        }
                    }
                }
                if req.specs.require_stable
                    && (floquet_stable == Some(false) || subharmonic_risk == Some(true))
                {
                    fails.push("unstable or subharmonic risk".to_string());
                }
            }

            MonteCarloSample {
                index,
                params: drawn.clone(),
                converged: pop.converged,
                passed: fails.is_empty(),
                mode: pop.metrics.mode,
                vout_avg: pop.metrics.vout_avg,
                vout_ripple_pp: pop.metrics.vout_ripple_pp,
                efficiency_pct: pop.metrics.efficiency_pct,
                floquet_stable,
                subharmonic_risk,
                worst_phase_margin_deg: worst_pm,
                fail_reasons: fails,
            }
        })
        .collect();

    if token.as_ref().is_some_and(|t| t.cancelled()) {
        return Err("Monte Carlo cancelled".into());
    }
    let converged_count = samples.iter().filter(|s| s.converged).count();
    let pass_count = samples.iter().filter(|s| s.passed).count();
    let yield_pct = (pass_count as f64) * 100.0 / (n_samples as f64);

    let vout_stats = summarize(
        samples
            .iter()
            .filter(|s| s.converged)
            .map(|s| s.vout_avg)
            .collect(),
    );
    let ripple_stats = summarize(
        samples
            .iter()
            .filter(|s| s.converged)
            .map(|s| s.vout_ripple_pp)
            .collect(),
    );
    let efficiency_stats = summarize(
        samples
            .iter()
            .filter(|s| s.converged)
            .map(|s| s.efficiency_pct)
            .collect(),
    );
    let phase_margin_stats = summarize(samples.iter().filter_map(|s| s.worst_phase_margin_deg).collect());

    let mean_vout = vout_stats.as_ref().map(|s| s.mean).unwrap_or(0.0);
    let worst_vout_sample = samples
        .iter()
        .filter(|s| s.converged)
        .max_by(|a, b| {
            (a.vout_avg - mean_vout)
                .abs()
                .partial_cmp(&(b.vout_avg - mean_vout).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .cloned();
    let worst_ripple_sample = samples
        .iter()
        .filter(|s| s.converged)
        .max_by(|a, b| {
            a.vout_ripple_pp
                .partial_cmp(&b.vout_ripple_pp)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .cloned();

    Ok(MonteCarloResult {
        total_samples: n_samples,
        converged_count,
        pass_count,
        yield_pct,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
        vout_stats,
        ripple_stats,
        efficiency_stats,
        phase_margin_stats,
        worst_vout_sample,
        worst_ripple_sample,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mc_fails_when_phase_margin_missing_and_detects_renamed_ref_source() {
        let raw = include_str!("../../../examples/m3b_buck_closed_loop.circuit.json");
        let mut ir: CircuitIR = serde_json::from_str(raw).unwrap();
        // Rename VREF -> VSET (exact audit finding #1 repro)
        for el in &mut ir.elements {
            if let velopwl_ir::Element::Vsource { id, .. } = el {
                if id == "VREF" {
                    *id = "VSET".to_string();
                }
            }
        }
        let req = MonteCarloRequest {
            tolerances: vec![ParamTolerance {
                param: "L".into(),
                tolerance_pct: 0.0,
                distribution: "gaussian".into(),
            }],
            samples: 2,
            seed: 42,
            include_stability: true,
            source_id: None,
            specs: MonteCarloSpecs {
                min_phase_margin_deg: Some(50.0),
                require_stable: true,
                ..MonteCarloSpecs::default()
            },
        };
        let res = run_monte_carlo(&ir, &req).unwrap();
        assert_eq!(
            res.pass_count, 0,
            "renamed VSET must still evaluate ~23.6deg PM and fail 50deg spec"
        );
        assert!(res.samples.iter().all(|s| s.worst_phase_margin_deg.is_some()));

        // Even if caller supplies a nonexistent source_id so AC fails, missing PM MUST fail (never pass!)
        let req_bad_src = MonteCarloRequest {
            source_id: Some("NONEXISTENT_SRC".into()),
            ..req
        };
        let res_bad = run_monte_carlo(&ir, &req_bad_src).unwrap();
        assert_eq!(
            res_bad.pass_count, 0,
            "missing PM must NEVER pass minPhaseMarginDeg"
        );
        assert!(res_bad.samples[0]
            .fail_reasons
            .iter()
            .any(|r| r.contains("PM unavailable")));
    }

    #[test]
    fn mc_preserves_signed_negative_param_at_zero_tolerance() {
        let raw = include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json");
        let mut ir: CircuitIR = serde_json::from_str(raw).unwrap();
        // Swap V1 polarity and set Vin = -12 (exact audit finding #2 repro)
        ir.parameters.insert("Vin".into(), -12.0);
        for el in &mut ir.elements {
            if let velopwl_ir::Element::Vsource { id, p, n, .. } = el {
                if id == "V1" {
                    std::mem::swap(p, n);
                }
            }
        }
        let req = MonteCarloRequest {
            tolerances: vec![ParamTolerance {
                param: "Vin".into(),
                tolerance_pct: 0.0,
                distribution: "gaussian".into(),
            }],
            samples: 2,
            seed: 7,
            include_stability: false,
            source_id: None,
            specs: MonteCarloSpecs {
                vout_min: Some(4.7),
                ..MonteCarloSpecs::default()
            },
        };
        let res = run_monte_carlo(&ir, &req).unwrap();
        assert_eq!(
            res.pass_count, 2,
            "0% tolerance must keep Vin=-12 intact: {:?}",
            res.samples
        );
        assert!((res.samples[0].params["Vin"] - (-12.0)).abs() < 1e-12);
        assert!(res.samples[0].vout_avg > 4.75);
    }
}
