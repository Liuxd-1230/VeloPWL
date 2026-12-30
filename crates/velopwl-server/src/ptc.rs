//! Programmatic Tool Calling (PTC / DSH CodeAct) sandboxed JavaScript runtime for Pi Harness.
//!
//! Allows the Agent to orchestrate complex multi-step power-electronics design workflows
//! (calculating L/C/Ton/ESR, assembling an entire 15+ element CircuitIR atomically,
//! validating topology, running POP/Transient/AC/Stability in a tuning loop) inside a
//! single deterministic, millisecond-fast, sandboxed JS execution — instead of burning
//! 20+ slow LLM round-trips adding one resistor per turn.
//!
//! Security & Determinism:
//! - Pure-Rust `boa_engine` ECMAScript runtime (zero external Node/Python dependency).
//! - Strict `RuntimeLimits` (loop iteration & recursion caps) — cannot hang the server.
//! - Zero filesystem, process, or network access; ONLY VeloPWL circuit & simulation APIs are bound.

use crate::AppState;
use boa_engine::object::ObjectInitializer;
use boa_engine::property::Attribute;
use boa_engine::{js_string, Context, JsArgs, JsError, JsNativeError, JsValue, NativeFunction, Source};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct PtcExecutionOutput {
    pub ok: bool,
    pub result: Value,
    pub logs: Vec<String>,
    pub tool_calls: Vec<String>,
    pub elapsed_ms: f64,
    pub error: Option<String>,
}

fn json_to_js(val: &Value, ctx: &mut Context) -> JsValue {
    JsValue::from_json(val, ctx).unwrap_or(JsValue::undefined())
}

fn js_to_json(val: &JsValue, ctx: &mut Context) -> Value {
    if val.is_undefined() || val.is_null() {
        return Value::Null;
    }
    val.to_json(ctx)
        .ok()
        .unwrap_or_else(|| Value::String(val.display().to_string()))
}

fn js_err(msg: impl Into<String>) -> JsError {
    JsError::from_native(JsNativeError::error().with_message(msg.into()))
}

/// Summarize a transient or POP simulation result so PTC scripts get rich quantitative metrics
/// without drowning the LLM context in thousands of raw waveform points.
fn summarize_sim_value(raw: Value) -> Value {
    let mut out = raw.clone();
    if let Some(tr) = out.get_mut("transient").and_then(|x| x.as_object_mut()) {
        if let Some(wf) = tr.remove("waveform") {
            let mut probe_stats = serde_json::Map::new();
            if let Some(probes) = wf.get("probes").and_then(|x| x.as_object()) {
                for (k, arr) in probes {
                    if let Some(nums) = arr.as_array() {
                        let vals: Vec<f64> = nums.iter().filter_map(|v| v.as_f64()).collect();
                        if !vals.is_empty() {
                            // Use last 30% of transient for steady-state probe stats
                            let start = (vals.len() * 7) / 10;
                            let tail = &vals[start..];
                            let min = tail.iter().copied().fold(f64::INFINITY, f64::min);
                            let max = tail.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                            let avg = tail.iter().sum::<f64>() / (tail.len() as f64);
                            probe_stats.insert(
                                k.clone(),
                                json!({ "min": min, "max": max, "avg": avg, "pp": max - min }),
                            );
                        }
                    }
                }
            }
            let pts = wf
                .get("t")
                .and_then(|x| x.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            tr.insert("points".into(), json!(pts));
            tr.insert("probeStats".into(), Value::Object(probe_stats));
        }
    }
    if let Some(pop) = out.get_mut("pop").and_then(|x| x.as_object_mut()) {
        pop.remove("waveform");
    }
    out
}

/// Execute a PTC JavaScript program synchronously on a blocking thread with direct in-process
/// access to VeloPWL's live canvas and PWL/POP/AC/Transient/Stability engines.
pub fn execute_ptc_blocking(state: AppState, code: String) -> PtcExecutionOutput {
    let t0 = Instant::now();
    let logs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let tool_calls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    let mut ctx = Context::default();
    ctx.runtime_limits_mut().set_loop_iteration_limit(200_000);
    ctx.runtime_limits_mut().set_recursion_limit(64);

    // Helper to invoke VeloPWL canvas tool synchronously inside the PTC thread
    let call_tool = {
        let state = state.clone();
        let tool_calls = tool_calls.clone();
        move |name: &str, args: Value| -> Result<Value, String> {
            tool_calls.lock().unwrap().push(name.to_string());
            let v = crate::execute_canvas_tool_sync(&state, name, &args)?;
            Ok(summarize_sim_value(v))
        }
    };

    // Bind `console.log` and global `print`
    {
        let logs_c = logs.clone();
        let log_fn = unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let parts: Vec<String> = args
                    .iter()
                    .map(|a| {
                        if let Some(s) = a.as_string() {
                            s.to_std_string_escaped()
                        } else {
                            let j = js_to_json(a, ctx);
                            serde_json::to_string(&j).unwrap_or_else(|_| a.display().to_string())
                        }
                    })
                    .collect();
                let line = parts.join(" ");
                let mut g = logs_c.lock().unwrap();
                if g.len() < 120 {
                    g.push(line);
                }
                Ok(JsValue::undefined())
            })
        };
        let console_obj = ObjectInitializer::new(&mut ctx)
            .function(log_fn.clone(), js_string!("log"), 0)
            .function(log_fn.clone(), js_string!("info"), 0)
            .function(log_fn.clone(), js_string!("warn"), 0)
            .build();
        let _ = ctx.register_global_property(js_string!("console"), console_obj, Attribute::all());
        let _ = ctx.register_global_builtin_callable(js_string!("print"), 1, log_fn);
    }

    // Bind `velopwl` programmatic tool API object
    let make_tool_fn = |tool_name: &'static str| {
        let ct = call_tool.clone();
        unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let arg0 = args.get_or_undefined(0);
                let payload = if arg0.is_undefined() || arg0.is_null() {
                    json!({})
                } else {
                    js_to_json(arg0, ctx)
                };
                let res = ct(tool_name, payload).map_err(js_err)?;
                Ok(json_to_js(&res, ctx))
            })
        }
    };

    let set_schematic_fn = {
        let ct = call_tool.clone();
        unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let ir = js_to_json(args.get_or_undefined(0), ctx);
                let res = ct("set_schematic", json!({ "circuit": ir })).map_err(js_err)?;
                Ok(json_to_js(&res, ctx))
            })
        }
    };

    let new_schematic_fn = {
        let ct = call_tool.clone();
        unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let tpl = args
                    .get_or_undefined(0)
                    .to_string(ctx)
                    .map(|s| s.to_std_string_escaped())
                    .unwrap_or_else(|_| "blank".to_string());
                let name = if args.len() > 1 {
                    args.get_or_undefined(1)
                        .to_string(ctx)
                        .map(|s| s.to_std_string_escaped())
                        .unwrap_or_else(|_| "ptc-schematic".to_string())
                } else {
                    "ptc-schematic".to_string()
                };
                let res = ct("new_schematic", json!({ "template": tpl, "name": name }))
                    .map_err(js_err)?;
                Ok(json_to_js(&res, ctx))
            })
        }
    };

    let add_element_fn = {
        let ct = call_tool.clone();
        unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let el = js_to_json(args.get_or_undefined(0), ctx);
                let res = ct("add_element", json!({ "element": el })).map_err(js_err)?;
                Ok(json_to_js(&res, ctx))
            })
        }
    };

    let add_elements_fn = {
        let ct = call_tool.clone();
        unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let arr = js_to_json(args.get_or_undefined(0), ctx);
                let res = ct("batch_add_elements", json!({ "elements": arr })).map_err(js_err)?;
                Ok(json_to_js(&res, ctx))
            })
        }
    };

    let update_element_fn = {
        let ct = call_tool.clone();
        unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let id = args
                    .get_or_undefined(0)
                    .to_string(ctx)
                    .map(|s| s.to_std_string_escaped())
                    .unwrap_or_default();
                let patch = js_to_json(args.get_or_undefined(1), ctx);
                let res = ct("update_element", json!({ "id": id, "patch": patch }))
                    .map_err(js_err)?;
                Ok(json_to_js(&res, ctx))
            })
        }
    };

    let remove_element_fn = {
        let ct = call_tool.clone();
        unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let id = args
                    .get_or_undefined(0)
                    .to_string(ctx)
                    .map(|s| s.to_std_string_escaped())
                    .unwrap_or_default();
                let res = ct("remove_element", json!({ "id": id })).map_err(js_err)?;
                Ok(json_to_js(&res, ctx))
            })
        }
    };

    let set_param_fn = {
        let ct = call_tool.clone();
        unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let param = args
                    .get_or_undefined(0)
                    .to_string(ctx)
                    .map(|s| s.to_std_string_escaped())
                    .unwrap_or_default();
                let value = args.get_or_undefined(1).to_number(ctx).unwrap_or(0.0);
                let res = ct("set_parameter", json!({ "param": param, "value": value }))
                    .map_err(js_err)?;
                Ok(json_to_js(&res, ctx))
            })
        }
    };

    let run_sim_fn = {
        let ct = call_tool.clone();
        unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let mode = if args.is_empty() {
                    "all".to_string()
                } else {
                    args.get_or_undefined(0)
                        .to_string(ctx)
                        .map(|s| s.to_std_string_escaped())
                        .unwrap_or_else(|_| "all".to_string())
                };
                let res = ct("run_simulation", json!({ "mode": mode })).map_err(js_err)?;
                Ok(json_to_js(&res, ctx))
            })
        }
    };

    let run_transient_fn = {
        let ct = call_tool.clone();
        unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let mut payload = json!({ "mode": "transient" });
                let arg0 = args.get_or_undefined(0);
                if arg0.is_object() {
                    if let Value::Object(map) = js_to_json(arg0, ctx) {
                        for (k, v) in map {
                            payload[k] = v;
                        }
                    }
                }
                let res = ct("run_simulation", payload).map_err(js_err)?;
                Ok(json_to_js(&res, ctx))
            })
        }
    };

    let run_pop_fn = {
        let ct = call_tool.clone();
        unsafe {
            NativeFunction::from_closure(move |_, _, ctx| {
                let res = ct("run_simulation", json!({ "mode": "pop" })).map_err(js_err)?;
                Ok(json_to_js(&res, ctx))
            })
        }
    };

    let call_generic_fn = {
        let ct = call_tool.clone();
        unsafe {
            NativeFunction::from_closure(move |_, args, ctx| {
                let name = args
                    .get_or_undefined(0)
                    .to_string(ctx)
                    .map(|s| s.to_std_string_escaped())
                    .unwrap_or_default();
                let payload = if args.len() > 1 {
                    js_to_json(args.get_or_undefined(1), ctx)
                } else {
                    json!({})
                };
                let res = ct(&name, payload).map_err(js_err)?;
                Ok(json_to_js(&res, ctx))
            })
        }
    };

    let api_obj = ObjectInitializer::new(&mut ctx)
        .function(make_tool_fn("get_schematic"), js_string!("getSchematic"), 0)
        .function(new_schematic_fn, js_string!("newSchematic"), 2)
        .function(set_schematic_fn, js_string!("setSchematic"), 1)
        .function(add_element_fn, js_string!("addElement"), 1)
        .function(add_elements_fn, js_string!("addElements"), 1)
        .function(update_element_fn, js_string!("updateElement"), 2)
        .function(remove_element_fn, js_string!("removeElement"), 1)
        .function(set_param_fn, js_string!("setParameter"), 2)
        .function(run_sim_fn, js_string!("runSimulation"), 1)
        .function(run_pop_fn, js_string!("runPop"), 0)
        .function(run_transient_fn, js_string!("runTransient"), 1)
        .function(make_tool_fn("analyze_stability"), js_string!("analyzeStability"), 0)
        .function(make_tool_fn("design_compensator"), js_string!("designCompensator"), 1)
        .function(make_tool_fn("synthesize_converter"), js_string!("synthesizeConverter"), 1)
        .function(make_tool_fn("run_step_response"), js_string!("runStepResponse"), 1)
        .function(make_tool_fn("optimize_design"), js_string!("optimizeDesign"), 1)
        .function(make_tool_fn("run_fft_spectrum"), js_string!("runFftSpectrum"), 1)
        .function(make_tool_fn("measure_waveform"), js_string!("measureWaveform"), 1)
        .function(call_generic_fn, js_string!("call"), 2)
        .build();

    let _ = ctx.register_global_property(js_string!("velopwl"), api_obj.clone(), Attribute::all());
    let _ = ctx.register_global_property(js_string!("tools"), api_obj, Attribute::all());

    // Wrap user script in an IIFE so top-level `return ...;` works naturally!
    let wrapped = format!("(function(){{\n{code}\n}})()");
    let eval_res = ctx.eval(Source::from_bytes(wrapped.as_bytes()));
    let elapsed_ms = (t0.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0;
    let out_logs = logs.lock().unwrap().clone();
    let out_calls = tool_calls.lock().unwrap().clone();

    match eval_res {
        Ok(js_val) => PtcExecutionOutput {
            ok: true,
            result: js_to_json(&js_val, &mut ctx),
            logs: out_logs,
            tool_calls: out_calls,
            elapsed_ms,
            error: None,
        },
        Err(err) => PtcExecutionOutput {
            ok: false,
            result: Value::Null,
            logs: out_logs,
            tool_calls: out_calls,
            elapsed_ms,
            error: Some(err.to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ptc_designs_and_simulates_18v_to_1v_20a_500khz_acot_sync_buck_in_one_shot() {
        let state = AppState::new();
        // Exact user request from screenshot: 18V -> 1V, 20A, 500kHz ACOT Sync Buck!
        let script = r#"
            const vin = 18.0;
            const vout = 1.0;
            const iout = 20.0;
            const fsw = 500e3;
            const ton = (vout / vin) / fsw; // 111.1 ns
            const ichg = 1e-3;
            const vth = 1.0;
            const cton = (ton * ichg) / vth;

            const ir = {
              schemaVersion: "0.1.0",
              meta: { name: "acot-sync-buck-18v-1v-20a-500k", description: "18V->1V 20A 500kHz ACOT Sync Buck" },
              ground: "gnd",
              nodes: ["gnd", "vin", "sw", "vout", "vref", "v_ton", "v_th"],
              signals: ["cot_trig", "cot_timeout", "gate_hs", "gate_ls"],
              parameters: { Vin: vin, Vref: vout, L: 470e-9, C: 470e-6, Rload: vout / iout, Cton: cton },
              elements: [
                { kind: "vsource", id: "V1", p: "vin", n: "gnd", waveform: { type: "dc", value: "$Vin" } },
                { kind: "capacitor", id: "CIN", p: "vin", n: "gnd", c: 47e-6, esr: 2e-3, ic: vin },
                { kind: "pwl_switch", id: "S_HS", p: "vin", n: "sw", on: { r: 4e-3 }, off: { r: 1e7 }, control: { type: "signal", signal: "gate_hs", vth: 0.5 } },
                { kind: "pwl_switch", id: "S_LS", p: "sw", n: "gnd", on: { r: 2e-3 }, off: { r: 1e7 }, control: { type: "signal", signal: "gate_ls", vth: 0.5 } },
                { kind: "inductor", id: "L1", p: "sw", n: "vout", l: "$L", dcr: 0.6e-3, ic: iout },
                { kind: "capacitor", id: "COUT", p: "vout", n: "gnd", c: "$C", esr: 2e-3, ic: vout },
                { kind: "resistor", id: "Rload", p: "vout", n: "gnd", r: "$Rload" },
                { kind: "vsource", id: "VREF", p: "vref", n: "gnd", waveform: { type: "dc", value: "$Vref" } },
                { kind: "comparator", id: "CMP_FB", inp: "vref", inn: "vout", out: "cot_trig", voh: 1.0, vol: 0.0, hyst: 0.002 },
                { kind: "sr_latch", id: "SR_COT", set: "cot_trig", reset: "cot_timeout", out: "gate_hs", out_bar: "gate_ls", vth: 0.5, voh: 1.0, vol: 0.0 },
                { kind: "isource", id: "I_TON", p: "gnd", n: "v_ton", waveform: { type: "dc", value: ichg } },
                { kind: "capacitor", id: "C_TON", p: "v_ton", n: "gnd", c: "$Cton", ic: 0.0 },
                { kind: "pwl_switch", id: "S_RST", p: "v_ton", n: "gnd", on: { r: 1.0 }, off: { r: 1e7 }, control: { type: "signal", signal: "gate_ls", vth: 0.5 } },
                { kind: "vsource", id: "V_TH", p: "v_th", n: "gnd", waveform: { type: "dc", value: vth } },
                { kind: "comparator", id: "CMP_TON", inp: "v_ton", inn: "v_th", out: "cot_timeout", voh: 1.0, vol: 0.0, hyst: 0.0 }
              ],
              analyses: [{
                id: "tran", kind: "transient", tStart: 0, tEnd: 60e-6,
                hInit: 2e-9, hMin: 1e-12, hMax: 10e-9, metricsWindowCycles: 5,
                probes: ["v(vout)", "i(L1)", "s(gate_hs)", "v(v_ton)"]
              }]
            };

            const setRes = velopwl.setSchematic(ir);
            console.log("valid=", setRes.valid, "elements=", setRes.elements);
            const tr = velopwl.runTransient();
            return {
              valid: setRes.valid,
              elements: setRes.elements,
              voutAvg: tr.transient.probeStats["v(vout)"].avg,
              ilAvg: tr.transient.probeStats["i(L1)"].avg,
              tonNs: ton * 1e9
            };
        "#;

        let out = execute_ptc_blocking(state, script.to_string());
        assert!(out.ok, "PTC failed: {:?}, logs={:?}", out.error, out.logs);
        assert_eq!(out.result["valid"], true);
        assert_eq!(out.result["elements"], 15);
        let vout = out.result["voutAvg"].as_f64().unwrap();
        let il = out.result["ilAvg"].as_f64().unwrap();
        assert!(
            (vout - 1.0).abs() < 0.08,
            "18V->1V ACOT Buck vout should regulate near 1.0V, got {vout:.4}V (logs={:?})",
            out.logs
        );
        assert!(
            (il - 20.0).abs() < 2.0,
            "20A load current should regulate near 20A, got {il:.2}A"
        );
    }
}
