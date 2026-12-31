//! Pure live schematic editing primitives shared by velopwl-server (Web Agent) and velopwl-mcp.

use crate::model::{
    Analysis, CircuitIR, Element, ElementLayout, SubcircuitGroup, SwitchControl, TransientAnalysis,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Create a starter schematic (`blank`, `buck_ol`, `boost_ol`, `v2cot`).
pub fn new_schematic(template: &str, name: &str) -> CircuitIR {
    let title = if name.trim().is_empty() {
        "new-schematic"
    } else {
        name.trim()
    };
    let val = match template {
        "v2cot" => {
            let mut data: Value = serde_json::from_str(include_str!("../../../examples/v2cot_buck_12v5v.circuit.json"))
                .expect("bundled V²-COT template");
            data["meta"]["name"] = json!(title);
            data
        }
        "boost_ol" | "boost" => json!({
            "schemaVersion": "0.1.0",
            "meta": { "name": title, "description": "12V->24V Boost schematic", "tags": ["custom", "boost"] },
            "parameters": { "Vin": 12.0, "D": 0.5, "fsw": 200000.0, "L": 100e-6, "Rdcr": 0.02, "C": 100e-6, "Resr": 0.05, "Rload": 20.0 },
            "nodes": ["gnd", "vin", "sw", "vout"],
            "ground": "gnd",
            "signals": [],
            "elements": [
                { "id": "V1", "kind": "vsource", "p": "vin", "n": "gnd", "waveform": { "type": "dc", "value": "$Vin" } },
                { "id": "L1", "kind": "inductor", "p": "vin", "n": "sw", "l": "$L", "ic": 0.0, "dcr": "$Rdcr" },
                { "id": "S1", "kind": "pwl_switch", "p": "sw", "n": "gnd", "on": { "r": 0.04 }, "off": { "r": 1e7 },
                  "control": { "type": "clock", "freq": "$fsw", "duty": "$D", "phaseDeg": 0.0 } },
                { "id": "D1", "kind": "diode", "anode": "sw", "cathode": "vout", "vf": 0.35, "ron": 0.03, "roff": 1e8 },
                { "id": "C1", "kind": "capacitor", "p": "vout", "n": "gnd", "c": "$C", "ic": 0.0, "esr": "$Resr" },
                { "id": "R1", "kind": "resistor", "p": "vout", "n": "gnd", "r": "$Rload" }
            ],
            "analyses": [
                { "id": "tran", "kind": "transient", "tEnd": 0.025, "hInit": 1e-9, "hMin": 1e-12, "hMax": 1e-7,
                  "metricsWindowCycles": 4, "probes": ["v(vout)", "i(L1)", "v(sw)"] }
            ]
        }),
        "buck_ol" | "buck" => json!({
            "schemaVersion": "0.1.0",
            "meta": { "name": title, "description": "12V->5V Buck schematic", "tags": ["custom", "buck"] },
            "parameters": { "Vin": 12.0, "D": 0.42, "fsw": 200000.0, "L": 47e-6, "Rdcr": 0.02, "C": 220e-6, "Resr": 0.05, "Rload": 5.0 },
            "nodes": ["gnd", "vin", "sw", "vout"],
            "ground": "gnd",
            "signals": [],
            "elements": [
                { "id": "V1", "kind": "vsource", "p": "vin", "n": "gnd", "waveform": { "type": "dc", "value": "$Vin" } },
                { "id": "S1", "kind": "pwl_switch", "p": "vin", "n": "sw", "on": { "r": 0.05 }, "off": { "r": 1e7 },
                  "control": { "type": "clock", "freq": "$fsw", "duty": "$D", "phaseDeg": 0.0 } },
                { "id": "D1", "kind": "diode", "anode": "gnd", "cathode": "sw", "vf": 0.3, "ron": 0.02, "roff": 1e8 },
                { "id": "L1", "kind": "inductor", "p": "sw", "n": "vout", "l": "$L", "ic": 0.0, "dcr": "$Rdcr" },
                { "id": "C1", "kind": "capacitor", "p": "vout", "n": "gnd", "c": "$C", "ic": 0.0, "esr": "$Resr" },
                { "id": "R1", "kind": "resistor", "p": "vout", "n": "gnd", "r": "$Rload" }
            ],
            "analyses": [
                { "id": "tran", "kind": "transient", "tEnd": 0.015, "hInit": 1e-9, "hMin": 1e-12, "hMax": 1e-7,
                  "metricsWindowCycles": 4, "probes": ["v(vout)", "i(L1)", "v(sw)"] }
            ]
        }),
        _ => json!({
            "schemaVersion": "0.1.0",
            "meta": { "name": title, "description": "Blank schematic", "tags": ["custom"] },
            "parameters": { "Vin": 12.0, "Rload": 10.0 },
            "nodes": ["gnd", "vin", "vout"],
            "ground": "gnd",
            "signals": [],
            "elements": [
                { "id": "V1", "kind": "vsource", "p": "vin", "n": "gnd", "waveform": { "type": "dc", "value": "$Vin" } },
                { "id": "R1", "kind": "resistor", "p": "vin", "n": "vout", "r": 1.0 },
                { "id": "R2", "kind": "resistor", "p": "vout", "n": "gnd", "r": "$Rload" }
            ],
            "analyses": [
                { "id": "tran", "kind": "transient", "tEnd": 0.005, "hInit": 1e-8, "hMin": 1e-11, "hMax": 1e-6,
                  "metricsWindowCycles": 4, "probes": ["v(vout)", "v(vin)", "i(V1)"] }
            ]
        }),
    };
    serde_json::from_value(val).expect("built-in template valid")
}

/// Recompute `nodes` and `signals` cleanly from all referenced element terminals.
pub fn sync_nets(ir: &mut CircuitIR) {
    let mut elec = BTreeSet::<String>::new();
    let mut sigs = BTreeSet::<String>::new();
    elec.insert(ir.ground.clone());

    for e in &ir.elements {
        match e {
            Element::Resistor { p, n, .. }
            | Element::Capacitor { p, n, .. }
            | Element::Inductor { p, n, .. }
            | Element::Vsource { p, n, .. }
            | Element::Isource { p, n, .. }
            | Element::AcSource { p, n, .. } => {
                elec.insert(p.clone());
                elec.insert(n.clone());
            }
            Element::PwlSwitch { p, n, control, .. } => {
                elec.insert(p.clone());
                elec.insert(n.clone());
                if let SwitchControl::Signal { signal, .. } = control {
                    sigs.insert(signal.clone());
                }
            }
            Element::Diode { anode, cathode, .. } => {
                elec.insert(anode.clone());
                elec.insert(cathode.clone());
            }
            Element::Vcvs { cp, cn, p, n, .. } | Element::Vccs { cp, cn, p, n, .. } => {
                elec.insert(cp.clone());
                elec.insert(cn.clone());
                elec.insert(p.clone());
                elec.insert(n.clone());
            }
            Element::Transformer { p1, n1, p2, n2, .. } => {
                elec.insert(p1.clone());
                elec.insert(n1.clone());
                elec.insert(p2.clone());
                elec.insert(n2.clone());
            }
            Element::Comparator { out, inp, inn, .. } => {
                sigs.insert(out.clone());
                sigs.insert(inp.clone());
                sigs.insert(inn.clone());
            }
            Element::Sawtooth { out, .. } => {
                sigs.insert(out.clone());
            }
            Element::Gain { out, input, .. }
            | Element::Limiter { out, input, .. }
            | Element::Integrator { out, input, .. }
            | Element::Not { out, input, .. } => {
                sigs.insert(out.clone());
                sigs.insert(input.clone());
            }
            Element::Summer { out, ins, .. }
            | Element::And { out, ins, .. }
            | Element::Or { out, ins, .. }
            | Element::Nand { out, ins, .. }
            | Element::Nor { out, ins, .. }
            | Element::Xor { out, ins, .. } => {
                sigs.insert(out.clone());
                for s in ins {
                    sigs.insert(s.clone());
                }
            }
            Element::SrLatch {
                out,
                out_bar,
                set,
                reset,
                ..
            } => {
                sigs.insert(out.clone());
                sigs.insert(set.clone());
                sigs.insert(reset.clone());
                if let Some(qb) = out_bar {
                    sigs.insert(qb.clone());
                }
            }
            Element::Deadtime {
                input,
                out_hi,
                out_lo,
                ..
            } => {
                sigs.insert(input.clone());
                sigs.insert(out_hi.clone());
                sigs.insert(out_lo.clone());
            }
            Element::Compensator { out, vref, vfb, .. } => {
                sigs.insert(out.clone());
                sigs.insert(vref.clone());
                sigs.insert(vfb.clone());
            }
            Element::NetLabel { net, .. } => {
                if !elec.contains(net) && !sigs.contains(net) {
                    elec.insert(net.clone());
                }
            }
            Element::BodeProbe { num, den, .. } => {
                if !elec.contains(num) && !sigs.contains(num) {
                    sigs.insert(num.clone());
                }
                if !elec.contains(den) && !sigs.contains(den) {
                    sigs.insert(den.clone());
                }
            }
        }
    }

    // Keep ground first, preserve existing order for known nodes, append new ones
    let mut nodes: Vec<String> = Vec::new();
    nodes.push(ir.ground.clone());
    for n in &ir.nodes {
        if n != &ir.ground && elec.contains(n) && !nodes.contains(n) {
            nodes.push(n.clone());
        }
    }
    for n in &elec {
        if !nodes.contains(n) {
            nodes.push(n.clone());
        }
    }
    ir.nodes = nodes;
    ir.signals = sigs
        .into_iter()
        .filter(|s| !elec.contains(s) && !(s.starts_with("i(") && s.ends_with(')')))
        .collect();
}

fn alias_key(obj: &mut serde_json::Map<String, Value>, target: &str, aliases: &[&str]) {
    if obj.contains_key(target) {
        return;
    }
    for &a in aliases {
        if let Some(v) = obj.remove(a) {
            obj.insert(target.to_string(), v);
            return;
        }
    }
}

fn ensure_default(obj: &mut serde_json::Map<String, Value>, key: &str, val: Value) {
    if !obj.contains_key(key) {
        obj.insert(key.to_string(), val);
    }
}

fn element_schema_hint(kind: &str) -> &'static str {
    match kind {
        "resistor" => r#"{"kind":"resistor","id":"R1","p":"n1","n":"gnd","r":1000}"#,
        "capacitor" => r#"{"kind":"capacitor","id":"C1","p":"vout","n":"gnd","c":100e-6,"esr":0.01,"ic":0}"#,
        "inductor" => r#"{"kind":"inductor","id":"L1","p":"sw","n":"vout","l":47e-6,"dcr":0.03,"ic":0}"#,
        "diode" => r#"{"kind":"diode","id":"D1","anode":"gnd","cathode":"sw","vf":0.35,"ron":0.02,"roff":1e7}"#,
        "pwl_switch" => r#"{"kind":"pwl_switch","id":"S1","p":"vin","n":"sw","on":{"r":0.02},"off":{"r":1e7},"control":{"type":"signal","signal":"gate","vth":0.5}}"#,
        "vsource" => r#"{"kind":"vsource","id":"V1","p":"vin","n":"gnd","waveform":{"type":"dc","value":12}}"#,
        "isource" => r#"{"kind":"isource","id":"I1","p":"vout","n":"gnd","waveform":{"type":"dc","value":1}}"#,
        "comparator" => r#"{"kind":"comparator","id":"CMP1","inp":"vref","inn":"vfb","out":"trig","voh":1.0,"vol":0.0,"hyst":0.0}"#,
        "sr_latch" => r#"{"kind":"sr_latch","id":"SR1","set":"trig","reset":"timeout","out":"gate","out_bar":"gate_n","vth":0.5,"voh":1.0,"vol":0.0}"#,
        "sawtooth" => r#"{"kind":"sawtooth","id":"RAMP","out":"ramp","freq":200e3,"amp":1.0,"offset":0.0}"#,
        "and" | "or" | "nand" | "nor" | "xor" => r#"{"kind":"and","id":"U1","ins":["a","b"],"out":"y","vth":0.5,"voh":1.0,"vol":0.0}"#,
        "not" => r#"{"kind":"not","id":"INV1","in":"a","out":"y","vth":0.5,"voh":1.0,"vol":0.0}"#,
        "gain" => r#"{"kind":"gain","id":"G1","in":"x","out":"y","k":10.0}"#,
        "integrator" => r#"{"kind":"integrator","id":"INT1","in":"x","out":"y","k":1000.0,"ic":0.0}"#,
        "limiter" => r#"{"kind":"limiter","id":"LIM1","in":"x","out":"y","lo":0.0,"hi":1.0}"#,
        "summer" => r#"{"kind":"summer","id":"SUM1","ins":["vref","vout"],"weights":[1.0,-1.0],"out":"err"}"#,
        "deadtime" => r#"{"kind":"deadtime","id":"DT1","in":"pwm","out_hi":"gh","out_lo":"gl","t_dead":80e-9}"#,
        "compensator" => r#"{"kind":"compensator","id":"COMP1","comp_type":"type3","vref":"vref","vfb":"vout","out":"dctrl","f_ugf":1500,"f_z1":1500,"f_p1":60000,"f_z2":2500,"f_p2":90000,"lo":0.05,"hi":0.95}"#,
        "net_label" => r#"{"kind":"net_label","id":"LBL1","net":"vout","role":"out"}"#,
        "ac_source" => r#"{"kind":"ac_source","id":"VAC1","p":"fb_inj","n":"vout","source_type":"voltage","ac_mag":1.0}"#,
        "bode_probe" => r#"{"kind":"bode_probe","id":"BODE1","num":"vout","den":"fb_inj","source":"VAC1"}"#,
        _ => r#"{"kind":"<kind>","id":"<ID>",...}"#,
    }
}

/// Normalize forgiving LLM field aliases and supply sensible defaults before strict `Element` deserialization.
pub fn normalize_element_json(mut el_json: Value) -> Value {
    let Some(obj) = el_json.as_object_mut() else {
        return el_json;
    };
    alias_key(obj, "kind", &["type", "element_type"]);
    let kind = obj
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !kind.is_empty() {
        obj.insert("kind".to_string(), Value::String(kind.clone()));
    }

    match kind.as_str() {
        "resistor" => {
            alias_key(obj, "r", &["value", "val", "resistance"]);
            alias_key(obj, "p", &["a", "n1", "pos"]);
            alias_key(obj, "n", &["b", "n2", "neg"]);
        }
        "capacitor" => {
            alias_key(obj, "c", &["value", "val", "capacitance"]);
            alias_key(obj, "p", &["a", "n1", "pos"]);
            alias_key(obj, "n", &["b", "n2", "neg"]);
        }
        "inductor" => {
            alias_key(obj, "l", &["value", "val", "inductance"]);
            alias_key(obj, "p", &["a", "n1", "pos"]);
            alias_key(obj, "n", &["b", "n2", "neg"]);
        }
        "diode" => {
            alias_key(obj, "anode", &["a", "p", "pos"]);
            alias_key(obj, "cathode", &["k", "c", "n", "neg"]);
            ensure_default(obj, "vf", json!(0.35));
            ensure_default(obj, "ron", json!(0.02));
            ensure_default(obj, "roff", json!(1e7));
        }
        "pwl_switch" => {
            alias_key(obj, "p", &["d", "drain", "a", "pos"]);
            alias_key(obj, "n", &["s", "source", "b", "neg"]);
            ensure_default(obj, "on", json!({"r": 0.02}));
            ensure_default(obj, "off", json!({"r": 1e7}));
            if !obj.contains_key("control") {
                if let Some(sig) = obj.remove("gate").or_else(|| obj.remove("signal")) {
                    obj.insert("control".to_string(), json!({"type": "signal", "signal": sig, "vth": 0.5}));
                }
            }
            if let Some(ctrl) = obj.get_mut("control").and_then(|v| v.as_object_mut()) {
                let ctype = ctrl
                    .get("type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if ctype == "signal" {
                    alias_key(ctrl, "signal", &["gate", "net", "name", "in"]);
                    ensure_default(ctrl, "vth", json!(0.5));
                } else if ctype == "clock" {
                    alias_key(ctrl, "freq", &["f", "fsw"]);
                    alias_key(ctrl, "duty", &["d"]);
                    ensure_default(ctrl, "phaseDeg", json!(0.0));
                }
            }
        }
        "vsource" | "isource" => {
            alias_key(obj, "p", &["pos", "a", "n1"]);
            alias_key(obj, "n", &["neg", "b", "n2"]);
            if !obj.contains_key("waveform") {
                if let Some(v) = obj.remove("value").or_else(|| obj.remove("dc")).or_else(|| obj.remove("v")) {
                    obj.insert("waveform".to_string(), json!({"type": "dc", "value": v}));
                }
            }
        }
        "comparator" => {
            alias_key(obj, "inp", &["in_p", "pos", "plus", "vp", "p", "noninv", "in1"]);
            alias_key(obj, "inn", &["in_n", "neg", "minus", "vn", "n", "inv", "in2"]);
            alias_key(obj, "out", &["output", "y", "q"]);
            ensure_default(obj, "voh", json!(1.0));
            ensure_default(obj, "vol", json!(0.0));
            ensure_default(obj, "hyst", json!(0.0));
        }
        "sr_latch" => {
            alias_key(obj, "set", &["s", "in_s", "set_in"]);
            alias_key(obj, "reset", &["r", "rst", "in_r", "reset_in"]);
            alias_key(obj, "out", &["q", "output", "y"]);
            alias_key(obj, "out_bar", &["qb", "q_bar", "qn", "q_not"]);
            ensure_default(obj, "vth", json!(0.5));
            ensure_default(obj, "voh", json!(1.0));
            ensure_default(obj, "vol", json!(0.0));
        }
        "and" | "or" | "nand" | "nor" | "xor" => {
            alias_key(obj, "out", &["output", "y", "q"]);
            alias_key(obj, "ins", &["inputs", "in"]);
            if !obj.contains_key("ins") {
                let mut collected = Vec::new();
                for k in ["in1", "in2", "in3", "a", "b", "c"] {
                    if let Some(v) = obj.remove(k) {
                        collected.push(v);
                    }
                }
                if !collected.is_empty() {
                    obj.insert("ins".to_string(), Value::Array(collected));
                }
            }
            ensure_default(obj, "vth", json!(0.5));
            ensure_default(obj, "voh", json!(1.0));
            ensure_default(obj, "vol", json!(0.0));
        }
        "not" => {
            alias_key(obj, "in", &["input", "in_sig", "a", "sig"]);
            alias_key(obj, "out", &["output", "y", "q"]);
            ensure_default(obj, "vth", json!(0.5));
            ensure_default(obj, "voh", json!(1.0));
            ensure_default(obj, "vol", json!(0.0));
        }
        "gain" => {
            alias_key(obj, "in", &["input", "in_sig", "sig"]);
            alias_key(obj, "out", &["output", "y"]);
            alias_key(obj, "k", &["gain", "value"]);
            ensure_default(obj, "k", json!(1.0));
        }
        "integrator" => {
            alias_key(obj, "in", &["input", "in_sig", "sig"]);
            alias_key(obj, "out", &["output", "y"]);
            alias_key(obj, "k", &["gain", "ki"]);
            ensure_default(obj, "k", json!(1.0));
        }
        "limiter" => {
            alias_key(obj, "in", &["input", "in_sig", "sig"]);
            alias_key(obj, "out", &["output", "y"]);
            alias_key(obj, "lo", &["min", "vmin"]);
            alias_key(obj, "hi", &["max", "vmax"]);
            ensure_default(obj, "lo", json!(0.0));
            ensure_default(obj, "hi", json!(1.0));
        }
        "summer" => {
            alias_key(obj, "out", &["output", "y"]);
            alias_key(obj, "ins", &["inputs"]);
            if !obj.contains_key("weights") {
                if let Some(n) = obj.get("ins").and_then(|v| v.as_array()).map(|a| a.len()) {
                    obj.insert("weights".to_string(), Value::Array(vec![json!(1.0); n]));
                }
            }
        }
        "sawtooth" => {
            alias_key(obj, "out", &["output", "y"]);
            alias_key(obj, "freq", &["f", "fsw"]);
            ensure_default(obj, "amp", json!(1.0));
        }
        "deadtime" => {
            alias_key(obj, "in", &["input", "in_sig", "pwm"]);
            alias_key(obj, "out_hi", &["hi", "gh"]);
            alias_key(obj, "out_lo", &["lo", "gl"]);
            alias_key(obj, "t_dead", &["td", "deadtime"]);
            ensure_default(obj, "t_dead", json!(80e-9));
        }
        "compensator" => {
            alias_key(obj, "comp_type", &["compType", "topology"]);
            alias_key(obj, "out", &["output", "y"]);
            ensure_default(obj, "comp_type", json!("type3"));
            ensure_default(obj, "lo", json!(0.05));
            ensure_default(obj, "hi", json!(0.95));
        }
        "net_label" => {
            alias_key(obj, "net", &["name", "label"]);
            ensure_default(obj, "role", json!("label"));
        }
        "ac_source" => {
            alias_key(obj, "p", &["pos", "a", "n1"]);
            alias_key(obj, "n", &["neg", "b", "n2"]);
            alias_key(obj, "source_type", &["sourceType", "mode"]);
            alias_key(obj, "ac_mag", &["acMag", "mag", "amplitude"]);
            alias_key(obj, "ac_phase_deg", &["acPhaseDeg", "phase"]);
            ensure_default(obj, "source_type", json!("voltage"));
            ensure_default(obj, "ac_mag", json!(1.0));
            ensure_default(obj, "ac_phase_deg", json!(0.0));
        }
        "bode_probe" => {
            alias_key(obj, "num", &["a", "in_a", "ret", "return", "vnum", "p"]);
            alias_key(obj, "den", &["b", "in_b", "inj", "inject", "vden", "n"]);
            alias_key(obj, "source", &["ac_source", "acSource", "sourceId"]);
        }
        _ => {}
    }

    el_json
}

pub fn add_element(ir: &mut CircuitIR, el_json: Value) -> Result<String, String> {
    let normalized = normalize_element_json(el_json);
    let kind_hint = normalized
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let el: Element = serde_json::from_value(normalized).map_err(|e| {
        format!(
            "invalid element JSON: {e}. Expected example for `{kind_hint}`: {}",
            element_schema_hint(&kind_hint)
        )
    })?;
    let id = el.id().to_string();
    if ir.elements.iter().any(|e| e.id() == id) {
        return Err(format!("element '{id}' already exists; use update_element instead"));
    }
    ir.elements.push(el);
    sync_nets(ir);
    Ok(id)
}

pub fn update_element(ir: &mut CircuitIR, id: &str, patch: &Value) -> Result<String, String> {
    let idx = ir
        .elements
        .iter()
        .position(|e| e.id() == id)
        .ok_or_else(|| format!("element '{id}' not found"))?;
    let mut cur = serde_json::to_value(&ir.elements[idx]).map_err(|e| e.to_string())?;
    let Some(cur_obj) = cur.as_object_mut() else {
        return Err("element is not JSON object".into());
    };
    let Some(patch_obj) = patch.as_object() else {
        return Err("patch must be a JSON object".into());
    };
    for (k, v) in patch_obj {
        if k == "new_id" || k == "newId" {
            if let Some(nid) = v.as_str() {
                if !nid.trim().is_empty() {
                    cur_obj.insert("id".to_string(), Value::String(nid.trim().to_string()));
                }
            }
        } else if v.is_null() {
            cur_obj.remove(k);
        } else {
            cur_obj.insert(k.clone(), v.clone());
        }
    }
    let updated: Element =
        serde_json::from_value(cur).map_err(|e| format!("invalid patched element: {e}"))?;
    let new_id = updated.id().to_string();
    if new_id != id && ir.elements.iter().any(|e| e.id() == new_id) {
        return Err(format!("duplicate element id '{new_id}'"));
    }
    ir.elements[idx] = updated;
    if new_id != id {
        for member in ir.regions.iter_mut().flat_map(|r| &mut r.members) {
            if member == id {
                member.clone_from(&new_id);
            }
        }
    }
    sync_nets(ir);
    Ok(new_id)
}

pub fn remove_element(ir: &mut CircuitIR, id: &str) -> Result<(), String> {
    let before = ir.elements.len();
    ir.elements.retain(|e| e.id() != id);
    if ir.elements.len() == before {
        return Err(format!("element '{id}' not found"));
    }
    for region in &mut ir.regions {
        region.members.retain(|member| member != id);
    }
    let mut seen = BTreeSet::new();
    ir.regions.retain(|region| {
        !region.members.is_empty() && seen.insert(region.members.iter().cloned().collect::<BTreeSet<_>>())
    });
    sync_nets(ir);
    Ok(())
}

fn set_pin_on_value(obj: &mut serde_json::Map<String, Value>, pin: &str, net: &str) -> Result<(), String> {
    if pin == "control.signal" {
        let vth = obj
            .get("control")
            .and_then(|c| c.get("vth"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.5);
        obj.insert(
            "control".to_string(),
            json!({"type": "signal", "signal": net, "vth": vth}),
        );
        return Ok(());
    }
    if let Some(idx_str) = pin.strip_prefix("ins:") {
        let idx: usize = idx_str
            .parse()
            .map_err(|_| format!("invalid pin index: {pin}"))?;
        let ins = obj
            .entry("ins")
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
            .ok_or("ins is not array")?;
        if idx >= ins.len() {
            return Err(format!("pin index {idx} out of bounds"));
        }
        ins[idx] = Value::String(net.to_string());
        return Ok(());
    }
    obj.insert(pin.to_string(), Value::String(net.to_string()));
    Ok(())
}

/// Wire `(src_id, src_pin)` to `(dst_id, dst_pin)` on a shared net (or tie single pin to `net_name`).
pub fn connect_pins(
    ir: &mut CircuitIR,
    src_id: &str,
    src_pin: &str,
    dst_id: Option<&str>,
    dst_pin: Option<&str>,
    net_name: Option<&str>,
) -> Result<String, String> {
    let s_idx = ir
        .elements
        .iter()
        .position(|e| e.id() == src_id)
        .ok_or_else(|| format!("source element '{src_id}' not found"))?;

    let mut s_val = serde_json::to_value(&ir.elements[s_idx]).map_err(|e| e.to_string())?;
    let existing_src_net = s_val.get(src_pin).and_then(|v| v.as_str()).map(|s| s.to_string());

    let shared_net = if let Some(n) = net_name {
        n.trim().to_string()
    } else if let Some(existing) = existing_src_net {
        existing
    } else {
        format!("net_{}_{}", src_id.to_lowercase(), src_pin)
    };
    if shared_net.is_empty() {
        return Err("net name cannot be empty".into());
    }

    set_pin_on_value(s_val.as_object_mut().unwrap(), src_pin, &shared_net)?;
    ir.elements[s_idx] = serde_json::from_value(s_val).map_err(|e| format!("source pin error: {e}"))?;

    if let (Some(did), Some(dpin)) = (dst_id, dst_pin) {
        let d_idx = ir
            .elements
            .iter()
            .position(|e| e.id() == did)
            .ok_or_else(|| format!("target element '{did}' not found"))?;
        let mut d_val = serde_json::to_value(&ir.elements[d_idx]).map_err(|e| e.to_string())?;
        set_pin_on_value(d_val.as_object_mut().unwrap(), dpin, &shared_net)?;
        ir.elements[d_idx] =
            serde_json::from_value(d_val).map_err(|e| format!("target pin error: {e}"))?;
    }

    sync_nets(ir);
    Ok(shared_net)
}

/// Add an input port to a multi-port element (`summer`, `and`, `or`, `nand`, `nor`, `xor`)
/// or add a probe expression (`v(...)`, `i(...)`, `s(...)`) when `element_id == "probe"`.
pub fn add_port(
    ir: &mut CircuitIR,
    element_id: &str,
    net: &str,
    weight: Option<f64>,
) -> Result<String, String> {
    let target_net = net.trim();
    if target_net.is_empty() {
        return Err("port net/expression cannot be empty".into());
    }
    if element_id.eq_ignore_ascii_case("probe") || element_id.eq_ignore_ascii_case("probes") {
        let mut found = false;
        for a in &mut ir.analyses {
            if let Analysis::Transient(ta) = a {
                if !ta.probes.iter().any(|p| p == target_net) {
                    ta.probes.push(target_net.to_string());
                }
                found = true;
            }
        }
        if !found {
            ir.analyses.push(Analysis::Transient(TransientAnalysis {
                id: "tran".into(),
                t_end: 0.015,
                t_start: 0.0,
                h_init: 1e-9,
                h_min: 1e-12,
                h_max: 1e-7,
                metrics_window_cycles: 4,
                probes: vec![target_net.to_string()],
            }));
        }
        return Ok(format!("added probe {target_net}"));
    }

    let idx = ir
        .elements
        .iter()
        .position(|e| e.id() == element_id)
        .ok_or_else(|| format!("element '{element_id}' not found"))?;
    match &mut ir.elements[idx] {
        Element::Summer { ins, weights, .. } => {
            ins.push(target_net.to_string());
            weights.push(weight.unwrap_or(1.0));
            let port_idx = ins.len() - 1;
            sync_nets(ir);
            Ok(format!("{element_id}.ins:{port_idx} -> {target_net} (w={})", weight.unwrap_or(1.0)))
        }
        Element::And { ins, .. }
        | Element::Or { ins, .. }
        | Element::Nand { ins, .. }
        | Element::Nor { ins, .. }
        | Element::Xor { ins, .. } => {
            ins.push(target_net.to_string());
            let port_idx = ins.len() - 1;
            sync_nets(ir);
            Ok(format!("{element_id}.ins:{port_idx} -> {target_net}"))
        }
        _ => Err(format!(
            "element '{element_id}' does not support dynamic multi-port addition (supported: summer, and, or, nand, nor, xor, or element_id='probe')"
        )),
    }
}

pub fn set_parameter(ir: &mut CircuitIR, name: &str, value: f64) -> Result<(), String> {
    if name.trim().is_empty() || !value.is_finite() {
        return Err("invalid parameter name or non-finite value".into());
    }
    ir.parameters.insert(name.trim().to_string(), value);
    Ok(())
}

/// Update CAD layout transform (position x/y, rotation 0/90/180/270, flip_x/flip_y) for an element or group.
pub fn transform_element(
    ir: &mut CircuitIR,
    id: &str,
    x: Option<f64>,
    y: Option<f64>,
    rot: Option<i32>,
    flip_x: Option<bool>,
    flip_y: Option<bool>,
) -> Result<ElementLayout, String> {
    let exists = ir.elements.iter().any(|e| e.id() == id) || ir.groups.iter().any(|g| g.id == id);
    if !exists {
        return Err(format!("element or group '{id}' not found"));
    }
    let entry = ir.layout.entry(id.to_string()).or_default();
    if let Some(vx) = x.filter(|v| v.is_finite()) {
        entry.x = Some(vx);
    }
    if let Some(vy) = y.filter(|v| v.is_finite()) {
        entry.y = Some(vy);
    }
    if let Some(r) = rot {
        entry.rot = ((r % 360) + 360) % 360;
        // Snap to 90-degree increments
        entry.rot = ((entry.rot + 45) / 90 * 90) % 360;
    }
    if let Some(fx) = flip_x {
        entry.flip_x = fx;
    }
    if let Some(fy) = flip_y {
        entry.flip_y = fy;
    }
    Ok(entry.clone())
}

/// Create, collapse/expand, or ungroup a reusable SubcircuitGroup macro on the schematic.
pub fn manage_subcircuit(
    ir: &mut CircuitIR,
    action: &str,
    group_id: Option<&str>,
    name: Option<&str>,
    members: Option<&[String]>,
    collapsed: Option<bool>,
) -> Result<String, String> {
    match action.trim().to_ascii_lowercase().as_str() {
        "group" | "create" => {
            let mems = members.ok_or("missing members list for group")?;
            if mems.len() < 2 {
                return Err("a subcircuit group needs at least 2 member element IDs".into());
            }
            for m in mems {
                if !ir.elements.iter().any(|e| e.id() == m) {
                    return Err(format!("member element '{m}' not found"));
                }
            }
            let gid = group_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    let mut idx = 1usize;
                    while ir.groups.iter().any(|g| g.id == format!("SUB{idx}")) {
                        idx += 1;
                    }
                    format!("SUB{idx}")
                });
            let gname = name
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| gid.clone());
            // Remove members from any prior group so groups stay disjoint
            for g in &mut ir.groups {
                g.members.retain(|m| !mems.contains(m));
            }
            ir.groups.retain(|g| g.id != gid && g.members.len() >= 2);
            ir.groups.push(SubcircuitGroup {
                id: gid.clone(),
                name: gname.clone(),
                members: mems.to_vec(),
                collapsed: collapsed.unwrap_or(true),
            });
            Ok(format!("grouped {} elements into subcircuit '{}' ({})", mems.len(), gname, gid))
        }
        "toggle" | "collapse" | "expand" => {
            let gid = group_id.ok_or("missing group_id")?;
            let g = ir
                .groups
                .iter_mut()
                .find(|g| g.id == gid)
                .ok_or_else(|| format!("subcircuit group '{gid}' not found"))?;
            g.collapsed = match action.trim().to_ascii_lowercase().as_str() {
                "collapse" => true,
                "expand" => false,
                _ => collapsed.unwrap_or(!g.collapsed),
            };
            Ok(format!("subcircuit '{}' collapsed={}", g.id, g.collapsed))
        }
        "ungroup" | "delete" | "remove" => {
            let gid = group_id.ok_or("missing group_id")?;
            let before = ir.groups.len();
            ir.groups.retain(|g| g.id != gid);
            ir.layout.remove(gid);
            if ir.groups.len() == before {
                return Err(format!("subcircuit group '{gid}' not found"));
            }
            Ok(format!("ungrouped subcircuit '{gid}'"))
        }
        _ => Err(format!("unknown subcircuit action: {action} (expected group|collapse|expand|toggle|ungroup)")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_element_normalizes_forgiving_llm_cot_aliases_and_defaults() {
        let mut ir = new_schematic("blank", "cot-test");
        // Comparator using `pos`/`neg` and omitting `voh`/`vol`/`hyst`
        add_element(
            &mut ir,
            json!({ "kind": "comparator", "id": "CMP_COT", "pos": "cot_vref", "neg": "cot_fb", "output": "cot_trig" }),
        )
        .expect("comparator alias normalization");
        // SR latch using `s`/`r`/`q`/`qb`
        add_element(
            &mut ir,
            json!({ "kind": "sr_latch", "id": "SR_COT", "s": "cot_trig", "r": "cot_timeout", "q": "cot_gate", "qb": "cot_gate_n" }),
        )
        .expect("sr_latch alias normalization");
        // AND gate using `in1`/`in2` instead of `ins`
        add_element(
            &mut ir,
            json!({ "kind": "and", "id": "AND_COT", "in1": "cot_gate", "in2": "en", "y": "drv" }),
        )
        .expect("and alias normalization");
        // NOT gate using `input` instead of `in`
        add_element(
            &mut ir,
            json!({ "kind": "not", "id": "INV_COT", "input": "cot_gate", "output": "inv_out" }),
        )
        .expect("not alias normalization");
        assert!(ir.elements.len() >= 4);
    }
}

pub const REGIONS_HELP: &str = "Replace all translucent schematic frames using nearby element IDs, without changing wiring. Read get_schematic first. Use unique ids, short names and non-empty members. Regions must be disjoint or strict subsets. The editor fits frames and hides spatial conflicts. Use [] to clear.";

pub fn regions_schema() -> Value {
    json!({
        "type":"object","required":["regions"],
        "properties":{"regions":{"type":"array","maxItems":64,"items":{
            "type":"object","required":["id","name","members"],
            "properties":{
                "id":{"type":"string"},"name":{"type":"string","maxLength":32},
                "members":{"type":"array","minItems":1,"items":{"type":"string"}}
            }
        }}}
    })
}

pub fn set_regions(ir: &mut CircuitIR, args: &Value) -> Result<(), String> {
    let regions: Vec<crate::SchematicRegion> =
        serde_json::from_value(args.get("regions").ok_or("missing regions")?.clone())
            .map_err(|e| e.to_string())?;
    if regions.len() > 64 {
        return Err("at most 64 regions".into());
    }
    let elements: BTreeSet<_> = ir.elements.iter().map(|e| e.id()).collect();
    let mut ids = BTreeSet::new();
    let mut sets: Vec<BTreeSet<&str>> = Vec::new();
    for r in &regions {
        if r.id.trim().is_empty() || !ids.insert(&r.id) || r.name.trim().is_empty()
            || r.name.chars().count() > 32
        {
            return Err(format!("invalid region name or duplicate id: {}", r.id));
        }
        let members: BTreeSet<_> = r.members.iter().map(String::as_str).collect();
        if members.is_empty() || members.len() != r.members.len() || !members.is_subset(&elements) {
            return Err(format!("region {} needs distinct existing element IDs", r.id));
        }
        for other in &sets {
            if members == *other || !(members.is_disjoint(other)
                || members.is_subset(other) || other.is_subset(&members))
            {
                return Err(format!("region {} must nest or be disjoint", r.id));
            }
        }
        sets.push(members);
    }
    ir.regions = regions;
    Ok(())
}

#[test]
fn regions_are_atomic_and_nested() {
    let mut ir = new_schematic("buck_ol", "test");
    let ids: Vec<_> = ir.elements.iter().map(|e| e.id().to_string()).collect();
    let parent = json!({"id":"p","name":"Power","members":ids[..2]});
    let child = json!({"id":"c","name":"Input","members":[ids[0]]});
    set_regions(&mut ir, &json!({"regions":[parent, child]})).unwrap();
    for bad in [json!([ids[1],ids[2]]), json!(["unknown"]), json!([]), json!(ids[..2])] {
        assert!(set_regions(&mut ir, &json!({"regions":[parent,{"id":"x","name":"X","members":bad}]})).is_err());
        assert_eq!(ir.regions.len(), 2);
    }
    update_element(&mut ir, &ids[0], &json!({"new_id":"RENAMED"})).unwrap();
    assert_eq!(ir.regions[1].members, ["RENAMED"]);
    remove_element(&mut ir, &ids[1]).unwrap();
    assert_eq!(ir.regions.len(), 1);
    set_regions(&mut ir, &json!({"regions":[]})).unwrap();
    assert!(ir.regions.is_empty());
}
