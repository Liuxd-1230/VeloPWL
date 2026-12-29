use velopwl_core::ac::{sweep_control_to_output, AcOptions};
use velopwl_core::netlist::Netlist;
use velopwl_core::pop::solve_pop;
use velopwl_ir::CircuitIR;

fn near_min_phase(pts: &[velopwl_core::ac::AcPoint], f0: f64) -> f64 {
    pts.iter()
        .min_by(|a, b| {
            (a.freq_hz - f0)
                .abs()
                .partial_cmp(&(b.freq_hz - f0).abs())
                .unwrap()
        })
        .unwrap()
        .phase_deg
}
fn phase_crosses_minus90_near(pts: &[velopwl_core::ac::AcPoint], f0: f64) -> bool {
    pts.windows(2).any(|w| {
        let lo = w[0].freq_hz.min(w[1].freq_hz);
        let hi = w[0].freq_hz.max(w[1].freq_hz);
        let within = hi >= f0 * 0.8 && lo <= f0 * 1.25;
        let a = w[0].phase_deg + 90.0;
        let b = w[1].phase_deg + 90.0;
        within && a * b <= 0.0
    })
}

#[test]
fn m2_ac_ccm_gvd_bode_baseline() {
    let ir: CircuitIR =
        serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json")).unwrap();
    let net = Netlist::from_ir(&ir).unwrap();
    let pop = solve_pop(&net);
    let ac = sweep_control_to_output(&net, &pop, &AcOptions::default());
    println!(
        "AC CCM: conv={} dc={:.3} f0={:?} fc={:?} pm={:?} gm={:?} max={:.2}",
        ac.converged,
        ac.dc_gain_db,
        ac.resonant_peak_hz,
        ac.fc_hz,
        ac.phase_margin_deg,
        ac.gain_margin_db,
        ac.max_mag_db
    );
    assert!(ac.converged, "{:?}", ac.diagnostics);
    assert!((ac.dc_gain_db - 21.72).abs() <= 0.2, "dc {}", ac.dc_gain_db);
    let f0 = ac.resonant_peak_hz.unwrap();
    assert!((f0 - 1565.0).abs() / 1565.0 <= 0.02, "f0 {f0}");
    assert!(
        phase_crosses_minus90_near(&ac.points, f0),
        "phase no -90 cross near f0: {}",
        near_min_phase(&ac.points, f0)
    );
    let fc = ac.fc_hz.expect("fc must exist");
    assert!((5000.0..=6000.0).contains(&fc), "fc {fc}");
    assert!(ac.phase_margin_deg.is_some());
}

#[test]
fn m2_ac_dcm_gvd_features() {
    let ir: CircuitIR =
        serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_dcm.circuit.json")).unwrap();
    let net = Netlist::from_ir(&ir).unwrap();
    let pop = solve_pop(&net);
    let ac = sweep_control_to_output(&net, &pop, &AcOptions::default());
    let minph = ac
        .points
        .iter()
        .map(|p| p.phase_deg)
        .fold(f64::INFINITY, f64::min);
    println!(
        "AC DCM: conv={} dc={:.3} max={:.3} minphase={:.1} fc={:?} pm={:?}",
        ac.converged, ac.dc_gain_db, ac.max_mag_db, minph, ac.fc_hz, ac.phase_margin_deg
    );
    assert!(ac.converged);
    assert!(
        (ac.dc_gain_db - 19.676).abs() <= 0.5,
        "dc DCM {} vs 19.676",
        ac.dc_gain_db
    );
    assert!(
        ac.max_mag_db - ac.dc_gain_db <= 1.0,
        "DCM peak too sharp: {}",
        ac.max_mag_db - ac.dc_gain_db
    );
    assert!(minph > -150.0, "DCM phase collapse: {minph}");
    assert!(ac.points.iter().all(|p| p.phase_deg > -180.0));
}
