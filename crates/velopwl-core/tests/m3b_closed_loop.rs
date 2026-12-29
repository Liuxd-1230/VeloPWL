use velopwl_core::ac::{sweep_vsource_to_output, AcOptions};
use velopwl_core::netlist::Netlist;
use velopwl_core::pop::{solve_pop_with, PopOptions};
use velopwl_core::transient::run_transient;
use velopwl_ir::CircuitIR;
fn clopts() -> PopOptions {
    PopOptions {
        tol: 5.0e-3,
        rel_tol: 1.0e-3,
        ..PopOptions::default()
    }
}
fn pct(a: f64, e: f64) -> f64 {
    (a - e).abs() / e.abs() * 100.0
}
#[test]
fn m3b_closed_loop_pop_regulation_and_ac() {
    let txt = include_str!("../../../examples/m3b_buck_closed_loop.circuit.json");
    let ir: CircuitIR = serde_json::from_str(txt).unwrap();
    assert!(velopwl_ir::validate(&ir).is_empty());
    let net = Netlist::from_ir(&ir).unwrap();
    let p = solve_pop_with(&net, &clopts());
    println!(
        "CLOSED POP conv={} it={} res={:.3e} vout={:.6} mode={}",
        p.converged, p.iterations, p.residual_norm, p.metrics.vout_avg, p.metrics.mode
    );
    assert!(p.converged);
    assert!(p.iterations <= 20);
    assert!(pct(p.metrics.vout_avg, 5.0) <= 0.5);
    let tr = run_transient(&net);
    assert!(tr.converged);
    assert!(pct(tr.metrics.vout_avg, p.metrics.vout_avg) <= 0.1);
    let ac = sweep_vsource_to_output(&net, &p, "VREF", &AcOptions::default());
    println!(
        "CLOSED Gvr dc={:.3} last={:.2} conv={}",
        ac.dc_gain_db,
        ac.points.last().unwrap().mag_db,
        ac.converged
    );
    assert!(ac.converged);
    assert!(ac.dc_gain_db.abs() <= 0.3);
    assert!(ac.points.last().unwrap().mag_db < ac.dc_gain_db - 20.0);
}
#[test]
fn m3b_closed_loop_line_regulation() {
    let txt = include_str!("../../../examples/m3b_buck_closed_loop.circuit.json");
    for (key, val) in [("Vin", 15.0_f64), ("Rload", 20.0)] {
        let mut v: serde_json::Value = serde_json::from_str(txt).unwrap();
        v["parameters"][key] = serde_json::json!(val);
        let ir: CircuitIR = serde_json::from_value(v).unwrap();
        let net = Netlist::from_ir(&ir).unwrap();
        let p = solve_pop_with(&net, &clopts());
        assert!(
            p.converged && p.iterations <= 20,
            "{key}: conv={} it={}",
            p.converged,
            p.iterations
        );
        assert!(pct(p.metrics.vout_avg, 5.0) <= 0.5);
    }
}
