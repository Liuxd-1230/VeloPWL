use velopwl_core::netlist::Netlist;
use velopwl_core::pop::solve_pop;
use velopwl_core::transient::run_transient;
use velopwl_ir::CircuitIR;

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

#[test]
fn m2_pop_ccm_matches_m1_15ms() {
    let ir: CircuitIR =
        serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json")).unwrap();
    let net = Netlist::from_ir(&ir).unwrap();
    let m1 = run_transient(&net).metrics;
    let p = solve_pop(&net);
    println!(
        "POP CCM: converged={} it={} res={:.3e} ms={:.2} metrics={:?} m1={:?}",
        p.converged, p.iterations, p.residual_norm, p.elapsed_ms, p.metrics, m1
    );
    assert!(p.converged, "{:?}", p.diagnostics);
    assert!(p.iterations <= 12, "iterations {}", p.iterations);
    assert!(p.residual_norm <= 1e-7, "residual {}", p.residual_norm);
    assert_eq!(p.metrics.mode, "CCM");
    assert!(
        rel(p.metrics.vout_avg, m1.vout_avg) <= 0.0005,
        "vout_avg {} vs {}",
        p.metrics.vout_avg,
        m1.vout_avg
    );
    assert!(rel(p.metrics.il_peak, m1.il_peak) <= 0.0005);
    assert!(rel(p.metrics.il_valley, m1.il_valley) <= 0.0005);
    assert!(rel(p.metrics.vout_ripple_pp, m1.vout_ripple_pp) <= 0.0005);
    assert_eq!(p.monodromy_phi.len(), 2);
}

#[test]
fn m2_pop_dcm_matches_m1_40ms() {
    let ir: CircuitIR =
        serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_dcm.circuit.json")).unwrap();
    let net = Netlist::from_ir(&ir).unwrap();
    let m1 = run_transient(&net).metrics;
    let p = solve_pop(&net);
    println!(
        "POP DCM: converged={} it={} res={:.3e} ms={:.2} metrics={:?}",
        p.converged, p.iterations, p.residual_norm, p.elapsed_ms, p.metrics
    );
    assert!(p.converged, "{:?}", p.diagnostics);
    assert!(p.iterations <= 15, "iterations {}", p.iterations);
    assert!(p.residual_norm <= 1e-7);
    assert_eq!(p.metrics.mode, "DCM");
    assert!(rel(p.metrics.vout_avg, m1.vout_avg) <= 0.001);
    assert!(rel(p.metrics.il_peak, m1.il_peak) <= 0.001);
    assert!(rel(p.metrics.vout_ripple_pp, m1.vout_ripple_pp) <= 0.001);
}
