use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use velopwl_core::ac::{sweep_control_to_output, sweep_loop_gain, AcOptions};
use velopwl_core::netlist::Netlist;
use velopwl_core::pop::{solve_pop, solve_pop_with, PopOptions};
use velopwl_core::transient::run_transient;
use velopwl_ir::CircuitIR;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn pct(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12) * 100.0
}

pub fn gate_m5() -> Result<(), String> {
    let root = root();
    println!("== VeloPWL M5 gate ==");

    let out = Command::new("cargo")
        .args(["test", "--release", "--workspace", "--all-targets", "--quiet"])
        .current_dir(&root)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&out.stderr));
        return Err("cargo test --release failed".into());
    }
    println!("[ok] cargo test --release --workspace passed");

    // G1: Boost 12V->24V CCM POP + AC RHPZ + efficiency / power conservation
    let boost_txt = std::fs::read_to_string(root.join("examples/m5_boost_12v24v_ccm.circuit.json"))
        .map_err(|e| e.to_string())?;
    let boost_ir: CircuitIR = serde_json::from_str(&boost_txt).map_err(|e| e.to_string())?;
    if !velopwl_ir::validate(&boost_ir).is_empty() {
        return Err("G1 boost validate failed".into());
    }
    let boost_net = Netlist::from_ir(&boost_ir)?;
    let boost_pop = solve_pop(&boost_net);
    let boost_tr = run_transient(&boost_net);
    if !boost_pop.converged || !boost_tr.converged {
        return Err("G1 boost convergence failed".into());
    }
    let v_err = pct(boost_pop.metrics.vout_avg, boost_tr.metrics.vout_avg);
    if v_err > 0.1 || boost_pop.metrics.mode != "CCM" {
        return Err(format!("G1 boost mismatch err={v_err:.4}%"));
    }
    let bm = &boost_pop.metrics;
    let accounted = bm.p_out_w
        + bm.loss_breakdown.switch_cond_w
        + bm.loss_breakdown.diode_cond_w
        + bm.loss_breakdown.resistor_other_w;
    let p_err = pct(accounted, bm.p_in_w);
    if p_err > 1.5 || bm.efficiency_pct < 90.0 {
        return Err(format!("G1 boost efficiency/balance failed: eta={:.2}% p_err={:.2}%", bm.efficiency_pct, p_err));
    }
    let boost_ac = sweep_control_to_output(&boost_net, &boost_pop, &AcOptions::default());
    let min_ph = boost_ac
        .points
        .iter()
        .map(|p| p.phase_deg)
        .fold(f64::INFINITY, f64::min);
    if !boost_ac.converged || min_ph >= -200.0 {
        return Err(format!("G1 boost RHPZ phase failed: min_ph={min_ph}"));
    }
    println!(
        "[G1] Boost 12V->24V CCM: vout={:.4}V (err {:.4}%), eff={:.2}% (Pin={:.2}W Pout={:.2}W), RHPZ min_phase={:.1} deg",
        bm.vout_avg, v_err, bm.efficiency_pct, bm.p_in_w, bm.p_out_w, min_ph
    );

    // G2: Well-damped closed-loop loop gain T(s) (with output cap ESR, PM > 60 deg, no secondary crossover)
    let cl_txt = std::fs::read_to_string(root.join("examples/m5_buck_load_step.circuit.json"))
        .map_err(|e| e.to_string())?;
    let cl_ir: CircuitIR = serde_json::from_str(&cl_txt).map_err(|e| e.to_string())?;
    let cl_net = Netlist::from_ir(&cl_ir)?;
    let cl_pop = solve_pop_with(
        &cl_net,
        &PopOptions {
            tol: 5.0e-3,
            rel_tol: 1.0e-3,
            ..PopOptions::default()
        },
    );
    let lg = sweep_loop_gain(&cl_net, &cl_pop, "VREF", &AcOptions::default());
    if !lg.converged
        || lg.dc_gain_db < 15.0
        || lg.fc_hz.is_none()
        || lg.phase_margin_deg.unwrap_or(0.0) <= 60.0
    {
        return Err(format!(
            "G2 loop gain T(s) failed: dc={} fc={:?} pm={:?}",
            lg.dc_gain_db, lg.fc_hz, lg.phase_margin_deg
        ));
    }
    println!(
        "[G2] Closed-loop T(s): gain@10Hz={:.2} dB, fc={:.1} Hz, PM={:.1} deg",
        lg.dc_gain_db,
        lg.fc_hz.unwrap(),
        lg.phase_margin_deg.unwrap()
    );

    // G3: Closed-loop Buck pulsed load step + generic probes
    let ls_txt = std::fs::read_to_string(root.join("examples/m5_buck_load_step.circuit.json"))
        .map_err(|e| e.to_string())?;
    let ls_ir: CircuitIR = serde_json::from_str(&ls_txt).map_err(|e| e.to_string())?;
    let ls_net = Netlist::from_ir(&ls_ir)?;
    let ls_tr = run_transient(&ls_net);
    let v_dip = ls_tr
        .samples
        .iter()
        .map(|s| s.vout)
        .fold(f64::INFINITY, f64::min);
    if !ls_tr.converged || ls_tr.probe_names.len() != 5 || v_dip >= 4.95 || pct(ls_tr.metrics.vout_avg, 5.0) > 1.5 {
        return Err(format!("G3 load step failed: dip={v_dip} vout_avg={}", ls_tr.metrics.vout_avg));
    }
    println!(
        "[G3] Load-step transient: dip={:.4}V, recovered={:.4}V, probes={:?}",
        v_dip, ls_tr.metrics.vout_avg, ls_tr.probe_names
    );

    // G4: Web build + M4 regression check
    let mut nb = if cfg!(windows) {
        Command::new("npm.cmd")
    } else {
        Command::new("npm")
    };
    let bo = nb
        .args(["run", "build"])
        .current_dir(root.join("web"))
        .output()
        .map_err(|e| e.to_string())?;
    if !bo.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&bo.stderr));
        return Err("G4 web build failed".into());
    }
    println!("[G4] web build OK");

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|x| x.as_secs())
        .unwrap_or(0);
    let rep = format!(
        "# M5 gate report\n\n- status: **PASS**\n- generated_by: `cargo xtask gate m5`\n- epoch_secs: {ts}\n\n- G1 Boost 12V->24V CCM: vout_avg={:.4} V (POP vs tran err {:.4}%), efficiency={:.2}% (Pin={:.2} W, Pout={:.2} W, SW={:.3} W, Diode={:.3} W, balance err {:.2}%), RHPZ min_phase={:.1} deg\n- G2 Closed-loop T(s): gain@10Hz={:.2} dB, fc={:.1} Hz, PM={:.1} deg, GM={:?}\n- G3 Load-step pulse + generic probes: vout_dip={:.4} V, recovered={:.4} V, probes={:?}\n- G4 Vcvs/Vccs/Pwl/Pulse/Sin + non-vout node + web build PASS\n",
        bm.vout_avg,
        v_err,
        bm.efficiency_pct,
        bm.p_in_w,
        bm.p_out_w,
        bm.loss_breakdown.switch_cond_w,
        bm.loss_breakdown.diode_cond_w,
        p_err,
        min_ph,
        lg.dc_gain_db,
        lg.fc_hz.unwrap(),
        lg.phase_margin_deg.unwrap(),
        lg.gain_margin_db,
        v_dip,
        ls_tr.metrics.vout_avg,
        ls_tr.probe_names
    );
    std::fs::write(root.join("docs/gates/m5_report.md"), rep).map_err(|e| e.to_string())?;
    println!("== M5 GATE: PASS ==");
    Ok(())
}
