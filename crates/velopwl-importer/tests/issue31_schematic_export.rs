//! Issue #31: exported LTspice `.asc` and SIMPLIS `.sxsch` must keep pins connected
//! and instances collision-free across every built-in example, COT Buck, and wizard circuits.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use velopwl_core::design::{synthesize_converter, DesignSpec};
use velopwl_core::netlist::Netlist;
use velopwl_core::pop::solve_pop;
use velopwl_core::transient::run_transient;
use velopwl_importer::{export_ltspice_asc, export_sxsch, import_sxsch};
use velopwl_ir::{CircuitIR, Element, ElementLayout};

const EXAMPLES: &[(&str, &str)] = &[
    (
        "m1_buck_12v5v_ccm",
        include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json"),
    ),
    (
        "m1_buck_12v5v_dcm",
        include_str!("../../../examples/m1_buck_12v5v_dcm.circuit.json"),
    ),
    (
        "m3b_buck_closed_loop",
        include_str!("../../../examples/m3b_buck_closed_loop.circuit.json"),
    ),
    (
        "m5_boost_12v24v_ccm",
        include_str!("../../../examples/m5_boost_12v24v_ccm.circuit.json"),
    ),
    (
        "m5_buck_load_step",
        include_str!("../../../examples/m5_buck_load_step.circuit.json"),
    ),
    (
        "m7_buck_pcmc_slope",
        include_str!("../../../examples/m7_buck_pcmc_slope.circuit.json"),
    ),
    (
        "m7_flyback_48v12v_ccm",
        include_str!("../../../examples/m7_flyback_48v12v_ccm.circuit.json"),
    ),
    (
        "m8_sync_buck_12v3v3_deadtime",
        include_str!("../../../examples/m8_sync_buck_12v3v3_deadtime.circuit.json"),
    ),
    (
        "m9_buck_type3_compensator",
        include_str!("../../../examples/m9_buck_type3_compensator.circuit.json"),
    ),
];

const COT_BUCK: &str =
    include_str!("../../../plugins/velopwl.cot-toolkit/templates/cot_buck_12v1v2.circuit.json");

#[derive(Clone, Copy, Debug)]
struct BBox {
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
}

impl BBox {
    fn from_corners(ax: i32, ay: i32, bx: i32, by: i32) -> Self {
        Self {
            x1: ax.min(bx),
            y1: ay.min(by),
            x2: ax.max(bx),
            y2: ay.max(by),
        }
    }
    fn overlaps(self, other: BBox) -> bool {
        self.x1 < other.x2 && self.x2 > other.x1 && self.y1 < other.y2 && self.y2 > other.y1
    }
}

fn transform(ix: i32, iy: i32, orient: &str, px: i32, py: i32) -> (i32, i32) {
    let o = orient.trim().to_ascii_uppercase();
    let mirrored = o.starts_with('M');
    let deg: i32 = o.trim_start_matches(['N', 'M', 'R']).parse().unwrap_or(0);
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

fn transform_bbox(ix: i32, iy: i32, orient: &str, local: BBox) -> BBox {
    let corners = [
        transform(ix, iy, orient, local.x1, local.y1),
        transform(ix, iy, orient, local.x1, local.y2),
        transform(ix, iy, orient, local.x2, local.y1),
        transform(ix, iy, orient, local.x2, local.y2),
    ];
    let mut b = BBox::from_corners(corners[0].0, corners[0].1, corners[0].0, corners[0].1);
    for c in &corners[1..] {
        b.x1 = b.x1.min(c.0);
        b.y1 = b.y1.min(c.1);
        b.x2 = b.x2.max(c.0);
        b.y2 = b.y2.max(c.1);
    }
    b
}

fn ltspice_pins(sym: &str) -> &'static [(i32, i32)] {
    match sym {
        "res" | "ind" => &[(16, 16), (16, 96)],
        "cap" | "diode" => &[(16, 0), (16, 64)],
        "voltage" | "bv" => &[(0, 16), (0, 96)],
        "current" => &[(0, 0), (0, 80)],
        "digital\\srflop" | "Digital\\srflop" => &[(-48, 48), (-48, 96), (64, 96), (48, 48), (-48, 128)],
        "sw" => &[(0, 16), (0, 96), (-48, 80), (-48, 32)],
        "e" => &[(0, 16), (0, 96), (-48, 32), (-48, 80)],
        "g" => &[(0, 96), (0, 16), (-48, 32), (-48, 80)],
        _ => &[(0, 16), (0, 96)],
    }
}

fn ltspice_keep(sym: &str) -> BBox {
    match sym {
        "res" | "ind" => BBox::from_corners(0, 16, 32, 96),
        "cap" | "diode" => BBox::from_corners(0, 0, 32, 64),
        "voltage" | "bv" => BBox::from_corners(-32, 16, 32, 96),
        "current" => BBox::from_corners(-32, 0, 32, 80),
        "digital\\srflop" | "Digital\\srflop" => BBox::from_corners(-48, 16, 64, 128),
        "sw" | "e" | "g" => BBox::from_corners(-48, 16, 32, 96),
        _ => BBox::from_corners(-32, 16, 32, 96),
    }
}

fn sx_pins(sym: &str) -> Vec<(usize, i32, i32)> {
    match sym {
        "res" => vec![(1, 0, 0), (2, 0, 360)],
        "cap" => vec![(1, 0, 0), (2, 0, 240)],
        "ind" => vec![(1, 0, 0), (2, 480, 0)],
        "dio" => vec![(1, 0, 0), (2, 0, 240)],
        "dc_source" | "vwave_v2" | "ipwl" | "vpwl_ipwl" | "vpwl_vwave_v2" | "ac_source" => vec![(1, 0, 0), (2, 0, 480)],
        "simplis_prim_vcswitch" => vec![(1, 0, 0), (2, 0, 360), (3, -240, 120), (4, -240, 240)],
        "gnd" | "term" | "modport" => vec![(1, 0, 0)],
        "vcvs" | "vccs" => vec![(1, 0, 0), (2, 0, 360), (3, -240, 0), (4, -240, 360)],
        "vpwl_ea" | "OPAMP_PARAM_V8" | "opamp_param_v8" => {
            vec![(1, 0, 60), (2, 0, 180), (3, 180, 0), (4, 180, 240), (5, 360, 120)]
        }
        "SIMPLIS_DIGI1_COMP_Y" | "simplis_digi1_comp_y" => vec![(1, 360, 120), (2, 0, 60), (3, 0, 180)],
        "SIMPLIS_DIGI1_SRLATCH_1_NONE_Y" | "simplis_digi1_srlatch_1_none_y" => {
            vec![(1, 360, 60), (2, 360, 180), (3, 0, 60), (4, 0, 180)]
        }
        "bode_probe2" => vec![(1, 0, 0), (2, 360, 0)],
        "velopwl_transformer" => vec![(1, 0, 0), (2, 0, 480), (3, 480, 0), (4, 480, 480)],
        "velopwl_summer2" | "velopwl_and2" | "velopwl_or2" | "velopwl_nand2" | "velopwl_nor2"
        | "velopwl_xor2" => vec![(1, 360, 120), (2, 0, 60), (3, 0, 180)],
        "velopwl_summer3" => vec![(1, 360, 120), (2, 0, 40), (3, 0, 120), (4, 0, 200)],
        "velopwl_integrator" | "velopwl_limiter" | "velopwl_gain" | "velopwl_not" => {
            vec![(1, 360, 120), (2, 0, 120)]
        }
        "velopwl_deadtime" => vec![(1, 0, 120), (2, 360, 60), (3, 360, 180)],
        _ => vec![(1, 0, 0)],
    }
}

fn sx_keep(sym: &str) -> BBox {
    match sym {
        "res" => BBox::from_corners(-48, 0, 48, 360),
        "cap" => BBox::from_corners(-72, 0, 72, 240),
        "ind" => BBox::from_corners(0, -72, 480, 72),
        "dio" => BBox::from_corners(-84, 0, 84, 240),
        "dc_source" | "vwave_v2" | "ipwl" | "vpwl_ipwl" | "vpwl_vwave_v2" | "ac_source" => BBox::from_corners(-120, 0, 120, 480),
        "simplis_prim_vcswitch" => BBox::from_corners(-240, 0, 72, 360),
        "gnd" => BBox::from_corners(-120, 0, 120, 192),
        "term" | "modport" => BBox::from_corners(0, -60, 300, 60),
        "vcvs" | "vccs" => BBox::from_corners(-240, 0, 48, 360),
        "vpwl_ea" | "OPAMP_PARAM_V8"
        | "opamp_param_v8"
        | "SIMPLIS_DIGI1_COMP_Y"
        | "simplis_digi1_comp_y"
        | "SIMPLIS_DIGI1_SRLATCH_1_NONE_Y"
        | "simplis_digi1_srlatch_1_none_y" => BBox::from_corners(0, 0, 360, 240),
        "bode_probe2" => BBox::from_corners(0, -60, 360, 60),
        "velopwl_transformer" => BBox::from_corners(0, 0, 480, 480),
        _ => BBox::from_corners(0, 0, 360, 240),
    }
}

fn point_on_ortho(px: i32, py: i32, x1: i32, y1: i32, x2: i32, y2: i32) -> bool {
    if x1 == x2 && px == x1 {
        py >= y1.min(y2) && py <= y1.max(y2)
    } else if y1 == y2 && py == y1 {
        px >= x1.min(x2) && px <= x1.max(x2)
    } else {
        false
    }
}

fn parse_asc(
    content: &str,
) -> (
    Vec<(String, i32, i32, String)>,
    Vec<(i32, i32, i32, i32)>,
    Vec<(i32, i32, String)>,
) {
    let mut symbols = Vec::new();
    let mut wires = Vec::new();
    let mut flags = Vec::new();
    for line in content.lines() {
        let t: Vec<&str> = line.split_whitespace().collect();
        if t.first() == Some(&"SYMBOL") && t.len() >= 5 {
            symbols.push((
                t[1].to_string(),
                t[2].parse().unwrap(),
                t[3].parse().unwrap(),
                t[4].to_string(),
            ));
        } else if t.first() == Some(&"WIRE") && t.len() >= 5 {
            wires.push((
                t[1].parse().unwrap(),
                t[2].parse().unwrap(),
                t[3].parse().unwrap(),
                t[4].parse().unwrap(),
            ));
        } else if t.first() == Some(&"FLAG") && t.len() >= 4 {
            flags.push((t[1].parse().unwrap(), t[2].parse().unwrap(), t[3].to_string()));
        }
    }
    (symbols, wires, flags)
}

fn assert_asc_geometry(name: &str, content: &str) {
    let (symbols, wires, flags) = parse_asc(content);
    assert!(!symbols.is_empty(), "{name}: .asc must emit SYMBOL cards");
    for w in &wires {
        assert!(w.0 == w.2 || w.1 == w.3, "{name}: diagonal WIRE {w:?}");
    }

    // Reconstruct each connected wire group from endpoints. A geometric
    // crossing is a junction only when at least one wire terminates there.
    let mut seen = BTreeSet::new();
    for root in 0..wires.len() {
        if !seen.insert(root) {
            continue;
        }
        let mut stack = vec![root];
        let mut nets = BTreeSet::new();
        while let Some(i) = stack.pop() {
            let a = wires[i];
            let on = |x, y| point_on_ortho(x, y, a.0, a.1, a.2, a.3);
            for (x, y, net) in &flags {
                if on(*x, *y) {
                    nets.insert(net.to_ascii_lowercase());
                }
            }
            for (j, b) in wires.iter().enumerate() {
                if seen.contains(&j) {
                    continue;
                }
                if on(b.0, b.1)
                    || on(b.2, b.3)
                    || point_on_ortho(a.0, a.1, b.0, b.1, b.2, b.3)
                    || point_on_ortho(a.2, a.3, b.0, b.1, b.2, b.3)
                {
                    seen.insert(j);
                    stack.push(j);
                }
            }
        }
        assert_eq!(
            nets.len(),
            1,
            "{name}: wire group {root} has conflicting or missing labels: {nets:?}"
        );
    }

    let mut boxes = Vec::new();
    let mut pins = Vec::new();
    for (sym, x, y, orient) in &symbols {
        boxes.push(transform_bbox(*x, *y, orient, ltspice_keep(sym)));
        for (px, py) in ltspice_pins(sym) {
            pins.push(transform(*x, *y, orient, *px, *py));
        }
    }
    for i in 0..boxes.len() {
        for j in (i + 1)..boxes.len() {
            assert!(
                !boxes[i].overlaps(boxes[j]),
                "{name}: overlapping LTspice symbols {i} {:?} and {j} {:?}",
                boxes[i],
                boxes[j]
            );
        }
    }

    let pin_set: BTreeSet<(i32, i32)> = pins.iter().copied().collect();
    for (x, y, net) in &flags {
        let on_pin = pin_set.contains(&(*x, *y));
        let on_wire = wires.iter().any(|w| point_on_ortho(*x, *y, w.0, w.1, w.2, w.3));
        assert!(
            on_pin || on_wire,
            "{name}: FLAG {net} at ({x},{y}) is not on a pin or wire"
        );
    }

    for (px, py) in &pins {
        let flagged = flags.iter().any(|(x, y, _)| x == px && y == py);
        let wired = wires.iter().any(|w| point_on_ortho(*px, *py, w.0, w.1, w.2, w.3));
        assert!(flagged || wired, "{name}: floating LTspice pin at ({px},{py})");
    }
}

fn parse_kv_line(line: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let ks = i;
        while i < bytes.len() && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        let key = line[ks..i].to_string();
        i += 1;
        if i >= bytes.len() {
            break;
        }
        let val = if bytes[i] == b'"' {
            i += 1;
            let vs = i;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            let v = line[vs..i].to_string();
            if i < bytes.len() {
                i += 1;
            }
            v
        } else {
            let vs = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            line[vs..i].to_string()
        };
        map.insert(key, val);
    }
    map
}

fn assert_sxsch_geometry(name: &str, content: &str) {
    let mut insts: Vec<(String, i32, i32, String)> = Vec::new();
    let mut wires: Vec<(i32, i32, i32, i32)> = Vec::new();
    let mut cur: Option<(String, i32, i32, String)> = None;
    let mut in_wire = false;
    let mut wire_acc: Option<(i32, i32, i32, i32)> = None;
    for raw in content.lines() {
        let line = raw.trim();
        if line == ".Instance" {
            cur = Some((String::new(), 0, 0, "N0".into()));
            continue;
        }
        if line == ".EndInstance" {
            if let Some(c) = cur.take() {
                insts.push(c);
            }
            continue;
        }
        if let Some(c) = cur.as_mut() {
            if line.starts_with("Attributes ") {
                let kv = parse_kv_line(line);
                if let Some(n) = kv.get("name") {
                    c.0 = n.clone();
                }
                if let Some(x) = kv.get("x").and_then(|v| v.parse().ok()) {
                    c.1 = x;
                }
                if let Some(y) = kv.get("y").and_then(|v| v.parse().ok()) {
                    c.2 = y;
                }
                if let Some(o) = kv.get("orient") {
                    c.3 = o.clone();
                }
            }
            continue;
        }
        if line == ".Wire" {
            in_wire = true;
            wire_acc = None;
            continue;
        }
        if line == ".EndWire" {
            if let Some(w) = wire_acc.take() {
                wires.push(w);
            }
            in_wire = false;
            continue;
        }
        if in_wire && line.starts_with("Attributes ") {
            let kv = parse_kv_line(line);
            if let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                kv.get("x1").and_then(|v| v.parse().ok()),
                kv.get("y1").and_then(|v| v.parse().ok()),
                kv.get("x2").and_then(|v| v.parse().ok()),
                kv.get("y2").and_then(|v| v.parse().ok()),
            ) {
                wire_acc = Some((x1, y1, x2, y2));
            }
        }
    }

    assert!(!insts.is_empty(), "{name}: .sxsch must emit instances");
    for w in &wires {
        assert!(w.0 == w.2 || w.1 == w.3, "{name}: diagonal .Wire {w:?}");
    }

    let labels: Vec<_> = content
        .lines()
        .filter_map(|l| l.strip_prefix("Property name=\"NetName\" value=\""))
        .map(|s| s.split('"').next().unwrap())
        .collect();
    assert_eq!(labels.len(), wires.len());
    for (i, a) in wires.iter().enumerate() {
        for (j, b) in wires.iter().enumerate() {
            if labels[i].eq_ignore_ascii_case(labels[j]) {
                continue;
            }
            assert!(
                !point_on_ortho(a.0, a.1, b.0, b.1, b.2, b.3)
                    && !point_on_ortho(a.2, a.3, b.0, b.1, b.2, b.3),
                "{name}: {} {a:?} touching {} {b:?}",
                labels[i],
                labels[j]
            );
        }
    }

    let mut boxes = Vec::new();
    let mut pins = Vec::new();
    for (sym, x, y, orient) in &insts {
        boxes.push((sym.clone(), transform_bbox(*x, *y, orient, sx_keep(sym))));
        for (_, px, py) in sx_pins(sym) {
            pins.push(transform(*x, *y, orient, px, py));
        }
    }
    for i in 0..boxes.len() {
        for j in (i + 1)..boxes.len() {
            assert!(
                !boxes[i].1.overlaps(boxes[j].1),
                "{name}: overlapping .sxsch instances {} {:?} and {} {:?}",
                boxes[i].0,
                boxes[i].1,
                boxes[j].0,
                boxes[j].1
            );
        }
    }
    for (px, py) in &pins {
        let wired = wires.iter().any(|w| point_on_ortho(*px, *py, w.0, w.1, w.2, w.3));
        let coincident = pins.iter().filter(|q| q.0 == *px && q.1 == *py).count() > 1;
        assert!(wired || coincident, "{name}: floating .sxsch pin at ({px},{py})");
    }
}

fn element_kinds(ir: &CircuitIR) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for el in &ir.elements {
        let k = match el {
            Element::Resistor { .. } => "resistor",
            Element::Capacitor { .. } => "capacitor",
            Element::Inductor { .. } => "inductor",
            Element::Vsource { .. } => "vsource",
            Element::Isource { .. } => "isource",
            Element::Diode { .. } => "diode",
            Element::PwlSwitch { .. } => "pwl_switch",
            Element::Transformer { .. } => "transformer",
            Element::Compensator { .. } => "compensator",
            Element::Comparator { .. } => "comparator",
            Element::Sawtooth { .. } => "sawtooth",
            Element::Summer { .. } => "summer",
            Element::Gain { .. } => "gain",
            Element::Integrator { .. } => "integrator",
            Element::Limiter { .. } => "limiter",
            Element::SrLatch { .. } => "sr_latch",
            Element::Deadtime { .. } => "deadtime",
            other => {
                let _ = other;
                "other"
            }
        };
        *m.entry(k.to_string()).or_insert(0) += 1;
    }
    m
}

fn vout_metric(ir: &CircuitIR) -> f64 {
    let net = Netlist::from_ir(ir).unwrap_or_else(|e| panic!("netlist: {e:?}"));
    let pop = solve_pop(&net);
    if pop.converged {
        return pop.metrics.vout_avg;
    }
    let tr = run_transient(&net);
    assert!(tr.converged, "transient must converge");
    tr.metrics.vout_avg
}

fn assert_roundtrip(name: &str, orig: &CircuitIR) {
    let exported = export_sxsch(orig, "sxsch");
    assert!(
        !exported.warnings.iter().any(|w| w.contains("无可用布线")),
        "{name}: {:?}",
        exported.warnings
    );
    assert_sxsch_geometry(name, &exported.content);
    let re = import_sxsch(&exported.content, name).unwrap_or_else(|e| panic!("{name} reimport: {e}"));
    let diags = velopwl_ir::validate(&re.circuit);
    let errs: Vec<_> = diags
        .iter()
        .filter(|d| matches!(d.severity, velopwl_ir::Severity::Error))
        .collect();
    assert!(errs.is_empty(), "{name} reimport validate: {errs:?}");

    for el in &orig.elements {
        let Some(back) = re
            .circuit
            .elements
            .iter()
            .find(|e| e.id().eq_ignore_ascii_case(el.id()))
        else {
            panic!("{name}: missing element {}", el.id());
        };
        let from = serde_json::to_value(el).unwrap();
        let to = serde_json::to_value(back).unwrap();
        for key in [
            "kind", "p", "n", "out", "in", "ins", "set", "reset", "anode", "cathode", "inp", "inn", "vref",
            "vfb", "p1", "n1", "p2", "n2", "out_hi", "out_lo", "out_bar",
        ] {
            if from[key].to_string().to_lowercase() != to[key].to_string().to_lowercase() {
                panic!("{name}: {} {key} {} => {}", el.id(), from[key], to[key]);
            }
        }
    }
    let orig_kinds = element_kinds(orig);
    let re_kinds = element_kinds(&re.circuit);
    for key in [
        "resistor",
        "capacitor",
        "inductor",
        "diode",
        "pwl_switch",
        "transformer",
        "compensator",
        "comparator",
        "sawtooth",
        "summer",
        "gain",
        "integrator",
        "limiter",
        "sr_latch",
        "deadtime",
    ] {
        let a = orig_kinds.get(key).copied().unwrap_or(0);
        let b = re_kinds.get(key).copied().unwrap_or(0);
        assert!(
            b >= a,
            "{name}: round-trip lost {key}: orig={a} reimport={b} kinds={re_kinds:?}"
        );
    }

    let v0 = vout_metric(orig);
    let v1 = vout_metric(&re.circuit);
    let tol = (v0.abs() * 0.001).max(0.001);
    assert!(
        (v0 - v1).abs() <= tol,
        "{name}: round-trip Vout mismatch orig={v0:.4} re={v1:.4} tol={tol:.4}"
    );
}

fn wizard(topology: &str, vin: f64, vout: f64) -> CircuitIR {
    let spec = DesignSpec {
        preferred_series: None,
        topology: topology.into(),
        vin,
        vout,
        iout: 2.0,
        fsw_hz: 200_000.0,
        max_ripple_pct: 1.0,
        target_pm_deg: 55.0,
        target_fc_hz: None,
        load_step_pct: 25.0,
        r1_ohm: 10_000.0,
        run_monte_carlo: false,
        mc_samples: 4,
        name: Some(format!("wiz-{topology}")),
    };
    synthesize_converter(&spec)
        .unwrap_or_else(|e| panic!("wizard {topology}: {e}"))
        .circuit
}

fn all_circuits() -> Vec<(String, CircuitIR)> {
    let mut out = Vec::new();
    for (name, raw) in EXAMPLES {
        let ir: CircuitIR = serde_json::from_str(raw).unwrap();
        out.push(((*name).to_string(), ir));
    }
    let cot: CircuitIR = serde_json::from_str(COT_BUCK).unwrap();
    out.push(("cot_buck".into(), cot));
    out.push((
        "cot_3v3".into(),
        serde_json::from_str(include_str!("../../../examples/cot_buck_12v3v3.circuit.json")).unwrap(),
    ));
    out.push(("wizard_buck".into(), wizard("buck", 12.0, 5.0)));
    out.push(("wizard_boost".into(), wizard("boost", 12.0, 24.0)));
    out.push(("wizard_flyback".into(), wizard("flyback", 48.0, 12.0)));
    out
}

#[test]
fn issue31_asc_connectivity_and_zero_overlap_all_circuits() {
    for (name, ir) in all_circuits() {
        let asc = export_ltspice_asc(&ir);
        assert!(asc.content.starts_with("Version 4\n"), "{name}");
        assert!(
            asc.content.contains("WIRE "),
            "{name}: .asc must emit real WIRE segments"
        );
        assert_asc_geometry(&name, &asc.content);
    }
}

#[test]
fn issue31_sxsch_connectivity_overlap_and_roundtrip_all_circuits() {
    for (name, ir) in all_circuits() {
        let sx = export_sxsch(&ir, "sxsch");
        assert!(
            sx.content.contains(".Wire"),
            "{name}: .sxsch must emit real .Wire segments"
        );
        assert_roundtrip(&name, &ir);
    }
}

#[test]
fn issue31_honors_layout_rotation_pin_geometry() {
    let mut ir: CircuitIR = serde_json::from_str(EXAMPLES[0].1).expect("parse buck");
    ir.layout.insert(
        "L1".into(),
        ElementLayout {
            x: Some(200.0),
            y: Some(200.0),
            rot: 90,
            flip_x: false,
            flip_y: false,
            pinned: false,
        },
    );
    ir.layout.insert(
        "R1".into(),
        ElementLayout {
            x: Some(400.0),
            y: Some(200.0),
            rot: 180,
            flip_x: false,
            flip_y: false,
            pinned: false,
        },
    );
    let asc = export_ltspice_asc(&ir);
    assert!(asc.content.contains("SYMBOL ind") && asc.content.contains(" R90"));
    assert!(asc.content.contains("SYMBOL res") && asc.content.contains(" R180"));
    assert_asc_geometry("rotated_buck", &asc.content);

    let sx = export_sxsch(&ir, "sxsch");
    assert!(
        sx.content.contains("orient=N90"),
        "sxsch must honor layout.rot=90"
    );
    assert!(
        sx.content.contains("orient=N180"),
        "sxsch must honor layout.rot=180"
    );
    assert_sxsch_geometry("rotated_buck_sx", &sx.content);
}

#[test]
fn multi_input_symbols_preserve_each_net_and_weight() {
    let mut ir: CircuitIR = serde_json::from_str(EXAMPLES[0].1).unwrap();
    let ins = vec![
        "vin".to_string(),
        "sw".to_string(),
        "vout".to_string(),
        "vin".to_string(),
    ];
    let weights = vec![1., -2., 0.25, 3.];
    ir.elements.push(Element::Summer {
        id: "SUM4".into(),
        out: "sum_out".into(),
        ins: ins.clone(),
        weights: weights.clone(),
    });
    ir.elements.push(Element::Xor {
        id: "XOR4".into(),
        out: "xor_out".into(),
        ins: ins.clone(),
        vth: 0.5,
        voh: 1.,
        vol: 0.,
    });
    let deck = export_sxsch(&ir, "sxsch");
    assert!(deck.content.contains("order=5 x=0 y=420"));
    let result = import_sxsch(&deck.content, "fan_in").unwrap();
    for id in ["SUM4", "XOR4"] {
        let element = result.circuit.elements.iter().find(|e| e.id() == id).unwrap();
        let actual = match element {
            Element::Summer { ins, weights: w, .. } => {
                assert_eq!(w, &weights);
                ins
            }
            Element::Xor { ins, .. } => ins,
            _ => panic!("unexpected element {element:?}"),
        };
        assert_eq!(
            actual.iter().map(|s| s.to_ascii_lowercase()).collect::<Vec<_>>(),
            ins
        );
    }
}
