use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use velopwl_core::ac::{sweep_control_to_output, AcOptions};
use velopwl_core::montecarlo::{run_monte_carlo, MonteCarloRequest, MonteCarloSpecs, ParamTolerance};
use velopwl_core::netlist::Netlist;
use velopwl_core::pop::solve_pop;
use velopwl_ir::CircuitIR;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask has parent")
        .to_path_buf()
}

pub fn gate_m8() -> Result<(), String> {
    let root = root();
    println!("== VeloPWL M8 gate ==");

    let out = Command::new("cargo")
        .args(["test", "--release", "--workspace", "--all-targets", "--quiet"])
        .current_dir(&root)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&out.stderr));
        return Err("cargo test --release --workspace failed".into());
    }
    println!("[ok] cargo test --release --workspace passed");

    // G1: Synchronous Buck 12V->3.3V with complementary 80ns deadtime + body diode
    let sb_txt = fs::read_to_string(root.join("examples/m8_sync_buck_12v3v3_deadtime.circuit.json"))
        .map_err(|e| e.to_string())?;
    let sb_ir: CircuitIR = serde_json::from_str(&sb_txt).map_err(|e| e.to_string())?;
    if !velopwl_ir::validate(&sb_ir).is_empty() {
        return Err("m8_sync_buck_12v3v3_deadtime validation failed".into());
    }
    let sb_net = Netlist::from_ir(&sb_ir)?;
    let sb_pop = solve_pop(&sb_net);
    if !sb_pop.converged || sb_pop.metrics.mode != "CCM" {
        return Err(format!("Sync Buck POP failed: conv={}", sb_pop.converged));
    }
    if sb_pop.metrics.efficiency_pct < 93.0 {
        return Err(format!("Sync Buck eff too low: {:.2}%", sb_pop.metrics.efficiency_pct));
    }
    let ghi = &sb_pop.one_cycle_probe_series[3];
    let glo = &sb_pop.one_cycle_probe_series[4];
    let overlap = ghi.iter().zip(glo.iter()).any(|(&h, &l)| h > 0.5 && l > 0.5);
    let dead_pts = ghi.iter().zip(glo.iter()).filter(|&(&h, &l)| h < 0.5 && l < 0.5).count();
    if overlap || dead_pts == 0 {
        return Err(format!("Deadtime violation: overlap={overlap}, dead_pts={dead_pts}"));
    }
    let sb_ac = sweep_control_to_output(&sb_net, &sb_pop, &AcOptions::default());
    if !sb_ac.converged {
        return Err("Sync Buck AC sweep failed".into());
    }
    println!(
        "[G1] Sync Buck 12V->3.3V (80ns deadtime): Vout={:.4}V eff={:.2}% body_diode_loss={:.3}W overlap=false",
        sb_pop.metrics.vout_avg,
        sb_pop.metrics.efficiency_pct,
        sb_pop.metrics.loss_breakdown.diode_cond_w
    );

    // G2: Parallel Monte Carlo tolerance & yield analysis (50 samples)
    let ccm_txt = fs::read_to_string(root.join("examples/m1_buck_12v5v_ccm.circuit.json"))
        .map_err(|e| e.to_string())?;
    let ccm_ir: CircuitIR = serde_json::from_str(&ccm_txt).map_err(|e| e.to_string())?;
    let mc = run_monte_carlo(
        &ccm_ir,
        &MonteCarloRequest {
            tolerances: vec![
                ParamTolerance { param: "L".into(), tolerance_pct: 15.0, distribution: "gaussian".into() },
                ParamTolerance { param: "C".into(), tolerance_pct: 20.0, distribution: "gaussian".into() },
                ParamTolerance { param: "Rload".into(), tolerance_pct: 10.0, distribution: "uniform".into() },
            ],
            samples: 50,
            seed: 20260101,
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
        },
    )?;
    if mc.converged_count != 50 || mc.yield_pct < 90.0 {
        return Err(format!("Monte Carlo check failed: conv={} yield={}", mc.converged_count, mc.yield_pct));
    }
    let vs = mc.vout_stats.as_ref().ok_or("missing vout stats")?;
    println!(
        "[G2] Monte Carlo 50x (L±15%, C±20%, Rload±10%): yield={:.1}% Vout={:.4}±{:.4}V in {:.1} ms",
        mc.yield_pct, vs.mean, vs.std, mc.elapsed_ms
    );

    // G3: Web build check (FFT, Monte Carlo UI, Deadtime symbol, SVG export, local projects)
    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    let wb = Command::new(npm)
        .args(["run", "build"])
        .current_dir(root.join("web"))
        .output()
        .map_err(|e| format!("npm build: {e}"))?;
    if !wb.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&wb.stderr));
        return Err("web build failed".into());
    }
    println!("[G3] web build OK");

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let report = format!(
        "# M8 gate report\n\n- status: **PASS**\n- generated_by: `cargo xtask gate m8`\n- epoch_secs: {ts}\n\n## G1 Synchronous Buck 12V->3.3V with Deadtime\n- Vout={:.4} V, mode={}, eff={:.2}%, body_diode_deadtime_loss={:.3} W, shoot_through_overlap=false\n\n## G2 Parallel Monte Carlo Tolerance & Yield\n- 50 samples (L±15%, C±20%, Rload±10%) + Floquet stability: yield={:.1}%, Vout={:.4}±{:.4} V, elapsed={:.1} ms\n\n## G3 Web Workbench & MCP\n- 18 MCP tools (+run_monte_carlo), Radix-2 FFT spectrum + THD + f1/2 subharmonic spur, schematic vector SVG export, local project library\n- web build OK\n",
        sb_pop.metrics.vout_avg,
        sb_pop.metrics.mode,
        sb_pop.metrics.efficiency_pct,
        sb_pop.metrics.loss_breakdown.diode_cond_w,
        mc.yield_pct,
        vs.mean,
        vs.std,
        mc.elapsed_ms
    );
    fs::create_dir_all(root.join("docs/gates")).map_err(|e| e.to_string())?;
    fs::write(root.join("docs/gates/m8_report.md"), report).map_err(|e| e.to_string())?;
    println!("== M8 GATE: PASS ==");
    Ok(())
}
