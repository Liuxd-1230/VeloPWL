use velopwl_core::netlist::Netlist;
use velopwl_core::transient::run_transient;
use velopwl_ir::CircuitIR;

fn interp(samples: &[velopwl_core::metrics::Sample], t: f64) -> f64 {
    for w in samples.windows(2) {
        if w[0].t <= t && t <= w[1].t {
            let f = (t - w[0].t) / (w[1].t - w[0].t);
            return w[0].vout + f * (w[1].vout - w[0].vout);
        }
    }
    samples.last().unwrap().vout
}

const SW: &str = r#"{
  "schemaVersion": "0.1.0",
  "nodes": ["gnd", "vin", "vout"], "ground": "gnd",
  "elements": [
    {"id":"V1","kind":"vsource","p":"vin","n":"gnd","waveform":{"type":"dc","value":10.0}},
    {"id":"R1","kind":"resistor","p":"vin","n":"vout","r":1000.0},
    {"id":"S1","kind":"pwl_switch","p":"vout","n":"gnd","on":{"r":0.01},"off":{"r":1.0e6},
     "control":{"type":"clock","freq":1000.0,"duty":0.5,"phaseDeg":0.0}}
  ],
  "analyses": [{"id":"t","kind":"transient","tEnd":2.0e-3,"hInit":1e-9,"hMin":1e-12,"hMax":2.0e-6,"metricsWindowCycles":1}]
}"#;

#[test]
fn m1a_clock_switch_stamp_toggles() {
    let ir: CircuitIR = serde_json::from_str(SW).unwrap();
    let net = Netlist::from_ir(&ir).unwrap();
    let r = run_transient(&net);
    assert!(r.converged, "{:?}", r.diagnostics);
    let low = interp(&r.samples, 0.2e-3); // first half of cycle: clock ON -> switch closed -> ~0
    let high = interp(&r.samples, 0.7e-3); // second half: clock OFF -> ~10 via R1
    println!("switch low={low} high={high} stats={:?}", r.stats);
    assert!(low < 0.05, "switch ON should pull vout low, got {low}");
    assert!(high > 9.0, "switch OFF should give ~10, got {high}");
    assert!(r.stats.events >= 2, "expected clock events");
}

#[test]
fn m1a_integrate_signs_are_consistent() {
    use velopwl_core::integrate::{cap_companion, cap_current};
    use velopwl_core::netlist::IntegrationMethod;
    let (g_be, i_be) = cap_companion(1e-6, 1e-6, IntegrationMethod::BackwardEuler, 2.0, 0.0);
    assert_eq!(g_be, 1.0);
    assert_eq!(i_be, 2.0);
    let (g_tr, i_tr) = cap_companion(1e-6, 1e-6, IntegrationMethod::Trapezoidal, 2.0, 3.0);
    assert_eq!(g_tr, 2.0);
    assert_eq!(i_tr, 7.0); // +(2C/h)v + i : same sign convention as BE
    let ic = cap_current(1e-6, 1e-6, IntegrationMethod::Trapezoidal, 4.0, 2.0, 3.0);
    assert_eq!(ic, 2.0 * 1.0 * 2.0 - 3.0); // 2C/h*(v1-v0)-i0
}
