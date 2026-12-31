use velopwl_core::{cancellation::Token, netlist::Netlist, transient::run_transient};
use velopwl_ir::CircuitIR;

fn buck() -> Netlist {
    let ir: CircuitIR =
        serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json")).unwrap();
    let mut net = Netlist::from_ir(&ir).unwrap();
    net.options.t_end = 100e-6;
    net
}

#[test]
fn cancellation_stops_solver_and_does_not_poison_next_request() {
    let net = buck();
    {
        let token = Token::default();
        let _guard = token.enter();
        token.cancel();
        let result = run_transient(&net);
        assert!(!result.converged);
        assert_eq!(result.stats.steps, 0);
        assert!(result.diagnostics.iter().any(|d| d.code == "NUM-CANCELLED"));
    }
    assert!(run_transient(&net).converged);
}

#[test]
fn adaptive_step_rejects_large_errors_and_matches_fine_grid() {
    let mut net = buck();
    net.options.lte_rel_tol = Some(1e-5);
    let adaptive = run_transient(&net);
    net.options.lte_rel_tol = None;
    net.options.h_max = 5e-9;
    let reference = run_transient(&net);
    assert!(adaptive.converged && reference.converged);
    assert!(adaptive.stats.rejected_steps > 0);
    assert!((adaptive.metrics.vout_avg - reference.metrics.vout_avg).abs() < 0.005);
}
