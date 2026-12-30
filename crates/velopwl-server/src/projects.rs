//! Persistent disk-backed user project library (`%LOCALAPPDATA%\VeloPWL\projects.json`).
//!
//! Guarantees:
//! 1. Cross-process safety (#21): uses an exclusive OS lockfile (`projects.json.lock`) +
//!    unique per-write temp filenames (`projects.json.<pid>.<seq>.tmp`) so two running
//!    VeloPWL instances sharing the same store NEVER lose projects or collide on `.tmp`.
//! 2. Optimistic concurrency & strict HTTP semantics (#20):
//!    - Every record carries a monotonically increasing `version` (`expectedVersion` mismatch -> 409).
//!    - `DELETE /api/projects/{id}` on a nonexistent ID returns `404 Not Found`.
//!    - Corrupt JSON returns 500, preserves the original file + `.corrupt` backup.
//! 3. Lossless migration accounting (#25):
//!    - `POST /api/projects/migrate` reports `imported`, `existing`, `skippedCapacity`, `skippedIds`,
//!      and sets `ok: skippedCapacity == 0` so callers know when to retry after freeing capacity.

use axum::extract::Path as AxumPath;
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_PROJECTS: usize = 200;

static ID_SEQ: AtomicU64 = AtomicU64::new(1);
static TMP_SEQ: AtomicU64 = AtomicU64::new(1);
static IN_PROC_LOCK: Mutex<()> = Mutex::new(());

fn default_version() -> u64 {
    1
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedProjectRecord {
    pub id: String,
    pub name: String,
    pub updated_at: u64,
    #[serde(default = "default_version")]
    pub version: u64,
    pub circuit: Value,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct ProjectStoreFile {
    #[serde(default = "default_schema")]
    schema_version: u32,
    #[serde(default)]
    projects: Vec<SavedProjectRecord>,
}

fn default_schema() -> u32 {
    1
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn next_project_id() -> String {
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("proj_{}_{}_{}", now_ms(), std::process::id(), seq)
}

pub fn projects_store_path() -> PathBuf {
    if let Ok(custom) = std::env::var("VELOPWL_PROJECTS_PATH") {
        let p = custom.trim();
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    let base = std::env::var("LOCALAPPDATA")
        .or_else(|_| std::env::var("XDG_DATA_HOME"))
        .or_else(|_| std::env::var("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    base.join("VeloPWL").join("projects.json")
}

/// RAII cross-process + in-process lock guard for the shared `projects.json` file.
struct CrossProcessLockGuard {
    _in_proc: std::sync::MutexGuard<'static, ()>,
    lock_path: PathBuf,
}

impl Drop for CrossProcessLockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.lock_path);
    }
}

fn acquire_store_lock(store_path: &Path) -> Result<CrossProcessLockGuard, String> {
    let in_proc = IN_PROC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(parent) = store_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create dir failed: {e}"))?;
    }
    let mut lock_os = store_path.as_os_str().to_os_string();
    lock_os.push(".lock");
    let lock_path = PathBuf::from(lock_os);
    let deadline = Instant::now() + Duration::from_secs(6);
    let stale_age = Duration::from_secs(15);

    loop {
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_path)
        {
            Ok(mut f) => {
                let _ = writeln!(f, "pid={} ts={}", std::process::id(), now_ms());
                return Ok(CrossProcessLockGuard {
                    _in_proc: in_proc,
                    lock_path,
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if let Ok(meta) = std::fs::metadata(&lock_path) {
                    if let Ok(modified) = meta.modified() {
                        if modified.elapsed().unwrap_or_default() > stale_age {
                            let _ = std::fs::remove_file(&lock_path);
                            continue;
                        }
                    }
                }
                if Instant::now() >= deadline {
                    return Err(format!(
                        "等待工程库文件锁超时（{}），请稍后重试。",
                        lock_path.display()
                    ));
                }
                std::thread::sleep(Duration::from_millis(8));
            }
            Err(e) => return Err(format!("acquire lock failed: {e}")),
        }
    }
}

fn load_store_unlocked(path: &Path) -> Result<ProjectStoreFile, String> {
    if !path.exists() {
        return Ok(ProjectStoreFile::default());
    }
    let raw = std::fs::read_to_string(path).map_err(|e| {
        format!(
            "无法读取工程库 {}：{e}。已保留原文件，拒绝按空库覆盖。",
            path.display()
        )
    })?;
    if raw.trim().is_empty() {
        return Ok(ProjectStoreFile::default());
    }
    let mut store: ProjectStoreFile = serde_json::from_str(&raw).map_err(|e| {
        let backup = path.with_extension("json.corrupt");
        let _ = std::fs::copy(path, &backup);
        format!(
            "工程库 JSON 已损坏（{}）：{e}。原文件已保留，并复制到 {}。",
            path.display(),
            backup.display()
        )
    })?;
    store.projects.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(store)
}

fn store_load_err(e: String) -> ApiErr {
    err_resp(StatusCode::INTERNAL_SERVER_ERROR, "STORE_CORRUPT", e, json!({}))
}

fn write_store_unlocked(path: &Path, store: &ProjectStoreFile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create dir failed: {e}"))?;
    }
    let text = serde_json::to_string_pretty(store).map_err(|e| format!("serialize failed: {e}"))?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(format!(".{}.{}.tmp", std::process::id(), seq));
    let tmp = PathBuf::from(tmp_os);

    {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| format!("create temp failed: {e}"))?;
        f.write_all(text.as_bytes())
            .map_err(|e| format!("write temp failed: {e}"))?;
        let _ = f.sync_all();
    }

    // Retry rename briefly on Windows in case a concurrent reader just closed the file handle
    let mut last_err = None;
    for attempt in 0..8 {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                std::thread::sleep(Duration::from_millis(6 * (attempt + 1)));
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(format!(
        "commit projects store failed: {}",
        last_err.map(|e| e.to_string()).unwrap_or_default()
    ))
}

type ApiErr = (StatusCode, Json<Value>);

fn err_resp(status: StatusCode, code: &str, msg: impl Into<String>, extra: Value) -> ApiErr {
    let mut obj = json!({ "error": msg.into(), "code": code });
    if let (Some(dst), Some(src)) = (obj.as_object_mut(), extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    (status, Json(obj))
}

pub async fn api_projects_list() -> Result<Json<Value>, ApiErr> {
    tokio::task::spawn_blocking(move || {
        let path = projects_store_path();
        let _lock = acquire_store_lock(&path)
            .map_err(|e| err_resp(StatusCode::SERVICE_UNAVAILABLE, "LOCK_BUSY", e, json!({})))?;
        let store = load_store_unlocked(&path).map_err(store_load_err)?;
        Ok(Json(json!({
            "projects": store.projects,
            "limit": MAX_PROJECTS,
            "storePath": path.display().to_string()
        })))
    })
    .await
    .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, "TASK_JOIN", e.to_string(), json!({})))?
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProjectReq {
    pub id: Option<String>,
    pub name: String,
    pub circuit: Value,
    #[serde(default)]
    pub overwrite: bool,
    #[serde(default)]
    pub expected_version: Option<u64>,
}

pub async fn api_projects_save(Json(req): Json<SaveProjectReq>) -> Result<Json<Value>, ApiErr> {
    tokio::task::spawn_blocking(move || save_project_blocking(req))
        .await
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, "TASK_JOIN", e.to_string(), json!({})))?
}

fn save_project_blocking(req: SaveProjectReq) -> Result<Json<Value>, ApiErr> {
    let path = projects_store_path();
    let _lock = acquire_store_lock(&path)
        .map_err(|e| err_resp(StatusCode::SERVICE_UNAVAILABLE, "LOCK_BUSY", e, json!({})))?;
    let mut store = load_store_unlocked(&path).map_err(store_load_err)?;

    let clean_name = req.name.trim().to_string();
    let final_name = if clean_name.is_empty() {
        req.circuit
            .get("meta")
            .and_then(|m| m.get("name"))
            .and_then(|n| n.as_str())
            .unwrap_or("未命名工程")
            .trim()
            .to_string()
    } else {
        clean_name
    };
    let mut circuit = req.circuit.clone();
    if let Some(obj) = circuit.as_object_mut() {
        let meta = obj.entry("meta".to_string()).or_insert_with(|| json!({}));
        if let Some(mobj) = meta.as_object_mut() {
            mobj.insert("name".to_string(), json!(final_name));
        }
    }

    let now = now_ms();

    // Case 1: Explicit ID update
    if let Some(target_id) = req.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let Some(pos) = store.projects.iter().position(|p| p.id == target_id) else {
            return Err(err_resp(
                StatusCode::NOT_FOUND,
                "NOT_FOUND",
                format!("未找到工程 id={target_id}"),
                json!({ "id": target_id }),
            ));
        };
        let cur_ver = store.projects[pos].version;
        if let Some(exp) = req.expected_version {
            if exp != cur_ver {
                return Err(err_resp(
                    StatusCode::CONFLICT,
                    "VERSION_CONFLICT",
                    format!(
                        "工程「{}」已被其他窗口更新（期望版本 v{exp}，当前版本 v{cur_ver}），请刷新后重试。",
                        store.projects[pos].name
                    ),
                    json!({ "currentVersion": cur_ver, "expectedVersion": exp }),
                ));
            }
        }
        if let Some(dup) = store
            .projects
            .iter()
            .find(|p| p.id != target_id && p.name == final_name)
        {
            if !req.overwrite {
                return Err(err_resp(
                    StatusCode::CONFLICT,
                    "DUPLICATE_NAME",
                    format!("已存在同名工程「{final_name}」，请更换名称或确认覆盖。"),
                    json!({ "existingId": dup.id }),
                ));
            }
        }
        let updated = SavedProjectRecord {
            id: target_id.to_string(),
            name: final_name.clone(),
            updated_at: now,
            version: cur_ver.saturating_add(1),
            circuit,
        };
        store.projects[pos] = updated.clone();
        if req.overwrite {
            store
                .projects
                .retain(|p| p.id == target_id || p.name != final_name);
        }
        store.projects.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        write_store_unlocked(&path, &store)
            .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, "IO_ERROR", e, json!({})))?;
        return Ok(Json(json!({
            "ok": true,
            "project": updated,
            "projects": store.projects,
            "limit": MAX_PROJECTS
        })));
    }

    // Case 2: Creating a new project — guard against silent same-name overwrite!
    if let Some(dup_idx) = store.projects.iter().position(|p| p.name == final_name) {
        if !req.overwrite {
            return Err(err_resp(
                StatusCode::CONFLICT,
                "DUPLICATE_NAME",
                format!("已存在同名工程「{final_name}」，请修改名称或勾选覆盖已有工程。"),
                json!({ "existingId": store.projects[dup_idx].id }),
            ));
        }
        let existing_id = store.projects[dup_idx].id.clone();
        let next_ver = store.projects[dup_idx].version.saturating_add(1);
        let replaced = SavedProjectRecord {
            id: existing_id,
            name: final_name,
            updated_at: now,
            version: next_ver,
            circuit,
        };
        store.projects[dup_idx] = replaced.clone();
        store.projects.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        write_store_unlocked(&path, &store)
            .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, "IO_ERROR", e, json!({})))?;
        return Ok(Json(json!({
            "ok": true,
            "project": replaced,
            "projects": store.projects,
            "limit": MAX_PROJECTS
        })));
    }

    // Capacity guard: NEVER silently evict old saved projects!
    if store.projects.len() >= MAX_PROJECTS {
        return Err(err_resp(
            StatusCode::BAD_REQUEST,
            "CAPACITY_LIMIT",
            format!("工程库已达到上限（{MAX_PROJECTS} 个），请先删除不需要的旧工程后再新建。"),
            json!({ "limit": MAX_PROJECTS }),
        ));
    }

    let created = SavedProjectRecord {
        id: next_project_id(),
        name: final_name,
        updated_at: now,
        version: 1,
        circuit,
    };
    store.projects.insert(0, created.clone());
    write_store_unlocked(&path, &store)
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, "IO_ERROR", e, json!({})))?;
    Ok(Json(json!({
        "ok": true,
        "project": created,
        "projects": store.projects,
        "limit": MAX_PROJECTS
    })))
}

pub async fn api_projects_delete(AxumPath(id): AxumPath<String>) -> Result<Json<Value>, ApiErr> {
    tokio::task::spawn_blocking(move || {
        let path = projects_store_path();
        let _lock = acquire_store_lock(&path)
            .map_err(|e| err_resp(StatusCode::SERVICE_UNAVAILABLE, "LOCK_BUSY", e, json!({})))?;
        let mut store = load_store_unlocked(&path).map_err(store_load_err)?;
        let before = store.projects.len();
        store.projects.retain(|p| p.id != id);
        if store.projects.len() == before {
            return Err(err_resp(
                StatusCode::NOT_FOUND,
                "NOT_FOUND",
                format!("未找到要删除的工程 id={id}"),
                json!({ "id": id }),
            ));
        }
        write_store_unlocked(&path, &store)
            .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, "IO_ERROR", e, json!({})))?;
        Ok(Json(json!({
            "ok": true,
            "removed": true,
            "projects": store.projects,
            "limit": MAX_PROJECTS
        })))
    })
    .await
    .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, "TASK_JOIN", e.to_string(), json!({})))?
}

#[derive(Deserialize)]
pub struct MigrateProjectsReq {
    pub projects: Vec<SavedProjectRecord>,
}

/// Lossless migration from legacy port-scoped `localStorage` (`velopwl.projects.v1`).
/// Reports full accounting (`imported`, `existing`, `skippedCapacity`, `skippedIds`) so
/// the frontend only marks migration complete when zero entries were skipped for capacity.
pub async fn api_projects_migrate(
    Json(req): Json<MigrateProjectsReq>,
) -> Result<Json<Value>, ApiErr> {
    tokio::task::spawn_blocking(move || {
        let path = projects_store_path();
        let _lock = acquire_store_lock(&path)
            .map_err(|e| err_resp(StatusCode::SERVICE_UNAVAILABLE, "LOCK_BUSY", e, json!({})))?;
        let mut store = load_store_unlocked(&path).map_err(store_load_err)?;
        let mut imported = 0usize;
        let mut existing = 0usize;
        let mut skipped_ids: Vec<String> = Vec::new();
        for item in req.projects {
            if store.projects.iter().any(|p| p.id == item.id) {
                existing += 1;
                continue;
            }
            if store.projects.len() >= MAX_PROJECTS {
                skipped_ids.push(item.id);
                continue;
            }
            let mut entry = item;
            if entry.version == 0 {
                entry.version = 1;
            }
            if store.projects.iter().any(|p| p.name == entry.name) {
                entry.name = format!("{} (迁移)", entry.name);
            }
            store.projects.push(entry);
            imported += 1;
        }
        if imported > 0 {
            store.projects.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
            write_store_unlocked(&path, &store).map_err(|e| {
                err_resp(StatusCode::INTERNAL_SERVER_ERROR, "IO_ERROR", e, json!({}))
            })?;
        }
        let skipped_capacity = skipped_ids.len();
        Ok(Json(json!({
            "ok": skipped_capacity == 0,
            "complete": skipped_capacity == 0,
            "imported": imported,
            "existing": existing,
            "skippedCapacity": skipped_capacity,
            "skippedIds": skipped_ids,
            "projects": store.projects,
            "limit": MAX_PROJECTS
        })))
    })
    .await
    .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, "TASK_JOIN", e.to_string(), json!({})))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    static ENV_TEST_GUARD: StdMutex<()> = StdMutex::new(());

    #[tokio::test]
    async fn projects_store_blocks_silent_overwrite_preserves_entries_and_enforces_404_and_versions() {
        let _eg = ENV_TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("velopwl_proj_test_{}.json", now_ms()));
        std::env::set_var("VELOPWL_PROJECTS_PATH", &tmp);

        let r1 = api_projects_save(Json(SaveProjectReq {
            id: None,
            name: "audit-same-name".into(),
            circuit: json!({"meta": {"name": "audit-same-name"}, "tag": "buck"}),
            overwrite: false,
            expected_version: None,
        }))
        .await
        .expect("first save ok");
        let id1 = r1.0["project"]["id"].as_str().unwrap().to_string();
        assert_eq!(r1.0["project"]["version"], 1);

        // Same name without overwrite MUST return 409 Conflict
        let dup = api_projects_save(Json(SaveProjectReq {
            id: None,
            name: "audit-same-name".into(),
            circuit: json!({"meta": {"name": "audit-same-name"}, "tag": "boost"}),
            overwrite: false,
            expected_version: None,
        }))
        .await;
        assert!(matches!(dup, Err((StatusCode::CONFLICT, _))));

        // Optimistic lock mismatch MUST return 409 VERSION_CONFLICT
        let stale = api_projects_save(Json(SaveProjectReq {
            id: Some(id1.clone()),
            name: "audit-same-name".into(),
            circuit: json!({"meta": {"name": "audit-same-name"}, "tag": "stale"}),
            overwrite: false,
            expected_version: Some(99),
        }))
        .await;
        assert!(matches!(stale, Err((StatusCode::CONFLICT, _))));

        // DELETE nonexistent ID MUST return 404 Not Found (#20)
        let del_missing = api_projects_delete(AxumPath("nonexistent_id".into())).await;
        assert!(matches!(del_missing, Err((StatusCode::NOT_FOUND, _))));

        // Concurrent saves across threads (and lockfile) must lose ZERO entries (#21)
        let mut handles = Vec::new();
        for i in 0..16 {
            handles.push(tokio::spawn(async move {
                let _ = api_projects_save(Json(SaveProjectReq {
                    id: None,
                    name: format!("concurrent-{i}"),
                    circuit: json!({"meta": {"name": format!("concurrent-{i}")}}),
                    overwrite: false,
                    expected_version: None,
                }))
                .await
                .expect("concurrent save ok");
            }));
        }
        for h in handles {
            h.await.unwrap();
        }
        let list = api_projects_list().await.unwrap();
        assert_eq!(list.0["projects"].as_array().unwrap().len(), 17);

        let _ = std::fs::remove_file(&tmp);
        std::env::remove_var("VELOPWL_PROJECTS_PATH");
    }
}
