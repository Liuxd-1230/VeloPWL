use std::{env, fs, path::PathBuf};

fn main() {
    let dist = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../web/dist");
    println!("cargo:rerun-if-changed={}", dist.display());
    let mut files = Vec::new();
    if dist.join("index.html").is_file() && dist.join("assets").is_dir() {
        files.push(dist.join("index.html"));
        if dist.join("favicon.svg").is_file() {
            files.push(dist.join("favicon.svg"));
        }
        if dist.join("wave.wasm").is_file() {
            files.push(dist.join("wave.wasm"));
        }
        for entry in fs::read_dir(dist.join("assets")).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                files.push(path);
            }
        }
    } else {
        println!("cargo:warning=Build web/dist before packaging a standalone VeloPWL executable");
    }
    files.sort();
    let mut source = String::from("&[\n");
    for path in files {
        let name = path
            .strip_prefix(&dist)
            .unwrap()
            .to_str()
            .unwrap()
            .replace('\\', "/");
        let mime = match path.extension().and_then(|v| v.to_str()) {
            Some("html") => "text/html",
            Some("wasm") => "application/wasm",
            Some("js") => "text/javascript",
            Some("css") => "text/css",
            Some("woff") => "font/woff",
            Some("woff2") => "font/woff2",
            Some("ttf") => "font/ttf",
            Some("svg") => "image/svg+xml",
            _ => "application/octet-stream",
        };
        source.push_str(&format!(
            "({name:?}, {mime:?}, include_bytes!({path:?}) as &[u8]),\n"
        ));
    }
    source.push(']');
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("web_assets.rs");
    fs::write(output, source).unwrap();
}
