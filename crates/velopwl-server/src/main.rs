use std::path::PathBuf;

fn arg_val(args: &[String], key: &str) -> Option<String> {
    args.iter()
        .position(|a| a == key)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn discover_static_dir() -> Option<PathBuf> {
    if let Ok(d) = std::env::var("VELOPWL_STATIC_DIR") {
        let p = PathBuf::from(d);
        if p.join("index.html").is_file() {
            return Some(p);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for cand in [dir.join("web"), dir.join("web").join("dist")] {
                if cand.join("index.html").is_file() {
                    return Some(cand);
                }
            }
            if let Some(repo_root) = dir.parent().and_then(|p| p.parent()) {
                let dev_dist = repo_root.join("web").join("dist");
                if dev_dist.join("index.html").is_file() {
                    return Some(dev_dist);
                }
            }
        }
    }
    let cwd_dist = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("web")
        .join("dist");
    if cwd_dist.join("index.html").is_file() {
        return Some(cwd_dist);
    }
    None
}

fn open_in_browser(url: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if has_flag(&args, "--version") || has_flag(&args, "-V") {
        println!("velopwl-server {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    let host = arg_val(&args, "--host").unwrap_or_else(|| "127.0.0.1".to_string());
    velopwl_server::auth::warn_if_non_loopback_bind(&host);
    let explicit_port = arg_val(&args, "--port").and_then(|s| s.parse::<u16>().ok());
    let port: u16 = explicit_port.unwrap_or(3001);
    let open_browser = has_flag(&args, "--open");
    let static_dir = arg_val(&args, "--static-dir")
        .map(PathBuf::from)
        .or_else(discover_static_dir);

    let app = velopwl_server::build_router(static_dir);
    let addr = format!("{host}:{port}");
    let listener = match tokio::net::TcpListener::bind(&addr).await {
        Ok(l) => l,
        Err(e) => {
            // If launched with --open and port 3001 is already serving VeloPWL, just focus the browser tab!
            if open_browser && explicit_port.is_none() {
                let existing_url = format!("http://{host}:{port}");
                if let Ok(resp) = reqwest::get(format!("{existing_url}/api/health")).await {
                    if resp.status().is_success() {
                        open_in_browser(&existing_url);
                        return;
                    }
                }
                // Otherwise pick an ephemeral open port so the user still gets a working session
                if let Ok(l) = tokio::net::TcpListener::bind(format!("{host}:0")).await {
                    l
                } else {
                    eprintln!("bind {addr} failed: {e}");
                    std::process::exit(1);
                }
            } else {
                eprintln!("bind {addr} failed: {e}");
                std::process::exit(1);
            }
        }
    };
    let la = listener.local_addr().unwrap();
    let url = format!("http://{}", la);
    println!("VELOPWL_SERVER_LISTENING {}", url);
    if open_browser {
        open_in_browser(&url);
    }
    if let Err(e) = axum::serve(listener, app).await {
        eprintln!("server error: {e}");
        std::process::exit(1);
    }
}
