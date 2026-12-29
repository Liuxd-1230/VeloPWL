use velopwl_core::netlist::Netlist;
use velopwl_core::transient::run_transient;
use velopwl_ir::CircuitIR;

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

#[test]
fn m1_gate_all_acceptance_metrics() {
    let ccm_ir: CircuitIR =
        serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json")).unwrap();
    let ccm_net = Netlist::from_ir(&ccm_ir).unwrap();
    let c = run_transient(&ccm_net);
    let dcm_ir: CircuitIR =
        serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_dcm.circuit.json")).unwrap();
    let dcm_net = Netlist::from_ir(&dcm_ir).unwrap();
    let d = run_transient(&dcm_net);

    assert!(c.converged && d.converged);
    assert_eq!(c.metrics.mode, "CCM");
    assert_eq!(d.metrics.mode, "DCM");
    assert!(rel(c.metrics.vout_avg, 4.79384) < 0.01);
    assert!(rel(d.metrics.vout_avg, 5.78683) < 0.01);
    assert!(rel(c.metrics.il_peak, 1.11742) < 0.01);
    assert!(rel(d.metrics.il_peak, 0.27510) < 0.01);
    assert!(c.stats.max_mode_pivots <= 8 && d.stats.max_mode_pivots <= 8);
    assert_eq!(
        c.stats.diode_toggles,
        2 * (c.samples.last().unwrap().t / ccm_net.switching_period().unwrap()).round() as u64
    );

    let c_s = &c.samples[c.samples.len() - 4000..];
    let (mut ein, mut eout, mut dur) = (0.0, 0.0, 0.0);
    for w in c_s.windows(2) {
        let dt = w[1].t - w[0].t;
        ein += 0.5 * (-w[0].iin - w[1].iin) * dt * 12.0;
        eout += 0.5 * (w[0].vout * w[0].vout + w[1].vout * w[1].vout) * dt / 5.0;
        dur += dt;
    }
    let pin = ein / dur;
    let pout = eout / dur;
    println!("M1_GATE CCM vout_avg={:.6} ripple={:.6} ilpk={:.6} ilvl={:.6} | DCM vout_avg={:.6} ilpk={:.6} | Pin={:.4} Pout={:.4} loss={:.4}",
        c.metrics.vout_avg, c.metrics.vout_ripple_pp, c.metrics.il_peak, c.metrics.il_valley,
        d.metrics.vout_avg, d.metrics.il_peak, pin, pout, pin - pout);
    assert!(
        pin > pout && (pin - pout) / pout < 0.10,
        "energy gap too large: {pin} {pout}"
    );
}
