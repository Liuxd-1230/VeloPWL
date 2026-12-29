use serde_json::json;
use serde_json::Value;
use velopwl_core::netlist::Netlist;
use velopwl_core::transient::{initial_state, run_transient_from};
use velopwl_ir::CircuitIR;

fn ccm_ir() -> CircuitIR {
    serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json")).unwrap()
}

#[test]
fn m1_hardening_nonzero_cap_ic_starts_at_steady_state() {
    let mut v: Value =
        serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json")).unwrap();
    for e in v["elements"].as_array_mut().unwrap() {
        match e["id"].as_str().unwrap() {
            "C1" => e["ic"] = json!(4.79384),
            "L1" => e["ic"] = json!(0.80012),
            _ => {}
        }
    }
    let ir: CircuitIR = serde_json::from_value(v).unwrap();
    let net = Netlist::from_ir(&ir).unwrap();
    let st = initial_state(&net);
    assert!(
        (st.x[net.node_vars[net.node_names.iter().position(|n| n == "vout").unwrap()].unwrap()] - 4.79384)
            .abs()
            < 1e-12
    );

    let (r, _fs) = run_transient_from(&net, st, 25.0e-6, true);
    assert!(r.converged, "{:?}", r.diagnostics);
    let rel = |a: f64, b: f64| (a - b).abs() / b.abs();
    println!(
        "IC-STEADY: vout_avg={} il_peak={} mode={} samples0={:?}",
        r.metrics.vout_avg,
        r.metrics.il_peak,
        r.metrics.mode,
        r.samples.first()
    );
    assert!(
        rel(r.metrics.vout_avg, 4.79384) < 0.005,
        "vout_avg {} vs 4.79384",
        r.metrics.vout_avg
    );
    assert!(
        rel(r.metrics.il_peak, 1.11742) < 0.01,
        "il_peak {} vs 1.11742",
        r.metrics.il_peak
    );
    assert_eq!(r.metrics.mode, "CCM");
    assert!((r.samples[0].vout - 4.79384).abs() < 1e-12);
}

#[test]
fn m1_hardening_non_edge_t_end_is_exactly_truncated() {
    let ir = ccm_ir();
    let net = Netlist::from_ir(&ir).unwrap();
    let st = initial_state(&net);
    let t_end = 12.345e-6_f64;
    let (r, fs) = run_transient_from(&net, st, t_end, true);
    assert!(r.converged, "{:?}", r.diagnostics);
    println!(
        "END-TRUNC: final_t={:.17e} t_end={:.17e} diff={:.3e} samples_last_t={:.17e}",
        fs.t,
        t_end,
        (fs.t - t_end).abs(),
        r.samples.last().unwrap().t
    );
    assert!(
        (fs.t - t_end).abs() <= 1e-15,
        "final_state.t {} != {}",
        fs.t,
        t_end
    );
    assert!((r.samples.last().unwrap().t - t_end).abs() <= 1e-15);
}
