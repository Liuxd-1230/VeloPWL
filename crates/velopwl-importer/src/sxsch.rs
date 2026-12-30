//! SIMetrix / SIMPLIS `.sxsch`, `.sxcmp` (`.sxsmp`), and `.wxsch` bidirectional importer & exporter.

use crate::export::ExportedNetlist;
use crate::si::parse_spice_number;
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
    parse_spice_number(tok)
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

    // Pre-scan for VeloPWL lossless round-trip metadata (exported synthetic VCLK_* & COMP RC blocks)
    // Verify private metadata against standard SIMPLIS_VALUE first so external edits ALWAYS win (#22)!
    let mut restored_clocks: HashMap<String, (f64, f64, f64)> = HashMap::new();
    let mut absorbed_comp_rc_refs: BTreeSet<String> = BTreeSet::new();
    let mut skip_vclk_refs: BTreeSet<String> = BTreeSet::new();
    for inst in &instances {
        if let Some(clk_meta) = inst.props.get("VELOPWL_CLK") {
            let parts: Vec<&str> = clk_meta.split('|').collect();
            if parts.len() >= 4 {
                if let (Ok(f), Ok(d), Ok(ph)) = (
                    parts[1].parse::<f64>(),
                    parts[2].parse::<f64>(),
                    parts[3].parse::<f64>(),
                ) {
                    // Compare standard SIMPLIS_VALUE against VELOPWL_CLK metadata
                    let sv = inst
                        .props
                        .get("SIMPLIS_VALUE")
                        .map(|s| parse_inline_kv_str(s))
                        .unwrap_or_default();
                    let std_freq = sv.get("_FREQ").and_then(|s| parse_si_number(s));
                    let std_per = std_freq.filter(|&x| x > 0.0).map(|x| 1.0 / x);
                    let std_duty = sv
                        .get("_PWIDTH")
                        .and_then(|s| parse_si_number(s))
                        .zip(std_per)
                        .map(|(pw, per)| pw / per)
                        .or_else(|| {
                            sv.get("_DRATIOX100")
                                .and_then(|s| parse_si_number(s))
                                .map(|dr| dr / 100.0)
                        });
                    let freq_matches = std_freq.map_or(true, |sf| (sf - f).abs() <= f.abs().max(1.0) * 1e-3);
                    let duty_matches = std_duty.map_or(true, |sd| (sd - d).abs() <= 2e-3);
                    if freq_matches && duty_matches {
                        restored_clocks.insert(parts[0].to_string(), (f, d, ph));
                        if let Some(r) = inst.props.get("REF") {
                            skip_vclk_refs.insert(r.clone());
                        }
                    } else {
                        let ref_name = inst.props.get("REF").map(String::as_str).unwrap_or("VCLK");
                        warnings.push(format!(
                            "检测到 {ref_name} 的标准 SIMPLIS_VALUE 已被外部修改，已忽略旧私有属性 VELOPWL_CLK 并采用修改后的脉冲源参数。"
                        ));
                    }
                }
            }
        }
        if let Some(comp_meta) = inst.props.get("VELOPWL_COMP") {
            if let Some(cid) = comp_meta.split('|').next() {
                for suffix in ["_R1", "_R2", "_R3", "_C1", "_C2", "_C3"] {
                    absorbed_comp_rc_refs.insert(format!("{cid}{suffix}"));
                }
            }
        }
    }

    for (i, inst) in instances.iter().enumerate() {
        let sym_l = inst.symbol.to_ascii_lowercase();
        let ref_prop = inst.props.get("REF").map(String::as_str).unwrap_or("");
        if absorbed_comp_rc_refs.contains(ref_prop) || skip_vclk_refs.contains(ref_prop) {
            continue;
        }
        let val_prop = inst.props.get("VALUE").map(String::as_str).unwrap_or("");
        let (rot, flip_x) = orient_to_layout(&inst.orient);
        let lx = (((inst.x - min_x) as f64 / 6.0) / 16.0).round() * 16.0 + 48.0;
        let ly = (((inst.y - min_y) as f64 / 6.0) / 16.0).round() * 16.0 + 48.0;

        let mut pin = |ord: usize| canon_net(resolve_pin_net(i, ord), &net_alias);

        let maybe_el: Option<Element> = match sym_l.as_str() {
            "gnd" | "term" | "probev_new" | "inlinecurrentprobe" | "periodic_op_v8" => {
                None
            }
            "bode_probe2" => {
                let id = alloc_id(ref_prop, "BP");
                let num = pin(1);
                let den = pin(2);
                let source = inst
                    .props
                    .get("VELOPWL_SOURCE")
                    .cloned()
                    .filter(|s| !s.trim().is_empty());
                Some(Element::BodeProbe {
                    id,
                    num,
                    den,
                    source,
                })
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
                let esr = inst
                    .props
                    .get("VELOPWL_ESR")
                    .and_then(|s| parse_si_number(s))
                    .map(NumExpr::Number);
                let esl = inst
                    .props
                    .get("VELOPWL_ESL")
                    .and_then(|s| parse_si_number(s))
                    .map(NumExpr::Number);
                Some(Element::Capacitor {
                    id,
                    p: pin(1),
                    n: pin(2),
                    c: NumExpr::Number(c),
                    esr,
                    esl,
                    ic,
                })
            }
            "ind" => {
                let id = alloc_id(ref_prop, "L");
                let l = parse_si_number(val_prop).unwrap_or(10e-6).max(1e-12);
                let ic = extract_ic_from_value(val_prop).unwrap_or(0.0);
                let dcr = inst
                    .props
                    .get("VELOPWL_DCR")
                    .and_then(|s| parse_si_number(s))
                    .map(NumExpr::Number);
                Some(Element::Inductor {
                    id,
                    p: pin(1),
                    n: pin(2),
                    l: NumExpr::Number(l),
                    dcr,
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
                let source_type = inst
                    .props
                    .get("VELOPWL_AC_TYPE")
                    .map(|s| s.to_ascii_lowercase())
                    .filter(|s| s == "voltage" || s == "current")
                    .unwrap_or_else(|| "voltage".to_string());
                let ac_mag = inst
                    .props
                    .get("VELOPWL_AC_MAG")
                    .and_then(|s| parse_si_number(s))
                    .or_else(|| parse_si_number(val_prop))
                    .unwrap_or(1.0)
                    .abs()
                    .max(1e-12);
                let ac_phase_deg = inst
                    .props
                    .get("VELOPWL_AC_PHASE")
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(0.0);
                Some(Element::AcSource {
                    id,
                    p: pin(1),
                    n: pin(2),
                    source_type,
                    ac_mag,
                    ac_phase_deg,
                })
            }
            "vwave_v2" => {
                let parsed_saw = inst.props.get("VELOPWL_SAW").and_then(|saw_meta| {
                    let parts: Vec<&str> = saw_meta.split('|').collect();
                    if parts.len() >= 4 {
                        Some((
                            parts[0].parse::<f64>().ok()?,
                            parts[1].parse::<f64>().ok()?,
                            parts[2].parse::<f64>().ok()?,
                            parts[3].parse::<f64>().ok()?,
                        ))
                    } else {
                        None
                    }
                });
                if let Some((f, a, off, ph)) = parsed_saw {
                    let id = alloc_id(ref_prop, "RAMP");
                    let out_sig = pin(1);
                    signal_nets.insert(out_sig.clone());
                    Some(Element::Sawtooth {
                        id,
                        out: out_sig,
                        freq: NumExpr::Number(f),
                        amp: NumExpr::Number(a),
                        offset: off,
                        phase_deg: ph,
                    })
                } else {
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
                    if rise >= 0.85 * period && width <= 0.02 * period && (v2 - v1).abs() > 1e-9 {
                        let out_sig = pin(1);
                        signal_nets.insert(out_sig.clone());
                        Some(Element::Sawtooth {
                            id,
                            out: out_sig,
                            freq: NumExpr::Number(freq),
                            amp: NumExpr::Number(v2 - v1),
                            offset: v1,
                            phase_deg: (delay / period) * 360.0,
                        })
                    } else {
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
                }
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
                if let Some(comp_meta) = inst.props.get("VELOPWL_COMP") {
                    let p: Vec<&str> = comp_meta.split('|').collect();
                    if p.len() >= 14 {
                        if let (
                            Ok(fugf),
                            Ok(fz1),
                            Ok(fp1),
                            Ok(fz2),
                            Ok(fp2),
                            Ok(lo),
                            Ok(hi),
                            Ok(ic),
                            Ok(r1),
                        ) = (
                            p[5].parse::<f64>(),
                            p[6].parse::<f64>(),
                            p[7].parse::<f64>(),
                            p[8].parse::<f64>(),
                            p[9].parse::<f64>(),
                            p[10].parse::<f64>(),
                            p[11].parse::<f64>(),
                            p[12].parse::<f64>(),
                            p[13].parse::<f64>(),
                        ) {
                            let cid = alloc_id(p[0], "COMP");
                            let ct = p[1].to_string();
                            let vref = canon_net(p[2].to_string(), &net_alias);
                            let vfb = canon_net(p[3].to_string(), &net_alias);
                            let out_sig = canon_net(p[4].to_string(), &net_alias);
                            signal_nets.insert(out_sig.clone());
                            let is_t1 = ct.eq_ignore_ascii_case("type1");
                            let is_t3 = ct.eq_ignore_ascii_case("type3");
                            Some(Element::Compensator {
                                id: cid,
                                comp_type: ct,
                                vref,
                                vfb,
                                out: out_sig,
                                f_ugf: NumExpr::Number(fugf),
                                f_z1: if is_t1 { None } else { Some(NumExpr::Number(fz1)) },
                                f_p1: if is_t1 { None } else { Some(NumExpr::Number(fp1)) },
                                f_z2: if is_t3 { Some(NumExpr::Number(fz2)) } else { None },
                                f_p2: if is_t3 { Some(NumExpr::Number(fp2)) } else { None },
                                lo: NumExpr::Number(lo),
                                hi: NumExpr::Number(hi),
                                ic,
                                r1_ref: r1,
                            })
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    let id = alloc_id(ref_prop, "UAMP");
                    let a0 = inst
                        .props
                        .get("A0")
                        .and_then(|s| parse_si_number(s))
                        .unwrap_or(100_000.0);
                    if inst.props.contains_key("VMAX") || inst.props.contains_key("VMIN") {
                        warnings.push(format!(
                            "运放 {id} (OPAMP_PARAM_V8) 的 VMIN/VMAX 饱和限幅在简化 VCVS 映射中未自动钳位，建议在 VeloPWL 中补充 Limiter 或使用 Compensator 模块。"
                        ));
                    }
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
                let control = if let Some(&(f, d, ph)) = restored_clocks.get(&id) {
                    SwitchControl::Clock {
                        freq: NumExpr::Number(f),
                        duty: NumExpr::Number(d),
                        phase_deg: ph,
                    }
                } else {
                    let ctrl = pin(3);
                    signal_nets.insert(ctrl.clone());
                    SwitchControl::Signal { signal: ctrl, vth }
                };
                Some(Element::PwlSwitch {
                    id,
                    p: pin(1),
                    n: pin(2),
                    control,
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
                let model_prop = inst
                    .props
                    .get("MODEL")
                    .map(|s| s.trim().to_ascii_uppercase())
                    .unwrap_or_default();
                let file_prop = inst
                    .props
                    .get("FILE")
                    .or_else(|| inst.props.get("SXCMP"))
                    .or_else(|| inst.props.get("ModuleName"))
                    .map(|s| s.trim())
                    .unwrap_or("");
                let tmpl_prop = inst
                    .props
                    .get("SIMPLIS_TEMPLATE")
                    .map(|s| s.trim())
                    .unwrap_or("");
                let is_hierarchical = model_prop == "X"
                    || !file_prop.is_empty()
                    || tmpl_prop.contains("X$")
                    || tmpl_prop.to_ascii_uppercase().contains("SUBCKT");
                let rname = if ref_prop.is_empty() { "?" } else { ref_prop };
                if is_hierarchical {
                    let file_note = if file_prop.is_empty() {
                        String::new()
                    } else {
                        format!(", FILE={file_prop}")
                    };
                    warnings.push(format!(
                        "检测到分层子模块 `{other}` (REF={rname}{file_note})：独立单文件导入无法自动展开外部 .sxcmp 子电路，已跳过；请在 SIMPLIS 中展平后导入或单独导入对应 .sxcmp 文件。"
                    ));
                } else {
                    warnings.push(format!(
                        "SIMetrix 元件 `{other}` (REF={rname}) 暂无原生映射，已跳过。"
                    ));
                }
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
                | Element::Sawtooth { id, .. }
                | Element::Compensator { id, .. }
                | Element::Comparator { id, .. }
                | Element::SrLatch { id, .. }
                | Element::And { id, .. }
                | Element::AcSource { id, .. }
                | Element::BodeProbe { id, .. }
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
            | Element::AcSource { p, n, .. }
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
            Element::Sawtooth { out, .. } => {
                all_signals.insert(out.clone());
            }
            Element::Compensator { out, vref, vfb, .. } => {
                all_signals.insert(out.clone());
                all_signals.insert(vref.clone());
                all_signals.insert(vfb.clone());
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
            Element::BodeProbe { num, den, .. } => {
                if !all_signals.contains(num) {
                    elec_nodes.insert(num.clone());
                }
                if !all_signals.contains(den) {
                    elec_nodes.insert(den.clone());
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
.Symbol
Attributes format=1.0 revision=8 name="vwave_v2" description="Waveform Voltage Source" catalog="Sources" track=1
Segment x1=0 y1=0 x2=0 y2=120
Segment x1=0 y1=360 x2=0 y2=480
Arc l=-120 t=120 r=120 b=360 x1=-120 y1=240 x2=-120 y2=240
Pin name="P" order=1 x=0 y=0 visible=0
Pin name="N" order=2 x=0 y=480 visible=0
Property name="MODEL" value="V" visible=0
Property name="REF" value="V?" visible=1
Property name="SIMPLIS_VALUE" value="_V1=0 _V2=5 _FREQ=100k _DRATIOX100=50 _T_RISE=10n _T_FALL=10n _DELAY=0" visible=0
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="ipwl" description="PWL Current Source" catalog="Sources" track=1
Segment x1=0 y1=0 x2=0 y2=120
Segment x1=0 y1=360 x2=0 y2=480
Arc l=-120 t=120 r=120 b=360 x1=-120 y1=240 x2=-120 y2=240
Pin name="P" order=1 x=0 y=0 visible=0
Pin name="N" order=2 x=0 y=480 visible=0
Property name="MODEL" value="I" visible=0
Property name="REF" value="I?" visible=1
Property name="VALUE" value="0" visible=1
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="vcvs" description="Voltage Controlled Voltage Source" catalog="Sources" track=1
Segment x1=0 y1=0 x2=0 y2=360
Segment x1=-240 y1=0 x2=-240 y2=360
Pin name="P" order=1 x=0 y=0 visible=0
Pin name="N" order=2 x=0 y=360 visible=0
Pin name="CP" order=3 x=-240 y=0 visible=0
Pin name="CN" order=4 x=-240 y=360 visible=0
Property name="MODEL" value="E" visible=0
Property name="REF" value="E?" visible=1
Property name="VALUE" value="1" visible=1
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="vccs" description="Voltage Controlled Current Source" catalog="Sources" track=1
Segment x1=0 y1=0 x2=0 y2=360
Segment x1=-240 y1=0 x2=-240 y2=360
Pin name="P" order=1 x=0 y=0 visible=0
Pin name="N" order=2 x=0 y=360 visible=0
Pin name="CP" order=3 x=-240 y=0 visible=0
Pin name="CN" order=4 x=-240 y=360 visible=0
Property name="MODEL" value="G" visible=0
Property name="REF" value="G?" visible=1
Property name="VALUE" value="1m" visible=1
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="OPAMP_PARAM_V8" description="Parameterized Op-Amp" catalog="Analog" track=1
Segment x1=0 y1=0 x2=0 y2=240
Segment x1=0 y1=0 x2=360 y2=120
Segment x1=0 y1=240 x2=360 y2=120
Pin name="INP" order=1 x=0 y=60 visible=0
Pin name="INN" order=2 x=0 y=180 visible=0
Pin name="VSP" order=3 x=180 y=0 visible=0
Pin name="VSN" order=4 x=180 y=240 visible=0
Pin name="OUT" order=5 x=360 y=120 visible=0
Property name="REF" value="U?" visible=1
Property name="A0" value="100k" visible=0
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="SIMPLIS_DIGI1_COMP_Y" description="SIMPLIS Comparator" catalog="Digital" track=1
Segment x1=0 y1=0 x2=0 y2=240
Segment x1=0 y1=0 x2=360 y2=120
Segment x1=0 y1=240 x2=360 y2=120
Pin name="OUT" order=1 x=360 y=120 visible=0
Pin name="INP" order=4 x=0 y=60 visible=0
Pin name="INN" order=5 x=0 y=180 visible=0
Property name="REF" value="U?" visible=1
Property name="VOH" value="5" visible=0
Property name="VOL" value="0" visible=0
Property name="HYSTWD" value="0" visible=0
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="SIMPLIS_DIGI1_SRLATCH_1_NONE_Y" description="SIMPLIS SR Latch" catalog="Digital" track=1
Segment x1=0 y1=0 x2=360 y2=0
Segment x1=0 y1=0 x2=0 y2=240
Segment x1=360 y1=0 x2=360 y2=240
Segment x1=0 y1=240 x2=360 y2=240
Pin name="Q" order=1 x=360 y=60 visible=0
Pin name="QB" order=2 x=360 y=180 visible=0
Pin name="S" order=4 x=0 y=60 visible=0
Pin name="R" order=5 x=0 y=180 visible=0
Property name="REF" value="U?" visible=1
Property name="TH" value="2.5" visible=0
Property name="VOH" value="5" visible=0
Property name="VOL" value="0" visible=0
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="ac_source" description="AC Perturbation Source" catalog="Sources" track=1
Segment x1=0 y1=0 x2=0 y2=120
Segment x1=0 y1=360 x2=0 y2=480
Arc l=-120 t=120 r=120 b=360 x1=-120 y1=240 x2=-120 y2=240
Pin name="P" order=1 x=0 y=0 visible=0
Pin name="N" order=2 x=0 y=480 visible=0
Property name="MODEL" value="V" visible=0
Property name="REF" value="VAC?" visible=1
Property name="VALUE" value="AC 1" visible=1
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="bode_probe2" description="Dual-Terminal Bode Probe" catalog="Probes" track=1
Segment x1=0 y1=0 x2=120 y2=0
Segment x1=240 y1=0 x2=360 y2=0
Segment x1=120 y1=-60 x2=240 y2=-60
Segment x1=120 y1=60 x2=240 y2=60
Segment x1=120 y1=-60 x2=120 y2=60
Segment x1=240 y1=-60 x2=240 y2=60
Pin name="A" order=1 x=0 y=0 visible=0
Pin name="B" order=2 x=360 y=0 visible=0
Property name="REF" value="BP?" visible=1
Property name="VALUE" value="BODE" visible=1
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
    let mut detected_fsw: Option<f64> = None;

    let emit_res_inst = |buf: &mut String, id: &str, x: i32, y: i32, rv: f64, sp: &str, sn: &str| {
        buf.push_str(&format!(
            ".Instance\nAttributes type=symbol name=\"res\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"R\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{rv:.6e}\" visible=1\nNetnames pin1=\"{sp}\" pin2=\"{sn}\"\n.EndInstance\n"
        ));
    };
    let emit_cap_inst = |buf: &mut String, id: &str, x: i32, y: i32, cv: f64, sp: &str, sn: &str| {
        buf.push_str(&format!(
            ".Instance\nAttributes type=symbol name=\"cap\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"C\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{cv:.6e}\" visible=1\nNetnames pin1=\"{sp}\" pin2=\"{sn}\"\n.EndInstance\n"
        ));
    };

    for el in &ir.elements {
        let eid = match el {
            Element::Resistor { id, .. }
            | Element::Capacitor { id, .. }
            | Element::Inductor { id, .. }
            | Element::Vsource { id, .. }
            | Element::Isource { id, .. }
            | Element::Diode { id, .. }
            | Element::PwlSwitch { id, .. }
            | Element::Vcvs { id, .. }
            | Element::Vccs { id, .. }
            | Element::Compensator { id, .. }
            | Element::Sawtooth { id, .. }
            | Element::Comparator { id, .. }
            | Element::SrLatch { id, .. }
            | Element::Gain { id, .. }
            | Element::AcSource { id, .. }
            | Element::BodeProbe { id, .. }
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
            Element::Capacitor { id, p, n, c, esr, esl, ic } => {
                let cv = sx_num(c, ir);
                let sp = sx_net(p, gnd);
                let sn = sx_net(n, gnd);
                let val_str = if ic.abs() > 0.0 {
                    format!("{cv} IC={ic}")
                } else {
                    format!("{cv}")
                };
                let esr_prop = esr
                    .as_ref()
                    .map(|e| format!("Property name=\"VELOPWL_ESR\" value=\"{}\" visible=0\n", sx_num(e, ir)))
                    .unwrap_or_default();
                let esl_prop = esl
                    .as_ref()
                    .map(|e| format!("Property name=\"VELOPWL_ESL\" value=\"{}\" visible=0\n", sx_num(e, ir)))
                    .unwrap_or_default();
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"cap\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"C\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{val_str}\" visible=1\n{esr_prop}{esl_prop}Netnames pin1=\"{sp}\" pin2=\"{sn}\"\n.EndInstance\n"
                ));
                emit_term_or_gnd(&mut out, x, y, p);
                emit_term_or_gnd(&mut out, x, y + 240, n);
            }
            Element::Inductor { id, p, n, l, dcr, ic, .. } => {
                let lv = sx_num(l, ir);
                let sp = sx_net(p, gnd);
                let sn = sx_net(n, gnd);
                let val_str = if ic.abs() > 0.0 {
                    format!("{lv} IC={ic}")
                } else {
                    format!("{lv}")
                };
                let dcr_prop = dcr
                    .as_ref()
                    .map(|e| format!("Property name=\"VELOPWL_DCR\" value=\"{}\" visible=0\n", sx_num(e, ir)))
                    .unwrap_or_default();
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"ind\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"L\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{val_str}\" visible=1\n{dcr_prop}Netnames pin1=\"{sp}\" pin2=\"{sn}\"\n.EndInstance\n"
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
                let sp = sx_net(p, gnd);
                let sn = sx_net(n, gnd);
                match waveform {
                    Waveform::Dc { value } => {
                        let v = sx_num(value, ir);
                        out.push_str(&format!(
                            ".Instance\nAttributes type=symbol name=\"dc_source\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"V\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{v}\" visible=1\nNetnames pin1=\"{sp}\" pin2=\"{sn}\"\n.EndInstance\n"
                        ));
                    }
                    Waveform::Pulse {
                        v1,
                        v2,
                        delay,
                        rise,
                        fall,
                        width,
                        period,
                    } => {
                        let per = sx_num(period, ir).max(1e-12);
                        let freq = 1.0 / per;
                        let dr_pct = ((*width / per) * 100.0).clamp(0.0, 100.0);
                        out.push_str(&format!(
                            ".Instance\nAttributes type=symbol name=\"vwave_v2\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"V\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"SIMPLIS_VALUE\" value=\"_V1={v1} _V2={v2} _FREQ={freq:.6e} _DRATIOX100={dr_pct:.4} _PWIDTH={width:.6e} _DELAY={delay:.6e} _T_RISE={rise:.6e} _T_FALL={fall:.6e}\" visible=0\nNetnames pin1=\"{sp}\" pin2=\"{sn}\"\n.EndInstance\n"
                        ));
                    }
                    _ => {
                        out.push_str(&format!(
                            ".Instance\nAttributes type=symbol name=\"dc_source\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"V\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"0\" visible=1\nNetnames pin1=\"{sp}\" pin2=\"{sn}\"\n.EndInstance\n"
                        ));
                        warnings.push(format!(
                            "电压源 {id} 的非 DC/Pulse 波形已回退为 0V 占位，请在 SIMPLIS 中确认波形设置。"
                        ));
                    }
                }
                emit_term_or_gnd(&mut out, x, y, p);
                emit_term_or_gnd(&mut out, x, y + 480, n);
            }
            Element::Isource { id, p, n, waveform } => {
                let sp = sx_net(p, gnd);
                let sn = sx_net(n, gnd);
                let pairs = match waveform {
                    Waveform::Dc { value } => {
                        let iv = sx_num(value, ir);
                        format!("0 {iv} 1 {iv}")
                    }
                    Waveform::Pwl { points, .. } => points
                        .iter()
                        .map(|pt| format!("{} {}", pt.x, pt.y))
                        .collect::<Vec<_>>()
                        .join(" "),
                    Waveform::Pulse {
                        v1,
                        v2,
                        delay,
                        rise,
                        fall,
                        width,
                        ..
                    } => {
                        let t1 = *delay;
                        let t2 = t1 + (*rise).max(1e-9);
                        let t3 = t2 + *width;
                        let t4 = t3 + (*fall).max(1e-9);
                        format!("0 {v1} {t1} {v1} {t2} {v2} {t3} {v2} {t4} {v1}")
                    }
                    _ => "0 0 1 0".to_string(),
                };
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"ipwl\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"I\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"SPICE_PAIRS\" value=\"{pairs}\" visible=0\nNetnames pin1=\"{sp}\" pin2=\"{sn}\"\n.EndInstance\n"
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
                let (ctrl_net, vth, clock_spec) = match control {
                    SwitchControl::Signal { signal, vth } => (sx_net(signal, gnd), *vth, None),
                    SwitchControl::Clock {
                        freq,
                        duty,
                        phase_deg,
                    } => {
                        let f = sx_num(freq, ir).max(1.0);
                        let d = sx_num(duty, ir).clamp(0.0, 1.0);
                        detected_fsw.get_or_insert(f);
                        (format!("#CLK_{id}"), 2.5, Some((f, d, *phase_deg)))
                    }
                };
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"simplis_prim_vcswitch\" x={x} y={y} orient=N0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"RON\" value=\"{ron}\" visible=0\nProperty name=\"ROFF\" value=\"{roff}\" visible=0\nProperty name=\"THRESHOLD\" value=\"{vth}\" visible=0\nProperty name=\"VALUE\" value=\"ROFF={roff} RON={ron} THRESHOLD={vth} HYSTWD=10m IC='OPEN' LOGIC='POS'\" visible=0\nNetnames pin1=\"{sp}\" pin2=\"{sn}\" pin3=\"{ctrl_net}\" pin4=\"0\"\n.EndInstance\n"
                ));
                emit_term_or_gnd(&mut out, x, y, p);
                emit_term_or_gnd(&mut out, x, y + 360, n);
                // Emit actual SIMPLIS `vwave_v2` clock pulse generator driving `#CLK_{id}`!
                if let Some((f, d, phase_deg)) = clock_spec {
                    let per = 1.0 / f;
                    let width = per * d;
                    let delay = ((phase_deg / 360.0).rem_euclid(1.0)) * per;
                    let dr_pct = d * 100.0;
                    let cx = x - 480;
                    let cy = y + 480;
                    out.push_str(&format!(
                        ".Instance\nAttributes type=symbol name=\"vwave_v2\" x={cx} y={cy} orient=N0\nProperty name=\"MODEL\" value=\"V\" visible=0\nProperty name=\"REF\" value=\"VCLK_{id}\" visible=1\nProperty name=\"SIMPLIS_VALUE\" value=\"_V1=0 _V2=5 _FREQ={f:.6e} _DRATIOX100={dr_pct:.4} _PWIDTH={width:.6e} _DELAY={delay:.6e} _T_RISE=10n _T_FALL=10n\" visible=0\nProperty name=\"VELOPWL_CLK\" value=\"{id}|{f:.12e}|{d:.12e}|{phase_deg:.12e}\" visible=0\nNetnames pin1=\"{ctrl_net}\" pin2=\"0\"\n.EndInstance\n"
                    ));
                    emit_term_or_gnd(&mut out, cx, cy + 480, gnd);
                }
            }
            Element::Sawtooth {
                id,
                out: sig_out,
                freq,
                amp,
                offset,
                phase_deg,
            } => {
                let f = sx_num(freq, ir).max(1.0);
                detected_fsw.get_or_insert(f);
                let per = 1.0 / f;
                let a = sx_num(amp, ir);
                let v1 = *offset;
                let v2 = *offset + a;
                let rise = per * 0.98;
                let fall = per * 0.02;
                let delay = ((phase_deg / 360.0).rem_euclid(1.0)) * per;
                let sout = sx_net(sig_out, gnd);
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"vwave_v2\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"V\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"SIMPLIS_VALUE\" value=\"_V1={v1} _V2={v2} _FREQ={f:.6e} _DRATIOX100=0.01 _PWIDTH=1e-12 _DELAY={delay:.6e} _T_RISE={rise:.6e} _T_FALL={fall:.6e}\" visible=0\nProperty name=\"VELOPWL_SAW\" value=\"{f:.12e}|{a:.12e}|{offset:.12e}|{phase_deg:.12e}\" visible=0\nNetnames pin1=\"{sout}\" pin2=\"0\"\n.EndInstance\n"
                ));
                emit_term_or_gnd(&mut out, x, y, sig_out);
                emit_term_or_gnd(&mut out, x, y + 480, gnd);
            }
            Element::Comparator {
                id,
                out: sig_out,
                inp,
                inn,
                voh,
                vol,
                hyst,
            } => {
                let sout = sx_net(sig_out, gnd);
                let sinp = sx_net(inp, gnd);
                let sinn = sx_net(inn, gnd);
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"SIMPLIS_DIGI1_COMP_Y\" x={x} y={y} orient=N0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VOH\" value=\"{voh}\" visible=0\nProperty name=\"VOL\" value=\"{vol}\" visible=0\nProperty name=\"HYSTWD\" value=\"{hyst}\" visible=0\nNetnames pin1=\"{sout}\" pin4=\"{sinp}\" pin5=\"{sinn}\"\n.EndInstance\n"
                ));
            }
            Element::SrLatch {
                id,
                out: sig_out,
                out_bar,
                set,
                reset,
                vth,
                voh,
                vol,
                init_high,
            } => {
                let sout = sx_net(sig_out, gnd);
                let sob = out_bar
                    .as_deref()
                    .map(|s| sx_net(s, gnd))
                    .unwrap_or_else(|| format!("#{id}_QB"));
                let sset = sx_net(set, gnd);
                let srst = sx_net(reset, gnd);
                let ic = if *init_high { 1 } else { 0 };
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"SIMPLIS_DIGI1_SRLATCH_1_NONE_Y\" x={x} y={y} orient=N0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"TH\" value=\"{vth}\" visible=0\nProperty name=\"VOH\" value=\"{voh}\" visible=0\nProperty name=\"VOL\" value=\"{vol}\" visible=0\nProperty name=\"IC\" value=\"{ic}\" visible=0\nNetnames pin1=\"{sout}\" pin2=\"{sob}\" pin4=\"{sset}\" pin5=\"{srst}\"\n.EndInstance\n"
                ));
            }
            Element::Compensator {
                id,
                comp_type,
                vref,
                vfb,
                out: sig_out,
                f_ugf,
                f_z1,
                f_p1,
                f_z2,
                f_p2,
                lo,
                hi,
                ic,
                r1_ref,
            } => {
                // Export Type I/II/III compensator as physical SIMPLIS OPAMP_PARAM_V8 + RC network!
                let two_pi = 2.0 * std::f64::consts::PI;
                let r1 = r1_ref.max(100.0);
                let fugf = sx_num(f_ugf, ir).max(1.0);
                let fz1 = f_z1.as_ref().map(|e| sx_num(e, ir)).unwrap_or(fugf * 0.5).max(1.0);
                let fp1 = f_p1.as_ref().map(|e| sx_num(e, ir)).unwrap_or(fugf * 10.0).max(fz1 * 1.1);
                let fz2 = f_z2.as_ref().map(|e| sx_num(e, ir)).unwrap_or(fz1).max(1.0);
                let fp2 = f_p2.as_ref().map(|e| sx_num(e, ir)).unwrap_or(fp1 * 1.5).max(fz2 * 1.1);
                let vmin = sx_num(lo, ir);
                let vmax = sx_num(hi, ir);

                let svref = sx_net(vref, gnd);
                let svfb = sx_net(vfb, gnd);
                let sout = sx_net(sig_out, gnd);
                let sfb = format!("#{id}_FB");
                let smid = format!("#{id}_MID");
                let sff = format!("#{id}_FF");

                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"OPAMP_PARAM_V8\" x={x} y={y} orient=N0\nProperty name=\"REF\" value=\"{id}_EA\" visible=1\nProperty name=\"A0\" value=\"100000\" visible=0\nProperty name=\"VMAX\" value=\"{vmax}\" visible=0\nProperty name=\"VMIN\" value=\"{vmin}\" visible=0\nProperty name=\"VELOPWL_COMP\" value=\"{id}|{comp_type}|{vref}|{vfb}|{sig_out}|{fugf:.12e}|{fz1:.12e}|{fp1:.12e}|{fz2:.12e}|{fp2:.12e}|{vmin:.12e}|{vmax:.12e}|{ic:.12e}|{r1:.12e}\" visible=0\nNetnames pin1=\"{svref}\" pin2=\"{sfb}\" pin3=\"0\" pin4=\"0\" pin5=\"{sout}\"\n.EndInstance\n"
                ));

                match comp_type.to_ascii_lowercase().as_str() {
                    "type1" => {
                        let c1 = 1.0 / (two_pi * r1 * fugf);
                        emit_res_inst(&mut out, &format!("{id}_R1"), x - 360, y, r1, &svfb, &sfb);
                        emit_cap_inst(&mut out, &format!("{id}_C1"), x, y - 360, c1, &sfb, &sout);
                    }
                    "type2" => {
                        let c_tot = 1.0 / (two_pi * r1 * fugf);
                        let c2 = (c_tot * fz1 / fp1).max(1e-15);
                        let c1 = (c_tot - c2).max(1e-15);
                        let r2 = 1.0 / (two_pi * fz1 * c1);
                        emit_res_inst(&mut out, &format!("{id}_R1"), x - 360, y, r1, &svfb, &sfb);
                        emit_res_inst(&mut out, &format!("{id}_R2"), x - 120, y - 360, r2, &sfb, &smid);
                        emit_cap_inst(&mut out, &format!("{id}_C1"), x + 120, y - 360, c1, &smid, &sout);
                        emit_cap_inst(&mut out, &format!("{id}_C2"), x, y - 600, c2, &sfb, &sout);
                    }
                    _ => {
                        // Type III
                        let c_tot = 1.0 / (two_pi * r1 * fugf);
                        let c2 = (c_tot * fz1 / fp1).max(1e-15);
                        let c1 = (c_tot - c2).max(1e-15);
                        let r2 = 1.0 / (two_pi * fz1 * c1);
                        let r3 = (r1 * fz2 / (fp2 - fz2).max(1.0)).max(10.0);
                        let c3 = 1.0 / (two_pi * fp2 * r3);
                        emit_res_inst(&mut out, &format!("{id}_R1"), x - 360, y, r1, &svfb, &sfb);
                        emit_res_inst(&mut out, &format!("{id}_R2"), x - 120, y - 360, r2, &sfb, &smid);
                        emit_cap_inst(&mut out, &format!("{id}_C1"), x + 120, y - 360, c1, &smid, &sout);
                        emit_cap_inst(&mut out, &format!("{id}_C2"), x, y - 600, c2, &sfb, &sout);
                        emit_res_inst(&mut out, &format!("{id}_R3"), x - 600, y - 240, r3, &svfb, &sff);
                        emit_cap_inst(&mut out, &format!("{id}_C3"), x - 360, y - 240, c3, &sff, &sfb);
                    }
                }
            }
            Element::Vcvs {
                id,
                p,
                n,
                cp,
                cn,
                gain,
            } => {
                let g = sx_num(gain, ir);
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"vcvs\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"E\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{g}\" visible=1\nNetnames pin1=\"{}\" pin2=\"{}\" pin3=\"{}\" pin4=\"{}\"\n.EndInstance\n",
                    sx_net(p, gnd),
                    sx_net(n, gnd),
                    sx_net(cp, gnd),
                    sx_net(cn, gnd)
                ));
            }
            Element::Vccs {
                id,
                p,
                n,
                cp,
                cn,
                gain,
            } => {
                let g = sx_num(gain, ir);
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"vccs\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"G\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{g}\" visible=1\nNetnames pin1=\"{}\" pin2=\"{}\" pin3=\"{}\" pin4=\"{}\"\n.EndInstance\n",
                    sx_net(p, gnd),
                    sx_net(n, gnd),
                    sx_net(cp, gnd),
                    sx_net(cn, gnd)
                ));
            }
            Element::Gain {
                id,
                input,
                out: sig_out,
                k,
            } => {
                let kv = sx_num(k, ir);
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"vcvs\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"E\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{kv}\" visible=1\nNetnames pin1=\"{}\" pin2=\"0\" pin3=\"{}\" pin4=\"0\"\n.EndInstance\n",
                    sx_net(sig_out, gnd),
                    sx_net(input, gnd)
                ));
            }
            Element::AcSource {
                id,
                p,
                n,
                source_type,
                ac_mag,
                ac_phase_deg,
            } => {
                let sp = sx_net(p, gnd);
                let sn = sx_net(n, gnd);
                let mag = ac_mag.abs().max(1e-12);
                let model = if source_type.eq_ignore_ascii_case("current") {
                    "I"
                } else {
                    "V"
                };
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"ac_source\" x={x} y={y} orient=N0\nProperty name=\"MODEL\" value=\"{model}\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"AC {mag}\" visible=1\nProperty name=\"VELOPWL_AC_TYPE\" value=\"{source_type}\" visible=0\nProperty name=\"VELOPWL_AC_MAG\" value=\"{mag}\" visible=0\nProperty name=\"VELOPWL_AC_PHASE\" value=\"{ac_phase_deg}\" visible=0\nNetnames pin1=\"{sp}\" pin2=\"{sn}\"\n.EndInstance\n"
                ));
                emit_term_or_gnd(&mut out, x, y, p);
                emit_term_or_gnd(&mut out, x, y + 480, n);
            }
            Element::BodeProbe {
                id,
                num,
                den,
                source,
            } => {
                let snum = sx_net(num, gnd);
                let sden = sx_net(den, gnd);
                let src_prop = source
                    .as_deref()
                    .map(|s| format!("Property name=\"VELOPWL_SOURCE\" value=\"{s}\" visible=0\n"))
                    .unwrap_or_default();
                out.push_str(&format!(
                    ".Instance\nAttributes type=symbol name=\"bode_probe2\" x={x} y={y} orient=N0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"BODE\" visible=1\n{src_prop}Netnames pin1=\"{snum}\" pin2=\"{sden}\"\n.EndInstance\n"
                ));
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
                let label = match other {
                    Element::Transformer { id, .. } => format!("Transformer `{id}`"),
                    Element::Summer { id, .. } => format!("Summer `{id}`"),
                    Element::Integrator { id, .. } => format!("Integrator `{id}`"),
                    Element::Limiter { id, .. } => format!("Limiter `{id}`"),
                    Element::Deadtime { id, .. } => format!("Deadtime `{id}`"),
                    Element::And { id, .. } => format!("AND `{id}`"),
                    Element::Or { id, .. } => format!("OR `{id}`"),
                    Element::Nand { id, .. } => format!("NAND `{id}`"),
                    Element::Nor { id, .. } => format!("NOR `{id}`"),
                    Element::Xor { id, .. } => format!("XOR `{id}`"),
                    Element::Not { id, .. } => format!("NOT `{id}`"),
                    _ => "未知元件".to_string(),
                };
                warnings.push(format!(
                    "元件 {label} 尚无原生 SIMPLIS 符号映射，已跳过（建议在 SIMPLIS 中补充对应行为块或改用 SPICE .cir 导出）。"
                ));
            }
        }
    }

    let (t_start, t_end) = ir
        .analyses
        .first()
        .map(|a| match a {
            Analysis::Transient(ta) => (ta.t_start, ta.t_end),
            _ => (0.0, 500e-6),
        })
        .unwrap_or((0.0, 500e-6));
    let pop_line = detected_fsw
        .map(|f| format!("\\n.pop TRIG_GATE={{0}} MAX_PERIOD={:.6e}", 1.0 / f))
        .unwrap_or_default();
    out.push_str(&format!(
        "Text value=\".simulator SIMPLIS\\n.tran {t_end} {t_start}{pop_line}\\n.simulator DEFAULT\\n\" x=600 y=2400\n"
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
        assert!(sx.warnings.is_empty(), "open-loop buck export should have 0 warnings: {:?}", sx.warnings);
        assert!(sx.content.contains("VCLK_S1"), "open-loop switch clock MUST emit vwave_v2 driver");
        let re = import_sxsch(&sx.content, "reimported").expect("re-import sxsch");
        assert!(re.circuit.elements.len() >= 6, "must include full power stage");
        let s1_clk = re.circuit.elements.iter().find(|e| matches!(e, Element::PwlSwitch { id, control: SwitchControl::Clock { .. }, .. } if id == "S1"));
        assert!(s1_clk.is_some(), "re-imported open-loop Buck MUST restore exact Clock control on S1");

        let cmp = export_sxsch(&ir, "sxcmp");
        assert!(cmp.filename.ends_with(".sxcmp"));
        assert!(cmp.content.contains("ModuleName"));
        let re_cmp = import_sxsch(&cmp.content, "reimported_cmp").expect("re-import sxcmp");
        assert!(re_cmp.circuit.elements.len() >= 6);
    }

    #[test]
    fn roundtrip_type3_closed_loop_preserves_compensator_ramp_and_comparator() {
        let raw = include_str!("../../../examples/m9_buck_type3_compensator.circuit.json");
        let ir: CircuitIR = serde_json::from_str(raw).unwrap();

        let sx = export_sxsch(&ir, "sxsch");
        assert!(
            sx.warnings.is_empty(),
            "Type III closed-loop Buck export should preserve all control blocks with 0 warnings: {:?}",
            sx.warnings
        );
        assert!(sx.content.contains("OPAMP_PARAM_V8"));
        assert!(sx.content.contains("SIMPLIS_DIGI1_COMP_Y"));
        assert!(sx.content.contains("vwave_v2"));
        assert!(sx.content.contains(".pop "));

        let re = import_sxsch(&sx.content, "reimported_type3").expect("re-import Type III");
        assert!(
            re.circuit.elements.iter().any(|e| matches!(e, Element::Compensator { id, .. } if id == "COMP1")),
            "Type III Compensator COMP1 must survive roundtrip losslessly"
        );
        assert!(
            re.circuit.elements.iter().any(|e| matches!(e, Element::Comparator { id, .. } if id == "CMP1")),
            "Comparator CMP1 must survive roundtrip"
        );
        assert!(
            re.circuit.elements.iter().any(|e| matches!(e, Element::Sawtooth { id, .. } if id == "RAMP")),
            "Sawtooth RAMP must survive roundtrip losslessly"
        );
    }

    #[test]
    fn parse_si_number_keeps_unit_names_from_stealing_the_prefix() {
        let close = |tok: &str, expected: f64| {
            let got = parse_si_number(tok).unwrap_or_else(|| panic!("failed to parse {tok}"));
            assert!(
                (got - expected).abs() <= expected.abs().max(1.0) * 1e-12,
                "{tok}: got {got}, expected {expected}"
            );
        };
        close("100uF", 100e-6);
        close("100u", 100e-6);
        close("10kohm", 10_000.0);
        close("10k", 10_000.0);
        close("47uH", 47e-6);
        close("47u", 47e-6);
        close("2.2nF", 2.2e-9);
        close("5V", 5.0);
        close("1Meg", 1e6);
        close("10m", 0.01);
        close("47e-6", 47e-6);
        // Trailing unit letters must not be treated as SI prefixes.
        assert_ne!(parse_si_number("100uF"), Some(1e-13));
        assert_ne!(parse_si_number("10kohm"), Some(0.01));
        assert_ne!(parse_si_number("47uH"), Some(47.0));
    }

    #[test]
    fn imports_resistor_and_capacitor_unit_suffixes() {
        let sample = r##"SIMetrixFile type=schematic format=1.0 revision=8
.Component
.Schematic
.SymbolLibrary
.Symbol
Attributes format=1.0 revision=8 name="res" track=1
Pin name="P" order=1 x=0 y=0 visible=0
Pin name="N" order=2 x=0 y=360 visible=0
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="cap" track=1
Pin name="P" order=1 x=0 y=0 visible=0
Pin name="N" order=2 x=0 y=240 visible=0
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="ind" track=1
Pin name="P" order=1 x=0 y=0 visible=0
Pin name="N" order=2 x=480 y=0 visible=0
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="ac_source" description="AC Perturbation Source" catalog="Sources" track=1
Segment x1=0 y1=0 x2=0 y2=120
Segment x1=0 y1=360 x2=0 y2=480
Arc l=-120 t=120 r=120 b=360 x1=-120 y1=240 x2=-120 y2=240
Pin name="P" order=1 x=0 y=0 visible=0
Pin name="N" order=2 x=0 y=480 visible=0
Property name="MODEL" value="V" visible=0
Property name="REF" value="VAC?" visible=1
Property name="VALUE" value="AC 1" visible=1
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="bode_probe2" description="Dual-Terminal Bode Probe" catalog="Probes" track=1
Segment x1=0 y1=0 x2=120 y2=0
Segment x1=240 y1=0 x2=360 y2=0
Segment x1=120 y1=-60 x2=240 y2=-60
Segment x1=120 y1=60 x2=240 y2=60
Segment x1=120 y1=-60 x2=120 y2=60
Segment x1=240 y1=-60 x2=240 y2=60
Pin name="A" order=1 x=0 y=0 visible=0
Pin name="B" order=2 x=360 y=0 visible=0
Property name="REF" value="BP?" visible=1
Property name="VALUE" value="BODE" visible=1
.EndSymbol
.EndSymbolLibrary
.Instance
Attributes type=symbol name="res" x=0 y=0 orient=N0
Property name="REF" value="R1" visible=1
Property name="VALUE" value="10kohm" visible=1
Netnames pin1="#IN" pin2="0"
.EndInstance
.Instance
Attributes type=symbol name="cap" x=240 y=0 orient=N0
Property name="REF" value="C1" visible=1
Property name="VALUE" value="100uF" visible=1
Netnames pin1="#IN" pin2="0"
.EndInstance
.Instance
Attributes type=symbol name="ind" x=480 y=0 orient=N0
Property name="REF" value="L1" visible=1
Property name="VALUE" value="47uH" visible=1
Netnames pin1="#IN" pin2="#OUT"
.EndInstance
.EndSchematic
.EndComponent
"##;
        let res = import_sxsch(sample, "units").expect("import unit suffixes");
        let r = res.circuit.elements.iter().find_map(|e| match e {
            Element::Resistor { r: NumExpr::Number(v), .. } => Some(*v),
            _ => None,
        });
        let c = res.circuit.elements.iter().find_map(|e| match e {
            Element::Capacitor { c: NumExpr::Number(v), .. } => Some(*v),
            _ => None,
        });
        let l = res.circuit.elements.iter().find_map(|e| match e {
            Element::Inductor { l: NumExpr::Number(v), .. } => Some(*v),
            _ => None,
        });
        assert!((r.unwrap() - 10_000.0).abs() < 1e-9);
        assert!((c.unwrap() - 100e-6).abs() < 1e-18);
        assert!((l.unwrap() - 47e-6).abs() < 1e-18);
    }

    #[test]
    fn hierarchical_subblock_emits_clear_warning_on_import() {
        let sample = r##"SIMetrixFile type=schematic format=1.0 revision=8
.Component
.Schematic
.SymbolLibrary
.Symbol
Attributes format=1.0 revision=8 name="dc_source" track=1
Pin name="P" order=1 x=0 y=0 visible=0
Pin name="N" order=2 x=0 y=480 visible=0
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="buck_power_stage" track=1
Pin name="VIN" order=1 x=0 y=0 visible=0
Pin name="VOUT" order=2 x=480 y=0 visible=0
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="ac_source" description="AC Perturbation Source" catalog="Sources" track=1
Segment x1=0 y1=0 x2=0 y2=120
Segment x1=0 y1=360 x2=0 y2=480
Arc l=-120 t=120 r=120 b=360 x1=-120 y1=240 x2=-120 y2=240
Pin name="P" order=1 x=0 y=0 visible=0
Pin name="N" order=2 x=0 y=480 visible=0
Property name="MODEL" value="V" visible=0
Property name="REF" value="VAC?" visible=1
Property name="VALUE" value="AC 1" visible=1
.EndSymbol
.Symbol
Attributes format=1.0 revision=8 name="bode_probe2" description="Dual-Terminal Bode Probe" catalog="Probes" track=1
Segment x1=0 y1=0 x2=120 y2=0
Segment x1=240 y1=0 x2=360 y2=0
Segment x1=120 y1=-60 x2=240 y2=-60
Segment x1=120 y1=60 x2=240 y2=60
Segment x1=120 y1=-60 x2=120 y2=60
Segment x1=240 y1=-60 x2=240 y2=60
Pin name="A" order=1 x=0 y=0 visible=0
Pin name="B" order=2 x=360 y=0 visible=0
Property name="REF" value="BP?" visible=1
Property name="VALUE" value="BODE" visible=1
.EndSymbol
.EndSymbolLibrary
.Instance
Attributes type=symbol name="dc_source" x=0 y=0 orient=N0
Property name="REF" value="V1" visible=1
Property name="VALUE" value="12" visible=1
Netnames pin1="#VIN" pin2="0"
.EndInstance
.Instance
Attributes type=symbol name="buck_power_stage" x=600 y=0 orient=N0
Property name="MODEL" value="X" visible=0
Property name="REF" value="U_PWR" visible=1
Property name="FILE" value="acot_power_stage.sxcmp" visible=0
Netnames pin1="#VIN" pin2="#VOUT"
.EndInstance
.EndSchematic
.EndComponent
"##;
        let res = import_sxsch(sample, "acot_top").expect("import hierarchical top");
        assert!(
            res.warnings
                .iter()
                .any(|w| w.contains("分层子模块") && w.contains("acot_power_stage.sxcmp")),
            "must emit explicit hierarchical sub-block warning, got: {:?}",
            res.warnings
        );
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
