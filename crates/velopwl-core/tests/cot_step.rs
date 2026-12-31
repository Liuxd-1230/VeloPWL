use velopwl_core::{netlist::Netlist, pop::solve_pop, step::run_step_response};
use velopwl_ir::{CircuitIR, Element, NumExpr};
#[test]
fn cot_pop_handoff_survives_light_load_and_timer_reset() {
    for (r, delta, esr, hold) in [
        (1.32, 1., 0.012, 0.),
        (1.8, 1., 0.012, 0.),
        (3.3, 1.5, 0.012, 0.),
        (3.3, 1.5, 0.001, 100e-9),
        (3.3, 1.5, 0.0005, 100e-9),
        (3.3, 1.5, 0.001, 0.),
        (3.3, 1.5, 0.0005, 0.),
    ] {
        let mut ir: CircuitIR =
            serde_json::from_str(include_str!("../../../examples/cot_buck_12v3v3.circuit.json")).unwrap();
        if hold > 0. {
            for e in &mut ir.elements {
                if let Element::SrLatch { min_off_time, .. } = e {
                    *min_off_time = hold;
                }
            }
        }
        ir.parameters.insert("Rload".into(), r);
        for e in &mut ir.elements {
            if let Element::Capacitor { id, esr: val, .. } = e {
                if id == "C1" {
                    *val = Some(NumExpr::Number(esr));
                }
            }
        }
        let p = solve_pop(&Netlist::from_ir(&ir).unwrap());
        assert!(
            p.converged && p.triggered,
            "R={r}, ESR={esr}: {:?}",
            p.diagnostics
        );
        let req =
            serde_json::from_value(serde_json::json!({"step_delta":delta,"pre_time_s":75e-6,"max_points":0}))
                .unwrap();
        let s = run_step_response(&ir, &req).unwrap();
        let min = s.waveform.vout.iter().copied().fold(f64::INFINITY, f64::min);
        let max = s.waveform.vout.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        eprintln!(
            "R={r}, ESR={esr}: {min:.5}..{max:.5} V, hold={hold} peak={:.4} A",
            s.il_peak_a
        );
        assert!((s.waveform.t.last().unwrap() - 677e-6).abs() < 1e-10);
        assert!((s.vout_pre_v - p.metrics.vout_avg).abs() < 0.005);
        assert!(min > 3.25 && max < 3.40 && s.il_peak_a < 6.0);
        if esr == 0.012 {
            assert!(min > 3.29 && max < 3.34 && s.il_peak_a < 4.5);
            assert!(s.il_peak_a > 3.3 / r + delta);
            assert_eq!(s.settle_time_s, Some(0.0)); // always inside the specified 1% band
        }
    }
}
