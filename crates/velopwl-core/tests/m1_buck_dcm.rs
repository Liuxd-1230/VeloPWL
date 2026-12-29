use velopwl_core::netlist::Netlist;
use velopwl_core::transient::{run_transient, TransientResult};
use velopwl_ir::CircuitIR;

fn dcm() -> TransientResult {
    let ir: CircuitIR =
        serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_dcm.circuit.json")).unwrap();
    let net = Netlist::from_ir(&ir).unwrap();
    run_transient(&net)
}
fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

#[test]
fn m1_buck_dcm_metrics_match_loss_baseline() {
    let r = dcm();
    assert!(r.converged, "{:?}", r.diagnostics);
    assert_eq!(r.metrics.mode, "DCM");
    let m = &r.metrics;
    assert!(
        rel(m.vout_avg, 5.78683) < 0.01,
        "vout_avg {} vs 5.78683",
        m.vout_avg
    );
    assert!(rel(m.il_peak, 0.27510) < 0.01, "il_peak {} vs 0.27510", m.il_peak);
    assert!(
        rel(m.vout_ripple_pp, 0.000883) < 0.05,
        "ripple {}",
        m.vout_ripple_pp
    );
    assert!(
        m.il_valley <= 1e-4 * m.il_peak,
        "DCM valley not zero: {}",
        m.il_valley
    );
    assert_eq!(r.stats.rejected_steps, 0);
    println!(
        "G2 DCM: vout_avg={:.6} ilpk={:.6} ilvl={:.3e}",
        m.vout_avg, m.il_peak, m.il_valley
    );
}
