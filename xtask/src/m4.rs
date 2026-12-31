use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}
fn pct(a: f64, e: f64) -> f64 {
    (a - e).abs() / e.abs() * 100.0
}
fn free_port() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let p = l.local_addr().unwrap().port();
    drop(l);
    p
}

struct HttpResp {
    status: u16,
    body: String,
    ms: f64,
}

fn decode_chunked(s: &str) -> String {
    let mut out = String::new();
    let mut i = 0usize;
    let b = s.as_bytes();
    while i < b.len() {
        let mut j = i;
        while j < b.len() && b[j] != b'\n' {
            j += 1;
        }
        if j >= b.len() {
            break;
        }
        let line = s[i..j].trim();
        let size = usize::from_str_radix(line.split(';').next().unwrap_or("0").trim(), 16).unwrap_or(0);
        i = j + 1;
        if size == 0 {
            break;
        }
        let end = (i + size).min(b.len());
        out.push_str(&s[i..end]);
        i = end + 2;
    }
    out
}

// Each smoke server gets an isolated, short-lived session. Never overwrite the desktop token.
fn token_path(port: u16) -> std::path::PathBuf {
    std::env::temp_dir()
        .join(format!("velopwl-gate-{}-{port}", std::process::id()))
        .join("session")
}
struct SmokeServer(std::process::Child, u16);
impl Drop for SmokeServer {
    fn drop(&mut self) {
        stop(&mut self.0);
        let path = token_path(self.1);
        let _ = std::fs::remove_file(&path);
        if let Some(dir) = path.parent() {
            let _ = std::fs::remove_dir(dir);
        }
    }
}
fn session_header(port: u16) -> Result<String, String> {
    let token = std::fs::read_to_string(token_path(port)).map_err(|e| e.to_string())?;
    Ok(format!("x-velopwl-token: {}\r\n", token.trim()))
}

fn http(port: u16, method: &str, path: &str, body: Option<&str>) -> Result<HttpResp, String> {
    let t0 = Instant::now();
    let mut s = TcpStream::connect(("127.0.0.1", port)).map_err(|e| format!("connect: {e}"))?;
    s.set_read_timeout(Some(Duration::from_secs(30))).ok();
    let b = body.unwrap_or("");
    let auth = if path == "/api/health" || path == "/" {
        String::new()
    } else {
        session_header(port)?
    };
    let req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth}Connection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", b.len(), b);
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    let txt = String::from_utf8_lossy(&buf);
    let idx = txt.find("\r\n\r\n").ok_or("no http header terminator")?;
    let head = &txt[..idx];
    let body0 = txt[idx + 4..].to_string();
    let status: u16 = head
        .lines()
        .next()
        .and_then(|x| x.split_whitespace().nth(1))
        .and_then(|x| x.parse().ok())
        .unwrap_or(0);
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        decode_chunked(&body0)
    } else {
        body0
    };
    Ok(HttpResp {
        status,
        body,
        ms: t0.elapsed().as_secs_f64() * 1000.0,
    })
}
fn jbody(r: &HttpResp) -> Result<Value, String> {
    serde_json::from_str(&r.body).map_err(|e| {
        format!(
            "bad json ({}): {e}: {}",
            r.status,
            r.body.chars().take(300).collect::<String>()
        )
    })
}

fn wait_ready(port: u16) -> Result<(), String> {
    for _ in 0..200 {
        if let Ok(r) = http(port, "GET", "/api/health", None) {
            if r.status == 200 {
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err("server did not become ready".into())
}
fn stop(ch: &mut Child) {
    let _ = ch.kill();
    let _ = ch.wait();
}

fn ws_connect(port: u16) -> Result<TcpStream, String> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(30))).ok();
    let auth = session_header(port)?;
    let req = format!("GET /ws/sim HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth}Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: MDEyMzQ1Njc4OWFiY2RlZg==\r\nSec-WebSocket-Version: 13\r\n\r\n");
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 512];
    loop {
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() >= 4 && &buf[buf.len() - 4..] == b"\r\n\r\n" {
                    break;
                }
                if buf.len() > 8192 {
                    break;
                }
            }
            Err(e) => {
                return Err(format!(
                    "ws_connect read: {e} got {:?}",
                    String::from_utf8_lossy(&buf)
                        .chars()
                        .take(300)
                        .collect::<String>()
                ))
            }
        }
    }
    let head = String::from_utf8_lossy(&buf).to_string();
    if !head.contains("101") {
        return Err(format!(
            "ws handshake failed: {}",
            head.chars().take(200).collect::<String>()
        ));
    }
    Ok(s)
}
fn ws_send_text(s: &mut TcpStream, text: &str) -> Result<(), String> {
    let p = text.as_bytes();
    let mut f = vec![0x81u8];
    let n = p.len();
    if n < 126 {
        f.push(0x80 | n as u8);
    } else if n < 65536 {
        f.push(0x80 | 126);
        f.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        f.push(0x80 | 127);
        f.extend_from_slice(&(n as u64).to_be_bytes());
    }
    let mask = [0x37u8, 0x9a, 0x21, 0x55];
    f.extend_from_slice(&mask);
    for i in 0..n {
        f.push(p[i] ^ mask[i % 4]);
    }
    s.write_all(&f).map_err(|e| e.to_string())?;
    s.flush().map_err(|e| e.to_string())
}
fn ws_read_text(s: &mut TcpStream) -> Result<String, String> {
    loop {
        let mut h = [0u8; 2];
        s.read_exact(&mut h).map_err(|e| format!("wsread: {e}"))?;
        let op = h[0] & 0x0f;
        let mut len = (h[1] & 0x7f) as u64;
        let masked = (h[1] & 0x80) != 0;
        if len == 126 {
            let mut b2 = [0u8; 2];
            s.read_exact(&mut b2).map_err(|e| format!("wsread: {e}"))?;
            len = u16::from_be_bytes(b2) as u64;
        } else if len == 127 {
            let mut b8 = [0u8; 8];
            s.read_exact(&mut b8).map_err(|e| format!("wsread: {e}"))?;
            len = u64::from_be_bytes(b8);
        }
        let mut mask = [0u8; 4];
        if masked {
            s.read_exact(&mut mask).map_err(|e| format!("wsread: {e}"))?;
        }
        let mut p = vec![0u8; len as usize];
        s.read_exact(&mut p).map_err(|e| format!("wsread: {e}"))?;
        if masked {
            for i in 0..p.len() {
                p[i] ^= mask[i % 4];
            }
        }
        if op == 1 {
            return Ok(String::from_utf8_lossy(&p).to_string());
        }
        if op == 8 {
            return Err("ws closed".into());
        }
    }
}

fn dir_bytes(dir: &PathBuf) -> (u64, usize) {
    let mut total = 0u64;
    let mut count = 0usize;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                let (a, b) = dir_bytes(&p);
                total += a;
                count += b;
            } else if let Ok(m) = e.metadata() {
                total += m.len();
                count += 1;
            }
        }
    }
    (total, count)
}

pub fn gate_m4() -> Result<(), String> {
    let root = root();
    println!("== VeloPWL M4 gate ==");
    for rel in [
        "crates/velopwl-server/src/lib.rs",
        "crates/velopwl-server/src/main.rs",
        "xtask/src/m4.rs",
        "web/package.json",
        "web/src/App.tsx",
        "README.md",
    ] {
        if !root.join(rel).exists() {
            return Err(format!("missing {rel}"));
        }
    }
    let bo = Command::new("cargo")
        .args(["build", "--release", "-p", "velopwl-server", "--quiet"])
        .current_dir(&root)
        .output()
        .map_err(|e| e.to_string())?;
    if !bo.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&bo.stderr));
        return Err("build velopwl-server failed".into());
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
    println!("[ok] build + cargo test --release");
    let exe = root.join("target").join("release").join(if cfg!(windows) {
        "velopwl-server.exe"
    } else {
        "velopwl-server"
    });
    let port = free_port();
    let srv = SmokeServer(
        Command::new(&exe)
            .env("VELOPWL_API_TOKEN_PATH", token_path(port))
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .current_dir(&root)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?,
        port,
    );
    wait_ready(port)?;
    let health = http(port, "GET", "/api/health", None)?;
    let hj = jbody(&health)?;
    if hj["status"] != "ok" || hj["version"] != env!("CARGO_PKG_VERSION") {
        return Err("health".into());
    }
    let ex = http(port, "GET", "/api/examples", None)?;
    let ej = jbody(&ex)?;
    let exs = ej["examples"].as_array().ok_or("examples shape")?;
    let ids: Vec<&str> = exs.iter().filter_map(|x| x["id"].as_str()).collect();
    for want in ["m1_buck_12v5v_ccm", "m1_buck_12v5v_dcm", "m3b_buck_closed_loop"] {
        if !ids.contains(&want) {
            return Err(format!("examples missing {want}"));
        }
    }
    println!("[G1] health ok, examples ids={:?}", ids);
    let ccm: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("examples/m1_buck_12v5v_ccm.circuit.json")).unwrap(),
    )
    .unwrap();
    let clo: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("examples/m3b_buck_closed_loop.circuit.json")).unwrap(),
    )
    .unwrap();
    let pop_body = json!({"circuit":ccm}).to_string();
    let r_pop = http(port, "POST", "/api/pop", Some(&pop_body))?;
    let pj = jbody(&r_pop)?;
    let pv = pj["metrics"]["vout_avg"].as_f64().unwrap_or(f64::NAN);
    println!(
        "[G1] /api/pop CCM vout_avg={:.6} conv={} ({:.2} ms)",
        pv, pj["converged"], r_pop.ms
    );
    if pj["converged"].as_bool() != Some(true) || pct(pv, 4.79384) > 0.05 {
        return Err("G1 pop ccm".into());
    }
    let r_pc = http(
        port,
        "POST",
        "/api/pop",
        Some(&json!({"circuit":clo,"includeOneCycle":true}).to_string()),
    )?;
    let pc = jbody(&r_pc)?;
    let pcv = pc["metrics"]["vout_avg"].as_f64().unwrap_or(f64::NAN);
    if pc["converged"].as_bool() != Some(true) || pct(pcv, 5.0) > 0.5 {
        return Err(format!("G1 pop closed {pcv}"));
    }
    println!(
        "[G1] /api/pop closed vout_avg={:.6} conv={}",
        pcv, pc["converged"]
    );
    let r_ac = http(port, "POST", "/api/ac", Some(&json!({"circuit":ccm}).to_string()))?;
    let aj = jbody(&r_ac)?;
    let adc = aj["dcGainDb"].as_f64().unwrap_or(f64::NAN);
    let afc = aj["fcHz"].as_f64().unwrap_or(0.0);
    if (adc - 21.72).abs() > 0.2 || !(afc > 0.0) {
        return Err(format!("G1 ac ccm {adc} {afc}"));
    }
    let r_acc = http(port, "POST", "/api/ac", Some(&json!({"circuit":clo}).to_string()))?;
    let ajc = jbody(&r_acc)?;
    let acdc = ajc["dcGainDb"].as_f64().unwrap_or(f64::NAN);
    if acdc.abs() > 0.3 {
        return Err(format!("G1 ac closed {acdc}"));
    }
    println!(
        "[G1] /api/ac CCM dc={:.3} fc={:.1}; closed dc={:.3}",
        adc, afc, acdc
    );
    let r_sw = http(
        port,
        "POST",
        "/api/sweep",
        Some(&json!({"circuit":ccm,"param":"Rload","values":[5,10,20,50],"analysis":"pop"}).to_string()),
    )?;
    let sj = jbody(&r_sw)?;
    let res = sj["results"].as_array().ok_or("sweep results")?;
    if res.len() != 4 || res[0]["mode"] != "CCM" || res[3]["mode"] != "DCM" {
        return Err("G1 sweep".into());
    }
    for (i, w) in [5.0, 10.0, 20.0, 50.0].iter().enumerate() {
        if res[i]["value"].as_f64() != Some(*w) {
            return Err("G1 sweep order".into());
        }
    }
    println!(
        "[G1] /api/sweep modes={:?}",
        res.iter().map(|x| x["mode"].clone()).collect::<Vec<_>>()
    );
    let sp = http(
        port,
        "POST",
        "/api/import",
        Some(
            &json!({"mode":"spice","text":"* x\n.param Vin=12\nV1 vin 0 DC $Vin\nR1 vin 0 10\n.end\n"})
                .to_string(),
        ),
    )?;
    let spj = jbody(&sp)?;
    if spj["ok"].as_bool() != Some(true) {
        return Err("G1 import ok".into());
    }
    let en = http(
        port,
        "POST",
        "/api/import",
        Some(&json!({"mode":"spice","text":"*ENCRYPT\n.PROT\nV1 a 0 DC 1\n.end\n"}).to_string()),
    )?;
    let enj = jbody(&en)?;
    let ediag = enj["diagnostics"]
        .as_array()
        .map(|a| a.iter().any(|d| d["code"] == "IMP-E001"))
        .unwrap_or(false);
    if enj["ok"].as_bool() != Some(false) || !ediag {
        return Err("G1 import encrypted".into());
    }
    println!("[G1] /api/import spice ok; encrypted IMP-E001 blocked");

    // G2 websocket
    let mut ws = ws_connect(port)?;
    println!("[G2] ws connected");
    let msg = json!({"type":"run","circuit":ccm,"overrides":{"Rload":50.0},"runAc":true}).to_string();
    let tw = Instant::now();
    println!("[G2] sending {} bytes", msg.len());
    ws_send_text(&mut ws, &msg)?;
    println!("[G2] ws sent");
    let rt = ws_read_text(&mut ws)?;
    println!("[G2] ws read");
    let wms = tw.elapsed().as_secs_f64() * 1000.0;
    let rj: Value = serde_json::from_str(&rt).map_err(|e| e.to_string())?;
    println!(
        "[G2] ws type={} mode={} vout_avg={} elapsed={:.2} ms",
        rj["type"], rj["pop"]["metrics"]["mode"], rj["pop"]["metrics"]["vout_avg"], wms
    );
    if rj["type"] != "result" || rj["pop"]["metrics"]["mode"] != "DCM" {
        return Err("G2 ws mode".into());
    }
    let wv = rj["pop"]["metrics"]["vout_avg"].as_f64().unwrap_or(f64::NAN);
    if pct(wv, 5.787) > 0.1 {
        return Err("G2 ws vout".into());
    }
    if wms > 100.0 {
        return Err(format!("G2 ws latency {wms}"));
    }
    if rj.get("ac").is_none() {
        return Err("G2 no ac".into());
    }
    drop(ws);
    drop(srv);

    // G3 web build and theme contract
    let wdir = root.join("web");
    if !wdir.join("node_modules").exists() {
        let mut ni = if cfg!(windows) {
            Command::new("npm.cmd")
        } else {
            Command::new("npm")
        };
        let o = ni
            .args(["install", "--no-audit", "--no-fund"])
            .current_dir(&wdir)
            .output()
            .map_err(|e| e.to_string())?;
        if !o.status.success() {
            return Err("npm install failed".into());
        }
    }
    let mut nb = if cfg!(windows) {
        Command::new("npm.cmd")
    } else {
        Command::new("npm")
    };
    let o = nb
        .args(["run", "build"])
        .current_dir(&wdir)
        .output()
        .map_err(|e| e.to_string())?;
    if !o.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&o.stderr));
        return Err("npm run build failed".into());
    }
    if !wdir.join("dist/index.html").exists() {
        return Err("web/dist/index.html missing".into());
    }
    let srcall = format!(
        "{}\n{}\n{}\n{}",
        std::fs::read_to_string(wdir.join("index.html")).unwrap_or_default(),
        std::fs::read_to_string(wdir.join("src/theme.ts")).unwrap_or_default(),
        std::fs::read_to_string(wdir.join("src/styles.css")).unwrap_or_default(),
        std::fs::read_to_string(wdir.join("src/App.tsx")).unwrap_or_default()
    );
    for key in ["data-theme", "prefers-color-scheme", "localStorage"] {
        if !srcall.contains(key) {
            return Err(format!("theme contract missing {key}"));
        }
    }
    let (dist_bytes, dist_files) = dir_bytes(&wdir.join("dist"));
    println!(
        "[G3] web build OK: dist files={} bytes={}",
        dist_files, dist_bytes
    );

    // G4 static single-process smoke
    let port2 = free_port();
    let srv2 = SmokeServer(
        Command::new(&exe)
            .env("VELOPWL_API_TOKEN_PATH", token_path(port2))
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &port2.to_string(),
                "--static-dir",
                wdir.join("dist").to_str().unwrap(),
            ])
            .current_dir(&root)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?,
        port2,
    );
    wait_ready(port2)?;
    let idx = http(port2, "GET", "/", None)?;
    if idx.status != 200 || !idx.body.contains("id=\"root\"") {
        return Err(format!("G4 index {}", idx.status));
    }
    let h2 = http(port2, "GET", "/api/health", None)?;
    if h2.status != 200 {
        return Err("G4 health".into());
    }
    println!(
        "[G4] static-dir single process: GET / = {} ({} bytes), /api/health=200",
        idx.status,
        idx.body.len()
    );
    drop(srv2);

    // G5
    for g in ["m0", "m1", "m2", "m3a", "m3b"] {
        let f = root.join(format!("docs/gates/{}_report.md", g));
        if !f.exists() || !std::fs::read_to_string(&f).unwrap_or_default().contains("PASS") {
            return Err(format!("G5 {g} report not PASS"));
        }
    }
    let readme = std::fs::read_to_string(root.join("README.md")).unwrap_or_default();
    for k in [
        "m0",
        "m1",
        "m2",
        "m3a",
        "m3b",
        "m4",
        "mcpServers",
        "velopwl-server",
    ] {
        if !readme.to_ascii_lowercase().contains(&k.to_ascii_lowercase()) {
            return Err(format!("README missing {k}"));
        }
    }
    println!("[G5] prior gate reports PASS + README contract");

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|x| x.as_secs())
        .unwrap_or(0);
    let rep=format!("# M4 gate report\n\n- status: **PASS**\n- epoch_secs: {ts}\n\n- G1 REST: /api/pop CCM vout_avg={:.6} ({:.2} ms); closed vout_avg={:.6}; /api/ac CCM dc={:.3} fc={:.1} Hz; closed dc={:.3}; /api/sweep order CCM,CCM,CCM,DCM; /api/import spice ok + encrypted IMP-E001\n- G2 WS: DCM vout_avg={:.6}, roundtrip={:.2} ms (<100)\n- G3 web build: dist files={}, bytes={}\n- G4 static-dir smoke: GET / 200, /api/health 200\n- G5: gate m0..m3b PASS + README updated\n",pv,r_pop.ms,pcv,adc,afc,acdc,wv,wms,dist_files,dist_bytes);
    std::fs::write(root.join("docs/gates/m4_report.md"), rep).map_err(|e| e.to_string())?;
    println!("== M4 GATE: PASS ==");
    Ok(())
}
