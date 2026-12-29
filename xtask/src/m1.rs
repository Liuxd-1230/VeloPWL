use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask has parent")
        .to_path_buf()
}
fn pct(a: f64, e: f64) -> f64 {
    (a - e).abs() / e.abs() * 100.0
}

fn energy_gap(samples: &[velopwl_core::metrics::Sample], rload: f64, vin: f64, period: f64) -> (f64, f64) {
    let last = samples.last().unwrap().t;
    let sv: Vec<_> = samples.iter().filter(|s| s.t >= last - 4.0 * period).collect();
    let (mut ein, mut eout, mut dur) = (0.0, 0.0, 0.0);
    for w in sv.windows(2) {
        let dt = w[1].t - w[0].t;
        ein += 0.5 * (-w[0].iin - w[1].iin) * dt * vin;
        eout += 0.5 * (w[0].vout * w[0].vout + w[1].vout * w[1].vout) * dt / rload;
        dur += dt;
    }
    (ein / dur, eout / dur)
}

pub fn gate_m1() -> Result<(), String> {
    use velopwl_core::netlist::Netlist;
    use velopwl_core::transient::run_transient;
    let root = root();
    println!("== VeloPWL M1 gate ==");

    for rel in [
        "crates/velopwl-core/src/netlist.rs",
        "crates/velopwl-core/src/mna.rs",
        "crates/velopwl-core/src/integrate.rs",
        "crates/velopwl-core/src/transient.rs",
        "crates/velopwl-core/src/metrics.rs",
        "crates/velopwl-core/tests/m1a_linear.rs",
        "crates/velopwl-core/tests/m1a_switch.rs",
        "crates/velopwl-core/tests/m1_buck_ccm.rs",
        "crates/velopwl-core/tests/m1_buck_dcm.rs",
        "crates/velopwl-core/tests/m1_event_zero_cross.rs",
        "crates/velopwl-core/tests/m1_diode_chatter.rs",
        "crates/velopwl-core/tests/m1_gate.rs",
        "crates/velopwl-core/tests/m1_hardening_regression.rs",
    ] {
        if !root.join(rel).exists() {
            return Err(format!("missing M1 artifact: {rel}"));
        }
    }
    println!("[ok] M1 source/test artifacts present");

    let out = Command::new("cargo")
        .args(["test", "--release", "--workspace", "--all-targets", "--quiet"])
        .current_dir(&root)
        .output()
        .map_err(|e| format!("cargo test --release: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    print!("{}", stdout);
    eprint!("{}", stderr);
    if !out.status.success() {
        return Err(format!("cargo test --release failed ({:?})", out.status.code()));
    }
    let pass_lines: Vec<&str> = stdout.lines().filter(|l| l.contains("test result:")).collect();
    let summary = pass_lines.join(" | ");
    println!("[ok] cargo test --release --workspace passed");

    let mut results: Vec<(&str, velopwl_core::transient::TransientResult)> = Vec::new();
    for (name, file) in [
        ("CCM", "examples/m1_buck_12v5v_ccm.circuit.json"),
        ("DCM", "examples/m1_buck_12v5v_dcm.circuit.json"),
    ] {
        let text = fs::read_to_string(root.join(file)).map_err(|e| e.to_string())?;
        let ir: velopwl_ir::CircuitIR = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let net = Netlist::from_ir(&ir).map_err(|e| e.to_string())?;
        let r = run_transient(&net);
        println!(
            "[{name}] converged={} metrics={:?} stats={:?}",
            r.converged, r.metrics, r.stats
        );
        if !r.converged {
            return Err(format!("{name}: not converged: {:?}", r.diagnostics));
        }
        results.push((name, r));
    }
    let c = &results[0].1;
    let d = &results[1].1;
    if c.metrics.mode != "CCM" || d.metrics.mode != "DCM" {
        return Err("mode mismatch".into());
    }

    let e = [
        ("G1 vout_avg", c.metrics.vout_avg, 4.79384, 1.0),
        ("G1 ripple_pp", c.metrics.vout_ripple_pp, 0.0009014, 5.0),
        ("G1 il_peak", c.metrics.il_peak, 1.11742, 1.0),
        ("G1 il_valley", c.metrics.il_valley, 0.80012, 1.0),
        ("G2 vout_avg", d.metrics.vout_avg, 5.78683, 1.0),
        ("G2 il_peak", d.metrics.il_peak, 0.27510, 1.0),
        ("G2 ripple_pp", d.metrics.vout_ripple_pp, 0.000883, 5.0),
    ];
    for (k, got, want, tol) in e {
        let err = pct(got, want);
        println!(
            "[{}] got={:.6} want={:.6} err={:.4}% (tol {}%)",
            k, got, want, err, tol
        );
        if err > tol {
            return Err(format!("{k}: {got} vs {want} err {err:.3}% > {tol}%"));
        }
    }
    for (name, r) in &results {
        if r.stats.max_mode_pivots > 8 {
            return Err(format!("{name}: max_mode_pivots {}", r.stats.max_mode_pivots));
        }
        println!(
            "[{name}] diode_toggles={} max_mode_pivots={} rejected={} steps={}",
            r.stats.diode_toggles, r.stats.max_mode_pivots, r.stats.rejected_steps, r.stats.steps
        );
    }
    let c_cycles = (c.samples.last().unwrap().t / 5.0e-6).round() as u64;
    let d_cycles = (d.samples.last().unwrap().t / 5.0e-6).round() as u64;
    if c.stats.diode_toggles != 2 * c_cycles || d.stats.diode_toggles != 2 * d_cycles {
        return Err("diode toggles != 2 per cycle".into());
    }

    let period = 5.0e-6_f64;
    let dev = d
        .events
        .iter()
        .filter(|x| x.kind == "diode")
        .last()
        .ok_or("no DCM diode event")?;
    let local = dev.time - (dev.time / period).floor() * period;
    let expected = (5.0_f64 / 12.0 + 0.42465267484139935) * period;
    let zerr = (local - expected).abs();
    println!(
        "[G3] zero-cross local={:e} expected={:e} err={:e}",
        local, expected, zerr
    );
    if zerr > 1.0e-9 {
        return Err(format!("G3 zero-cross err {zerr:e}"));
    }

    let (pin, pout) = energy_gap(&c.samples, 5.0, 12.0, period);
    let (pin2, pout2) = energy_gap(&d.samples, 50.0, 12.0, period);
    println!(
        "[G5] CCM Pin={pin:.5} Pout={pout:.5} loss={:.5}; DCM Pin={pin2:.5} Pout={pout2:.5} loss={:.5}",
        pin - pout,
        pin2 - pout2
    );
    if !(pin > pout && (pin - pout) / pout < 0.10) {
        return Err("G5 CCM energy gap".into());
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|x| x.as_secs())
        .unwrap_or(0);
    let report = format!(
        "# M1 gate report\n\n- status: **PASS**\n- generated_by: cargo xtask gate m1\n- epoch_secs: {ts}\n- command: cargo test --release --workspace --all-targets --quiet\n- cargo_test: {summary}\n\n## M1 acceptance metrics (loss-included baseline)\n\n| item | got | want | err |\n|---|---:|---:|---:|\n| G1 CCM vout_avg (V) | {:.6} | 4.79384 | {:.4}% |\n| G1 CCM vout_ripple_pp (V) | {:.7} | 0.0009014 | {:.4}% |\n| G1 CCM il_peak (A) | {:.6} | 1.11742 | {:.4}% |\n| G1 CCM il_valley (A) | {:.6} | 0.80012 | {:.4}% |\n| G2 DCM vout_avg (V) | {:.6} | 5.78683 | {:.4}% |\n| G2 DCM il_peak (A) | {:.6} | 0.27510 | {:.4}% |\n| G2 DCM vout_ripple_pp (V) | {:.7} | 0.000883 | {:.4}% |\n| G3 DCM zero-cross err (s) | {:.3e} | <=1e-9 | |\n| G4 CCM diode_toggles | {} | {} (2/cycle) | |\n| G4 DCM diode_toggles | {} | {} (2/cycle) | |\n| G4 max_mode_pivots | {} | <=8 | |\n| G5 CCM Pin/Pout (W) | {:.4}/{:.4} | | loss {:.4} |\n\n## stats\n- CCM: {:?}\n- DCM: {:?}\n",
        c.metrics.vout_avg, pct(c.metrics.vout_avg, 4.79384),
        c.metrics.vout_ripple_pp, pct(c.metrics.vout_ripple_pp, 0.0009014),
        c.metrics.il_peak, pct(c.metrics.il_peak, 1.11742),
        c.metrics.il_valley, pct(c.metrics.il_valley, 0.80012),
        d.metrics.vout_avg, pct(d.metrics.vout_avg, 5.78683),
        d.metrics.il_peak, pct(d.metrics.il_peak, 0.27510),
        d.metrics.vout_ripple_pp, pct(d.metrics.vout_ripple_pp, 0.000883),
        zerr, c.stats.diode_toggles, 2*c_cycles, d.stats.diode_toggles, 2*d_cycles, c.stats.max_mode_pivots.max(d.stats.max_mode_pivots),
        pin, pout, pin-pout, c.stats, d.stats
    );
    fs::create_dir_all(root.join("docs/gates")).map_err(|e| e.to_string())?;
    fs::write(root.join("docs/gates/m1_report.md"), report).map_err(|e| e.to_string())?;
    println!("== M1 GATE: PASS ==");
    Ok(())
}
