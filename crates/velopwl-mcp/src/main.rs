//! velopwl-mcp entry: headless CLI + MCP stdio server.

use serde_json::{json, Value};

fn usage() -> &'static str {
    "velopwl-mcp — MCP stdio server / headless CLI\n\n  velopwl-mcp [serve]                  MCP JSON-RPC 2.0 stdio server\n  velopwl-mcp validate <file.json>\n  velopwl-mcp transient <file.json> [--max-points N]\n  velopwl-mcp pop <file.json>\n  velopwl-mcp ac <file.json> [--f-start F --f-stop F --ppd N]\n  velopwl-mcp sweep <file.json> --param NAME --values v1,v2,... [--analysis pop|ac]\n  velopwl-mcp import --mode spice --path FILE | --text TEXT | --mode datasheet --spec JSON\n"
}

fn opt<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(|s| s.as_str())
}

fn emit(v: &Value) -> i32 {
    println!(
        "{}",
        serde_json::to_string(v).unwrap_or_else(|_| "{}".to_string())
    );
    if v.get("valid").and_then(|x| x.as_bool()) == Some(false) {
        return 1;
    }
    if v.get("converged").and_then(|x| x.as_bool()) == Some(false) {
        return 1;
    }
    if let Some(arr) = v.get("results").and_then(|x| x.as_array()) {
        if arr
            .iter()
            .any(|x| x.get("converged").and_then(|y| y.as_bool()) == Some(false))
        {
            return 1;
        }
    }
    0
}

fn fail(msg: &str) -> i32 {
    eprintln!("error: {msg}");
    let v = json!({"error": msg});
    println!("{}", v);
    1
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "serve" {
        if let Err(e) = velopwl_mcp::mcp::serve_stdio() {
            eprintln!("serve error: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args[0] == "--help" || args[0] == "-h" {
        print!("{}", usage());
        return;
    }
    let cmd = args[0].as_str();
    let code = match cmd {
        "validate" => {
            if args.len() < 2 {
                fail("usage: velopwl-mcp validate <file.json>")
            } else {
                match velopwl_mcp::tools::execute("validate_circuit", &json!({"path": args[1]})) {
                    Ok(v) => emit(&v),
                    Err(e) => fail(&e),
                }
            }
        }
        "transient" => {
            if args.len() < 2 {
                fail("usage: velopwl-mcp transient <file.json> [--max-points N]")
            } else {
                let mut a = json!({"path": args[1]});
                if let Some(n) = opt(&args, "--max-points") {
                    match n.parse::<u64>() {
                        Ok(x) => a["max_waveform_points"] = json!(x),
                        Err(_) => {
                            eprintln!("bad --max-points");
                            std::process::exit(2);
                        }
                    }
                }
                match velopwl_mcp::tools::execute("run_transient", &a) {
                    Ok(v) => emit(&v),
                    Err(e) => fail(&e),
                }
            }
        }
        "pop" => {
            if args.len() < 2 {
                fail("usage: velopwl-mcp pop <file.json>")
            } else {
                match velopwl_mcp::tools::execute("run_pop", &json!({"path": args[1]})) {
                    Ok(v) => emit(&v),
                    Err(e) => fail(&e),
                }
            }
        }
        "ac" => {
            if args.len() < 2 {
                fail("usage: velopwl-mcp ac <file.json> [--f-start F --f-stop F --ppd N]")
            } else {
                let mut a = json!({"path": args[1]});
                if let Some(x) = opt(&args, "--f-start").and_then(|s| s.parse::<f64>().ok()) {
                    a["f_start"] = json!(x);
                }
                if let Some(x) = opt(&args, "--f-stop").and_then(|s| s.parse::<f64>().ok()) {
                    a["f_stop"] = json!(x);
                }
                if let Some(x) = opt(&args, "--ppd").and_then(|s| s.parse::<u64>().ok()) {
                    a["points_per_decade"] = json!(x);
                }
                match velopwl_mcp::tools::execute("run_ac_bode", &a) {
                    Ok(v) => emit(&v),
                    Err(e) => fail(&e),
                }
            }
        }
        "sweep" => {
            if args.len() < 2 {
                fail("usage: velopwl-mcp sweep <file.json> --param NAME --values v1,v2,... [--analysis pop|ac]")
            } else {
                let param = match opt(&args, "--param") {
                    Some(p) => p.to_string(),
                    None => {
                        eprintln!("missing --param");
                        std::process::exit(1);
                    }
                };
                let vals: Vec<f64> = match opt(&args, "--values") {
                    Some(s) => s
                        .split(',')
                        .filter(|x| !x.trim().is_empty())
                        .filter_map(|x| x.trim().parse().ok())
                        .collect(),
                    None => {
                        eprintln!("missing --values");
                        std::process::exit(1);
                    }
                };
                if vals.is_empty() {
                    eprintln!("empty --values");
                    std::process::exit(1);
                }
                let analysis = opt(&args, "--analysis").unwrap_or("pop");
                let a = json!({"path": args[1], "param": param, "values": vals, "analysis": analysis});
                match velopwl_mcp::tools::execute("sweep_params", &a) {
                    Ok(v) => emit(&v),
                    Err(e) => fail(&e),
                }
            }
        }
        "import" => {
            // CLI import is an explicit local user action and may read the path they typed.
            std::env::set_var("VELOPWL_IMPORT_ALLOW_ABSOLUTE", "1");
            let mode = opt(&args, "--mode").unwrap_or("spice");
            let mut a = json!({"mode": mode});
            if let Some(t) = opt(&args, "--text") {
                a["text"] = json!(t);
            }
            if let Some(pp) = opt(&args, "--path") {
                a["path"] = json!(pp);
            }
            if let Some(sp) = opt(&args, "--spec") {
                match serde_json::from_str::<Value>(sp) {
                    Ok(v) => a["spec"] = v,
                    Err(e) => {
                        eprintln!("bad --spec: {e}");
                        std::process::exit(1);
                    }
                }
            }
            if args.len() >= 2
                && !args[1].starts_with("--")
                && a.get("path").is_none()
                && a.get("text").is_none()
            {
                a["path"] = json!(args[1]);
            }
            match velopwl_mcp::tools::execute("import_model", &a) {
                Ok(v) => emit(&v),
                Err(e) => fail(&e),
            }
        }
        _ => fail(&format!("unknown command: {cmd}\n{}", usage())),
    };
    std::process::exit(code);
}
