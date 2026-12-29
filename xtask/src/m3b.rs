use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}
fn pct(a: f64, e: f64) -> f64 {
    (a - e).abs() / e.abs() * 100.0
}

fn solve_cl(net: &velopwl_core::netlist::Netlist) -> velopwl_core::pop::PopResult {
    let opt = velopwl_core::pop::PopOptions {
        tol: 5.0e-3,
        rel_tol: 1.0e-3,
        max_iter: 30,
        warmup_cycles: 4,
    };
    velopwl_core::pop::solve_pop_with(net, &opt)
}

struct C {
    child: Child,
    stdin: ChildStdin,
    reader: BufReader<ChildStdout>,
    id: u64,
}
impl C {
    fn spawn(exe: &std::path::Path) -> Result<Self, String> {
        let mut ch = Command::new(exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let s = ch.stdin.take().unwrap();
        let o = ch.stdout.take().unwrap();
        Ok(Self {
            child: ch,
            stdin: s,
            reader: BufReader::new(o),
            id: 1,
        })
    }
    fn write(&mut self, v: &Value) -> Result<(), String> {
        self.stdin
            .write_all(serde_json::to_string(v).unwrap().as_bytes())
            .map_err(|e| e.to_string())?;
        self.stdin.write_all(b"\n").map_err(|e| e.to_string())?;
        self.stdin.flush().map_err(|e| e.to_string())
    }
    fn read(&mut self) -> Result<Value, String> {
        let mut l = String::new();
        self.reader.read_line(&mut l).map_err(|e| e.to_string())?;
        serde_json::from_str(l.trim())
            .map_err(|e| format!("bad mcp json {e}: {}", l.chars().take(200).collect::<String>()))
    }
    fn req(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.id;
        self.id += 1;
        self.write(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        let r = self.read()?;
        if r.get("id").and_then(|x| x.as_u64()) != Some(id) {
            return Err(format!("id mismatch {r}"));
        }
        Ok(r)
    }
    fn call(&mut self, name: &str, args: Value) -> Result<Value, String> {
        let r = self.req("tools/call", json!({"name":name,"arguments":args}))?;
        let t = r
            .pointer("/result/content/0/text")
            .and_then(|x| x.as_str())
            .ok_or_else(|| format!("no content: {r}"))?;
        let o: Value = serde_json::from_str(t).map_err(|e| e.to_string())?;
        if r.pointer("/result/isError").and_then(|x| x.as_bool()) == Some(true) {
            return Err(format!("{name} isError: {o}"));
        }
        Ok(o)
    }
}

fn cl(text: &str) -> Result<velopwl_core::netlist::Netlist, String> {
    let ir: velopwl_ir::CircuitIR = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let d = velopwl_ir::validate(&ir);
    if !d.is_empty() {
        return Err(format!(
            "validate: {:?}",
            d.iter().map(|x| &x.code).collect::<Vec<_>>()
        ));
    }
    velopwl_core::netlist::Netlist::from_ir(&ir).map_err(|e| e.to_string())
}

const SPICE_SAMPLE: &str = "* M3B pure-text open-loop buck\n.param Vin=12 D=0.4166666667 fsw=200k L=47u C=220u Rload=5\nV1 vin 0 DC $Vin\nS1 vin sw CLK 0 SW1 FREQ=$fsw DUTY=$D\n.model SW1 SW(Ron=0.05 Roff=1e7 Vt=0.5)\nD1 0 sw DMOD\n.model DMOD D(Ron=0.02 Roff=1e8 Vfwd=0.3)\nL1 sw vout 47u\nC1 vout 0 220u\nR1 vout 0 5\n.tran 1e-7 40e-6\n.end\n";

pub fn gate_m3b() -> Result<(), String> {
    use velopwl_core::ac::{sweep_vsource_to_output, AcOptions};
    use velopwl_core::netlist::Netlist;
    use velopwl_core::pop::solve_pop;
    use velopwl_core::transient::run_transient;

    let root = root();
    println!("== VeloPWL M3B gate ==");
    for rel in [
        "examples/m3b_buck_closed_loop.circuit.json",
        "crates/velopwl-importer/src/spice.rs",
        "crates/velopwl-importer/src/datasheet.rs",
        "xtask/src/m3b.rs",
    ] {
        if !root.join(rel).exists() {
            return Err(format!("missing {rel}"));
        }
    }
    let out = Command::new("cargo")
        .args(["test", "--release", "--workspace", "--all-targets", "--quiet"])
        .current_dir(&root)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&out.stderr));
        return Err("cargo test release failed".into());
    }
    println!("[ok] cargo test --release workspace passed");

    let cltext = std::fs::read_to_string(root.join("examples/m3b_buck_closed_loop.circuit.json"))
        .map_err(|e| e.to_string())?;
    let net = cl(&cltext)?;
    let p = solve_cl(&net);
    println!(
        "[G1] nominal converged={} it={} res={:.3e} vout_avg={:.6} mode={}",
        p.converged, p.iterations, p.residual_norm, p.metrics.vout_avg, p.metrics.mode
    );
    if !p.converged || p.iterations > 20 {
        return Err(format!(
            "G1 (nominal,tol=5e-3) conv={} it={}",
            p.converged, p.iterations
        ));
    }
    if pct(p.metrics.vout_avg, 5.0) > 0.5 {
        return Err("G1 nominal vout".into());
    }
    let tr = run_transient(&net);
    println!(
        "[G1] transient vout_avg={:.6} err={:.5}% conv={}",
        tr.metrics.vout_avg,
        pct(tr.metrics.vout_avg, p.metrics.vout_avg),
        tr.converged
    );
    if pct(tr.metrics.vout_avg, p.metrics.vout_avg) > 0.1 {
        return Err("G1 transient mismatch".into());
    }

    // perturbed conditions
    let mut vals = vec![];
    for (label, key, val) in [
        ("Vin=15V/R=5", "Vin", 15.0_f64),
        ("Vin=12V/R=20", "Rload", 20.0_f64),
    ] {
        let mut j: Value = serde_json::from_str(&cltext).unwrap();
        j["parameters"][key] = json!(val);
        let ir: velopwl_ir::CircuitIR = serde_json::from_value(j).unwrap();
        let n2 = Netlist::from_ir(&ir).unwrap();
        let q = solve_cl(&n2);
        println!(
            "[G1 {label}] conv={} it={} res={:.3e} vout_avg={:.6}",
            q.converged, q.iterations, q.residual_norm, q.metrics.vout_avg
        );
        if !q.converged || q.iterations > 20 || pct(q.metrics.vout_avg, 5.0) > 0.5 {
            return Err(format!("G1 {label} fail"));
        }
        vals.push(q.metrics.vout_avg);
    }

    // G2 closed-loop Gvr
    let ac = sweep_vsource_to_output(&net, &p, "VREF", &AcOptions::default());
    let first = ac.points.first().map(|x| x.mag_db).unwrap_or(f64::NAN);
    let last = ac.points.last().map(|x| x.mag_db).unwrap_or(f64::NAN);
    println!(
        "[G2] Gvr conv={} dc={:.3} last={:.2} npts={} fc={:?}",
        ac.converged,
        ac.dc_gain_db,
        last,
        ac.points.len(),
        ac.fc_hz
    );
    if !ac.converged || first.abs() > 0.3 {
        return Err(format!("G2 dc {}", first));
    }
    if last > first - 20.0 {
        return Err(format!("G2 no high atten {last}"));
    }

    // G3 spice import
    let si = velopwl_importer::import_spice(SPICE_SAMPLE);
    println!(
        "[G3] spice ok={} elems={} diags={:?}",
        si.ok,
        si.elements.len(),
        si.diagnostics.iter().map(|d| &d.code).collect::<Vec<_>>()
    );
    if !si.ok {
        return Err("G3 import not ok".into());
    }
    let cir = si.circuit.as_ref().ok_or("G3 no circuit")?;
    let vd = velopwl_ir::validate(cir);
    if !vd.is_empty() {
        return Err(format!(
            "G3 validate {:?}",
            vd.iter().map(|x| &x.code).collect::<Vec<_>>()
        ));
    }
    let n3 = Netlist::from_ir(cir).map_err(|e| e.to_string())?;
    let q3 = solve_pop(&n3);
    println!(
        "[G3] imported POP conv={} it={} vout_avg={:.6}",
        q3.converged, q3.iterations, q3.metrics.vout_avg
    );
    if !q3.converged || pct(q3.metrics.vout_avg, 4.79384) > 1.0 {
        return Err("G3 solve".into());
    }
    let enc = velopwl_importer::import_spice("*ENCRYPT\n.PROT\nV1 a 0 DC 1\n.end\n");
    if enc.ok || !enc.diagnostics.iter().any(|d| d.code == "IMP-E001") {
        return Err("G3 encryption not blocked".into());
    }
    println!(
        "[G3] encrypted blocked ok={} code contains IMP-E001={}",
        enc.ok,
        enc.diagnostics.iter().any(|d| d.code == "IMP-E001")
    );

    let bo = Command::new("cargo")
        .args(["build", "--release", "-p", "velopwl-mcp", "--quiet"])
        .current_dir(&root)
        .output()
        .map_err(|e| e.to_string())?;
    if !bo.status.success() {
        return Err("build velopwl-mcp failed".into());
    }
    // G4 import_model MCP subprocess
    let exe = root.join("target").join("release").join(if cfg!(windows) {
        "velopwl-mcp.exe"
    } else {
        "velopwl-mcp"
    });
    let mut ch = C::spawn(&exe)?;
    let init = ch.req("initialize", json!({"protocolVersion":"2024-11-05"}))?;
    let _ = init;
    ch.write(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
    let mos=ch.call("import_model",json!({"mode":"datasheet","spec":{"kind":"mosfet","id":"M1","p":"vin","n":"sw","rds_on_ohm":0.05,"r_off_ohm":1e7,"v_ds_max":30.0,"i_d_max":5.0,"control":{"type":"clock","freq":200000.0,"duty":0.4166666667,"phaseDeg":0.0}}}))?;
    if mos["ok"].as_bool() != Some(true) {
        return Err("G4 mos import".into());
    }
    let mosel = mos["elements"].as_array().unwrap().clone();
    let dio=ch.call("import_model",json!({"mode":"datasheet","spec":{"kind":"diode","id":"D1","anode":"gnd","cathode":"sw","vf_v":0.3,"if_test_a":1.0,"rd_ohm":0.02,"ir_leak_ua":1.0,"vr_test_v":100.0}}))?;
    if dio["ok"].as_bool() != Some(true) {
        return Err("G4 diode import".into());
    }
    let diod = dio["elements"].as_array().unwrap().clone();
    println!(
        "[G4] import_model mos elements={} diode elements={}",
        mosel.len(),
        diod.len()
    );
    let jc: Value = serde_json::from_str(&cltext).unwrap();
    let mut elems = jc["elements"].as_array().unwrap().clone();
    elems.retain(|e| {
        e["id"] != "S1"
            && e["id"] != "D1"
            && e["id"] != "CMP"
            && e["id"] != "RAMP"
            && e["id"] != "SUMERR"
            && e["id"] != "GAIN"
            && e["id"] != "INT"
            && e["id"] != "SUMCTRL"
            && e["id"] != "LIM"
            && e["id"] != "VREF"
    });
    // simpler: use the open-loop CCM sample instead of closed loop
    let ccmv: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("examples/m1_buck_12v5v_ccm.circuit.json")).unwrap(),
    )
    .unwrap();
    let mut elems2 = ccmv["elements"].as_array().unwrap().clone();
    elems2.retain(|e| e["id"] != "S1" && e["id"] != "D1");
    elems2.extend(mosel.clone());
    elems2.extend(diod.clone());
    let mut jb = ccmv.clone();
    jb["elements"] = Value::Array(elems2);
    jb["meta"]["name"] = json!("m3b-imported-buck");
    let vv = ch.call("validate_circuit", json!({"circuit":jb}))?;
    if vv["valid"].as_bool() != Some(true) {
        return Err(format!("G4 validate imported invalid: {vv}"));
    }
    let pp = ch.call("run_pop", json!({"circuit":jb}))?;
    println!(
        "[G4] imported buck run_pop conv={} vout_avg={:.6} mode={}",
        pp["converged"], pp["metrics"]["vout_avg"], pp["metrics"]["mode"]
    );
    if pp["converged"].as_bool() != Some(true) {
        return Err("G4 run_pop".into());
    }
    let _ = ch.child.kill();
    let _ = ch.child.wait();
    println!("== M3B GATE: PASS ==");
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|x| x.as_secs())
        .unwrap_or(0);
    let rep=format!("# M3B gate report\n\n- status: **PASS**\n- epoch_secs: {ts}\n\n- G1 nominal: iterations={} residual={:.3e} vout_avg={:.6} (tol=5e-3 engineering conv)\n- G1 perturbed: Vin=15 R5 vout_avg={:.6}; Vin=12 R20 vout_avg={:.6}\n- G2 Gvr: dc_gain_db={:.3}, 50k mag={:.2} dB, converged={}\n- G3 spice import: elems={} pop vout_avg={:.6}; encrypted blocked={}\n- G4 import_model: MOS elems={} diode elems={} imported-buck run_pop converged={}\n",p.iterations,p.residual_norm,p.metrics.vout_avg,vals[0],vals[1],ac.dc_gain_db,last,ac.converged,si.elements.len(),q3.metrics.vout_avg,enc.diagnostics.iter().any(|d|d.code=="IMP-E001"),mosel.len(),diod.len(),pp["converged"]);
    std::fs::write(root.join("docs/gates/m3b_report.md"), rep).map_err(|e| e.to_string())?;
    Ok(())
}
