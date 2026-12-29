use velopwl_core::netlist::Netlist;
use velopwl_core::transient::run_transient;
use velopwl_ir::CircuitIR;

fn run(path: &str) -> (velopwl_core::transient::TransientResult, f64) {
    let ir: CircuitIR = serde_json::from_str(path).unwrap();
    let net = Netlist::from_ir(&ir).unwrap();
    let period = net.switching_period().unwrap();
    (run_transient(&net), period)
}

#[test]
fn m1_diode_chatter_is_absent() {
    let (r1, p1) = run(include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json"));
    let (r2, p2) = run(include_str!("../../../examples/m1_buck_12v5v_dcm.circuit.json"));
    for (name, r, p) in [("CCM", &r1, p1), ("DCM", &r2, p2)] {
        assert!(r.converged, "{name}: {:?}", r.diagnostics);
        assert!(
            r.stats.max_mode_pivots <= 8,
            "{name}: max pivots {}",
            r.stats.max_mode_pivots
        );
        let cycles = (r.samples.last().unwrap().t / p).round() as u64;
        println!(
            "G4 {name}: diode_toggles={} cycles={} per_cycle={:.3} max_pivots={} events={}",
            r.stats.diode_toggles,
            cycles,
            r.stats.diode_toggles as f64 / cycles as f64,
            r.stats.max_mode_pivots,
            r.stats.events
        );
        assert_eq!(
            r.stats.diode_toggles,
            2 * cycles,
            "{name}: toggles not 2 per cycle"
        );
        assert!(r.diagnostics.iter().all(|d| d.code != "NUM-DIODE-CHATTER"));
    }
}
