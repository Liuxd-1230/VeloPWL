//! velopwl-mcp core tool executor: simulation + live schematic drawing & editing bridge.

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use velopwl_core::ac::{
    sweep_audio_susceptibility, sweep_bode_probe_loop_gain, sweep_control_to_output,
    sweep_loop_gain, sweep_output_impedance, sweep_vsource_to_output, AcOptions,
};
use velopwl_core::metrics::Metrics;
use velopwl_core::netlist::Netlist;
use velopwl_core::pop::{solve_pop, solve_pop_with, state_labels, PopOptions};
use velopwl_core::stability::analyze_stability;
use velopwl_core::transient::{run_transient, TransientResult};
use velopwl_ir::CircuitIR;

pub const TOOL_NAMES: [&str; 29] = [
    "validate_circuit",
    "run_transient",
    "run_pop",
    "run_ac_bode",
    "sweep_params",
    "import_model",
    "analyze_stability",
    "run_monte_carlo",
    "design_compensator",
    "run_fft_spectrum",
    "measure_waveform",
    "optimize_design",
    "run_step_response",
    "synthesize_converter",
    "generate_design_report",
    "export_netlist",
    "get_schematic",
    "new_schematic",
    "set_schematic",
    "add_element",
    "update_element",
    "remove_element",
    "connect_pins",
    "add_port",
    "set_parameter",
    "run_simulation",
    "transform_element",
    "set_regions",
    "manage_subcircuit",
];

static LOCAL_CANVAS: OnceLock<Mutex<Option<CircuitIR>>> = OnceLock::new();

fn local_canvas() -> &'static Mutex<Option<CircuitIR>> {
    LOCAL_CANVAS.get_or_init(|| Mutex::new(None))
}

/// If a local `velopwl-server` workbench is running, forward live canvas tools to it so
/// external MCP clients (Claude/Cursor/Codex/Antigravity) draw and simulate directly on the user's screen!
fn try_forward_to_live_server(name: &str, args: &Value) -> Option<Result<Value, String>> {
    let url = std::env::var("VELOPWL_SERVER_URL").unwrap_or_else(|_| "127.0.0.1:3001".to_string());
    let host_port = url
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .split('/')
        .next()
        .unwrap_or("127.0.0.1:3001");
    let addr: SocketAddr = host_port.parse().ok()?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(120)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let body = serde_json::to_string(&json!({ "name": name, "arguments": args })).ok()?;
    let token = local_api_token().unwrap_or_default();
    let auth_header = if token.is_empty() {
        String::new()
    } else {
        format!("Authorization: Bearer {token}\r\nX-VeloPWL-Token: {token}\r\n")
    };
    let req = format!(
        "POST /api/canvas/tool HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/json\r\n{auth_header}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).ok()?;
    let mut raw = String::new();
    stream.read_to_string(&mut raw).ok()?;
    let (head, resp_body) = raw.split_once("\r\n\r\n")?;
    let status_line = head.lines().next().unwrap_or("");
    let ok_status = status_line.contains(" 200 ");
    let parsed: Value = serde_json::from_str(resp_body.trim()).unwrap_or_else(|_| json!({"raw": resp_body}));
    if ok_status {
        Some(Ok(parsed))
    } else {
        let err_msg = parsed
            .get("error")
            .and_then(|x| x.as_str())
            .unwrap_or("live server returned error")
            .to_string();
        Some(Err(err_msg))
    }
}

pub fn metrics_json(m: &Metrics) -> Value {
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

fn local_api_token() -> Option<String> {
    if let Ok(t) = std::env::var("VELOPWL_API_TOKEN") {
        let trimmed = t.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let path = if let Ok(p) = std::env::var("VELOPWL_API_TOKEN_PATH") {
        let t = p.trim();
        if !t.is_empty() {
            std::path::PathBuf::from(t)
        } else {
            default_token_path()
        }
    } else {
        default_token_path()
    };
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn default_token_path() -> std::path::PathBuf {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    home.join(".velopwl").join("server.token")
}

fn allowed_import_roots() -> Vec<std::path::PathBuf> {
    let mut roots = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        if let Ok(c) = cwd.canonicalize() {
            roots.push(c);
        } else {
            roots.push(cwd);
        }
    }
    for key in ["VELOPWL_WORKSPACE", "VELOPWL_IMPORT_ROOT"] {
        if let Ok(v) = std::env::var(key) {
            let t = v.trim();
            if t.is_empty() {
                continue;
            }
            let p = std::path::PathBuf::from(t);
            if let Ok(c) = p.canonicalize() {
                roots.push(c);
            } else {
                roots.push(p);
            }
        }
    }
    roots
}

fn read_restricted_import_path(path: &str) -> Result<String, String> {
    if std::env::var("VELOPWL_IMPORT_ALLOW_ABSOLUTE").ok().as_deref() == Some("1") {
        return std::fs::read_to_string(path).map_err(|e| format!("cannot read path {path}: {e}"));
    }
    let canon = std::fs::canonicalize(path).map_err(|e| format!("cannot read path {path}: {e}"))?;
    let allowed = allowed_import_roots();
    if !allowed.iter().any(|root| canon.starts_with(root)) {
        return Err(format!(
            "import path is outside the allowed workspace directory: {path}"
        ));
    }
    std::fs::read_to_string(&canon).map_err(|e| format!("cannot read path {path}: {e}"))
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

fn waveform_from_samples(
    samples: &[velopwl_core::metrics::Sample],
    probe_names: &[String],
    probe_series: &[Vec<f64>],
    max_points: usize,
) -> Value {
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
    let mut probes_obj = serde_json::Map::new();
    for (pi, name) in probe_names.iter().enumerate() {
        if let Some(series) = probe_series.get(pi) {
            if series.len() == n {
                let vals: Vec<f64> = idx.iter().map(|&i| series[i]).collect();
                probes_obj.insert(name.clone(), json!(vals));
            }
        }
    }
    json!({
        "t": t,
        "vout": vout,
        "il": il,
        "iin": iin,
        "probes": Value::Object(probes_obj),
        "n_points": idx.len(),
        "source_points": n
    })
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
    let mut ir = get_circuit(args)?;
    // Strictly validate optional override parameters (reject negative / non-numeric t_end/t_start/h_max!)
    for (key_snake, key_camel) in [("t_start", "tStart"), ("t_end", "tEnd"), ("h_max", "hMax")] {
        if let Some(raw) = args.get(key_snake).or_else(|| args.get(key_camel)) {
            if !raw.is_null() {
                let Some(val) = raw.as_f64() else {
                    return Err(format!("invalid numeric argument `{key_snake}`: expected finite number"));
                };
                if !val.is_finite()
                    || (key_snake == "t_start" && val < 0.0)
                    || (key_snake != "t_start" && val <= 0.0)
                {
                    return Err(format!("invalid `{key_snake}` value: {val}"));
                }
                for a in &mut ir.analyses {
                    if let velopwl_ir::Analysis::Transient(ta) = a {
                        match key_snake {
                            "t_start" => ta.t_start = val,
                            "t_end" => ta.t_end = val,
                            "h_max" => ta.h_max = val,
                            _ => {}
                        }
                    }
                }
            }
        }
    }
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
        out["waveform"] = waveform_from_samples(&r.samples, &r.probe_names, &r.probe_series, maxpts);
    }
    Ok(out)
}

pub fn run_pop_tool(args: &Value) -> Result<Value, String> {
    let ir = get_circuit(args)?;
    let diags = velopwl_ir::validate(&ir);
    if !diags.is_empty() {
        return Ok(json!({
            "converged": false,
            "iterations": 0,
            "metrics": null,
            "diagnostics": diag_json(&diags)
        }));
    }
    let net = Netlist::from_ir(&ir).map_err(|e| format!("compile error: {e}"))?;
    let mut opt = PopOptions::default();
    if let Some(v) = args.get("tol").and_then(|v| v.as_f64()) {
        if !(v.is_finite() && v > 0.0) {
            return Err(format!("invalid tol: {v}"));
        }
        opt.tol = v;
    }
    if let Some(v) = args.get("max_iter").and_then(|v| v.as_u64()) {
        opt.max_iter = v.clamp(1, 200) as u32;
    }
    let mut p = solve_pop_with(&net, &opt);
    if !p.converged && args.get("tol").is_none() {
        let relaxed = PopOptions {
            tol: 5.0e-3,
            rel_tol: 1.0e-3,
            ..opt
        };
        let q = solve_pop_with(&net, &relaxed);
        if q.converged {
            p = q;
        }
    }
    let stab = analyze_stability(&net, &p, None);
    let mut out = json!({
        "converged": p.converged, "iterations": p.iterations, "residual_norm": p.residual_norm,
        "elapsed_ms": p.elapsed_ms, "steady_state_vec": p.steady_state_vec,
        "state_labels": state_labels(&net), "metrics": metrics_json(&p.metrics),
        "stability": serde_json::to_value(&stab).unwrap_or(Value::Null),
        "diagnostics": diag_json(&p.diagnostics)
    });
    if args
        .get("include_one_cycle")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        out["one_cycle_waveform"] = waveform_from_samples(
            &p.one_cycle_samples,
            &p.one_cycle_probe_names,
            &p.one_cycle_probe_series,
            usize::MAX,
        );
    }
    Ok(out)
}

pub fn run_ac_bode_tool(args: &Value) -> Result<Value, String> {
    let ir = get_circuit(args)?;
    let diags = velopwl_ir::validate(&ir);
    if !diags.is_empty() {
        return Ok(json!({
            "converged": false,
            "diagnostics": diag_json(&diags)
        }));
    }
    let net = Netlist::from_ir(&ir).map_err(|e| format!("compile error: {e}"))?;
    let mut pop = solve_pop(&net);
    if !pop.converged {
        let relaxed = PopOptions {
            tol: 5.0e-3,
            rel_tol: 1.0e-3,
            ..PopOptions::default()
        };
        let q = solve_pop_with(&net, &relaxed);
        if q.converged {
            pop = q;
        }
    }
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
    if !(opt.f_start.is_finite() && opt.f_stop.is_finite() && opt.f_start > 0.0 && opt.f_stop > opt.f_start) {
        return Err(format!(
            "invalid AC frequency range: f_start={}, f_stop={} (require 0 < f_start < f_stop)",
            opt.f_start, opt.f_stop
        ));
    }
    if opt.points_per_decade == 0 || opt.points_per_decade > 200 {
        return Err(format!(
            "points_per_decade must be in 1..=200 (got {})",
            opt.points_per_decade
        ));
    }
    let est_pts = ((opt.f_stop / opt.f_start).log10() * opt.points_per_decade as f64).ceil() as usize + 1;
    if est_pts > 2000 {
        return Err(format!(
            "AC sweep requests {est_pts} points, exceeding maximum 2000"
        ));
    }
    let has_ctrl = ir.elements.iter().any(|e| {
        matches!(
            e,
            velopwl_ir::Element::Comparator { .. }
                | velopwl_ir::Element::Sawtooth { .. }
                | velopwl_ir::Element::Compensator { .. }
        )
    });
    let req_mode = args.get("mode").and_then(|v| v.as_str()).unwrap_or("auto");
    let chosen = if req_mode == "auto" {
        if net.primary_bode_probe().is_some() {
            "loop_gain"
        } else if has_ctrl {
            "gvr"
        } else {
            "gvd"
        }
    } else {
        req_mode
    };
    let source_arg = args
        .get("source_id")
        .or_else(|| args.get("sourceId"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let out_node_arg = args
        .get("output_node")
        .or_else(|| args.get("outputNode"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let ref_id = source_arg
        .map(str::to_string)
        .or_else(|| net.ac_sources.first().map(|a| a.id.clone()))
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
        .unwrap_or_else(|| "VREF".to_string());
    let ac = match chosen {
        "gvr" => sweep_vsource_to_output(&net, &pop, &ref_id, &opt),
        "gvg" => sweep_audio_susceptibility(&net, &pop, source_arg, out_node_arg, &opt),
        "zout" => sweep_output_impedance(&net, &pop, source_arg, out_node_arg, &opt),
        "loop_gain" => {
            if net.primary_bode_probe().is_some() {
                sweep_bode_probe_loop_gain(&net, &pop, None, &opt)
            } else {
                sweep_loop_gain(&net, &pop, &ref_id, &opt)
            }
        }
        _ => sweep_control_to_output(&net, &pop, &opt),
    };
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
    let stab = analyze_stability(&net, &pop, Some((chosen, &ac)));
    let mut out = json!({
        "mode": chosen,
        "converged": pop.converged && ac.converged, "pop_iterations": pop.iterations,
        "pop_elapsed_ms": pop.elapsed_ms, "dc_gain_db": ac.dc_gain_db,
        "resonant_peak_hz": ac.resonant_peak_hz, "max_mag_db": ac.max_mag_db,
        "fc_hz": ac.fc_hz, "phase_margin_deg": ac.phase_margin_deg,
        "gain_margin_db": ac.gain_margin_db,
        "fsw_hz": ac.fsw_hz, "nyquist_hz": ac.nyquist_hz,
        "aliased_beyond_nyquist": ac.aliased_beyond_nyquist,
        "stability": serde_json::to_value(&stab).unwrap_or(Value::Null),
        "diagnostics": diags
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
        "spice" | "sxsch" | "sxcmp" | "sxsmp" | "wxsch" => {
            let file_name = args
                .get("name")
                .and_then(|v| v.as_str())
                .or_else(|| args.get("path").and_then(|v| v.as_str()))
                .unwrap_or("imported-schematic");
            let text = if let Some(t) = args.get("text").and_then(|v| v.as_str()) {
                t.to_string()
            } else if let Some(p) = args.get("path").and_then(|v| v.as_str()) {
                read_restricted_import_path(p)?
            } else {
                return Err("import mode needs text or path".into());
            };
            if mode != "spice" || velopwl_importer::is_sxsch_content(&text) {
                let res = velopwl_importer::import_sxsch(&text, file_name)?;
                let mut diags = velopwl_ir::validate(&res.circuit);
                for w in &res.warnings {
                    diags.push(velopwl_ir::Diagnostic::warning("IMP-W001", w.clone()));
                }
                let els = serde_json::to_value(&res.circuit.elements).map_err(|e| e.to_string())?;
                let cir = serde_json::to_value(&res.circuit).map_err(|e| e.to_string())?;
                return Ok(json!({
                    "ok": true,
                    "elements": els,
                    "circuit": cir,
                    "metadata": {"format": "sxsch", "name": res.circuit.meta.name, "warnings": res.warnings},
                    "diagnostics": serde_json::to_value(&diags).unwrap_or(Value::Null)
                }));
            }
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
        _ => Err("mode must be spice, sxsch, sxcmp, wxsch, or datasheet".into()),
    }
}

pub fn analyze_stability_tool(args: &Value) -> Result<Value, String> {
    let ir = get_circuit(args)?;
    let diags = velopwl_ir::validate(&ir);
    if !diags.is_empty() {
        return Ok(json!({
            "valid": false,
            "diagnostics": diag_json(&diags),
            "stability": Value::Null
        }));
    }
    let net = Netlist::from_ir(&ir).map_err(|e| format!("compile error: {e}"))?;
    let mut pop = solve_pop(&net);
    if !pop.converged {
        let relaxed = PopOptions {
            tol: 5.0e-3,
            rel_tol: 1.0e-3,
            ..PopOptions::default()
        };
        let q = solve_pop_with(&net, &relaxed);
        if q.converged {
            pop = q;
        }
    }
    let has_ctrl = ir.elements.iter().any(|e| {
        matches!(
            e,
            velopwl_ir::Element::Comparator { .. } | velopwl_ir::Element::Sawtooth { .. }
        )
    });
    let ref_id = ir
        .elements
        .iter()
        .find_map(|e| match e {
            velopwl_ir::Element::Vsource { id, .. } if id.to_ascii_uppercase().contains("REF") => {
                Some(id.clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| "VREF".to_string());
    let mut opt = AcOptions::default();
    if let Some(per) = pop.period.or_else(|| net.switching_period()) {
        if per > 0.0 && per.is_finite() {
            opt.f_stop = ((1.0 / per) * 0.45).clamp(50_000.0, 250_000.0);
        }
    }
    let (mode, ac) = if net.primary_bode_probe().is_some() {
        ("loop_gain", sweep_bode_probe_loop_gain(&net, &pop, None, &opt))
    } else if has_ctrl {
        ("loop_gain", sweep_loop_gain(&net, &pop, &ref_id, &opt))
    } else {
        ("gvd", sweep_control_to_output(&net, &pop, &opt))
    };
    let report = analyze_stability(&net, &pop, Some((mode, &ac)));
    Ok(json!({
        "valid": true,
        "metrics": metrics_json(&pop.metrics),
        "stability": serde_json::to_value(&report).unwrap_or(Value::Null),
        "diagnostics": diag_json(&pop.diagnostics)
    }))
}

fn ensure_local_canvas() -> CircuitIR {
    let mut g = local_canvas().lock().unwrap();
    if let Some(ref c) = *g {
        return c.clone();
    }
    let c = velopwl_ir::edit::new_schematic("blank", "mcp-schematic");
    *g = Some(c.clone());
    c
}

fn execute_canvas_tool_local(name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "get_schematic" => {
            let ir = ensure_local_canvas();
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
                .unwrap_or("mcp-schematic");
            let ir = velopwl_ir::edit::new_schematic(tpl, title);
            *local_canvas().lock().unwrap() = Some(ir.clone());
            Ok(json!({"ok": true, "name": title, "elements": ir.elements.len(), "nodes": ir.nodes}))
        }
        "set_schematic" => {
            let ir: CircuitIR = serde_json::from_value(args.get("circuit").unwrap_or(args).clone())
                .map_err(|e| format!("invalid circuit: {e}"))?;
            let diags = velopwl_ir::validate(&ir);
            *local_canvas().lock().unwrap() = Some(ir);
            Ok(json!({"ok": true, "valid": diags.is_empty(), "diagnostics": diag_json(&diags)}))
        }
        "add_element" => {
            let mut ir = ensure_local_canvas();
            let el = args.get("element").cloned().unwrap_or_else(|| args.clone());
            let id = velopwl_ir::edit::add_element(&mut ir, el)?;
            let diags = velopwl_ir::validate(&ir);
            *local_canvas().lock().unwrap() = Some(ir);
            Ok(json!({"ok": true, "id": id, "valid": diags.is_empty(), "diagnostics": diag_json(&diags)}))
        }
        "update_element" => {
            let mut ir = ensure_local_canvas();
            let id = args
                .get("id")
                .and_then(|x| x.as_str())
                .ok_or("missing argument: id")?;
            let patch = args.get("patch").unwrap_or(args);
            let new_id = velopwl_ir::edit::update_element(&mut ir, id, patch)?;
            let diags = velopwl_ir::validate(&ir);
            *local_canvas().lock().unwrap() = Some(ir);
            Ok(json!({"ok": true, "id": new_id, "valid": diags.is_empty(), "diagnostics": diag_json(&diags)}))
        }
        "remove_element" => {
            let mut ir = ensure_local_canvas();
            let id = args
                .get("id")
                .and_then(|x| x.as_str())
                .ok_or("missing argument: id")?;
            velopwl_ir::edit::remove_element(&mut ir, id)?;
            let diags = velopwl_ir::validate(&ir);
            *local_canvas().lock().unwrap() = Some(ir);
            Ok(
                json!({"ok": true, "removed": id, "valid": diags.is_empty(), "diagnostics": diag_json(&diags)}),
            )
        }
        "connect_pins" => {
            let mut ir = ensure_local_canvas();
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
            *local_canvas().lock().unwrap() = Some(ir);
            Ok(json!({"ok": true, "net": net, "valid": diags.is_empty(), "diagnostics": diag_json(&diags)}))
        }
        "add_port" => {
            let mut ir = ensure_local_canvas();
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
            let detail = velopwl_ir::edit::add_port(&mut ir, el_id, net, weight)?;
            let diags = velopwl_ir::validate(&ir);
            *local_canvas().lock().unwrap() = Some(ir);
            Ok(
                json!({"ok": true, "detail": detail, "valid": diags.is_empty(), "diagnostics": diag_json(&diags)}),
            )
        }
        "set_parameter" => {
            let mut ir = ensure_local_canvas();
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
            *local_canvas().lock().unwrap() = Some(ir);
            Ok(json!({"ok": true, "param": param, "value": val}))
        }
        "run_simulation" => {
            let ir = ensure_local_canvas();
            let cir_val = serde_json::to_value(&ir).map_err(|e| e.to_string())?;
            let mode = args.get("mode").and_then(|x| x.as_str()).unwrap_or("all");
            if mode == "transient" {
                run_transient_tool(&json!({"circuit": cir_val}))
            } else {
                analyze_stability_tool(&json!({"circuit": cir_val}))
            }
        }
        "transform_element" => {
            let mut ir = ensure_local_canvas();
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
            *local_canvas().lock().unwrap() = Some(ir);
            Ok(json!({"ok": true, "id": id, "layout": serde_json::to_value(&layout).unwrap_or(Value::Null)}))
        }
        "set_regions" => {
            let mut ir = ensure_local_canvas();
            velopwl_ir::edit::set_regions(&mut ir, args)?;
            let result = json!({"ok": true, "regions": ir.regions});
            *local_canvas().lock().unwrap() = Some(ir);
            Ok(result)
        }
        "manage_subcircuit" => {
            let mut ir = ensure_local_canvas();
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
            let groups_val = serde_json::to_value(&ir.groups).unwrap_or(Value::Null);
            *local_canvas().lock().unwrap() = Some(ir);
            Ok(json!({"ok": true, "detail": detail, "groups": groups_val}))
        }
        _ => Err(format!("unknown canvas tool: {name}")),
    }
}

pub fn run_monte_carlo_tool(args: &Value) -> Result<Value, String> {
    let ir = if args.get("circuit").is_some() || args.get("path").is_some() {
        get_circuit(args)?
    } else {
        if let Some(res) = try_forward_to_live_server("run_monte_carlo", args) {
            return res;
        }
        ensure_local_canvas()
    };
    let req: velopwl_core::montecarlo::MonteCarloRequest =
        serde_json::from_value(args.clone()).map_err(|e| format!("invalid montecarlo args: {e}"))?;
    let res = velopwl_core::montecarlo::run_monte_carlo(&ir, &req)?;
    Ok(serde_json::to_value(&res).unwrap_or(Value::Null))
}

pub fn design_compensator_tool(args: &Value) -> Result<Value, String> {
    let mut ir = if args.get("circuit").is_some() || args.get("path").is_some() {
        get_circuit(args)?
    } else {
        if let Some(res) = try_forward_to_live_server("design_compensator", args) {
            return res;
        }
        ensure_local_canvas()
    };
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
    let mut applied_id = None;
    if apply {
        if let Ok(cid) = velopwl_core::compensator::apply_compensator_to_ir(
            &mut ir,
            &design.spec,
            args.get("comp_id").and_then(|x| x.as_str()),
        ) {
            applied_id = Some(cid);
            *local_canvas().lock().unwrap() = Some(ir);
        }
    }
    Ok(json!({
        "ok": true,
        "design": serde_json::to_value(&design).unwrap_or(Value::Null),
        "applied_id": applied_id
    }))
}

pub fn run_fft_spectrum_tool(args: &Value) -> Result<Value, String> {
    let ir = if args.get("circuit").is_some() || args.get("path").is_some() {
        get_circuit(args)?
    } else {
        if let Some(res) = try_forward_to_live_server("run_fft_spectrum", args) {
            return res;
        }
        ensure_local_canvas()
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

pub fn measure_waveform_tool(args: &Value) -> Result<Value, String> {
    let ir = if args.get("circuit").is_some() || args.get("path").is_some() {
        get_circuit(args)?
    } else {
        if let Some(res) = try_forward_to_live_server("measure_waveform", args) {
            return res;
        }
        ensure_local_canvas()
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

pub fn optimize_design_tool(args: &Value) -> Result<Value, String> {
    let ir = if args.get("circuit").is_some() || args.get("path").is_some() {
        get_circuit(args)?
    } else {
        if let Some(res) = try_forward_to_live_server("optimize_design", args) {
            return res;
        }
        ensure_local_canvas()
    };
    let req: velopwl_core::compensator::OptimizeRequest =
        serde_json::from_value(args.clone()).map_err(|e| format!("invalid optimize_design args: {e}"))?;
    let res = velopwl_core::compensator::optimize_design(&ir, &req)?;
    let apply = args.get("apply").and_then(|x| x.as_bool()).unwrap_or(false);
    if apply {
        *local_canvas().lock().unwrap() = Some(res.optimized_ir.clone());
    }
    Ok(json!({
        "ok": true,
        "converged": res.converged,
        "evaluations": res.evaluations,
        "elapsed_ms": res.elapsed_ms,
        "best_params": res.best_params,
        "before": res.before,
        "after": res.after,
        "applied": apply
    }))
}

pub fn run_step_response_tool(args: &Value) -> Result<Value, String> {
    let ir = if args.get("circuit").is_some() || args.get("path").is_some() {
        get_circuit(args)?
    } else {
        if let Some(res) = try_forward_to_live_server("run_step_response", args) {
            return res;
        }
        ensure_local_canvas()
    };
    let req: velopwl_core::step::StepResponseRequest =
        serde_json::from_value(args.clone()).map_err(|e| format!("invalid run_step_response args: {e}"))?;
    let res = velopwl_core::step::run_step_response(&ir, &req)?;
    Ok(serde_json::to_value(&res).unwrap_or(Value::Null))
}

pub fn synthesize_converter_tool(args: &Value) -> Result<Value, String> {
    if let Some(res) = try_forward_to_live_server("synthesize_converter", args) {
        return res;
    }
    let spec: velopwl_core::design::DesignSpec = serde_json::from_value(args.clone())
        .map_err(|e| format!("invalid synthesize_converter args: {e}"))?;
    let report = velopwl_core::design::synthesize_converter(&spec)?;
    let apply = args.get("apply").and_then(|x| x.as_bool()).unwrap_or(true);
    if apply {
        *local_canvas().lock().unwrap() = Some(report.circuit.clone());
    }
    Ok(json!({
        "ok": true,
        "applied": apply,
        "report": serde_json::to_value(&report).unwrap_or(Value::Null)
    }))
}

pub fn generate_design_report_tool(args: &Value) -> Result<Value, String> {
    let ir = if args.get("circuit").is_some() || args.get("path").is_some() {
        get_circuit(args)?
    } else {
        if let Some(res) = try_forward_to_live_server("generate_design_report", args) {
            return res;
        }
        ensure_local_canvas()
    };
    let svg = args.get("schematic_svg").and_then(|x| x.as_str());
    let doc = velopwl_core::design::generate_design_report(&ir, svg)?;
    Ok(serde_json::to_value(&doc).unwrap_or(Value::Null))
}

pub fn export_netlist_tool(args: &Value) -> Result<Value, String> {
    let ir = if args.get("circuit").is_some() || args.get("path").is_some() {
        get_circuit(args)?
    } else {
        if let Some(res) = try_forward_to_live_server("export_netlist", args) {
            return res;
        }
        ensure_local_canvas()
    };
    let fmt = args.get("format").and_then(|x| x.as_str()).unwrap_or("spice");
    let exported = match fmt.to_ascii_lowercase().as_str() {
        "ltspice" | "asc" => velopwl_importer::export_ltspice_asc(&ir),
        "sxsch" | "sxcmp" | "sxsmp" | "wxsch" => velopwl_importer::export_sxsch(&ir, fmt),
        _ => velopwl_importer::export_spice_netlist(&ir),
    };
    Ok(serde_json::to_value(&exported).unwrap_or(Value::Null))
}

pub fn execute(name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "validate_circuit" => validate_circuit(args),
        "run_transient" => run_transient_tool(args),
        "run_pop" => run_pop_tool(args),
        "run_ac_bode" => run_ac_bode_tool(args),
        "sweep_params" => sweep_params_tool(args),
        "import_model" => import_model_tool(args),
        "analyze_stability" => analyze_stability_tool(args),
        "run_monte_carlo" => run_monte_carlo_tool(args),
        "design_compensator" => design_compensator_tool(args),
        "run_fft_spectrum" => run_fft_spectrum_tool(args),
        "measure_waveform" => measure_waveform_tool(args),
        "optimize_design" => optimize_design_tool(args),
        "run_step_response" => run_step_response_tool(args),
        "synthesize_converter" => synthesize_converter_tool(args),
        "generate_design_report" => generate_design_report_tool(args),
        "export_netlist" => export_netlist_tool(args),
        "get_schematic" | "new_schematic" | "set_schematic" | "add_element" | "update_element"
        | "remove_element" | "connect_pins" | "add_port" | "set_parameter" | "run_simulation"
        | "transform_element" | "set_regions" | "manage_subcircuit" => {
            if let Some(res) = try_forward_to_live_server(name, args) {
                res
            } else {
                execute_canvas_tool_local(name, args)
            }
        }
        _ => Err(format!("unknown tool: {name}")),
    }
}
