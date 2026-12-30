#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! VeloPWL Native Desktop App (`VeloPWL.exe`) powered by tao + wry (Windows WebView2).
//!
//! Runs the full `velopwl-server` REST/WS/Pi-Harness/Plugin backend in-process on
//! `http://127.0.0.1:3001` (or an ephemeral free port if occupied), so:
//! - Desktop users get a native, frameless-browser-free EDA window (`1440x900`) with F12 DevTools.
//! - Browser debugging & external MCP clients (`http://127.0.0.1:3001`) continue working simultaneously!
//! - Passing `--browser` opens the default browser instead of the desktop window.

use std::path::PathBuf;
use std::sync::mpsc;
#[cfg(any(windows, target_os = "macos"))]
use tao::dpi::LogicalSize;
#[cfg(any(windows, target_os = "macos"))]
use tao::event::{Event, WindowEvent};
#[cfg(any(windows, target_os = "macos"))]
use tao::event_loop::{ControlFlow, EventLoop};
#[cfg(any(windows, target_os = "macos"))]
use tao::window::WindowBuilder;
#[cfg(any(windows, target_os = "macos"))]
use wry::WebViewBuilder;

fn arg_val(args: &[String], key: &str) -> Option<String> {
    args.iter()
        .position(|a| a == key)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if has_flag(&args, "--version") || has_flag(&args, "-V") {
        println!("VeloPWL {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    let host = arg_val(&args, "--host").unwrap_or_else(|| "127.0.0.1".to_string());
    let preferred_port: u16 = arg_val(&args, "--port")
        .and_then(|s| s.parse().ok())
        .unwrap_or(3001);
    // No native window on Linux (wry would need GTK/WebKit system libs):
    // always serve + open the default browser there.
    let browser_mode = has_flag(&args, "--browser") || cfg!(not(any(windows, target_os = "macos")));
    let static_dir = arg_val(&args, "--static-dir")
        .map(PathBuf::from)
        .or_else(velopwl_server::discover_static_dir);

    // Start embedded velopwl-server on background Tokio runtime thread
    let (tx, rx) = mpsc::channel::<Result<String, String>>();
    let host_bg = host.clone();
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(Err(format!("tokio runtime failed: {e}")));
                return;
            }
        };
        rt.block_on(async move {
            let app = velopwl_server::build_router(static_dir);
            let listener = match tokio::net::TcpListener::bind(format!("{host_bg}:{preferred_port}")).await {
                Ok(l) => l,
                Err(_) => match tokio::net::TcpListener::bind(format!("{host_bg}:0")).await {
                    Ok(l) => l,
                    Err(e) => {
                        let _ = tx.send(Err(format!("bind failed: {e}")));
                        return;
                    }
                },
            };
            let addr = listener.local_addr().unwrap();
            let url = format!("http://{addr}");
            let _ = tx.send(Ok(url));
            let _ = axum::serve(listener, app).await;
        });
    });

    let url = match rx.recv() {
        Ok(Ok(u)) => u,
        Ok(Err(e)) => {
            eprintln!("VeloPWL backend failed: {e}");
            std::process::exit(1);
        }
        Err(_) => std::process::exit(1),
    };

    if browser_mode {
        println!("VELOPWL_SERVER_LISTENING {url}");
        open_in_browser(&url);
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    {
    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title(format!("VeloPWL v{} — Power Electronics Workbench", env!("CARGO_PKG_VERSION")))
        .with_inner_size(LogicalSize::new(1440.0, 900.0))
        .with_min_inner_size(LogicalSize::new(980.0, 640.0))
        .build(&event_loop)
        .expect("failed to create VeloPWL desktop window");

    let mut builder = WebViewBuilder::new()
        .with_url(&url)
        .with_devtools(true)
        .with_new_window_req_handler(|target_url| {
            // Allow popped-out Scope window (`/?view=scope`) and external GitHub links cleanly
            if target_url.starts_with("http://127.0.0.1:") || target_url.starts_with("http://localhost:") {
                open_in_browser(&target_url);
                false
            } else if target_url.starts_with("https://") || target_url.starts_with("http://") {
                open_in_browser(&target_url);
                false
            } else {
                false
            }
        });

    #[cfg(target_os = "windows")]
    {
        use wry::WebViewBuilderExtWindows;
        builder = builder.with_browser_accelerator_keys(true);
    }

    let _webview = builder
        .build(&window)
        .expect("failed to initialize WebView2 runtime");

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            *control_flow = ControlFlow::Exit;
        }
    });
    }
}
