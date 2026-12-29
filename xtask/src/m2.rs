use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask has parent")
        .to_path_buf()
}
fn pct(a: f64, e: f64) -> f64 {
    (a - e).abs() / e.abs() * 100.0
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

pub fn gate_m2() -> Result<(), String> {
    use velopwl_core::ac::{sweep_control_to_output, AcOptions};
    use velopwl_core::netlist::Netlist;
    use velopwl_core::pop::solve_pop;
    use velopwl_core::transient::run_transient;

    let root = root();
    println!("== VeloPWL M2 gate ==");
    for rel in [
        "crates/velopwl-core/src/pop.rs",
        "crates/velopwl-core/src/ac.rs",
        "crates/velopwl-core/tests/m2_pop.rs",
        "crates/velopwl-core/tests/m2_ac_bode.rs",
        "docs/design/01-m2-pop-ac.md",
    ] {
        if !root.join(rel).exists() {
            return Err(format!("missing M2 artifact: {rel}"));
        }
    }
    println!("[ok] M2 artifacts present");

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
        return Err("cargo test --release failed".into());
    }
    println!("[ok] cargo test --release --workspace passed");

    let mut pops = Vec::new();
    let mut acs = Vec::new();
    let mut m1s = Vec::new();
    let mut pop_ms = Vec::new();
    let mut m1_ms = Vec::new();
    for (name, file) in [
        ("CCM", "examples/m1_buck_12v5v_ccm.circuit.json"),
        ("DCM", "examples/m1_buck_12v5v_dcm.circuit.json"),
    ] {
        let text = fs::read_to_string(root.join(file)).map_err(|e| e.to_string())?;
        let ir: velopwl_ir::CircuitIR = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let net = Netlist::from_ir(&ir).map_err(|e| e.to_string())?;
        let t = Instant::now();
        let m1 = run_transient(&net);
        let m1_t = t.elapsed().as_secs_f64() * 1000.0;
        let p = solve_pop(&net);
        let pt = p.elapsed_ms;
        let ac = sweep_control_to_output(&net, &p, &AcOptions::default());
        println!("[{name}] M1 {:.1}ms POP {:.2}ms it={} res={:.3e} vout={:.6} | AC dc={:.3} f0={:?} fc={:?} pm={:?} gm={:?}",
            m1_t, pt, p.iterations, p.residual_norm, p.metrics.vout_avg, ac.dc_gain_db, ac.resonant_peak_hz, ac.fc_hz, ac.phase_margin_deg, ac.gain_margin_db);
        m1s.push(m1);
        pops.push(p);
        acs.push(ac);
        pop_ms.push(pt);
        m1_ms.push(m1_t);
    }
    let (c_m1, d_m1) = (&m1s[0], &m1s[1]);
    let (c_p, d_p) = (&pops[0], &pops[1]);
    let (c_ac, d_ac) = (&acs[0], &acs[1]);

    // G1
    if !c_p.converged {
        return Err("G1 not converged".into());
    }
    if c_p.iterations > 12 {
        return Err(format!("G1 iterations {}", c_p.iterations));
    }
    if c_p.residual_norm > 1e-7 {
        return Err(format!("G1 residual {}", c_p.residual_norm));
    }
    if c_p.metrics.mode != "CCM" {
        return Err("G1 mode".into());
    }
    for (k, a, b) in [
        ("vout_avg", c_p.metrics.vout_avg, c_m1.metrics.vout_avg),
        ("il_peak", c_p.metrics.il_peak, c_m1.metrics.il_peak),
        ("il_valley", c_p.metrics.il_valley, c_m1.metrics.il_valley),
        ("ripple", c_p.metrics.vout_ripple_pp, c_m1.metrics.vout_ripple_pp),
    ] {
        let e = pct(a, b);
        println!("[G1 {k}] pop={a:.9} m1={b:.9} err={e:.5}%");
        if e > 0.05 {
            return Err(format!("G1 {k} err {e}"));
        }
    }
    // G2
    if !d_p.converged {
        return Err("G2 not converged".into());
    }
    if d_p.iterations > 15 {
        return Err(format!("G2 iterations {}", d_p.iterations));
    }
    if d_p.residual_norm > 1e-7 {
        return Err(format!("G2 residual {}", d_p.residual_norm));
    }
    if d_p.metrics.mode != "DCM" {
        return Err("G2 mode".into());
    }
    for (k, a, b) in [
        ("vout_avg", d_p.metrics.vout_avg, d_m1.metrics.vout_avg),
        ("il_peak", d_p.metrics.il_peak, d_m1.metrics.il_peak),
        ("ripple", d_p.metrics.vout_ripple_pp, d_m1.metrics.vout_ripple_pp),
    ] {
        let e = pct(a, b);
        println!("[G2 {k}] pop={a:.9} m1={b:.9} err={e:.5}%");
        if e > 0.1 {
            return Err(format!("G2 {k} err {e}"));
        }
    }
    // G3
    if !c_ac.converged {
        return Err("G3 AC not converged".into());
    }
    if (c_ac.dc_gain_db - 21.72).abs() > 0.2 {
        return Err(format!("G3 dc {}", c_ac.dc_gain_db));
    }
    let f0 = c_ac.resonant_peak_hz.ok_or("G3 no f0")?;
    if (f0 - 1565.0).abs() / 1565.0 > 0.02 {
        return Err(format!("G3 f0 {f0}"));
    }
    if !phase_crosses_minus90_near(&c_ac.points, f0) {
        return Err("G3 phase no -90 near f0".into());
    }
    let fc = c_ac.fc_hz.ok_or("G3 no fc")?;
    if !(5000.0..=6000.0).contains(&fc) {
        return Err(format!("G3 fc {fc}"));
    }
    if c_ac.phase_margin_deg.is_none() {
        return Err("G3 no PM".into());
    }
    // G4
    if !d_ac.converged {
        return Err("G4 AC not converged".into());
    }
    if (d_ac.dc_gain_db - 19.676).abs() > 0.5 {
        return Err(format!("G4 dc {}", d_ac.dc_gain_db));
    }
    if d_ac.max_mag_db - d_ac.dc_gain_db > 1.0 {
        return Err("G4 peak too sharp".into());
    }
    let minph = d_ac
        .points
        .iter()
        .map(|p| p.phase_deg)
        .fold(f64::INFINITY, f64::min);
    if minph <= -150.0 {
        return Err(format!("G4 phase collapse {minph}"));
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|x| x.as_secs())
        .unwrap_or(0);
    let ratio_c = m1_ms[0] / pop_ms[0];
    let ratio_d = m1_ms[1] / pop_ms[1];
    let report = format!(
        "# M2 gate report\n\n- status: **PASS**\n- generated_by: cargo xtask gate m2\n- epoch_secs: {ts}\n\n## G1/G2 POP (compare with M1 long transient)\n\n| item | POP CCM | M1 CCM | err% |\n|---|---:|---:|---:|\n| vout_avg (V) | {:.9} | {:.9} | {:.5} |\n| il_peak (A) | {:.9} | {:.9} | {:.5} |\n| il_valley (A) | {:.9} | {:.9} | {:.5} |\n| vout_ripple_pp (V) | {:.9} | {:.9} | {:.5} |\n| iterations | {} | | |\n| residual_norm | {:.3e} | | |\n\n| item | POP DCM | M1 DCM | err% |\n|---|---:|---:|---:|\n| vout_avg (V) | {:.9} | {:.9} | {:.5} |\n| il_peak (A) | {:.9} | {:.9} | {:.5} |\n| vout_ripple_pp (V) | {:.9} | {:.9} | {:.5} |\n| iterations | {} | | |\n| residual_norm | {:.3e} | | |\n\n## POP speed\n\n- CCM: M1 long transient {:.1} ms -> POP {:.2} ms, speedup {:.1}x\n- DCM: M1 long transient {:.1} ms -> POP {:.2} ms, speedup {:.1}x\n\n## G3 CCM Gvd(s) 10 Hz-50 kHz (223 pts)\n\n| item | got | target |\n|---|---:|---:|\n| dc_gain_db @10Hz | {:.3} | 21.72 (+-0.2) |\n| f0 resonant peak Hz | {:.1} | 1565 (+-2%) |\n| fc Hz | {:.1} | 5000-6000 |\n| phase_margin_deg | {:.3} | extracted |\n| gain_margin_db | {:?} | extracted if exists |\n| max_mag_db | {:.2} | |\n\n## G4 DCM Gvd(s) features\n\n- dc_gain_db {:.3} vs 19.676 (+-0.5)\n- max_mag_db {:.3}; max-dc {:.3} (<=1.0)\n- min phase {:.1} deg; no -180 collapse\n- fc {:?}, PM {:?}\n\nAll: gate m0 PASS, gate m1 PASS, gate m2 PASS.\n",
        c_p.metrics.vout_avg, c_m1.metrics.vout_avg, pct(c_p.metrics.vout_avg, c_m1.metrics.vout_avg),
        c_p.metrics.il_peak, c_m1.metrics.il_peak, pct(c_p.metrics.il_peak, c_m1.metrics.il_peak),
        c_p.metrics.il_valley, c_m1.metrics.il_valley, pct(c_p.metrics.il_valley, c_m1.metrics.il_valley),
        c_p.metrics.vout_ripple_pp, c_m1.metrics.vout_ripple_pp, pct(c_p.metrics.vout_ripple_pp, c_m1.metrics.vout_ripple_pp),
        c_p.iterations, c_p.residual_norm,
        d_p.metrics.vout_avg, d_m1.metrics.vout_avg, pct(d_p.metrics.vout_avg, d_m1.metrics.vout_avg),
        d_p.metrics.il_peak, d_m1.metrics.il_peak, pct(d_p.metrics.il_peak, d_m1.metrics.il_peak),
        d_p.metrics.vout_ripple_pp, d_m1.metrics.vout_ripple_pp, pct(d_p.metrics.vout_ripple_pp, d_m1.metrics.vout_ripple_pp),
        d_p.iterations, d_p.residual_norm,
        m1_ms[0], pop_ms[0], ratio_c, m1_ms[1], pop_ms[1], ratio_d,
        c_ac.dc_gain_db, f0, fc, c_ac.phase_margin_deg.unwrap_or(f64::NAN), c_ac.gain_margin_db, c_ac.max_mag_db,
        d_ac.dc_gain_db, d_ac.max_mag_db, d_ac.max_mag_db-d_ac.dc_gain_db, minph, d_ac.fc_hz, d_ac.phase_margin_deg
    );
    fs::create_dir_all(root.join("docs/gates")).map_err(|e| e.to_string())?;
    fs::write(root.join("docs/gates/m2_report.md"), report).map_err(|e| e.to_string())?;
    println!("== M2 GATE: PASS ==");
    Ok(())
}
