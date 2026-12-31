use serde_json::{json, Value};
use velopwl_ir::model::CircuitIR;
use velopwl_ir::validate;

const CCM: &str = include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json");
const DCM: &str = include_str!("../../../examples/m1_buck_12v5v_dcm.circuit.json");

fn parse(s: &str) -> CircuitIR {
    serde_json::from_str(s).expect("CircuitIR parse")
}
fn codes(d: &[velopwl_ir::Diagnostic]) -> Vec<String> {
    d.iter().map(|x| x.code.clone()).collect()
}
fn has(d: &[velopwl_ir::Diagnostic], c: &str) -> bool {
    d.iter().any(|x| x.code == c)
}

fn base_valid() -> Value {
    serde_json::from_str(CCM).unwrap()
}

#[test]
fn m0_ccm_example_is_clean() {
    let ir = parse(CCM);
    let d = validate(&ir);
    assert!(d.is_empty(), "unexpected diagnostics: {:?}", codes(&d));
    assert_eq!(ir.schema_version, "0.1.0");
    assert_eq!(ir.analyses.len(), 1);
    assert_eq!(ir.nodes.len(), 4);
    assert_eq!(ir.elements.len(), 6);
}

#[test]
fn m0_dcm_example_is_clean() {
    let ir = parse(DCM);
    let d = validate(&ir);
    assert!(d.is_empty(), "unexpected diagnostics: {:?}", codes(&d));
}

#[test]
fn e001_duplicate_node() {
    let mut v = base_valid();
    v["nodes"].as_array_mut().unwrap().push(json!("gnd"));
    let d = validate(&serde_json::from_value::<CircuitIR>(v).unwrap());
    assert!(has(&d, "IR-E001"), "{:?}", codes(&d));
}

#[test]
fn e002_unknown_node() {
    let mut v = base_valid();
    for e in v["elements"].as_array_mut().unwrap() {
        if e["id"] == "R1" {
            e["n"] = json!("nowhere");
        }
    }
    let d = validate(&serde_json::from_value::<CircuitIR>(v).unwrap());
    assert!(has(&d, "IR-E002"), "{:?}", codes(&d));
}

#[test]
fn e002_self_loop() {
    let mut v = base_valid();
    for e in v["elements"].as_array_mut().unwrap() {
        if e["id"] == "R1" {
            e["n"] = json!("vout");
        }
    }
    let d = validate(&serde_json::from_value::<CircuitIR>(v).unwrap());
    assert!(has(&d, "IR-E002"), "{:?}", codes(&d));
}

#[test]
fn e004_orphan_node() {
    let mut v = base_valid();
    v["nodes"].as_array_mut().unwrap().push(json!("orphan"));
    let d = validate(&serde_json::from_value::<CircuitIR>(v).unwrap());
    assert!(has(&d, "IR-E004"), "{:?}", codes(&d));
}

#[test]
fn e005_floating_node() {
    let v = json!({
      "schemaVersion": "0.1.0",
      "nodes": ["gnd", "iso", "a"],
      "ground": "gnd",
      "elements": [
        {"id": "R1", "kind": "resistor", "p": "iso", "n": "a", "r": 1.0}
      ],
      "analyses": [{"id": "t", "kind": "transient", "tEnd": 1e-3}]
    });
    let d = validate(&serde_json::from_value::<CircuitIR>(v).unwrap());
    assert!(has(&d, "IR-E005"), "{:?}", codes(&d));
}

#[test]
fn e006_voltage_source_loop() {
    let mut v = base_valid();
    v["elements"].as_array_mut().unwrap().push(json!(
        {"id": "V2", "kind": "vsource", "p": "vin", "n": "gnd",
         "waveform": {"type": "dc", "value": 1.0}}
    ));
    let d = validate(&serde_json::from_value::<CircuitIR>(v).unwrap());
    assert!(has(&d, "IR-E006"), "{:?}", codes(&d));
}

#[test]
fn e007_capacitor_loop() {
    let mut v = base_valid();
    v["elements"].as_array_mut().unwrap().push(json!(
        {"id": "C2", "kind": "capacitor", "p": "vout", "n": "gnd", "c": 1e-6}
    ));
    let d = validate(&serde_json::from_value::<CircuitIR>(v).unwrap());
    assert!(has(&d, "IR-E007"), "{:?}", codes(&d));
}

#[test]
fn e008_inductor_current_source_cutset() {
    let v = json!({
      "schemaVersion": "0.1.0",
      "nodes": ["gnd", "a", "b"],
      "ground": "gnd",
      "elements": [
        {"id": "L1", "kind": "inductor", "p": "a", "n": "b", "l": 1e-6},
        {"id": "I1", "kind": "isource", "p": "a", "n": "b",
         "waveform": {"type": "dc", "value": 1.0}}
      ],
      "analyses": [{"id": "t", "kind": "transient", "tEnd": 1e-3}]
    });
    let d = validate(&serde_json::from_value::<CircuitIR>(v).unwrap());
    assert!(has(&d, "IR-E008"), "{:?}", codes(&d));
}

#[test]
fn e009_bad_capacitance() {
    let mut v = base_valid();
    for e in v["elements"].as_array_mut().unwrap() {
        if e["id"] == "C1" {
            e["c"] = json!(-1.0);
        }
    }
    let d = validate(&serde_json::from_value::<CircuitIR>(v).unwrap());
    assert!(has(&d, "IR-E009"), "{:?}", codes(&d));
}

#[test]
fn e011_unknown_parameter() {
    let mut v = base_valid();
    for e in v["elements"].as_array_mut().unwrap() {
        if e["id"] == "R1" {
            e["r"] = json!("$NoSuchParam");
        }
    }
    let d = validate(&serde_json::from_value::<CircuitIR>(v).unwrap());
    assert!(has(&d, "IR-E011"), "{:?}", codes(&d));
}

#[test]
fn e010_bad_transient_domain() {
    let mut v = base_valid();
    v["analyses"][0]["tEnd"] = json!(0.0);
    v["analyses"][0]["hMin"] = json!(1e-3);
    v["analyses"][0]["hMax"] = json!(1e-6);
    let d = validate(&serde_json::from_value::<CircuitIR>(v).unwrap());
    assert!(has(&d, "IR-E010"), "{:?}", codes(&d));
}

#[test]
fn e009_nan_resistance_is_rejected() {
    let mut ir = parse(CCM);
    for e in &mut ir.elements {
        if let velopwl_ir::Element::Resistor { id, r, .. } = e {
            if id == "R1" {
                *r = velopwl_ir::NumExpr::Number(f64::NAN);
            }
        }
    }
    let d = validate(&ir);
    assert!(
        has(&d, "IR-E011") || has(&d, "IR-E009"),
        "NaN resistance must be rejected: {:?}",
        codes(&d)
    );
}

#[test]
fn e009_zero_diode_ron_is_rejected() {
    let mut v = base_valid();
    for e in v["elements"].as_array_mut().unwrap() {
        if e["id"] == "D1" {
            e["ron"] = json!(0.0);
        }
    }
    let d = validate(&serde_json::from_value::<CircuitIR>(v).unwrap());
    assert!(has(&d, "IR-E009"), "{:?}", codes(&d));
}

#[test]
fn e009_limiter_lo_gt_hi_is_rejected() {
    let mut ir = parse(CCM);
    ir.signals.push("lim_out".into());
    ir.elements.push(velopwl_ir::Element::Limiter {
        id: "LIM1".into(),
        out: "lim_out".into(),
        input: "vout".into(),
        lo: velopwl_ir::NumExpr::Number(1.0),
        hi: velopwl_ir::NumExpr::Number(0.0),
    });
    let d = validate(&ir);
    assert!(has(&d, "IR-E009"), "{:?}", codes(&d));
}

#[test]
fn e010_nan_transient_bounds_are_rejected() {
    let mut ir = parse(CCM);
    if let velopwl_ir::Analysis::Transient(t) = &mut ir.analyses[0] {
        t.h_max = f64::NAN;
        t.h_min = 1e-12;
    }
    let d = validate(&ir);
    assert!(has(&d, "IR-E010"), "{:?}", codes(&d));
}

#[test]
fn schema_generation_is_stable_and_has_defs() {
    let s = velopwl_ir::schema::circuit_ir_schema();
    assert!(s.is_object());
    let txt = s.to_string();
    assert!(txt.contains("CircuitIR"), "schema title missing");
    let s2 = velopwl_ir::schema::circuit_ir_schema();
    assert_eq!(s, s2);
}

#[test]
fn m11_net_label_transform_and_subcircuit_workflow() {
    let mut ir = parse(CCM);
    // 1. Add a wireless NetLabel port referencing existing net `vout`
    velopwl_ir::edit::add_element(
        &mut ir,
        json!({"id": "LBL1", "kind": "net_label", "net": "vout", "role": "out"}),
    )
    .expect("add net_label");
    let d = validate(&ir);
    assert!(d.is_empty(), "NetLabel should validate cleanly: {:?}", codes(&d));

    // 2. Transform element: rotate 90°, flip X, position (320, 128)
    velopwl_ir::edit::transform_element(
        &mut ir,
        "L1",
        Some(320.0),
        Some(128.0),
        Some(90),
        Some(true),
        None,
    )
    .expect("transform L1");
    let lay = ir.layout.get("L1").expect("layout entry");
    assert_eq!(lay.x, Some(320.0));
    assert_eq!(lay.y, Some(128.0));
    assert_eq!(lay.rot, 90);
    assert!(lay.flip_x);

    // 3. Group L1 + C1 into a collapsible subcircuit, expand it, then ungroup it
    let members = vec!["L1".to_string(), "C1".to_string()];
    let msg = velopwl_ir::edit::manage_subcircuit(
        &mut ir,
        "group",
        None,
        Some("LC Output Filter"),
        Some(&members),
        Some(true),
    )
    .expect("group subcircuit");
    assert!(msg.contains("SUB1"), "unexpected msg: {msg}");
    assert_eq!(ir.groups.len(), 1);
    let gid = ir.groups[0].id.clone();
    assert_eq!(gid, "SUB1");
    assert!(ir.groups[0].collapsed);

    velopwl_ir::edit::manage_subcircuit(&mut ir, "expand", Some(&gid), None, None, None)
        .expect("expand subcircuit");
    assert!(!ir.groups[0].collapsed);

    velopwl_ir::edit::manage_subcircuit(&mut ir, "ungroup", Some(&gid), None, None, None)
        .expect("ungroup subcircuit");
    assert!(ir.groups.is_empty());
}

#[test]
fn allow_voltage_sensing_but_reject_conflicting_signal_drivers() {
    let mut v = base_valid();
    v["signals"] = json!(["sense"]);
    v["elements"].as_array_mut().unwrap().push(
        json!({"kind":"gain","id":"A1","in":"sw","out":"sense","k":1.0}),
    );
    let check = |value: &Value| validate(&serde_json::from_value::<CircuitIR>(value.clone()).unwrap());
    assert!(check(&v).is_empty());
    v["elements"].as_array_mut().unwrap().push(
        json!({"kind":"gain","id":"A2","in":"vout","out":"sense","k":1.0}),
    );
    assert!(check(&v).iter().any(|d| d.message.contains("multiple drivers")));
    v["elements"].as_array_mut().unwrap().last_mut().unwrap()["out"] = json!("vin");
    assert!(check(&v).iter().any(|d| d.message.contains("electrical node")));
}
