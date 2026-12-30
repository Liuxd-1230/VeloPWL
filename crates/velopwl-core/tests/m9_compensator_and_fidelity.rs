use velopwl_core::ac::{sweep_control_to_output, sweep_loop_gain, AcOptions};
use velopwl_core::compensator::{
    compute_fft, design_compensator_closed_loop, design_k_factor, extract_pop_waveform_series,
    measure_series, optimize_design, synthesize_rc_bom, CompensatorSpec, OptParamSpec,
    OptimizeRequest,
};
use velopwl_core::netlist::Netlist;
use velopwl_core::pop::solve_pop;
use velopwl_core::stability::analyze_stability;
use velopwl_core::transient::run_transient;
use velopwl_ir::{CircuitIR, Element, NumExpr};

fn m9_buck_ir() -> CircuitIR {
    serde_json::from_str(include_str!("../../../examples/m9_buck_type3_compensator.circuit.json")).unwrap()
}

fn ccm_buck_ir() -> CircuitIR {
    serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json")).unwrap()
}

#[test]
fn m9_unified_type3_compensator_regulates_and_tracks_switching_loss() {
    let ir = m9_buck_ir();
    assert!(velopwl_ir::validate(&ir).is_empty(), "m9 IR should be valid");
    let net = Netlist::from_ir(&ir).unwrap();
    let pop = solve_pop(&net);
    assert!(pop.converged, "M9 Type III closed-loop Buck POP must converge");
    assert_eq!(pop.metrics.mode, "CCM");
    assert!(
        (pop.metrics.vout_avg - 5.0).abs() < 0.02,
        "Vout must regulate to 5.0V, got {}",
        pop.metrics.vout_avg
    );
    assert!(
        pop.metrics.loss_breakdown.switch_sw_w > 0.01,
        "Dynamic switching + Coss loss must be positive, got {}",
        pop.metrics.loss_breakdown.switch_sw_w
    );

    let ac = sweep_loop_gain(&net, &pop, "VREF", &AcOptions::default());
    assert!(ac.converged, "M9 closed-loop AC sweep must converge");
    let pm = ac.phase_margin_deg.expect("M9 Type III should have crossover");
    let fc = ac.fc_hz.expect("M9 Type III should have fc");
    assert!(
        pm > 45.0 && pm < 120.0,
        "Type III Buck phase margin should be in (45, 120) deg, got {:.1} deg (fc={:.0} Hz)",
        pm,
        fc
    );
    let stab = analyze_stability(&net, &pop, Some(("loop_gain", &ac)));
    assert_eq!(stab.overall_health, "HEALTHY", "M9 Type III Buck should be HEALTHY");
    // Verify no spurious -360 deg low-frequency phase wrap
    let min_ph = ac.points.iter().map(|p| p.phase_deg).fold(f64::INFINITY, f64::min);
    assert!(
        min_ph > -220.0,
        "Loop gain phase must not suffer spurious -360 deg wrap, got min_phase={:.1} deg",
        min_ph
    );

    // Verify closed-loop refined synthesis hits target fc=15 kHz & PM=60 deg accurately
    let synth_cl = design_compensator_closed_loop(&ir, "type3", 15_000.0, 60.0, 10_000.0);
    let act_fc = synth_cl.predicted_fc_hz.expect("verified fc");
    let act_pm = synth_cl.predicted_phase_margin_deg.expect("verified PM");
    assert!(
        (act_fc - 15_000.0).abs() < 450.0 && (act_pm - 60.0).abs() < 1.5,
        "Closed-loop synthesis must hit 15kHz/60deg accurately, got fc={:.1}Hz PM={:.2}deg",
        act_fc,
        act_pm
    );

    // Verify auto-step protection prevents step-size beat aliasing even when hMax is coarse (500ns)
    let mut coarse = ir.clone();
    if let Some(velopwl_ir::Analysis::Transient(ta)) = coarse.analyses.first_mut() {
        ta.h_max = 5e-7;
    }
    let tr = run_transient(&Netlist::from_ir(&coarse).unwrap());
    assert!(tr.converged);
    assert!(
        tr.metrics.vout_ripple_pp < 0.0056,
        "Auto step clamp must eliminate coarse-step beat ripple, got {:.4} mV",
        tr.metrics.vout_ripple_pp * 1e3
    );
}

#[test]
fn m9_saturating_inductor_raises_ripple_when_overloaded() {
    // Load below i_sat vs load above i_sat
    let mut base = ccm_buck_ir();
    base.parameters.insert("Rload".into(), 1.0); // ~5A avg inductor current
    let mut sat = base.clone();
    for e in &mut sat.elements {
        if let Element::Inductor { i_sat, l_sat, .. } = e {
            *i_sat = Some(NumExpr::Number(4.5));
            *l_sat = Some(NumExpr::Number(1.0e-5));
        }
    }
    let pop_lin = solve_pop(&Netlist::from_ir(&base).unwrap());
    let pop_sat = solve_pop(&Netlist::from_ir(&sat).unwrap());
    assert!(pop_lin.converged && pop_sat.converged);
    let di_lin = pop_lin.metrics.il_peak - pop_lin.metrics.il_valley;
    let di_sat = pop_sat.metrics.il_peak - pop_sat.metrics.il_valley;
    assert!(
        di_sat > di_lin * 1.4,
        "Saturated inductor ripple ({:.3} A) must significantly exceed linear ({:.3} A)",
        di_sat,
        di_lin
    );
}

#[test]
fn m9_k_factor_synthesizes_valid_rc_bom_and_hits_target_pm() {
    let ir = ccm_buck_ir();
    let net = Netlist::from_ir(&ir).unwrap();
    let pop = solve_pop(&net);
    let plant = sweep_control_to_output(&net, &pop, &AcOptions::default());
    assert!(plant.converged);

    let res = design_k_factor("type3", &plant.points, 12_000.0, 62.0, 10_000.0);
    assert!(res.bom.c1_f > 0.0 && res.bom.r2_ohm.unwrap() > 0.0);
    assert!(res.bom.c2_f.unwrap() > 0.0 && res.bom.r3_ohm.unwrap() > 0.0 && res.bom.c3_f.unwrap() > 0.0);
    let pm = res.predicted_phase_margin_deg.expect("predicted PM");
    assert!(
        (pm - 62.0).abs() < 6.0,
        "Predicted PM should be near 62 deg, got {:.1} deg",
        pm
    );

    // Also verify Type I and Type II RC BOM math
    let bom1 = synthesize_rc_bom(&CompensatorSpec {
        comp_type: "type1".into(),
        f_ugf_hz: 1000.0,
        f_z1_hz: None,
        f_p1_hz: None,
        f_z2_hz: None,
        f_p2_hz: None,
        r1_ohm: 10_000.0,
    });
    assert!(bom1.r2_ohm.is_none() && (bom1.c1_f - 1.5915e-8).abs() < 1e-10);
}

#[test]
fn m9_fft_measure_and_optimizer_tools_work_end_to_end() {
    let ir = m9_buck_ir();
    let (t, y) = extract_pop_waveform_series(&ir, "vout", 5).unwrap();
    let fft = compute_fft(&t, &y, 512).unwrap();
    assert!((fft.dc_value - 5.0).abs() < 0.05);
    assert!(!fft.subharmonic_flag, "Healthy M9 Buck should have no subharmonic spur");

    let t_mid = 0.5 * (t[0] + t[t.len() - 1]);
    let meas = measure_series("vout", &t, &y, Some(t[0]), Some(t_mid)).unwrap();
    assert!((meas.avg - 5.0).abs() < 0.05);
    assert!(meas.dt_s.unwrap() > 0.0 && meas.freq_hz.unwrap() > 0.0);

    // Optimize C on open-loop Buck to cut output ripple below 4 mV
    let ccm = ccm_buck_ir();
    let opt = optimize_design(
        &ccm,
        &OptimizeRequest {
            params: vec![OptParamSpec {
                name: "C".into(),
                min: 47e-6,
                max: 680e-6,
                log_scale: true,
            }],
            target_vout: None,
            max_ripple_v: Some(0.004),
            min_phase_margin_deg: None,
            min_efficiency_pct: None,
            max_iterations: 6,
        },
    )
    .unwrap();
    assert!(opt.converged);
    assert!(
        opt.after.vout_ripple_pp < opt.before.vout_ripple_pp,
        "Optimizer must reduce ripple: before={:.5}V after={:.5}V",
        opt.before.vout_ripple_pp,
        opt.after.vout_ripple_pp
    );
}

#[test]
fn m10_step_response_and_open_loop_stability_audit() {
    use velopwl_core::step::{run_step_response, StepResponseRequest};

    // 1. Load step (+1A) on M9 Type III closed-loop Buck from POP steady state
    let m9 = m9_buck_ir();
    let load_step = run_step_response(
        &m9,
        &StepResponseRequest {
            step_kind: "load".into(),
            step_delta: 1.0,
            pre_time_s: 40e-6,
            pulse_width_s: 250e-6,
            post_time_s: 250e-6,
            edge_time_s: 1e-6,
            settle_band_pct: 1.0,
            max_points: 1200,
        },
    )
    .unwrap();
    assert!(load_step.converged);
    assert!((load_step.vout_pre_v - 5.0).abs() < 0.02);
    assert!(
        load_step.undershoot_v > 0.005 && load_step.undershoot_v < 0.3,
        "Load step +1A undershoot should be physically reasonable (5mV..300mV), got {:.4}V",
        load_step.undershoot_v
    );
    assert!(
        load_step.settle_time_s.is_some(),
        "Well-compensated Type III Buck must settle within 250us"
    );
    assert!(load_step.recovery_overshoot_v > 0.005);

    // 2. Line step (+3V on Vin)
    let line_step = run_step_response(
        &m9,
        &StepResponseRequest {
            step_kind: "line".into(),
            step_delta: 3.0,
            pre_time_s: 40e-6,
            pulse_width_s: 250e-6,
            post_time_s: 250e-6,
            edge_time_s: 1e-6,
            settle_band_pct: 1.0,
            max_points: 1200,
        },
    )
    .unwrap();
    assert!(line_step.converged);
    assert!(line_step.overshoot_v > 0.002 && line_step.settle_time_s.is_some());

    // 3. Open-loop Buck must NOT receive a bogus closed-loop phase-margin warning from Gvd,
    //    and once LC tank is damped (esr=0.15 Ohm) it reports HEALTHY.
    let mut ccm = ccm_buck_ir();
    for e in &mut ccm.elements {
        if let Element::Capacitor { esr, .. } = e {
            *esr = Some(NumExpr::Number(0.15));
        }
    }
    let net = Netlist::from_ir(&ccm).unwrap();
    let pop = solve_pop(&net);
    let gvd = sweep_control_to_output(&net, &pop, &AcOptions::default());
    let st = analyze_stability(&net, &pop, Some(("gvd", &gvd)));
    assert!(
        !st.recommendations.iter().any(|r| r.contains("相位裕度")),
        "Open-loop Gvd should not emit closed-loop PM warnings: {:?}",
        st.recommendations
    );
    assert_eq!(
        st.overall_health, "HEALTHY",
        "Well-damped open-loop Buck should report HEALTHY (not MARGINAL from Gvd phase)"
    );
}
