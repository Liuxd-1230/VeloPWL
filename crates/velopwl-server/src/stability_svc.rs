//! Stability analysis service helper for velopwl-server.

use velopwl_core::ac::{sweep_control_to_output, sweep_loop_gain, AcOptions};
use velopwl_core::netlist::Netlist;
use velopwl_core::pop::{solve_pop_with, PopOptions, PopResult};
use velopwl_core::stability::{analyze_stability, StabilityReport};
use velopwl_ir::CircuitIR;

pub fn run_full_stability(ir: &CircuitIR) -> Result<(PopResult, StabilityReport), String> {
    let net = Netlist::from_ir(ir).map_err(|e| format!("netlist: {e}"))?;
    let mut pop = solve_pop_with(&net, &PopOptions::default());
    if !pop.converged {
        let relaxed = PopOptions {
            tol: 5.0e-3,
            rel_tol: 1.0e-3,
            ..PopOptions::default()
        };
        let q = solve_pop_with(&net, &relaxed);
        if q.converged {
            pop = q;
        }
    }
    let has_ctrl = ir.elements.iter().any(|e| {
        matches!(
            e,
            velopwl_ir::Element::Comparator { .. } | velopwl_ir::Element::Sawtooth { .. }
        )
    });
    let ref_id = ir
        .elements
        .iter()
        .find_map(|e| match e {
            velopwl_ir::Element::Vsource { id, .. }
                if id.to_ascii_uppercase().contains("REF") =>
            {
                Some(id.clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| "VREF".to_string());
    let (ac_mode, ac) = if has_ctrl {
        ("loop_gain", sweep_loop_gain(&net, &pop, &ref_id, &AcOptions::default()))
    } else {
        ("gvd", sweep_control_to_output(&net, &pop, &AcOptions::default()))
    };
    let rep = analyze_stability(&net, &pop, Some((ac_mode, &ac)));
    Ok((pop, rep))
}
