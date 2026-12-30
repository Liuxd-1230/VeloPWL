use serde_json::json;
use velopwl_core::ac::{sweep_control_to_output, AcOptions};
use velopwl_core::netlist::{Device, Netlist, SwitchControlSpec};
use velopwl_core::pop::solve_pop;
use velopwl_core::stability::analyze_stability;
use velopwl_core::transient::{
    initial_state, run_transient, solve_lcp_modes, SolveStats, LCP_ENUM_MAX_DIODES,
};
use velopwl_ir::CircuitIR;

fn parse_ir(v: serde_json::Value) -> CircuitIR {
    serde_json::from_value(v).expect("CircuitIR")
}

#[test]
fn singular_conflicting_voltage_sources_fail_cleanly_instead_of_hanging() {
    let ir = parse_ir(json!({
        "schemaVersion": "0.1.0",
        "nodes": ["gnd", "a"],
        "ground": "gnd",
        "elements": [
            {"id": "V1", "kind": "vsource", "p": "a", "n": "gnd",
             "waveform": {"type": "dc", "value": 1.0}},
            {"id": "V2", "kind": "vsource", "p": "a", "n": "gnd",
             "waveform": {"type": "dc", "value": 2.0}},
            {"id": "R1", "kind": "resistor", "p": "a", "n": "gnd", "r": 1.0}
        ],
        "analyses": [{"id": "tran", "kind": "transient", "tEnd": 1.0e-3, "hMax": 1.0e-6}]
    }));
    let net = Netlist::from_ir(&ir).expect("compile singular net");
    let t0 = std::time::Instant::now();
    let res = run_transient(&net);
    let elapsed = t0.elapsed();
    assert!(
        elapsed.as_secs_f64() < 5.0,
        "singular transient hung for {:?}",
        elapsed
    );
    assert!(!res.converged, "singular circuit must not report convergence");
    assert!(
        res.diagnostics
            .iter()
            .any(|d| d.code == "NUM-SINGULAR" || d.code == "NUM-MAX-REJECTS"),
        "expected singular/reject diagnostic, got {:?}",
        res.diagnostics
    );
    assert!(res.stats.rejected_steps > 0);
}

#[test]
fn inverted_step_bounds_fail_without_clamp_panic() {
    let ir: CircuitIR =
        serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json")).unwrap();
    let mut net = Netlist::from_ir(&ir).unwrap();
    net.options.h_min = 1e-6;
    net.options.h_max = 1e-9;
    net.options.t_end = 1e-6;
    let res = run_transient(&net);
    assert!(!res.converged);
    assert!(
        res.diagnostics.iter().any(|d| d.code == "NUM-BAD-STEP"),
        "{:?}",
        res.diagnostics
    );
}

#[test]
fn lcp_with_64_diodes_does_not_panic_on_shift_overflow() {
    let mut nodes = vec!["gnd".to_string(), "a".to_string()];
    let mut elements = vec![
        json!({"id": "V1", "kind": "vsource", "p": "a", "n": "gnd",
               "waveform": {"type": "dc", "value": 1.0}}),
        json!({"id": "R1", "kind": "resistor", "p": "a", "n": "gnd", "r": 10.0}),
    ];
    for i in 0..64 {
        let n = format!("d{i}");
        nodes.push(n.clone());
        elements.push(json!({"id": format!("Rd{i}"), "kind": "resistor", "p": "a", "n": n, "r": 1000.0}));
        elements.push(json!({
            "id": format!("D{i}"),
            "kind": "diode",
            "anode": n,
            "cathode": "gnd",
            "vf": 0.3,
            "ron": 0.05,
            "roff": 1e8
        }));
    }
    let ir = parse_ir(json!({
        "schemaVersion": "0.1.0",
        "nodes": nodes,
        "ground": "gnd",
        "elements": elements,
        "analyses": [{"id": "tran", "kind": "transient", "tEnd": 1.0e-7, "hMax": 1.0e-8}]
    }));
    let net = Netlist::from_ir(&ir).expect("compile 64-diode net");
    assert_eq!(net.diode_indices().len(), 64);
    assert!(net.diode_indices().len() > LCP_ENUM_MAX_DIODES);
    let st = initial_state(&net);
    let pref = vec![false; 64];
    let mut stats = SolveStats::default();
    let t0 = std::time::Instant::now();
    let modes = solve_lcp_modes(&net, &st, 1e-9, &pref, &mut stats);
    assert!(
        t0.elapsed().as_secs_f64() < 5.0,
        "64-diode LCP took {:?}",
        t0.elapsed()
    );
    assert!(
        modes.is_some(),
        "iterative LCP should find a mode for this passive diode bank"
    );
    assert!(
        stats.max_mode_pivots < (1 << 16),
        "must not enumerate 2^64 or even 2^16 modes, pivots={}",
        stats.max_mode_pivots
    );
}

#[test]
fn nan_floquet_eigenvalues_are_not_reported_stable() {
    let ir: CircuitIR =
        serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json")).unwrap();
    let net = Netlist::from_ir(&ir).unwrap();
    let mut pop = solve_pop(&net);
    assert!(pop.converged, "{:?}", pop.diagnostics);
    pop.monodromy_phi = vec![vec![f64::NAN, 0.0], vec![0.0, 0.1]];
    let stab = analyze_stability(&net, &pop, None);
    assert!(
        !stab.floquet_stable,
        "NaN eigenvalues must not be treated as a stable spectrum: {:?}",
        stab
    );
    assert!(!stab.max_floquet_mag.is_finite() || stab.max_floquet_mag >= 1.0);
    assert_eq!(stab.overall_health, "UNSTABLE_OR_RISK");
}

fn complementary_clock_buck() -> CircuitIR {
    parse_ir(json!({
        "schemaVersion": "0.1.0",
        "nodes": ["gnd", "vin", "sw", "vout"],
        "ground": "gnd",
        "elements": [
            {"id": "V1", "kind": "vsource", "p": "vin", "n": "gnd",
             "waveform": {"type": "dc", "value": 12.0}},
            {"id": "S_HI", "kind": "pwl_switch", "p": "vin", "n": "sw",
             "on": {"r": 0.02}, "off": {"r": 1e7},
             "control": {"type": "clock", "freq": 200000.0, "duty": 0.40, "phaseDeg": 0.0}},
            {"id": "S_LO", "kind": "pwl_switch", "p": "sw", "n": "gnd",
             "on": {"r": 0.02}, "off": {"r": 1e7},
             "control": {"type": "clock", "freq": 200000.0, "duty": 0.60, "phaseDeg": 144.0}},
            {"id": "L1", "kind": "inductor", "p": "sw", "n": "vout", "l": 47e-6, "ic": 0.8},
            {"id": "C1", "kind": "capacitor", "p": "vout", "n": "gnd", "c": 220e-6, "ic": 4.8},
            {"id": "R1", "kind": "resistor", "p": "vout", "n": "gnd", "r": 5.0}
        ],
        "analyses": [{"id": "tran", "kind": "transient", "tEnd": 0.002, "hMax": 1e-7, "metricsWindowCycles": 4}]
    }))
}

fn clock_of(net: &Netlist, id: &str) -> (f64, f64) {
    for d in &net.devices {
        if let Device::PwlSwitch {
            id: sid,
            control: SwitchControlSpec::Clock(clock),
            ..
        } = d
        {
            if sid == id {
                return (clock.duty, clock.phase);
            }
        }
    }
    panic!("clock switch {id} not found");
}

#[test]
fn complementary_clock_duties_are_preserved_under_ac_perturbation() {
    let ir = complementary_clock_buck();
    let net = Netlist::from_ir(&ir).unwrap();
    let (d_hi, p_hi) = clock_of(&net, "S_HI");
    let (d_lo, p_lo) = clock_of(&net, "S_LO");
    assert!((d_hi - 0.40).abs() < 1e-12);
    assert!((d_lo - 0.60).abs() < 1e-12);
    assert!(
        (p_lo - p_hi).abs() > 1e-9,
        "complementary phase must stay distinct"
    );

    // Drive the public AC path: gamma_d internally calls net_with_duty. If every clock
    // were overwritten with the same duty, the low-side would stop being complementary
    // and the POP/AC operating point would shoot through or collapse.
    let pop = solve_pop(&net);
    assert!(
        pop.converged,
        "complementary clock buck POP failed: {:?}",
        pop.diagnostics
    );
    let ac = sweep_control_to_output(
        &net,
        &pop,
        &AcOptions {
            f_start: 100.0,
            f_stop: 20_000.0,
            points_per_decade: 8,
            duty_delta: 1e-4,
        },
    );
    assert!(ac.converged, "complementary AC failed: {:?}", ac.diagnostics);
    assert!(
        ac.dc_gain_db > 15.0 && ac.dc_gain_db < 25.0,
        "sync/complementary buck Gvd DC should stay near 12 V (~21.6 dB), got {}",
        ac.dc_gain_db
    );

    // Re-read original net clocks: perturbation must be non-destructive.
    let (d_hi2, _) = clock_of(&net, "S_HI");
    let (d_lo2, _) = clock_of(&net, "S_LO");
    assert!((d_hi2 - 0.40).abs() < 1e-12);
    assert!((d_lo2 - 0.60).abs() < 1e-12);
}
