use velopwl_core::netlist::Netlist;
use velopwl_core::transient::{run_transient, TransientResult};
use velopwl_ir::CircuitIR;

fn run(json: &str) -> TransientResult {
    let ir: CircuitIR = serde_json::from_str(json).expect("parse IR");
    let net = Netlist::from_ir(&ir).expect("compile netlist");
    run_transient(&net)
}
fn interp(samples: &[velopwl_core::metrics::Sample], t: f64) -> f64 {
    for w in samples.windows(2) {
        if w[0].t <= t && t <= w[1].t {
            let f = (t - w[0].t) / (w[1].t - w[0].t);
            return w[0].vout + f * (w[1].vout - w[0].vout);
        }
    }
    samples.last().unwrap().vout
}
const RC: &str = r#"{
  "schemaVersion": "0.1.0",
  "nodes": ["gnd", "vin", "vout"], "ground": "gnd",
  "elements": [
    {"id":"V1","kind":"vsource","p":"vin","n":"gnd","waveform":{"type":"dc","value":5.0}},
    {"id":"R1","kind":"resistor","p":"vin","n":"vout","r":1000.0},
    {"id":"C1","kind":"capacitor","p":"vout","n":"gnd","c":1.0e-6}
  ],
  "analyses": [{"id":"t","kind":"transient","tEnd":5.0e-3,"hInit":1e-9,"hMin":1e-12,"hMax":1e-5,"metricsWindowCycles":1}]
}"#;
#[test]
fn m1a_rc_step_matches_analytic() {
    let r = run(RC);
    assert!(r.converged, "{:?}", r.diagnostics);
    let v1 = interp(&r.samples, 1.0e-3);
    let expect1 = 5.0 * (1.0 - (-1.0f64).exp());
    let vend = r.samples.last().unwrap().vout;
    println!(
        "RC v(1ms)={} expect {} vend={} stats={:?}",
        v1, expect1, vend, r.stats
    );
    assert!(
        (v1 - expect1).abs() / expect1 < 0.01,
        "RC at 1ms err: {v1} vs {expect1}"
    );
    assert!(
        (vend - 5.0 * (1.0 - (-5.0f64).exp())).abs() < 0.02,
        "RC final {vend}"
    );
}
const RLC: &str = r#"{
  "schemaVersion": "0.1.0",
  "nodes": ["gnd", "vin", "mid", "vout"], "ground": "gnd",
  "elements": [
    {"id":"V1","kind":"vsource","p":"vin","n":"gnd","waveform":{"type":"dc","value":10.0}},
    {"id":"R1","kind":"resistor","p":"vin","n":"mid","r":10.0},
    {"id":"L1","kind":"inductor","p":"mid","n":"vout","l":0.01,"ic":0.0},
    {"id":"C1","kind":"capacitor","p":"vout","n":"gnd","c":1.0e-5,"ic":0.0}
  ],
  "analyses": [{"id":"t","kind":"transient","tEnd":1.0e-2,"hInit":1e-9,"hMin":1e-12,"hMax":2.0e-6,"metricsWindowCycles":1}]
}"#;
#[test]
fn m1a_rlc_series_matches_analytic_and_rings() {
    let r = run(RLC);
    assert!(r.converged, "{:?}", r.diagnostics);
    let alpha = 500.0_f64;
    let w0 = 1.0 / (0.01_f64 * 1.0e-5).sqrt();
    let wd = (w0 * w0 - alpha * alpha).sqrt();
    let t = 5.0e-4_f64;
    let expect = 10.0 * (1.0 - (-alpha * t).exp() * ((wd * t).cos() + (alpha / wd) * (wd * t).sin()));
    let got = interp(&r.samples, t);
    let vmax = r.samples.iter().map(|s| s.vout).fold(f64::NEG_INFINITY, f64::max);
    println!(
        "RLC v(0.5ms)={got} expect={expect} vmax={vmax} vend={} stats={:?}",
        r.samples.last().unwrap().vout,
        r.stats
    );
    assert!(
        (got - expect).abs() / 10.0 < 0.01,
        "RLC at 0.5ms: {got} vs {expect}"
    );
    assert!(vmax > 10.0, "expected overshoot; vmax={vmax}");
    let te = r.samples.last().unwrap().t;
    let expect_end = 10.0 * (1.0 - (-alpha * te).exp() * ((wd * te).cos() + (alpha / wd) * (wd * te).sin()));
    assert!(
        (r.samples.last().unwrap().vout - expect_end).abs() < 0.01,
        "RLC final vs analytic: {} vs {}",
        r.samples.last().unwrap().vout,
        expect_end
    );
}
