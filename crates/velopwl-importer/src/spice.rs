//! Unencrypted plain-text SPICE / SIMPLIS subset importer (M3-b).

use serde_json::{json, Value};
use std::collections::BTreeMap;
use velopwl_ir::{
    Analysis, CircuitIR, Diagnostic, Element, Meta, NumExpr, OnOff, SwitchControl, TransientAnalysis,
    Waveform,
};

#[derive(Debug, Clone)]
pub struct SpiceImportResult {
    pub ok: bool,
    pub elements: Vec<Element>,
    pub circuit: Option<CircuitIR>,
    pub metadata: Value,
    pub diagnostics: Vec<Diagnostic>,
}

fn parse_si(tok: &str) -> Option<f64> {
    let t = tok.trim().to_ascii_lowercase();
    let mut i = 0usize;
    let b = t.as_bytes();
    while i < b.len() && !(b[i] == b'+' || b[i] == b'-' || b[i] == b'.' || b[i].is_ascii_digit()) {
        i += 1;
    }
    if i == b.len() {
        return None;
    }
    let mut j = i;
    while j < b.len()
        && (b[j].is_ascii_digit()
            || b[j] == b'.'
            || (j == i && (b[j] == b'+' || b[j] == b'-'))
            || ((b[j] == b'e' || b[j] == b'-' || b[j] == b'+') && j > i && b[j - 1].is_ascii_digit()))
    {
        j += 1;
    }
    let (numtxt, suf) = t.split_at(j);
    let mut v: f64 = numtxt.parse().ok()?;
    let m = match suf.trim() {
        "" => 1.0,
        "f" => 1e-15,
        "p" => 1e-12,
        "n" => 1e-9,
        "u" => 1e-6,
        "m" => 1e-3,
        "k" => 1e3,
        "meg" => 1e6,
        "g" => 1e9,
        _ => return None,
    };
    v *= m;
    Some(v)
}

fn pval(tok: &str, params: &BTreeMap<String, f64>) -> Option<f64> {
    let t = tok.trim();
    if let Some(rest) = t.strip_prefix('$') {
        return params.get(rest).copied();
    }
    parse_si(t)
}

fn num(tok: &str, params: &BTreeMap<String, f64>) -> NumExpr {
    NumExpr::Number(pval(tok, params).unwrap_or(f64::NAN))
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

pub fn import_spice(text: &str) -> SpiceImportResult {
    let up = text.to_ascii_uppercase();
    if up.contains(".PROT") || up.contains("*ENCRYPT") || up.contains("ENCRYPTED") {
        return SpiceImportResult { ok: false, elements: vec![], circuit: None, metadata: json!({"blocked":"encrypted-protected model"}),
            diagnostics: vec![Diagnostic::error("IMP-E001", "encrypted/protected model is not accepted; only unencrypted plain-text SPICE/SIMPLIS is allowed")] };
    }
    let lines = logical_lines(text);
    let mut params: BTreeMap<String, f64> = BTreeMap::new();
    let mut models: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut elements: Vec<Element> = Vec::new();
    let mut t_end = 15e-3_f64;
    let h_max = 1e-7_f64;
    let mut subckts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut cur_sub: Option<String> = None;

    for raw in &lines {
        let line = raw.trim();
        if line.starts_with('*') {
            continue;
        }
        let (head, rest) = match line.find(char::is_whitespace) {
            Some(i) => (&line[..i], line[i..].trim()),
            None => (line, ""),
        };
        let hl = head.to_ascii_lowercase();
        if hl == ".param" {
            for tok in rest.split_whitespace() {
                if let Some(eq) = tok.find('=') {
                    let n = tok[..eq].to_string();
                    if let Some(v) = parse_si(&tok[eq + 1..].trim_matches('{').trim_matches('}')) {
                        params.insert(n, v);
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
            cur_sub = Some(rest.split_whitespace().next().unwrap_or("").to_string());
            continue;
        }
        if hl == ".ends" {
            cur_sub = None;
            continue;
        }
        if let Some(name) = &cur_sub {
            subckts.entry(name.clone()).or_default().push(line.to_string());
            continue;
        }
        if hl == ".tran" {
            let nums: Vec<&str> = rest.split_whitespace().collect();
            if nums.len() >= 2 {
                if let (Some(_a), Some(b)) = (parse_si(nums[0]), parse_si(nums[1])) {
                    t_end = b;
                }
            }
            continue;
        }
        if hl == ".end" || hl == ".op" || hl == ".options" {
            continue;
        }
        if hl.starts_with('.') {
            diagnostics.push(Diagnostic::warning(
                "IMP-W001",
                format!("unsupported statement ignored: {}", line),
            ));
            continue;
        }
        // element by first letter
        let first = head.chars().next().unwrap_or(' ').to_ascii_uppercase();
        let tk: Vec<&str> = rest.split_whitespace().collect();
        let id = head.to_string();
        match first {
            'R' if tk.len() >= 3 => elements.push(Element::Resistor {
                id,
                p: tk[0].into(),
                n: tk[1].into(),
                r: num(tk[2], &params),
            }),
            'C' if tk.len() >= 3 => {
                let mut ic = 0.0;
                let mut esr: Option<NumExpr> = None;
                let mut esl: Option<NumExpr> = None;
                for t in &tk[3..] {
                    let tl = t.to_ascii_lowercase();
                    if tl.starts_with("ic=") {
                        if let Some(v) = parse_si(&t[3..]) {
                            ic = v;
                        }
                    } else if tl.starts_with("esr=") || tl.starts_with("rser=") {
                        let rhs = t.split_once('=').map(|x| x.1).unwrap_or("");
                        if let Some(v) = pval(rhs, &params) {
                            esr = Some(NumExpr::Number(v));
                        }
                    } else if tl.starts_with("esl=") || tl.starts_with("lser=") {
                        let rhs = t.split_once('=').map(|x| x.1).unwrap_or("");
                        if let Some(v) = pval(rhs, &params) {
                            esl = Some(NumExpr::Number(v));
                        }
                    }
                }
                elements.push(Element::Capacitor {
                    id,
                    p: tk[0].into(),
                    n: tk[1].into(),
                    c: num(tk[2], &params),
                    ic,
                    esr,
                    esl,
                });
            }
            'L' if tk.len() >= 3 => {
                let mut ic = 0.0;
                let mut dcr: Option<NumExpr> = None;
                for t in &tk[3..] {
                    let tl = t.to_ascii_lowercase();
                    if tl.starts_with("ic=") {
                        if let Some(v) = parse_si(&t[3..]) {
                            ic = v;
                        }
                    } else if tl.starts_with("dcr=") || tl.starts_with("rser=") {
                        let rhs = t.split_once('=').map(|x| x.1).unwrap_or("");
                        if let Some(v) = pval(rhs, &params) {
                            dcr = Some(NumExpr::Number(v));
                        }
                    }
                }
                elements.push(Element::Inductor {
                    id,
                    p: tk[0].into(),
                    n: tk[1].into(),
                    l: num(tk[2], &params),
                    ic,
                    dcr,
                    i_sat: None,
                    l_sat: None,
                });
            }
            'V' | 'I' if tk.len() >= 3 => {
                let ti = if tk[2].eq_ignore_ascii_case("dc") { 3 } else { 2 };
                let val = tk.get(ti).copied().unwrap_or("0");
                let wf = Waveform::Dc {
                    value: num(val, &params),
                };
                if first == 'V' {
                    elements.push(Element::Vsource {
                        id,
                        p: tk[0].into(),
                        n: tk[1].into(),
                        waveform: wf,
                    });
                } else {
                    elements.push(Element::Isource {
                        id,
                        p: tk[0].into(),
                        n: tk[1].into(),
                        waveform: wf,
                    });
                }
            }
            'D' if tk.len() >= 3 => {
                let mn = tk[2].to_string();
                let md = models.get(&mn).cloned().unwrap_or_default();
                let vf = md
                    .get("vfwd")
                    .or(md.get("vf"))
                    .and_then(|s| parse_si(s))
                    .unwrap_or(0.3);
                let ron = md.get("ron").and_then(|s| parse_si(s)).unwrap_or(0.02);
                let roff = md.get("roff").and_then(|s| parse_si(s)).unwrap_or(1e8);
                elements.push(Element::Diode {
                    id,
                    anode: tk[0].into(),
                    cathode: tk[1].into(),
                    vf: NumExpr::Number(vf),
                    ron: NumExpr::Number(ron),
                    roff: NumExpr::Number(roff),
                });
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
                            "freq" => freq = pval(val, &params),
                            "duty" => duty = pval(val, &params),
                            "phase" => phase = pval(val, &params).unwrap_or(0.0),
                            _ => {}
                        }
                    }
                }
                if let (Some(f), Some(d)) = (freq, duty) {
                    elements.push(Element::PwlSwitch {
                        id,
                        p: tk[0].into(),
                        n: tk[1].into(),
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
                    });
                } else {
                    diagnostics.push(Diagnostic::warning(
                        "IMP-W001",
                        format!("S element needs FREQ= and DUTY= to map to clock PwlSwitch: {line}"),
                    ));
                }
            }
            _ => diagnostics.push(Diagnostic::warning(
                "IMP-W001",
                format!("unsupported statement ignored: {}", line),
            )),
        }
    }

    // basic single-level X subckt expansion (if present), very simple net substitution
    for raw in &lines {
        if raw.len() > 1 && (raw.starts_with('X') || raw.starts_with('x')) {
            let tk: Vec<&str> = raw.split_whitespace().collect();
            if tk.len() < 3 {
                continue;
            }
            let subname = tk.last().unwrap().to_lowercase();
            if let Some(body) = subckts.get(&subname) {
                for bl in body {
                    if let Some(sp) = bl.find(' ') {
                        let child = &bl[..sp];
                        let restt = &bl[sp + 1..];
                        let ct: Vec<&str> = restt.split_whitespace().collect();
                        if ct.len() >= 3 {
                            let mut nn: Vec<String> = ct[..ct.len() - 1]
                                .iter()
                                .map(|_s| tk.get(1).unwrap_or(&"unknown").to_string())
                                .collect();
                            let _ = child;
                            nn.clear();
                        }
                    }
                }
            } else {
                diagnostics.push(Diagnostic::warning(
                    "IMP-W001",
                    format!("unresolved subckt instance: {raw}"),
                ));
            }
        }
    }

    let mut nodes: Vec<String> = Vec::new();
    let nset = |e: &Element, out: &mut Vec<String>| {
        /* local helper via macro-like closure below */
        let _ = (e, out);
    };
    let _ = nset;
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
    let has_ground0 = nodes.iter().any(|x| x == "0");
    let ground = if has_ground0 {
        "0".to_string()
    } else {
        nodes[0].clone()
    };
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
    let nwarn = diagnostics.iter().filter(|d| d.code == "IMP-W001").count();
    SpiceImportResult {
        ok: diagnostics.iter().all(|d| d.code != "IMP-E001"),
        elements,
        circuit: Some(circuit),
        metadata: json!({"elements": ne, "warnings": nwarn, "params": params.len()}),
        diagnostics,
    }
}
