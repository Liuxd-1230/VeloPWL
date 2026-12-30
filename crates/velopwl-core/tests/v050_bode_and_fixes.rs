use velopwl_core::ac::{
    sweep_audio_susceptibility, sweep_bode_probe_loop_gain, sweep_control_to_output,
    sweep_output_impedance, AcOptions,
};
use velopwl_core::netlist::Netlist;
use velopwl_core::pop::{solve_pop_with, PopOptions};
use velopwl_core::stability::analyze_stability;
use velopwl_core::transient::run_transient;
use velopwl_ir::CircuitIR;

fn parse_ir(s: &str) -> CircuitIR {
    let ir: CircuitIR = serde_json::from_str(s).expect("valid IR json");
    let diags = velopwl_ir::validate(&ir);
    assert!(diags.is_empty(), "IR validation errors: {diags:?}");
    ir
}

fn buck_ccm_ir() -> CircuitIR {
    parse_ir(
        r#"{
          "schemaVersion": "0.1.0",
          "nodes": ["gnd", "vin", "sw", "vout"],
          "ground": "gnd",
          "elements": [
            {"id": "V1", "kind": "vsource", "p": "vin", "n": "gnd", "waveform": {"type": "dc", "value": 12.0}},
            {"id": "S1", "kind": "pwl_switch", "p": "vin", "n": "sw",
             "on": {"r": 0.02}, "off": {"r": 1e7},
             "control": {"type": "clock", "freq": 200000.0, "duty": 0.42, "phaseDeg": 0.0}},
            {"id": "D1", "kind": "diode", "anode": "gnd", "cathode": "sw", "vf": 0.4, "ron": 0.02, "roff": 1e7},
            {"id": "L1", "kind": "inductor", "p": "sw", "n": "vout", "l": 47e-6, "dcr": 0.05, "ic": 2.0},
            {"id": "C1", "kind": "capacitor", "p": "vout", "n": "gnd", "c": 220e-6, "esr": 0.03, "ic": 5.0},
            {"id": "R1", "kind": "resistor", "p": "vout", "n": "gnd", "r": 2.5}
          ],
          "analyses": [{"id": "tran", "kind": "transient", "tStart": 0.0, "tEnd": 2e-4, "hMax": 50e-9}]
        }"#,
    )
}

#[test]
fn middlebrook_bode_probe_loop_gain_matches_and_is_polarity_invariant() {
    let make_ir = |p_net: &str, n_net: &str| {
        parse_ir(&format!(
            r#"{{
              "schemaVersion": "0.1.0",
              "nodes": ["gnd", "vin", "sw", "vout", "vfb", "vref"],
              "signals": ["vcomp", "ramp", "gate"],
              "ground": "gnd",
              "elements": [
                {{"id": "V1", "kind": "vsource", "p": "vin", "n": "gnd", "waveform": {{"type": "dc", "value": 12.0}}}},
                {{"id": "S1", "kind": "pwl_switch", "p": "vin", "n": "sw",
                 "on": {{"r": 0.02}}, "off": {{"r": 1e7}},
                 "control": {{"type": "signal", "signal": "gate", "vth": 2.5}}}},
                {{"id": "D1", "kind": "diode", "anode": "gnd", "cathode": "sw", "vf": 0.4, "ron": 0.02, "roff": 1e7}},
                {{"id": "L1", "kind": "inductor", "p": "sw", "n": "vout", "l": 47e-6, "dcr": 0.03, "ic": 2.0}},
                {{"id": "C1", "kind": "capacitor", "p": "vout", "n": "gnd", "c": 220e-6, "esr": 0.025, "ic": 5.0}},
                {{"id": "R1", "kind": "resistor", "p": "vout", "n": "gnd", "r": 2.5}},
                {{"id": "VAC1", "kind": "ac_source", "p": "{p_net}", "n": "{n_net}", "sourceType": "voltage", "acMag": 1.0}},
                {{"id": "BP1", "kind": "bode_probe", "num": "vout", "den": "vfb", "source": "VAC1"}},
                {{"id": "VREF", "kind": "vsource", "p": "vref", "n": "gnd", "waveform": {{"type": "dc", "value": 5.0}}}},
                {{"id": "COMP1", "kind": "compensator", "comp_type": "type3",
                 "vref": "vref", "vfb": "vfb", "out": "vcomp",
                 "f_ugf": 1000.0, "f_z1": 1200.0, "f_p1": 25000.0, "f_z2": 1800.0, "f_p2": 60000.0,
                 "lo": 0.05, "hi": 0.95, "ic": 0.45}},
                {{"id": "RAMP1", "kind": "sawtooth", "out": "ramp", "freq": 200000.0, "amp": 1.0, "offset": 0.0}},
                {{"id": "CMP1", "kind": "comparator", "inp": "vcomp", "inn": "ramp", "out": "gate", "voh": 5.0, "vol": 0.0, "hyst": 0.002}}
              ],
              "analyses": [{{"id": "tran", "kind": "transient", "tStart": 0.0, "tEnd": 2e-4, "hMax": 50e-9}}]
            }}"#
        ))
    };

    let net_a = Netlist::from_ir(&make_ir("vfb", "vout")).unwrap();
    let pop_a = solve_pop_with(&net_a, &PopOptions::default());
    assert!(pop_a.converged, "POP with AcSource failed: {:?}", pop_a.diagnostics);
    assert!(
        (pop_a.metrics.vout_avg - 5.0).abs() < 0.05,
        "AcSource must be 0V DC short: vout={}",
        pop_a.metrics.vout_avg
    );

    let opt = AcOptions {
        f_start: 100.0,
        f_stop: 80_000.0,
        points_per_decade: 30,
        ..AcOptions::default()
    };
    let ac_a = sweep_bode_probe_loop_gain(&net_a, &pop_a, Some("BP1"), &opt);
    assert!(ac_a.converged, "BodeProbe sweep failed: {:?}", ac_a.diagnostics);
    let fc_a = ac_a.fc_hz.expect("expected crossover frequency fc");
    let pm_a = ac_a.phase_margin_deg.expect("expected phase margin PM");
    assert!(
        fc_a > 2_000.0 && fc_a < 40_000.0,
        "unexpected Middlebrook fc: {fc_a}"
    );
    assert!(
        pm_a > 25.0 && pm_a < 105.0,
        "unexpected Middlebrook PM: {pm_a}"
    );

    // Reverse AcSource polarity (p=vout, n=vfb): Middlebrook ratio -V(num)/V(den) must be invariant!
    let net_b = Netlist::from_ir(&make_ir("vout", "vfb")).unwrap();
    let pop_b = solve_pop_with(&net_b, &PopOptions::default());
    assert!(pop_b.converged);
    let ac_b = sweep_bode_probe_loop_gain(&net_b, &pop_b, Some("BP1"), &opt);
    assert!(ac_b.converged);
    let fc_b = ac_b.fc_hz.unwrap();
    let pm_b = ac_b.phase_margin_deg.unwrap();
    assert!(
        (fc_a - fc_b).abs() / fc_a < 0.02,
        "polarity invariance broken on fc: {fc_a} vs {fc_b}"
    );
    assert!(
        (pm_a - pm_b).abs() < 1.0,
        "polarity invariance broken on PM: {pm_a} vs {pm_b}"
    );
}

#[test]
fn gvg_and_zout_sweeps_match_buck_physics_issue_12() {
    let ir = buck_ccm_ir();
    let net = Netlist::from_ir(&ir).unwrap();
    let pop = solve_pop_with(&net, &PopOptions::default());
    assert!(pop.converged);

    let opt = AcOptions {
        f_start: 10.0,
        f_stop: 80_000.0,
        points_per_decade: 25,
        ..AcOptions::default()
    };

    // Audio susceptibility Gvg = Vout/Vin: at DC ≈ D = 0.42 => 20*log10(0.42) ≈ -7.54 dB
    let gvg = sweep_audio_susceptibility(&net, &pop, Some("V1"), Some("vout"), &opt);
    assert!(gvg.converged, "Gvg failed: {:?}", gvg.diagnostics);
    assert!(
        (gvg.dc_gain_db - (-7.54)).abs() < 1.2,
        "expected Buck Gvg DC gain near -7.5 dB, got {:.2} dB",
        gvg.dc_gain_db
    );
    assert!(
        gvg.points[0].phase_deg.abs() < 15.0,
        "expected Buck Gvg DC phase near 0 deg, got {:.1}",
        gvg.points[0].phase_deg
    );

    // Output impedance Zout = -Vout/Iload: at DC ≈ Rload || (DCR + R_sw) ≈ 70 mΩ (-23 dBΩ), positive real
    let zout = sweep_output_impedance(&net, &pop, None, Some("vout"), &opt);
    assert!(zout.converged, "Zout failed: {:?}", zout.diagnostics);
    assert!(
        zout.points[0].re > 0.01 && zout.points[0].re < 0.3,
        "expected positive real DC Zout in (10 mΩ, 300 mΩ), got {:.4} Ω",
        zout.points[0].re
    );
    assert!(
        zout.max_mag_db > zout.dc_gain_db + 3.0,
        "expected LC resonant peak in open-loop Zout (dc={:.2} dBΩ, peak={:.2} dBΩ)",
        zout.dc_gain_db,
        zout.max_mag_db
    );
}

#[test]
fn ac_nyquist_aliasing_warning_and_valid_band_extraction_issue_10() {
    let ir = buck_ccm_ir();
    let net = Netlist::from_ir(&ir).unwrap();
    let pop = solve_pop_with(&net, &PopOptions::default());
    assert!(pop.converged);

    // fsw = 200 kHz => Nyquist = 100 kHz. Sweep beyond Nyquist to 160 kHz!
    let opt = AcOptions {
        f_start: 100.0,
        f_stop: 160_000.0,
        points_per_decade: 25,
        ..AcOptions::default()
    };
    let ac = sweep_control_to_output(&net, &pop, &opt);
    assert!(ac.converged, "Nyquist warning must not mark AC as unconverged");
    assert_eq!(ac.nyquist_hz.map(|x| x.round()), Some(100_000.0));
    assert!(ac.aliased_beyond_nyquist);
    assert!(
        ac.diagnostics.iter().any(|d| d.code == "AC-NYQUIST-ALIAS"),
        "expected AC-NYQUIST-ALIAS warning, got: {:?}",
        ac.diagnostics
    );
    if let Some(fc) = ac.fc_hz {
        assert!(
            fc <= 100_010.0,
            "fc must be extracted strictly within f <= fsw/2, got {fc}"
        );
    }
}

#[test]
fn inverting_buck_boost_unwraps_from_minus_180_and_detects_rhpz_issue_19() {
    // Classic Inverting Buck-Boost: Vin = +12V, D = 0.5 -> Vout ≈ -12V, with RHPZ!
    // S1 connects vin -> sw; L1 connects sw -> gnd; D1 conducts from vout -> sw when S1 is off.
    let ir = parse_ir(
        r#"{
          "schemaVersion": "0.1.0",
          "nodes": ["gnd", "vin", "sw", "vout"],
          "ground": "gnd",
          "elements": [
            {"id": "V1", "kind": "vsource", "p": "vin", "n": "gnd", "waveform": {"type": "dc", "value": 12.0}},
            {"id": "S1", "kind": "pwl_switch", "p": "vin", "n": "sw",
             "on": {"r": 0.02}, "off": {"r": 1e7},
             "control": {"type": "clock", "freq": 200000.0, "duty": 0.50, "phaseDeg": 0.0}},
            {"id": "L1", "kind": "inductor", "p": "sw", "n": "gnd", "l": 100e-6, "dcr": 0.05, "ic": 4.0},
            {"id": "D1", "kind": "diode", "anode": "vout", "cathode": "sw", "vf": 0.4, "ron": 0.02, "roff": 1e7},
            {"id": "C1", "kind": "capacitor", "p": "vout", "n": "gnd", "c": 220e-6, "esr": 0.02, "ic": -11.5},
            {"id": "R1", "kind": "resistor", "p": "vout", "n": "gnd", "r": 6.0}
          ],
          "analyses": [{"id": "tran", "kind": "transient", "tStart": 0.0, "tEnd": 3e-4, "hMax": 50e-9}]
        }"#,
    );
    let net = Netlist::from_ir(&ir).unwrap();
    let pop = solve_pop_with(&net, &PopOptions::default());
    assert!(pop.converged, "Inverting Buck-Boost POP failed: {:?}", pop.diagnostics);
    assert!(
        pop.metrics.vout_avg < -10.0 && pop.metrics.vout_avg > -13.0,
        "expected inverting Vout ≈ -11.5V, got {}",
        pop.metrics.vout_avg
    );

    let opt = AcOptions {
        f_start: 10.0,
        f_stop: 80_000.0,
        points_per_decade: 30,
        ..AcOptions::default()
    };
    let ac = sweep_control_to_output(&net, &pop, &opt);
    assert!(ac.converged, "Inverting Buck-Boost AC failed: {:?}", ac.diagnostics);
    let dc_phase = ac.points[0].phase_deg;
    assert!(
        dc_phase < -160.0 && dc_phase > -200.0,
        "inverting Buck-Boost DC phase must start near -180 deg (not +180 deg), got {dc_phase:.2}"
    );
    let stab = analyze_stability(&net, &pop, Some(("gvd", &ac)));
    let ac_sum = stab.ac_summary.expect("ac_summary present");
    assert!(
        ac_sum.min_phase_deg < -360.0,
        "expected LC + RHPZ phase below -360 deg, got {:.1}",
        ac_sum.min_phase_deg
    );
    assert!(
        ac_sum.rhpz_suspected,
        "expected rhpz_suspected=true for inverting Buck-Boost (min_phase={:.1})",
        ac_sum.min_phase_deg
    );
    if let Some(pm) = ac.phase_margin_deg {
        assert!(
            pm < 0.0,
            "inverting plant with >180 deg lag must not report bogus positive PM (+152 deg), got {pm:.2}"
        );
    }
}

#[test]
fn sub_cycle_transient_cold_start_marks_efficiency_invalid_issue_23() {
    let mut ir = buck_ccm_ir();
    if let velopwl_ir::Analysis::Transient(ta) = &mut ir.analyses[0] {
        // 200 kHz => T = 5 us. Run only 1 us (0.2 cycles)!
        ta.t_start = 0.0;
        ta.t_end = 1e-6;
        ta.h_max = 20e-9;
    }
    let net = Netlist::from_ir(&ir).unwrap();
    let tr = run_transient(&net);
    assert!(tr.converged);
    assert!(
        !tr.metrics.efficiency_valid,
        "sub-cycle cold start must not claim efficiency_valid=true"
    );
    assert_eq!(tr.metrics.window_status, "insufficient_cycles");
}
