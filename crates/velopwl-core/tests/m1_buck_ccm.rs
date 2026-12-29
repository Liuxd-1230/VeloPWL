use velopwl_core::netlist::Netlist;
use velopwl_core::transient::{run_transient, TransientResult};
use velopwl_ir::CircuitIR;

fn ccm() -> TransientResult {
    let ir: CircuitIR =
        serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json")).unwrap();
    let net = Netlist::from_ir(&ir).unwrap();
    run_transient(&net)
}
fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

#[test]
fn m1_buck_ccm_metrics_match_loss_baseline() {
    let r = ccm();
    assert!(r.converged, "{:?}", r.diagnostics);
    assert_eq!(r.metrics.mode, "CCM");
    let m = &r.metrics;
    assert!(
        rel(m.vout_avg, 4.79384) < 0.01,
        "vout_avg {} vs 4.79384",
        m.vout_avg
    );
    assert!(
        rel(m.vout_ripple_pp, 0.0009014) < 0.05,
        "ripple {} vs 0.0009014",
        m.vout_ripple_pp
    );
    assert!(rel(m.il_peak, 1.11742) < 0.01, "il_peak {} vs 1.11742", m.il_peak);
    assert!(
        rel(m.il_valley, 0.80012) < 0.01,
        "il_valley {} vs 0.80012",
        m.il_valley
    );
    assert_eq!(r.stats.rejected_steps, 0);
    assert!(r.stats.max_mode_pivots <= 8);
    println!(
        "G1 CCM: vout_avg={:.6} ripple={:.6} ilpk={:.6} ilvl={:.6}",
        m.vout_avg, m.vout_ripple_pp, m.il_peak, m.il_valley
    );
}
