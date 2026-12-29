use velopwl_core::netlist::Netlist;
use velopwl_core::pop::{solve_pop_with, PopOptions};
use velopwl_ir::CircuitIR;
#[test]
fn probe_closed() {
    let ir: CircuitIR = serde_json::from_str(include_str!(
        "../../../examples/m3b_buck_closed_loop.circuit.json"
    ))
    .unwrap();
    let net = Netlist::from_ir(&ir).unwrap();
    for tol in [1e-2_f64, 5e-3, 3e-3] {
        let o = PopOptions {
            tol,
            rel_tol: 1e-3,
            ..PopOptions::default()
        };
        let p = solve_pop_with(&net, &o);
        println!(
            "TOL {tol:e} conv={} it={} res={:.3e} vout={:.6}",
            p.converged, p.iterations, p.residual_norm, p.metrics.vout_avg
        );
    }
}
