//! velopwl-server — local REST + WebSocket backend + Live Canvas Bridge for VeloPWL.

mod agent_draft;
mod agent_verify;
pub mod auth;
pub mod guide;
pub mod llm;
pub mod pi_harness;
pub mod plugins;
pub mod projects;
pub mod ptc;
pub mod stability_svc;
pub mod updater;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Json as ExtractJson, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use tower_http::services::{ServeDir, ServeFile};
use velopwl_core::ac::{
    sweep_audio_susceptibility, sweep_bode_probe_loop_gain, sweep_control_to_node, sweep_control_to_output,
    sweep_loop_gain_to_node, sweep_output_impedance, sweep_vsource_to_node, AcOptions, AcResult,
};
use velopwl_core::netlist::Netlist;
use velopwl_core::pop::{solve_pop_with, state_labels, PopOptions, PopResult};
use velopwl_core::stability::analyze_stability;
use velopwl_core::transient::run_transient;
use velopwl_ir::CircuitIR;

#[derive(Clone)]
pub struct AppState {
    checks: pi_harness::Checks,
    pub canvas: Arc<RwLock<Option<CircuitIR>>>,
    pub scope_snapshots: Arc<RwLock<HashMap<String, Value>>>,
    pub tx: broadcast::Sender<Value>,
    pub static_dir: Option<PathBuf>,
    pub api_token: Arc<String>,
}

impl AppState {
    pub fn new() -> Self {
        Self::with_static_dir(None)
    }

    pub fn with_static_dir(static_dir: Option<PathBuf>) -> Self {
        let (tx, _) = broadcast::channel(64);
        let auth = auth::local_auth();
        Self {
            checks: Default::default(),
            canvas: Arc::new(RwLock::new(None)),
            scope_snapshots: Arc::new(RwLock::new(HashMap::new())),
            tx,
            static_dir,
            api_token: Arc::new(auth.token().to_string()),
        }
    }
}

pub fn local_api_token() -> String {
    auth::local_api_token()
}

type ApiErr = (StatusCode, Json<Value>);
fn bad(msg: impl Into<String>) -> ApiErr {
    (StatusCode::BAD_REQUEST, Json(json!({"error": msg.into()})))
}

const SIM_TIMEOUT: Duration = Duration::from_secs(120);

async fn run_blocking_sim<T, F>(f: F) -> Result<T, ApiErr>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ApiErr> + Send + 'static,
{
    // Dropping the HTTP future (client disconnect or timeout) must also stop
    // CPU-bound work. Dropping a Tokio blocking-task handle alone detaches it.
    struct CancelOnDrop(velopwl_core::cancellation::Token);
    impl Drop for CancelOnDrop {
        fn drop(&mut self) {
            self.0.cancel();
        }
    }
    let guard = CancelOnDrop(Default::default());
    let token = guard.0.clone();
    let task = tokio::task::spawn_blocking(move || {
        let _scope = token.enter();
        f()
    });
    match tokio::time::timeout(SIM_TIMEOUT, task).await {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => Err(bad(format!("simulation task failed: {e}"))),
        Err(_) => Err((
            StatusCode::GATEWAY_TIMEOUT,
            Json(json!({"error": "simulation timed out"})),
        )),
    }
}

fn metrics_json(m: &velopwl_core::metrics::Metrics) -> Value {
    json!({
        "mode": m.mode,
        "vout_avg": m.vout_avg,
        "vout_ripple_pp": m.vout_ripple_pp,
        "vout_min": m.vout_min,
        "vout_max": m.vout_max,
        "il_peak": m.il_peak,
        "il_valley": m.il_valley,
        "il_rms": m.il_rms,
        "p_in_w": m.p_in_w,
        "p_out_w": m.p_out_w,
        "p_loss_w": m.p_loss_w,
        "efficiency_pct": m.efficiency_pct,
        "efficiency_valid": m.efficiency_valid,
        "window_status": m.window_status,
        "loss_breakdown": {
            "switch_cond_w": m.loss_breakdown.switch_cond_w,
            "switch_sw_w": m.loss_breakdown.switch_sw_w,
            "diode_cond_w": m.loss_breakdown.diode_cond_w,
            "resistor_other_w": m.loss_breakdown.resistor_other_w
        }
    })
}
fn stats_json(s: &velopwl_core::transient::SolveStats) -> Value {
    json!({"steps": s.steps, "be_steps": s.be_steps, "tr_steps": s.tr_steps, "events": s.events,
        "lcp_calls": s.lcp_calls, "total_mode_pivots": s.total_mode_pivots, "max_mode_pivots": s.max_mode_pivots,
        "rejected_steps": s.rejected_steps, "diode_toggles": s.diode_toggles})
}
fn diag_json(d: &[velopwl_ir::Diagnostic]) -> Value {
    serde_json::to_value(d).unwrap_or_else(|_| json!([]))
}

fn parse_circuit(v: &Value) -> Result<CircuitIR, String> {
    serde_json::from_value::<CircuitIR>(v.clone()).map_err(|e| format!("invalid circuit: {e}"))
}
fn apply_overrides(ir: &mut CircuitIR, ov: Option<&Value>) {
    if let Some(Value::Object(m)) = ov {
        for (k, v) in m {
            if let Some(x) = v.as_f64() {
                ir.parameters.insert(k.clone(), x);
            }
        }
    }
}
fn apply_extra_probes(ir: &mut CircuitIR, extra: Option<&Value>) {
    let Some(Value::Array(arr)) = extra else {
        return;
    };
    let extras: Vec<String> = arr
        .iter()
        .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty())
        .collect();
    if extras.is_empty() {
        return;
    }
    for a in &mut ir.analyses {
        if let velopwl_ir::Analysis::Transient(ta) = a {
            for p in &extras {
                if !ta.probes.contains(p) {
                    ta.probes.push(p.clone());
                }
            }
        }
    }
}
fn apply_transient_overrides(ir: &mut CircuitIR, body: &Value) -> Result<(), String> {
    if let Some(raw) = body.get("tStart") {
        if !raw.is_null() {
            let Some(ts) = raw.as_f64() else {
                return Err("tStart must be a finite number".into());
            };
            if !(ts.is_finite() && ts >= 0.0) {
                return Err(format!("invalid tStart: {ts} (must be finite and >= 0)"));
            }
            for a in &mut ir.analyses {
                if let velopwl_ir::Analysis::Transient(ta) = a {
                    ta.t_start = ts;
                }
            }
        }
    }
    if let Some(raw) = body.get("tEnd") {
        if !raw.is_null() {
            let Some(te) = raw.as_f64() else {
                return Err("tEnd must be a finite number".into());
            };
            if !(te.is_finite() && te > 0.0) {
                return Err(format!("invalid tEnd: {te} (must be finite and > 0)"));
            }
            for a in &mut ir.analyses {
                if let velopwl_ir::Analysis::Transient(ta) = a {
                    if te <= ta.t_start {
                        return Err(format!("invalid tEnd: {te} <= tStart {}", ta.t_start));
                    }
                    ta.t_end = te;
                }
            }
        }
    }
    if let Some(raw) = body.get("hMax") {
        if !raw.is_null() {
            let Some(hm) = raw.as_f64() else {
                return Err("hMax must be a finite number".into());
            };
            if !(hm.is_finite() && hm > 0.0) {
                return Err(format!("invalid hMax: {hm} (must be finite and > 0)"));
            }
            for a in &mut ir.analyses {
                if let velopwl_ir::Analysis::Transient(ta) = a {
                    ta.h_max = hm.max(ta.h_min);
                }
            }
        }
    }
    Ok(())
}
fn circuit_from_body(body: &Value) -> Result<CircuitIR, String> {
    parse_circuit(body.get("circuit").unwrap_or(body))
}
fn make_net(ir: &CircuitIR) -> Result<Netlist, String> {
    Netlist::from_ir(ir).map_err(|e| format!("netlist: {e}"))
}
fn has_control(ir: &CircuitIR) -> bool {
    ir.elements.iter().any(|e| {
        matches!(
            e,
            velopwl_ir::Element::Comparator { .. }
                | velopwl_ir::Element::Sawtooth { .. }
                | velopwl_ir::Element::Compensator { .. }
        )
    })
}

fn pop_auto(net: &Netlist) -> PopResult {
    let p = solve_pop_with(net, &PopOptions::default());
    if p.converged {
        return p;
    }
    let relaxed = PopOptions {
        tol: 5.0e-3,
        rel_tol: 1.0e-3,
        ..PopOptions::default()
    };
    let q = solve_pop_with(net, &relaxed);
    if q.converged {
        q
    } else {
        p
    }
}

fn pop_response(net: &Netlist, p: &PopResult, include_one: bool) -> Value {
    let eff_period = p.period.or_else(|| net.switching_period());
    let mut v = json!({
        "converged": p.converged, "iterations": p.iterations, "residualNorm": p.residual_norm,
        "period": eff_period, "switchingFreqHz": eff_period.map(|t| 1.0 / t), "triggered": p.triggered,
        "elapsedMs": p.elapsed_ms, "metrics": metrics_json(&p.metrics), "steadyStateVec": p.steady_state_vec,
        "stateLabels": state_labels(net), "diagnostics": diag_json(&p.diagnostics)
    });
    if include_one {
        let s = &p.one_cycle_samples;
        let mut probes_map = serde_json::Map::new();
        for (pi, name) in p.one_cycle_probe_names.iter().enumerate() {
            if let Some(series) = p.one_cycle_probe_series.get(pi) {
                if series.len() == s.len() {
                    probes_map.insert(name.clone(), json!(series));
                }
            }
        }
        v["waveform"] = json!({
            "t": s.iter().map(|x| x.t).collect::<Vec<_>>(),
            "vout": s.iter().map(|x| x.vout).collect::<Vec<_>>(),
            "il": s.iter().map(|x| x.il).collect::<Vec<_>>(),
            "iin": s.iter().map(|x| x.iin).collect::<Vec<_>>(),
            "probes": Value::Object(probes_map)
        });
    }
    v
}

async fn health() -> Json<Value> {
    Json(json!({"status": "ok", "version": env!("CARGO_PKG_VERSION")}))
}

fn dir_has_examples(dir: &std::path::Path) -> bool {
    dir.join("m1_buck_12v5v_ccm.circuit.json").is_file()
}

fn examples_dir() -> PathBuf {
    if let Ok(d) = std::env::var("VELOPWL_EXAMPLES_DIR") {
        return PathBuf::from(d);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let bundled = dir.join("examples");
            if dir_has_examples(&bundled) {
                return bundled;
            }
            if let Some(repo_root) = dir.parent().and_then(|p| p.parent()) {
                let dev_examples = repo_root.join("examples");
                if dir_has_examples(&dev_examples) {
                    return dev_examples;
                }
            }
        }
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("examples")
}
async fn examples() -> Result<Json<Value>, ApiErr> {
    let dir = examples_dir();
    macro_rules! bundled_examples {
        ($($id:literal),+ $(,)?) => {
            [$(($id, include_str!(concat!("../../../examples/", $id, ".circuit.json")))),+]
        };
    }
    let ids = bundled_examples![
        "m1_buck_12v5v_ccm",
        "m1_buck_12v5v_dcm",
        "m3b_buck_closed_loop",
        "m5_boost_12v24v_ccm",
        "m5_buck_load_step",
        "m7_flyback_48v12v_ccm",
        "m7_buck_pcmc_slope",
        "m8_sync_buck_12v3v3_deadtime",
        "m9_buck_type3_compensator",
        "cot_buck_12v3v3",
        "v2cot_buck_12v5v",
    ];
    let mut arr = Vec::new();
    for (id, bundled) in ids {
        let path = dir.join(format!("{id}.circuit.json"));
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => bundled.to_owned(),
            Err(e) => return Err(bad(format!("cannot read {}: {e}", path.display()))),
        };
        let cir: Value = serde_json::from_str(&text).map_err(|e| bad(e.to_string()))?;
        arr.push(json!({"id": id, "name": cir.get("meta").and_then(|m| m.get("name")).cloned().unwrap_or(Value::Null), "circuit": cir}));
    }
    Ok(Json(json!({"examples": arr})))
}

async fn api_validate(body: ExtractJson<Value>) -> Result<Json<Value>, ApiErr> {
    let ir = circuit_from_body(&body).map_err(bad)?;
    let d = velopwl_ir::validate(&ir);
    Ok(Json(json!({"valid": d.is_empty(), "diagnostics": diag_json(&d)})))
}

fn api_pop_sync(body: Value) -> Result<Value, ApiErr> {
    let mut ir = circuit_from_body(&body).map_err(bad)?;
    apply_overrides(&mut ir, body.get("overrides"));
    apply_extra_probes(&mut ir, body.get("extraProbes"));
    let net = make_net(&ir).map_err(bad)?;
    let d = velopwl_ir::validate(&ir);
    if !d.is_empty() {
        return Ok(json!({"converged": false, "diagnostics": diag_json(&d)}));
    }
    let p = pop_auto(&net);
    let inc = body
        .get("includeOneCycle")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    Ok(pop_response(&net, &p, inc))
}

async fn api_pop(body: ExtractJson<Value>) -> Result<Json<Value>, ApiErr> {
    let body = body.0;
    Ok(Json(run_blocking_sim(move || api_pop_sync(body)).await?))
}

fn peak_downsample(
    samples: &[velopwl_core::metrics::Sample],
    probe_names: &[String],
    probe_series: &[Vec<f64>],
    max_points: usize,
    t_window_start: Option<f64>,
) -> Value {
    let start_idx = if let Some(tw) = t_window_start {
        samples.iter().position(|s| s.t >= tw - 1e-18).unwrap_or(0)
    } else {
        0
    };
    let n_total = samples.len();
    let n = n_total.saturating_sub(start_idx);
    let mut idx: Vec<usize> = Vec::new();
    if max_points == 0 || n <= max_points {
        idx.extend(start_idx..n_total);
    } else {
        let buckets = (max_points / 4).max(1);
        let bs = ((n + buckets - 1) / buckets).max(1);
        for rel_b in (0..n).step_by(bs) {
            let b = start_idx + rel_b;
            let end = (b + bs).min(n_total);
            let mut v_min = b;
            let mut v_max = b;
            let mut i_min = b;
            let mut i_max = b;
            for i in b..end {
                if samples[i].vout < samples[v_min].vout {
                    v_min = i;
                }
                if samples[i].vout > samples[v_max].vout {
                    v_max = i;
                }
                if samples[i].il < samples[i_min].il {
                    i_min = i;
                }
                if samples[i].il > samples[i_max].il {
                    i_max = i;
                }
            }
            for k in [v_min, v_max, i_min, i_max] {
                idx.push(k);
            }
        }
        idx.sort_unstable();
        idx.dedup();
        if idx.len() > max_points {
            let mut thinned = Vec::with_capacity(max_points);
            let m = idx.len();
            for k in 0..max_points {
                let p = ((k as f64) * ((m - 1) as f64) / ((max_points - 1) as f64)).round() as usize;
                thinned.push(idx[p]);
            }
            thinned.dedup();
            idx = thinned;
        }
    }
    let mut probes_map = serde_json::Map::new();
    for (pi, name) in probe_names.iter().enumerate() {
        if let Some(series) = probe_series.get(pi) {
            if series.len() == n_total {
                probes_map.insert(
                    name.clone(),
                    json!(idx.iter().map(|&i| series[i]).collect::<Vec<_>>()),
                );
            }
        }
    }
    json!({"t": idx.iter().map(|&i| samples[i].t).collect::<Vec<_>>(),
           "vout": idx.iter().map(|&i| samples[i].vout).collect::<Vec<_>>(),
           "il": idx.iter().map(|&i| samples[i].il).collect::<Vec<_>>(),
           "iin": idx.iter().map(|&i| samples[i].iin).collect::<Vec<_>>(),
           "probes": Value::Object(probes_map),
           "nPoints": idx.len(), "sourcePoints": n_total})
}

fn api_transient_sync(body: Value) -> Result<Value, ApiErr> {
    let mut ir = circuit_from_body(&body).map_err(bad)?;
    apply_overrides(&mut ir, body.get("overrides"));
    apply_transient_overrides(&mut ir, &body).map_err(bad)?;
    apply_extra_probes(&mut ir, body.get("extraProbes"));
    let d = velopwl_ir::validate(&ir);
    if !d.is_empty() {
        return Ok(json!({"converged": false, "diagnostics": diag_json(&d)}));
    }
    let mut net = make_net(&ir).map_err(bad)?;
    if let Some(tol) = body.get("lteRelTol").filter(|v| !v.is_null()) {
        net.options.lte_rel_tol = Some(
            tol.as_f64()
                .filter(|v| (1e-6..=0.05).contains(v))
                .ok_or_else(|| bad("lteRelTol must be between 1e-6 and 0.05"))?,
        );
    }
    let maxp = body.get("maxPoints").and_then(|x| x.as_u64()).unwrap_or(4000) as usize;
    let window_cycles = body.get("windowCycles").and_then(|x| x.as_u64()).unwrap_or(0);
    let r = run_transient(&net);
    let eff_period = velopwl_core::transient::detect_switching_period(&net, &r);
    let t_win = if window_cycles > 0 {
        eff_period.and_then(|per| {
            r.samples
                .last()
                .map(|last| (last.t - per * window_cycles as f64).max(0.0))
        })
    } else {
        body.get("viewStart").and_then(|x| x.as_f64())
    };
    Ok(
        json!({"converged": r.converged, "detectedPeriod": eff_period, "detectedFreqHz": eff_period.map(|p| 1.0 / p),
        "metrics": metrics_json(&r.metrics), "stats": stats_json(&r.stats),
        "diagnostics": diag_json(&r.diagnostics), "waveform": peak_downsample(&r.samples, &r.probe_names, &r.probe_series, maxp, t_win)}),
    )
}

async fn api_transient(body: ExtractJson<Value>) -> Result<Json<Value>, ApiErr> {
    let body = body.0;
    Ok(Json(run_blocking_sim(move || api_transient_sync(body)).await?))
}

fn ac_json(mode: &str, ac: &AcResult, source_label: &str, output_node: &str) -> Value {
    let pts: Vec<Value> = ac.points.iter().map(|p| json!({"freqHz": p.freq_hz, "magDb": p.mag_db, "phaseDeg": p.phase_deg, "re": p.re, "im": p.im})).collect();
    json!({"mode": mode, "sourceLabel": source_label, "outputNode": output_node,
        "converged": ac.converged, "points": pts, "dcGainDb": ac.dc_gain_db,
        "resonantPeakHz": ac.resonant_peak_hz, "maxMagDb": ac.max_mag_db, "fcHz": ac.fc_hz,
        "phaseMarginDeg": ac.phase_margin_deg, "gainMarginDb": ac.gain_margin_db,
        "fswHz": ac.fsw_hz, "nyquistHz": ac.nyquist_hz,
        "aliasedBeyondNyquist": ac.aliased_beyond_nyquist,
        "diagnostics": diag_json(&ac.diagnostics)})
}

fn api_ac_sync(body: Value) -> Result<Value, ApiErr> {
    let mut ir = circuit_from_body(&body).map_err(bad)?;
    apply_overrides(&mut ir, body.get("overrides"));
    let diags = velopwl_ir::validate(&ir);
    if !diags.is_empty() {
        return Ok(json!({"converged": false, "points": [], "diagnostics": diag_json(&diags)}));
    }
    let net = make_net(&ir).map_err(bad)?;
    let requested = body.get("mode").and_then(|x| x.as_str()).unwrap_or("auto");
    let chosen = if requested == "auto" {
        if net.primary_bode_probe().is_some() {
            "loop_gain"
        } else if has_control(&ir) {
            "gvr"
        } else {
            "gvd"
        }
    } else {
        requested
    };
    let p = pop_auto(&net);
    let mut opt = stability_svc::default_ac_options_for(&net, &p);
    if let Some(raw) = body.get("fStart") {
        if !raw.is_null() {
            let Some(x) = raw.as_f64() else {
                return Err(bad("fStart must be a finite positive number"));
            };
            opt.f_start = x;
        }
    }
    if let Some(raw) = body.get("fStop") {
        if !raw.is_null() {
            let Some(x) = raw.as_f64() else {
                return Err(bad("fStop must be a finite positive number"));
            };
            opt.f_stop = x;
        }
    }
    if let Some(raw) = body.get("pointsPerDecade") {
        if !raw.is_null() {
            let Some(x) = raw.as_u64() else {
                return Err(bad("pointsPerDecade must be an integer in 1..=200"));
            };
            if x == 0 || x > 200 {
                return Err(bad(format!("pointsPerDecade must be in 1..=200 (got {x})")));
            }
            opt.points_per_decade = x as u32;
        }
    }
    if !(opt.f_start.is_finite() && opt.f_stop.is_finite() && opt.f_start > 0.0 && opt.f_stop > opt.f_start) {
        return Err(bad(format!(
            "invalid AC frequency range: fStart={}, fStop={} (require 0 < fStart < fStop)",
            opt.f_start, opt.f_stop
        )));
    }
    let est_points = ((opt.f_stop / opt.f_start).log10() * (opt.points_per_decade as f64)).ceil();
    if !est_points.is_finite() || est_points > 2000.0 {
        return Err(bad(format!(
            "AC sweep requests too many points ({est_points:.0} > max 2000); lower pointsPerDecade or narrow frequency span"
        )));
    }
    let sid_req = body
        .get("sourceId")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let probe_id_req = body
        .get("probeId")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let sid = sid_req.map(|s| s.to_string()).unwrap_or_else(|| {
        net.ac_sources
            .first()
            .map(|a| a.id.clone())
            .or_else(|| {
                ir.elements.iter().find_map(|e| match e {
                    velopwl_ir::Element::Vsource { id, .. } if id.to_ascii_uppercase().contains("REF") => {
                        Some(id.clone())
                    }
                    _ => None,
                })
            })
            .unwrap_or_else(|| "VREF".to_string())
    });
    let out_node_req = body.get("outputNode").and_then(|x| x.as_str());
    let out_node = out_node_req.map(|s| s.to_string()).unwrap_or_else(|| {
        net.node_names
            .get(net.output_node_index())
            .cloned()
            .unwrap_or_else(|| "vout".to_string())
    });
    let (ac, src_label, resolved_out) = match chosen {
        "gvr" => (
            sweep_vsource_to_node(&net, &p, &sid, out_node_req, &opt),
            format!("V({sid})"),
            out_node,
        ),
        "gvg" => {
            let vin = sid_req
                .map(str::to_string)
                .or_else(|| net.input_vsource_id())
                .unwrap_or_else(|| "V1".to_string());
            (
                sweep_audio_susceptibility(&net, &p, Some(&vin), out_node_req, &opt),
                format!("Vin({vin})"),
                out_node,
            )
        }
        "zout" => {
            let zsrc = sid_req.filter(|id| {
                net.devices
                    .iter()
                    .any(|d| matches!(d, velopwl_core::netlist::Device::Isource { id: did, .. } if did == id))
            });
            let lbl = zsrc
                .map(|id| format!("I({id})"))
                .unwrap_or_else(|| format!("I_inj({out_node})"));
            (
                sweep_output_impedance(&net, &p, zsrc, out_node_req, &opt),
                lbl,
                out_node,
            )
        }
        "loop_gain" => {
            if let Some(probe) = probe_id_req
                .and_then(|id| net.find_bode_probe(id))
                .or_else(|| net.primary_bode_probe())
            {
                let res = sweep_bode_probe_loop_gain(&net, &p, Some(&probe.id), &opt);
                let lbl = format!("Bode({}: -v({})/v({}))", probe.id, probe.num_name, probe.den_name);
                (res, lbl, probe.num_name.clone())
            } else {
                (
                    sweep_loop_gain_to_node(&net, &p, &sid, out_node_req, &opt),
                    format!("Loop({sid})"),
                    out_node,
                )
            }
        }
        _ => (
            sweep_control_to_node(&net, &p, out_node_req, &opt),
            "Duty(SW)".to_string(),
            out_node,
        ),
    };
    Ok(ac_json(chosen, &ac, &src_label, &resolved_out))
}

async fn api_ac(body: ExtractJson<Value>) -> Result<Json<Value>, ApiErr> {
    let body = body.0;
    Ok(Json(run_blocking_sim(move || api_ac_sync(body)).await?))
}

fn api_sweep_sync(body: Value) -> Result<Value, ApiErr> {
    use rayon::prelude::*;
    let ir = circuit_from_body(&body).map_err(bad)?;
    let param = body
        .get("param")
        .and_then(|x| x.as_str())
        .ok_or_else(|| bad("missing param"))?
        .to_string();
    let vals: Vec<f64> = body
        .get("values")
        .and_then(|x| x.as_array())
        .ok_or_else(|| bad("missing values"))?
        .iter()
        .map(|x| x.as_f64().ok_or_else(|| bad("sweep values must be numbers")))
        .collect::<Result<_, _>>()?;
    if vals.len() > 2000 || !ir.parameters.contains_key(&param) {
        return Err(bad("unknown sweep parameter or more than 2000 points"));
    }
    if vals.is_empty() {
        return Err(bad("values must be non-empty"));
    }
    let analysis = body
        .get("analysis")
        .and_then(|x| x.as_str())
        .unwrap_or("pop")
        .to_string();
    let t0 = Instant::now();
    let token = velopwl_core::cancellation::Token::current();
    let results: Vec<Value> = vals
        .par_iter()
        .map(|&val| {
            let _scope = token.as_ref().map(|t| t.enter());
            if token.as_ref().is_some_and(|t| t.cancelled()) {
                return Value::Null;
            }
            let mut ir2 = ir.clone();
            ir2.parameters.insert(param.clone(), val);
            let net = match make_net(&ir2) {
                Ok(n) => n,
                Err(e) => return json!({"value": val, "converged": false, "error": e}),
            };
            let p = pop_auto(&net);
            let mut item = json!({"value": val, "converged": p.converged, "mode": p.metrics.mode,
            "voutAvg": p.metrics.vout_avg, "voutRipplePp": p.metrics.vout_ripple_pp,
            "ilPeak": p.metrics.il_peak, "ilValley": p.metrics.il_valley,
            "diagnostics": diag_json(&p.diagnostics)});
            if analysis == "ac" {
                let ac = sweep_control_to_output(&net, &p, &AcOptions::default());
                item["dcGainDb"] = json!(ac.dc_gain_db);
                item["fcHz"] = json!(ac.fc_hz);
                item["phaseMarginDeg"] = json!(ac.phase_margin_deg);
            }
            item
        })
        .collect();
    Ok(
        json!({"elapsedMs": t0.elapsed().as_secs_f64() * 1000.0, "param": param, "analysis": analysis, "results": results}),
    )
}

async fn api_sweep(body: ExtractJson<Value>) -> Result<Json<Value>, ApiErr> {
    let body = body.0;
    Ok(Json(run_blocking_sim(move || api_sweep_sync(body)).await?))
}

async fn api_import(body: ExtractJson<Value>) -> Result<Json<Value>, ApiErr> {
    let mode = body.get("mode").and_then(|x| x.as_str()).unwrap_or("");
    match mode {
        "spice" | "sxsch" | "sxcmp" | "sxsmp" | "wxsch" => {
            let file_name = body
                .get("name")
                .and_then(|x| x.as_str())
                .or_else(|| body.get("path").and_then(|x| x.as_str()))
                .unwrap_or("imported-schematic");
            let text = if let Some(t) = body.get("text").and_then(|x| x.as_str()) {
                t.to_string()
            } else if body.get("path").and_then(|x| x.as_str()).is_some() {
                return Err(bad(
                    "path imports are disabled over HTTP; send schematic text instead",
                ));
            } else {
                return Err(bad("import needs text"));
            };
            if text.trim().is_empty() {
                return Err(bad("导入内容为空，请粘贴有效的 SPICE 或 SIMPLIS 网表文本"));
            }
            if mode != "spice" || velopwl_importer::is_sxsch_content(&text) {
                let res = velopwl_importer::import_sxsch(&text, file_name).map_err(bad)?;
                let mut diags = velopwl_ir::validate(&res.circuit);
                for w in &res.warnings {
                    diags.push(velopwl_ir::Diagnostic::warning("IMP-W001", w.clone()));
                }
                let els = serde_json::to_value(&res.circuit.elements).unwrap_or(Value::Null);
                let cir = serde_json::to_value(&res.circuit).unwrap_or(Value::Null);
                return Ok(Json(json!({
                    "ok": true,
                    "elements": els,
                    "circuit": cir,
                    "metadata": {"format": "sxsch", "name": res.circuit.meta.name, "warnings": res.warnings},
                    "diagnostics": diag_json(&diags)
                })));
            }
            let r = velopwl_importer::import_spice(&text);
            let ok = r.ok && !r.elements.is_empty();
            let cir = if ok {
                r.circuit
                    .map(|c| serde_json::to_value(c).unwrap_or(Value::Null))
                    .unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            Ok(Json(
                json!({"ok": ok, "elements": serde_json::to_value(&r.elements).unwrap_or(Value::Null),
                "circuit": cir, "metadata": r.metadata, "diagnostics": diag_json(&r.diagnostics)}),
            ))
        }
        "datasheet" => {
            let specv = body
                .get("spec")
                .cloned()
                .ok_or_else(|| bad("datasheet needs spec"))?;
            let spec: velopwl_importer::DatasheetSpec =
                serde_json::from_value(specv).map_err(|e| bad(e.to_string()))?;
            let f = velopwl_importer::fit_datasheet(&spec);
            Ok(Json(
                json!({"ok": f.ok, "elements": serde_json::to_value(&f.elements).unwrap_or(Value::Null),
                "metadata": f.metadata, "diagnostics": diag_json(&f.diagnostics)}),
            ))
        }
        _ => Err(bad("mode must be spice, sxsch, sxcmp, wxsch, or datasheet")),
    }
}

fn api_stability_sync(body: Value) -> Result<Value, ApiErr> {
    let mut ir = circuit_from_body(&body).map_err(bad)?;
    apply_overrides(&mut ir, body.get("overrides"));
    let d = velopwl_ir::validate(&ir);
    if !d.is_empty() {
        return Ok(json!({"valid": false, "diagnostics": diag_json(&d), "stability": Value::Null}));
    }
    let (pop, st) = stability_svc::run_full_stability(&ir).map_err(bad)?;
    Ok(json!({
        "valid": true,
        "metrics": metrics_json(&pop.metrics),
        "stability": serde_json::to_value(&st).unwrap_or(Value::Null),
        "diagnostics": diag_json(&pop.diagnostics)
    }))
}

async fn api_stability(body: ExtractJson<Value>) -> Result<Json<Value>, ApiErr> {
    let body = body.0;
    Ok(Json(run_blocking_sim(move || api_stability_sync(body)).await?))
}

async fn api_montecarlo(body: ExtractJson<Value>) -> Result<Json<Value>, ApiErr> {
    let ir = circuit_from_body(&body).map_err(bad)?;
    let req: velopwl_core::montecarlo::MonteCarloRequest = serde_json::from_value(body.0.clone())
        .map_err(|e| bad(format!("invalid montecarlo request: {e}")))?;
    let res =
        run_blocking_sim(move || velopwl_core::montecarlo::run_monte_carlo(&ir, &req).map_err(bad)).await?;
    Ok(Json(serde_json::to_value(&res).unwrap_or(Value::Null)))
}

// ── Live Canvas Workspace API (shared by Web LLM Agent & velopwl-mcp) ────────

async fn api_canvas_get(State(state): State<AppState>) -> Json<Value> {
    let guard = state.canvas.read().unwrap();
    let cir = guard.as_ref().and_then(|c| serde_json::to_value(c).ok());
    Json(json!({ "circuit": cir }))
}

async fn api_canvas_sync(
    State(state): State<AppState>,
    body: ExtractJson<Value>,
) -> Result<Json<Value>, ApiErr> {
    let ir = circuit_from_body(&body).map_err(bad)?;
    *state.canvas.write().unwrap() = Some(ir);
    Ok(Json(json!({ "ok": true })))
}

#[derive(serde::Deserialize, Default)]
struct ScopeSessionQuery {
    #[serde(default)]
    session: Option<String>,
}

fn normalize_scope_session(raw: Option<&str>) -> String {
    let s = raw.unwrap_or("default").trim();
    if s.is_empty() {
        "default".to_string()
    } else {
        s.chars().take(64).collect()
    }
}

async fn api_scope_snapshot_get(
    State(state): State<AppState>,
    Query(q): Query<ScopeSessionQuery>,
) -> Json<Value> {
    let sid = normalize_scope_session(q.session.as_deref());
    let map = state.scope_snapshots.read().unwrap();
    let snap = map.get(&sid).cloned();
    Json(json!({ "session": sid, "snapshot": snap }))
}

async fn api_scope_snapshot_post(
    State(state): State<AppState>,
    Query(q): Query<ScopeSessionQuery>,
    ExtractJson(body): ExtractJson<Value>,
) -> Json<Value> {
    let sid = normalize_scope_session(
        q.session
            .as_deref()
            .or_else(|| body.get("session").and_then(|v| v.as_str())),
    );
    {
        let mut map = state.scope_snapshots.write().unwrap();
        if map.len() >= 32 && !map.contains_key(&sid) {
            if let Some(oldest) = map.keys().next().cloned() {
                map.remove(&oldest);
            }
        }
        map.insert(sid.clone(), body.clone());
    }
    let _ = state.tx.send(json!({
        "type": "scope_snapshot",
        "session": sid,
        "snapshot": body
    }));
    Json(json!({ "ok": true, "session": sid }))
}

fn ensure_canvas_circuit(state: &AppState) -> CircuitIR {
    if let Some(c) = state.canvas.read().unwrap().clone() {
        return c;
    }
    let c = velopwl_ir::edit::new_schematic("blank", "live-schematic");
    *state.canvas.write().unwrap() = Some(c.clone());
    c
}

fn broadcast_canvas(state: &AppState, action: &str, ir: &CircuitIR, sim: Option<Value>) {
    let mut payload = json!({
        "type": "canvas_sync",
        "action": action,
        "circuit": serde_json::to_value(ir).unwrap_or(Value::Null)
    });
    if let Some(s) = sim {
        payload["simulation"] = s;
    }
    let _ = state.tx.send(payload);
}

fn run_live_simulation(ir: &CircuitIR, mode: &str) -> Result<Value, String> {
    let diags = velopwl_ir::validate(ir);
    if !diags.is_empty() {
        return Ok(json!({
            "valid": false,
            "diagnostics": diag_json(&diags)
        }));
    }
    let net = make_net(ir)?;
    let mut out = json!({ "valid": true });

    if mode == "transient" {
        let tr = run_transient(&net);
        out["transient"] = json!({
            "converged": tr.converged,
            "metrics": metrics_json(&tr.metrics),
            "stats": stats_json(&tr.stats),
            "diagnostics": diag_json(&tr.diagnostics),
            "waveform": peak_downsample(&tr.samples, &tr.probe_names, &tr.probe_series, 4000, None)
        });
        return Ok(out);
    }

    let pop = pop_auto(&net);
    out["pop"] = pop_response(&net, &pop, true);

    if mode == "ac" || mode == "stability" || mode == "all" {
        let is_cl = has_control(ir);
        let sid = ir
            .elements
            .iter()
            .find_map(|e| match e {
                velopwl_ir::Element::Vsource { id, .. } if id.to_ascii_uppercase().contains("REF") => {
                    Some(id.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| "VREF".to_string());
        let out_node = net
            .node_names
            .get(net.output_node_index())
            .cloned()
            .unwrap_or_else(|| "vout".to_string());
        let ac_opt = stability_svc::default_ac_options_for(&net, &pop);
        let (ac_mode, ac, src_label) = if let Some(probe) = net.primary_bode_probe() {
            (
                "loop_gain",
                sweep_bode_probe_loop_gain(&net, &pop, Some(&probe.id), &ac_opt),
                format!("Bode({}: -v({})/v({}))", probe.id, probe.num_name, probe.den_name),
            )
        } else if is_cl {
            (
                "loop_gain",
                sweep_loop_gain_to_node(&net, &pop, &sid, None, &ac_opt),
                format!("Loop({sid})"),
            )
        } else {
            (
                "gvd",
                sweep_control_to_node(&net, &pop, None, &ac_opt),
                "Duty(SW)".to_string(),
            )
        };
        out["ac"] = ac_json(ac_mode, &ac, &src_label, &out_node);
        let stab = analyze_stability(&net, &pop, Some((ac_mode, &ac)));
        out["stability"] = serde_json::to_value(&stab).unwrap_or(Value::Null);
    } else {
        let stab = analyze_stability(&net, &pop, None);
        out["stability"] = serde_json::to_value(&stab).unwrap_or(Value::Null);
    }

    Ok(out)
}

async fn api_canvas_tool(
    State(state): State<AppState>,
    body: ExtractJson<Value>,
) -> Result<Json<Value>, ApiErr> {
    let name = body
        .get("name")
        .and_then(|x| x.as_str())
        .ok_or_else(|| bad("missing tool name"))?
        .to_string();
    let args = body.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let res = if matches!(name.as_str(), "run_step_response" | "optimize_design") {
        run_blocking_sim(move || execute_canvas_tool_sync(&state, &name, &args).map_err(bad)).await?
    } else {
        execute_canvas_tool(state, name, args).await.map_err(bad)?
    };
    Ok(Json(res))
}

pub(crate) async fn execute_canvas_tool(state: AppState, name: String, args: Value) -> Result<Value, String> {
    tokio::task::spawn_blocking(move || execute_canvas_tool_sync(&state, &name, &args))
        .await
        .map_err(|e| e.to_string())?
}

fn parse_and_normalize_circuit(raw: &Value) -> Result<CircuitIR, String> {
    let mut v = raw.clone();
    if let Some(obj) = v.as_object_mut() {
        obj.entry("schemaVersion".to_string())
            .or_insert_with(|| json!("0.1.0"));
        obj.entry("ground".to_string()).or_insert_with(|| json!("gnd"));
        obj.entry("nodes".to_string()).or_insert_with(|| json!(["gnd"]));
        obj.entry("signals".to_string()).or_insert_with(|| json!([]));
        obj.entry("parameters".to_string()).or_insert_with(|| json!({}));
        obj.entry("meta".to_string())
            .or_insert_with(|| json!({ "name": "ptc-circuit", "description": "" }));
        if !obj.contains_key("analyses") {
            obj.insert(
                "analyses".to_string(),
                json!([{
                    "id": "tran",
                    "kind": "transient",
                    "tStart": 0.0,
                    "tEnd": 200e-6,
                    "hInit": 2e-9,
                    "hMin": 1e-12,
                    "hMax": 20e-9,
                    "metricsWindowCycles": 5,
                    "probes": ["v(vout)", "i(L1)"]
                }]),
            );
        }
        if let Some(els) = obj.get_mut("elements").and_then(|x| x.as_array_mut()) {
            for el in els.iter_mut() {
                *el = velopwl_ir::edit::normalize_element_json(el.clone());
            }
        }
    }
    let mut ir = parse_circuit(&v)?;
    velopwl_ir::edit::sync_nets(&mut ir);
    Ok(ir)
}

pub(crate) fn execute_canvas_tool_sync(state: &AppState, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "get_schematic" => {
            let ir = ensure_canvas_circuit(&state);
            let diags = velopwl_ir::validate(&ir);
            Ok(json!({
                "valid": diags.is_empty(),
                "diagnostics": diag_json(&diags),
                "circuit": serde_json::to_value(&ir).unwrap_or(Value::Null)
            }))
        }
        "new_schematic" => {
            let tpl = args.get("template").and_then(|x| x.as_str()).unwrap_or("blank");
            let title = args
                .get("name")
                .and_then(|x| x.as_str())
                .unwrap_or("ai-schematic");
            let ir = velopwl_ir::edit::new_schematic(tpl, title);
            *state.canvas.write().unwrap() = Some(ir.clone());
            // A blank divider has no switching period. POP is inapplicable until built.
            let sim = if tpl == "blank" { None } else { run_live_simulation(&ir, "all").ok() };
            broadcast_canvas(&state, "new_schematic", &ir, sim.clone());
            Ok(json!({
                "ok": true,
                "name": title,
                "elements": ir.elements.len(),
                "nodes": ir.nodes,
                "simulation": sim
            }))
        }
        "set_schematic" => {
            let ir = parse_and_normalize_circuit(args.get("circuit").unwrap_or(args))?;
            let diags = velopwl_ir::validate(&ir);
            *state.canvas.write().unwrap() = Some(ir.clone());
            let sim = if diags.is_empty() {
                run_live_simulation(&ir, "all").ok()
            } else {
                None
            };
            broadcast_canvas(state, "set_schematic", &ir, sim.clone());
            Ok(json!({
                "ok": true,
                "valid": diags.is_empty(),
                "elements": ir.elements.len(),
                "nodes": ir.nodes,
                "signals": ir.signals,
                "diagnostics": diag_json(&diags),
                "simulation": sim
            }))
        }
        "batch_add_elements" => {
            let mut ir = ensure_canvas_circuit(state);
            let arr = args
                .get("elements")
                .and_then(|x| x.as_array())
                .ok_or("missing array argument: elements")?;
            let mut added = Vec::new();
            for el in arr {
                let id = velopwl_ir::edit::add_element(&mut ir, el.clone())?;
                added.push(id);
            }
            let diags = velopwl_ir::validate(&ir);
            *state.canvas.write().unwrap() = Some(ir.clone());
            broadcast_canvas(state, "batch_add_elements", &ir, None);
            Ok(json!({
                "ok": true,
                "added": added,
                "elements": ir.elements.len(),
                "valid": diags.is_empty(),
                "diagnostics": diag_json(&diags)
            }))
        }
        "run_ptc" => {
            let code = args
                .get("code")
                .and_then(|x| x.as_str())
                .ok_or("missing argument: code")?;
            let out = crate::ptc::execute_ptc_blocking(state.clone(), code.to_string());
            Ok(json!({
                "ok": out.ok,
                "result": out.result,
                "logs": out.logs,
                "toolCalls": out.tool_calls,
                "converged": out.converged,
                "solver_checks": out.solver_checks,
                "elapsedMs": out.elapsed_ms,
                "error": out.error
            }))
        }
        "get_workbench_guide" => {
            let topic = args.get("topic").and_then(|x| x.as_str()).unwrap_or("overview");
            Ok(crate::guide::lookup_guide(topic))
        }
        "guide_ui_action" => {
            let mut payload = json!({
                "type": "ui_guide",
                "action": args
            });
            if let Some(obj) = payload.as_object_mut() {
                if let Some(hint) = args.get("hint") {
                    obj.insert("hint".into(), hint.clone());
                }
            }
            let _ = state.tx.send(payload);
            Ok(json!({
                "ok": true,
                "applied": args
            }))
        }
        "add_element" => {
            let mut ir = ensure_canvas_circuit(&state);
            let el = args.get("element").cloned().unwrap_or(args.clone());
            let id = velopwl_ir::edit::add_element(&mut ir, el)?;
            let diags = velopwl_ir::validate(&ir);
            *state.canvas.write().unwrap() = Some(ir.clone());
            broadcast_canvas(&state, "add_element", &ir, None);
            Ok(json!({
                "ok": true,
                "id": id,
                "valid": diags.is_empty(),
                "diagnostics": diag_json(&diags)
            }))
        }
        "update_element" => {
            let mut ir = ensure_canvas_circuit(&state);
            let id = args
                .get("id")
                .and_then(|x| x.as_str())
                .ok_or("missing argument: id")?;
            let patch = args.get("patch").unwrap_or(&args);
            let new_id = velopwl_ir::edit::update_element(&mut ir, id, patch)?;
            let diags = velopwl_ir::validate(&ir);
            *state.canvas.write().unwrap() = Some(ir.clone());
            broadcast_canvas(&state, "update_element", &ir, None);
            Ok(json!({
                "ok": true,
                "id": new_id,
                "valid": diags.is_empty(),
                "diagnostics": diag_json(&diags)
            }))
        }
        "remove_element" => {
            let mut ir = ensure_canvas_circuit(&state);
            let id = args
                .get("id")
                .and_then(|x| x.as_str())
                .ok_or("missing argument: id")?;
            velopwl_ir::edit::remove_element(&mut ir, id)?;
            let diags = velopwl_ir::validate(&ir);
            *state.canvas.write().unwrap() = Some(ir.clone());
            broadcast_canvas(&state, "remove_element", &ir, None);
            Ok(json!({
                "ok": true,
                "removed": id,
                "valid": diags.is_empty(),
                "diagnostics": diag_json(&diags)
            }))
        }
        "connect_pins" => {
            let mut ir = ensure_canvas_circuit(&state);
            let src_id = args
                .get("src_id")
                .or_else(|| args.get("element_id"))
                .and_then(|x| x.as_str())
                .ok_or("missing argument: src_id")?;
            let src_pin = args
                .get("src_pin")
                .or_else(|| args.get("pin"))
                .and_then(|x| x.as_str())
                .ok_or("missing argument: src_pin")?;
            let dst_id = args.get("dst_id").and_then(|x| x.as_str());
            let dst_pin = args.get("dst_pin").and_then(|x| x.as_str());
            let net_name = args
                .get("net")
                .or_else(|| args.get("net_name"))
                .and_then(|x| x.as_str());
            let net = velopwl_ir::edit::connect_pins(&mut ir, src_id, src_pin, dst_id, dst_pin, net_name)?;
            let diags = velopwl_ir::validate(&ir);
            *state.canvas.write().unwrap() = Some(ir.clone());
            broadcast_canvas(&state, "connect_pins", &ir, None);
            Ok(json!({
                "ok": true,
                "net": net,
                "valid": diags.is_empty(),
                "diagnostics": diag_json(&diags)
            }))
        }
        "add_port" => {
            let mut ir = ensure_canvas_circuit(&state);
            let el_id = args
                .get("element_id")
                .or_else(|| args.get("id"))
                .and_then(|x| x.as_str())
                .ok_or("missing argument: element_id")?;
            let net = args
                .get("net")
                .or_else(|| args.get("signal"))
                .or_else(|| args.get("probe"))
                .and_then(|x| x.as_str())
                .ok_or("missing argument: net")?;
            let weight = args.get("weight").and_then(|x| x.as_f64());
            let desc = velopwl_ir::edit::add_port(&mut ir, el_id, net, weight)?;
            let diags = velopwl_ir::validate(&ir);
            *state.canvas.write().unwrap() = Some(ir.clone());
            broadcast_canvas(&state, "add_port", &ir, None);
            Ok(json!({
                "ok": true,
                "detail": desc,
                "valid": diags.is_empty(),
                "diagnostics": diag_json(&diags)
            }))
        }
        "set_parameter" => {
            let mut ir = ensure_canvas_circuit(&state);
            let param = args
                .get("param")
                .or_else(|| args.get("name"))
                .and_then(|x| x.as_str())
                .ok_or("missing argument: param")?;
            let val = args
                .get("value")
                .and_then(|x| x.as_f64())
                .ok_or("missing numeric argument: value")?;
            velopwl_ir::edit::set_parameter(&mut ir, param, val)?;
            *state.canvas.write().unwrap() = Some(ir.clone());
            let sim = run_live_simulation(&ir, "all").ok();
            broadcast_canvas(&state, "set_parameter", &ir, sim.clone());
            Ok(json!({
                "ok": true,
                "param": param,
                "value": val,
                "simulation": sim
            }))
        }
        "run_simulation" => {
            let ir = if let Some(c) = args.get("circuit") {
                let parsed = parse_circuit(c)?;
                *state.canvas.write().unwrap() = Some(parsed.clone());
                parsed
            } else {
                ensure_canvas_circuit(&state)
            };
            let mode = args.get("mode").and_then(|x| x.as_str()).unwrap_or("all");
            let sim = run_live_simulation(&ir, mode)?;
            broadcast_canvas(&state, "run_simulation", &ir, Some(sim.clone()));
            Ok(sim)
        }
        "analyze_stability" => {
            let ir = if let Some(c) = args.get("circuit") {
                parse_circuit(c)?
            } else {
                ensure_canvas_circuit(&state)
            };
            let diags = velopwl_ir::validate(&ir);
            if !diags.is_empty() {
                return Ok(json!({"valid": false, "diagnostics": diag_json(&diags)}));
            }
            let (pop, st) = stability_svc::run_full_stability(&ir)?;
            Ok(json!({
                "valid": true,
                "metrics": metrics_json(&pop.metrics),
                "stability": serde_json::to_value(&st).unwrap_or(Value::Null)
            }))
        }
        "run_monte_carlo" => {
            let ir = if let Some(c) = args.get("circuit") {
                parse_circuit(c)?
            } else {
                ensure_canvas_circuit(&state)
            };
            let req: velopwl_core::montecarlo::MonteCarloRequest =
                serde_json::from_value(args.clone()).map_err(|e| format!("invalid montecarlo args: {e}"))?;
            let res = velopwl_core::montecarlo::run_monte_carlo(&ir, &req)?;
            Ok(serde_json::to_value(&res).unwrap_or(Value::Null))
        }
        "design_compensator" => {
            let mut ir = if let Some(c) = args.get("circuit") {
                parse_circuit(c)?
            } else {
                ensure_canvas_circuit(&state)
            };
            apply_overrides(&mut ir, args.get("overrides"));
            let comp_type = args
                .get("comp_type")
                .or_else(|| args.get("type"))
                .and_then(|x| x.as_str())
                .unwrap_or("type3");
            let r1_ohm = args
                .get("r1_ohm")
                .or_else(|| args.get("r1_ref"))
                .and_then(|x| x.as_f64())
                .unwrap_or(10_000.0);
            let manual_fugf = args
                .get("f_ugf")
                .or_else(|| args.get("f_ugf_hz"))
                .and_then(|x| x.as_f64());
            let design = if let Some(f_ugf_hz) = manual_fugf {
                let (plant_pts, _) = velopwl_core::compensator::extract_plant_bode(&ir, 10.0, 500_000.0)
                    .unwrap_or_else(|_| (Vec::new(), 100_000.0));
                let spec = velopwl_core::compensator::CompensatorSpec {
                    comp_type: comp_type.to_string(),
                    f_ugf_hz,
                    f_z1_hz: args
                        .get("f_z1")
                        .or_else(|| args.get("f_z1_hz"))
                        .and_then(|x| x.as_f64()),
                    f_p1_hz: args
                        .get("f_p1")
                        .or_else(|| args.get("f_p1_hz"))
                        .and_then(|x| x.as_f64()),
                    f_z2_hz: args
                        .get("f_z2")
                        .or_else(|| args.get("f_z2_hz"))
                        .and_then(|x| x.as_f64()),
                    f_p2_hz: args
                        .get("f_p2")
                        .or_else(|| args.get("f_p2_hz"))
                        .and_then(|x| x.as_f64()),
                    r1_ohm,
                };
                let bom = velopwl_core::compensator::synthesize_rc_bom(&spec);
                let (p_fc, p_pm, p_gm) = velopwl_core::compensator::predict_loop_margins(&spec, &plant_pts);
                velopwl_core::compensator::CompDesignResult {
                    spec,
                    bom,
                    predicted_fc_hz: p_fc,
                    predicted_phase_margin_deg: p_pm,
                    predicted_gain_margin_db: p_gm,
                    phase_boost_deg: 0.0,
                    notes: vec!["Manual pole-zero specification".into()],
                }
            } else {
                let fsw = Netlist::from_ir(&ir)
                    .ok()
                    .and_then(|n| n.switching_period().map(|p| 1.0 / p))
                    .unwrap_or(100_000.0);
                let target_fc = args
                    .get("target_fc_hz")
                    .and_then(|x| x.as_f64())
                    .unwrap_or(fsw * 0.1);
                let target_pm = args.get("target_pm_deg").and_then(|x| x.as_f64()).unwrap_or(60.0);
                velopwl_core::compensator::design_compensator_closed_loop(
                    &ir, comp_type, target_fc, target_pm, r1_ohm,
                )
            };
            let apply = args.get("apply").and_then(|x| x.as_bool()).unwrap_or(false);
            let mut applied_id: Option<String> = None;
            let mut sim: Option<Value> = None;
            if apply {
                let cid = args.get("comp_id").and_then(|x| x.as_str());
                if let Ok(updated_id) =
                    velopwl_core::compensator::apply_compensator_to_ir(&mut ir, &design.spec, cid)
                {
                    applied_id = Some(updated_id);
                    *state.canvas.write().unwrap() = Some(ir.clone());
                    sim = run_live_simulation(&ir, "all").ok();
                    broadcast_canvas(&state, "design_compensator", &ir, sim.clone());
                }
            }
            Ok(json!({
                "ok": true,
                "design": serde_json::to_value(&design).unwrap_or(Value::Null),
                "applied_id": applied_id,
                "simulation": sim
            }))
        }
        "run_fft_spectrum" => {
            let ir = if let Some(c) = args.get("circuit") {
                parse_circuit(c)?
            } else {
                ensure_canvas_circuit(&state)
            };
            let signal = args.get("signal").and_then(|x| x.as_str()).unwrap_or("vout");
            let cycles = args.get("cycles").and_then(|x| x.as_u64()).unwrap_or(5) as usize;
            let n_bins = args.get("n_bins").and_then(|x| x.as_u64()).unwrap_or(512) as usize;
            let (t, y) = velopwl_core::compensator::extract_pop_waveform_series(&ir, signal, cycles)?;
            let fft = velopwl_core::compensator::compute_fft(&t, &y, n_bins)
                .ok_or_else(|| "FFT requires at least 8 samples".to_string())?;
            Ok(json!({
                "ok": true,
                "signal": signal,
                "cycles": cycles,
                "fft": serde_json::to_value(&fft).unwrap_or(Value::Null)
            }))
        }
        "measure_waveform" => {
            let ir = if let Some(c) = args.get("circuit") {
                parse_circuit(c)?
            } else {
                ensure_canvas_circuit(&state)
            };
            let signal = args.get("signal").and_then(|x| x.as_str()).unwrap_or("vout");
            let cycles = args.get("cycles").and_then(|x| x.as_u64()).unwrap_or(2) as usize;
            let t_a = args.get("t_a").and_then(|x| x.as_f64());
            let t_b = args.get("t_b").and_then(|x| x.as_f64());
            let (t, y) = velopwl_core::compensator::extract_pop_waveform_series(&ir, signal, cycles)?;
            let meas = velopwl_core::compensator::measure_series(signal, &t, &y, t_a, t_b)
                .ok_or_else(|| "measurement requires at least 2 samples".to_string())?;
            Ok(json!({
                "ok": true,
                "measurement": serde_json::to_value(&meas).unwrap_or(Value::Null)
            }))
        }
        "optimize_design" => {
            let mut ir = if let Some(c) = args.get("circuit") {
                parse_circuit(c)?
            } else {
                ensure_canvas_circuit(&state)
            };
            apply_overrides(&mut ir, args.get("overrides"));
            let req: velopwl_core::compensator::OptimizeRequest = serde_json::from_value(args.clone())
                .map_err(|e| format!("invalid optimize_design args: {e}"))?;
            let res = velopwl_core::compensator::optimize_design(&ir, &req)?;
            let apply = args.get("apply").and_then(|x| x.as_bool()).unwrap_or(false);
            let mut sim = None;
            if apply {
                *state.canvas.write().unwrap() = Some(res.optimized_ir.clone());
                sim = run_live_simulation(&res.optimized_ir, "all").ok();
                broadcast_canvas(&state, "optimize_design", &res.optimized_ir, sim.clone());
            }
            Ok(json!({
                "ok": true,
                "converged": res.converged,
                "evaluations": res.evaluations,
                "elapsed_ms": res.elapsed_ms,
                "best_params": res.best_params,
                "before": res.before,
                "after": res.after,
                "optimized_circuit": serde_json::to_value(&res.optimized_ir).unwrap_or(Value::Null),
                "applied": apply,
                "simulation": sim
            }))
        }
        "run_step_response" => {
            let mut ir = if let Some(c) = args.get("circuit") {
                parse_circuit(c)?
            } else {
                ensure_canvas_circuit(&state)
            };
            apply_overrides(&mut ir, args.get("overrides"));
            let req: velopwl_core::step::StepResponseRequest = serde_json::from_value(args.clone())
                .map_err(|e| format!("invalid run_step_response args: {e}"))?;
            let res = velopwl_core::step::run_step_response(&ir, &req)?;
            Ok(serde_json::to_value(&res).unwrap_or(Value::Null))
        }
        "transform_element" => {
            let mut ir = ensure_canvas_circuit(&state);
            let id = args
                .get("id")
                .and_then(|x| x.as_str())
                .ok_or("missing argument: id")?;
            let x = args.get("x").and_then(|v| v.as_f64());
            let y = args.get("y").and_then(|v| v.as_f64());
            let rot = args
                .get("rot")
                .or_else(|| args.get("rotation"))
                .and_then(|v| v.as_i64())
                .map(|v| v as i32);
            let flip_x = args
                .get("flip_x")
                .or_else(|| args.get("flipX"))
                .and_then(|v| v.as_bool());
            let flip_y = args
                .get("flip_y")
                .or_else(|| args.get("flipY"))
                .and_then(|v| v.as_bool());
            let layout = velopwl_ir::edit::transform_element(&mut ir, id, x, y, rot, flip_x, flip_y)?;
            *state.canvas.write().unwrap() = Some(ir.clone());
            broadcast_canvas(&state, "transform_element", &ir, None);
            Ok(json!({
                "ok": true,
                "id": id,
                "layout": serde_json::to_value(&layout).unwrap_or(Value::Null)
            }))
        }
        "set_regions" => {
            let mut canvas = state.canvas.write().unwrap();
            let ir = canvas.as_mut().ok_or("open a schematic first")?;
            velopwl_ir::edit::set_regions(ir, args)?;
            broadcast_canvas(state, "set_regions", ir, None);
            Ok(json!({"ok":true, "regions":ir.regions}))
        }
        "manage_subcircuit" => {
            let mut ir = ensure_canvas_circuit(&state);
            let action = args.get("action").and_then(|x| x.as_str()).unwrap_or("group");
            let gid = args
                .get("group_id")
                .or_else(|| args.get("id"))
                .and_then(|x| x.as_str());
            let gname = args.get("name").and_then(|x| x.as_str());
            let members: Option<Vec<String>> = args
                .get("members")
                .and_then(|x| x.as_array())
                .map(|arr| arr.iter().filter_map(|v| v.as_str().map(String::from)).collect());
            let collapsed = args.get("collapsed").and_then(|x| x.as_bool());
            let detail = velopwl_ir::edit::manage_subcircuit(
                &mut ir,
                action,
                gid,
                gname,
                members.as_deref(),
                collapsed,
            )?;
            *state.canvas.write().unwrap() = Some(ir.clone());
            broadcast_canvas(&state, "manage_subcircuit", &ir, None);
            Ok(json!({
                "ok": true,
                "detail": detail,
                "groups": serde_json::to_value(&ir.groups).unwrap_or(Value::Null)
            }))
        }
        "synthesize_converter" => {
            let spec: velopwl_core::design::DesignSpec =
                serde_json::from_value(args.clone()).map_err(|e| format!("invalid DesignSpec: {e}"))?;
            let apply = args.get("apply").and_then(|x| x.as_bool()).unwrap_or(true);
            let report = velopwl_core::design::synthesize_converter(&spec)?;
            if apply {
                *state.canvas.write().unwrap() = Some(report.circuit.clone());
                let sim = run_live_simulation(&report.circuit, "all").ok();
                broadcast_canvas(&state, "synthesize_converter", &report.circuit, sim);
            }
            Ok(json!({
                "ok": true,
                "applied": apply,
                "report": serde_json::to_value(&report).unwrap_or(Value::Null)
            }))
        }
        "generate_design_report" => {
            let ir = if args.get("circuit").is_some() {
                parse_circuit(&args["circuit"])?
            } else {
                ensure_canvas_circuit(&state)
            };
            let svg = args.get("schematic_svg").and_then(|x| x.as_str());
            let doc = velopwl_core::design::generate_design_report(&ir, svg)?;
            Ok(serde_json::to_value(&doc).unwrap_or(Value::Null))
        }
        "export_netlist" => {
            let ir = if args.get("circuit").is_some() {
                parse_circuit(&args["circuit"])?
            } else {
                ensure_canvas_circuit(&state)
            };
            let fmt = args.get("format").and_then(|x| x.as_str()).unwrap_or("spice");
            let exported = match fmt.to_ascii_lowercase().as_str() {
                "ltspice" | "asc" => velopwl_importer::export_ltspice_asc(&ir),
                "sxsch" | "sxcmp" | "sxsmp" | "wxsch" => velopwl_importer::export_sxsch(&ir, fmt),
                _ => velopwl_importer::export_spice_netlist(&ir),
            };
            Ok(serde_json::to_value(&exported).unwrap_or(Value::Null))
        }
        _ => Err(format!("unknown canvas tool: {name}")),
    }
}

fn ws_run(msg: &Value) -> Value {
    let t0 = Instant::now();
    let out = (|| -> Result<Value, String> {
        if msg.get("type").and_then(|x| x.as_str()) != Some("run") {
            return Err("type must be run".into());
        }
        let mut ir = parse_circuit(msg.get("circuit").ok_or("missing circuit")?)?;
        apply_overrides(&mut ir, msg.get("overrides"));
        apply_extra_probes(&mut ir, msg.get("extraProbes"));
        let net = make_net(&ir)?;
        let p = pop_auto(&net);
        let inc = msg
            .get("includeOneCycle")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        let mut v = json!({"type": "result", "pop": pop_response(&net, &p, inc)});
        let run_ac = msg.get("runAc").and_then(|x| x.as_bool()).unwrap_or(false);
        if run_ac {
            let req_mode = msg.get("acMode").and_then(|x| x.as_str()).unwrap_or("auto");
            let chosen = if req_mode == "auto" {
                if net.primary_bode_probe().is_some() {
                    "loop_gain"
                } else if has_control(&ir) {
                    "gvr"
                } else {
                    "gvd"
                }
            } else {
                req_mode
            };
            let ac_opt = stability_svc::default_ac_options_for(&net, &p);
            let sid_req = msg
                .get("sourceId")
                .and_then(|x| x.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let sid = sid_req.map(|s| s.to_string()).unwrap_or_else(|| {
                net.ac_sources
                    .first()
                    .map(|a| a.id.clone())
                    .or_else(|| {
                        ir.elements.iter().find_map(|e| match e {
                            velopwl_ir::Element::Vsource { id, .. }
                                if id.to_ascii_uppercase().contains("REF") =>
                            {
                                Some(id.clone())
                            }
                            _ => None,
                        })
                    })
                    .unwrap_or_else(|| "VREF".to_string())
            });
            let out_node_req = msg.get("outputNode").and_then(|x| x.as_str());
            let out_node = out_node_req.map(|s| s.to_string()).unwrap_or_else(|| {
                net.node_names
                    .get(net.output_node_index())
                    .cloned()
                    .unwrap_or_else(|| "vout".to_string())
            });
            let (ac, src_label) = match chosen {
                "gvr" => (
                    sweep_vsource_to_node(&net, &p, &sid, out_node_req, &ac_opt),
                    format!("V({sid})"),
                ),
                "gvg" => {
                    let vin = sid_req
                        .map(str::to_string)
                        .or_else(|| net.input_vsource_id())
                        .unwrap_or_else(|| "V1".to_string());
                    (
                        sweep_audio_susceptibility(&net, &p, Some(&vin), out_node_req, &ac_opt),
                        format!("Vin({vin})"),
                    )
                }
                "zout" => (
                    sweep_output_impedance(&net, &p, sid_req, out_node_req, &ac_opt),
                    format!("I_inj({out_node})"),
                ),
                "loop_gain" => {
                    if let Some(probe) = net.primary_bode_probe() {
                        (
                            sweep_bode_probe_loop_gain(&net, &p, Some(&probe.id), &ac_opt),
                            format!("Bode({}: -v({})/v({}))", probe.id, probe.num_name, probe.den_name),
                        )
                    } else {
                        (
                            sweep_loop_gain_to_node(&net, &p, &sid, out_node_req, &ac_opt),
                            format!("Loop({sid})"),
                        )
                    }
                }
                _ => (
                    sweep_control_to_node(&net, &p, out_node_req, &ac_opt),
                    "Duty(SW)".to_string(),
                ),
            };
            v["ac"] = ac_json(chosen, &ac, &src_label, &out_node);
        }
        v["elapsedMs"] = json!(t0.elapsed().as_secs_f64() * 1000.0);
        Ok(v)
    })();
    out.unwrap_or_else(|e| json!({"type": "error", "message": e}))
}

async fn ws_sim(State(state): State<AppState>, ws: WebSocketUpgrade) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, state))
}

async fn handle_socket(mut socket: WebSocket, state: AppState) {
    let mut rx = state.tx.subscribe();
    loop {
        tokio::select! {
            incoming = socket.recv() => {
                let Some(Ok(msg)) = incoming else { break; };
                match msg {
                    Message::Text(txt) => {
                        let v: Value = match serde_json::from_str(txt.as_str()) {
                            Ok(v) => v,
                            Err(e) => json!({"type":"error","message":e.to_string()}),
                        };
                        let res = if v.get("type").and_then(|x| x.as_str()) == Some("run") {
                            tokio::task::spawn_blocking(move || ws_run(&v))
                                .await
                                .unwrap_or_else(|e| json!({"type":"error","message":e.to_string()}))
                        } else {
                            json!({"type":"error","message":"unknown message"})
                        };
                        if socket
                            .send(Message::Text(serde_json::to_string(&res).unwrap().into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            live = rx.recv() => {
                if let Ok(event) = live {
                    if socket
                        .send(Message::Text(serde_json::to_string(&event).unwrap().into()))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }
    }
}

async fn no_cache_html(req: axum::http::Request<axum::body::Body>, next: Next) -> axum::response::Response {
    let path = req.uri().path().to_string();
    let mut resp = next.run(req).await;
    if path == "/" || path.ends_with(".html") {
        resp.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache, no-store, must-revalidate"),
        );
    }
    resp
}

async fn api_design_synthesize(ExtractJson(body): ExtractJson<Value>) -> Result<Json<Value>, ApiErr> {
    let res = run_blocking_sim(move || {
        let spec: velopwl_core::design::DesignSpec =
            serde_json::from_value(body).map_err(|e| bad(format!("invalid design spec: {e}")))?;
        let report = velopwl_core::design::synthesize_converter(&spec).map_err(bad)?;
        Ok(serde_json::to_value(&report).unwrap_or(Value::Null))
    })
    .await?;
    Ok(Json(res))
}

async fn api_design_report(ExtractJson(body): ExtractJson<Value>) -> Result<Json<Value>, ApiErr> {
    let res = run_blocking_sim(move || {
        let mut ir = circuit_from_body(&body).map_err(bad)?;
        apply_overrides(&mut ir, body.get("overrides"));
        let svg = body.get("schematicSvg").and_then(|x| x.as_str());
        let doc = velopwl_core::design::generate_design_report(&ir, svg).map_err(bad)?;
        Ok(serde_json::to_value(&doc).unwrap_or(Value::Null))
    })
    .await?;
    Ok(Json(res))
}

async fn api_export_netlist(ExtractJson(body): ExtractJson<Value>) -> Result<Json<Value>, ApiErr> {
    let res = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let mut ir = circuit_from_body(&body)?;
        apply_overrides(&mut ir, body.get("overrides"));
        let fmt = body.get("format").and_then(|x| x.as_str()).unwrap_or("spice");
        let exported = match fmt.to_ascii_lowercase().as_str() {
            "ltspice" | "asc" => velopwl_importer::export_ltspice_asc(&ir),
            "sxsch" | "sxcmp" | "sxsmp" | "wxsch" => velopwl_importer::export_sxsch(&ir, fmt),
            _ => velopwl_importer::export_spice_netlist(&ir),
        };
        Ok(serde_json::to_value(&exported).unwrap_or(Value::Null))
    })
    .await
    .map_err(|e| bad(e.to_string()))?
    .map_err(bad)?;
    Ok(Json(res))
}

/// Locate bundled static `web/` or dev `web/dist/` directory relative to the running executable or CWD.
pub fn discover_static_dir() -> Option<PathBuf> {
    if let Ok(d) = std::env::var("VELOPWL_STATIC_DIR") {
        let p = PathBuf::from(d);
        if p.join("index.html").is_file() {
            return Some(p);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for cand in [dir.join("web"), dir.join("web").join("dist")] {
                if cand.join("index.html").is_file() {
                    return Some(cand);
                }
            }
            if let Some(repo_root) = dir.parent().and_then(|p| p.parent()) {
                let dev_dist = repo_root.join("web").join("dist");
                if dev_dist.join("index.html").is_file() {
                    return Some(dev_dist);
                }
            }
        }
    }
    let cwd_dist = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("web")
        .join("dist");
    if cwd_dist.join("index.html").is_file() {
        return Some(cwd_dist);
    }
    None
}

async fn serve_index_html(State(state): State<AppState>) -> Response {
    let Some(dir) = state.static_dir.as_ref() else {
        return (StatusCode::NOT_FOUND, "static UI is not bundled").into_response();
    };
    let path = dir.join("index.html");
    let Ok(html) = std::fs::read_to_string(&path) else {
        return (StatusCode::NOT_FOUND, "index.html not found").into_response();
    };
    index_response(html, &state.api_token)
}

fn index_response(mut html: String, token: &str) -> Response {
    let meta = format!("<meta name=\"velopwl-token\" content=\"{}\" />", token);
    if let Some(idx) = html.find("</head>") {
        html.insert_str(idx, &meta);
    } else {
        html.insert_str(0, &meta);
    }
    let mut resp = (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("no-cache, no-store, must-revalidate"),
            ),
        ],
        html,
    )
        .into_response();
    resp.headers_mut()
        .insert(header::SET_COOKIE, auth::session_cookie_header(token));
    resp
}

pub fn build_router(static_dir: Option<PathBuf>) -> Router {
    build_router_with_assets(static_dir, &[])
}

pub type WebAssets = &'static [(&'static str, &'static str, &'static [u8])];

pub fn build_router_with_assets(static_dir: Option<PathBuf>, assets: WebAssets) -> Router {
    let state = AppState::with_static_dir(static_dir.clone());
    let mut api = Router::new()
        .route("/api/health", get(health))
        .route("/api/session", get(auth::api_session))
        .route("/api/examples", get(examples))
        .route("/api/validate", post(api_validate))
        .route("/api/pop", post(api_pop))
        .route("/api/transient", post(api_transient))
        .route("/api/ac", post(api_ac))
        .route("/api/sweep", post(api_sweep))
        .route("/api/montecarlo", post(api_montecarlo))
        .route("/api/import", post(api_import))
        .route("/api/stability", post(api_stability))
        .route("/api/design/synthesize", post(api_design_synthesize))
        .route("/api/design/report", post(api_design_report))
        .route("/api/export/netlist", post(api_export_netlist))
        .route("/api/llm/status", get(llm::api_llm_status))
        .route(
            "/api/llm/config",
            get(llm::api_llm_get_config).post(llm::api_llm_save_config),
        )
        .route("/api/llm/models", post(llm::api_llm_models))
        .route("/api/llm/test", post(llm::api_llm_test))
        .route("/api/llm/chat", post(llm::api_llm_chat))
        .route("/api/agent/pi/check", post(pi_harness::submit_check))
        .route("/api/agent/pi/stream", post(pi_harness::api_pi_stream))
        .route("/api/plugins", get(plugins::api_plugins_list))
        .route("/api/plugins/toggle", post(plugins::api_plugins_toggle))
        .route("/api/plugins/install", post(plugins::api_plugins_install))
        .route("/api/plugins/sdk.js", get(plugins::api_plugins_sdk))
        .route(
            "/api/plugins/{id}",
            axum::routing::delete(plugins::api_plugins_delete),
        )
        .route("/api/plugins/{id}/asset/{*path}", get(plugins::api_plugins_asset))
        .route("/api/update/check", get(updater::api_update_check))
        .route("/api/update/apply", post(updater::api_update_apply))
        .route(
            "/api/projects",
            get(projects::api_projects_list).post(projects::api_projects_save),
        )
        .route("/api/projects/migrate", post(projects::api_projects_migrate))
        .route(
            "/api/projects/{id}",
            axum::routing::delete(projects::api_projects_delete),
        )
        .route(
            "/api/scope/snapshot",
            get(api_scope_snapshot_get).post(api_scope_snapshot_post),
        )
        .route("/api/canvas", get(api_canvas_get))
        .route("/api/canvas/sync", post(api_canvas_sync))
        .route("/api/canvas/tool", post(api_canvas_tool))
        .route("/ws/sim", get(ws_sim));
    if static_dir.is_some() {
        api = api
            .route("/", get(serve_index_html))
            .route("/index.html", get(serve_index_html));
    } else if !assets.is_empty() {
        // Serve only the files compiled into the desktop executable. Reuse the
        // same session bootstrap and request guards as the on-disk web bundle.
        api = api.fallback(get(
            move |State(state): State<AppState>, uri: axum::http::Uri| async move {
                let path = uri.path().strip_prefix('/').unwrap_or_default();
                let name = if path.is_empty() { "index.html" } else { path };
                let Some(&(_, mime, bytes)) = assets.iter().find(|(file, _, _)| *file == name) else {
                    return StatusCode::NOT_FOUND.into_response();
                };
                if name == "index.html" {
                    return index_response(String::from_utf8_lossy(bytes).into_owned(), &state.api_token);
                }
                ([(header::CONTENT_TYPE, mime)], bytes).into_response()
            },
        ));
    }
    let mut api = api.with_state(state);
    if let Some(dir) = static_dir {
        let index = dir.join("index.html");
        api = api.fallback_service(ServeDir::new(dir).not_found_service(ServeFile::new(index)));
    }
    api.layer(middleware::from_fn(no_cache_html))
        .layer(middleware::from_fn(auth::guard_local_requests))
        .layer(auth::cors_layer())
}

#[cfg(test)]
mod audit_regression_tests {
    use super::*;

    #[test]
    fn sxsch_roundtrip_preserves_numerical_simulation_for_ccm_and_type3_buck() {
        // Audit finding #4: CCM Buck & Type III Buck must simulate identically after .sxsch export -> import
        for (name, raw) in [
            (
                "m1_buck_12v5v_ccm",
                include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json"),
            ),
            (
                "m9_buck_type3_compensator",
                include_str!("../../../examples/m9_buck_type3_compensator.circuit.json"),
            ),
        ] {
            let orig: CircuitIR = serde_json::from_str(raw).unwrap();
            let orig_net = make_net(&orig).unwrap();
            let orig_pop = pop_auto(&orig_net);
            assert!(orig_pop.converged, "{name} original POP must converge");

            let exported = velopwl_importer::export_sxsch(&orig, "sxsch");
            assert!(
                exported.warnings.len() == 1 && exported.warnings[0].contains("POP 触发器"),
                "{name} export warnings: {:?}",
                exported.warnings
            );
            let re = velopwl_importer::import_sxsch(&exported.content, name).unwrap();
            let diags = velopwl_ir::validate(&re.circuit);
            assert!(
                diags.is_empty(),
                "{name} re-imported validation errors: {diags:?}"
            );

            let re_net = make_net(&re.circuit).expect("re-imported netlist must compile cleanly");
            let re_pop = pop_auto(&re_net);
            assert!(re_pop.converged, "{name} re-imported POP must converge");
            let dv = (orig_pop.metrics.vout_avg - re_pop.metrics.vout_avg).abs();
            assert!(
                dv < 2e-3,
                "{name} round-trip Vout mismatch: orig={:.6}V vs reimport={:.6}V (diff={:.4}V)",
                orig_pop.metrics.vout_avg,
                re_pop.metrics.vout_avg,
                dv
            );
        }
    }

    #[test]
    fn bundled_cot_template_regulates_and_stalled_discharge_never_reports_100pct_efficiency() {
        // Audit finding #5a: bundled COT Buck template must continuously switch and regulate at ~1.2V
        let raw = include_str!("../../../plugins/velopwl.cot-toolkit/templates/cot_buck_12v1v2.circuit.json");
        let ir: CircuitIR = serde_json::from_str(raw).unwrap();
        let net = make_net(&ir).unwrap();
        let tr = run_transient(&net);
        assert!(tr.converged);
        assert!(
            (tr.metrics.vout_avg - 1.20).abs() < 0.05,
            "COT template must regulate near 1.20V, got {:.4}V",
            tr.metrics.vout_avg
        );
        assert!(
            tr.metrics.efficiency_valid,
            "steady-state COT efficiency should be valid"
        );

        // Audit finding #5b: pure RC discharge with no switching period MUST NOT report fake 100% efficiency
        let discharge_ir: CircuitIR = serde_json::from_str(r#"{
            "schemaVersion": "0.1.0",
            "meta": { "name": "rc-discharge" },
            "ground": "gnd",
            "nodes": ["gnd", "vin", "vout"],
            "signals": [],
            "parameters": {},
            "elements": [
                { "kind": "vsource", "id": "V1", "p": "vin", "n": "gnd", "waveform": { "type": "dc", "value": 12.0 } },
                { "kind": "resistor", "id": "R_OFF", "p": "vin", "n": "vout", "r": 1e7 },
                { "kind": "capacitor", "id": "C1", "p": "vout", "n": "gnd", "c": 47e-6, "ic": 5.0 },
                { "kind": "resistor", "id": "RLOAD", "p": "vout", "n": "gnd", "r": 5.0 }
            ],
            "analyses": [{ "id": "tran", "kind": "transient", "tStart": 0, "tEnd": 100e-6, "hInit": 1e-8, "hMin": 1e-11, "hMax": 1e-6, "metricsWindowCycles": 5, "probes": ["v(vout)"] }]
        }"#).unwrap();
        let dnet = make_net(&discharge_ir).unwrap();
        let dtr = run_transient(&dnet);
        assert!(
            !dtr.metrics.efficiency_valid,
            "non-switching discharge must mark efficiency_valid=false"
        );
        assert!(
            dtr.metrics.efficiency_pct < 1.0,
            "non-switching discharge must never report 100% efficiency"
        );
    }
}
