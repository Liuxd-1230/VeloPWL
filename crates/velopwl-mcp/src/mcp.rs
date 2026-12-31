//! Minimal MCP stdio server: newline-delimited JSON-RPC 2.0.
//! stdout is reserved for JSON-RPC frames only; diagnostics go to stderr.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};

pub const PROTOCOL_VERSION: &str = "2024-11-05";
pub const SERVER_NAME: &str = "velopwl-mcp";
pub const SERVER_VERSION: &str = "0.1.0";

fn schema_object(props: Value) -> Value {
    json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "type": "object",
        "properties": props,
        "anyOf": [{"required": ["circuit"]}, {"required": ["path"]}]
    })
}

pub fn tool_definitions() -> Vec<Value> {
    let common = json!({
        "circuit": {"type": "object", "description": "CircuitIR 0.1.0 JSON object (mutually exclusive with path)"},
        "path": {"type": "string", "description": "Path to a .circuit.json file (mutually exclusive with circuit)"}
    });
    let with = |extra: Value| -> Value {
        let mut p = common.as_object().cloned().unwrap_or_default();
        if let Value::Object(e) = extra {
            for (k, v) in e {
                p.insert(k, v);
            }
        }
        schema_object(Value::Object(p))
    };
    vec![
        json!({
            "name": "validate_circuit",
            "description": "Validate a VeloPWL CircuitIR circuit and return diagnostics plus a structural summary.",
            "inputSchema": with(json!({}))
        }),
        json!({
            "name": "run_transient",
            "description": "Run the event-driven PWL transient solver on a circuit. Optionally returns a uniformly downsampled waveform.",
            "inputSchema": with(json!({
                "max_waveform_points": {"type": "integer", "default": 0, "minimum": 0,
                    "description": "0 = no waveform array; >0 = uniformly downsample to at most this many points"}
            }))
        }),
        json!({
            "name": "run_pop",
            "description": "Solve the periodic operating point (POP) by shooting + damped Newton.",
            "inputSchema": with(json!({
                "tol": {"type": "number", "default": 1e-7},
                "max_iter": {"type": "integer", "default": 30},
                "include_one_cycle": {"type": "boolean", "default": false}
            }))
        }),
        json!({
            "name": "run_ac_bode",
            "description": "Run POP then a direct switching-circuit AC sweep (Floquet/sample-data) for the control-to-output Bode plot.",
            "inputSchema": with(json!({
                "f_start": {"type": "number", "default": 10.0},
                "f_stop": {"type": "number", "default": 50000.0},
                "points_per_decade": {"type": "integer", "default": 60, "minimum": 5},
                "include_points": {"type": "boolean", "default": true}
            }))
        }),
        json!({
            "name": "sweep_params",
            "description": "Parallel (rayon) parameter sweep over a circuit parameter; results are returned in input value order.",
            "inputSchema": with(json!({
                "param": {"type": "string", "description": "Parameter name in CircuitIR.parameters, e.g. Rload or D"},
                "values": {"type": "array", "items": {"type": "number"}, "minItems": 1},
                "analysis": {"type": "string", "enum": ["pop", "ac"], "default": "pop"}
            }))
        }),
        json!({
            "name": "import_model",
            "description": "Import an unencrypted SPICE/SIMPLIS text netlist or fit a DatasheetSpec into VeloPWL elements.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "mode": {"type": "string", "enum": ["spice", "datasheet"]},
                    "text": {"type": "string"}, "path": {"type": "string"},
                    "spec": {"type": "object", "description": "DatasheetSpec JSON"}
                }, "required": ["mode"]
            }
        }),
        json!({
            "name": "analyze_stability",
            "description": "Run a comprehensive switching-circuit stability & dynamic health audit: Floquet multipliers, damping ratio, subharmonic/period-doubling risk, per-cycle multi-toggle chattering, AC multi-crossing margins, and RHPZ detection.",
            "inputSchema": with(json!({}))
        }),
        json!({
            "name": "run_monte_carlo",
            "description": "Run parallel (rayon) Monte Carlo tolerance and worst-case corner analysis across component parameter tolerances (Gaussian/Uniform), computing yield %, statistical distributions (mean/std/p05/p95/min/max), and optional Floquet/AC stability across corners.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "circuit": {"type": "object", "description": "Optional CircuitIR (omit to run on live canvas)"},
                    "path": {"type": "string", "description": "Optional path to .circuit.json"},
                    "tolerances": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "param": {"type": "string"},
                                "tolerancePct": {"type": "number"},
                                "distribution": {"type": "string", "enum": ["gaussian", "uniform"], "default": "gaussian"}
                            },
                            "required": ["param", "tolerancePct"]
                        }
                    },
                    "samples": {"type": "integer", "default": 40, "minimum": 2, "maximum": 500},
                    "seed": {"type": "integer", "default": 20260101},
                    "includeStability": {"type": "boolean", "default": false},
                    "specs": {"type": "object"}
                },
                "required": ["tolerances"]
            }
        }),
        json!({
            "name": "design_compensator",
            "description": "Synthesize a Type I, Type II, or Type III error-amplifier compensator (either automatically via Venable K-factor for target crossover frequency & phase margin, or from explicit manual pole/zero frequencies f_ugf, f_z1, f_p1, f_z2, f_p2), returning exact op-amp RC BOM (R1, R2, R3, C1, C2, C3), predicted loop margins, and optionally applying live to the schematic's COMP block.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "circuit": {"type": "object", "description": "Optional CircuitIR (omit to operate on live canvas)"},
                    "path": {"type": "string"},
                    "comp_type": {"type": "string", "enum": ["type1", "type2", "type3"], "default": "type3"},
                    "target_fc_hz": {"type": "number", "description": "Target loop crossover frequency in Hz (auto K-factor mode)"},
                    "target_pm_deg": {"type": "number", "default": 60.0, "description": "Target phase margin in degrees (auto K-factor mode)"},
                    "f_ugf": {"type": "number", "description": "Optional manual integrator unity-gain frequency (Hz)"},
                    "f_z1": {"type": "number", "description": "Optional manual first zero frequency (Hz)"},
                    "f_p1": {"type": "number", "description": "Optional manual first pole frequency (Hz)"},
                    "f_z2": {"type": "number", "description": "Optional manual second zero frequency (Hz, Type III)"},
                    "f_p2": {"type": "number", "description": "Optional manual second pole frequency (Hz, Type III)"},
                    "r1_ohm": {"type": "number", "default": 10000.0, "description": "Reference input resistor R1 in Ohms for op-amp RC BOM synthesis"},
                    "comp_id": {"type": "string", "description": "Optional target Compensator element ID when apply=true"},
                    "apply": {"type": "boolean", "default": false, "description": "If true, apply synthesized compensator parameters to the live schematic and re-simulate"}
                }
            }
        }),
        json!({
            "name": "run_fft_spectrum",
            "description": "Compute Hann-windowed Radix-2 FFT spectrum of any POP steady-state waveform (vout, il, iin, or probe), returning DC, fundamental f1, THD %, subharmonic f1/2 spur (dBc), and top spectral peaks.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "circuit": {"type": "object"},
                    "path": {"type": "string"},
                    "signal": {"type": "string", "default": "vout", "description": "Signal name: vout, il, iin, or any probe expression"},
                    "cycles": {"type": "integer", "default": 5, "minimum": 1, "maximum": 20},
                    "n_bins": {"type": "integer", "default": 512, "minimum": 64, "maximum": 4096}
                }
            }
        }),
        json!({
            "name": "measure_waveform",
            "description": "Measure min, max, pk-pk, avg, RMS, and optional A/B dual-cursor readout (t_a, t_b -> dt, freq_hz, dv) on any POP steady-state waveform signal.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "circuit": {"type": "object"},
                    "path": {"type": "string"},
                    "signal": {"type": "string", "default": "vout"},
                    "cycles": {"type": "integer", "default": 2, "minimum": 1, "maximum": 20},
                    "t_a": {"type": "number", "description": "Optional cursor A timestamp (seconds)"},
                    "t_b": {"type": "number", "description": "Optional cursor B timestamp (seconds)"}
                }
            }
        }),
        json!({
            "name": "optimize_design",
            "description": "Run parallel multi-parameter design optimization (coordinate pattern search over circuit parameters or element fields like COMP1.f_ugf, L1.l, C1.c) to hit target_vout, max_ripple_v, min_phase_margin_deg, and min_efficiency_pct, optionally applying the optimum directly to the live schematic.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "circuit": {"type": "object"},
                    "path": {"type": "string"},
                    "params": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": {"type": "string", "description": "Parameter name (e.g. L, Cout) or Element.field (e.g. COMP1.f_ugf, COMP1.f_z1)"},
                                "min": {"type": "number"},
                                "max": {"type": "number"},
                                "log_scale": {"type": "boolean", "default": false}
                            },
                            "required": ["name", "min", "max"]
                        }
                    },
                    "target_vout": {"type": "number"},
                    "max_ripple_v": {"type": "number"},
                    "min_phase_margin_deg": {"type": "number"},
                    "min_efficiency_pct": {"type": "number"},
                    "max_iterations": {"type": "integer", "default": 8, "minimum": 1, "maximum": 20},
                    "apply": {"type": "boolean", "default": false}
                },
                "required": ["params"]
            }
        }),
        json!({
            "name": "run_step_response",
            "description": "Run a zero-startup POP-seeded Load Step or Line Step large-signal transient test, automatically measuring undershoot (V/%), overshoot (V/%), settling time (s), recovery excursion, peak inductor current, and returning the step waveform.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "circuit": {"type": "object"},
                    "path": {"type": "string"},
                    "step_kind": {"type": "string", "enum": ["load", "line"], "default": "load"},
                    "step_delta": {"type": "number", "default": 1.0, "description": "Load current step in Amps (for load) or Vin voltage step in Volts (for line)"},
                    "pre_time_s": {"type": "number", "default": 5e-5},
                    "pulse_width_s": {"type": "number", "default": 3e-4},
                    "post_time_s": {"type": "number", "default": 3e-4},
                    "edge_time_s": {"type": "number", "default": 1e-6},
                    "settle_band_pct": {"type": "number", "default": 1.0}
                }
            }
        }),
        json!({
            "name": "get_schematic",
            "description": "Read the current live workbench schematic CircuitIR JSON and topology diagnostics (syncs with running velopwl-server if available).",
            "inputSchema": {"$schema": "http://json-schema.org/draft-07/schema#", "type": "object", "properties": {}}
        }),
        json!({
            "name": "new_schematic",
            "description": "Create a new blank, Buck, or Boost schematic on the live canvas and run initial simulation.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "template": {"type": "string", "enum": ["blank", "buck_ol", "boost_ol"], "default": "blank"},
                    "name": {"type": "string", "description": "Name of the new schematic"}
                }
            }
        }),
        json!({
            "name": "set_schematic",
            "description": "Replace the live workbench canvas with a complete CircuitIR 0.1.0 JSON object and broadcast it live to the UI.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": { "circuit": {"type": "object", "description": "Complete CircuitIR 0.1.0 JSON"} },
                "required": ["circuit"]
            }
        }),
        json!({
            "name": "add_element",
            "description": "Add any power, control, or digital logic gate element (resistor, capacitor with esr/esl, inductor with dcr, diode, pwl_switch, vsource, isource, vcvs, vccs, comparator, sawtooth, summer, gain, integrator, limiter, and, or, nand, nor, xor, not, sr_latch) directly onto the live schematic.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "element": {"type": "object", "description": "CircuitIR Element JSON object including id, kind, pins, and parameters"}
                },
                "required": ["element"]
            }
        }),
        json!({
            "name": "update_element",
            "description": "Patch any existing element's parameters, pins, ID/label (new_id), ESR/ESL/DCR, weights, waveform, or control mode on the live schematic.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "id": {"type": "string", "description": "Existing element ID"},
                    "patch": {"type": "object", "description": "Partial JSON fields to update (use new_id to rename)"}
                },
                "required": ["id", "patch"]
            }
        }),
        json!({
            "name": "remove_element",
            "description": "Remove an element by ID from the live schematic and prune unused nets.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": { "id": {"type": "string"} },
                "required": ["id"]
            }
        }),
        json!({
            "name": "connect_pins",
            "description": "Connect two element pins onto a shared electrical net or control signal (or tie a single pin to gnd / a named net).",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "src_id": {"type": "string"},
                    "src_pin": {"type": "string", "description": "Pin name e.g. p, n, anode, cathode, out, in, inp, inn, set, reset, ins:0, control.signal"},
                    "dst_id": {"type": "string"},
                    "dst_pin": {"type": "string"},
                    "net": {"type": "string", "description": "Optional explicit net/signal name (e.g. gnd, vout, sw)"}
                },
                "required": ["src_id", "src_pin"]
            }
        }),
        json!({
            "name": "add_port",
            "description": "Add a new input port to a multi-port element (summer with optional weight, and/or/nand/nor/xor logic gates) or add a waveform probe port (element_id='probe', net='v(sw)' or 'i(L1)').",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "element_id": {"type": "string", "description": "Element ID (e.g. SUM1, AND1) or 'probe'"},
                    "net": {"type": "string", "description": "Signal/net name or probe expression"},
                    "weight": {"type": "number", "description": "Signed scale weight (for summer)"}
                },
                "required": ["element_id", "net"]
            }
        }),
        json!({
            "name": "set_parameter",
            "description": "Set or create a named circuit parameter ($Param) on the live schematic and re-run live simulation.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "param": {"type": "string"},
                    "value": {"type": "number"}
                },
                "required": ["param", "value"]
            }
        }),
        json!({
            "name": "run_simulation",
            "description": "Run POP, AC Bode, transient, and stability analysis on the live schematic and push live waveforms & stability diagnostics to the workbench UI.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "mode": {"type": "string", "enum": ["all", "pop", "ac", "transient", "stability"], "default": "all"}
                }
            }
        }),
        json!({
            "name": "transform_element",
            "description": "Move, rotate (0/90/180/270 deg), or mirror (flip_x/flip_y) any schematic element or subcircuit block on the live CAD canvas.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "id": {"type": "string", "description": "Element or Subcircuit group ID"},
                    "x": {"type": "number"},
                    "y": {"type": "number"},
                    "rot": {"type": "integer", "enum": [0, 90, 180, 270]},
                    "flip_x": {"type": "boolean"},
                    "flip_y": {"type": "boolean"}
                },
                "required": ["id"]
            }
        }),
        json!({
            "name": "set_regions",
            "description": velopwl_ir::edit::REGIONS_HELP,
            "inputSchema": velopwl_ir::edit::regions_schema()
        }),
        json!({
            "name": "manage_subcircuit",
            "description": "Group multiple elements into a reusable hierarchical Subcircuit macro block, collapse/expand it on the schematic, or ungroup it.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "action": {"type": "string", "enum": ["group", "collapse", "expand", "toggle", "ungroup"], "default": "group"},
                    "group_id": {"type": "string"},
                    "name": {"type": "string"},
                    "members": {"type": "array", "items": {"type": "string"}},
                    "collapsed": {"type": "boolean"}
                },
                "required": ["action"]
            }
        }),
        json!({
            "name": "synthesize_converter",
            "description": "End-to-end spec-to-circuit power converter synthesizer: selects topology (auto/buck/boost/flyback), sizes L/C/ESR/DCR, synthesizes closed-loop Type II/III compensator + RC BOM, runs POP+AC+Stability+Load Step+Monte Carlo sign-off, and optionally pushes live to canvas.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "topology": {"type": "string", "enum": ["auto", "buck", "boost", "flyback"], "default": "auto"},
                    "vin": {"type": "number", "description": "Input voltage (V)"},
                    "vout": {"type": "number", "description": "Target output voltage (V)"},
                    "iout": {"type": "number", "description": "Rated output load current (A)"},
                    "fswHz": {"type": "number", "default": 200000},
                    "maxRipplePct": {"type": "number", "default": 1.0},
                    "targetPmDeg": {"type": "number", "default": 55.0},
                    "targetFcHz": {"type": "number"},
                    "loadStepPct": {"type": "number", "default": 50.0},
                    "runMonteCarlo": {"type": "boolean", "default": true},
                    "mcSamples": {"type": "integer", "default": 24},
                    "apply": {"type": "boolean", "default": true}
                },
                "required": ["vin", "vout", "iout"]
            }
        }),
        json!({
            "name": "generate_design_report",
            "description": "Generate a complete engineering design review report (Markdown + print-ready HTML/PDF) for the live or supplied CircuitIR including sign-off checklist, POP loss breakdown, Bode/Floquet stability, load step, Op-Amp RC BOM, and power BOM.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "circuit": {"type": "object"},
                    "path": {"type": "string"},
                    "schematic_svg": {"type": "string"}
                }
            }
        }),
        json!({
            "name": "export_netlist",
            "description": "Reverse-export the live or supplied CircuitIR into SPICE (.cir), LTspice (.asc), or SIMetrix/SIMPLIS (.sxsch / .sxcmp / .wxsch) schematic files.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "format": {"type": "string", "enum": ["spice", "ltspice", "sxsch", "sxcmp", "wxsch"], "default": "spice"},
                    "circuit": {"type": "object"},
                    "path": {"type": "string"}
                }
            }
        }),
    ]
}

fn ok(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}
fn err(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn tool_result(v: &Value, is_error: bool) -> Value {
    let text = serde_json::to_string(v).unwrap_or_else(|_| "{}".to_string());
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

fn handle_tools_call(id: Value, params: &Value) -> Value {
    let name = match params.get("name").and_then(|v| v.as_str()) {
        Some(n) => n,
        None => return err(id, -32602, "invalid params: missing tool name"),
    };
    if !crate::tools::TOOL_NAMES.contains(&name) {
        return err(id, -32602, &format!("unknown tool: {name}"));
    }
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::tools::execute(name, &args)
    }));
    match out {
        Ok(Ok(v)) => ok(id, tool_result(&v, false)),
        Ok(Err(e)) => ok(id, tool_result(&json!({"error": e}), true)),
        Err(_) => ok(id, tool_result(&json!({"error": "tool panicked"}), true)),
    }
}

pub fn handle_message(msg: &Value) -> Option<Value> {
    let obj = match msg.as_object() {
        Some(o) => o,
        None => return Some(err(Value::Null, -32600, "Invalid Request")),
    };
    let has_id = obj.contains_key("id");
    let id = obj.get("id").cloned().unwrap_or(Value::Null);
    if obj.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
        return if has_id {
            Some(err(id, -32600, "Invalid Request: jsonrpc must be 2.0"))
        } else {
            None
        };
    }
    let method = match obj.get("method").and_then(|v| v.as_str()) {
        Some(m) => m,
        None => {
            return if has_id {
                Some(err(id, -32600, "Invalid Request: missing method"))
            } else {
                None
            }
        }
    };
    match method {
        "initialize" => {
            let pv = obj
                .get("params")
                .and_then(|p| p.get("protocolVersion"))
                .and_then(|v| v.as_str())
                .unwrap_or(PROTOCOL_VERSION)
                .to_string();
            let result = json!({
                "protocolVersion": pv, "capabilities": {"tools": {}},
                "serverInfo": {"name": SERVER_NAME, "version": SERVER_VERSION}
            });
            Some(ok(id, result))
        }
        "notifications/initialized" => None,
        "ping" => Some(ok(id, json!({}))),
        "tools/list" => Some(ok(id, json!({"tools": tool_definitions()}))),
        "tools/call" => Some(handle_tools_call(id, obj.get("params").unwrap_or(&Value::Null))),
        _ => {
            if has_id {
                Some(err(id, -32601, &format!("Method not found: {method}")))
            } else {
                None
            }
        }
    }
}

pub fn handle_line(line: &str) -> Option<Value> {
    let text = line.trim();
    if text.is_empty() {
        return None;
    }
    match serde_json::from_str::<Value>(text) {
        Ok(v) => handle_message(&v),
        Err(e) => Some(err(Value::Null, -32700, &format!("Parse error: {e}"))),
    }
}

pub fn serve_stdio() -> std::io::Result<()> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut out = std::io::BufWriter::new(stdout.lock());
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle_line(&line)));
        let resp = match result {
            Ok(r) => r,
            Err(_) => Some(err(Value::Null, -32603, "Internal error")),
        };
        if let Some(v) = resp {
            writeln!(
                out,
                "{}",
                serde_json::to_string(&v).unwrap_or_else(|_| "{}".to_string())
            )?;
            out.flush()?;
        }
    }
    Ok(())
}
