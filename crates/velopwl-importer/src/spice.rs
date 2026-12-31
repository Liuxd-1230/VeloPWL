//! Unencrypted plain-text SPICE / SIMPLIS subset importer (M3-b).

use crate::si::parse_spice_number;
use crate::spice_expr::{eval_spice_value, split_param_assignments, tokenize_spice, unwrap_braces};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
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

#[derive(Debug, Clone)]
struct LaplaceSource {
    spice_id: String,
    p: String,
    value: String,
    laplace: String,
}

#[derive(Debug, Clone)]
struct BehavioralSource {
    spice_id: String,
    p: String,
    n: String,
    expr: String,
}

fn parse_si(tok: &str) -> Option<f64> {
    parse_spice_number(tok)
}

fn pval(tok: &str, params: &BTreeMap<String, f64>) -> Option<f64> {
    eval_spice_value(tok, params).ok()
}

fn strip_comment(line: &str) -> &str {
    if let Some(i) = line.find(';') {
        &line[..i]
    } else {
        line
    }
}

fn is_velopwl_directive(line: &str) -> bool {
    let t = line.trim();
    let rest = t.strip_prefix('*').unwrap_or(t).trim();
    rest.to_ascii_lowercase().starts_with("@velopwl")
}

fn logical_lines(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in text.lines() {
        let l = raw.trim();
        if l.is_empty() {
            continue;
        }
        if l.starts_with('*') {
            if is_velopwl_directive(l) {
                out.push(l.to_string());
            }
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
    let cleaned = rest.replace('(', " ").replace(')', " ");
    for (k, v) in split_param_assignments(&cleaned.replace(',', " ")) {
        if !v.is_empty() {
            m.insert(k.to_ascii_lowercase(), v);
        } else if let Some(eq) = k.find('=') {
            m.insert(k[..eq].to_ascii_lowercase(), k[eq + 1..].to_string());
        }
    }
    if m.is_empty() {
        for tok in cleaned.split_whitespace() {
            if let Some(eq) = tok.find('=') {
                m.insert(tok[..eq].to_ascii_lowercase(), tok[eq + 1..].to_string());
            }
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
    match eval_spice_value(tok, params) {
        Ok(v) if v.is_finite() => Some(v),
        Ok(_) => {
            push_error(diagnostics, format!("non-finite value for {what}: '{tok}'"));
            None
        }
        Err(e) => {
            push_error(diagnostics, format!("failed to parse {what} value '{tok}': {e}"));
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

fn lookup_model<'a>(
    models: &'a BTreeMap<String, BTreeMap<String, String>>,
    name: &str,
) -> Option<&'a BTreeMap<String, String>> {
    models.get(name).or_else(|| {
        models
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    })
}

fn model_number(
    model: Option<&BTreeMap<String, String>>,
    keys: &[&str],
    params: &BTreeMap<String, f64>,
    default: f64,
    diagnostics: &mut Vec<Diagnostic>,
    what: &str,
) -> Option<f64> {
    let Some(md) = model else {
        return Some(default);
    };
    for key in keys {
        if let Some(raw) = md.get(*key) {
            return require_value(raw, params, diagnostics, what);
        }
    }
    Some(default)
}

fn split_top_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '(' | '{' => {
                depth += 1;
                cur.push(c);
            }
            ')' | '}' => {
                depth -= 1;
                cur.push(c);
            }
            ',' if depth == 0 => {
                if !cur.trim().is_empty() {
                    out.push(cur.trim().to_string());
                }
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

fn extract_call<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let t = s.trim();
    let lower = t.to_ascii_lowercase();
    let n = name.to_ascii_lowercase();
    if !lower.starts_with(&n) {
        return None;
    }
    let rest = t[name.len()..].trim_start();
    if !rest.starts_with('(') || !rest.ends_with(')') {
        return None;
    }
    Some(&rest[1..rest.len() - 1])
}

fn parse_v_ref(tok: &str) -> Option<String> {
    let t = tok.trim();
    let inner = extract_call(t, "V").or_else(|| extract_call(t, "v"))?;
    let args = split_top_args(inner);
    if args.is_empty() {
        return None;
    }
    if args.len() == 1 || is_ground(&args[1]) {
        Some(args[0].clone())
    } else {
        Some(args[0].clone())
    }
}

fn parse_paren_tail(rest: &str) -> Option<(String, String)> {
    let t = rest.trim();
    let idx = t.find('(')?;
    let kind = t[..idx].trim().to_ascii_uppercase();
    let end = t.rfind(')')?;
    if end <= idx {
        return None;
    }
    Some((kind, t[idx + 1..end].to_string()))
}

fn parse_waveform(
    rest_after_nodes: &str,
    params: &BTreeMap<String, f64>,
    diagnostics: &mut Vec<Diagnostic>,
    id: &str,
) -> Option<Waveform> {
    let mut tail = rest_after_nodes.trim();
    if tail.len() >= 2 && tail[..2].eq_ignore_ascii_case("dc") {
        let rest = &tail[2..];
        if rest.is_empty() {
            tail = "";
        } else if let Some(c) = rest.chars().next() {
            if c.is_whitespace() || matches!(c, '{' | '$' | '+' | '-' | '.') || c.is_ascii_digit() {
                tail = rest.trim();
            }
        }
    }
    if tail.is_empty() {
        push_error(diagnostics, format!("{id} is missing a source value"));
        return None;
    }
    if let Some((kind, args)) = parse_paren_tail(tail) {
        let owned = tokenize_spice(&args);
        let toks: Vec<&str> = owned.iter().map(|s| s.as_str()).collect();
        match kind.as_str() {
            "PULSE" => {
                if toks.len() < 2 {
                    push_error(diagnostics, format!("{id} PULSE needs at least v1 and v2"));
                    return None;
                }
                let v1 = require_value(toks[0], params, diagnostics, &format!("{id} PULSE v1"))?;
                let v2 = require_value(toks[1], params, diagnostics, &format!("{id} PULSE v2"))?;
                let delay = if toks.len() > 2 {
                    require_value(toks[2], params, diagnostics, &format!("{id} PULSE delay"))?
                } else {
                    0.0
                };
                let rise = if toks.len() > 3 {
                    require_value(toks[3], params, diagnostics, &format!("{id} PULSE rise"))?
                } else {
                    1e-9
                };
                let fall = if toks.len() > 4 {
                    require_value(toks[4], params, diagnostics, &format!("{id} PULSE fall"))?
                } else {
                    1e-9
                };
                let width = if toks.len() > 5 {
                    require_value(toks[5], params, diagnostics, &format!("{id} PULSE width"))?
                } else {
                    1e-6
                };
                let period = if toks.len() > 6 {
                    require_value(toks[6], params, diagnostics, &format!("{id} PULSE period"))?
                } else {
                    (delay + rise + width + fall).max(1e-6)
                };
                return Some(Waveform::Pulse {
                    v1,
                    v2,
                    delay,
                    rise,
                    fall,
                    width,
                    period: NumExpr::Number(period),
                });
            }
            "SIN" | "SINE" => {
                if toks.len() < 3 {
                    push_error(diagnostics, format!("{id} SIN needs offset amplitude freq"));
                    return None;
                }
                let offset = require_value(toks[0], params, diagnostics, &format!("{id} SIN offset"))?;
                let amplitude = require_value(toks[1], params, diagnostics, &format!("{id} SIN amplitude"))?;
                let freq = require_value(toks[2], params, diagnostics, &format!("{id} SIN freq"))?;
                let phase_deg = if toks.len() > 5 {
                    require_value(toks[5], params, diagnostics, &format!("{id} SIN phase"))?
                } else {
                    0.0
                };
                return Some(Waveform::Sin {
                    offset,
                    amplitude: NumExpr::Number(amplitude),
                    freq: NumExpr::Number(freq),
                    phase_deg,
                });
            }
            "PWL" => {
                if toks.len() < 4 || toks.len() % 2 != 0 {
                    push_error(diagnostics, format!("{id} PWL needs time/value pairs"));
                    return None;
                }
                let mut points = Vec::new();
                for pair in toks.chunks(2) {
                    let x = require_value(pair[0], params, diagnostics, &format!("{id} PWL time"))?;
                    let y = require_value(pair[1], params, diagnostics, &format!("{id} PWL value"))?;
                    points.push(velopwl_ir::pwl::PwlPoint { x, y });
                }
                return Some(Waveform::Pwl {
                    points,
                    repeat: false,
                });
            }
            other => {
                push_error(diagnostics, format!("{id} uses unsupported waveform '{other}'"));
                return None;
            }
        }
    }
    let v = require_value(tail, params, diagnostics, &format!("{id} source"))?;
    Some(Waveform::Dc {
        value: NumExpr::Number(v),
    })
}

fn behavioral_expr(rest: &str) -> Option<String> {
    let t = rest.trim();
    let lower = t.to_ascii_lowercase();
    if let Some(i) = lower.find("v=") {
        return Some(t[i + 2..].trim().to_string());
    }
    if let Some(i) = lower.find("i=") {
        return Some(t[i + 2..].trim().to_string());
    }
    None
}

fn parse_if_comparator(expr: &str, params: &BTreeMap<String, f64>) -> Option<(String, String, f64, f64)> {
    let inner = extract_call(expr.trim(), "if")?;
    let args = split_top_args(inner);
    if args.len() != 3 {
        return None;
    }
    let cond = args[0].replace(' ', "");
    let (lhs, rhs) = if let Some((a, b)) = cond.split_once(">=") {
        (a, b)
    } else if let Some((a, b)) = cond.split_once('>') {
        (a, b)
    } else {
        return None;
    };
    let inp = parse_v_ref(lhs)?;
    let inn = parse_v_ref(rhs)?;
    let voh = eval_spice_value(&args[1], params).ok()?;
    let vol = eval_spice_value(&args[2], params).ok()?;
    Some((inp, inn, voh, vol))
}

fn parse_limit_expr(expr: &str, params: &BTreeMap<String, f64>) -> Option<(String, f64, f64)> {
    let inner = extract_call(expr.trim(), "limit")?;
    let args = split_top_args(inner);
    if args.len() != 3 {
        return None;
    }
    let input = parse_v_ref(&args[0])?;
    let lo = eval_spice_value(&args[1], params).ok()?;
    let hi = eval_spice_value(&args[2], params).ok()?;
    Some((input, lo, hi))
}

fn parse_gain_expr(expr: &str, params: &BTreeMap<String, f64>) -> Option<(String, f64)> {
    let t = expr.replace(' ', "");
    if let Some((k, v)) = t.split_once("*V(").or_else(|| t.split_once("*v(")) {
        let input = v.trim_end_matches(')').split(',').next()?.to_string();
        let gain = eval_spice_value(k, params).ok()?;
        return Some((input, gain));
    }
    if let Some(rest) = t.strip_prefix("V(").or_else(|| t.strip_prefix("v(")) {
        if let Some((node, k)) = rest.split_once(")*") {
            let gain = eval_spice_value(k, params).ok()?;
            return Some((node.split(',').next()?.to_string(), gain));
        }
    }
    None
}

fn parse_summer_expr(expr: &str) -> Option<(Vec<String>, Vec<f64>)> {
    let mut ins = Vec::new();
    let mut weights = Vec::new();
    let compact = expr.replace(' ', "");
    let mut rest = compact.as_str();
    if rest.starts_with('+') {
        rest = &rest[1..];
    }
    while !rest.is_empty() {
        let mut sign = 1.0;
        if let Some(r) = rest.strip_prefix('+') {
            rest = r;
        } else if let Some(r) = rest.strip_prefix('-') {
            sign = -1.0;
            rest = r;
        }
        let (term, next) = if rest.starts_with('(') {
            let end = rest.find(')')?;
            (&rest[1..end], rest[end + 1..].trim_start_matches('+'))
        } else {
            let end = rest.find(['+', '-']).unwrap_or(rest.len());
            (&rest[..end], &rest[end..])
        };
        let (w, node) = if let Some((a, b)) = term.split_once("*V(").or_else(|| term.split_once("*v(")) {
            (a.parse::<f64>().ok()?, b.trim_end_matches(')').split(',').next()?)
        } else if let Some(v) = term.strip_prefix("V(").or_else(|| term.strip_prefix("v(")) {
            (1.0, v.trim_end_matches(')').split(',').next()?)
        } else {
            return None;
        };
        ins.push(node.to_string());
        weights.push(sign * w);
        rest = next;
        if rest.starts_with('+') {
            continue;
        }
        if rest.is_empty() {
            break;
        }
        if rest.starts_with('-') {
            continue;
        }
        return None;
    }
    if ins.is_empty() {
        None
    } else {
        Some((ins, weights))
    }
}

fn parse_integrator_expr(expr: &str, params: &BTreeMap<String, f64>) -> Option<(String, f64, f64)> {
    let compact = expr.replace(' ', "");
    let (ic, rest) = if let Some((a, b)) = compact.split_once("+idt(") {
        (eval_spice_value(a, params).ok()?, b)
    } else if let Some(b) = compact.strip_prefix("idt(") {
        (0.0, b)
    } else {
        return None;
    };
    let inner = rest.strip_suffix(')')?;
    let (input, k) = parse_gain_expr(inner, params)?;
    Some((input, k, ic))
}

fn parse_error_amp(value: &str) -> Option<(String, String)> {
    let t = unwrap_braces(value).replace(' ', "");
    if let Some(inner) = extract_call(&t, "V").or_else(|| extract_call(&t, "v")) {
        let args = split_top_args(inner);
        if args.len() == 2 {
            return Some((args[0].clone(), args[1].clone()));
        }
    }
    let (a, b) = t.split_once('-')?;
    Some((parse_v_ref(a)?, parse_v_ref(b)?))
}

fn parse_laplace_tf(lap: &str) -> Option<(f64, Vec<(f64, f64)>)> {
    let t = lap.replace(' ', "");
    let (head, mut rest) = t.split_once("/s").or_else(|| t.split_once("/S"))?;
    let w_ugf: f64 = head.parse().ok()?;
    let mut stages = Vec::new();
    while !rest.is_empty() {
        let r = rest.strip_prefix('*')?;
        let r = r.strip_prefix("(1+s/").or_else(|| r.strip_prefix("(1+S/"))?;
        let (wz, r) = r.split_once(')')?;
        let r = r.strip_prefix("/(1+s/").or_else(|| r.strip_prefix("/(1+S/"))?;
        let (wp, r) = r.split_once(')')?;
        stages.push((wz.parse().ok()?, wp.parse().ok()?));
        rest = r;
    }
    Some((w_ugf, stages))
}

fn hz_from_omega(w: f64) -> f64 {
    w / (2.0 * std::f64::consts::PI)
}

fn compensator_from_laplace(
    id: String,
    out: String,
    value: &str,
    laplace: &str,
    lo: f64,
    hi: f64,
) -> Option<Element> {
    let (vref, vfb) = parse_error_amp(value)?;
    let (w_ugf, stages) = parse_laplace_tf(laplace)?;
    let (comp_type, f_z1, f_p1, f_z2, f_p2) = match stages.len() {
        0 => ("type1".to_string(), None, None, None, None),
        1 => (
            "type2".to_string(),
            Some(NumExpr::Number(hz_from_omega(stages[0].0))),
            Some(NumExpr::Number(hz_from_omega(stages[0].1))),
            None,
            None,
        ),
        _ => (
            "type3".to_string(),
            Some(NumExpr::Number(hz_from_omega(stages[0].0))),
            Some(NumExpr::Number(hz_from_omega(stages[0].1))),
            Some(NumExpr::Number(hz_from_omega(stages[1].0))),
            Some(NumExpr::Number(hz_from_omega(stages[1].1))),
        ),
    };
    Some(Element::Compensator {
        id,
        out,
        vref,
        vfb,
        comp_type,
        f_ugf: NumExpr::Number(hz_from_omega(w_ugf)),
        f_z1,
        f_p1,
        f_z2,
        f_p2,
        lo: NumExpr::Number(lo),
        hi: NumExpr::Number(hi),
        ic: 0.0,
        r1_ref: 10_000.0,
    })
}

fn strip_export_prefix(id: &str, prefix: &str) -> String {
    id.strip_prefix(prefix)
        .or_else(|| {
            if id.len() > prefix.len() && id[..prefix.len()].eq_ignore_ascii_case(prefix) {
                Some(&id[prefix.len()..])
            } else {
                None
            }
        })
        .filter(|s| !s.is_empty())
        .unwrap_or(id)
        .to_string()
}

fn next_token_is_kv_pair(chars: &[char], mut i: usize) -> bool {
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if i >= chars.len() {
        return false;
    }
    let start = i;
    while i < chars.len() && chars[i] != '=' && !chars[i].is_whitespace() {
        i += 1;
    }
    if i == start {
        return false;
    }
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    i < chars.len() && chars[i] == '='
}

fn parse_kv_fields(rest: &str) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    let chars: Vec<char> = rest.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let ks = i;
        while i < chars.len() && chars[i] != '=' && !chars[i].is_whitespace() {
            i += 1;
        }
        let key: String = chars[ks..i].iter().collect::<String>().to_ascii_lowercase();
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() || chars[i] != '=' {
            continue;
        }
        i += 1;
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        let mut val = String::new();
        if i < chars.len() && chars[i] == '"' {
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                val.push(chars[i]);
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
        } else if i >= chars.len() || next_token_is_kv_pair(&chars, i) {
            // `key=` at EOL, or `key=` followed by another `next_key=...`, is empty.
        } else {
            while i < chars.len() && !chars[i].is_whitespace() {
                val.push(chars[i]);
                i += 1;
            }
        }
        if !key.is_empty() {
            m.insert(key, val);
        }
    }
    m
}

fn field<'a>(fields: &'a BTreeMap<String, String>, key: &str) -> Option<&'a str> {
    fields.get(key).map(|s| s.as_str()).filter(|s| !s.is_empty())
}

fn field_f64(
    fields: &BTreeMap<String, String>,
    key: &str,
    params: &BTreeMap<String, f64>,
    default: f64,
    diagnostics: &mut Vec<Diagnostic>,
    what: &str,
) -> Option<f64> {
    match field(fields, key) {
        Some(v) => require_value(v, params, diagnostics, what),
        None => Some(default),
    }
}

fn parse_velopwl_directive(
    line: &str,
    params: &BTreeMap<String, f64>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Element> {
    let rest = line
        .trim()
        .trim_start_matches('*')
        .trim()
        .trim_start_matches('@')
        .trim();
    let rest = rest
        .strip_prefix("velopwl")
        .or_else(|| rest.strip_prefix("VELOPWL"))
        .unwrap_or(rest)
        .trim();
    let (kind, args) = split_head(rest);
    let fields = parse_kv_fields(args);
    let id = field(&fields, "id")?.to_string();
    match kind.to_ascii_lowercase().as_str() {
        "srlatch" => Some(Element::SrLatch {
            id,
            out: field(&fields, "out")?.to_string(),
            out_bar: field(&fields, "out_bar").map(|s| s.to_string()),
            set: field(&fields, "set")?.to_string(),
            reset: field(&fields, "reset")?.to_string(),
            vth: field_f64(&fields, "vth", params, 0.5, diagnostics, "srlatch vth")?,
            voh: field_f64(&fields, "voh", params, 1.0, diagnostics, "srlatch voh")?,
            vol: field_f64(&fields, "vol", params, 0.0, diagnostics, "srlatch vol")?,
            min_off_time: field_f64(&fields, "min_off_time", params, 0.0, diagnostics, "srlatch min_off_time")?,
            init_high: field(&fields, "init_high")
                .map(|s| s.eq_ignore_ascii_case("true") || s == "1")
                .unwrap_or(false),
        }),
        "sawtooth" => Some(Element::Sawtooth {
            id,
            out: field(&fields, "out")?.to_string(),
            freq: NumExpr::Number(require_value(
                field(&fields, "freq")?,
                params,
                diagnostics,
                "sawtooth freq",
            )?),
            amp: NumExpr::Number(require_value(
                field(&fields, "amp").unwrap_or("1"),
                params,
                diagnostics,
                "sawtooth amp",
            )?),
            offset: field_f64(&fields, "offset", params, 0.0, diagnostics, "sawtooth offset")?,
            phase_deg: field_f64(&fields, "phase_deg", params, 0.0, diagnostics, "sawtooth phase")?,
        }),
        "compensator" => {
            let opt_num = |key: &str, diags: &mut Vec<Diagnostic>| -> Option<Option<NumExpr>> {
                match field(&fields, key) {
                    Some(v) => Some(Some(NumExpr::Number(require_value(v, params, diags, key)?))),
                    None => Some(None),
                }
            };
            Some(Element::Compensator {
                id,
                out: field(&fields, "out")?.to_string(),
                vref: field(&fields, "vref")?.to_string(),
                vfb: field(&fields, "vfb")?.to_string(),
                comp_type: field(&fields, "comp_type").unwrap_or("type2").to_string(),
                f_ugf: NumExpr::Number(require_value(
                    field(&fields, "f_ugf")?,
                    params,
                    diagnostics,
                    "compensator f_ugf",
                )?),
                f_z1: opt_num("f_z1", diagnostics)?,
                f_p1: opt_num("f_p1", diagnostics)?,
                f_z2: opt_num("f_z2", diagnostics)?,
                f_p2: opt_num("f_p2", diagnostics)?,
                lo: NumExpr::Number(field_f64(
                    &fields,
                    "lo",
                    params,
                    0.05,
                    diagnostics,
                    "compensator lo",
                )?),
                hi: NumExpr::Number(field_f64(
                    &fields,
                    "hi",
                    params,
                    0.9,
                    diagnostics,
                    "compensator hi",
                )?),
                ic: field_f64(&fields, "ic", params, 0.0, diagnostics, "compensator ic")?,
                r1_ref: field_f64(
                    &fields,
                    "r1_ref",
                    params,
                    10_000.0,
                    diagnostics,
                    "compensator r1_ref",
                )?,
            })
        }
        "deadtime" => Some(Element::Deadtime {
            id,
            input: field(&fields, "in")?.to_string(),
            out_hi: field(&fields, "out_hi")?.to_string(),
            out_lo: field(&fields, "out_lo")?.to_string(),
            t_dead: NumExpr::Number(require_value(
                field(&fields, "t_dead")?,
                params,
                diagnostics,
                "deadtime t_dead",
            )?),
            vth: field_f64(&fields, "vth", params, 0.5, diagnostics, "deadtime vth")?,
            voh: field_f64(&fields, "voh", params, 1.0, diagnostics, "deadtime voh")?,
            vol: field_f64(&fields, "vol", params, 0.0, diagnostics, "deadtime vol")?,
        }),
        "not" => Some(Element::Not {
            id,
            out: field(&fields, "out")?.to_string(),
            input: field(&fields, "in")?.to_string(),
            vth: field_f64(&fields, "vth", params, 0.5, diagnostics, "not vth")?,
            voh: field_f64(&fields, "voh", params, 1.0, diagnostics, "not voh")?,
            vol: field_f64(&fields, "vol", params, 0.0, diagnostics, "not vol")?,
        }),
        "and" | "or" | "nand" | "nor" | "xor" => {
            let ins: Vec<String> = field(&fields, "ins")
                .unwrap_or("")
                .split(',')
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .collect();
            let out = field(&fields, "out")?.to_string();
            let vth = field_f64(&fields, "vth", params, 0.5, diagnostics, "logic vth")?;
            let voh = field_f64(&fields, "voh", params, 1.0, diagnostics, "logic voh")?;
            let vol = field_f64(&fields, "vol", params, 0.0, diagnostics, "logic vol")?;
            Some(match kind.to_ascii_lowercase().as_str() {
                "and" => Element::And {
                    id,
                    out,
                    ins,
                    vth,
                    voh,
                    vol,
                },
                "or" => Element::Or {
                    id,
                    out,
                    ins,
                    vth,
                    voh,
                    vol,
                },
                "nand" => Element::Nand {
                    id,
                    out,
                    ins,
                    vth,
                    voh,
                    vol,
                },
                "nor" => Element::Nor {
                    id,
                    out,
                    ins,
                    vth,
                    voh,
                    vol,
                },
                _ => Element::Xor {
                    id,
                    out,
                    ins,
                    vth,
                    voh,
                    vol,
                },
            })
        }
        "bode_probe" => Some(Element::BodeProbe {
            id,
            num: field(&fields, "num")?.to_string(),
            den: field(&fields, "den")?.to_string(),
            source: field(&fields, "source").map(|s| s.to_string()),
        }),
        "net_label" => Some(Element::NetLabel {
            id,
            net: field(&fields, "net")?.to_string(),
            role: field(&fields, "role").unwrap_or("label").to_string(),
        }),
        other => {
            push_error(diagnostics, format!("unsupported @velopwl directive '{other}'"));
            None
        }
    }
}

fn parse_element_line(
    line: &str,
    params: &BTreeMap<String, f64>,
    models: &BTreeMap<String, BTreeMap<String, String>>,
    diagnostics: &mut Vec<Diagnostic>,
    rename: &BTreeMap<String, String>,
    prefix: &str,
    skip_ids: &BTreeSet<String>,
    laplace: &mut Vec<LaplaceSource>,
    behavioral: &mut Vec<BehavioralSource>,
) -> Option<Element> {
    let (head, rest) = split_head(line);
    let first = head.chars().next().unwrap_or(' ').to_ascii_uppercase();
    let tk_owned = tokenize_spice(rest);
    let tk: Vec<&str> = tk_owned.iter().map(|s| s.as_str()).collect();
    let id = remap_id(head, prefix);
    if skip_ids.iter().any(|s| s.eq_ignore_ascii_case(&id)) {
        return None;
    }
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
                    ic = require_value(&t[3..], params, diagnostics, &format!("{id} IC"))?;
                } else if tl.starts_with("esr=") || tl.starts_with("rser=") {
                    let rhs = t.split_once('=').map(|x| x.1).unwrap_or("");
                    esr = Some(NumExpr::Number(require_value(
                        rhs,
                        params,
                        diagnostics,
                        &format!("{id} ESR"),
                    )?));
                } else if tl.starts_with("esl=") || tl.starts_with("lser=") {
                    let rhs = t.split_once('=').map(|x| x.1).unwrap_or("");
                    esl = Some(NumExpr::Number(require_value(
                        rhs,
                        params,
                        diagnostics,
                        &format!("{id} ESL"),
                    )?));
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
                    ic = require_value(&t[3..], params, diagnostics, &format!("{id} IC"))?;
                } else if tl.starts_with("dcr=") || tl.starts_with("rser=") {
                    let rhs = t.split_once('=').map(|x| x.1).unwrap_or("");
                    dcr = Some(NumExpr::Number(require_value(
                        rhs,
                        params,
                        diagnostics,
                        &format!("{id} DCR"),
                    )?));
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
            let after_nodes = tk.iter().skip(2).copied().collect::<Vec<_>>().join(" ");
            let wf = parse_waveform(&after_nodes, params, diagnostics, &id)?;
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
            let md = lookup_model(models, &mn);
            if md.is_none() {
                push_warning(
                    diagnostics,
                    format!("{id} references missing diode model '{mn}'; using default Ron/Roff/Vfwd"),
                );
            }
            let vf = model_number(
                md,
                &["vfwd", "vf"],
                params,
                0.3,
                diagnostics,
                &format!("{id} Vfwd"),
            )?;
            let ron = model_number(md, &["ron"], params, 0.02, diagnostics, &format!("{id} Ron"))?;
            let roff = model_number(md, &["roff"], params, 1e8, diagnostics, &format!("{id} Roff"))?;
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
            let mut saw_freq = false;
            let mut saw_duty = false;
            for t in &tk[5..] {
                if let Some(eq) = t.find('=') {
                    let key = t[..eq].to_ascii_lowercase();
                    let val = &t[eq + 1..];
                    match key.as_str() {
                        "freq" => {
                            saw_freq = true;
                            freq = Some(require_value(val, params, diagnostics, &format!("{id} FREQ"))?);
                        }
                        "duty" => {
                            saw_duty = true;
                            duty = Some(require_value(val, params, diagnostics, &format!("{id} DUTY"))?);
                        }
                        "phase" => {
                            phase = require_value(val, params, diagnostics, &format!("{id} PHASE"))?;
                        }
                        _ => {}
                    }
                }
            }
            if (saw_freq || saw_duty) && !(saw_freq && saw_duty) {
                push_error(
                    diagnostics,
                    format!("{id} clock switch needs both FREQ= and DUTY="),
                );
                return None;
            }
            let model_name = tk[4];
            let md = lookup_model(models, model_name);
            let ron = model_number(md, &["ron"], params, 0.05, diagnostics, &format!("{id} Ron"))?;
            let roff = model_number(md, &["roff"], params, 1e7, diagnostics, &format!("{id} Roff"))?;
            let vt = model_number(md, &["vt", "vth"], params, 0.5, diagnostics, &format!("{id} Vt"))?;
            if let (Some(f), Some(d)) = (freq, duty) {
                Some(Element::PwlSwitch {
                    id,
                    p: node(tk[0]),
                    n: node(tk[1]),
                    on: OnOff {
                        r: NumExpr::Number(ron),
                    },
                    off: OnOff {
                        r: NumExpr::Number(roff),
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
                Some(Element::PwlSwitch {
                    id,
                    p: node(tk[0]),
                    n: node(tk[1]),
                    on: OnOff {
                        r: NumExpr::Number(ron),
                    },
                    off: OnOff {
                        r: NumExpr::Number(roff),
                    },
                    control: SwitchControl::Signal {
                        signal: node(tk[2]),
                        vth: vt,
                    },
                    t_rise: None,
                    t_fall: None,
                    c_oss: None,
                })
            }
        }
        'E' if tk.len() >= 3 => {
            let joined = rest.to_string();
            let lower = joined.to_ascii_lowercase();
            if lower.contains("laplace=") {
                let value = extract_kv(&joined, "value").unwrap_or_default();
                let lap = extract_kv(&joined, "laplace").unwrap_or_default();
                laplace.push(LaplaceSource {
                    spice_id: id,
                    p: node(tk[0]),
                    value,
                    laplace: lap,
                });
                None
            } else if tk.len() >= 5 {
                let gain = require_value(tk[4], params, diagnostics, &format!("{id} VCVS gain"))?;
                Some(Element::Vcvs {
                    id,
                    p: node(tk[0]),
                    n: node(tk[1]),
                    cp: node(tk[2]),
                    cn: node(tk[3]),
                    gain: NumExpr::Number(gain),
                })
            } else {
                push_error(diagnostics, format!("malformed E source: {line}"));
                None
            }
        }
        'G' if tk.len() >= 5 => {
            let gain = require_value(tk[4], params, diagnostics, &format!("{id} VCCS gain"))?;
            Some(Element::Vccs {
                id,
                p: node(tk[0]),
                n: node(tk[1]),
                cp: node(tk[2]),
                cn: node(tk[3]),
                gain: NumExpr::Number(gain),
            })
        }
        'B' if tk.len() >= 3 => {
            let expr = behavioral_expr(rest).unwrap_or_else(|| tk[2..].join(" "));
            behavioral.push(BehavioralSource {
                spice_id: id,
                p: node(tk[0]),
                n: node(tk[1]),
                expr,
            });
            None
        }
        _ => None,
    }
}

fn extract_kv(line: &str, key: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    let pat = format!("{}=", key.to_ascii_lowercase());
    let idx = lower.find(&pat)?;
    let rest = line[idx + pat.len()..].trim();
    if rest.starts_with('{') {
        let mut depth = 0i32;
        for (i, c) in rest.char_indices() {
            if c == '{' {
                depth += 1;
            } else if c == '}' {
                depth -= 1;
                if depth == 0 {
                    return Some(rest[..=i].to_string());
                }
            }
        }
        return Some(rest.to_string());
    }
    Some(rest.split_whitespace().next().unwrap_or(rest).to_string())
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
    skip_ids: &BTreeSet<String>,
    laplace: &mut Vec<LaplaceSource>,
    behavioral: &mut Vec<BehavioralSource>,
) {
    let tk_owned = tokenize_spice(line);
    let tk: Vec<&str> = tk_owned.iter().map(|s| s.as_str()).collect();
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
            skip_ids,
            laplace,
            behavioral,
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
    skip_ids: &BTreeSet<String>,
    laplace: &mut Vec<LaplaceSource>,
    behavioral: &mut Vec<BehavioralSource>,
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
            skip_ids,
            laplace,
            behavioral,
        );
        return;
    }
    if let Some(el) = parse_element_line(
        line,
        params,
        models,
        diagnostics,
        rename,
        prefix,
        skip_ids,
        laplace,
        behavioral,
    ) {
        elements.push(el);
    } else if !matches!(first, 'R' | 'C' | 'L' | 'V' | 'I' | 'D' | 'S' | 'E' | 'G' | 'B') {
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
            Waveform::Pulse { period, .. } => bad(period),
            Waveform::Sin { amplitude, freq, .. } => bad(amplitude) || bad(freq),
            Waveform::Pwl { points, .. } => points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()),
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
        Element::Vcvs { gain, .. } | Element::Vccs { gain, .. } => bad(gain),
        Element::Sawtooth { freq, amp, .. } => bad(freq) || bad(amp),
        Element::Gain { k, .. } => bad(k),
        Element::Limiter { lo, hi, .. } => bad(lo) || bad(hi),
        Element::Integrator { k, .. } => bad(k),
        Element::Deadtime { t_dead, .. } => bad(t_dead),
        Element::Compensator {
            f_ugf,
            f_z1,
            f_p1,
            f_z2,
            f_p2,
            lo,
            hi,
            ..
        } => {
            bad(f_ugf)
                || f_z1.as_ref().is_some_and(bad)
                || f_p1.as_ref().is_some_and(bad)
                || f_z2.as_ref().is_some_and(bad)
                || f_p2.as_ref().is_some_and(bad)
                || bad(lo)
                || bad(hi)
        }
        _ => false,
    }
}

fn resolve_params(raw: &[(String, String)], diagnostics: &mut Vec<Diagnostic>) -> BTreeMap<String, f64> {
    let mut params = BTreeMap::new();
    let mut pending: Vec<(String, String)> = raw.to_vec();
    for _ in 0..32 {
        if pending.is_empty() {
            break;
        }
        let mut next = Vec::new();
        let mut progressed = false;
        for (n, raw_v) in pending {
            match eval_spice_value(&raw_v, &params) {
                Ok(v) if v.is_finite() => {
                    params.insert(n, v);
                    progressed = true;
                }
                Ok(_) => {
                    push_error(diagnostics, format!("non-finite .param {n}='{raw_v}'"));
                }
                Err(_) => next.push((n, raw_v)),
            }
        }
        pending = next;
        if !progressed {
            break;
        }
    }
    for (n, raw_v) in pending {
        if raw_v.eq_ignore_ascii_case("nan")
            || eval_spice_value(&raw_v, &BTreeMap::new())
                .ok()
                .is_some_and(|v| !v.is_finite())
        {
            push_error(diagnostics, format!("non-finite .param {n}='{raw_v}'"));
        } else {
            push_error(diagnostics, format!("failed to parse .param {n}='{raw_v}'"));
        }
    }
    params
}

fn collect_skip_ids(directives: &[Element]) -> BTreeSet<String> {
    let mut skip = BTreeSet::new();
    for el in directives {
        match el {
            Element::Sawtooth { id, .. } => {
                skip.insert(format!("V_{id}"));
                skip.insert(id.clone());
            }
            Element::Compensator { id, .. } => {
                skip.insert(format!("E_{id}_raw"));
                skip.insert(format!("B_{id}"));
                skip.insert(format!("{id}_raw"));
            }
            _ => {}
        }
    }
    skip
}

fn materialize_behavioral(
    behavioral: Vec<BehavioralSource>,
    laplace: Vec<LaplaceSource>,
    params: &BTreeMap<String, f64>,
    diagnostics: &mut Vec<Diagnostic>,
    elements: &mut Vec<Element>,
) {
    let mut used_b = BTreeSet::new();
    let mut used_e = BTreeSet::new();

    for e in &laplace {
        let raw_node = e.p.clone();
        let match_b = behavioral.iter().find(|b| {
            parse_limit_expr(&b.expr, params)
                .map(|(input, _, _)| input.eq_ignore_ascii_case(&raw_node))
                .unwrap_or(false)
        });
        if let Some(b) = match_b {
            let (input, lo, hi) = parse_limit_expr(&b.expr, params).unwrap();
            let mut cid = strip_export_prefix(&e.spice_id, "E_");
            if let Some(stripped) = cid.strip_suffix("_raw") {
                cid = stripped.to_string();
            }
            if let Some(comp) = compensator_from_laplace(cid, b.p.clone(), &e.value, &e.laplace, lo, hi) {
                let _ = input;
                elements.push(comp);
                used_e.insert(e.spice_id.clone());
                used_b.insert(b.spice_id.clone());
            } else {
                push_error(
                    diagnostics,
                    format!(
                        "failed to reconstruct compensator from {} / {}",
                        e.spice_id, b.spice_id
                    ),
                );
                used_e.insert(e.spice_id.clone());
                used_b.insert(b.spice_id.clone());
            }
        }
    }

    for e in &laplace {
        if used_e.contains(&e.spice_id) {
            continue;
        }
        push_error(
            diagnostics,
            format!(
                "Laplace source {} has no matching limit() behavioral clamp",
                e.spice_id
            ),
        );
    }

    for b in behavioral {
        if used_b.contains(&b.spice_id) {
            continue;
        }
        if !is_ground(&b.n) {
            push_warning(
                diagnostics,
                format!(
                    "behavioral source {} negative node '{}' is not ground; using positive node as output",
                    b.spice_id, b.n
                ),
            );
        }
        let id = strip_export_prefix(&b.spice_id, "B_");
        if let Some((inp, inn, voh, vol)) = parse_if_comparator(&b.expr, params) {
            elements.push(Element::Comparator {
                id,
                out: b.p,
                inp,
                inn,
                voh,
                vol,
                hyst: 0.0,
            });
            continue;
        }
        if let Some((input, lo, hi)) = parse_limit_expr(&b.expr, params) {
            elements.push(Element::Limiter {
                id,
                out: b.p,
                input,
                lo: NumExpr::Number(lo),
                hi: NumExpr::Number(hi),
            });
            continue;
        }
        if let Some((input, k, ic)) = parse_integrator_expr(&b.expr, params) {
            elements.push(Element::Integrator {
                id,
                out: b.p,
                input,
                k: NumExpr::Number(k),
                ic,
            });
            continue;
        }
        if let Some((ins, weights)) = parse_summer_expr(&b.expr) {
            if ins.len() >= 2 {
                elements.push(Element::Summer {
                    id,
                    out: b.p,
                    ins,
                    weights,
                });
                continue;
            }
        }
        if let Some((input, k)) = parse_gain_expr(&b.expr, params) {
            elements.push(Element::Gain {
                id,
                out: b.p,
                input,
                k: NumExpr::Number(k),
            });
            continue;
        }
        push_error(
            diagnostics,
            format!("unsupported behavioral source {}: V={}", b.spice_id, b.expr),
        );
    }
}

fn collect_nodes_and_signals(elements: &[Element]) -> (Vec<String>, Vec<String>) {
    let mut elec = BTreeSet::<String>::new();
    let mut sigs = BTreeSet::<String>::new();
    elec.insert("0".into());
    for e in elements {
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
                elec.insert(net.clone());
            }
            Element::BodeProbe { num, den, .. } => {
                sigs.insert(num.clone());
                sigs.insert(den.clone());
            }
        }
    }
    let nodes: Vec<String> = elec.iter().cloned().collect();
    let signals: Vec<String> = sigs
        .into_iter()
        .filter(|s| !elec.contains(s) && !(s.starts_with("i(") && s.ends_with(')')))
        .collect();
    (nodes, signals)
}

pub fn import_spice(text: &str) -> SpiceImportResult {
    use sha2::{Digest, Sha256};
    let normalized = text.replace("\r\n", "\n");
    let mut text = normalized.as_str();
    let deck;
    if let Some((prefix, suffix)) = text.rsplit_once("\n* VeloPWL-IR-v1 ") {
        if let Some((record, tail)) = suffix.split_once('\n') {
            let body = format!("{prefix}\n");
            let digest = format!("{:x}", Sha256::digest(body.as_bytes()));
            if tail.trim() == ".end" {
                if let Some(snapshot) = record.strip_prefix(&format!("{digest} ")) {
                    if let Ok(circuit) = serde_json::from_str::<CircuitIR>(snapshot) {
                        let diagnostics = velopwl_ir::validate(&circuit);
                        let ok = !diagnostics.iter().any(|d| d.severity == Severity::Error);
                        return SpiceImportResult {
                            ok,
                            metadata: json!({"format":"velopwl-ir-v1","elements":circuit.elements.len(),"params":circuit.parameters.len()}),
                            elements: circuit.elements.clone(),
                            circuit: Some(circuit),
                            diagnostics,
                        };
                    }
                }
            }
            deck = body + tail;
            text = &deck;
        }
    }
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
    let mut raw_params: Vec<(String, String)> = Vec::new();
    let mut models: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut t_end = 15e-3_f64;
    let mut h_max = 1e-7_f64;
    let mut t_start = 0.0_f64;
    let mut subckts: BTreeMap<String, SubcktDef> = BTreeMap::new();
    let mut cur_sub: Option<(String, Vec<String>, Vec<String>)> = None;
    let mut top_lines: Vec<String> = Vec::new();
    let mut directive_lines: Vec<String> = Vec::new();

    for raw in &lines {
        let line = raw.trim();
        if is_velopwl_directive(line) {
            directive_lines.push(line.to_string());
            continue;
        }
        if line.starts_with('*') {
            continue;
        }
        let (head, rest) = split_head(line);
        let hl = head.to_ascii_lowercase();
        if hl == ".param" {
            raw_params.extend(split_param_assignments(rest));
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
            let toks_owned = tokenize_spice(rest);
            let mut toks = toks_owned.iter().map(|s| s.as_str());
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
            let nums_owned = tokenize_spice(rest);
            let nums: Vec<&str> = nums_owned.iter().map(|s| s.as_str()).collect();
            if nums.len() >= 2 {
                match (parse_si(nums[0]), parse_si(nums[1])) {
                    (Some(_a), Some(b)) if b.is_finite() => {
                        t_end = b;
                        if nums.len() >= 3 {
                            if let Some(ts) = parse_si(nums[2]) {
                                t_start = ts;
                            }
                        }
                        if nums.len() >= 4 {
                            if let Some(h) = parse_si(nums[3]) {
                                if h > 0.0 {
                                    h_max = h;
                                }
                            }
                        }
                    }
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

    let params = resolve_params(&raw_params, &mut diagnostics);

    let mut directive_elements = Vec::new();
    for line in &directive_lines {
        match parse_velopwl_directive(line, &params, &mut diagnostics) {
            Some(el) => directive_elements.push(el),
            None => push_error(
                &mut diagnostics,
                format!("failed to parse VeloPWL directive: {line}"),
            ),
        }
    }
    let skip_ids = collect_skip_ids(&directive_elements);

    let mut elements: Vec<Element> = directive_elements;
    let mut laplace = Vec::new();
    let mut behavioral = Vec::new();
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
                &skip_ids,
                &mut laplace,
                &mut behavioral,
            );
            continue;
        }
        if skip_ids.iter().any(|s| s.eq_ignore_ascii_case(head)) {
            continue;
        }
        let before_err = diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count();
        let before_lap = laplace.len();
        let before_b = behavioral.len();
        if let Some(el) = parse_element_line(
            line,
            &params,
            &models,
            &mut diagnostics,
            &empty_rename,
            "",
            &skip_ids,
            &mut laplace,
            &mut behavioral,
        ) {
            elements.push(el);
        } else if laplace.len() > before_lap || behavioral.len() > before_b {
            continue;
        } else if matches!(first, 'R' | 'C' | 'L' | 'V' | 'I' | 'D' | 'S' | 'E' | 'G' | 'B') {
            let after_err = diagnostics
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .count();
            if tokenize_spice(rest).len()
                < match first {
                    'S' | 'E' | 'G' => 5,
                    'B' => 3,
                    _ => 3,
                }
            {
                push_error(&mut diagnostics, format!("malformed element statement: {line}"));
            } else if after_err == before_err {
                push_error(
                    &mut diagnostics,
                    format!("failed to import element statement: {line}"),
                );
            }
        } else {
            push_error(&mut diagnostics, format!("dropped unsupported element: {line}"));
        }
    }

    materialize_behavioral(behavioral, laplace, &params, &mut diagnostics, &mut elements);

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

    let (nodes, signals) = collect_nodes_and_signals(&elements);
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
        signals,
        elements: elements.clone(),
        analyses: vec![Analysis::Transient(TransientAnalysis {
            id: "tran".into(),
            t_end,
            t_start,
            h_init: 1e-9,
            h_min: 1e-12,
            h_max,
            metrics_window_cycles: 4,
            probes: vec!["v(vout)".into()],
        })],
        layout: Default::default(),
        regions: Vec::new(),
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
