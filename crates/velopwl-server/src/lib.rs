//! velopwl-server — local REST + WebSocket backend for the VeloPWL workbench (M4).

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::Json as ExtractJson;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Instant;
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};
use velopwl_core::ac::{sweep_control_to_output, sweep_vsource_to_output, AcOptions, AcResult};
use velopwl_core::netlist::Netlist;
use velopwl_core::pop::{solve_pop_with, state_labels, PopOptions, PopResult};
use velopwl_core::transient::run_transient;
use velopwl_ir::CircuitIR;

type ApiErr = (StatusCode, Json<Value>);
fn bad(msg: impl Into<String>) -> ApiErr {
    (StatusCode::BAD_REQUEST, Json(json!({"error": msg.into()})))
}

fn metrics_json(m: &velopwl_core::metrics::Metrics) -> Value {
    json!({"mode": m.mode, "vout_avg": m.vout_avg, "vout_ripple_pp": m.vout_ripple_pp, "il_peak": m.il_peak, "il_valley": m.il_valley})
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
            velopwl_ir::Element::Comparator { .. } | velopwl_ir::Element::Sawtooth { .. }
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
    let mut v = json!({
        "converged": p.converged, "iterations": p.iterations, "residualNorm": p.residual_norm,
        "elapsedMs": p.elapsed_ms, "metrics": metrics_json(&p.metrics), "steadyStateVec": p.steady_state_vec,
        "stateLabels": state_labels(net), "diagnostics": diag_json(&p.diagnostics)
    });
    if include_one {
        let s = &p.one_cycle_samples;
        v["waveform"] = json!({
            "t": s.iter().map(|x| x.t).collect::<Vec<_>>(),
            "vout": s.iter().map(|x| x.vout).collect::<Vec<_>>(),
            "il": s.iter().map(|x| x.il).collect::<Vec<_>>(),
            "iin": s.iter().map(|x| x.iin).collect::<Vec<_>>()
        });
    }
    v
}

async fn health() -> Json<Value> {
    Json(json!({"status": "ok", "version": "0.1.0"}))
}

fn examples_dir() -> PathBuf {
    if let Ok(d) = std::env::var("VELOPWL_EXAMPLES_DIR") {
        return PathBuf::from(d);
    }
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("examples")
}
async fn examples() -> Result<Json<Value>, ApiErr> {
    let dir = examples_dir();
    let ids = ["m1_buck_12v5v_ccm", "m1_buck_12v5v_dcm", "m3b_buck_closed_loop"];
    let mut arr = Vec::new();
    for id in ids {
        let path = dir.join(format!("{id}.circuit.json"));
        let text = std::fs::read_to_string(&path)
            .map_err(|e| bad(format!("cannot read {}: {e}", path.display())))?;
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

async fn api_pop(body: ExtractJson<Value>) -> Result<Json<Value>, ApiErr> {
    let mut ir = circuit_from_body(&body).map_err(bad)?;
    apply_overrides(&mut ir, body.get("overrides"));
    let net = make_net(&ir).map_err(bad)?;
    let d = velopwl_ir::validate(&ir);
    if !d.is_empty() {
        return Ok(Json(json!({"converged": false, "diagnostics": diag_json(&d)})));
    }
    let p = pop_auto(&net);
    let inc = body
        .get("includeOneCycle")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    Ok(Json(pop_response(&net, &p, inc)))
}

fn peak_downsample(samples: &[velopwl_core::metrics::Sample], max_points: usize) -> Value {
    let n = samples.len();
    let mut idx: Vec<usize> = Vec::new();
    if max_points == 0 || n <= max_points {
        idx.extend(0..n);
    } else {
        let buckets = (max_points / 2).max(1);
        let bs = ((n + buckets - 1) / buckets).max(1);
        for b in (0..n).step_by(bs) {
            let end = (b + bs).min(n);
            let mut imin = b;
            let mut imax = b;
            for i in b..end {
                if samples[i].vout < samples[imin].vout {
                    imin = i;
                }
                if samples[i].vout > samples[imax].vout {
                    imax = i;
                }
            }
            idx.push(imin);
            if imax != imin {
                idx.push(imax);
            }
        }
        idx.sort_unstable();
        idx.dedup();
        if idx.len() > max_points {
            idx.truncate(max_points);
        }
    }
    json!({"t": idx.iter().map(|&i| samples[i].t).collect::<Vec<_>>(),
           "vout": idx.iter().map(|&i| samples[i].vout).collect::<Vec<_>>(),
           "il": idx.iter().map(|&i| samples[i].il).collect::<Vec<_>>(),
           "iin": idx.iter().map(|&i| samples[i].iin).collect::<Vec<_>>(),
           "nPoints": idx.len(), "sourcePoints": n})
}

async fn api_transient(body: ExtractJson<Value>) -> Result<Json<Value>, ApiErr> {
    let mut ir = circuit_from_body(&body).map_err(bad)?;
    apply_overrides(&mut ir, body.get("overrides"));
    let net = make_net(&ir).map_err(bad)?;
    let maxp = body.get("maxPoints").and_then(|x| x.as_u64()).unwrap_or(4000) as usize;
    let r = run_transient(&net);
    Ok(Json(
        json!({"converged": r.converged, "metrics": metrics_json(&r.metrics), "stats": stats_json(&r.stats),
        "diagnostics": diag_json(&r.diagnostics), "waveform": peak_downsample(&r.samples, maxp)}),
    ))
}

fn ac_json(mode: &str, ac: &AcResult) -> Value {
    let pts: Vec<Value> = ac.points.iter().map(|p| json!({"freqHz": p.freq_hz, "magDb": p.mag_db, "phaseDeg": p.phase_deg, "re": p.re, "im": p.im})).collect();
    json!({"mode": mode, "converged": ac.converged, "points": pts, "dcGainDb": ac.dc_gain_db,
        "resonantPeakHz": ac.resonant_peak_hz, "maxMagDb": ac.max_mag_db, "fcHz": ac.fc_hz,
        "phaseMarginDeg": ac.phase_margin_deg, "gainMarginDb": ac.gain_margin_db,
        "diagnostics": diag_json(&ac.diagnostics)})
}

async fn api_ac(body: ExtractJson<Value>) -> Result<Json<Value>, ApiErr> {
    let mut ir = circuit_from_body(&body).map_err(bad)?;
    apply_overrides(&mut ir, body.get("overrides"));
    let net = make_net(&ir).map_err(bad)?;
    let requested = body.get("mode").and_then(|x| x.as_str()).unwrap_or("auto");
    let chosen = if requested == "auto" {
        if has_control(&ir) {
            "gvr"
        } else {
            "gvd"
        }
    } else {
        requested
    };
    let mut opt = AcOptions::default();
    if let Some(x) = body.get("fStart").and_then(|x| x.as_f64()) {
        opt.f_start = x;
    }
    if let Some(x) = body.get("fStop").and_then(|x| x.as_f64()) {
        opt.f_stop = x;
    }
    if let Some(x) = body.get("pointsPerDecade").and_then(|x| x.as_u64()) {
        opt.points_per_decade = x as u32;
    }
    let p = pop_auto(&net);
    let ac = if chosen == "gvr" {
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
        sweep_vsource_to_output(&net, &p, &sid, &opt)
    } else {
        sweep_control_to_output(&net, &p, &opt)
    };
    Ok(Json(ac_json(chosen, &ac)))
}

async fn api_sweep(body: ExtractJson<Value>) -> Result<Json<Value>, ApiErr> {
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
        .filter_map(|x| x.as_f64())
        .collect();
    if vals.is_empty() {
        return Err(bad("values must be non-empty"));
    }
    let analysis = body
        .get("analysis")
        .and_then(|x| x.as_str())
        .unwrap_or("pop")
        .to_string();
    let t0 = Instant::now();
    let results: Vec<Value> = vals
        .par_iter()
        .map(|&val| {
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
    Ok(Json(
        json!({"elapsedMs": t0.elapsed().as_secs_f64() * 1000.0, "param": param, "analysis": analysis, "results": results}),
    ))
}

async fn api_import(body: ExtractJson<Value>) -> Result<Json<Value>, ApiErr> {
    let mode = body.get("mode").and_then(|x| x.as_str()).unwrap_or("");
    match mode {
        "spice" => {
            let text = if let Some(t) = body.get("text").and_then(|x| x.as_str()) {
                t.to_string()
            } else if let Some(p) = body.get("path").and_then(|x| x.as_str()) {
                std::fs::read_to_string(p).map_err(|e| bad(e.to_string()))?
            } else {
                return Err(bad("spice needs text or path"));
            };
            let r = velopwl_importer::import_spice(&text);
            let cir = match r.circuit {
                Some(c) => serde_json::to_value(c).unwrap_or(Value::Null),
                None => Value::Null,
            };
            Ok(Json(
                json!({"ok": r.ok, "elements": serde_json::to_value(&r.elements).unwrap_or(Value::Null),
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
        _ => Err(bad("mode must be spice or datasheet")),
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
        let net = make_net(&ir)?;
        let p = pop_auto(&net);
        let inc = msg
            .get("includeOneCycle")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        let mut v = json!({"type": "result", "pop": pop_response(&net, &p, inc)});
        let run_ac = msg.get("runAc").and_then(|x| x.as_bool()).unwrap_or(false);
        if run_ac {
            let chosen = if has_control(&ir) { "gvr" } else { "gvd" };
            let ac = if chosen == "gvr" {
                let sid = ir
                    .elements
                    .iter()
                    .find_map(|e| match e {
                        velopwl_ir::Element::Vsource { id, .. }
                            if id.to_ascii_uppercase().contains("REF") =>
                        {
                            Some(id.clone())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| "VREF".to_string());
                sweep_vsource_to_output(&net, &p, &sid, &AcOptions::default())
            } else {
                sweep_control_to_output(&net, &p, &AcOptions::default())
            };
            v["ac"] = ac_json(chosen, &ac);
        }
        v["elapsedMs"] = json!(t0.elapsed().as_secs_f64() * 1000.0);
        Ok(v)
    })();
    out.unwrap_or_else(|e| json!({"type": "error", "message": e}))
}

async fn ws_sim(ws: WebSocketUpgrade) -> impl IntoResponse {
    ws.on_upgrade(handle_socket)
}
async fn handle_socket(mut socket: WebSocket) {
    while let Some(Ok(msg)) = socket.recv().await {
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
}

pub fn build_router(static_dir: Option<PathBuf>) -> Router {
    let api = Router::new()
        .route("/api/health", get(health))
        .route("/api/examples", get(examples))
        .route("/api/validate", post(api_validate))
        .route("/api/pop", post(api_pop))
        .route("/api/transient", post(api_transient))
        .route("/api/ac", post(api_ac))
        .route("/api/sweep", post(api_sweep))
        .route("/api/import", post(api_import))
        .route("/ws/sim", get(ws_sim))
        .layer(CorsLayer::permissive());
    if let Some(dir) = static_dir {
        let index = dir.join("index.html");
        api.fallback_service(ServeDir::new(dir).not_found_service(ServeFile::new(index)))
    } else {
        api
    }
}
