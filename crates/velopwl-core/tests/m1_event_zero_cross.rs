use velopwl_core::netlist::Netlist;
use velopwl_core::transient::run_transient;
use velopwl_ir::CircuitIR;

#[test]
fn m1_event_zero_cross_dcm_diode_off_is_accurate() {
    let ir: CircuitIR =
        serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_dcm.circuit.json")).unwrap();
    let net = Netlist::from_ir(&ir).unwrap();
    let r = run_transient(&net);
    assert!(r.converged);
    let period = net.switching_period().unwrap();
    let ev = r
        .events
        .iter()
        .filter(|e| e.kind == "diode")
        .last()
        .expect("a diode off-crossing event");
    let local = ev.time - (ev.time / period).floor() * period;
    // loss-included DCM analytic boundary: (D + D2)*Ts
    let d = 5.0 / 12.0_f64;
    let d2 = 0.42465267484139935_f64;
    let expected = (d + d2) * period;
    let err = (local - expected).abs();
    println!("G3: local={local:.12e} expected={expected:.12e} err={err:.3e} (hmax=1e-7)");
    assert!(
        err < 1.0e-9,
        "zero-cross time error {err} too large (local {local}, expected {expected})"
    );
}
