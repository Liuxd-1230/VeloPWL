use velopwl_core::ac::{sweep_control_to_output, sweep_loop_gain, AcOptions};
use velopwl_core::netlist::Netlist;
use velopwl_core::pop::{solve_pop, solve_pop_with, PopOptions};
use velopwl_core::stability::analyze_stability;
use velopwl_core::transient::run_transient;
use velopwl_ir::CircuitIR;

fn pct(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12) * 100.0
}

#[test]
fn m5_boost_12v24v_pop_ac_efficiency() {
    let txt = include_str!("../../../examples/m5_boost_12v24v_ccm.circuit.json");
    let ir: CircuitIR = serde_json::from_str(txt).unwrap();
    assert!(velopwl_ir::validate(&ir).is_empty());
    let net = Netlist::from_ir(&ir).unwrap();

    let pop = solve_pop(&net);
    assert!(pop.converged, "boost POP failed: res={:e}", pop.residual_norm);
    assert_eq!(pop.metrics.mode, "CCM");
    assert!(
        pop.metrics.vout_avg > 22.5 && pop.metrics.vout_avg < 24.0,
        "unexpected boost vout={}",
        pop.metrics.vout_avg
    );

    let tr = run_transient(&net);
    assert!(tr.converged);
    assert!(
        pct(pop.metrics.vout_avg, tr.metrics.vout_avg) < 0.1,
        "POP={} vs tran={}",
        pop.metrics.vout_avg,
        tr.metrics.vout_avg
    );

    // Efficiency and power conservation check
    let m = &pop.metrics;
    assert!(m.p_in_w > m.p_out_w && m.p_out_w > 20.0);
    assert!(m.efficiency_pct > 90.0 && m.efficiency_pct < 99.5);
    let accounted = m.p_out_w
        + m.loss_breakdown.switch_cond_w
        + m.loss_breakdown.diode_cond_w
        + m.loss_breakdown.resistor_other_w;
    assert!(
        pct(accounted, m.p_in_w) < 1.5,
        "power balance mismatch: pin={} accounted={} (pout={}, sw={}, diode={})",
        m.p_in_w,
        accounted,
        m.p_out_w,
        m.loss_breakdown.switch_cond_w,
        m.loss_breakdown.diode_cond_w
    );

    // Boost RHPZ AC characteristic: phase drops past -180 deg (non-minimum phase)
    let ac = sweep_control_to_output(&net, &pop, &AcOptions::default());
    assert!(ac.converged);
    assert!(
        ac.dc_gain_db > 30.0 && ac.dc_gain_db < 36.0,
        "boost DC gain={} dB",
        ac.dc_gain_db
    );
    let min_phase = ac
        .points
        .iter()
        .map(|p| p.phase_deg)
        .fold(f64::INFINITY, f64::min);
    assert!(
        min_phase < -200.0,
        "expected Boost RHPZ phase drop below -200 deg, got {min_phase}"
    );
}

#[test]
fn m5_closed_loop_gain_t_s() {
    // Test well-damped ESR-compensated closed-loop Buck for genuine high phase margin (no secondary resonant crossover!)
    let txt = include_str!("../../../examples/m5_buck_load_step.circuit.json");
    let ir: CircuitIR = serde_json::from_str(txt).unwrap();
    let net = Netlist::from_ir(&ir).unwrap();
    let pop = solve_pop_with(
        &net,
        &PopOptions {
            tol: 5.0e-3,
            rel_tol: 1.0e-3,
            ..PopOptions::default()
        },
    );
    assert!(pop.converged);

    let lg = sweep_loop_gain(&net, &pop, "VREF", &AcOptions::default());
    assert!(lg.converged, "loop gain AC failed: {:?}", lg.diagnostics);
    assert!(
        lg.dc_gain_db > 15.0 && lg.dc_gain_db < 30.0,
        "loop gain @10Hz={} dB",
        lg.dc_gain_db
    );
    let fc = lg.fc_hz.expect("expected 0dB crossover fc");
    let pm = lg.phase_margin_deg.expect("expected phase margin");
    assert!(pm > 60.0, "expected well-damped PM > 60 deg, got {pm} at fc={fc}");
    let last_mag = lg.points.last().unwrap().mag_db;
    assert!(last_mag < -40.0, "high-freq loop gain={last_mag} dB");
}

#[test]
fn m5_buck_load_step_pulse_and_probes() {
    let txt = include_str!("../../../examples/m5_buck_load_step.circuit.json");
    let ir: CircuitIR = serde_json::from_str(txt).unwrap();
    assert!(velopwl_ir::validate(&ir).is_empty());
    let net = Netlist::from_ir(&ir).unwrap();

    let tr = run_transient(&net);
    assert!(tr.converged);
    assert_eq!(
        tr.probe_names,
        vec!["v(vout)", "i(L1)", "i(ILOAD)", "s(dctrl)", "s(err)"]
    );
    for s in &tr.probe_series {
        assert_eq!(s.len(), tr.samples.len());
    }

    // Verify load step pulsed current probe actually steps 0 A -> 1 A -> 0 A
    let iload = &tr.probe_series[2];
    let max_iload = iload.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let min_iload = iload.iter().cloned().fold(f64::INFINITY, f64::min);
    assert!((max_iload - 1.0).abs() < 1e-6);
    assert!(min_iload.abs() < 1e-6);

    // Verify closed-loop transient undershoot during step + recovery to 5.0V
    let v_all_min = tr
        .samples
        .iter()
        .map(|s| s.vout)
        .fold(f64::INFINITY, f64::min);
    assert!(
        v_all_min < 4.95,
        "expected visible load-step undershoot, got min={v_all_min}"
    );
    assert!(
        pct(tr.metrics.vout_avg, 5.0) < 1.5,
        "expected recovery near 5V, got {}",
        tr.metrics.vout_avg
    );
}

#[test]
fn m5_waveforms_and_controlled_sources() {
    let json_txt = r#"{
      "schemaVersion": "0.1.0",
      "meta": { "name": "m5-vcvs-vccs-pwl" },
      "parameters": {},
      "nodes": ["gnd", "vin", "vamp", "vcur"],
      "ground": "gnd",
      "elements": [
        {
          "id": "V1", "kind": "vsource", "p": "vin", "n": "gnd",
          "waveform": { "type": "pwl", "points": [{"x": 0.0, "y": 0.0}, {"x": 0.001, "y": 2.0}, {"x": 0.002, "y": 2.0}], "repeat": false }
        },
        { "id": "R0", "kind": "resistor", "p": "vin", "n": "gnd", "r": 1000.0 },
        { "id": "E1", "kind": "vcvs", "cp": "vin", "cn": "gnd", "p": "vamp", "n": "gnd", "gain": 2.5 },
        { "id": "R1", "kind": "resistor", "p": "vamp", "n": "gnd", "r": 100.0 },
        { "id": "G1", "kind": "vccs", "cp": "vin", "cn": "gnd", "p": "gnd", "n": "vcur", "gain": 0.1 },
        { "id": "R2", "kind": "resistor", "p": "vcur", "n": "gnd", "r": 50.0 }
      ],
      "analyses": [
        { "id": "tran", "kind": "transient", "tEnd": 0.002, "hInit": 1e-5, "hMin": 1e-8, "hMax": 1e-4, "probes": ["v(vin)", "v(vamp)", "v(vcur)"] }
      ]
    }"#;
    let ir: CircuitIR = serde_json::from_str(json_txt).unwrap();
    assert!(velopwl_ir::validate(&ir).is_empty());
    let net = Netlist::from_ir(&ir).unwrap();
    let tr = run_transient(&net);
    assert!(tr.converged);
    let last_vin = *tr.probe_series[0].last().unwrap();
    let last_vamp = *tr.probe_series[1].last().unwrap();
    let last_vcur = *tr.probe_series[2].last().unwrap();
    assert!((last_vin - 2.0).abs() < 1e-6);
    assert!((last_vamp - 5.0).abs() < 1e-6, "vcvs expected 5V, got {last_vamp}");
    assert!((last_vcur - 10.0).abs() < 1e-6, "vccs expected 10V, got {last_vcur}");
}

#[test]
fn m5_non_vout_node_generic_probes() {
    let mut txt = include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json").to_string();
    txt = txt.replace("\"vout\"", "\"vo_rail\"").replace("v(vout)", "v(vo_rail)");
    let ir: CircuitIR = serde_json::from_str(&txt).unwrap();
    assert!(velopwl_ir::validate(&ir).is_empty());
    let net = Netlist::from_ir(&ir).unwrap();
    let pop = solve_pop(&net);
    assert!(pop.converged);
    assert!(pct(pop.metrics.vout_avg, 4.79384) < 0.05);
    assert_eq!(pop.one_cycle_probe_names[0], "v(vo_rail)");
    let ac = sweep_control_to_output(&net, &pop, &AcOptions::default());
    assert!(ac.converged);
    assert!((ac.dc_gain_db - 21.72).abs() < 0.25);
}

#[test]
fn m5_capacitor_esr_esl_and_inductor_dcr() {
    let base_txt = include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json");
    let base_ir: CircuitIR = serde_json::from_str(base_txt).unwrap();
    let base_net = Netlist::from_ir(&base_ir).unwrap();
    let base_pop = solve_pop(&base_net);
    let base_ac = sweep_control_to_output(&base_net, &base_pop, &AcOptions::default());

    // 1) Inductor DCR=0.2 Ohm -> Vout drops by ~IL*DCR and copper loss matches I_rms^2 * DCR
    let mut v_dcr: serde_json::Value = serde_json::from_str(base_txt).unwrap();
    for e in v_dcr["elements"].as_array_mut().unwrap() {
        if e["id"] == "L1" {
            e["dcr"] = serde_json::json!(0.2);
        }
    }
    let ir_dcr: CircuitIR = serde_json::from_value(v_dcr).unwrap();
    assert!(velopwl_ir::validate(&ir_dcr).is_empty());
    let net_dcr = Netlist::from_ir(&ir_dcr).unwrap();
    let pop_dcr = solve_pop(&net_dcr);
    assert!(pop_dcr.converged);
    let v_drop = base_pop.metrics.vout_avg - pop_dcr.metrics.vout_avg;
    assert!(
        v_drop > 0.14 && v_drop < 0.24,
        "expected ~0.18V DCR drop, got {v_drop}"
    );
    let expected_dcr_loss = pop_dcr.metrics.il_rms * pop_dcr.metrics.il_rms * 0.2;
    assert!(
        pct(pop_dcr.metrics.loss_breakdown.resistor_other_w, expected_dcr_loss) < 2.0,
        "dcr loss got={} want={}",
        pop_dcr.metrics.loss_breakdown.resistor_other_w,
        expected_dcr_loss
    );

    // 2) Capacitor ESR=0.15 Ohm -> ripple jumps from ~0.9mV to ~47mV and AC exhibits ESR zero phase boost
    let mut v_esr: serde_json::Value = serde_json::from_str(base_txt).unwrap();
    for e in v_esr["elements"].as_array_mut().unwrap() {
        if e["id"] == "C1" {
            e["esr"] = serde_json::json!(0.15);
        }
    }
    let ir_esr: CircuitIR = serde_json::from_value(v_esr).unwrap();
    assert!(velopwl_ir::validate(&ir_esr).is_empty());
    let net_esr = Netlist::from_ir(&ir_esr).unwrap();
    let pop_esr = solve_pop(&net_esr);
    assert!(pop_esr.converged);
    assert!(
        pop_esr.metrics.vout_ripple_pp > 0.035 && pop_esr.metrics.vout_ripple_pp < 0.065,
        "expected ~47mV ESR ripple, got {}",
        pop_esr.metrics.vout_ripple_pp
    );
    let ac_esr = sweep_control_to_output(&net_esr, &pop_esr, &AcOptions::default());
    assert!(ac_esr.converged);
    let base_ph_20k = base_ac
        .points
        .iter()
        .find(|p| p.freq_hz >= 20_000.0)
        .unwrap()
        .phase_deg;
    let esr_ph_20k = ac_esr
        .points
        .iter()
        .find(|p| p.freq_hz >= 20_000.0)
        .unwrap()
        .phase_deg;
    assert!(
        esr_ph_20k > base_ph_20k + 30.0,
        "expected ESR zero phase boost at 20kHz: esr={esr_ph_20k} vs base={base_ph_20k}"
    );

    // 3) Capacitor ESR + ESL + Inductor DCR together converge cleanly
    let mut v_all: serde_json::Value = serde_json::from_str(base_txt).unwrap();
    for e in v_all["elements"].as_array_mut().unwrap() {
        if e["id"] == "C1" {
            e["esr"] = serde_json::json!(0.08);
            e["esl"] = serde_json::json!(15e-9);
        }
        if e["id"] == "L1" {
            e["dcr"] = serde_json::json!(0.03);
        }
    }
    let ir_all: CircuitIR = serde_json::from_value(v_all).unwrap();
    assert!(velopwl_ir::validate(&ir_all).is_empty());
    let net_all = Netlist::from_ir(&ir_all).unwrap();
    let pop_all = solve_pop(&net_all);
    assert!(pop_all.converged, "ESR+ESL+DCR POP failed: res={:e}", pop_all.residual_norm);
    assert!(pop_all.metrics.efficiency_pct > 85.0 && pop_all.metrics.efficiency_pct < 99.0);

    // 4) Negative ESR/ESL/DCR rejected by validator with IR-E009
    let mut v_bad: serde_json::Value = serde_json::from_str(base_txt).unwrap();
    for e in v_bad["elements"].as_array_mut().unwrap() {
        if e["id"] == "C1" {
            e["esr"] = serde_json::json!(-0.01);
            e["esl"] = serde_json::json!(-1e-9);
        }
        if e["id"] == "L1" {
            e["dcr"] = serde_json::json!(-0.05);
        }
    }
    let ir_bad: CircuitIR = serde_json::from_value(v_bad).unwrap();
    let diags = velopwl_ir::validate(&ir_bad);
    assert_eq!(diags.iter().filter(|d| d.code == "IR-E009").count(), 3);
}

#[test]
fn m6_stability_report_damping_subharmonic_and_multicrossing() {
    // 1) m3b_buck_closed_loop (zero ESR -> resonant secondary crossing & marginal PM)
    let m3b_txt = include_str!("../../../examples/m3b_buck_closed_loop.circuit.json");
    let m3b_ir: CircuitIR = serde_json::from_str(m3b_txt).unwrap();
    let m3b_net = Netlist::from_ir(&m3b_ir).unwrap();
    let m3b_pop = solve_pop_with(
        &m3b_net,
        &PopOptions {
            tol: 5e-3,
            rel_tol: 1e-3,
            ..PopOptions::default()
        },
    );
    assert!(m3b_pop.converged);
    let m3b_lg = sweep_loop_gain(&m3b_net, &m3b_pop, "VREF", &AcOptions::default());
    let m3b_rep = analyze_stability(&m3b_net, &m3b_pop, Some(("loop_gain", &m3b_lg)));
    assert!(m3b_rep.pop_converged);
    assert!(!m3b_rep.floquet_modes.is_empty());
    let ac_sum = m3b_rep.ac_summary.as_ref().expect("ac summary");
    assert!(
        ac_sum.secondary_crossing_risk || ac_sum.worst_phase_margin_deg.unwrap_or(90.0) < 35.0,
        "expected m3b low PM or secondary crossing risk, got {ac_sum:?}"
    );
    assert_ne!(m3b_rep.overall_health, "HEALTHY");

    // 2) m5_buck_load_step (ESR-damped closed-loop -> HEALTHY, no multi-toggle, no subharmonic)
    let m5_txt = include_str!("../../../examples/m5_buck_load_step.circuit.json");
    let m5_ir: CircuitIR = serde_json::from_str(m5_txt).unwrap();
    let m5_net = Netlist::from_ir(&m5_ir).unwrap();
    let m5_pop = solve_pop_with(
        &m5_net,
        &PopOptions {
            tol: 5e-3,
            rel_tol: 1e-3,
            ..PopOptions::default()
        },
    );
    assert!(m5_pop.converged);
    let m5_lg = sweep_loop_gain(&m5_net, &m5_pop, "VREF", &AcOptions::default());
    let m5_rep = analyze_stability(&m5_net, &m5_pop, Some(("loop_gain", &m5_lg)));
    assert!(m5_rep.floquet_stable);
    assert!(!m5_rep.subharmonic_risk);
    assert!(!m5_rep.cycle_events.multi_toggle_detected);
    assert_eq!(m5_rep.overall_health, "HEALTHY", "m5 rep={m5_rep:?}");

    // 3) Boost 12V->24V flags RHPZ suspected in AC summary
    let boost_txt = include_str!("../../../examples/m5_boost_12v24v_ccm.circuit.json");
    let boost_ir: CircuitIR = serde_json::from_str(boost_txt).unwrap();
    let boost_net = Netlist::from_ir(&boost_ir).unwrap();
    let boost_pop = solve_pop(&boost_net);
    let boost_ac = sweep_control_to_output(&boost_net, &boost_pop, &AcOptions::default());
    let boost_rep = analyze_stability(&boost_net, &boost_pop, Some(("gvd", &boost_ac)));
    assert!(boost_rep.ac_summary.as_ref().unwrap().rhpz_suspected);
}

#[test]
fn m6_digital_logic_gates_and_sr_latch() {
    let json_txt = r#"{
      "schemaVersion": "0.1.0",
      "meta": { "name": "m6-logic-gates" },
      "parameters": {},
      "nodes": ["gnd", "va", "vb"],
      "ground": "gnd",
      "signals": ["s_and", "s_or", "s_nand", "s_nor", "s_xor", "s_not", "s_q", "s_qb"],
      "elements": [
        { "id": "VA", "kind": "vsource", "p": "va", "n": "gnd", "waveform": { "type": "dc", "value": 1.0 } },
        { "id": "VB", "kind": "vsource", "p": "vb", "n": "gnd", "waveform": { "type": "dc", "value": 0.0 } },
        { "id": "RA", "kind": "resistor", "p": "va", "n": "gnd", "r": 100.0 },
        { "id": "RB", "kind": "resistor", "p": "vb", "n": "gnd", "r": 100.0 },
        { "id": "UAND", "kind": "and", "out": "s_and", "ins": ["va", "vb"] },
        { "id": "UOR", "kind": "or", "out": "s_or", "ins": ["va", "vb"] },
        { "id": "UNAND", "kind": "nand", "out": "s_nand", "ins": ["va", "vb"] },
        { "id": "UNOR", "kind": "nor", "out": "s_nor", "ins": ["va", "vb"] },
        { "id": "UXOR", "kind": "xor", "out": "s_xor", "ins": ["va", "vb"] },
        { "id": "UNOT", "kind": "not", "out": "s_not", "in": "va" },
        { "id": "USR", "kind": "sr_latch", "out": "s_q", "out_bar": "s_qb", "set": "va", "reset": "vb" }
      ],
      "analyses": [
        {
          "id": "tran", "kind": "transient", "tEnd": 1e-4, "hInit": 1e-6, "hMin": 1e-9, "hMax": 1e-5,
          "probes": ["s(s_and)", "s(s_or)", "s(s_nand)", "s(s_nor)", "s(s_xor)", "s(s_not)", "s(s_q)", "s(s_qb)"]
        }
      ]
    }"#;
    let ir: CircuitIR = serde_json::from_str(json_txt).unwrap();
    assert!(velopwl_ir::validate(&ir).is_empty());
    let net = Netlist::from_ir(&ir).unwrap();
    let tr = run_transient(&net);
    assert!(tr.converged);
    let last = |i: usize| *tr.probe_series[i].last().unwrap();
    assert!((last(0) - 0.0).abs() < 1e-9, "AND(1,0)=0");
    assert!((last(1) - 1.0).abs() < 1e-9, "OR(1,0)=1");
    assert!((last(2) - 1.0).abs() < 1e-9, "NAND(1,0)=1");
    assert!((last(3) - 0.0).abs() < 1e-9, "NOR(1,0)=0");
    assert!((last(4) - 1.0).abs() < 1e-9, "XOR(1,0)=1");
    assert!((last(5) - 0.0).abs() < 1e-9, "NOT(1)=0");
    assert!((last(6) - 1.0).abs() < 1e-9, "SR(S=1,R=0) Q=1");
    assert!((last(7) - 0.0).abs() < 1e-9, "SR(S=1,R=0) Qb=0");
}
