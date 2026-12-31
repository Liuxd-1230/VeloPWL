use velopwl_core::{design::synthesize_converter, netlist::Netlist, pop::solve_pop};
#[test]
fn wizard_operating_points() {
    for (topology, vin, vout, iout, fsw) in [("boost", 12, 24, 1, 200000), ("flyback", 48, 12, 2, 100000)] {
        let spec = serde_json::from_value(serde_json::json!({
            "topology": topology, "vin": vin, "vout": vout, "iout": iout,
            "fswHz": fsw, "runMonteCarlo": false
        }))
        .unwrap();
        let r = synthesize_converter(&spec).unwrap();
        let n = Netlist::from_ir(&r.circuit).unwrap();
        let p = solve_pop(&n);
        assert!((p.metrics.vout_avg / vout as f64 - 1.).abs() < 0.01);
        assert!(r.all_passed, "{topology}: {:?}", r.checks);
        let tr = velopwl_core::transient::run_transient(&n);
        assert!(tr.converged && tr.metrics.efficiency_valid && tr.metrics.efficiency_pct > 0.);
        assert!(r.metrics.efficiency_valid && r.metrics.efficiency_pct > 0.);
        assert!((47.0..=180.0).contains(&r.ac.phase_margin_deg.unwrap()));
    }
}
