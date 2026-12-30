//! Persistent disk-backed user project library (`%LOCALAPPDATA%\VeloPWL\projects.json`).
//!
//! Solves two audit issues simultaneously:
//! 1. Cross-port persistence: launching a second desktop instance on a fallback random port
//!    reads the exact same project library instead of seeing an empty port-scoped `localStorage`.
//! 2. Safe ID-based updates & zero silent data loss:
//!    - Updating an existing project locates it by stable `id`.
//!    - Creating a new project with a duplicate name returns `409 Conflict` unless `overwrite: true`
//!      is explicitly confirmed by the user.
//!    - Never silently truncates/evicts older saved projects (capacity 200 with explicit error).

use axum::extract::Path as AxumPath;
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_PROJECTS: usize = 200;

static ID_SEQ: AtomicU64 = AtomicU64::new(1);
static FILE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedProjectRecord {
    pub id: String,
    pub name: String,
    pub updated_at: u64,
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
    format!("proj_{}_{}", now_ms(), seq)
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

fn load_store_unlocked(path: &PathBuf) -> Result<ProjectStoreFile, String> {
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

fn write_store_unlocked(path: &PathBuf, store: &ProjectStoreFile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create dir failed: {e}"))?;
    }
    let text = serde_json::to_string_pretty(store).map_err(|e| format!("serialize failed: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("write temp failed: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("commit projects store failed: {e}"))?;
    Ok(())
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
    let _g = FILE_LOCK.lock().unwrap();
    let path = projects_store_path();
    let store = load_store_unlocked(&path).map_err(store_load_err)?;
    Ok(Json(json!({
        "projects": store.projects,
        "limit": MAX_PROJECTS,
        "storePath": path.display().to_string()
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProjectReq {
    pub id: Option<String>,
    pub name: String,
    pub circuit: Value,
    #[serde(default)]
    pub overwrite: bool,
}

pub async fn api_projects_save(Json(req): Json<SaveProjectReq>) -> Result<Json<Value>, ApiErr> {
    let _g = FILE_LOCK.lock().unwrap();
    let path = projects_store_path();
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
        let replaced = SavedProjectRecord {
            id: existing_id,
            name: final_name,
            updated_at: now,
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
    let _g = FILE_LOCK.lock().unwrap();
    let path = projects_store_path();
    let mut store = load_store_unlocked(&path).map_err(store_load_err)?;
    let before = store.projects.len();
    store.projects.retain(|p| p.id != id);
    if store.projects.len() != before {
        write_store_unlocked(&path, &store)
            .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, "IO_ERROR", e, json!({})))?;
    }
    Ok(Json(json!({
        "ok": true,
        "removed": store.projects.len() != before,
        "projects": store.projects,
        "limit": MAX_PROJECTS
    })))
}

#[derive(Deserialize)]
pub struct MigrateProjectsReq {
    pub projects: Vec<SavedProjectRecord>,
}

/// Lossless one-time migration from legacy port-scoped `localStorage` (`velopwl.projects.v1`).
pub async fn api_projects_migrate(Json(req): Json<MigrateProjectsReq>) -> Result<Json<Value>, ApiErr> {
    let _g = FILE_LOCK.lock().unwrap();
    let path = projects_store_path();
    let mut store = load_store_unlocked(&path).map_err(store_load_err)?;
    let mut imported = 0usize;
    for item in req.projects {
        if store.projects.len() >= MAX_PROJECTS {
            break;
        }
        if store.projects.iter().any(|p| p.id == item.id) {
            continue;
        }
        let mut entry = item;
        if store.projects.iter().any(|p| p.name == entry.name) {
            entry.name = format!("{} (迁移)", entry.name);
        }
        store.projects.push(entry);
        imported += 1;
    }
    if imported > 0 {
        store.projects.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        write_store_unlocked(&path, &store)
            .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, "IO_ERROR", e, json!({})))?;
    }
    Ok(Json(json!({
        "ok": true,
        "imported": imported,
        "projects": store.projects,
        "limit": MAX_PROJECTS
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn projects_store_blocks_silent_overwrite_and_preserves_all_entries() {
        let tmp = std::env::temp_dir().join(format!("velopwl_proj_test_{}.json", now_ms()));
        std::env::set_var("VELOPWL_PROJECTS_PATH", &tmp);

        let r1 = api_projects_save(Json(SaveProjectReq {
            id: None,
            name: "audit-same-name".into(),
            circuit: json!({"meta": {"name": "audit-same-name"}, "tag": "buck"}),
            overwrite: false,
        }))
        .await
        .expect("first save ok");
        let id1 = r1.0["project"]["id"].as_str().unwrap().to_string();

        // Same name without overwrite MUST return 409 Conflict (never silently overwrite!)
        let dup = api_projects_save(Json(SaveProjectReq {
            id: None,
            name: "audit-same-name".into(),
            circuit: json!({"meta": {"name": "audit-same-name"}, "tag": "boost"}),
            overwrite: false,
        }))
        .await;
        assert!(matches!(dup, Err((StatusCode::CONFLICT, _))));

        // Creating 35 distinct projects must keep ALL 35 (no silent 30-item eviction!)
        for i in 0..34 {
            let _ = api_projects_save(Json(SaveProjectReq {
                id: None,
                name: format!("proj-{i}"),
                circuit: json!({"meta": {"name": format!("proj-{i}")}}),
                overwrite: false,
            }))
            .await
            .expect("save ok");
        }
        let list = api_projects_list().await.expect("list ok");
        let arr = list.0["projects"].as_array().unwrap();
        assert_eq!(arr.len(), 35, "all 35 projects must be retained");
        assert!(
            arr.iter()
                .any(|p| p["id"] == id1 && p["circuit"]["tag"] == "buck"),
            "first project must remain intact"
        );

        let missing = api_projects_save(Json(SaveProjectReq {
            id: Some("proj_does_not_exist".into()),
            name: "ghost".into(),
            circuit: json!({"meta": {"name": "ghost"}}),
            overwrite: false,
        }))
        .await;
        assert!(matches!(missing, Err((StatusCode::NOT_FOUND, _))));

        let r2 = api_projects_save(Json(SaveProjectReq {
            id: None,
            name: "rename-target".into(),
            circuit: json!({"meta": {"name": "rename-target"}, "tag": "keep-me-not"}),
            overwrite: false,
        }))
        .await
        .expect("second named project");
        let id2 = r2.0["project"]["id"].as_str().unwrap().to_string();
        let renamed = api_projects_save(Json(SaveProjectReq {
            id: Some(id1.clone()),
            name: "rename-target".into(),
            circuit: json!({"meta": {"name": "rename-target"}, "tag": "renamed"}),
            overwrite: true,
        }))
        .await
        .expect("rename overwrite");
        let names: Vec<String> = renamed.0["projects"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p["name"].as_str().map(|s| s.to_string()))
            .collect();
        assert_eq!(
            names.iter().filter(|n| *n == "rename-target").count(),
            1,
            "overwrite rename must not leave duplicate names"
        );
        assert!(
            !renamed.0["projects"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["id"] == id2),
            "overwritten namesake must be removed"
        );

        std::fs::write(&tmp, "{not-json").unwrap();
        let corrupt = api_projects_list().await;
        assert!(corrupt.is_err(), "corrupt store must not look empty");
        let raw_after = std::fs::read_to_string(&tmp).unwrap();
        assert_eq!(raw_after, "{not-json", "corrupt file must be preserved");

        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(tmp.with_extension("json.corrupt"));
        std::env::remove_var("VELOPWL_PROJECTS_PATH");
    }
}
