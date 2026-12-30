//! Unencrypted plain-text SPICE / SIMPLIS subset importer (M3-b).

use crate::si::parse_spice_number;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use velopwl_ir::{
    Analysis, CircuitIR, Diagnostic, Element, Meta, NumExpr, OnOff, Severity, SwitchControl,
    TransientAnalysis, Waveform,
};

const MAX_SUBCKT_DEPTH: usize = 16;

#[derive(Debug, Clone)]
pub struct SpiceImportResult {
    pub ok: bool,
    pub elements: Vec<Element>,
    pub circuit: Option<CircuitIR>,
    pub metadata: Value,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone)]
struct SubcktDef {
    pins: Vec<String>,
    body: Vec<String>,
}

fn parse_si(tok: &str) -> Option<f64> {
    parse_spice_number(tok)
}

fn pval(tok: &str, params: &BTreeMap<String, f64>) -> Option<f64> {
    let t = tok.trim();
    if let Some(rest) = t.strip_prefix('$') {
        return params.get(rest).copied().or_else(|| {
            params
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(rest))
                .map(|(_, v)| *v)
        });
    }
    parse_si(t)
}

fn strip_comment(line: &str) -> &str {
    if let Some(i) = line.find(';') {
        &line[..i]
    } else {
        line
    }
}

fn logical_lines(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in text.lines() {
        let l = raw.trim();
        if l.is_empty() {
            continue;
        }
        if l.starts_with('*') {
            continue;
        }
        let c = strip_comment(l).trim();
        if c.is_empty() {
            continue;
        }
        if c.starts_with('+') {
            if let Some(last) = out.last_mut() {
                last.push(' ');
                last.push_str(c[1..].trim());
            }
        } else {
            out.push(c.to_string());
        }
    }
    out
}

fn parse_model_params(rest: &str) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for tok in rest.replace('(', " ").replace(')', " ").split_whitespace() {
        if let Some(eq) = tok.find('=') {
            m.insert(tok[..eq].to_ascii_lowercase(), tok[eq + 1..].to_string());
        }
    }
    m
}

fn split_head(line: &str) -> (&str, &str) {
    match line.find(char::is_whitespace) {
        Some(i) => (&line[..i], line[i..].trim()),
        None => (line, ""),
    }
}

fn is_ground(node: &str) -> bool {
    node == "0" || node.eq_ignore_ascii_case("gnd")
}

fn push_error(diagnostics: &mut Vec<Diagnostic>, message: impl Into<String>) {
    diagnostics.push(Diagnostic::error("IMP-E002", message));
}

fn push_warning(diagnostics: &mut Vec<Diagnostic>, message: impl Into<String>) {
    diagnostics.push(Diagnostic::warning("IMP-W001", message));
}

fn require_value(
    tok: &str,
    params: &BTreeMap<String, f64>,
    diagnostics: &mut Vec<Diagnostic>,
    what: &str,
) -> Option<f64> {
    match pval(tok, params) {
        Some(v) if v.is_finite() => Some(v),
        Some(_) => {
            push_error(diagnostics, format!("non-finite value for {what}: '{tok}'"));
            None
        }
        None => {
            push_error(diagnostics, format!("failed to parse {what} value '{tok}'"));
            None
        }
    }
}

fn remap_node(node: &str, rename: &BTreeMap<String, String>, prefix: &str) -> String {
    if is_ground(node) {
        return "0".into();
    }
    if let Some(mapped) = rename.get(node).or_else(|| {
        rename
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(node))
            .map(|(_, v)| v)
    }) {
        return mapped.clone();
    }
    if prefix.is_empty() {
        node.to_string()
    } else {
        format!("{prefix}.{node}")
    }
}

fn remap_id(id: &str, prefix: &str) -> String {
    if prefix.is_empty() {
        id.to_string()
    } else {
        format!("{prefix}.{id}")
    }
}

fn parse_element_line(
    line: &str,
    params: &BTreeMap<String, f64>,
    models: &BTreeMap<String, BTreeMap<String, String>>,
    diagnostics: &mut Vec<Diagnostic>,
    rename: &BTreeMap<String, String>,
    prefix: &str,
) -> Option<Element> {
    let (head, rest) = split_head(line);
    let first = head.chars().next().unwrap_or(' ').to_ascii_uppercase();
    let tk: Vec<&str> = rest.split_whitespace().collect();
    let id = remap_id(head, prefix);
    let node = |tok: &str| remap_node(tok, rename, prefix);

    match first {
        'R' if tk.len() >= 3 => {
            let r = require_value(tk[2], params, diagnostics, &format!("{id} resistance"))?;
            Some(Element::Resistor {
                id,
                p: node(tk[0]),
                n: node(tk[1]),
                r: NumExpr::Number(r),
            })
        }
        'C' if tk.len() >= 3 => {
            let c = require_value(tk[2], params, diagnostics, &format!("{id} capacitance"))?;
            let mut ic = 0.0;
            let mut esr: Option<NumExpr> = None;
            let mut esl: Option<NumExpr> = None;
            for t in &tk[3..] {
                let tl = t.to_ascii_lowercase();
                if tl.starts_with("ic=") {
                    if let Some(v) = parse_si(&t[3..]) {
                        ic = v;
                    } else {
                        push_error(diagnostics, format!("failed to parse {id} IC '{}'", &t[3..]));
                    }
                } else if tl.starts_with("esr=") || tl.starts_with("rser=") {
                    let rhs = t.split_once('=').map(|x| x.1).unwrap_or("");
                    if let Some(v) = pval(rhs, params) {
                        esr = Some(NumExpr::Number(v));
                    } else {
                        push_error(diagnostics, format!("failed to parse {id} ESR '{rhs}'"));
                    }
                } else if tl.starts_with("esl=") || tl.starts_with("lser=") {
                    let rhs = t.split_once('=').map(|x| x.1).unwrap_or("");
                    if let Some(v) = pval(rhs, params) {
                        esl = Some(NumExpr::Number(v));
                    } else {
                        push_error(diagnostics, format!("failed to parse {id} ESL '{rhs}'"));
                    }
                }
            }
            Some(Element::Capacitor {
                id,
                p: node(tk[0]),
                n: node(tk[1]),
                c: NumExpr::Number(c),
                ic,
                esr,
                esl,
            })
        }
        'L' if tk.len() >= 3 => {
            let l = require_value(tk[2], params, diagnostics, &format!("{id} inductance"))?;
            let mut ic = 0.0;
            let mut dcr: Option<NumExpr> = None;
            for t in &tk[3..] {
                let tl = t.to_ascii_lowercase();
                if tl.starts_with("ic=") {
                    if let Some(v) = parse_si(&t[3..]) {
                        ic = v;
                    } else {
                        push_error(diagnostics, format!("failed to parse {id} IC '{}'", &t[3..]));
                    }
                } else if tl.starts_with("dcr=") || tl.starts_with("rser=") {
                    let rhs = t.split_once('=').map(|x| x.1).unwrap_or("");
                    if let Some(v) = pval(rhs, params) {
                        dcr = Some(NumExpr::Number(v));
                    } else {
                        push_error(diagnostics, format!("failed to parse {id} DCR '{rhs}'"));
                    }
                }
            }
            Some(Element::Inductor {
                id,
                p: node(tk[0]),
                n: node(tk[1]),
                l: NumExpr::Number(l),
                ic,
                dcr,
                i_sat: None,
                l_sat: None,
            })
        }
        'V' | 'I' if tk.len() >= 3 => {
            let ti = if tk[2].eq_ignore_ascii_case("dc") { 3 } else { 2 };
            let val = tk.get(ti).copied().unwrap_or("0");
            let kind = val
                .split(|c| c == '(' || c == ' ')
                .next()
                .unwrap_or(val)
                .to_ascii_uppercase();
            if matches!(kind.as_str(), "PULSE" | "SIN" | "SINE" | "PWL" | "EXP" | "SFFM") {
                push_error(diagnostics, format!("{id} uses unsupported waveform '{val}'"));
                return None;
            }
            let v = require_value(val, params, diagnostics, &format!("{id} source"))?;
            let wf = Waveform::Dc {
                value: NumExpr::Number(v),
            };
            if first == 'V' {
                Some(Element::Vsource {
                    id,
                    p: node(tk[0]),
                    n: node(tk[1]),
                    waveform: wf,
                })
            } else {
                Some(Element::Isource {
                    id,
                    p: node(tk[0]),
                    n: node(tk[1]),
                    waveform: wf,
                })
            }
        }
        'D' if tk.len() >= 3 => {
            let mn = tk[2].to_string();
            let md = models
                .get(&mn)
                .or_else(|| {
                    models
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(&mn))
                        .map(|(_, v)| v)
                })
                .cloned()
                .unwrap_or_default();
            let vf = md
                .get("vfwd")
                .or(md.get("vf"))
                .and_then(|s| parse_si(s))
                .unwrap_or(0.3);
            let ron = md.get("ron").and_then(|s| parse_si(s)).unwrap_or(0.02);
            let roff = md.get("roff").and_then(|s| parse_si(s)).unwrap_or(1e8);
            Some(Element::Diode {
                id,
                anode: node(tk[0]),
                cathode: node(tk[1]),
                vf: NumExpr::Number(vf),
                ron: NumExpr::Number(ron),
                roff: NumExpr::Number(roff),
            })
        }
        'S' if tk.len() >= 5 => {
            let mut freq = None;
            let mut duty = None;
            let mut phase = 0.0;
            for t in &tk[5..] {
                if let Some(eq) = t.find('=') {
                    let key = t[..eq].to_ascii_lowercase();
                    let val = &t[eq + 1..];
                    match key.as_str() {
                        "freq" => freq = pval(val, params),
                        "duty" => duty = pval(val, params),
                        "phase" => phase = pval(val, params).unwrap_or(0.0),
                        _ => {}
                    }
                }
            }
            if let (Some(f), Some(d)) = (freq, duty) {
                Some(Element::PwlSwitch {
                    id,
                    p: node(tk[0]),
                    n: node(tk[1]),
                    on: OnOff {
                        r: NumExpr::Number(0.05),
                    },
                    off: OnOff {
                        r: NumExpr::Number(1e7),
                    },
                    control: SwitchControl::Clock {
                        freq: NumExpr::Number(f),
                        duty: NumExpr::Number(d),
                        phase_deg: phase,
                    },
                    t_rise: None,
                    t_fall: None,
                    c_oss: None,
                })
            } else {
                push_error(
                    diagnostics,
                    format!("S element needs FREQ= and DUTY= to map to clock PwlSwitch: {line}"),
                );
                None
            }
        }
        _ => None,
    }
}

fn lookup_subckt<'a>(subckts: &'a BTreeMap<String, SubcktDef>, name: &str) -> Option<&'a SubcktDef> {
    subckts.get(name).or_else(|| {
        subckts
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    })
}

fn expand_instance(
    line: &str,
    params: &BTreeMap<String, f64>,
    models: &BTreeMap<String, BTreeMap<String, String>>,
    subckts: &BTreeMap<String, SubcktDef>,
    diagnostics: &mut Vec<Diagnostic>,
    parent_rename: &BTreeMap<String, String>,
    parent_prefix: &str,
    stack: &mut Vec<String>,
    elements: &mut Vec<Element>,
) {
    let tk: Vec<&str> = line.split_whitespace().collect();
    if tk.len() < 3 {
        push_error(
            diagnostics,
            format!("malformed subcircuit instance (need name, nodes, subckt): {line}"),
        );
        return;
    }
    let inst_id = remap_id(tk[0], parent_prefix);
    let mut name_idx = None;
    for (i, tok) in tk.iter().enumerate().skip(1) {
        if tok.contains('=') {
            break;
        }
        if lookup_subckt(subckts, tok).is_some() {
            name_idx = Some(i);
        }
    }
    let Some(name_idx) = name_idx else {
        let guess = tk.iter().rev().find(|t| !t.contains('=')).copied().unwrap_or("?");
        push_error(
            diagnostics,
            format!("unresolved subcircuit instance {inst_id}: subckt '{guess}' is not defined"),
        );
        return;
    };
    let subname = tk[name_idx];
    let def = lookup_subckt(subckts, subname).expect("subckt lookup");
    let inst_nodes = &tk[1..name_idx];
    if inst_nodes.len() != def.pins.len() {
        push_error(
            diagnostics,
            format!(
                "subcircuit instance {inst_id} of '{subname}' has {} nodes but definition has {} pins",
                inst_nodes.len(),
                def.pins.len()
            ),
        );
        return;
    }
    if stack.iter().any(|s| s.eq_ignore_ascii_case(subname)) {
        push_error(
            diagnostics,
            format!("recursive subcircuit expansion refused for {inst_id} -> {subname}"),
        );
        return;
    }
    if stack.len() >= MAX_SUBCKT_DEPTH {
        push_error(
            diagnostics,
            format!("subcircuit expansion exceeded depth limit at {inst_id}"),
        );
        return;
    }

    let mut local_params = params.clone();
    for tok in &tk[name_idx + 1..] {
        if let Some((k, v)) = tok.split_once('=') {
            if let Some(val) = pval(v, params) {
                local_params.insert(k.to_string(), val);
            } else {
                push_error(
                    diagnostics,
                    format!("failed to parse subcircuit parameter {k}='{v}' on {inst_id}"),
                );
            }
        }
    }

    let mut rename = BTreeMap::new();
    for (pin, actual) in def.pins.iter().zip(inst_nodes.iter()) {
        rename.insert(pin.clone(), remap_node(actual, parent_rename, parent_prefix));
    }

    stack.push(subname.to_string());
    for body_line in &def.body {
        parse_body_line(
            body_line,
            &local_params,
            models,
            subckts,
            diagnostics,
            &rename,
            &inst_id,
            stack,
            elements,
        );
    }
    stack.pop();
}

fn parse_body_line(
    line: &str,
    params: &BTreeMap<String, f64>,
    models: &BTreeMap<String, BTreeMap<String, String>>,
    subckts: &BTreeMap<String, SubcktDef>,
    diagnostics: &mut Vec<Diagnostic>,
    rename: &BTreeMap<String, String>,
    prefix: &str,
    stack: &mut Vec<String>,
    elements: &mut Vec<Element>,
) {
    let (head, rest) = split_head(line);
    let hl = head.to_ascii_lowercase();
    if hl == ".param" {
        return;
    }
    if hl.starts_with('.') {
        push_warning(
            diagnostics,
            format!("unsupported statement ignored inside subcircuit: {line}"),
        );
        return;
    }
    let first = head.chars().next().unwrap_or(' ').to_ascii_uppercase();
    if first == 'X' {
        expand_instance(
            line,
            params,
            models,
            subckts,
            diagnostics,
            rename,
            prefix,
            stack,
            elements,
        );
        return;
    }
    if let Some(el) = parse_element_line(line, params, models, diagnostics, rename, prefix) {
        elements.push(el);
    } else if !matches!(first, 'R' | 'C' | 'L' | 'V' | 'I' | 'D' | 'S') {
        push_error(
            diagnostics,
            format!("dropped unsupported element in subcircuit: {line}"),
        );
    } else if rest.is_empty() {
        push_error(diagnostics, format!("malformed element in subcircuit: {line}"));
    }
}

fn element_has_nan(el: &Element) -> bool {
    let bad = |e: &NumExpr| matches!(e, NumExpr::Number(v) if !v.is_finite());
    match el {
        Element::Resistor { r, .. } => bad(r),
        Element::Capacitor { c, esr, esl, .. } => {
            bad(c) || esr.as_ref().is_some_and(bad) || esl.as_ref().is_some_and(bad)
        }
        Element::Inductor { l, dcr, .. } => bad(l) || dcr.as_ref().is_some_and(bad),
        Element::Vsource { waveform, .. } | Element::Isource { waveform, .. } => match waveform {
            Waveform::Dc { value } => bad(value),
            _ => false,
        },
        Element::Diode { vf, ron, roff, .. } => bad(vf) || bad(ron) || bad(roff),
        Element::PwlSwitch { control, on, off, .. } => {
            bad(&on.r)
                || bad(&off.r)
                || match control {
                    SwitchControl::Clock { freq, duty, .. } => bad(freq) || bad(duty),
                    SwitchControl::Signal { .. } => false,
                }
        }
        _ => false,
    }
}

pub fn import_spice(text: &str) -> SpiceImportResult {
    let up = text.to_ascii_uppercase();
    if up.contains(".PROT") || up.contains("*ENCRYPT") || up.contains("ENCRYPTED") {
        return SpiceImportResult {
            ok: false,
            elements: vec![],
            circuit: None,
            metadata: json!({"blocked":"encrypted-protected model"}),
            diagnostics: vec![Diagnostic::error(
                "IMP-E001",
                "encrypted/protected model is not accepted; only unencrypted plain-text SPICE/SIMPLIS is allowed",
            )],
        };
    }
    let lines = logical_lines(text);
    let mut params: BTreeMap<String, f64> = BTreeMap::new();
    let mut models: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut t_end = 15e-3_f64;
    let h_max = 1e-7_f64;
    let mut subckts: BTreeMap<String, SubcktDef> = BTreeMap::new();
    let mut cur_sub: Option<(String, Vec<String>, Vec<String>)> = None;
    let mut top_lines: Vec<String> = Vec::new();

    for raw in &lines {
        let line = raw.trim();
        if line.starts_with('*') {
            continue;
        }
        let (head, rest) = split_head(line);
        let hl = head.to_ascii_lowercase();
        if hl == ".param" {
            for tok in rest.split_whitespace() {
                if let Some(eq) = tok.find('=') {
                    let n = tok[..eq].to_string();
                    let raw_v = tok[eq + 1..].trim_matches('{').trim_matches('}');
                    if let Some(v) = parse_si(raw_v) {
                        params.insert(n, v);
                    } else {
                        push_error(&mut diagnostics, format!("failed to parse .param {n}='{raw_v}'"));
                    }
                }
            }
            continue;
        }
        if hl == ".model" {
            let mut it = rest.splitn(2, char::is_whitespace);
            let name = it.next().unwrap_or("").to_string();
            let def = it.next().unwrap_or("");
            models.insert(name, parse_model_params(def));
            continue;
        }
        if hl == ".subckt" {
            if cur_sub.is_some() {
                push_error(
                    &mut diagnostics,
                    format!("nested .subckt without .ends is not supported: {line}"),
                );
            }
            let mut toks = rest.split_whitespace();
            let name = toks.next().unwrap_or("").to_string();
            let mut pins = Vec::new();
            for tok in toks {
                if tok.eq_ignore_ascii_case("params:") || tok.contains('=') {
                    break;
                }
                pins.push(tok.to_string());
            }
            if name.is_empty() {
                push_error(&mut diagnostics, "empty .subckt name");
            }
            cur_sub = Some((name, pins, Vec::new()));
            continue;
        }
        if hl == ".ends" {
            if let Some((name, pins, body)) = cur_sub.take() {
                subckts.insert(name, SubcktDef { pins, body });
            } else {
                push_warning(&mut diagnostics, ".ends without matching .subckt");
            }
            continue;
        }
        if let Some((_, _, body)) = cur_sub.as_mut() {
            if hl == ".param" {
                continue;
            }
            body.push(line.to_string());
            continue;
        }
        if hl == ".tran" {
            let nums: Vec<&str> = rest.split_whitespace().collect();
            if nums.len() >= 2 {
                match (parse_si(nums[0]), parse_si(nums[1])) {
                    (Some(_a), Some(b)) if b.is_finite() => t_end = b,
                    _ => push_error(
                        &mut diagnostics,
                        format!("failed to parse .tran arguments: {rest}"),
                    ),
                }
            }
            continue;
        }
        if hl == ".end" || hl == ".op" || hl == ".options" {
            continue;
        }
        if hl.starts_with('.') {
            push_warning(
                &mut diagnostics,
                format!("unsupported statement ignored: {}", line),
            );
            continue;
        }
        top_lines.push(line.to_string());
    }
    if let Some((name, _, _)) = cur_sub.take() {
        push_error(&mut diagnostics, format!(".subckt {name} is missing .ends"));
    }

    let mut elements: Vec<Element> = Vec::new();
    let empty_rename = BTreeMap::new();
    let mut stack = Vec::new();
    for line in &top_lines {
        let (head, rest) = split_head(line);
        let first = head.chars().next().unwrap_or(' ').to_ascii_uppercase();
        if first == 'X' {
            expand_instance(
                line,
                &params,
                &models,
                &subckts,
                &mut diagnostics,
                &empty_rename,
                "",
                &mut stack,
                &mut elements,
            );
            continue;
        }
        if let Some(el) = parse_element_line(line, &params, &models, &mut diagnostics, &empty_rename, "") {
            elements.push(el);
        } else if matches!(first, 'R' | 'C' | 'L' | 'V' | 'I' | 'D' | 'S') {
            if rest.split_whitespace().count()
                < match first {
                    'S' => 5,
                    _ => 3,
                }
            {
                push_error(&mut diagnostics, format!("malformed element statement: {line}"));
            }
        } else {
            push_error(&mut diagnostics, format!("dropped unsupported element: {line}"));
        }
    }

    if elements.iter().any(element_has_nan) {
        push_error(
            &mut diagnostics,
            "imported circuit contains NaN or non-finite element values",
        );
    }
    if elements.is_empty() {
        push_error(
            &mut diagnostics,
            "no circuit elements were imported from the SPICE netlist",
        );
    }

    let mut nodes: Vec<String> = Vec::new();
    for e in &elements {
        let mut add = |s: &str| {
            if !nodes.iter().any(|x| x == s) {
                nodes.push(s.to_string());
            }
        };
        match e {
            Element::Resistor { p, n, .. }
            | Element::Capacitor { p, n, .. }
            | Element::Inductor { p, n, .. }
            | Element::Vsource { p, n, .. }
            | Element::Isource { p, n, .. }
            | Element::PwlSwitch { p, n, .. } => {
                add(p);
                add(n);
            }
            Element::Diode { anode, cathode, .. } => {
                add(anode);
                add(cathode);
            }
            _ => {}
        }
    }
    if !nodes.iter().any(|x| x == "0") {
        nodes.push("0".into());
    }
    let ground = "0".to_string();
    let circuit = CircuitIR {
        schema_version: "0.1.0".into(),
        meta: Meta {
            name: "spice-import".into(),
            description: String::new(),
            tags: vec!["spice".into()],
        },
        parameters: params.clone(),
        nodes,
        ground,
        signals: vec![],
        elements: elements.clone(),
        analyses: vec![Analysis::Transient(TransientAnalysis {
            id: "tran".into(),
            t_end,
            t_start: 0.0,
            h_init: 1e-9,
            h_min: 1e-12,
            h_max,
            metrics_window_cycles: 4,
            probes: vec!["v(vout)".into()],
        })],
        layout: Default::default(),
        wire_offsets: Default::default(),
        groups: vec![],
    };
    let ne = elements.len();
    let nwarn = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .count();
    let nerr = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    let ok = nerr == 0;
    SpiceImportResult {
        ok,
        elements,
        circuit: Some(circuit),
        metadata: json!({"elements": ne, "warnings": nwarn, "errors": nerr, "params": params.len()}),
        diagnostics,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use velopwl_ir::Element;

    fn resistor_r(el: &Element) -> f64 {
        match el {
            Element::Resistor {
                r: NumExpr::Number(v),
                ..
            } => *v,
            other => panic!("expected resistor, got {other:?}"),
        }
    }

    fn capacitor_c(el: &Element) -> f64 {
        match el {
            Element::Capacitor {
                c: NumExpr::Number(v),
                ..
            } => *v,
            other => panic!("expected capacitor, got {other:?}"),
        }
    }

    fn inductor_l(el: &Element) -> f64 {
        match el {
            Element::Inductor {
                l: NumExpr::Number(v),
                ..
            } => *v,
            other => panic!("expected inductor, got {other:?}"),
        }
    }

    #[test]
    fn parses_scientific_notation_and_unit_suffixes() {
        let txt = "\
R1 in out 10kohm
C1 out 0 100uF
L1 in out 47uH
R2 out 0 47e-6
V1 in 0 DC 1.5e+3
C2 out 0 2.2nF
.end
";
        let r = import_spice(txt);
        assert!(r.ok, "expected ok import, diagnostics={:?}", r.diagnostics);
        assert_eq!(r.elements.len(), 6);
        assert!((resistor_r(&r.elements[0]) - 10_000.0).abs() < 1e-9);
        assert!((capacitor_c(&r.elements[1]) - 100e-6).abs() < 1e-18);
        assert!((inductor_l(&r.elements[2]) - 47e-6).abs() < 1e-18);
        assert!((resistor_r(&r.elements[3]) - 47e-6).abs() < 1e-18);
        match &r.elements[4] {
            Element::Vsource {
                waveform: Waveform::Dc {
                    value: NumExpr::Number(v),
                },
                ..
            } => assert!((*v - 1500.0).abs() < 1e-12),
            other => panic!("expected vsource, got {other:?}"),
        }
        assert!((capacitor_c(&r.elements[5]) - 2.2e-9).abs() < 1e-18);
        for el in &r.elements {
            assert!(!element_has_nan(el), "NaN leaked into {el:?}");
        }
    }

    #[test]
    fn parse_failure_sets_ok_false_and_does_not_write_nan() {
        let r = import_spice("R1 a 0 not_a_number\n.end\n");
        assert!(!r.ok);
        assert!(r.elements.is_empty());
        assert!(r
            .diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error && d.message.contains("not_a_number")));
    }

    #[test]
    fn empty_and_garbage_input_are_not_ok() {
        let empty = import_spice("");
        assert!(!empty.ok);
        let garbage = import_spice("this is not a netlist\n???\n");
        assert!(!garbage.ok);
    }

    #[test]
    fn dropped_unsupported_devices_are_not_ok() {
        let r = import_spice("R1 a 0 1k\nQ1 c b e NPN\n.end\n");
        assert!(!r.ok);
        assert_eq!(r.elements.len(), 1);
        assert!(r
            .diagnostics
            .iter()
            .any(|d| d.message.contains("dropped unsupported element")));
    }

    #[test]
    fn expands_subcircuit_instances() {
        let txt = "\
.subckt DIV in out
R1 in mid 1k
R2 mid out 1k
.ends DIV
V1 vin 0 DC 10
X1 vin vout DIV
Rload vout 0 1k
.end
";
        let r = import_spice(txt);
        assert!(r.ok, "subckt expansion failed: {:?}", r.diagnostics);
        let ids: BTreeSet<_> = r
            .elements
            .iter()
            .map(|e| match e {
                Element::Resistor { id, .. }
                | Element::Capacitor { id, .. }
                | Element::Inductor { id, .. }
                | Element::Vsource { id, .. } => id.clone(),
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        assert!(ids.contains("X1.R1"), "expanded ids={ids:?}");
        assert!(ids.contains("X1.R2"), "expanded ids={ids:?}");
        let r1 = r
            .elements
            .iter()
            .find(|e| matches!(e, Element::Resistor { id, .. } if id == "X1.R1"))
            .unwrap();
        match r1 {
            Element::Resistor { p, n, r, .. } => {
                assert_eq!(p, "vin");
                assert_eq!(n, "X1.mid");
                match r {
                    NumExpr::Number(v) => assert!((*v - 1000.0).abs() < 1e-12),
                    other => panic!("expected numeric resistance, got {other:?}"),
                }
            }
            _ => unreachable!(),
        }
        let cir = r.circuit.unwrap();
        assert!(cir.nodes.iter().any(|n| n == "X1.mid"));
        assert!(cir.nodes.iter().any(|n| n == "vout"));
    }

    #[test]
    fn unresolved_subcircuit_is_an_error() {
        let r = import_spice("V1 a 0 DC 1\nX1 a 0 MISSING\n.end\n");
        assert!(!r.ok);
        assert!(r
            .diagnostics
            .iter()
            .any(|d| d.message.contains("unresolved subcircuit")));
    }

    #[test]
    fn nested_subcircuit_expansion() {
        let txt = "\
.subckt INNER a b
R1 a b 2k
.ends
.subckt OUTER in out
X1 in mid INNER
R2 mid out 3k
.ends
Xtop n1 n2 OUTER
.end
";
        let r = import_spice(txt);
        assert!(r.ok, "nested expansion failed: {:?}", r.diagnostics);
        assert_eq!(r.elements.len(), 2);
        assert!(r
            .elements
            .iter()
            .any(|e| matches!(e, Element::Resistor { id, .. } if id == "Xtop.X1.R1")));
        assert!(r.elements.iter().any(|e| matches!(e, Element::Resistor { id, p, n, .. } if id == "Xtop.R2" && p == "Xtop.mid" && n == "n2")));
    }
}
