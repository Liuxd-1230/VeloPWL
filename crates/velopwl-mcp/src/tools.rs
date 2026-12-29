//! velopwl-mcp core tool executor.  All tools accept a CircuitIR JSON object or a path.

use serde_json::{json, Value};
use std::time::Instant;
use velopwl_core::ac::{sweep_control_to_output, AcOptions};
use velopwl_core::metrics::Metrics;
use velopwl_core::netlist::Netlist;
use velopwl_core::pop::{solve_pop, solve_pop_with, state_labels, PopOptions};
use velopwl_core::transient::{run_transient, TransientResult};
use velopwl_ir::CircuitIR;

pub const TOOL_NAMES: [&str; 6] = [
    "validate_circuit",
    "run_transient",
    "run_pop",
    "run_ac_bode",
    "sweep_params",
    "import_model",
];

pub fn metrics_json(m: &Metrics) -> Value {
    json!({
        "mode": m.mode, "vout_avg": m.vout_avg, "vout_ripple_pp": m.vout_ripple_pp,
        "il_peak": m.il_peak, "il_valley": m.il_valley
    })
}

fn stats_json(s: &velopwl_core::transient::SolveStats) -> Value {
    json!({
        "steps": s.steps, "be_steps": s.be_steps, "tr_steps": s.tr_steps,
        "events": s.events, "lcp_calls": s.lcp_calls, "total_mode_pivots": s.total_mode_pivots,
        "max_mode_pivots": s.max_mode_pivots, "rejected_steps": s.rejected_steps,
        "diode_toggles": s.diode_toggles
    })
}

fn diag_json(d: &[velopwl_ir::Diagnostic]) -> Value {
    serde_json::to_value(d).unwrap_or_else(|_| json!([]))
}

pub fn get_circuit(args: &Value) -> Result<CircuitIR, String> {
    if let Some(c) = args.get("circuit") {
        return serde_json::from_value(c.clone()).map_err(|e| format!("invalid circuit JSON: {e}"));
    }
    if let Some(p) = args.get("path").and_then(|v| v.as_str()) {
        let text = std::fs::read_to_string(p).map_err(|e| format!("cannot read path {p}: {e}"))?;
        return serde_json::from_str(&text).map_err(|e| format!("invalid circuit JSON in {p}: {e}"));
    }
    Err("missing required argument: circuit or path".into())
}

fn waveform_from_samples(samples: &[velopwl_core::metrics::Sample], max_points: usize) -> Value {
    let n = samples.len();
    let mut idx: Vec<usize> = Vec::new();
    if max_points >= n || n == 0 {
        idx.extend(0..n);
    } else if max_points == 1 {
        idx.push(n - 1);
    } else {
        for k in 0..max_points {
            let i = ((k as f64) * ((n - 1) as f64) / ((max_points - 1) as f64)).round() as usize;
            if idx.last() != Some(&i) {
                idx.push(i);
            }
        }
    }
    let t: Vec<f64> = idx.iter().map(|&i| samples[i].t).collect();
    let vout: Vec<f64> = idx.iter().map(|&i| samples[i].vout).collect();
    let il: Vec<f64> = idx.iter().map(|&i| samples[i].il).collect();
    let iin: Vec<f64> = idx.iter().map(|&i| samples[i].iin).collect();
    json!({"t": t, "vout": vout, "il": il, "iin": iin, "n_points": idx.len(), "source_points": n})
}

fn summary_of(ir: &CircuitIR) -> Value {
    json!({
        "name": ir.meta.name, "nodes": ir.nodes.len(), "elements": ir.elements.len(),
        "parameters": ir.parameters.len(), "analyses": ir.analyses.len()
    })
}

pub fn validate_circuit(args: &Value) -> Result<Value, String> {
    let ir = get_circuit(args)?;
    let diags = velopwl_ir::validate(&ir);
    let valid = diags.is_empty();
    Ok(json!({"valid": valid, "diagnostics": diag_json(&diags), "summary": summary_of(&ir)}))
}

pub fn run_transient_tool(args: &Value) -> Result<Value, String> {
    let ir = get_circuit(args)?;
    let diags = velopwl_ir::validate(&ir);
    if !diags.is_empty() {
        return Ok(
            json!({"converged": false, "metrics": null, "stats": null, "diagnostics": diag_json(&diags)}),
        );
    }
    let net = Netlist::from_ir(&ir).map_err(|e| format!("compile error: {e}"))?;
    let r: TransientResult = run_transient(&net);
    let maxpts = args
        .get("max_waveform_points")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let mut out = json!({
        "converged": r.converged, "metrics": metrics_json(&r.metrics), "stats": stats_json(&r.stats),
        "diagnostics": diag_json(&r.diagnostics)
    });
    if maxpts > 0 {
        out["waveform"] = waveform_from_samples(&r.samples, maxpts);
    }
    Ok(out)
}

pub fn run_pop_tool(args: &Value) -> Result<Value, String> {
    let ir = get_circuit(args)?;
    let net = Netlist::from_ir(&ir).map_err(|e| format!("compile error: {e}"))?;
    let mut opt = PopOptions::default();
    if let Some(v) = args.get("tol").and_then(|v| v.as_f64()) {
        opt.tol = v;
    }
    if let Some(v) = args.get("max_iter").and_then(|v| v.as_u64()) {
        opt.max_iter = v as u32;
    }
    let p = solve_pop_with(&net, &opt);
    let mut out = json!({
        "converged": p.converged, "iterations": p.iterations, "residual_norm": p.residual_norm,
        "elapsed_ms": p.elapsed_ms, "steady_state_vec": p.steady_state_vec,
        "state_labels": state_labels(&net), "metrics": metrics_json(&p.metrics),
        "diagnostics": diag_json(&p.diagnostics)
    });
    if args
        .get("include_one_cycle")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        out["one_cycle_waveform"] = waveform_from_samples(&p.one_cycle_samples, usize::MAX);
    }
    Ok(out)
}

pub fn run_ac_bode_tool(args: &Value) -> Result<Value, String> {
    let ir = get_circuit(args)?;
    let net = Netlist::from_ir(&ir).map_err(|e| format!("compile error: {e}"))?;
    let pop = solve_pop(&net);
    let mut opt = AcOptions::default();
    if let Some(v) = args.get("f_start").and_then(|v| v.as_f64()) {
        opt.f_start = v;
    }
    if let Some(v) = args.get("f_stop").and_then(|v| v.as_f64()) {
        opt.f_stop = v;
    }
    if let Some(v) = args.get("points_per_decade").and_then(|v| v.as_u64()) {
        opt.points_per_decade = v as u32;
    }
    let ac = sweep_control_to_output(&net, &pop, &opt);
    let include = args
        .get("include_points")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let mut diags = serde_json::to_value(&pop.diagnostics).unwrap_or_else(|_| json!([]));
    if let Some(a) = diags.as_array_mut() {
        if let Value::Array(b) = diag_json(&ac.diagnostics) {
            a.extend(b);
        }
    }
    let mut out = json!({
        "converged": pop.converged && ac.converged, "pop_iterations": pop.iterations,
        "pop_elapsed_ms": pop.elapsed_ms, "dc_gain_db": ac.dc_gain_db,
        "resonant_peak_hz": ac.resonant_peak_hz, "max_mag_db": ac.max_mag_db,
        "fc_hz": ac.fc_hz, "phase_margin_deg": ac.phase_margin_deg,
        "gain_margin_db": ac.gain_margin_db, "diagnostics": diags
    });
    if include {
        let pts: Vec<Value> = ac
            .points
            .iter()
            .map(|p| {
                json!({
                    "freq_hz": p.freq_hz, "mag_db": p.mag_db, "phase_deg": p.phase_deg,
                    "re": p.re, "im": p.im
                })
            })
            .collect();
        out["points"] = Value::Array(pts);
    }
    Ok(out)
}

pub fn sweep_params_tool(args: &Value) -> Result<Value, String> {
    use rayon::prelude::*;
    let ir = get_circuit(args)?;
    let param = args
        .get("param")
        .and_then(|v| v.as_str())
        .ok_or("missing argument: param")?
        .to_string();
    let vals: Vec<f64> = args
        .get("values")
        .and_then(|v| v.as_array())
        .ok_or("missing argument: values")?
        .iter()
        .map(|v| v.as_f64().unwrap_or(f64::NAN))
        .collect();
    if vals.is_empty() {
        return Err("values must be non-empty".into());
    }
    let analysis = args
        .get("analysis")
        .and_then(|v| v.as_str())
        .unwrap_or("pop")
        .to_string();
    if analysis != "pop" && analysis != "ac" {
        return Err("analysis must be pop or ac".into());
    }
    let t0 = Instant::now();
    let out: Vec<Value> = vals
        .par_iter()
        .map(|&val| {
            let mut ir2 = ir.clone();
            ir2.parameters.insert(param.clone(), val);
            let net = match Netlist::from_ir(&ir2) {
                Ok(n) => n,
                Err(e) => return json!({"value": val, "converged": false, "mode": "", "error": e}),
            };
            let p = solve_pop(&net);
            let mut item = json!({
                "value": val, "converged": p.converged, "mode": p.metrics.mode,
                "vout_avg": p.metrics.vout_avg, "vout_ripple_pp": p.metrics.vout_ripple_pp,
                "il_peak": p.metrics.il_peak, "il_valley": p.metrics.il_valley,
                "diagnostics": diag_json(&p.diagnostics)
            });
            if analysis == "ac" {
                let ac = sweep_control_to_output(&net, &p, &AcOptions::default());
                item["dc_gain_db"] = json!(ac.dc_gain_db);
                item["fc_hz"] = json!(ac.fc_hz);
                item["phase_margin_deg"] = json!(ac.phase_margin_deg);
            }
            item
        })
        .collect();
    Ok(
        json!({"elapsed_ms": t0.elapsed().as_secs_f64() * 1000.0, "analysis": analysis, "param": param, "results": out}),
    )
}

pub fn import_model_tool(args: &Value) -> Result<Value, String> {
    let mode = args
        .get("mode")
        .and_then(|v| v.as_str())
        .ok_or("missing argument: mode")?;
    match mode {
        "spice" => {
            let text = if let Some(t) = args.get("text").and_then(|v| v.as_str()) {
                t.to_string()
            } else if let Some(p) = args.get("path").and_then(|v| v.as_str()) {
                std::fs::read_to_string(p).map_err(|e| format!("cannot read path {p}: {e}"))?
            } else {
                return Err("spice mode needs text or path".into());
            };
            let r = velopwl_importer::import_spice(&text);
            let els = serde_json::to_value(&r.elements).map_err(|e| e.to_string())?;
            let cir = match r.circuit {
                Some(c) => serde_json::to_value(c).map_err(|e| e.to_string())?,
                None => Value::Null,
            };
            Ok(
                json!({"ok": r.ok, "elements": els, "circuit": cir, "metadata": r.metadata,
                      "diagnostics": serde_json::to_value(&r.diagnostics).unwrap_or(Value::Null)}),
            )
        }
        "datasheet" => {
            let specv = args.get("spec").cloned().ok_or("datasheet mode needs spec")?;
            let spec: velopwl_importer::DatasheetSpec =
                serde_json::from_value(specv).map_err(|e| format!("bad spec: {e}"))?;
            let f = velopwl_importer::fit_datasheet(&spec);
            Ok(
                json!({"ok": f.ok, "elements": serde_json::to_value(&f.elements).map_err(|e| e.to_string())?,
                      "metadata": f.metadata, "diagnostics": serde_json::to_value(&f.diagnostics).unwrap_or(Value::Null)}),
            )
        }
        _ => Err("mode must be spice or datasheet".into()),
    }
}

pub fn execute(name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "validate_circuit" => validate_circuit(args),
        "run_transient" => run_transient_tool(args),
        "run_pop" => run_pop_tool(args),
        "run_ac_bode" => run_ac_bode_tool(args),
        "sweep_params" => sweep_params_tool(args),
        "import_model" => import_model_tool(args),
        _ => Err(format!("unknown tool: {name}")),
    }
}
