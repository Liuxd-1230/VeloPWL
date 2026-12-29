use std::path::PathBuf;

fn arg_val(args: &[String], key: &str) -> Option<String> {
    args.iter()
        .position(|a| a == key)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let host = arg_val(&args, "--host").unwrap_or_else(|| "127.0.0.1".to_string());
    let port: u16 = arg_val(&args, "--port")
        .and_then(|s| s.parse().ok())
        .unwrap_or(3001);
    let static_dir = arg_val(&args, "--static-dir").map(PathBuf::from);
    let app = velopwl_server::build_router(static_dir);
    let addr = format!("{host}:{port}");
    let listener = match tokio::net::TcpListener::bind(&addr).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("bind {addr} failed: {e}");
            std::process::exit(1);
        }
    };
    let la = listener.local_addr().unwrap();
    println!("VELOPWL_SERVER_LISTENING http://{}", la);
    if let Err(e) = axum::serve(listener, app).await {
        eprintln!("server error: {e}");
        std::process::exit(1);
    }
}
