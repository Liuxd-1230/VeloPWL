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
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

const WEB_ASSETS: velopwl_server::WebAssets = include!(concat!(env!("OUT_DIR"), "/web_assets.rs"));

fn arg_val(args: &[String], key: &str) -> Option<String> {
    args.iter()
        .position(|a| a == key)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn startup_error(message: &str) {
    eprintln!("{message}");
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
        let text: Vec<u16> = message.encode_utf16().chain([0]).collect();
        // Both UTF-16 strings remain valid until the modal dialog returns.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                windows_sys::w!("VeloPWL"),
                MB_ICONERROR,
            );
        }
    }
}

fn open_in_browser(url: &str) {
    #[cfg(windows)]
    {
        use std::ptr::null;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        let target: Vec<u16> = url.encode_utf16().chain([0]).collect();
        // Pass the URL as a single shell target, including any query parameters.
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                windows_sys::w!("open"),
                target.as_ptr(),
                null(),
                null(),
                1,
            )
        };
        if result as isize <= 32 {
            startup_error(&format!("无法打开默认浏览器，请手动访问 {url}"));
        }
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
    velopwl_server::auth::warn_if_non_loopback_bind(&host);
    let preferred_port: u16 = arg_val(&args, "--port")
        .and_then(|s| s.parse().ok())
        .unwrap_or(3001);
    let browser_mode = has_flag(&args, "--browser");
    let static_dir = arg_val(&args, "--static-dir")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("VELOPWL_STATIC_DIR").map(PathBuf::from))
        .or_else(|| {
            if cfg!(debug_assertions) || WEB_ASSETS.is_empty() {
                velopwl_server::discover_static_dir()
            } else {
                None
            }
        });

    if static_dir
        .as_ref()
        .map_or(WEB_ASSETS.is_empty(), |dir| !dir.join("index.html").is_file())
    {
        startup_error("找不到 VeloPWL 前端资源。请完整解压安装包，保留程序旁的 web 文件夹。源码运行请先执行 npm --prefix web run build。");
        std::process::exit(1);
    }

    // Start embedded velopwl-server on background Tokio runtime thread
    let (tx, rx) = mpsc::channel::<Result<String, String>>();
    let host_bg = host.clone();
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(Err(format!("tokio runtime failed: {e}")));
                return;
            }
        };
        rt.block_on(async move {
            let app = velopwl_server::build_router_with_assets(static_dir, WEB_ASSETS);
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
            startup_error(&format!("VeloPWL backend failed: {e}"));
            std::process::exit(1);
        }
        Err(_) => {
            startup_error("VeloPWL 后端启动异常退出");
            std::process::exit(1);
        }
    };

    let browser = || -> ! {
        println!("VELOPWL_SERVER_LISTENING {url}");
        open_in_browser(&url);
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    };
    if browser_mode {
        browser();
    }

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title(format!(
            "VeloPWL v{} — Power Electronics Workbench",
            env!("CARGO_PKG_VERSION")
        ))
        .with_inner_size(LogicalSize::new(1440.0, 900.0))
        .with_min_inner_size(LogicalSize::new(980.0, 640.0))
        .build(&event_loop)
        .unwrap_or_else(|e| {
            startup_error(&format!("桌面窗口创建失败，将使用浏览器打开。\n{e}"));
            browser()
        });

    // The installation directory may be read-only. Keep WebView2 data per user.
    let profile =
        std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("VeloPWL").join("WebView2"));
    let mut context = wry::WebContext::new(profile);
    let mut builder = WebViewBuilder::with_web_context(&mut context)
        .with_url(&url)
        .with_devtools(true)
        .with_new_window_req_handler(|target_url| {
            if target_url.starts_with("https://") || target_url.starts_with("http://") {
                open_in_browser(&target_url);
            }
            false
        });

    #[cfg(target_os = "windows")]
    {
        use wry::WebViewBuilderExtWindows;
        builder = builder.with_browser_accelerator_keys(true);
    }

    let _webview = builder.build(&window).unwrap_or_else(|e| {
        window.set_visible(false);
        startup_error(&format!(
            "WebView2 初始化失败，将使用浏览器打开。请检查 Microsoft Edge WebView2 Runtime。\n{e}"
        ));
        browser()
    });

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
