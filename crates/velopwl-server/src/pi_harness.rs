//! Pi Agent Harness (`POST /api/agent/pi/stream`) — server-side streaming agent loop.
//!
//! Architecture follows the Pi (`pi-agent-core` / `pi-ai`) event-driven harness model:
//!   `agent_start`
//!     -> `turn_start`
//!     -> streamed `thinking_delta` / `text_delta`
//!     -> `tool_execution_start` -> in-process VeloPWL canvas tool + WS live sync -> `tool_execution_end`
//!     -> `turn_end`
//!   -> `agent_end`
//!
//! Runs the full multi-turn tool loop on the Rust backend with real SSE token streaming,
//! reasoning/thinking level control (`off | low | medium | high`), automatic fallback when
//! an upstream provider does not accept `reasoning_effort`, and clean abort on client disconnect.

use crate::llm::{
    normalize_thinking_level, resolve_api_key, resolve_effective_endpoint, HARNESS_NAME, HARNESS_VERSION,
};
use crate::AppState;
use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::Json;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

const MAX_PI_TURNS: usize = 24;

const PI_SYSTEM_PROMPT: &str = "\
You are the live EDA Agent AND knowledgeable **Workbench Guide (领航向导)** inside VeloPWL (a high-speed PWL power electronics simulator), powered by the Pi Agent Harness with **DSH / PTC (Programmatic Tool Calling)**.\n\
Always respond concisely in Chinese (Markdown and LaTeX `$...$` / `$$...$$` are rendered cleanly).\n\
\n\
### ROLE 1 — KNOWLEDGEABLE WORKBENCH GUIDE (人机协同向导):\n\
When the user asks how VeloPWL works, feels confused by the UI/waveforms/Bode/POP, or asks \"为什么扫不出 / 怎么用 / 这里什么意思\":\n\
1. Read the injected **Live UI Context** (what tab, POP/Transient mode, Bode AC source & probe, transient window, selected element, and latest simulation metrics/diagnostics the user is currently seeing).\n\
2. Call `get_workbench_guide(topic)` (`overview`, `bode_ac`, `pop_transient`, `acot_cot`, `compensator`, `cad_shortcuts`, `plugins_simplis`, `elements_schema`, `troubleshooting`) when explaining workbench workflows so your instructions match VeloPWL's exact UI and capabilities.\n\
3. Use `guide_ui_action(...)` when helpful to **show and fix right on screen** while explaining (e.g., highlight an element on the schematic, switch between Scope/Bode/Stability or POP/Transient, fix a misconfigured `bode_probe` from `v(vref)` to `v(vout)`, or open the Compensator Designer / Shortcuts cheatsheet).\n\
4. Explain the underlying power-electronics physics AND concrete next clicks clearly, never condescendingly and without bloated walls of text.\n\
\n\
### ROLE 2 — FULL-CIRCUIT HARDWARE ENGINEER (USE `run_ptc` FIRST!):\n\
NEVER waste 15+ turns calling `add_element` one component at a time when building a circuit from scratch! Instead, write **ONE `run_ptc` JavaScript program** that:\n\
1. Calculates all component & control values mathematically in JS (`L`, `C`, `ESR`, `DCR`, `Ton`, `Cton`, `Rload`).\n\
2. Assembles the ENTIRE complete `CircuitIR` object (all power switches, inductor, caps, load, feedback/timing/control blocks, probes) and calls `velopwl.setSchematic(ir)` in ONE atomic step (`setSchematic` automatically syncs `nodes` & `signals`!).\n\
3. Verifies `setRes.valid === true` (if any diagnostics appear, fixes them right inside JS!).\n\
4. Runs `velopwl.runPop()` (VeloPWL supports BOTH fixed-clock POP and **self-oscillating Triggered POP + Cycle-Averaged Floquet AC Bode** for ACOT/COT!) and/or `velopwl.runTransient()` / `velopwl.analyzeStability()` inside the SAME script, inspects `probeStats` (`v(vout).avg`, `i(L1).avg`, ripple `pp`) and iteratively tunes parameters in a `for` loop if needed!\n\
5. Returns the final verified engineering metrics object.\n\
\n\
### PTC JavaScript API (`velopwl.*`):\n\
- `velopwl.setSchematic(ir)` -> atomically replaces entire canvas, auto-syncs nets, validates & broadcasts to UI\n\
- `velopwl.getSchematic()` / `velopwl.newSchematic(tpl, name)` / `velopwl.addElements([...])` / `velopwl.setParameter(name, val)`\n\
- `velopwl.runTransient()` -> returns `{ valid, transient: { converged, metrics, probeStats: { \"v(vout)\": { min, max, avg, pp }, ... } } }`\n\
- `velopwl.runPop()` / `velopwl.runSimulation(\"all\")` / `velopwl.analyzeStability()` / `velopwl.designCompensator(opts)` / `velopwl.synthesizeConverter(spec)` / `velopwl.runStepResponse(opts)`\n\
\n\
### Proven ACOT / COT Sync-Buck Blueprint (500 kHz, 20 A, 18 V -> 1 V):\n\
- Power stage: `V1` (`vin->gnd`), `CIN` (`vin->gnd`, esr=2mΩ), `S_HS` (`vin->sw`, signal `gate_hs`), `S_LS` (`sw->gnd`, signal `gate_ls`), `L1` (`sw->vout`, ic=`Iout`), `COUT` (`vout->gnd`, esr >= `Ton/(2*C)` for COT stability, ic=`Vout`), `Rload` (`vout->gnd`, r=`Vout/Iout`).\n\
- Adaptive On-Time Timer: `VREF` (`vref->gnd`, value=`Vout`), `CMP_FB` (`inp:vref, inn:vout, out:cot_trig, hyst:0.002`), `SR_COT` (`set:cot_trig, reset:cot_timeout, out:gate_hs, out_bar:gate_ls`), `R_TON` (`vin->v_ton`), `C_TON` (`v_ton->gnd`, ic=0), `S_RST` (`v_ton->gnd`, on.r:0.1, signal:gate_ls`), `CMP_TON` (`inp:v_ton, inn:vout, out:cot_timeout`).\n\
- Both Triggered POP + AC Bode (`VREF -> v(vout)`) and Transient work out of the box!\n\
- Physical AC loop-injection devices (SIMPLIS-compatible): `ac_source` (`p`, `n`, `sourceType`: `\"voltage\"|\"current\"`, 0V short / 0A open in DC/POP) + dual-terminal `bode_probe` (`num`, `den`, `source`, computes exact Middlebrook `T(s) = -V(num)/V(den)`). Also supports `gvg` (Audio Susceptibility) and `zout` (Output Impedance, dBΩ).";

#[derive(Debug, Deserialize)]
pub struct PiStreamRequest {
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub api_key: Option<String>,
    #[serde(default)]
    pub thinking_level: Option<String>,
    #[serde(default)]
    pub temperature: Option<f64>,
    #[serde(default)]
    pub history: Vec<PiHistoryMsg>,
    pub prompt: String,
    #[serde(default)]
    pub context_summary: Option<String>,
    #[serde(default)]
    pub max_turns: Option<usize>,
    #[serde(default)]
    pub ptc_mode: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct PiHistoryMsg {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Default, Clone)]
struct PartialToolCall {
    id: String,
    name: String,
    arguments: String,
}

/// Complete live tool schema catalog exposed to the Pi Harness (matches all live canvas tools + PTC).
pub fn pi_tool_definitions(ptc_enabled: bool) -> Value {
    let mut val = json!([
        {
            "type": "function",
            "function": {
                "name": "set_schematic",
                "description": "Atomically replace the entire live workbench schematic with a complete CircuitIR JSON (auto-syncs nodes & signals, validates, simulates, and broadcasts live). Prefer this or `run_ptc` over adding 10+ elements one by one.",
                "parameters": {
                    "type": "object",
                    "properties": { "circuit": { "type": "object" } },
                    "required": ["circuit"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "batch_add_elements",
                "description": "Add multiple power/control/logic elements to the current schematic in ONE atomic call.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "elements": { "type": "array", "items": { "type": "object" } }
                    },
                    "required": ["elements"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "get_schematic",
                "description": "Read the current live workbench schematic CircuitIR JSON and topology diagnostics.",
                "parameters": { "type": "object", "properties": {} }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "new_schematic",
                "description": "Create a new blank, buck_ol, or boost_ol schematic on the live canvas.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "template": { "type": "string", "enum": ["blank", "buck_ol", "boost_ol"] },
                        "name": { "type": "string" }
                    }
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "add_element",
                "description": "Add any power, port/net_label, control, or digital logic element onto the live canvas. Required fields: `kind`, `id`, plus pins (`p`/`n` for R/C/L/V/I/Switch; `anode`/`cathode` for diode; `inp`/`inn`/`out` for comparator; `set`/`reset`/`out` for sr_latch; `ins` array + `out` for and/or/nand/nor/xor/summer; `in` + `out` for not/gain/integrator/limiter).",
                "parameters": {
                    "type": "object",
                    "properties": { "element": { "type": "object" } },
                    "required": ["element"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "transform_element",
                "description": "Set CAD layout geometry on an element (or subcircuit group): x, y, rot (0/90/180/270), flipX, flipY.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "x": { "type": "number" },
                        "y": { "type": "number" },
                        "rot": { "type": "number" },
                        "flipX": { "type": "boolean" },
                        "flipY": { "type": "boolean" }
                    },
                    "required": ["id"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "manage_subcircuit",
                "description": "Package elements into a hierarchical collapsible Subcircuit macro block (group, collapse, expand, ungroup).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["group", "collapse", "expand", "ungroup"] },
                        "group_id": { "type": "string" },
                        "name": { "type": "string" },
                        "members": { "type": "array", "items": { "type": "string" } },
                        "collapsed": { "type": "boolean" }
                    },
                    "required": ["action"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "update_element",
                "description": "Patch an existing element's parameters, pins, new_id, ESR/ESL/DCR, weights, waveform, or control mode.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "patch": { "type": "object" }
                    },
                    "required": ["id", "patch"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "remove_element",
                "description": "Remove an element by ID from the live schematic.",
                "parameters": {
                    "type": "object",
                    "properties": { "id": { "type": "string" } },
                    "required": ["id"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "connect_pins",
                "description": "Wire two element pins onto a shared net/signal, or tie a single pin to gnd/net.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "src_id": { "type": "string" },
                        "src_pin": { "type": "string" },
                        "dst_id": { "type": "string" },
                        "dst_pin": { "type": "string" },
                        "net": { "type": "string" }
                    },
                    "required": ["src_id", "src_pin"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "add_port",
                "description": "Add an input port to a multi-port element or add a waveform probe (element_id='probe', net='v(sw)').",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "element_id": { "type": "string" },
                        "net": { "type": "string" },
                        "weight": { "type": "number" }
                    },
                    "required": ["element_id", "net"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "set_parameter",
                "description": "Set or create a $Param value on the live schematic and re-run live simulation.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "param": { "type": "string" },
                        "value": { "type": "number" }
                    },
                    "required": ["param", "value"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "run_simulation",
                "description": "Run POP, AC Bode, transient, and stability analysis on the live schematic and push results to the UI.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "mode": { "type": "string", "enum": ["all", "pop", "ac", "transient", "stability"] }
                    }
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "analyze_stability",
                "description": "Inspect Floquet eigenvalues, damping ratio zeta, subharmonic risk, per-cycle multi-toggle, and AC margins.",
                "parameters": { "type": "object", "properties": {} }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "run_monte_carlo",
                "description": "Run parallel Monte Carlo tolerance & worst-case corner yield analysis across parameter tolerances.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "tolerances": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "param": { "type": "string" },
                                    "tolerancePct": { "type": "number" },
                                    "distribution": { "type": "string", "enum": ["gaussian", "uniform"] }
                                },
                                "required": ["param", "tolerancePct"]
                            }
                        },
                        "samples": { "type": "integer" },
                        "includeStability": { "type": "boolean" }
                    },
                    "required": ["tolerances"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "design_compensator",
                "description": "Synthesize a Type I/II/III compensator via K-Factor or manual poles/zeros, returning op-amp RC BOM and optionally applying live.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "comp_type": { "type": "string", "enum": ["type1", "type2", "type3"] },
                        "target_fc_hz": { "type": "number" },
                        "target_pm_deg": { "type": "number" },
                        "f_ugf": { "type": "number" },
                        "f_z1": { "type": "number" },
                        "f_p1": { "type": "number" },
                        "f_z2": { "type": "number" },
                        "f_p2": { "type": "number" },
                        "r1_ohm": { "type": "number" },
                        "apply": { "type": "boolean" }
                    }
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "run_fft_spectrum",
                "description": "Compute Hann-windowed Radix-2 FFT spectrum of a POP steady-state signal.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "signal": { "type": "string" },
                        "cycles": { "type": "integer" },
                        "n_bins": { "type": "integer" }
                    }
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "measure_waveform",
                "description": "Measure min, max, pk-pk, avg, RMS, and optional A/B dual-cursor readout on any waveform signal.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "signal": { "type": "string" },
                        "cycles": { "type": "integer" },
                        "t_a": { "type": "number" },
                        "t_b": { "type": "number" }
                    }
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "optimize_design",
                "description": "Parallel multi-parameter design optimizer targeting vout, max_ripple_v, min_phase_margin_deg, min_efficiency_pct.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "params": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "name": { "type": "string" },
                                    "min": { "type": "number" },
                                    "max": { "type": "number" },
                                    "log_scale": { "type": "boolean" }
                                },
                                "required": ["name", "min", "max"]
                            }
                        },
                        "target_vout": { "type": "number" },
                        "max_ripple_v": { "type": "number" },
                        "min_phase_margin_deg": { "type": "number" },
                        "min_efficiency_pct": { "type": "number" },
                        "max_iterations": { "type": "integer" },
                        "apply": { "type": "boolean" }
                    },
                    "required": ["params"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "run_step_response",
                "description": "Run a zero-startup POP-seeded Load Step or Line Step transient verification.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "step_kind": { "type": "string", "enum": ["load", "line"] },
                        "step_delta": { "type": "number" },
                        "pre_time_s": { "type": "number" },
                        "pulse_width_s": { "type": "number" },
                        "post_time_s": { "type": "number" },
                        "edge_time_s": { "type": "number" },
                        "settle_band_pct": { "type": "number" }
                    }
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "synthesize_converter",
                "description": "Spec-to-Circuit automated converter synthesizer (auto/buck/boost/flyback) with full POP/AC/Stability/Load Step/MC sign-off.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "topology": { "type": "string", "enum": ["auto", "buck", "boost", "flyback"] },
                        "vin": { "type": "number" },
                        "vout": { "type": "number" },
                        "iout": { "type": "number" },
                        "fswHz": { "type": "number" },
                        "maxRipplePct": { "type": "number" },
                        "targetPmDeg": { "type": "number" },
                        "loadStepPct": { "type": "number" },
                        "runMonteCarlo": { "type": "boolean" },
                        "apply": { "type": "boolean" }
                    },
                    "required": ["vin", "vout", "iout"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "generate_design_report",
                "description": "Generate an engineering design review report (Markdown + printable HTML/PDF) for the live schematic.",
                "parameters": { "type": "object", "properties": {} }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "export_netlist",
                "description": "Export the live schematic to SPICE (.cir), LTspice (.asc), or SIMetrix/SIMPLIS (.sxsch/.sxcmp/.wxsch).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "format": { "type": "string", "enum": ["spice", "ltspice", "sxsch", "sxcmp", "wxsch"] }
                    }
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "get_workbench_guide",
                "description": "Look up authoritative VeloPWL user-guide knowledge on UI controls, Bode/AC sweep setup, POP vs Transient, ACOT/COT design, Compensator Designer, CAD shortcuts, Plugins/SIMPLIS, or troubleshooting so you can act as a knowledgeable guide.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "topic": {
                            "type": "string",
                            "enum": ["overview", "bode_ac", "pop_transient", "acot_cot", "compensator", "cad_shortcuts", "plugins_simplis", "elements_schema", "troubleshooting"]
                        }
                    },
                    "required": ["topic"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "guide_ui_action",
                "description": "Interactively guide the user on the live VeloPWL workbench: switch dock tab (scope/bode/stability), switch POP/Transient, switch view layout (schematic/split/scope), highlight/select a schematic element, fix Bode AC source/probe/mode and re-sweep, open Compensator Designer or Shortcuts cheatsheet, and show a concise on-canvas guide hint.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "tab": { "type": "string", "enum": ["scope", "bode", "stability"] },
                        "scope_source": { "type": "string", "enum": ["pop", "transient"] },
                        "view_layout": { "type": "string", "enum": ["schematic", "split", "scope"] },
                        "focus_element": { "type": "string", "description": "Element ID to highlight on the schematic canvas" },
                        "ac_mode": { "type": "string", "enum": ["auto", "gvd", "gvr", "loop_gain"] },
                        "ac_source": { "type": "string", "description": "Voltage source ID for AC injection, e.g. VREF" },
                        "bode_probe": { "type": "string", "description": "Output node name for Bode probe, e.g. vout" },
                        "run_ac": { "type": "boolean", "description": "Trigger an immediate Bode sweep after updating AC config" },
                        "open_comp_designer": { "type": "boolean" },
                        "open_shortcuts": { "type": "boolean" },
                        "hint": { "type": "string", "description": "Short 1-line Chinese guide toast shown on the workbench" }
                    }
                }
            }
        }
    ]);
    if ptc_enabled {
        if let Some(arr) = val.as_array_mut() {
            arr.insert(
                0,
                json!({
                    "type": "function",
                    "function": {
                        "name": "run_ptc",
                        "description": "DSH / Programmatic Tool Calling (PTC) sandboxed JavaScript orchestrator. Write ONE JS script using `velopwl.setSchematic(ir)`, `velopwl.addElements([...])`, `velopwl.setParameter(k,v)`, `velopwl.runTransient()`, `velopwl.runPop()`, `velopwl.analyzeStability()`, `velopwl.synthesizeConverter(spec)`, `console.log(...)`, and `return { ... }` to design, build, simulate, and iteratively tune a complete circuit in a single fast turn!",
                        "parameters": {
                            "type": "object",
                            "properties": {
                                "code": {
                                    "type": "string",
                                    "description": "Standard ES2023 JavaScript body (supports top-level `return`). Call `velopwl.*` methods synchronously."
                                }
                            },
                            "required": ["code"]
                        }
                    }
                }),
            );
        }
    }
    val
}

async fn emit(tx: &mpsc::Sender<Result<Event, Infallible>>, payload: Value) -> bool {
    let ev = Event::default().data(payload.to_string());
    tx.send(Ok(ev)).await.is_ok()
}

/// Apply a single OpenAI SSE JSON chunk into the running turn state and emit Pi delta events.
fn ingest_sse_chunk(
    chunk: &Value,
    text_acc: &mut String,
    thinking_acc: &mut String,
    tool_calls: &mut BTreeMap<usize, PartialToolCall>,
    finish_reason: &mut Option<String>,
) -> Vec<Value> {
    let mut events = Vec::new();
    let Some(choice) = chunk.pointer("/choices/0") else {
        return events;
    };
    if let Some(fr) = choice.get("finish_reason").and_then(|x| x.as_str()) {
        if !fr.is_empty() {
            *finish_reason = Some(fr.to_string());
        }
    }

    let delta = choice
        .get("delta")
        .or_else(|| choice.get("message"))
        .unwrap_or(&Value::Null);

    // Stream thinking / reasoning tokens (DeepSeek R1, QwQ, Kimi, OpenRouter, Gemini)
    if let Some(r) = delta
        .get("reasoning_content")
        .or_else(|| delta.get("reasoning"))
        .and_then(|x| x.as_str())
    {
        if !r.is_empty() {
            thinking_acc.push_str(r);
            events.push(json!({ "type": "thinking_delta", "delta": r }));
        }
    }

    // Stream assistant text tokens
    if let Some(c) = delta.get("content").and_then(|x| x.as_str()) {
        if !c.is_empty() {
            text_acc.push_str(c);
            events.push(json!({ "type": "text_delta", "delta": c }));
        }
    }

    // Reassemble streamed tool call fragments
    if let Some(tcs) = delta.get("tool_calls").and_then(|x| x.as_array()) {
        for (fallback_idx, tc) in tcs.iter().enumerate() {
            let idx = tc
                .get("index")
                .and_then(|x| x.as_u64())
                .map(|x| x as usize)
                .unwrap_or(fallback_idx);
            let entry = tool_calls.entry(idx).or_default();
            if let Some(id) = tc.get("id").and_then(|x| x.as_str()) {
                if !id.is_empty() {
                    entry.id = id.to_string();
                }
            }
            if let Some(fn_obj) = tc.get("function") {
                if let Some(name) = fn_obj.get("name").and_then(|x| x.as_str()) {
                    entry.name.push_str(name);
                }
                if let Some(args) = fn_obj.get("arguments").and_then(|x| x.as_str()) {
                    entry.arguments.push_str(args);
                }
            }
        }
    }

    events
}

fn summarize_tool_result(res: &Value) -> String {
    if let Some(err) = res.get("error").and_then(|x| x.as_str()) {
        return format!("错误：{err}");
    }
    if let Some(v) = res.get("valid").and_then(|x| x.as_bool()) {
        if !v {
            return "拓扑校验存在错误".to_string();
        }
    }
    if let Some(calls) = res.get("toolCalls").and_then(|x| x.as_array()) {
        return format!("PTC 完成（内部执行 {} 次工具）", calls.len());
    }
    if let Some(el) = res.get("elements").and_then(|x| x.as_u64()) {
        return format!("画布已更新（{el} 元件）");
    }
    if let Some(health) = res.pointer("/stability/overall_health").and_then(|x| x.as_str()) {
        return format!("稳定性状态：{health}");
    }
    if let Some(fname) = res.get("filename").and_then(|x| x.as_str()) {
        return format!("已生成 {fname}");
    }
    "完成".to_string()
}

/// Truncate very large tool JSON payloads before feeding back into LLM context to protect token budget.
fn compact_tool_output(val: &Value) -> String {
    let raw = serde_json::to_string(val).unwrap_or_else(|_| "{}".to_string());
    const MAX_CHARS: usize = 14_000;
    if raw.chars().count() <= MAX_CHARS {
        return raw;
    }
    let truncated: String = raw.chars().take(MAX_CHARS).collect();
    format!("{truncated}...[truncated]")
}

pub async fn api_pi_stream(
    State(state): State<AppState>,
    Json(req): Json<PiStreamRequest>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let (tx, rx) = mpsc::channel::<Result<Event, Infallible>>(128);

    tokio::spawn(async move {
        let (base_url, model) = resolve_effective_endpoint(req.base_url.as_deref(), req.model.as_deref());
        let thinking = normalize_thinking_level(req.thinking_level.as_deref());
        let max_turns = req.max_turns.unwrap_or(MAX_PI_TURNS).clamp(1, 32);
        let ptc_enabled = req.ptc_mode.unwrap_or(true);

        let (resolved_key, auth_source) = match resolve_api_key(req.api_key.as_deref(), &base_url) {
            Ok(v) => v,
            Err(e) => {
                let _ = emit(&tx, json!({ "type": "error", "message": e })).await;
                let _ = emit(&tx, json!({ "type": "agent_end", "turns": 0, "actions": [] })).await;
                return;
            }
        };

        if !emit(
            &tx,
            json!({
                "type": "agent_start",
                "harness": HARNESS_NAME,
                "harness_version": HARNESS_VERSION,
                "model": model,
                "thinking_level": thinking,
                "auth_source": auth_source,
                "max_turns": max_turns
            }),
        )
        .await
        {
            return;
        }

        let client = match reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(240))
            .build()
        {
            Ok(c) => c,
            Err(e) => {
                let _ = emit(
                    &tx,
                    json!({ "type": "error", "message": format!("HTTP 客户端初始化失败：{e}") }),
                )
                .await;
                let _ = emit(&tx, json!({ "type": "agent_end", "turns": 0, "actions": [] })).await;
                return;
            }
        };

        let sys_content = match req
            .context_summary
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(ctx) => format!("{PI_SYSTEM_PROMPT}\n\n{ctx}"),
            None => PI_SYSTEM_PROMPT.to_string(),
        };

        let mut messages: Vec<Value> = vec![json!({ "role": "system", "content": sys_content })];
        for h in req.history.iter().rev().take(10).rev() {
            if matches!(h.role.as_str(), "user" | "assistant") && !h.content.trim().is_empty() {
                messages.push(json!({ "role": h.role, "content": h.content }));
            }
        }
        messages.push(json!({ "role": "user", "content": req.prompt }));

        let tools = pi_tool_definitions(ptc_enabled);
        let endpoint = format!("{}/chat/completions", base_url.trim_end_matches('/'));
        let mut action_log: Vec<String> = Vec::new();
        let mut turns_completed = 0usize;
        let mut ended_with_pending_tools = false;
        let mut strip_reasoning_effort = thinking == "off";

        for turn in 1..=max_turns {
            if !emit(&tx, json!({ "type": "turn_start", "turn": turn })).await {
                return;
            }

            let build_payload = |include_reasoning: bool| {
                let mut p = json!({
                    "model": model,
                    "messages": messages,
                    "tools": tools,
                    "tool_choice": "auto",
                    "temperature": req.temperature.unwrap_or(0.2),
                    "stream": true
                });
                if include_reasoning && thinking != "off" {
                    p["reasoning_effort"] = json!(thinking);
                }
                p
            };

            let send_stream = |payload: Value| {
                let mut b = client
                    .post(&endpoint)
                    .header("Content-Type", "application/json")
                    .header("Accept", "text/event-stream, application/json")
                    .json(&payload);
                if let Some(k) = &resolved_key {
                    b = b.bearer_auth(k);
                }
                b.send()
            };

            let mut resp = match send_stream(build_payload(!strip_reasoning_effort)).await {
                Ok(r) => r,
                Err(e) => {
                    let _ = emit(
                        &tx,
                        json!({ "type": "error", "message": format!("LLM 请求连接失败 ({endpoint})：{e}") }),
                    )
                    .await;
                    break;
                }
            };

            // Graceful fallback if upstream rejects `reasoning_effort` with HTTP 400
            if resp.status() == reqwest::StatusCode::BAD_REQUEST && !strip_reasoning_effort {
                strip_reasoning_effort = true;
                resp = match send_stream(build_payload(false)).await {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = emit(
                            &tx,
                            json!({ "type": "error", "message": format!("LLM 请求连接失败 ({endpoint})：{e}") }),
                        )
                        .await;
                        break;
                    }
                };
            }

            if !resp.status().is_success() {
                let code = resp.status().as_u16();
                let body = resp.text().await.unwrap_or_default();
                let snippet: String = body.chars().take(320).collect();
                let _ = emit(
                    &tx,
                    json!({ "type": "error", "message": format!("LLM HTTP {code}：{snippet}") }),
                )
                .await;
                break;
            }

            let content_type = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_ascii_lowercase();

            let mut text_acc = String::new();
            let mut thinking_acc = String::new();
            let mut tool_calls: BTreeMap<usize, PartialToolCall> = BTreeMap::new();
            let mut finish_reason: Option<String> = None;

            if content_type.contains("application/json") && !content_type.contains("event-stream") {
                // Non-SSE fallback (for proxies that return a single JSON completion even when stream:true)
                let body = resp.text().await.unwrap_or_default();
                if let Ok(parsed) = serde_json::from_str::<Value>(&body) {
                    let evs = ingest_sse_chunk(
                        &parsed,
                        &mut text_acc,
                        &mut thinking_acc,
                        &mut tool_calls,
                        &mut finish_reason,
                    );
                    for ev in evs {
                        if !emit(&tx, ev).await {
                            return;
                        }
                    }
                }
            } else {
                // Real incremental SSE token streaming
                let mut byte_stream = resp.bytes_stream();
                let mut line_buf = String::new();

                while let Some(chunk_res) = byte_stream.next().await {
                    let bytes = match chunk_res {
                        Ok(b) => b,
                        Err(e) => {
                            let _ = emit(
                                &tx,
                                json!({ "type": "error", "message": format!("流式传输中断：{e}") }),
                            )
                            .await;
                            break;
                        }
                    };
                    line_buf.push_str(&String::from_utf8_lossy(&bytes));
                    while let Some(pos) = line_buf.find('\n') {
                        let raw_line = line_buf[..pos].trim().to_string();
                        line_buf.drain(..=pos);
                        if raw_line.is_empty() || raw_line.starts_with(':') {
                            continue;
                        }
                        let data = raw_line
                            .strip_prefix("data:")
                            .map(str::trim)
                            .unwrap_or(raw_line.as_str());
                        if data == "[DONE]" {
                            continue;
                        }
                        if let Ok(parsed) = serde_json::from_str::<Value>(data) {
                            let evs = ingest_sse_chunk(
                                &parsed,
                                &mut text_acc,
                                &mut thinking_acc,
                                &mut tool_calls,
                                &mut finish_reason,
                            );
                            for ev in evs {
                                if !emit(&tx, ev).await {
                                    return;
                                }
                            }
                        }
                    }
                }
                // Flush trailing buffered line if upstream didn't end with newline
                let tail = line_buf.trim();
                if !tail.is_empty() && tail != "data: [DONE]" && tail != "[DONE]" {
                    let data = tail.strip_prefix("data:").map(str::trim).unwrap_or(tail);
                    if let Ok(parsed) = serde_json::from_str::<Value>(data) {
                        let evs = ingest_sse_chunk(
                            &parsed,
                            &mut text_acc,
                            &mut thinking_acc,
                            &mut tool_calls,
                            &mut finish_reason,
                        );
                        for ev in evs {
                            if !emit(&tx, ev).await {
                                return;
                            }
                        }
                    }
                }
            }

            turns_completed = turn;

            if tool_calls.is_empty() {
                ended_with_pending_tools = false;
                let _ = emit(
                    &tx,
                    json!({
                        "type": "turn_end",
                        "turn": turn,
                        "stop_reason": finish_reason.unwrap_or_else(|| "stop".to_string())
                    }),
                )
                .await;
                break;
            }
            ended_with_pending_tools = true;

            // Record assistant tool_call turn in conversation history
            let formatted_tcs: Vec<Value> = tool_calls
                .iter()
                .map(|(idx, tc)| {
                    let id = if tc.id.is_empty() {
                        format!("call_{turn}_{idx}")
                    } else {
                        tc.id.clone()
                    };
                    json!({
                        "id": id,
                        "type": "function",
                        "function": {
                            "name": tc.name,
                            "arguments": if tc.arguments.is_empty() { "{}" } else { tc.arguments.as_str() }
                        }
                    })
                })
                .collect();

            messages.push(json!({
                "role": "assistant",
                "content": if text_acc.is_empty() { Value::Null } else { json!(text_acc) },
                "tool_calls": formatted_tcs
            }));

            // Execute each requested tool directly in-process via VeloPWL live canvas engine
            for (idx, tc) in tool_calls.iter() {
                let call_id = if tc.id.is_empty() {
                    format!("call_{turn}_{idx}")
                } else {
                    tc.id.clone()
                };
                let fn_name = tc.name.clone();
                let fn_args: Value = serde_json::from_str(&tc.arguments).unwrap_or_else(|_| json!({}));

                action_log.push(fn_name.clone());
                if !emit(
                    &tx,
                    json!({
                        "type": "tool_execution_start",
                        "tool_call_id": call_id,
                        "tool_name": fn_name,
                        "arguments": fn_args
                    }),
                )
                .await
                {
                    return;
                }

                let t0 = Instant::now();
                let tool_val = match crate::execute_canvas_tool(state.clone(), fn_name.clone(), fn_args).await
                {
                    Ok(v) => v,
                    Err(e) => json!({ "error": e }),
                };
                let elapsed_ms = (t0.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0;
                let ok = tool_val.get("error").is_none()
                    && tool_val.get("ok").and_then(|x| x.as_bool()).unwrap_or(true);
                let summary = summarize_tool_result(&tool_val);
                let ptc_logs = tool_val.get("logs").cloned();
                let ptc_calls = tool_val.get("toolCalls").cloned();

                if !emit(
                    &tx,
                    json!({
                        "type": "tool_execution_end",
                        "tool_call_id": call_id,
                        "tool_name": fn_name,
                        "ok": ok,
                        "summary": summary,
                        "elapsed_ms": elapsed_ms,
                        "logs": ptc_logs,
                        "tool_calls": ptc_calls
                    }),
                )
                .await
                {
                    return;
                }

                messages.push(json!({
                    "role": "tool",
                    "tool_call_id": call_id,
                    "content": compact_tool_output(&tool_val)
                }));
            }

            let _ = emit(
                &tx,
                json!({
                    "type": "turn_end",
                    "turn": turn,
                    "stop_reason": "tool_calls"
                }),
            )
            .await;
        }

        if ended_with_pending_tools {
            let _ = emit(
                &tx,
                json!({
                    "type": "text_delta",
                    "delta": format!("\n\n> ⚠️ 已达到单次最大编排轮次（{max_turns} 轮），请回复「继续」以完成剩余步骤。")
                }),
            )
            .await;
        }

        let _ = emit(
            &tx,
            json!({
                "type": "agent_end",
                "harness": HARNESS_NAME,
                "ptc_mode": ptc_enabled,
                "turns": turns_completed,
                "actions": action_log
            }),
        )
        .await;
    });

    Sse::new(ReceiverStream::new(rx)).keep_alive(KeepAlive::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ingests_streamed_thinking_text_and_fragmented_tool_calls() {
        let mut text = String::new();
        let mut thinking = String::new();
        let mut tcs = BTreeMap::new();
        let mut fr = None;

        let c1 = json!({
            "choices": [{ "delta": { "reasoning_content": "先检查" } }]
        });
        let e1 = ingest_sse_chunk(&c1, &mut text, &mut thinking, &mut tcs, &mut fr);
        assert_eq!(e1.len(), 1);
        assert_eq!(e1[0]["type"], "thinking_delta");
        assert_eq!(thinking, "先检查");

        let c2 = json!({
            "choices": [{ "delta": { "content": "你好" } }]
        });
        let e2 = ingest_sse_chunk(&c2, &mut text, &mut thinking, &mut tcs, &mut fr);
        assert_eq!(e2[0]["type"], "text_delta");
        assert_eq!(text, "你好");

        let c3 = json!({
            "choices": [{
                "delta": {
                    "tool_calls": [{
                        "index": 0,
                        "id": "call_1",
                        "function": { "name": "set_param", "arguments": "{\"param\":" }
                    }]
                }
            }]
        });
        let c4 = json!({
            "choices": [{
                "delta": {
                    "tool_calls": [{
                        "index": 0,
                        "function": { "name": "eter", "arguments": "\"L\",\"value\":22e-6}" }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        });
        ingest_sse_chunk(&c3, &mut text, &mut thinking, &mut tcs, &mut fr);
        ingest_sse_chunk(&c4, &mut text, &mut thinking, &mut tcs, &mut fr);

        assert_eq!(tcs.len(), 1);
        assert_eq!(tcs[&0].id, "call_1");
        assert_eq!(tcs[&0].name, "set_parameter");
        assert_eq!(tcs[&0].arguments, "{\"param\":\"L\",\"value\":22e-6}");
        assert_eq!(fr.as_deref(), Some("tool_calls"));
    }

    #[tokio::test]
    async fn pi_harness_streams_thinking_tool_call_and_reply_e2e() {
        use axum::routing::{get, post};
        use axum::Router;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        // 1. Spawn a mock OpenAI-compatible SSE LLM server
        let turn_counter = Arc::new(AtomicUsize::new(0));
        let tc_clone = turn_counter.clone();
        let mock_app = Router::new()
            .route(
                "/v1/models",
                get(|| async {
                    Json(json!({
                        "object": "list",
                        "data": [
                            { "id": "pi-test-model", "owned_by": "mock" },
                            { "id": "deepseek-reasoner", "owned_by": "mock" }
                        ]
                    }))
                }),
            )
            .route(
                "/v1/chat/completions",
                post(move |Json(_body): Json<Value>| {
                    let c = tc_clone.clone();
                    async move {
                        let n = c.fetch_add(1, Ordering::SeqCst);
                        let sse_body = if n == 0 {
                            // Turn 1: stream thinking delta + tool call to get_schematic
                            concat!(
                                "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"先检查当前原理图\"}}]}\n\n",
                                "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_mock_1\",\"function\":{\"name\":\"get_schematic\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
                                "data: [DONE]\n\n"
                            )
                        } else {
                            // Turn 2: stream final answer tokens
                            concat!(
                                "data: {\"choices\":[{\"delta\":{\"content\":\"画布已读取\"}}]}\n\n",
                                "data: {\"choices\":[{\"delta\":{\"content\":\"完成！\"},\"finish_reason\":\"stop\"}]}\n\n",
                                "data: [DONE]\n\n"
                            )
                        };
                        (
                            [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                            sse_body,
                        )
                    }
                }),
            );

        let mock_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_addr = mock_listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(mock_listener, mock_app).await;
        });

        // 2. Spawn VeloPWL server
        let app = crate::build_router(None);
        let srv_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let srv_addr = srv_listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(srv_listener, app).await;
        });

        let client = reqwest::Client::new();
        let mock_base = format!("http://{mock_addr}/v1");
        let token = crate::local_api_token();

        // Verify /api/llm/models
        let models_res: Value = client
            .post(format!("http://{srv_addr}/api/llm/models"))
            .header("Authorization", format!("Bearer {token}"))
            .json(&json!({ "base_url": mock_base, "api_key": "sk-mock" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(models_res["ok"], true);
        assert_eq!(models_res["count"], 2);
        assert_eq!(models_res["harness"], "pi");

        // Verify /api/agent/pi/stream end-to-end SSE events
        let stream_resp = client
            .post(format!("http://{srv_addr}/api/agent/pi/stream"))
            .header("Authorization", format!("Bearer {token}"))
            .json(&json!({
                "base_url": mock_base,
                "model": "pi-test-model",
                "api_key": "sk-mock",
                "thinking_level": "high",
                "prompt": "查看当前电路"
            }))
            .send()
            .await
            .unwrap();
        assert!(stream_resp.status().is_success());
        let body_text = stream_resp.text().await.unwrap();
        assert!(body_text.contains("\"type\":\"agent_start\""));
        assert!(body_text.contains("\"harness\":\"pi\""));
        assert!(body_text.contains("\"type\":\"thinking_delta\""));
        assert!(body_text.contains("先检查当前原理图"));
        assert!(body_text.contains("\"type\":\"tool_execution_start\""));
        assert!(body_text.contains("\"tool_name\":\"get_schematic\""));
        assert!(body_text.contains("\"type\":\"tool_execution_end\""));
        assert!(body_text.contains("画布已读取"));
        assert!(body_text.contains("完成！"));
        assert!(body_text.contains("\"type\":\"agent_end\""));
    }
}
