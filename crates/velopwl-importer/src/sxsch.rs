//! SIMetrix / SIMPLIS `.sxsch`, `.sxcmp` (`.sxsmp`), and `.wxsch` bidirectional importer & exporter.

use crate::export::ExportedNetlist;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use velopwl_ir::pwl::PwlPoint;
use velopwl_ir::{
    Analysis, CircuitIR, Element, ElementLayout, Meta, NumExpr, OnOff, SwitchControl,
    TransientAnalysis, Waveform,
};

#[derive(Clone, Debug, Serialize)]
pub struct SxschImportResult {
    pub circuit: CircuitIR,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug)]
struct SymPin {
    order: usize,
    _name: String,
    x: i32,
    y: i32,
}

#[derive(Clone, Debug)]
struct SymbolDef {
    name: String,
    pins: Vec<SymPin>,
}

#[derive(Clone, Debug)]
struct SxInstance {
    symbol: String,
    x: i32,
    y: i32,
    orient: String,
    props: HashMap<String, String>,
    netnames: BTreeMap<usize, String>,
}

#[derive(Clone, Debug)]
struct SxWire {
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    net: Option<String>,
}

/// Parse quoted or unquoted `key=value` tokens from a SIMetrix attribute line.
fn parse_kv(line: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let n = bytes.len();
    while i < n {
        while i < n && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= n {
            break;
        }
        let k_start = i;
        while i < n && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= n || bytes[i] != b'=' {
            // Standalone token (e.g. "Attributes", "Pin", "Property")
            continue;
        }
        let key = line[k_start..i].to_string();
        i += 1; // skip '='
        if i >= n {
            map.insert(key, String::new());
            break;
        }
        let val = if bytes[i] == b'"' {
            i += 1;
            let mut s = String::new();
            while i < n {
                if bytes[i] == b'\\' && i + 1 < n {
                    let next = bytes[i + 1] as char;
                    match next {
                        'n' => s.push('\n'),
                        '"' => s.push('"'),
                        '\\' => s.push('\\'),
                        _ => {
                            s.push('\\');
                            s.push(next);
                        }
                    }
                    i += 2;
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    s.push(bytes[i] as char);
                    i += 1;
                }
            }
            s
        } else {
            let v_start = i;
            while i < n && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            line[v_start..i].to_string()
        };
        map.insert(key, val);
    }
    map
}

/// Transform a symbol-local pin `(px, py)` into schematic coordinates via SIMetrix `orient`.
/// Verified against real SIMetrix/SIMPLIS 8.40 `.sxsch` & `.sxcmp` files:
/// N0: (x+px, y+py), N90: (x-py, y+px), N180: (x-px, y-py), N270: (x+py, y-px),
/// M0: (x-px, y+py), M90: (x+py, y+px), M180: (x+px, y-py), M270: (x-py, y-px).
fn transform_pin(ix: i32, iy: i32, orient: &str, px: i32, py: i32) -> (i32, i32) {
    let o = orient.trim().to_ascii_uppercase();
    let mirrored = o.starts_with('M');
    let deg: i32 = o.trim_start_matches(['N', 'M']).parse().unwrap_or(0);
    let mx = if mirrored { -px } else { px };
    let my = py;
    let (rx, ry) = match ((deg % 360) + 360) % 360 {
        90 => (-my, mx),
        180 => (-mx, -my),
        270 => (my, -mx),
        _ => (mx, my),
    };
    (ix + rx, iy + ry)
}

fn orient_to_layout(orient: &str) -> (i32, bool) {
    let o = orient.trim().to_ascii_uppercase();
    let flip_x = o.starts_with('M');
    let deg: i32 = o.trim_start_matches(['N', 'M']).parse().unwrap_or(0);
    let rot = ((deg % 360) + 360) % 360;
    (rot, flip_x)
}

fn parse_si_number(raw: &str) -> Option<f64> {
    let tok = raw
        .trim()
        .trim_matches('\'')
        .trim_matches('"')
        .split_whitespace()
        .next()?;
    if tok.is_empty() {
        return None;
    }
    let lower = tok.to_ascii_lowercase();
    let (num_str, mult) = if let Some(s) = lower.strip_suffix("meg") {
        (s, 1e6)
    } else if let Some(s) = lower.strip_suffix("g") {
        (s, 1e9)
    } else if let Some(s) = lower.strip_suffix("t") {
        (s, 1e12)
    } else if let Some(s) = lower.strip_suffix("k") {
        (s, 1e3)
    } else if let Some(s) = lower.strip_suffix("m") {
        (s, 1e-3)
    } else if let Some(s) = lower.strip_suffix("u") {
        (s, 1e-6)
    } else if let Some(s) = lower.strip_suffix("n") {
        (s, 1e-9)
    } else if let Some(s) = lower.strip_suffix("p") {
        (s, 1e-12)
    } else if let Some(s) = lower.strip_suffix("f") {
        (s, 1e-15)
    } else if let Some(s) = lower.strip_suffix("a") {
        (s, 1e-18)
    } else {
        (lower.as_str(), 1.0)
    };
    let clean = num_str.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    clean.parse::<f64>().ok().map(|v| v * mult)
}

fn extract_ic_from_value(val: &str) -> Option<f64> {
    for tok in val.split_whitespace() {
        let up = tok.to_ascii_uppercase();
        if let Some(rest) = up.strip_prefix("IC=") {
            return parse_si_number(rest);
        }
    }
    None
}

fn parse_inline_kv_str(s: &str) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for tok in s.split_whitespace() {
        if let Some((k, v)) = tok.split_once('=') {
            m.insert(
                k.trim().to_ascii_uppercase(),
                v.trim().trim_matches('\'').trim_matches('"').to_string(),
            );
        }
    }
    m
}

fn clean_net_name(raw: &str) -> String {
    let s = raw.trim().trim_matches('"').trim_start_matches('#');
    if s.is_empty() || s == "0" || s.eq_ignore_ascii_case("gnd") {
        return "gnd".to_string();
    }
    let cleaned: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.chars().all(|c| c.is_ascii_digit()) {
        format!("n{cleaned}")
    } else {
        cleaned.to_ascii_lowercase()
    }
}

struct UnionFind {
    parent: Vec<usize>,
}
impl UnionFind {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }
    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }
    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[rb] = ra;
        }
    }
}

fn point_on_ortho_segment(px: i32, py: i32, w: &SxWire) -> bool {
    if w.x1 == w.x2 && px == w.x1 {
        let lo = w.y1.min(w.y2);
        let hi = w.y1.max(w.y2);
        py >= lo && py <= hi
    } else if w.y1 == w.y2 && py == w.y1 {
        let lo = w.x1.min(w.x2);
        let hi = w.x1.max(w.x2);
        px >= lo && px <= hi
    } else {
        false
    }
}

/// Detect whether raw text is a SIMetrix/SIMPLIS `.sxsch` / `.sxcmp` / `.wxsch` file.
pub fn is_sxsch_content(text: &str) -> bool {
    let head: String = text.lines().take(6).collect::<Vec<_>>().join("\n");
    head.contains("SIMetrixFile") || (head.contains(".Component") && head.contains(".Schematic"))
}

/// Import a SIMetrix / SIMPLIS `.sxsch`, `.sxcmp` (`.sxsmp`), or `.wxsch` schematic into VeloPWL `CircuitIR`.
pub fn import_sxsch(content: &str, name: &str) -> Result<SxschImportResult, String> {
    if !is_sxsch_content(content) {
        return Err("不是有效的 SIMetrix/SIMPLIS (.sxsch / .sxcmp / .wxsch) 文件".into());
    }

    let mut symbols: HashMap<String, SymbolDef> = HashMap::new();
    let mut instances: Vec<SxInstance> = Vec::new();
    let mut wires: Vec<SxWire> = Vec::new();
    let mut sim_texts: Vec<String> = Vec::new();
    let mut module_name: Option<String> = None;

    let mut in_sym_lib = false;
    let mut cur_sym: Option<SymbolDef> = None;
    let mut in_top_symbol = false;
    let mut cur_inst: Option<SxInstance> = None;
    let mut in_wire_block = false;
    let mut cur_wire: Option<SxWire> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line == ".SymbolLibrary" {
            in_sym_lib = true;
            continue;
        }
        if line == ".EndSymbolLibrary" {
            in_sym_lib = false;
            continue;
        }
        if line == ".Symbol" {
            if in_sym_lib {
                cur_sym = Some(SymbolDef {
                    name: String::new(),
                    pins: Vec::new(),
                });
            } else {
                in_top_symbol = true;
            }
            continue;
        }
        if line == ".EndSymbol" {
            if let Some(mut s) = cur_sym.take() {
                s.pins.sort_by_key(|p| p.order);
                if !s.name.is_empty() {
                    symbols.insert(s.name.clone(), s);
                }
            }
            in_top_symbol = false;
            continue;
        }
        if in_top_symbol {
            if line.starts_with("Property ") {
                let kv = parse_kv(line);
                if kv.get("name").map(|s| s.eq_ignore_ascii_case("ModuleName")) == Some(true) {
                    if let Some(v) = kv.get("value") {
                        if !v.is_empty() {
                            module_name = Some(v.clone());
                        }
                    }
                }
            } else if line.starts_with("Attributes ") {
                let kv = parse_kv(line);
                if module_name.is_none() {
                    if let Some(d) = kv.get("description") {
                        if !d.is_empty() {
                            module_name = Some(d.clone());
                        }
                    }
                }
            }
            continue;
        }
        if let Some(ref mut sym) = cur_sym {
            if line.starts_with("Attributes ") {
                let kv = parse_kv(line);
                if let Some(n) = kv.get("name") {
                    sym.name = n.clone();
                }
            } else if line.starts_with("Pin ") {
                let kv = parse_kv(line);
                let order = kv.get("order").and_then(|v| v.parse().ok()).unwrap_or(sym.pins.len() + 1);
                let pname = kv.get("name").cloned().unwrap_or_else(|| format!("P{order}"));
                let x = kv.get("x").and_then(|v| v.parse().ok()).unwrap_or(0);
                let y = kv.get("y").and_then(|v| v.parse().ok()).unwrap_or(0);
                sym.pins.push(SymPin {
                    order,
                    _name: pname,
                    x,
                    y,
                });
            }
            continue;
        }

        if line == ".Instance" {
            cur_inst = Some(SxInstance {
                symbol: String::new(),
                x: 0,
                y: 0,
                orient: "N0".to_string(),
                props: HashMap::new(),
                netnames: BTreeMap::new(),
            });
            continue;
        }
        if line == ".EndInstance" {
            if let Some(inst) = cur_inst.take() {
                instances.push(inst);
            }
            continue;
        }
        if let Some(ref mut inst) = cur_inst {
            if line.starts_with("Attributes ") {
                let kv = parse_kv(line);
                if let Some(n) = kv.get("name") {
                    inst.symbol = n.clone();
                }
                if let Some(x) = kv.get("x").and_then(|v| v.parse().ok()) {
                    inst.x = x;
                }
                if let Some(y) = kv.get("y").and_then(|v| v.parse().ok()) {
                    inst.y = y;
                }
                if let Some(o) = kv.get("orient") {
                    inst.orient = o.clone();
                }
            } else if line.starts_with("Property ") {
                let kv = parse_kv(line);
                if let (Some(k), Some(v)) = (kv.get("name"), kv.get("value")) {
                    inst.props.insert(k.to_ascii_uppercase(), v.clone());
                }
            } else if line.starts_with("Netnames") {
                let kv = parse_kv(line);
                for (k, v) in kv {
                    if let Some(rest) = k.strip_prefix("pin") {
                        if let Ok(idx) = rest.parse::<usize>() {
                            inst.netnames.insert(idx, v);
                        }
                    }
                }
            }
            continue;
        }

        if line.starts_with("Wire ") {
            let kv = parse_kv(line);
            if let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                kv.get("x1").and_then(|v| v.parse().ok()),
                kv.get("y1").and_then(|v| v.parse().ok()),
                kv.get("x2").and_then(|v| v.parse().ok()),
                kv.get("y2").and_then(|v| v.parse().ok()),
            ) {
                wires.push(SxWire {
                    x1,
                    y1,
                    x2,
                    y2,
                    net: kv.get("net").cloned(),
                });
            }
            continue;
        }
        if line == ".Wire" {
            in_wire_block = true;
            cur_wire = None;
            continue;
        }
        if line == ".EndWire" {
            in_wire_block = false;
            if let Some(w) = cur_wire.take() {
                if !wires
                    .iter()
                    .any(|e| e.x1 == w.x1 && e.y1 == w.y1 && e.x2 == w.x2 && e.y2 == w.y2)
                {
                    wires.push(w);
                }
            }
            continue;
        }
        if in_wire_block {
            if line.starts_with("Attributes ") {
                let kv = parse_kv(line);
                if let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                    kv.get("x1").and_then(|v| v.parse().ok()),
                    kv.get("y1").and_then(|v| v.parse().ok()),
                    kv.get("x2").and_then(|v| v.parse().ok()),
                    kv.get("y2").and_then(|v| v.parse().ok()),
                ) {
                    cur_wire = Some(SxWire {
                        x1,
                        y1,
                        x2,
                        y2,
                        net: None,
                    });
                }
            } else if line.starts_with("Property ") {
                let kv = parse_kv(line);
                if kv.get("name").map(|s| s.eq_ignore_ascii_case("NetName")) == Some(true) {
                    if let Some(ref mut w) = cur_wire {
                        w.net = kv.get("value").cloned();
                    }
                }
            }
            continue;
        }

        if line.starts_with("Text ") {
            let kv = parse_kv(line);
            if let Some(v) = kv.get("value") {
                sim_texts.push(v.clone());
            }
        }
    }

    // ── Geometric Wire Union-Find for instances without pre-populated `Netnames` (e.g. .sxcmp) ──
    let mut pt_idx: HashMap<(i32, i32), usize> = HashMap::new();
    let mut pts: Vec<(i32, i32)> = Vec::new();
    let mut get_pt = |p: (i32, i32)| -> usize {
        if let Some(&id) = pt_idx.get(&p) {
            id
        } else {
            let id = pts.len();
            pts.push(p);
            pt_idx.insert(p, id);
            id
        }
    };

    for w in &wires {
        get_pt((w.x1, w.y1));
        get_pt((w.x2, w.y2));
    }
    let mut inst_pin_coords: Vec<Vec<(usize, (i32, i32))>> = Vec::with_capacity(instances.len());
    for inst in &instances {
        let mut list = Vec::new();
        if let Some(sym) = symbols.get(&inst.symbol) {
            for pin in &sym.pins {
                let p = transform_pin(inst.x, inst.y, &inst.orient, pin.x, pin.y);
                get_pt(p);
                list.push((pin.order, p));
            }
        } else {
            let p = (inst.x, inst.y);
            get_pt(p);
            list.push((1, p));
        }
        inst_pin_coords.push(list);
    }

    let mut uf = UnionFind::new(pts.len());
    for w in &wires {
        let a = pt_idx[&(w.x1, w.y1)];
        let b = pt_idx[&(w.x2, w.y2)];
        uf.union(a, b);
        // Connect T-junction points lying on orthogonal wire segments
        for (idx, &(px, py)) in pts.iter().enumerate() {
            if point_on_ortho_segment(px, py, w) {
                uf.union(a, idx);
            }
        }
    }

    // Assign named labels from `gnd`, `term`, `modport`, and wire NetName onto UF roots
    let mut root_name: HashMap<usize, String> = HashMap::new();
    let mut named_term_roots: HashMap<String, Vec<usize>> = HashMap::new();

    for (i, inst) in instances.iter().enumerate() {
        let sym_l = inst.symbol.to_ascii_lowercase();
        if sym_l == "gnd" {
            for &(_, p) in &inst_pin_coords[i] {
                let r = uf.find(pt_idx[&p]);
                root_name.insert(r, "gnd".to_string());
            }
        } else if sym_l == "term" || sym_l == "modport" {
            let raw_val = inst
                .props
                .get("VALUE")
                .or_else(|| inst.props.get("NETNAME"))
                .cloned()
                .unwrap_or_default();
            let nm = clean_net_name(&raw_val);
            for &(_, p) in &inst_pin_coords[i] {
                let r = uf.find(pt_idx[&p]);
                if nm == "gnd" {
                    root_name.insert(r, "gnd".to_string());
                } else {
                    named_term_roots.entry(nm.clone()).or_default().push(r);
                    root_name.entry(r).or_insert_with(|| nm.clone());
                }
            }
        }
    }
    // Same-name `term` / `modport` instances are electrically connected globally!
    for roots in named_term_roots.values() {
        if let Some(&first) = roots.first() {
            for &r in &roots[1..] {
                uf.union(first, r);
            }
        }
    }
    // Re-collect canonical root_name after global term merges
    let mut canon_root_name: HashMap<usize, String> = HashMap::new();
    for (r, nm) in &root_name {
        let cr = uf.find(*r);
        if nm == "gnd" {
            canon_root_name.insert(cr, "gnd".to_string());
        } else {
            canon_root_name.entry(cr).or_insert_with(|| nm.clone());
        }
    }
    for w in &wires {
        if let Some(ref wn) = w.net {
            let nm = clean_net_name(wn);
            let cr = uf.find(pt_idx[&(w.x1, w.y1)]);
            if nm == "gnd" {
                canon_root_name.insert(cr, "gnd".to_string());
            } else {
                canon_root_name.entry(cr).or_insert(nm);
            }
        }
    }
    let mut auto_net_counter = 1usize;
    let mut resolve_pin_net = |inst_idx: usize, order: usize| -> String {
        if let Some(explicit) = instances[inst_idx].netnames.get(&order) {
            let cleaned = clean_net_name(explicit);
            if !cleaned.is_empty() {
                return cleaned;
            }
        }
        if let Some(&(_, coord)) = inst_pin_coords[inst_idx].iter().find(|(o, _)| *o == order) {
            let cr = uf.find(pt_idx[&coord]);
            if let Some(nm) = canon_root_name.get(&cr) {
                return nm.clone();
            }
            let fresh = format!("n{auto_net_counter}");
            auto_net_counter += 1;
            canon_root_name.insert(cr, fresh.clone());
            return fresh;
        }
        "gnd".to_string()
    };

    // ── Handle InlineCurrentProbe (0V ammeter short): build net alias map ──
    let mut net_alias: HashMap<String, String> = HashMap::new();
    let mut probes: Vec<String> = Vec::new();
    for (i, inst) in instances.iter().enumerate() {
        let sym_l = inst.symbol.to_ascii_lowercase();
        if sym_l == "inlinecurrentprobe" {
            let n1 = resolve_pin_net(i, 1);
            let n2 = resolve_pin_net(i, 2);
            if n1 != n2 {
                // Prefer named non-numeric net over auto-generated nXX
                let keep_n1 = n1 == "gnd" || (!n1.starts_with('n') && n2.starts_with('n'));
                if keep_n1 {
                    net_alias.insert(n2, n1);
                } else {
                    net_alias.insert(n1, n2);
                }
            }
        } else if sym_l == "probev_new" {
            let n1 = resolve_pin_net(i, 1);
            if n1 != "gnd" {
                let p = format!("v({n1})");
                if !probes.contains(&p) {
                    probes.push(p);
                }
            }
        }
    }
    let canon_net = |raw: String, aliases: &HashMap<String, String>| -> String {
        let mut cur = raw;
        for _ in 0..8 {
            if let Some(next) = aliases.get(&cur) {
                if next == &cur {
                    break;
                }
                cur = next.clone();
            } else {
                break;
            }
        }
        cur
    };

    // Compute layout normalization bounds (scale SIMetrix 120u grid -> 24px grid)
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    for inst in &instances {
        let s = inst.symbol.to_ascii_lowercase();
        if matches!(s.as_str(), "gnd" | "term" | "probev_new" | "inlinecurrentprobe" | "periodic_op_v8" | "bode_probe2") {
            continue;
        }
        min_x = min_x.min(inst.x);
        min_y = min_y.min(inst.y);
    }
    if min_x == i32::MAX {
        min_x = 0;
        min_y = 0;
    }

    let mut elements: Vec<Element> = Vec::new();
    let mut layout: BTreeMap<String, ElementLayout> = BTreeMap::new();
    let mut used_ids: BTreeSet<String> = BTreeSet::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut signal_nets: BTreeSet<String> = BTreeSet::new();

    let mut alloc_id = |preferred: &str, prefix: &str| -> String {
        let base = preferred
            .trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect::<String>();
        let cand = if base.is_empty() {
            format!("{prefix}1")
        } else {
            base
        };
        if !used_ids.contains(&cand) {
            used_ids.insert(cand.clone());
            return cand;
        }
        let mut k = 2usize;
        while used_ids.contains(&format!("{cand}_{k}")) {
            k += 1;
        }
        let id = format!("{cand}_{k}");
        used_ids.insert(id.clone());
        id
    };

    for (i, inst) in instances.iter().enumerate() {
        let sym_l = inst.symbol.to_ascii_lowercase();
        let ref_prop = inst.props.get("REF").map(String::as_str).unwrap_or("");
        let val_prop = inst.props.get("VALUE").map(String::as_str).unwrap_or("");
        let (rot, flip_x) = orient_to_layout(&inst.orient);
        let lx = (((inst.x - min_x) as f64 / 6.0) / 16.0).round() * 16.0 + 48.0;
        let ly = (((inst.y - min_y) as f64 / 6.0) / 16.0).round() * 16.0 + 48.0;

        let mut pin = |ord: usize| canon_net(resolve_pin_net(i, ord), &net_alias);

        let maybe_el: Option<Element> = match sym_l.as_str() {
            "gnd" | "term" | "probev_new" | "inlinecurrentprobe" | "periodic_op_v8" | "bode_probe2" => {
                None
            }
            "modport" => {
                let net = canon_net(clean_net_name(val_prop), &net_alias);
                let id = alloc_id(&format!("PORT_{net}"), "PORT");
                let role = if rot == 180 { "out" } else { "in" };
                Some(Element::NetLabel {
                    id,
                    net,
                    role: role.to_string(),
                })
            }
            "res" => {
                let id = alloc_id(ref_prop, "R");
                let r = parse_si_number(val_prop).unwrap_or(1000.0).max(1e-6);
                Some(Element::Resistor {
                    id,
                    p: pin(1),
                    n: pin(2),
                    r: NumExpr::Number(r),
                })
            }
            "cap" => {
                let id = alloc_id(ref_prop, "C");
                let c = parse_si_number(val_prop).unwrap_or(1e-6).max(1e-15);
                let ic = extract_ic_from_value(val_prop).unwrap_or(0.0);
                Some(Element::Capacitor {
                    id,
                    p: pin(1),
                    n: pin(2),
                    c: NumExpr::Number(c),
                    esr: None,
                    esl: None,
                    ic,
                })
            }
            "ind" => {
                let id = alloc_id(ref_prop, "L");
                let l = parse_si_number(val_prop).unwrap_or(10e-6).max(1e-12);
                let ic = extract_ic_from_value(val_prop).unwrap_or(0.0);
                Some(Element::Inductor {
                    id,
                    p: pin(1),
                    n: pin(2),
                    l: NumExpr::Number(l),
                    dcr: None,
                    i_sat: None,
                    l_sat: None,
                    ic,
                })
            }
            "dio" => {
                let id = alloc_id(ref_prop, "D");
                let pv = inst
                    .props
                    .get("PARAM_VALUES")
                    .map(|s| parse_inline_kv_str(s))
                    .unwrap_or_default();
                let vf = pv
                    .get("USER_DIODE_FWD_VOLTAGE")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(0.45)
                    .max(0.0);
                let ron = pv
                    .get("USER_DIODE_FWD_RES")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(0.02)
                    .clamp(1e-5, 100.0);
                let roff = pv
                    .get("USER_DIODE_OFF_RESISTANCE")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(1e7)
                    .clamp(1e4, 1e11);
                Some(Element::Diode {
                    id,
                    anode: pin(1),
                    cathode: pin(2),
                    vf: NumExpr::Number(vf),
                    ron: NumExpr::Number(ron),
                    roff: NumExpr::Number(roff),
                })
            }
            "dc_source" => {
                let id = alloc_id(ref_prop, "V");
                let v = parse_si_number(val_prop).unwrap_or(0.0);
                Some(Element::Vsource {
                    id,
                    p: pin(1),
                    n: pin(2),
                    waveform: Waveform::Dc {
                        value: NumExpr::Number(v),
                    },
                })
            }
            "ac_source" => {
                let id = alloc_id(ref_prop, "VAC");
                Some(Element::Vsource {
                    id,
                    p: pin(1),
                    n: pin(2),
                    waveform: Waveform::Dc {
                        value: NumExpr::Number(0.0),
                    },
                })
            }
            "vwave_v2" => {
                let id = alloc_id(ref_prop, "V");
                let sv = inst
                    .props
                    .get("SIMPLIS_VALUE")
                    .map(|s| parse_inline_kv_str(s))
                    .unwrap_or_default();
                let v1 = sv.get("_V1").and_then(|s| parse_si_number(s)).unwrap_or(0.0);
                let v2 = sv.get("_V2").and_then(|s| parse_si_number(s)).unwrap_or(5.0);
                let freq = sv
                    .get("_FREQ")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(10_000.0)
                    .max(1.0);
                let period = 1.0 / freq;
                let delay = sv.get("_DELAY").and_then(|s| parse_si_number(s)).unwrap_or(0.0);
                let width = sv
                    .get("_PWIDTH")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or_else(|| {
                        let dr = sv
                            .get("_DRATIOX100")
                            .and_then(|s| parse_si_number(s))
                            .unwrap_or(50.0);
                        period * (dr / 100.0)
                    });
                let rise = sv
                    .get("_T_RISE")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(10e-9)
                    .max(1e-9);
                let fall = sv
                    .get("_T_FALL")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(10e-9)
                    .max(1e-9);
                Some(Element::Vsource {
                    id,
                    p: pin(1),
                    n: pin(2),
                    waveform: Waveform::Pulse {
                        v1,
                        v2,
                        delay,
                        rise,
                        fall,
                        width,
                        period: NumExpr::Number(period),
                    },
                })
            }
            "ipwl" => {
                let id = alloc_id(ref_prop, "I");
                let mut points: Vec<PwlPoint> = Vec::new();
                if let Some(sp) = inst.props.get("SPICE_PAIRS") {
                    let nums: Vec<f64> = sp
                        .split_whitespace()
                        .filter_map(parse_si_number)
                        .collect();
                    for chunk in nums.chunks_exact(2) {
                        points.push(PwlPoint {
                            x: chunk[0],
                            y: chunk[1],
                        });
                    }
                }
                if points.len() < 2 {
                    let kv = parse_inline_kv_str(val_prop);
                    let mut idx = 0usize;
                    while let (Some(xs), Some(ys)) =
                        (kv.get(&format!("X{idx}")), kv.get(&format!("Y{idx}")))
                    {
                        if let (Some(x), Some(y)) = (parse_si_number(xs), parse_si_number(ys)) {
                            points.push(PwlPoint { x, y });
                        }
                        idx += 1;
                    }
                }
                let wf = if points.len() >= 2 {
                    Waveform::Pwl {
                        points,
                        repeat: false,
                    }
                } else {
                    Waveform::Dc {
                        value: NumExpr::Number(0.0),
                    }
                };
                Some(Element::Isource {
                    id,
                    p: pin(1),
                    n: pin(2),
                    waveform: wf,
                })
            }
            "vccs" => {
                let id = alloc_id(ref_prop, "G");
                let g = parse_si_number(val_prop).unwrap_or(1e-3);
                Some(Element::Vccs {
                    id,
                    p: pin(1),
                    n: pin(2),
                    cp: pin(3),
                    cn: pin(4),
                    gain: NumExpr::Number(g),
                })
            }
            "vcvs" => {
                let id = alloc_id(ref_prop, "E");
                let g = parse_si_number(val_prop).unwrap_or(1.0);
                Some(Element::Vcvs {
                    id,
                    p: pin(1),
                    n: pin(2),
                    cp: pin(3),
                    cn: pin(4),
                    gain: NumExpr::Number(g),
                })
            }
            "opamp_param_v8" => {
                let id = alloc_id(ref_prop, "UAMP");
                let a0 = inst
                    .props
                    .get("A0")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(100_000.0);
                // Pin order in OPAMP_PARAM_V8: 1=inp, 2=inn, 3=vsp, 4=vsn, 5=out
                Some(Element::Vcvs {
                    id,
                    cp: pin(1),
                    cn: pin(2),
                    p: pin(5),
                    n: "gnd".to_string(),
                    gain: NumExpr::Number(a0),
                })
            }
            "simplis_prim_vcswitch" | "switch_hyst" => {
                let id = alloc_id(ref_prop, "S");
                let kv = parse_inline_kv_str(val_prop);
                let ron = inst
                    .props
                    .get("RON")
                    .or_else(|| kv.get("RON"))
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(0.01)
                    .max(1e-5);
                let roff = inst
                    .props
                    .get("ROFF")
                    .or_else(|| kv.get("ROFF"))
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(1e7)
                    .clamp(1e4, 1e11);
                let vth = inst
                    .props
                    .get("THRESHOLD")
                    .or_else(|| kv.get("THRESHOLD"))
                    .or_else(|| kv.get("VT"))
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(2.0);
                let ctrl = pin(3);
                signal_nets.insert(ctrl.clone());
                Some(Element::PwlSwitch {
                    id,
                    p: pin(1),
                    n: pin(2),
                    control: SwitchControl::Signal { signal: ctrl, vth },
                    on: OnOff {
                        r: NumExpr::Number(ron),
                    },
                    off: OnOff {
                        r: NumExpr::Number(roff),
                    },
                    t_rise: None,
                    t_fall: None,
                    c_oss: None,
                })
            }
            "simplis_digi1_comp_y" => {
                let id = alloc_id(ref_prop, "CMP");
                let out = pin(1);
                let inp = pin(4);
                let inn = pin(5);
                let voh = inst
                    .props
                    .get("VOH")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(5.0);
                let vol = inst
                    .props
                    .get("VOL")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(0.0);
                let hyst = inst
                    .props
                    .get("HYSTWD")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(0.0);
                signal_nets.insert(out.clone());
                Some(Element::Comparator {
                    id,
                    out,
                    inp,
                    inn,
                    voh,
                    vol,
                    hyst,
                })
            }
            "simplis_digi1_srlatch_1_none_y" => {
                let id = alloc_id(ref_prop, "SR");
                let out = pin(1);
                let out_bar = pin(2);
                let set = pin(4);
                let reset = pin(5);
                let vth = inst
                    .props
                    .get("TH")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(2.5);
                let voh = inst
                    .props
                    .get("VOH")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(5.0);
                let vol = inst
                    .props
                    .get("VOL")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(0.0);
                let init_high = inst
                    .props
                    .get("IC")
                    .and_then(|s| parse_si_number(s))
                    .map(|v| v > 0.5)
                    .unwrap_or(false);
                signal_nets.insert(out.clone());
                signal_nets.insert(out_bar.clone());
                Some(Element::SrLatch {
                    id,
                    out,
                    out_bar: Some(out_bar),
                    set,
                    reset,
                    vth,
                    voh,
                    vol,
                    init_high,
                })
            }
            "simplis_digi1_buf_y" => {
                let id = alloc_id(ref_prop, "BUF");
                let out = pin(1);
                let in1 = pin(4);
                let vth = inst
                    .props
                    .get("TH")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(2.5);
                let voh = inst
                    .props
                    .get("VOH")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(5.0);
                let vol = inst
                    .props
                    .get("VOL")
                    .and_then(|s| parse_si_number(s))
                    .unwrap_or(0.0);
                signal_nets.insert(out.clone());
                Some(Element::And {
                    id,
                    out,
                    ins: vec![in1.clone(), in1],
                    vth,
                    voh,
                    vol,
                })
            }
            other => {
                warnings.push(format!(
                    "SIMetrix 元件 `{}` (REF={}) 暂无原生映射，已跳过。",
                    other,
                    if ref_prop.is_empty() { "?" } else { ref_prop }
                ));
                None
            }
        };

        if let Some(el) = maybe_el {
            let eid = match &el {
                Element::Resistor { id, .. }
                | Element::Capacitor { id, .. }
                | Element::Inductor { id, .. }
                | Element::Vsource { id, .. }
                | Element::Isource { id, .. }
                | Element::Diode { id, .. }
                | Element::PwlSwitch { id, .. }
                | Element::Vcvs { id, .. }
                | Element::Vccs { id, .. }
                | Element::Comparator { id, .. }
                | Element::SrLatch { id, .. }
                | Element::And { id, .. }
                | Element::NetLabel { id, .. } => id.clone(),
                _ => String::new(),
            };
            if !eid.is_empty() {
                layout.insert(
                    eid,
                    ElementLayout {
                        x: Some(lx),
                        y: Some(ly),
                        rot,
                        flip_x,
                        flip_y: false,
                    },
                );
            }
            elements.push(el);
        }
    }

    if elements.is_empty() {
        return Err("未能从该 SIMetrix/SIMPLIS 文件解析出任何有效元件".into());
    }

    // Parse `.tran <tEnd> <tStart>` from embedded `.simulator SIMPLIS` text
    let mut t_end = 500e-6_f64;
    let mut t_start = 0.0_f64;
    for txt in &sim_texts {
        for l in txt.lines() {
            let lt = l.trim();
            if lt.to_ascii_lowercase().starts_with(".tran ") {
                let toks: Vec<&str> = lt.split_whitespace().collect();
                if let Some(v) = toks.get(1).and_then(|s| parse_si_number(s)) {
                    if v > 0.0 {
                        t_end = v;
                    }
                }
                if let Some(v) = toks.get(2).and_then(|s| parse_si_number(s)) {
                    if v >= 0.0 && v < t_end {
                        t_start = v;
                    }
                }
            }
        }
    }

    // Collect electrical nodes vs pure control signals
    let mut elec_nodes: BTreeSet<String> = BTreeSet::new();
    elec_nodes.insert("gnd".to_string());
    let mut all_signals: BTreeSet<String> = BTreeSet::new();

    for el in &elements {
        match el {
            Element::Resistor { p, n, .. }
            | Element::Capacitor { p, n, .. }
            | Element::Inductor { p, n, .. }
            | Element::Vsource { p, n, .. }
            | Element::Isource { p, n, .. }
            | Element::PwlSwitch { p, n, .. } => {
                elec_nodes.insert(p.clone());
                elec_nodes.insert(n.clone());
                if let Element::PwlSwitch {
                    control: SwitchControl::Signal { signal, .. },
                    ..
                } = el
                {
                    all_signals.insert(signal.clone());
                }
            }
            Element::Diode { anode, cathode, .. } => {
                elec_nodes.insert(anode.clone());
                elec_nodes.insert(cathode.clone());
            }
            Element::Vcvs { p, n, cp, cn, .. } | Element::Vccs { p, n, cp, cn, .. } => {
                elec_nodes.insert(p.clone());
                elec_nodes.insert(n.clone());
                elec_nodes.insert(cp.clone());
                elec_nodes.insert(cn.clone());
            }
            Element::Comparator { out, inp, inn, .. } => {
                all_signals.insert(out.clone());
                all_signals.insert(inp.clone());
                all_signals.insert(inn.clone());
            }
            Element::SrLatch {
                out,
                out_bar,
                set,
                reset,
                ..
            } => {
                all_signals.insert(out.clone());
                if let Some(ob) = out_bar {
                    all_signals.insert(ob.clone());
                }
                all_signals.insert(set.clone());
                all_signals.insert(reset.clone());
            }
            Element::And { out, ins, .. } => {
                all_signals.insert(out.clone());
                for s in ins {
                    all_signals.insert(s.clone());
                }
            }
            Element::NetLabel { net, .. } => {
                if !all_signals.contains(net) {
                    elec_nodes.insert(net.clone());
                }
            }
            _ => {}
        }
    }
    // Remove electrical nodes from `signals` so nodes and signals remain cleanly partitioned
    for n in &elec_nodes {
        all_signals.remove(n);
    }
    for s in signal_nets {
        if !elec_nodes.contains(&s) {
            all_signals.insert(s);
        }
    }

    if probes.is_empty() {
        if elec_nodes.contains("vout") {
            probes.push("v(vout)".into());
        }
        if let Some(ind) = elements.iter().find_map(|e| match e {
            Element::Inductor { id, .. } => Some(id.clone()),
            _ => None,
        }) {
            probes.push(format!("i({ind})"));
        }
    }

    // Auto-regularize redundant parallel ideal capacitors (e.g. C20..C24 across Vin in SIMPLIS schematics)
    // by adding a realistic 1 mΩ ESR so MNA has zero capacitor-loop singularity (IR-E007).
    let mut cap_reg_ids: Vec<String> = Vec::new();
    {
        let mut node_to_idx: HashMap<String, usize> = HashMap::new();
        let mut get_n = |s: &str| -> usize {
            if let Some(&id) = node_to_idx.get(s) {
                id
            } else {
                let id = node_to_idx.len();
                node_to_idx.insert(s.to_string(), id);
                id
            }
        };
        for el in &elements {
            match el {
                Element::Vsource { p, n, .. } | Element::Capacitor { p, n, .. } => {
                    get_n(p);
                    get_n(n);
                }
                _ => {}
            }
        }
        let mut cv_uf = UnionFind::new(node_to_idx.len().max(1));
        // Voltage sources form the base spanning tree first
        for el in &elements {
            if let Element::Vsource { p, n, .. } = el {
                let a = node_to_idx[p];
                let b = node_to_idx[n];
                cv_uf.union(a, b);
            }
        }
        for el in &mut elements {
            if let Element::Capacitor {
                id,
                p,
                n,
                esr,
                esl,
                ..
            } = el
            {
                if esr.is_none() && esl.is_none() {
                    let a = node_to_idx[p];
                    let b = node_to_idx[n];
                    if cv_uf.find(a) == cv_uf.find(b) {
                        *esr = Some(NumExpr::Number(1e-3));
                        cap_reg_ids.push(id.clone());
                    } else {
                        cv_uf.union(a, b);
                    }
                }
            }
        }
    }
    if !cap_reg_ids.is_empty() {
        warnings.push(format!(
            "已为并联理想电容 {} 自动补充 1 mΩ 寄生 ESR，以消除理想电容/电压源回路奇异 (IR-E007)。",
            cap_reg_ids.join(", ")
        ));
    }

    let ir = CircuitIR {
        schema_version: "0.1.0".to_string(),
        meta: Meta {
            name: module_name.unwrap_or_else(|| name.to_string()),
            description: format!("Imported from SIMetrix/SIMPLIS ({name})"),
            tags: vec!["imported".into(), "sxsch".into()],
        },
        parameters: BTreeMap::new(),
        nodes: elec_nodes.into_iter().collect(),
        ground: "gnd".to_string(),
        signals: all_signals.into_iter().collect(),
        elements,
        analyses: vec![Analysis::Transient(TransientAnalysis {
            id: "tran".into(),
            t_start,
            t_end,
            h_init: 1e-9,
            h_min: 1e-12,
            h_max: (t_end / 4000.0).clamp(1e-9, 100e-9),
            metrics_window_cycles: 5,
            probes,
        })],
        layout,
        wire_offsets: BTreeMap::new(),
        groups: Vec::new(),
    };

    Ok(SxschImportResult {
        circuit: ir,
        warnings,
    })
}

const SXSCH_MINIMAL_SYMBOL_LIBRARY: &str = r#".SymbolLibrary
.Symbol
Attributes format=1.0 revision=8 name="res" description="Resistor" catalog="Passives" track=1
Segment x1=0 y1=90 x2=0 y2=0
Segment x1=-36 y1=90 x2=36 y2=90
Segment x1=-36 y1=270 x2=-36 y2=90
Segment x1=36 y1=90 x2=36 y2=270
Segment x1=36 y1=270 x2=-36 y2=270
Segment x1=0 y1=270 x2=0 y2=360
Pin name="N" order=2 x=0 y=360 visible=0
Pin name="P" order=1 x=0 y=0 visible=0
Property name="MODEL" value="R" visible=0
Property name="REF" value="R?" visible=1
Property name="VALUE" value="1K" visible=1
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="cap" description="Capacitor" catalog="Passives" track=1
Segment x1=0 y1=72 x2=0 y2=0
Segment x1=-72 y1=72 x2=72 y2=72
Segment x1=-72 y1=168 x2=72 y2=168
Segment x1=0 y1=168 x2=0 y2=240
Pin name="N" order=2 x=0 y=240 visible=0
Pin name="P" order=1 x=0 y=0 visible=0
Property name="MODEL" value="C" visible=0
Property name="REF" value="C?" visible=1
Property name="VALUE" value="1u" visible=1
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="ind" description="Inductor" catalog="Passives" track=1
Arc l=120 t=-60 r=240 b=60 x1=240 y1=0 x2=120 y2=0
Arc l=240 t=-60 r=360 b=60 x1=360 y1=0 x2=240 y2=0
Segment x1=0 y1=0 x2=120 y2=0
Segment x1=360 y1=0 x2=480 y2=0
Pin name="N" order=2 x=480 y=0 visible=0
Pin name="P" order=1 x=0 y=0 visible=0
Property name="MODEL" value="L" visible=0
Property name="REF" value="L?" visible=1
Property name="VALUE" value="10u" visible=1
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="dio" description="Diode" catalog="Semiconductors;Diodes" track=1
Segment x1=0 y1=0 x2=0 y2=84
Segment x1=-84 y1=84 x2=84 y2=84
Segment x1=-84 y1=84 x2=0 y2=156
Segment x1=84 y1=84 x2=0 y2=156
Segment x1=-84 y1=156 x2=84 y2=156
Segment x1=0 y1=240 x2=0 y2=156
Pin name="N" order=2 x=0 y=240 visible=0
Pin name="P" order=1 x=0 y=0 visible=0
Property name="MODEL" value="D" visible=0
Property name="REF" value="D?" visible=1
Property name="VALUE" value="D_IDEAL" visible=1
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="dc_source" description="DC Voltage Source" catalog="Sources" track=1
Segment x1=0 y1=0 x2=0 y2=168
Segment x1=-120 y1=168 x2=120 y2=168
Segment x1=-48 y1=216 x2=48 y2=216
Segment x1=-120 y1=264 x2=120 y2=264
Segment x1=-48 y1=312 x2=48 y2=312
Segment x1=0 y1=312 x2=0 y2=480
Pin name="N" order=2 x=0 y=480 visible=0
Pin name="P" order=1 x=0 y=0 visible=0
Property name="MODEL" value="V" visible=0
Property name="REF" value="V?" visible=1
Property name="VALUE" value="5" visible=1
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="simplis_prim_vcswitch" description="SIMPLIS VC Switch" catalog="Switches" track=1
Segment x1=0 y1=0 x2=0 y2=120
Segment x1=0 y1=240 x2=0 y2=360
Segment x1=-120 y1=120 x2=-240 y2=120
Segment x1=-120 y1=240 x2=-240 y2=240
Segment x1=0 y1=120 x2=60 y2=240
Pin name="P" order=1 x=0 y=0 visible=0
Pin name="N" order=2 x=0 y=360 visible=0
Pin name="CP" order=3 x=-240 y=120 visible=0
Pin name="CN" order=4 x=-240 y=240 visible=0
Property name="MODEL" value="S" visible=0
Property name="REF" value="S?" visible=1
Property name="VALUE" value="ROFF=1Meg RON=10m THRESHOLD=0.5 HYSTWD=10m IC='OPEN' LOGIC='POS'" visible=0
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="gnd" description="Ground" catalog="Connections;Terminals" track=1
Segment x1=0 y1=0 x2=0 y2=120
Segment x1=-120 y1=120 x2=120 y2=120
Segment x1=-72 y1=156 x2=72 y2=156
Segment x1=-24 y1=192 x2=24 y2=192
Pin name="GND" order=1 x=0 y=0 visible=0
Property name="VALUE" value="0" visible=0
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="term" description="Terminal" catalog="Connections;Terminals" track=1
Segment x1=0 y1=0 x2=120 y2=0
Segment x1=120 y1=-60 x2=240 y2=-60
Segment x1=120 y1=-60 x2=120 y2=60
Segment x1=240 y1=-60 x2=240 y2=60
Segment x1=120 y1=60 x2=240 y2=60
Pin name="A" order=1 x=0 y=0 visible=0
Property name="VALUE" value="NET" visible=1
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="modport" description="Module Port" catalog="Connections;Terminals" track=1
Segment x1=0 y1=0 x2=120 y2=0
Segment x1=120 y1=-36 x2=300 y2=-36
Segment x1=120 y1=-36 x2=120 y2=36
Segment x1=300 y1=-36 x2=300 y2=36
Segment x1=120 y1=36 x2=300 y2=36
Pin name="A" order=1 x=0 y=0 visible=0
Property name="scterm" value="1" visible=0
Property name="VALUE" value="PORT" visible=1
.EndSymbol
.EndSymbolLibrary
"#;

fn sx_num(e: &NumExpr, ir: &CircuitIR) -> f64 {
    match e {
        NumExpr::Number(v) => *v,
        NumExpr::Param(p) => ir
            .parameters
            .get(p.trim_start_matches('$'))
            .copied()
            .unwrap_or(0.0),
    }
}

fn sx_net(n: &str, gnd: &str) -> String {
    if n == gnd || n.eq_ignore_ascii_case("gnd") || n == "0" {
        "0".to_string()
    } else {
        format!("#{}", n.to_ascii_uppercase())
    }
}

/// Export `CircuitIR` into a SIMetrix / SIMPLIS `.sxsch`, `.sxcmp`, or `.wxsch` schematic file.
pub fn export_sxsch(ir: &CircuitIR, format: &str) -> ExportedNetlist {
    let ext = match format.trim().to_ascii_lowercase().as_str() {
        "sxcmp" | "sxsmp" => "sxcmp",
        "wxsch" => "wxsch",
        _ => "sxsch",
    };
    let base_name = if ir.meta.name.trim().is_empty() {
        "velopwl_circuit".to_string()
    } else {
        ir.meta.name.clone()
    };
    let gnd = &ir.ground;
    let mut warnings = Vec::new();
    let mut out = String::new();

    out.push_str("SIMetrixFile type=schematic format=1.0 revision=8\n");
    out.push_str(".Component\n");

    // For `.sxcmp` component files, emit the top-level module `.Symbol` header with external pins
    if ext == "sxcmp" {
        let mut ext_ports: Vec<String> = ir
            .elements
            .iter()
            .filter_map(|e| match e {
                Element::NetLabel { net, .. } if net != gnd => Some(net.to_ascii_uppercase()),
                _ => None,
            })
            .collect();
        if ext_ports.is_empty() {
            for n in &ir.nodes {
                if n != gnd && (n == "vin" || n == "vout" || n == "vref" || n == "sw") {
                    ext_ports.push(n.to_ascii_uppercase());
                }
            }
        }
        ext_ports.sort();
        ext_ports.dedup();
        let h = ((ext_ports.len().max(2) as i32) + 1) * 360;
        out.push_str(".Symbol\n");
        out.push_str(&format!(
            "Attributes name=\"component\" description=\"{base_name}\" track=1\n"
        ));
        out.push_str(&format!("Segment x1=120 y1=120 x2=1800 y2=120\n"));
        out.push_str(&format!("Segment x1=120 y1=120 x2=120 y2={h}\n"));
        out.push_str(&format!("Segment x1=1800 y1=120 x2=1800 y2={h}\n"));
        out.push_str(&format!("Segment x1=120 y1={h} x2=1800 y2={h}\n"));
        for (idx, p) in ext_ports.iter().enumerate() {
            let py = 360 + (idx as i32) * 360;
            out.push_str(&format!(
                "Pin name=\"{p}\" order={} x=0 y={py} visible=1 xlabel=180 ylabel=-36 align=LeftBase\n",
                idx + 1
            ));
        }
        out.push_str("Property name=\"MODEL\" value=\"X\" visible=0\n");
        out.push_str("Property name=\"SIMULATOR\" value=\"Simplis\" visible=0\n");
        out.push_str(&format!(
            "Property name=\"ModuleName\" value=\"{base_name}\" visible=0\n"
        ));
        out.push_str(".EndSymbol\n");
    }

    out.push_str(".Schematic\n");
    out.push_str(SXSCH_MINIMAL_SYMBOL_LIBRARY);

    let snap120 = |v: f64| -> i32 { ((v / 120.0).round() as i32) * 120 };
    let emit_term_or_gnd = |buf: &mut String, x: i32, y: i32, net: &str| {
        if net == gnd || net == "0" {
            buf.push_str(&format!(
                ".Instance\nAttributes type=symbol name=\"gnd\" x={x} y={y} orient=N0\nProperty name=\"VALUE\" value=\"0\" visible=0\nNetnames pin1=\"0\"\n.EndInstance\n"
            ));
        } else {
            let label = net.to_ascii_uppercase();
            let snet = sx_net(net, gnd);
            buf.push_str(&format!(
                ".Instance\nAttributes type=symbol name=\"term\" x={x} y={y} orient=N0\nProperty name=\"VALUE\" value=\"{label}\" visible=1\nNetnames pin1=\"{snet}\"\n.EndInstance\n"
            ));
        }
    };

    let mut auto_x = 600_i32;
    let auto_y = 1200_i32;

    for el in &ir.elements {
        let eid = match el {
            Element::Resistor { id, .. }
            | Element::Capacitor { id, .. }
            | Element::Inductor { id, .. }
            | Element::Vsource { id, .. }
            | Element::Isource { id, .. }
            | Element::Diode { id, .. }
            | Element::PwlSwitch { id, .. }
            | Element::NetLabel { id, .. } => id.as_str(),
            _ => "",
        };
        let lay = if !eid.is_empty() {
            ir.layout.get(eid)
        } else {
            None
        };
        let x = lay
            .and_then(|l| l.x)
            .map(|v| snap120(v * 6.0))
            .unwrap_or(auto_x);
        let y = lay
            .and_then(|l| l.y)
            .map(|v| snap120(v * 6.0))
            .unwrap_or(auto_y);
        auto_x += 960;

        match el {
            Element::Resistor { id, p, n, r } => {
                let rv = sx_num(r, ir);
                let sp = sx_net(p, gnd);
                let sn = sx_net(n, gnd);
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"res\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"R\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{rv}\" visible=1\nNetnames pin1=\"{sp}\" pin2=\"{sn}\"\n.EndInstance\n"
                ));
                emit_term_or_gnd(&mut out, x, y, p);
                emit_term_or_gnd(&mut out, x, y + 360, n);
            }
            Element::Capacitor { id, p, n, c, ic, .. } => {
                let cv = sx_num(c, ir);
                let sp = sx_net(p, gnd);
                let sn = sx_net(n, gnd);
                let val_str = if ic.abs() > 0.0 {
                    format!("{cv} IC={ic}")
                } else {
                    format!("{cv}")
                };
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"cap\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"C\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{val_str}\" visible=1\nNetnames pin1=\"{sp}\" pin2=\"{sn}\"\n.EndInstance\n"
                ));
                emit_term_or_gnd(&mut out, x, y, p);
                emit_term_or_gnd(&mut out, x, y + 240, n);
            }
            Element::Inductor { id, p, n, l, ic, .. } => {
                let lv = sx_num(l, ir);
                let sp = sx_net(p, gnd);
                let sn = sx_net(n, gnd);
                let val_str = if ic.abs() > 0.0 {
                    format!("{lv} IC={ic}")
                } else {
                    format!("{lv}")
                };
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"ind\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"L\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{val_str}\" visible=1\nNetnames pin1=\"{sp}\" pin2=\"{sn}\"\n.EndInstance\n"
                ));
                emit_term_or_gnd(&mut out, x, y, p);
                emit_term_or_gnd(&mut out, x + 480, y, n);
            }
            Element::Diode {
                id,
                anode,
                cathode,
                vf,
                ron,
                roff,
            } => {
                let sa = sx_net(anode, gnd);
                let sc = sx_net(cathode, gnd);
                let vfv = sx_num(vf, ir);
                let ronv = sx_num(ron, ir);
                let roffv = sx_num(roff, ir);
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"dio\" x={x} y={y} orient=N180\nProperty name=\"MODEL\" value=\"D\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"PARAM_VALUES\" value=\"USER_DIODE_FWD_VOLTAGE={vfv} USER_DIODE_FWD_RES={ronv} USER_DIODE_OFF_RESISTANCE={roffv}\" visible=0\nNetnames pin1=\"{sa}\" pin2=\"{sc}\"\n.EndInstance\n"
                ));
                emit_term_or_gnd(&mut out, x, y, anode);
                emit_term_or_gnd(&mut out, x, y - 240, cathode);
            }
            Element::Vsource { id, p, n, waveform } => {
                let v = match waveform {
                    Waveform::Dc { value } => sx_num(value, ir),
                    _ => 0.0,
                };
                let sp = sx_net(p, gnd);
                let sn = sx_net(n, gnd);
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"dc_source\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"V\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{v}\" visible=1\nNetnames pin1=\"{sp}\" pin2=\"{sn}\"\n.EndInstance\n"
                ));
                emit_term_or_gnd(&mut out, x, y, p);
                emit_term_or_gnd(&mut out, x, y + 480, n);
            }
            Element::PwlSwitch {
                id,
                p,
                n,
                control,
                on,
                off,
                ..
            } => {
                let sp = sx_net(p, gnd);
                let sn = sx_net(n, gnd);
                let ron = sx_num(&on.r, ir);
                let roff = sx_num(&off.r, ir);
                let (ctrl_net, vth) = match control {
                    SwitchControl::Signal { signal, vth } => (sx_net(signal, gnd), *vth),
                    SwitchControl::Clock { .. } => (format!("#CLK_{id}"), 0.5),
                };
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"simplis_prim_vcswitch\" x={x} y={y} orient=N0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"RON\" value=\"{ron}\" visible=0\nProperty name=\"ROFF\" value=\"{roff}\" visible=0\nProperty name=\"THRESHOLD\" value=\"{vth}\" visible=0\nProperty name=\"VALUE\" value=\"ROFF={roff} RON={ron} THRESHOLD={vth} HYSTWD=10m IC='OPEN' LOGIC='POS'\" visible=0\nNetnames pin1=\"{sp}\" pin2=\"{sn}\" pin3=\"{ctrl_net}\" pin4=\"0\"\n.EndInstance\n"
                ));
                emit_term_or_gnd(&mut out, x, y, p);
                emit_term_or_gnd(&mut out, x, y + 360, n);
            }
            Element::NetLabel { net, .. } => {
                let sym = if ext == "sxcmp" { "modport" } else { "term" };
                let snet = sx_net(net, gnd);
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"{sym}\" x={x} y={y} orient=N0\nProperty name=\"VALUE\" value=\"{}\" visible=1\nNetnames pin1=\"{snet}\"\n.EndInstance\n",
                    net.to_ascii_uppercase()
                ));
            }
            other => {
                warnings.push(format!(
                    "已跳过非基础功率元件 {:?}（建议在 SIMetrix/SIMPLIS 中补充对应行为块或通过 SPICE 网表查看）。",
                    std::mem::discriminant(other)
                ));
            }
        }
    }

    let t_end = ir
        .analyses
        .first()
        .map(|a| match a {
            Analysis::Transient(ta) => ta.t_end,
            _ => 500e-6,
        })
        .unwrap_or(500e-6);
    out.push_str(&format!(
        "Text value=\".simulator SIMPLIS\\n.tran {t_end} 0\\n.simulator DEFAULT\\n\" x=600 y=2400\n"
    ));
    out.push_str("SimulatorMode value=\"Simplis\"\n");
    out.push_str(".EndSchematic\n");
    out.push_str(".EndComponent\n");

    warnings.sort();
    warnings.dedup();

    ExportedNetlist {
        format: ext.to_string(),
        filename: format!("{base_name}.{ext}"),
        content: out,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_export_and_reimport_sxsch_and_sxcmp() {
        let raw = include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json");
        let ir: CircuitIR = serde_json::from_str(raw).unwrap();

        let sx = export_sxsch(&ir, "sxsch");
        assert!(sx.filename.ends_with(".sxsch"));
        assert!(sx.content.starts_with("SIMetrixFile type=schematic"));
        let re = import_sxsch(&sx.content, "reimported").expect("re-import sxsch");
        assert!(re.circuit.elements.len() >= 5);

        let cmp = export_sxsch(&ir, "sxcmp");
        assert!(cmp.filename.ends_with(".sxcmp"));
        assert!(cmp.content.contains("ModuleName"));
        let re_cmp = import_sxsch(&cmp.content, "reimported_cmp").expect("re-import sxcmp");
        assert!(re_cmp.circuit.elements.len() >= 5);
    }

    #[test]
    fn imports_real_user_sxsch_and_sxcmp_if_present() {
        let samples = [
            r"C:\Users\Rosemary\Downloads\BUCK_510K_NOEA.sxsch",
            r"D:\funproject\buck_analyze\samples\BUCK_510K_5.sxsch",
            r"D:\FourPhaseBuck_analog_mixed_evidence\321460f\cold\type3_rc.sxcmp",
        ];
        for path in samples {
            if let Ok(txt) = std::fs::read_to_string(path) {
                let res = import_sxsch(&txt, path).unwrap_or_else(|e| panic!("failed {path}: {e}"));
                assert!(
                    res.circuit.elements.len() >= 5,
                    "{path} parsed too few elements: {}",
                    res.circuit.elements.len()
                );
                let diags = velopwl_ir::validate(&res.circuit);
                let errs: Vec<_> = diags
                    .iter()
                    .filter(|d| matches!(d.severity, velopwl_ir::Severity::Error))
                    .collect();
                eprintln!(
                    "[sxsch sample] {} -> {} elements, {} nodes, {} signals, {} errors, {} warnings: {:?}",
                    path,
                    res.circuit.elements.len(),
                    res.circuit.nodes.len(),
                    res.circuit.signals.len(),
                    errs.len(),
                    res.warnings.len(),
                    errs.iter().map(|d| (&d.code, &d.message)).collect::<Vec<_>>()
                );
            }
        }
    }
}
