use velopwl_importer::{export_sxsch, import_sxsch};
use velopwl_ir::{CircuitIR, Element};

#[test]
fn sxsch_external_simplis_value_edit_overrides_stale_velopwl_clk_issue_22() {
    let ir: CircuitIR = serde_json::from_str(
        r#"{
          "schemaVersion": "0.1.0",
          "meta": {"name": "clk-edit-test"},
          "nodes": ["gnd", "vin", "sw", "vout"],
          "ground": "gnd",
          "elements": [
            {"id": "V1", "kind": "vsource", "p": "vin", "n": "gnd", "waveform": {"type": "dc", "value": 12.0}},
            {"id": "S1", "kind": "pwl_switch", "p": "vin", "n": "sw",
             "on": {"r": 0.02}, "off": {"r": 1e7},
             "control": {"type": "clock", "freq": 200000.0, "duty": 0.42, "phaseDeg": 0.0}},
            {"id": "D1", "kind": "diode", "anode": "gnd", "cathode": "sw", "vf": 0.4, "ron": 0.02, "roff": 1e7},
            {"id": "L1", "kind": "inductor", "p": "sw", "n": "vout", "l": 47e-6},
            {"id": "C1", "kind": "capacitor", "p": "vout", "n": "gnd", "c": 220e-6},
            {"id": "R1", "kind": "resistor", "p": "vout", "n": "gnd", "r": 2.5}
          ],
          "analyses": [{"id": "tran", "kind": "transient", "tEnd": 1e-4}]
        }"#,
    )
    .unwrap();

    let exported = export_sxsch(&ir, "sxsch");
    assert!(exported.content.contains("VELOPWL_CLK"));

    // Simulate user editing SIMPLIS_VALUE externally in SIMetrix/SIMPLIS (200kHz -> 500kHz)
    // while leaving the hidden VELOPWL_CLK property untouched:
    let edited = exported
        .content
        .replace("_FREQ=2.000000e5", "_FREQ=5.000000e5")
        .replace("_PWIDTH=2.100000e-6", "_PWIDTH=6.000000e-7");
    assert_ne!(edited, exported.content);

    let reimp = import_sxsch(&edited, "edited.sxsch").expect("re-import succeeds");
    assert!(
        reimp.warnings.iter().any(|w| w.contains("VELOPWL_CLK")),
        "expected warning about stale VELOPWL_CLK, got: {:?}",
        reimp.warnings
    );
    // The edited 500 kHz pulse source must be preserved instead of silently reverting to 200 kHz!
    let has_500k_pulse = reimp.circuit.elements.iter().any(|e| match e {
        Element::Vsource {
            waveform: velopwl_ir::Waveform::Pulse { period, .. },
            ..
        } => {
            let per = period.eval(&reimp.circuit.parameters).unwrap_or(0.0);
            per > 0.0 && ((1.0 / per) - 500_000.0).abs() < 1e3
        }
        _ => false,
    });
    assert!(
        has_500k_pulse,
        "external SIMPLIS_VALUE frequency edit to 500 kHz must take precedence over stale VELOPWL_CLK"
    );
}

#[test]
fn sxsch_ac_source_and_bode_probe_roundtrip() {
    let ir: CircuitIR = serde_json::from_str(
        r#"{
          "schemaVersion": "0.1.0",
          "meta": {"name": "bode-rt"},
          "nodes": ["gnd", "vout", "vfb"],
          "ground": "gnd",
          "elements": [
            {"id": "R1", "kind": "resistor", "p": "vout", "n": "gnd", "r": 10.0},
            {"id": "VAC1", "kind": "ac_source", "p": "vfb", "n": "vout", "sourceType": "voltage", "acMag": 1.0, "acPhaseDeg": 0.0},
            {"id": "BP1", "kind": "bode_probe", "num": "vout", "den": "vfb", "source": "VAC1"}
          ],
          "analyses": [{"id": "tran", "kind": "transient", "tEnd": 1e-4}]
        }"#,
    )
    .unwrap();

    let exported = export_sxsch(&ir, "sxsch");
    assert!(exported.content.contains("name=\"ac_source\""));
    assert!(exported.content.contains("name=\"bode_probe2\""));

    let reimp = import_sxsch(&exported.content, "bode-rt.sxsch").expect("re-import ok");
    let has_ac = reimp.circuit.elements.iter().any(|e| matches!(e, Element::AcSource { id, .. } if id == "VAC1"));
    let has_bp = reimp.circuit.elements.iter().any(|e| matches!(e, Element::BodeProbe { id, num, den, source } if id == "BP1" && num == "vout" && den == "vfb" && source.as_deref() == Some("VAC1")));
    assert!(has_ac, "expected AcSource VAC1 after round-trip: {:?}", reimp.circuit.elements);
    assert!(has_bp, "expected BodeProbe BP1 after round-trip: {:?}", reimp.circuit.elements);
}
