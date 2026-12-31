mod source_share;
mod m1;
mod m2;
mod m3a;
mod m3b;
mod m4;
mod m5;
mod m7;
mod m8;
mod m9;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use velopwl_ir::validate;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask has parent")
        .to_path_buf()
}

fn read_examples(root: &PathBuf) -> Result<Vec<(String, usize)>, String> {
    let dir = root.join("examples");
    let mut names: Vec<_> = fs::read_dir(&dir)
        .map_err(|e| format!("cannot read examples: {e}"))?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".circuit.json"))
        .collect();
    names.sort();
    let mut res = Vec::new();
    for n in names {
        let text = fs::read_to_string(dir.join(&n)).map_err(|e| format!("{n}: {e}"))?;
        let ir: velopwl_ir::CircuitIR =
            serde_json::from_str(&text).map_err(|e| format!("{n}: parse error: {e}"))?;
        let d = validate(&ir);
        if !d.is_empty() {
            return Err(format!(
                "{n}: {} diagnostics: {:?}",
                d.len(),
                d.iter().map(|x| x.code.clone()).collect::<Vec<_>>()
            ));
        }
        res.push((n, d.len()));
    }
    Ok(res)
}

fn gate_m0() -> Result<(), String> {
    let root = root();
    println!("== VeloPWL M0 gate ==");

    for rel in [
        "Cargo.toml",
        "xtask/Cargo.toml",
        "crates/velopwl-ir/Cargo.toml",
        "crates/velopwl-ir/src/model.rs",
        "crates/velopwl-ir/src/validate.rs",
        "crates/velopwl-ir/tests/validate_topology.rs",
        "docs/design/00-architecture-m0-m1.md",
        "docs/schema/circuit-ir-0.1.0.schema.json",
        "examples/m1_buck_12v5v_ccm.circuit.json",
        "examples/m1_buck_12v5v_dcm.circuit.json",
    ] {
        let p = root.join(rel);
        if !p.exists() {
            return Err(format!("missing required artifact: {rel}"));
        }
    }
    println!("[ok] workspace skeleton files present");

    let ex = read_examples(&root)?;
    println!("[ok] examples parse+validate: {:?}", ex);
    if ex.is_empty() {
        return Err("no .circuit.json examples".to_string());
    }

    let stext = fs::read_to_string(root.join("docs/schema/circuit-ir-0.1.0.schema.json"))
        .map_err(|e| e.to_string())?;
    let sv: serde_json::Value = serde_json::from_str(&stext).map_err(|e| format!("schema json: {e}"))?;
    let generated = velopwl_ir::schema::circuit_ir_schema();
    if sv != generated {
        return Err("docs/schema/circuit-ir-0.1.0.schema.json is not the current generated snapshot (run: cargo xtask schema)".to_string());
    }
    println!("[ok] circuit-ir schema snapshot is exact generated snapshot");

    let out = Command::new("cargo")
        .args(["test", "--workspace", "--all-targets", "--quiet"])
        .current_dir(&root)
        .output()
        .map_err(|e| format!("could not run cargo test: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    print!("{}", stdout);
    eprint!("{}", stderr);
    if !out.status.success() {
        return Err(format!("cargo test failed (status {:?})", out.status.code()));
    }
    println!("[ok] cargo test --workspace passed");
    let pass_lines: Vec<&str> = stdout.lines().filter(|l| l.contains("test result:")).collect();
    let summary = pass_lines.join(" | ");

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let report = format!(
        "# M0 gate report\n\n- status: **PASS**\n- generated_by: `cargo xtask gate m0`\n- epoch_secs: {ts}\n- examples_parse_validate: {ex:?}\n- cargo_test: {summary}\n\n## checks\n- [x] Cargo workspace + 5 crates + xtask + web skeleton\n- [x] CircuitIR 0.1.0 model + JSON Schema snapshot\n- [x] topology validation IR-E001..E012 and unit tests\n- [x] cargo test --workspace passed\n"
    );
    fs::create_dir_all(root.join("docs/gates")).map_err(|e| e.to_string())?;
    fs::write(root.join("docs/gates/m0_report.md"), report).map_err(|e| e.to_string())?;
    println!("== M0 GATE: PASS ==");
    Ok(())
}

fn gen_schema() -> Result<(), String> {
    let root = root();
    let s = velopwl_ir::schema::circuit_ir_schema();
    let path = root.join("docs/schema/circuit-ir-0.1.0.schema.json");
    let text = serde_json::to_string_pretty(&s).map_err(|e| e.to_string())?;
    fs::write(&path, text + "\n").map_err(|e| e.to_string())?;
    println!("wrote {}", path.display());
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let res = match args.iter().map(|s| s.as_str()).collect::<Vec<_>>().as_slice() {
        ["gate", "m0"] => gate_m0(),
        ["gate", "m1"] => m1::gate_m1(),
        ["gate", "m2"] => m2::gate_m2(),
        ["gate", "m3a"] => m3a::gate_m3a(),
        ["gate", "m3b"] => m3b::gate_m3b(),
        ["gate", "m4"] => m4::gate_m4(),
        ["gate", "m5"] => m5::gate_m5(),
        ["gate", "m7"] => m7::gate_m7(),
        ["gate", "m8"] => m8::gate_m8(),
        ["gate", "m9"] => m9::gate_m9(),
        ["schema"] => gen_schema(),
        ["rust-share"] => source_share::report(&root(), false),
        ["rust-share", "--check"] => source_share::report(&root(), true),
        _ => Err(
            "usage: cargo xtask gate m0 | gate m1 | gate m2 | gate m3a | gate m3b | gate m4 | gate m5 | gate m7 | gate m8 | gate m9 | schema | rust-share [--check]"
                .to_string(),
        ),
    };
    if let Err(e) = res {
        eprintln!("ERROR: {e}");
        std::process::exit(1);
    }
}
