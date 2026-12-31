//! Count physical source lines, including tests, scripts, styles and markup.
//! Include untracked source during development, but never build outputs ignored by Git.
use std::{collections::BTreeMap, fs, path::Path, process::Command};

pub fn report(root: &Path, check: bool) -> Result<(), String> {
    let files = Command::new("git")
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .current_dir(root)
        .output()
        .map_err(|e| e.to_string())?;
    if !files.status.success() {
        return Err(String::from_utf8_lossy(&files.stderr).into_owned());
    }
    let names = std::str::from_utf8(&files.stdout).map_err(|e| e.to_string())?;
    let mut counts = BTreeMap::<String, usize>::new();
    for name in names.split_terminator('\0') {
        let path = root.join(name);
        if !path.is_file() || path.is_symlink() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "rs" | "tsx" | "ts" | "jsx" | "js" | "mjs" | "cjs" | "css" | "scss" | "html" | "ps1" | "cmd"
            | "bat" | "vbs" | "iss" | "sh" | "py" | "c" | "cpp" | "h" => {}
            _ => continue,
        }
        let text = fs::read_to_string(&path).map_err(|e| format!("{name}: {e}"))?;
        *counts.entry(ext).or_default() += text.lines().count();
    }
    let total: usize = counts.values().sum();
    if total == 0 {
        return Err("no source files found".into());
    }
    let rust = counts.get("rs").copied().unwrap_or_default();
    println!("{counts:?}");
    println!(
        "Rust {rust}/{total} = {:.2}% (target >= 95%)",
        100. * rust as f64 / total as f64
    );
    if check && rust * 100 < total * 95 {
        return Err("Rust source share below 95%".into());
    }
    Ok(())
}
