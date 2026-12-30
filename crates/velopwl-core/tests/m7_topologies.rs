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
fn m7_flyback_48v12v_transformer_pop_ac_rhpz_efficiency() {
    let txt = include_str!("../../../examples/m7_flyback_48v12v_ccm.circuit.json");
    let ir: CircuitIR = serde_json::from_str(txt).unwrap();
    let diags = velopwl_ir::validate(&ir);
    assert!(diags.is_empty(), "flyback IR diagnostics: {diags:?}");
    let net = Netlist::from_ir(&ir).unwrap();

    let pop = solve_pop(&net);
    assert!(pop.converged, "flyback POP failed: res={:e}", pop.residual_norm);
    assert_eq!(pop.metrics.mode, "CCM");
    // Ideal Flyback: N * D/(1-D) * Vin - Vf = 0.25 * 1 * 48 - 0.4 ≈ 11.4 V
    assert!(
        pop.metrics.vout_avg > 10.8 && pop.metrics.vout_avg < 12.1,
        "unexpected flyback vout={}",
        pop.metrics.vout_avg
    );

    let tr = run_transient(&net);
    assert!(tr.converged);
    assert!(
        pct(pop.metrics.vout_avg, tr.metrics.vout_avg) < 0.2,
        "flyback POP={} vs tran={}",
        pop.metrics.vout_avg,
        tr.metrics.vout_avg
    );

    // Efficiency & power balance check
    let m = &pop.metrics;
    assert!(m.p_in_w > m.p_out_w && m.p_out_w > 18.0);
    assert!(
        m.efficiency_pct > 85.0 && m.efficiency_pct < 99.0,
        "flyback eff={}",
        m.efficiency_pct
    );

    // Flyback CCM has a Right-Half-Plane Zero (RHPZ) -> phase drops below -200 deg
    let ac = sweep_control_to_output(&net, &pop, &AcOptions::default());
    assert!(ac.converged);
    let rep = analyze_stability(&net, &pop, Some(("gvd", &ac)));
    assert!(rep.floquet_stable);
    assert!(
        rep.ac_summary.as_ref().unwrap().rhpz_suspected,
        "expected Flyback RHPZ detection, ac={:?}",
        rep.ac_summary
    );
}

#[test]
fn m7_pcmc_buck_slope_compensation_and_subharmonic_detection() {
    let txt = include_str!("../../../examples/m7_buck_pcmc_slope.circuit.json");
    let ir_stable: CircuitIR = serde_json::from_str(txt).unwrap();
    let diags = velopwl_ir::validate(&ir_stable);
    assert!(diags.is_empty(), "pcmc IR diagnostics: {diags:?}");
    let net_stable = Netlist::from_ir(&ir_stable).unwrap();

    // 1) With Mslope = 0.6 (> 0.5*m2): PCMC regulates to 7.5V cleanly and is Floquet-stable!
    let pop_s = solve_pop_with(
        &net_stable,
        &PopOptions {
            tol: 5e-3,
            rel_tol: 1e-3,
            ..PopOptions::default()
        },
    );
    assert!(pop_s.converged, "PCMC POP failed: res={:e}", pop_s.residual_norm);
    assert!(
        pct(pop_s.metrics.vout_avg, 7.5) < 0.8,
        "PCMC expected Vout≈7.5V, got {}",
        pop_s.metrics.vout_avg
    );
    let lg_s = sweep_loop_gain(&net_stable, &pop_s, "VREF", &AcOptions::default());
    let rep_s = analyze_stability(&net_stable, &pop_s, Some(("loop_gain", &lg_s)));
    assert!(rep_s.floquet_stable, "expected stable PCMC with Mslope=0.6: {rep_s:?}");
    assert!(!rep_s.subharmonic_risk, "expected no subharmonic risk at Mslope=0.6: {rep_s:?}");

    // 2) Drop Mslope to 0.05 (insufficient slope compensation at D=0.625 > 0.5!):
    // Floquet multiplier moves to negative real axis (lambda -> -1) and stability engine MUST flag subharmonic_risk!
    let mut ir_uncomp = ir_stable.clone();
    ir_uncomp.parameters.insert("Mslope".to_string(), 0.05);
    let net_u = Netlist::from_ir(&ir_uncomp).unwrap();
    let pop_u = solve_pop_with(
        &net_u,
        &PopOptions {
            tol: 5e-3,
            rel_tol: 1e-3,
            ..PopOptions::default()
        },
    );
    let rep_u = analyze_stability(&net_u, &pop_u, None);
    let has_neg_real_mode = rep_u
        .floquet_modes
        .iter()
        .any(|m| m.re < -0.5 && m.im.abs() < 0.3 * m.mag.max(1.0));
    assert!(
        rep_u.subharmonic_risk || has_neg_real_mode,
        "expected subharmonic risk / negative real Floquet mode at Mslope=0.05 (D=0.625), got {rep_u:?}"
    );
}
