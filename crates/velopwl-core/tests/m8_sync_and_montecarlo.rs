use velopwl_core::ac::{sweep_control_to_output, AcOptions};
use velopwl_core::montecarlo::{run_monte_carlo, MonteCarloRequest, MonteCarloSpecs, ParamTolerance};
use velopwl_core::netlist::Netlist;
use velopwl_core::pop::solve_pop;
use velopwl_core::transient::run_transient;
use velopwl_ir::CircuitIR;

#[test]
fn m8_sync_buck_deadtime_non_overlap_and_efficiency() {
    let txt = include_str!("../../../examples/m8_sync_buck_12v3v3_deadtime.circuit.json");
    let ir: CircuitIR = serde_json::from_str(txt).unwrap();
    let diags = velopwl_ir::validate(&ir);
    assert!(diags.is_empty(), "sync buck diagnostics: {diags:?}");
    let net = Netlist::from_ir(&ir).unwrap();

    let pop = solve_pop(&net);
    assert!(pop.converged, "sync buck POP failed: res={:e}", pop.residual_norm);
    assert_eq!(pop.metrics.mode, "CCM");
    assert!(
        pop.metrics.vout_avg > 3.1 && pop.metrics.vout_avg < 3.6,
        "unexpected sync buck Vout={}",
        pop.metrics.vout_avg
    );
    assert!(
        pop.metrics.efficiency_pct > 93.0 && pop.metrics.efficiency_pct < 99.5,
        "expected >93% synchronous efficiency, got {:.2}%",
        pop.metrics.efficiency_pct
    );
    // Body diode conducts during the 80ns deadtime -> small nonzero diode loss (>0, << full async diode loss)
    assert!(
        pop.metrics.loss_breakdown.diode_cond_w > 0.01 && pop.metrics.loss_breakdown.diode_cond_w < 0.6,
        "unexpected deadtime body-diode loss: {} W",
        pop.metrics.loss_breakdown.diode_cond_w
    );

    // Verify ZERO shoot-through overlap: gate_hi and gate_lo are NEVER both HIGH at any sample!
    let ghi = &pop.one_cycle_probe_series[3];
    let glo = &pop.one_cycle_probe_series[4];
    assert_eq!(ghi.len(), glo.len());
    let mut both_low_count = 0usize;
    for (&h, &l) in ghi.iter().zip(glo.iter()) {
        assert!(!(h > 0.5 && l > 0.5), "shoot-through overlap detected!");
        if h < 0.5 && l < 0.5 {
            both_low_count += 1;
        }
    }
    assert!(both_low_count > 0, "expected deadtime intervals where both gates are LOW");

    // Verify transient agrees with POP and direct AC Gvd converges
    let tr = run_transient(&net);
    assert!(tr.converged);
    assert!((tr.metrics.vout_avg - pop.metrics.vout_avg).abs() < 0.02);

    let ac = sweep_control_to_output(&net, &pop, &AcOptions::default());
    assert!(ac.converged);
    assert!(ac.dc_gain_db > 18.0 && ac.dc_gain_db < 25.0, "sync buck Gvd DC={}", ac.dc_gain_db);
}

#[test]
fn m8_monte_carlo_parallel_tolerance_and_yield() {
    let txt = include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json");
    let ir: CircuitIR = serde_json::from_str(txt).unwrap();

    let req = MonteCarloRequest {
        tolerances: vec![
            ParamTolerance {
                param: "L".into(),
                tolerance_pct: 15.0,
                distribution: "gaussian".into(),
            },
            ParamTolerance {
                param: "C".into(),
                tolerance_pct: 20.0,
                distribution: "gaussian".into(),
            },
            ParamTolerance {
                param: "Rload".into(),
                tolerance_pct: 10.0,
                distribution: "uniform".into(),
            },
        ],
        samples: 40,
        seed: 42,
        include_stability: true,
        source_id: None,
        specs: MonteCarloSpecs {
            vout_min: Some(4.70),
            vout_max: Some(4.90),
            max_ripple_pp: Some(0.01),
            min_efficiency_pct: Some(85.0),
            min_phase_margin_deg: None,
            require_stable: true,
        },
    };

    let r1 = run_monte_carlo(&ir, &req).unwrap();
    let r2 = run_monte_carlo(&ir, &req).unwrap();
    assert_eq!(r1.total_samples, 40);
    assert_eq!(r1.converged_count, 40);
    assert!(r1.yield_pct > 90.0, "unexpected yield={}", r1.yield_pct);
    assert!(r1.vout_stats.as_ref().unwrap().mean > 4.75);
    // Deterministic seeded PRNG produces bit-identical means
    assert_eq!(
        r1.vout_stats.as_ref().unwrap().mean,
        r2.vout_stats.as_ref().unwrap().mean
    );
}
