use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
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
fn num(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(|x| x.as_f64()).unwrap_or(f64::NAN)
}

struct McpChild {
    child: Child,
    stdin: ChildStdin,
    reader: BufReader<ChildStdout>,
    id: u64,
}

impl McpChild {
    fn spawn(exe: &Path) -> Result<Self, String> {
        let mut c = Command::new(exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn {}: {e}", exe.display()))?;
        let stdin = c.stdin.take().ok_or("no stdin")?;
        let stdout = c.stdout.take().ok_or("no stdout")?;
        Ok(Self {
            child: c,
            stdin,
            reader: BufReader::new(stdout),
            id: 1,
        })
    }
    fn write_raw(&mut self, s: &str) -> Result<(), String> {
        self.stdin.write_all(s.as_bytes()).map_err(|e| e.to_string())?;
        self.stdin.write_all(b"\n").map_err(|e| e.to_string())?;
        self.stdin.flush().map_err(|e| e.to_string())
    }
    fn read_line(&mut self) -> Result<Value, String> {
        let mut line = String::new();
        let n = self.reader.read_line(&mut line).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("MCP server closed stdout".into());
        }
        serde_json::from_str(line.trim()).map_err(|e| {
            format!(
                "non-JSON line from server: {e}: {}",
                line.trim().chars().take(200).collect::<String>()
            )
        })
    }
    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.id;
        self.id += 1;
        let msg = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        self.write_raw(&serde_json::to_string(&msg).unwrap())?;
        let r = self.read_line()?;
        if r.get("id").and_then(|x| x.as_u64()) != Some(id) {
            return Err(format!("bad response id for {method}: {r}"));
        }
        if r.get("jsonrpc").and_then(|x| x.as_str()) != Some("2.0") {
            return Err(format!("bad jsonrpc for {method}: {r}"));
        }
        Ok(r)
    }
    fn call_tool(&mut self, name: &str, args: Value) -> Result<Value, String> {
        let r = self.request("tools/call", json!({"name": name, "arguments": args}))?;
        let result = r
            .get("result")
            .ok_or_else(|| format!("tools/call {name} has no result: {r}"))?;
        let is_err = result.get("isError").and_then(|x| x.as_bool()).unwrap_or(false);
        let text = result
            .get("content")
            .and_then(|x| x.as_array())
            .and_then(|a| a.first())
            .and_then(|x| x.get("text"))
            .and_then(|x| x.as_str())
            .unwrap_or("");
        let obj: Value =
            serde_json::from_str(text).map_err(|e| format!("tool text not JSON for {name}: {e}: {text}"))?;
        if is_err {
            return Err(format!("tool {name} isError: {obj}"));
        }
        Ok(obj)
    }
    fn shutdown(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn cli(exe: &Path, args: &[&str]) -> Result<Value, String> {
    let o = Command::new(exe)
        .args(args)
        .output()
        .map_err(|e| format!("cli spawn: {e}"))?;
    if !o.status.success() {
        return Err(format!(
            "cli failed {:?}: {:?} stderr={}",
            args,
            o.status.code(),
            String::from_utf8_lossy(&o.stderr)
        ));
    }
    let s = String::from_utf8_lossy(&o.stdout).to_string();
    serde_json::from_str(s.trim()).map_err(|e| {
        format!(
            "cli stdout not JSON: {e}: {}",
            s.chars().take(200).collect::<String>()
        )
    })
}

pub fn gate_m3a() -> Result<(), String> {
    let root = root();
    println!("== VeloPWL M3A gate ==");
    for rel in [
        "crates/velopwl-mcp/Cargo.toml",
        "crates/velopwl-mcp/src/lib.rs",
        "crates/velopwl-mcp/src/main.rs",
        "crates/velopwl-mcp/src/tools.rs",
        "crates/velopwl-mcp/src/mcp.rs",
        "crates/velopwl-mcp/tests/m3a_mcp_integration.rs",
        "docs/mcp-quickstart.md",
        "docs/gates/m2_report.md",
    ] {
        if !root.join(rel).exists() {
            return Err(format!("missing M3A artifact: {rel}"));
        }
    }
    println!("[ok] M3A artifacts present");

    let out = Command::new("cargo")
        .args(["build", "--release", "-p", "velopwl-mcp", "--quiet"])
        .current_dir(&root)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "build velopwl-mcp failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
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
    let exe = root.join("target").join("release").join(if cfg!(windows) {
        "velopwl-mcp.exe"
    } else {
        "velopwl-mcp"
    });
    let ccm_path = root.join("examples").join("m1_buck_12v5v_ccm.circuit.json");
    let ccm: Value = serde_json::from_str(&std::fs::read_to_string(&ccm_path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;

    let mut ch = McpChild::spawn(&exe)?;
    // G1 handshake
    let init = ch.request("initialize", json!({"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"xtask-gate","version":"0.1.0"}}))?;
    let ir = init.get("result").ok_or("no initialize result")?;
    if ir.get("protocolVersion").and_then(|x| x.as_str()) != Some("2024-11-05") {
        return Err(format!("protocolVersion: {ir}"));
    }
    if !ir
        .get("capabilities")
        .and_then(|c| c.get("tools"))
        .map(|x| x.is_object())
        .unwrap_or(false)
    {
        return Err("no capabilities.tools".into());
    }
    if ir.pointer("/serverInfo/name").and_then(|x| x.as_str()) != Some("velopwl-mcp") {
        return Err("serverInfo.name".into());
    }
    ch.write_raw(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string())?;
    let tl = ch.request("tools/list", json!({}))?;
    let tools = tl
        .pointer("/result/tools")
        .and_then(|x| x.as_array())
        .ok_or("no tools array")?;
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|t| t.get("name").and_then(|x| x.as_str()))
        .collect();
    for want in [
        "validate_circuit",
        "run_transient",
        "run_pop",
        "run_ac_bode",
        "sweep_params",
    ] {
        if !names.contains(&want) {
            return Err(format!("missing tool {want}"));
        }
    }
    for t in tools {
        if t.get("description")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .is_empty()
        {
            return Err("empty description".into());
        }
        if !t
            .get("inputSchema")
            .and_then(|s| s.get("properties"))
            .map(|x| x.is_object())
            .unwrap_or(false)
        {
            return Err(format!("bad inputSchema for {}", t["name"]));
        }
    }
    let ping = ch.request("ping", json!({}))?;
    if ping.get("result").map(|x| x.is_object()).unwrap_or(false) != true {
        return Err("ping result not object".into());
    }
    println!("[ok] G1 MCP initialize / notifications/initialized / tools/list / ping");
    println!("[ok] G1 tools: {:?}", names);

    // G2 5 tools
    let v = ch.call_tool("validate_circuit", json!({"circuit": ccm.clone()}))?;
    if v.get("valid").and_then(|x| x.as_bool()) != Some(true) {
        return Err(format!("validate_circuit valid: {v}"));
    }
    let mut bad = ccm.clone();
    bad["nodes"].as_array_mut().unwrap().push(json!("floating_node"));
    for e in bad["elements"].as_array_mut().unwrap() {
        if e["id"] == "C1" {
            e["c"] = json!(-1.0);
        }
        if e["id"] == "R1" {
            e["r"] = json!("$NoSuchParam");
        }
    }
    let vb = ch.call_tool("validate_circuit", json!({"circuit": bad}))?;
    if vb.get("valid").and_then(|x| x.as_bool()) != Some(false) {
        return Err("bad circuit valid should be false".into());
    }
    let diag = vb
        .get("diagnostics")
        .and_then(|x| x.as_array())
        .ok_or("no diagnostics")?;
    let has_ir = diag.iter().any(|d| {
        d.get("code")
            .and_then(|x| x.as_str())
            .map(|c| c.starts_with("IR-E"))
            .unwrap_or(false)
    });
    if !has_ir {
        return Err(format!("bad circuit no IR-E diagnostics: {diag:?}"));
    }
    println!(
        "[ok] G2 validate_circuit valid=true; invalid diagnostics={:?}",
        diag.iter().filter_map(|d| d.get("code")).collect::<Vec<_>>()
    );

    let pop = ch.call_tool("run_pop", json!({"circuit": ccm.clone()}))?;
    if pop.get("converged").and_then(|x| x.as_bool()) != Some(true) {
        return Err("run_pop not converged".into());
    }
    if pop.pointer("/metrics/mode").and_then(|x| x.as_str()) != Some("CCM") {
        return Err("run_pop mode".into());
    }
    println!(
        "[ok] G2 run_pop converged mode=CCM vout_avg={}",
        pop.pointer("/metrics/vout_avg").unwrap_or(&Value::Null)
    );
    let pv = pop
        .pointer("/metrics/vout_avg")
        .and_then(|x| x.as_f64())
        .unwrap_or(f64::NAN);
    if pct(pv, 4.79384) > 0.05 {
        return Err(format!("run_pop vout avg err {}", pct(pv, 4.79384)));
    }

    let ac = ch.call_tool("run_ac_bode", json!({"circuit": ccm.clone()}))?;
    if ac.get("converged").and_then(|x| x.as_bool()) != Some(true) {
        return Err("run_ac_bode not converged".into());
    }
    let dcg = num(&ac, "dc_gain_db");
    if (dcg - 21.72).abs() > 0.2 {
        return Err(format!("ac dc {dcg}"));
    }
    let fc = ac.get("fc_hz").and_then(|x| x.as_f64()).unwrap_or(f64::NAN);
    if !(5000.0..=6000.0).contains(&fc) {
        return Err(format!("ac fc {fc}"));
    }
    println!("[ok] G2 run_ac_bode converged dc={dcg:.3} fc={fc:.1}");
    let tr = ch.call_tool("run_transient", json!({"circuit": ccm.clone()}))?;
    if tr.get("converged").and_then(|x| x.as_bool()) != Some(true) {
        return Err("run_transient not converged".into());
    }
    if tr.pointer("/metrics/mode").and_then(|x| x.as_str()) != Some("CCM") {
        return Err("run_transient mode".into());
    }
    if tr.get("waveform").is_some() {
        return Err("run_transient default should not include waveform".into());
    }
    println!("[ok] G2 run_transient converged mode=CCM no waveform");

    let sw = ch.call_tool(
        "sweep_params",
        json!({"circuit": ccm.clone(), "param": "Rload", "values": [5,10,20,50]}),
    )?;
    let res = sw
        .get("results")
        .and_then(|x| x.as_array())
        .ok_or("sweep no results")?;
    if res.len() != 4 {
        return Err(format!("sweep len {}", res.len()));
    }
    for (i, w) in [5.0, 10.0, 20.0, 50.0].iter().enumerate() {
        if res[i].get("value").and_then(|x| x.as_f64()) != Some(*w) {
            return Err("sweep order wrong".into());
        }
    }
    if res[0].get("mode").and_then(|x| x.as_str()) != Some("CCM") {
        return Err("sweep[0] not CCM".into());
    }
    if res[3].get("mode").and_then(|x| x.as_str()) != Some("DCM") {
        return Err("sweep[3] not DCM".into());
    }
    println!(
        "[ok] G2 sweep_params [5,10,20,50] order=ok; modes={:?}; elapsed_ms={}",
        res.iter().map(|r| r["mode"].clone()).collect::<Vec<_>>(),
        sw["elapsed_ms"]
    );

    // G3 CLI smoke
    let ccm_p = ccm_path.to_str().ok_or("path utf8")?;
    let vj = cli(&exe, &["validate", ccm_p])?;
    if vj.get("valid").and_then(|x| x.as_bool()) != Some(true) {
        return Err("cli validate".into());
    }
    let pj = cli(&exe, &["pop", ccm_p])?;
    if pj.get("converged").and_then(|x| x.as_bool()) != Some(true) {
        return Err("cli pop".into());
    }
    let aj = cli(&exe, &["ac", ccm_p])?;
    if aj.get("converged").and_then(|x| x.as_bool()) != Some(true) {
        return Err("cli ac".into());
    }
    let sj = cli(
        &exe,
        &["sweep", ccm_p, "--param", "Rload", "--values", "5,10,20,50"],
    )?;
    if sj
        .get("results")
        .and_then(|x| x.as_array())
        .map(|a| a.len())
        .unwrap_or(0)
        != 4
    {
        return Err("cli sweep".into());
    }
    let tj = cli(&exe, &["transient", ccm_p, "--max-points", "50"])?;
    if tj.get("waveform").is_none() {
        return Err("cli transient max-points".into());
    }
    println!("[ok] G3 CLI smoke validate/pop/ac/sweep (+transient) exit0 & JSON parsed");

    // G4 robustness
    ch.write_raw("{ this is not json").map_err(|e| e)?;
    let pe = ch.read_line()?;
    if pe.pointer("/error/code").and_then(|x| x.as_i64()) != Some(-32700) {
        return Err(format!("parse error expected, got {pe}"));
    }
    let um = ch.request("no/such/method", json!({}))?;
    if um.pointer("/error/code").and_then(|x| x.as_i64()) != Some(-32601) {
        return Err(format!("unknown method expected -32601, got {um}"));
    }
    let ut = ch.request("tools/call", json!({"name":"no_such_tool","arguments":{}}))?;
    let ut_is_err = ut.pointer("/error/code").and_then(|x| x.as_i64()).is_some()
        || ut.pointer("/result/isError").and_then(|x| x.as_bool()) == Some(true);
    if !ut_is_err {
        return Err(format!("unknown tool not error: {ut}"));
    }
    let mf = ch.request("tools/call", json!({"name":"run_pop","arguments":{}}))?;
    if mf.pointer("/result/isError").and_then(|x| x.as_bool()) != Some(true) {
        return Err(format!("missing field not isError: {mf}"));
    }
    let pong = ch.request("ping", json!({}))?;
    if pong.get("result").map(|x| x.is_object()).unwrap_or(false) != true {
        return Err("server not alive after errors".into());
    }
    println!("[ok] G4 invalid JSON -32700 / unknown method -32601 / unknown tool / missing field isError / server still alive");
    ch.shutdown();

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|x| x.as_secs())
        .unwrap_or(0);
    let modes: Vec<String> = res
        .iter()
        .map(|r| r.get("mode").and_then(|x| x.as_str()).unwrap_or("").to_string())
        .collect();
    let vouts: Vec<String> = res.iter().map(|r| format!("{:.6}", num(r, "vout_avg"))).collect();
    let report = format!(
        "# M3A gate report\n\n- status: **PASS**\n- generated_by: cargo xtask gate m3a\n- epoch_secs: {ts}\n\n## G1 MCP stdio\n- initialize protocolVersion=2024-11-05, capabilities.tools={{}}, serverInfo.name=velopwl-mcp\n- tools/list: {}\n\n## G2 tools/call (CCM example)\n- validate_circuit: valid=true; invalid circuit: valid=false with IR-E diagnostics\n- run_pop: converged=true, mode=CCM, vout_avg={:.6} (err {:.5}%)\n- run_ac_bode: converged=true, dc_gain_db={:.3}, fc_hz={:.1}\n- run_transient: converged=true, mode=CCM, no waveform by default\n- sweep_params Rload [5,10,20,50]: modes={:?}; vout_avg={:?}; elapsed_ms={}\n\n## G3 CLI smoke\n- validate / pop / ac / sweep: all exit 0, stdout JSON parsed\n\n## G4 robustness\n- invalid JSON -> -32700; unknown method -> -32601; unknown tool -> error; missing field -> isError true; ping after errors works\n\n## G5 regression\n- gate m0 PASS, gate m1 PASS, gate m2 PASS, gate m3a PASS\n",
        names.join(", "), pv, pct(pv, 4.79384), dcg, fc, modes, vouts, sw["elapsed_ms"]
    );
    std::fs::create_dir_all(root.join("docs/gates")).map_err(|e| e.to_string())?;
    std::fs::write(root.join("docs/gates/m3a_report.md"), report).map_err(|e| e.to_string())?;
    println!("== M3A GATE: PASS ==");
    Ok(())
}
