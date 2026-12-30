use serde_json::{json, Value};
use std::time::Duration;

async fn spawn_server() -> (String, String) {
    let app = velopwl_server::build_router(None);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    tokio::time::sleep(Duration::from_millis(30)).await;
    (format!("http://{addr}"), velopwl_server::local_api_token())
}

#[tokio::test]
async fn health_is_open_but_mutating_apis_require_token_and_loopback_host() {
    let (base, token) = spawn_server().await;
    let client = reqwest::Client::new();

    let health = client.get(format!("{base}/api/health")).send().await.unwrap();
    assert!(health.status().is_success());

    let denied = client
        .post(format!("{base}/api/projects"))
        .json(&json!({"name":"x","circuit":{}}))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), reqwest::StatusCode::UNAUTHORIZED);

    let allowed = client
        .get(format!("{base}/api/projects"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap();
    assert!(
        allowed.status().is_success() || allowed.status() == reqwest::StatusCode::INTERNAL_SERVER_ERROR,
        "token should pass auth, got {}",
        allowed.status()
    );

    let bad_host = client
        .get(format!("{base}/api/health"))
        .header("Host", "evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(bad_host.status(), reqwest::StatusCode::FORBIDDEN);

    let bad_origin = client
        .get(format!("{base}/api/llm/status"))
        .header("Authorization", format!("Bearer {token}"))
        .header("Origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(bad_origin.status(), reqwest::StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn import_path_is_rejected_and_transient_validates_before_solve() {
    let (base, token) = spawn_server().await;
    let client = reqwest::Client::new();

    let import = client
        .post(format!("{base}/api/import"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&json!({"mode":"spice","path":"/etc/passwd"}))
        .send()
        .await
        .unwrap();
    assert_eq!(import.status(), reqwest::StatusCode::BAD_REQUEST);
    let body: Value = import.json().await.unwrap();
    let err = body["error"].as_str().unwrap_or("");
    assert!(err.contains("path imports are disabled"), "{err}");

    let invalid = json!({
        "circuit": {
            "schemaVersion": "0.1.0",
            "meta": { "name": "broken" },
            "ground": "gnd",
            "nodes": ["gnd"],
            "signals": [],
            "parameters": {},
            "elements": [],
            "analyses": []
        }
    });
    let tr = client
        .post(format!("{base}/api/transient"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&invalid)
        .send()
        .await
        .unwrap();
    assert!(tr.status().is_success());
    let out: Value = tr.json().await.unwrap();
    assert_eq!(out["converged"], false);
    assert!(out["diagnostics"]
        .as_array()
        .map(|a| !a.is_empty())
        .unwrap_or(false));
}

#[tokio::test]
async fn cors_preflight_rejects_foreign_origin() {
    let (base, _) = spawn_server().await;
    let client = reqwest::Client::new();
    let resp = client
        .request(reqwest::Method::OPTIONS, format!("{base}/api/projects"))
        .header("Origin", "https://evil.example")
        .header("Access-Control-Request-Method", "POST")
        .send()
        .await
        .unwrap();
    let allow = resp
        .headers()
        .get("access-control-allow-origin")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert_ne!(allow, "*");
    assert_ne!(allow, "https://evil.example");
}

#[tokio::test]
async fn v050_ac_bounds_empty_spice_and_scope_session_isolation() {
    let (base, token) = spawn_server().await;
    let client = reqwest::Client::new();

    // #16: /api/ac must reject pointsPerDecade=0 and inverted fStart >= fStop with 400
    let minimal_buck = json!({
        "schemaVersion": "0.1.0",
        "nodes": ["gnd", "vin", "sw", "vout"],
        "ground": "gnd",
        "elements": [
            {"id": "V1", "kind": "vsource", "p": "vin", "n": "gnd", "waveform": {"type": "dc", "value": 12.0}},
            {"id": "S1", "kind": "pwl_switch", "p": "vin", "n": "sw",
             "on": {"r": 0.02}, "off": {"r": 1e7},
             "control": {"type": "clock", "freq": 200000.0, "duty": 0.42, "phaseDeg": 0.0}},
            {"id": "D1", "kind": "diode", "anode": "gnd", "cathode": "sw", "vf": 0.4, "ron": 0.02, "roff": 1e7},
            {"id": "L1", "kind": "inductor", "p": "sw", "n": "vout", "l": 47e-6},
            {"id": "C1", "kind": "capacitor", "p": "vout", "n": "gnd", "c": 220e-6},
            {"id": "R1", "kind": "resistor", "p": "vout", "n": "gnd", "r": 2.5}
        ],
        "analyses": [{"id": "tran", "kind": "transient", "tEnd": 1e-4}]
    });

    let bad_ppd = client
        .post(format!("{base}/api/ac"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&json!({"circuit": minimal_buck, "pointsPerDecade": 0}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_ppd.status(), reqwest::StatusCode::BAD_REQUEST);

    let bad_span = client
        .post(format!("{base}/api/ac"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&json!({"circuit": minimal_buck, "fStart": 50000.0, "fStop": 100.0}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_span.status(), reqwest::StatusCode::BAD_REQUEST);

    // #20: Empty SPICE import must return 400
    let empty_spice = client
        .post(format!("{base}/api/import"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&json!({"mode": "spice", "text": "   \n  "}))
        .send()
        .await
        .unwrap();
    assert_eq!(empty_spice.status(), reqwest::StatusCode::BAD_REQUEST);

    // #24: Scope snapshots must be isolated by ?session=<sid>
    let _ = client
        .post(format!("{base}/api/scope/snapshot?session=tab_alpha"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&json!({"title": "Alpha Buck", "vout": 5.0}))
        .send()
        .await
        .unwrap();
    let _ = client
        .post(format!("{base}/api/scope/snapshot?session=tab_beta"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&json!({"title": "Beta Boost", "vout": 24.0}))
        .send()
        .await
        .unwrap();

    let got_a: Value = client
        .get(format!("{base}/api/scope/snapshot?session=tab_alpha"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let got_b: Value = client
        .get(format!("{base}/api/scope/snapshot?session=tab_beta"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(got_a["snapshot"]["title"], "Alpha Buck");
    assert_eq!(got_b["snapshot"]["title"], "Beta Boost");
}
