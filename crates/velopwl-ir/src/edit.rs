//! Pure live schematic editing primitives shared by velopwl-server (Web Agent) and velopwl-mcp.

use crate::model::{
    Analysis, CircuitIR, Element, ElementLayout, SubcircuitGroup, SwitchControl, TransientAnalysis,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Create a starter schematic (`blank`, `buck_ol`, `boost_ol`).
pub fn new_schematic(template: &str, name: &str) -> CircuitIR {
    let title = if name.trim().is_empty() {
        "new-schematic"
    } else {
        name.trim()
    };
    let val = match template {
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
            | Element::Isource { p, n, .. } => {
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

pub fn add_element(ir: &mut CircuitIR, el_json: Value) -> Result<String, String> {
    let el: Element =
        serde_json::from_value(el_json).map_err(|e| format!("invalid element JSON: {e}"))?;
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
    sync_nets(ir);
    Ok(new_id)
}

pub fn remove_element(ir: &mut CircuitIR, id: &str) -> Result<(), String> {
    let before = ir.elements.len();
    ir.elements.retain(|e| e.id() != id);
    if ir.elements.len() == before {
        return Err(format!("element '{id}' not found"));
    }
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
