use super::*;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

const VALID_REQUEST: &str = include_str!("../tests/fixtures/optimize_valid.json");
const INVALID_TRIM_REQUEST: &str = include_str!("../tests/fixtures/optimize_invalid_trim.json");
const MULTISHEET_OVERSIZED_REQUEST: &str =
    include_str!("../tests/fixtures/multisheet_oversized.json");
const MULTISHEET_QTY_LIMIT_REQUEST: &str =
    include_str!("../tests/fixtures/multisheet_qty_limit.json");

fn app_for_test() -> Router {
    let config = AppConfig::from_env();
    build_app(config)
}

fn app_with_config(config: AppConfig) -> Router {
    build_app(config)
}

async fn post_json(app: &Router, uri: &str, body: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    (status, json)
}

async fn post_json_owned(app: Router, uri: &'static str, body: String) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    (status, json)
}

async fn get_json(app: &Router, uri: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("GET")
        .uri(uri)
        .body(Body::empty())
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    (status, json)
}

async fn get_text(app: &Router, uri: &str) -> (StatusCode, String) {
    let request = Request::builder()
        .method("GET")
        .uri(uri)
        .body(Body::empty())
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    (status, text)
}

fn strip_time(mut value: Value) -> Value {
    if let Some(summary) = value.get_mut("summary") {
        if let Some(obj) = summary.as_object_mut() {
            obj.remove("time_ms");
        }
    }
    value
}

fn fmt_mm(value: f64) -> String {
    format!("{:.3}", value)
}

fn placement_rect_snippet(placement: &Value) -> Option<String> {
    let x = placement.get("x_mm")?.as_f64()?;
    let y = placement.get("y_mm")?.as_f64()?;
    let w = placement.get("width_mm")?.as_f64()?;
    let h = placement.get("height_mm")?.as_f64()?;
    Some(format!(
        "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#cfe8ff\"",
        fmt_mm(x),
        fmt_mm(y),
        fmt_mm(w),
        fmt_mm(h)
    ))
}

fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\"', "&quot;")
        .replace('\'', "&apos;")
}

fn placement_text_snippet(placement: &Value, item_id: &str) -> Option<String> {
    let x = placement.get("x_mm")?.as_f64()? + 2.0;
    let y = placement.get("y_mm")?.as_f64()? + 12.0;
    Some(format!(
        "<text x=\"{}\" y=\"{}\" font-size=\"10\" fill=\"#1f4a6d\">{}</text>",
        fmt_mm(x),
        fmt_mm(y),
        escape_xml(item_id)
    ))
}

#[tokio::test]
async fn optimize_returns_svg() {
    let app = app_for_test();
    let parsed: Result<OptimizeRequest, _> = serde_json::from_str(VALID_REQUEST);
    assert!(
        parsed.is_ok(),
        "fixture does not deserialize: {}",
        parsed.err().unwrap()
    );
    let (status, json) = post_json(&app, "/v1/optimize", VALID_REQUEST).await;

    assert_eq!(
        status,
        StatusCode::OK,
        "unexpected status: {status}, body: {json}"
    );
    assert_eq!(json.get("status").and_then(Value::as_str), Some("ok"));
    assert!(json
        .pointer("/summary/restarts_requested")
        .and_then(Value::as_u64)
        .is_some());
    assert!(json
        .get("solutions")
        .and_then(Value::as_array)
        .map(|items| !items.is_empty())
        .unwrap_or(false));
    let svg = json
        .pointer("/artifacts/svg")
        .and_then(Value::as_str)
        .unwrap_or("");
    assert!(svg.contains("<svg"));
    assert!(svg.contains("</svg>"));

    let mut placement_checks = 0;
    let mut text_checks = 0;
    if let Some(solutions) = json.get("solutions").and_then(Value::as_array) {
        for solution in solutions {
            if let Some(placements) = solution.get("placements").and_then(Value::as_array) {
                for placement in placements {
                    if let Some(snippet) = placement_rect_snippet(placement) {
                        placement_checks += 1;
                        assert!(
                            svg.contains(&snippet),
                            "svg missing placement rect: {snippet}"
                        );
                    }
                    if let Some(item_id) = placement.get("item_id").and_then(Value::as_str) {
                        if let Some(text_snippet) = placement_text_snippet(placement, item_id) {
                            text_checks += 1;
                            assert!(
                                svg.contains(&text_snippet),
                                "svg missing placement text: {text_snippet}"
                            );
                        }
                    }
                }
            }
        }
    }
    assert!(placement_checks > 0, "no placements found for svg check");
    assert!(text_checks > 0, "no placement labels found for svg check");
}

#[tokio::test]
async fn optimize_without_svg_omits_artifact_svg() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("include_svg".to_string(), Value::Bool(false));
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "unexpected status/body: {json}");
    assert_eq!(json.get("status").and_then(Value::as_str), Some("ok"));
    assert!(
        json.pointer("/artifacts/svg").is_none(),
        "expected artifacts.svg to be omitted when include_svg=false, body: {json}"
    );
}

#[tokio::test]
async fn optimize_exposes_candidate_selection_telemetry() {
    let app = app_for_test();
    let (status, json) = post_json(&app, "/v1/optimize", VALID_REQUEST).await;
    assert_eq!(status, StatusCode::OK, "unexpected status/body: {json}");
    let selection = json
        .pointer("/summary/candidate_selection")
        .cloned()
        .unwrap_or(Value::Null);
    assert!(selection.is_object(), "missing candidate_selection: {json}");
    let total = selection
        .get("candidates_total")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let valid = selection
        .get("candidates_valid")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let invalid = selection
        .get("candidates_invalid_fitness")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    assert_eq!(
        total,
        valid + invalid,
        "inconsistent candidate counters: {selection}"
    );
    assert!(
        selection
            .get("top_k_requested")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            >= 1,
        "top_k_requested must be >=1: {selection}"
    );
}

#[tokio::test]
async fn optimize_reproducible_seed() {
    let app = app_for_test();
    let (_, first) = post_json(&app, "/v1/optimize", VALID_REQUEST).await;
    let (_, second) = post_json(&app, "/v1/optimize", VALID_REQUEST).await;
    assert_eq!(
        first.pointer("/summary/used_seed").and_then(Value::as_u64),
        Some(12345)
    );
    assert_eq!(strip_time(first), strip_time(second));
}

#[tokio::test]
async fn optimize_auto_seed_changes_per_request() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.remove("seed");
    }
    let body = serde_json::to_string(&json).unwrap();

    let (_, first) = post_json(&app, "/v1/optimize", &body).await;
    tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    let (_, second) = post_json(&app, "/v1/optimize", &body).await;

    let first_seed = first.pointer("/summary/used_seed").and_then(Value::as_u64);
    let second_seed = second.pointer("/summary/used_seed").and_then(Value::as_u64);
    assert!(first_seed.is_some(), "missing used_seed in first response");
    assert!(
        second_seed.is_some(),
        "missing used_seed in second response"
    );
    assert_ne!(
        first_seed, second_seed,
        "auto seed should change per request"
    );
}

#[tokio::test]
async fn optimize_portfolio_returns_telemetry() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("include_svg".to_string(), Value::Bool(false));
        params.insert(
            "portfolio".to_string(),
            serde_json::json!({
                "enabled": true,
                "deadline_ms": 1200,
                "candidate_count": 3
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    let portfolio = json
        .pointer("/summary/portfolio")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        portfolio.get("candidates_total").and_then(Value::as_u64),
        Some(3)
    );
    assert!(
        portfolio
            .get("candidates_completed")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            >= 1
    );
    assert!(
        portfolio
            .get("winner_strategy")
            .and_then(Value::as_str)
            .map(|s| !s.is_empty())
            .unwrap_or(false),
        "expected non-empty winner_strategy, body: {json}"
    );
}

#[tokio::test]
async fn optimize_portfolio_supports_multisheet_oversized() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(MULTISHEET_OVERSIZED_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("include_svg".to_string(), Value::Bool(false));
        params.insert(
            "portfolio".to_string(),
            serde_json::json!({
                "enabled": true,
                "deadline_ms": 6000,
                "candidate_count": 2
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert!(
        json.pointer("/summary/portfolio").is_some(),
        "expected summary.portfolio, body: {json}"
    );
    let oversized = json
        .get("unplaced_items")
        .and_then(Value::as_array)
        .map(|items| {
            items.iter().any(|item| {
                item.get("reason")
                    .and_then(Value::as_str)
                    .map(|reason| reason == "oversized")
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false);
    assert!(
        oversized,
        "expected oversized items in unplaced_items, body: {json}"
    );
}

#[tokio::test]
async fn optimize_beam_returns_telemetry() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("include_svg".to_string(), Value::Bool(false));
        params.insert(
            "beam".to_string(),
            serde_json::json!({
                "enabled": true,
                "deadline_ms": 2000,
                "beam_width": 2,
                "beam_depth": 2,
                "branch_factor": 2
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize/beam", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    let beam = json
        .pointer("/summary/beam")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    assert_eq!(beam.get("beam_width").and_then(Value::as_u64), Some(2));
    assert_eq!(beam.get("beam_depth").and_then(Value::as_u64), Some(2));
    assert_eq!(beam.get("branch_factor").and_then(Value::as_u64), Some(2));
    assert!(
        beam.get("winner_seed")
            .and_then(Value::as_u64)
            .map(|s| s > 0)
            .unwrap_or(false),
        "expected winner_seed in beam telemetry, body: {json}"
    );
}

#[tokio::test]
async fn optimize_beam_supports_multisheet_oversized() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(MULTISHEET_OVERSIZED_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("include_svg".to_string(), Value::Bool(false));
        params.insert("time_limit_ms".to_string(), Value::from(5000));
        params.insert("restarts".to_string(), Value::from(2));
        params.insert(
            "beam".to_string(),
            serde_json::json!({
                "deadline_ms": 5000,
                "beam_width": 2,
                "beam_depth": 2,
                "branch_factor": 2
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize/beam", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert!(
        json.pointer("/summary/beam").is_some(),
        "expected summary.beam, body: {json}"
    );
    let oversized = json
        .get("unplaced_items")
        .and_then(Value::as_array)
        .map(|items| {
            items.iter().any(|item| {
                item.get("reason")
                    .and_then(Value::as_str)
                    .map(|reason| reason == "oversized")
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false);
    assert!(
        oversized,
        "expected oversized items in unplaced_items, body: {json}"
    );
}

#[tokio::test]
async fn optimize_alns_returns_telemetry() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("include_svg".to_string(), Value::Bool(false));
        params.insert(
            "alns".to_string(),
            serde_json::json!({
                "enabled": true,
                "deadline_ms": 2000,
                "iterations": 12,
                "segment_size": 4,
                "temperature_start": 1.0,
                "temperature_end": 0.2,
                "reaction_factor": 0.3
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize/alns", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    let alns = json
        .pointer("/summary/alns")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        alns.get("iterations_requested").and_then(Value::as_u64),
        Some(12)
    );
    assert_eq!(alns.get("segment_size").and_then(Value::as_u64), Some(4));
    assert!(
        alns.get("operators")
            .and_then(Value::as_array)
            .map(|ops| !ops.is_empty())
            .unwrap_or(false),
        "expected non-empty operators telemetry, body: {json}"
    );
}

#[tokio::test]
async fn optimize_alns_supports_multisheet_oversized() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(MULTISHEET_OVERSIZED_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("include_svg".to_string(), Value::Bool(false));
        params.insert("time_limit_ms".to_string(), Value::from(10000));
        params.insert("restarts".to_string(), Value::from(2));
        params.insert(
            "alns".to_string(),
            serde_json::json!({
                "deadline_ms": 10000,
                "iterations": 4,
                "segment_size": 2
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize/alns", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert!(
        json.pointer("/summary/alns").is_some(),
        "expected summary.alns, body: {json}"
    );
    let oversized = json
        .get("unplaced_items")
        .and_then(Value::as_array)
        .map(|items| {
            items.iter().any(|item| {
                item.get("reason")
                    .and_then(Value::as_str)
                    .map(|reason| reason == "oversized")
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false);
    assert!(
        oversized,
        "expected oversized items in unplaced_items, body: {json}"
    );
}

#[tokio::test]
async fn optimize_multisheet_restarts_4_returns_best_partial_on_timeout() {
    // V55/H1: when every GA restart slice times out, the synchronous FFD
    // heuristic seed guarantees a valid partial layout is returned (200 +
    // timeout_reason) instead of a 408. Previously this exercised the
    // timeout-rescue path; the heuristic seed now supersedes it, so the result
    // can come back with zero completed GA restarts but still a usable layout.
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(MULTISHEET_OVERSIZED_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("include_svg".to_string(), Value::Bool(false));
        params.insert("time_limit_ms".to_string(), Value::from(2400));
        params.insert("restarts".to_string(), Value::from(4));
        params.insert("seed".to_string(), Value::from(12345));
        params.remove("portfolio");
        params.remove("beam");
        params.remove("alns");
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    // H1 contract: always a 200 with a usable layout, regardless of whether the
    // GA converged or every slice timed out. Whether timeout_reason is set is
    // machine-speed dependent (this fixture is small enough that the GA may
    // finish on fast hardware), so we do NOT assert a specific timeout marker.
    assert_eq!(status, StatusCode::OK, "body: {json}");
    let solutions = json
        .pointer("/solutions")
        .and_then(Value::as_array)
        .map(|s| s.len())
        .unwrap_or(0);
    assert!(
        solutions >= 1,
        "expected a usable layout (heuristic seed guarantees one), body: {json}"
    );
}

#[tokio::test]
async fn optimize_multisheet_restarts_4_no_longer_returns_408() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(MULTISHEET_OVERSIZED_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("include_svg".to_string(), Value::Bool(false));
        params.insert("time_limit_ms".to_string(), Value::from(2000));
        params.insert("restarts".to_string(), Value::from(4));
        params.insert("seed".to_string(), Value::from(12345));
        params.remove("portfolio");
        params.remove("beam");
        params.remove("alns");
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
}

#[tokio::test]
async fn optimize_engine_heuristic_skips_ga_and_returns_layout() {
    // V58/H5: engine=heuristic must return a valid layout with ZERO GA restarts
    // (the multi-variant FFD seed is the answer) and no timeout_reason.
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(MULTISHEET_OVERSIZED_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("include_svg".to_string(), Value::Bool(false));
        params.insert("engine".to_string(), Value::from("heuristic"));
        params.insert("time_limit_ms".to_string(), Value::from(5000));
        params.insert("restarts".to_string(), Value::from(8));
        params.remove("portfolio");
        params.remove("beam");
        params.remove("alns");
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(
        json.pointer("/summary/restarts_used")
            .and_then(Value::as_u64),
        Some(0),
        "engine=heuristic must not run any GA restart, body: {json}"
    );
    assert!(
        json.pointer("/summary/timeout_reason").is_none()
            || json.pointer("/summary/timeout_reason") == Some(&Value::Null),
        "engine=heuristic should not report a timeout, body: {json}"
    );
    let solutions = json
        .pointer("/solutions")
        .and_then(Value::as_array)
        .map(|s| s.len())
        .unwrap_or(0);
    assert!(solutions >= 1, "expected a layout, body: {json}");
}

#[tokio::test]
async fn optimize_consolidate_never_regresses_and_preserves_parts() {
    // V59: sheet consolidation is a pure post-process. With it enabled the sheet
    // count must never exceed the un-consolidated baseline, the placed-part set
    // must be identical (consolidation only re-arranges, never drops parts), and
    // the telemetry must be self-consistent (saved == before - after).
    async fn run_heuristic(consolidate: bool) -> Value {
        let app = app_for_test();
        let mut json: Value = serde_json::from_str(MULTISHEET_OVERSIZED_REQUEST).unwrap();
        if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
            params.insert("include_svg".to_string(), Value::Bool(false));
            params.insert("engine".to_string(), Value::from("heuristic"));
            params.insert("time_limit_ms".to_string(), Value::from(5000));
            params.remove("portfolio");
            params.remove("beam");
            params.remove("alns");
            if consolidate {
                params.insert(
                    "consolidate".to_string(),
                    serde_json::json!({ "enabled": true, "max_window": 4 }),
                );
            }
        }
        let body = serde_json::to_string(&json).unwrap();
        let (status, resp) = post_json(&app, "/v1/optimize", &body).await;
        assert_eq!(status, StatusCode::OK, "body: {resp}");
        resp
    }

    let base = run_heuristic(false).await;
    let cons = run_heuristic(true).await;

    let base_sheets = base
        .pointer("/summary/used_stock_count")
        .and_then(Value::as_u64)
        .unwrap();
    let cons_sheets = cons
        .pointer("/summary/used_stock_count")
        .and_then(Value::as_u64)
        .unwrap();
    assert!(
        cons_sheets <= base_sheets,
        "consolidation must never use more sheets ({cons_sheets} > {base_sheets})"
    );

    let base_unplaced = base
        .pointer("/unplaced_items")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    let cons_unplaced = cons
        .pointer("/unplaced_items")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    assert_eq!(
        base_unplaced, cons_unplaced,
        "consolidation must not change the number of unplaced items"
    );

    // Telemetry must be present and self-consistent.
    let tel = cons
        .pointer("/summary/consolidate")
        .expect("consolidate telemetry should be present when enabled");
    let before = tel
        .pointer("/sheets_before")
        .and_then(Value::as_u64)
        .unwrap();
    let after = tel
        .pointer("/sheets_after")
        .and_then(Value::as_u64)
        .unwrap();
    let saved = tel
        .pointer("/sheets_saved")
        .and_then(Value::as_u64)
        .unwrap();
    assert_eq!(
        before.saturating_sub(after),
        saved,
        "saved == before - after"
    );
    assert_eq!(after, cons_sheets, "telemetry sheets_after matches summary");
}

#[tokio::test]
async fn optimize_lns_never_regresses_and_preserves_parts() {
    // V61: the anytime-LNS polish is monotone in sheet count (a window repack
    // never produces more sheets than it consumed) and must not drop any parts.
    async fn run_heuristic(lns: bool) -> Value {
        let app = app_for_test();
        let mut json: Value = serde_json::from_str(MULTISHEET_OVERSIZED_REQUEST).unwrap();
        if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
            params.insert("include_svg".to_string(), Value::Bool(false));
            params.insert("engine".to_string(), Value::from("heuristic"));
            params.insert("time_limit_ms".to_string(), Value::from(3000));
            params.remove("portfolio");
            params.remove("beam");
            params.remove("alns");
            if lns {
                params.insert(
                    "lns".to_string(),
                    serde_json::json!({ "enabled": true, "max_window": 4, "max_iters": 300 }),
                );
            }
        }
        let body = serde_json::to_string(&json).unwrap();
        let (status, resp) = post_json(&app, "/v1/optimize", &body).await;
        assert_eq!(status, StatusCode::OK, "body: {resp}");
        resp
    }

    let base = run_heuristic(false).await;
    let polished = run_heuristic(true).await;

    let base_sheets = base
        .pointer("/summary/used_stock_count")
        .and_then(Value::as_u64)
        .unwrap();
    let lns_sheets = polished
        .pointer("/summary/used_stock_count")
        .and_then(Value::as_u64)
        .unwrap();
    assert!(
        lns_sheets <= base_sheets,
        "LNS must never use more sheets ({lns_sheets} > {base_sheets})"
    );

    let base_unplaced = base
        .pointer("/unplaced_items")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    let lns_unplaced = polished
        .pointer("/unplaced_items")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    assert_eq!(
        base_unplaced, lns_unplaced,
        "LNS must not change the number of unplaced items"
    );
}

#[tokio::test]
async fn cut_quality_profile_expands_and_never_regresses() {
    // V62: the high-level cut_quality profile drives the same post-processors
    // through the full request path. Assert: balanced/max attach consolidation
    // telemetry (so the profile actually expanded), max never uses more sheets
    // than balanced, the part/unplaced set is preserved, and engine=ga ignores
    // the profile entirely.
    async fn run(profile: Option<&str>, engine: &str) -> Value {
        let app = app_for_test();
        let mut json: Value = serde_json::from_str(MULTISHEET_OVERSIZED_REQUEST).unwrap();
        if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
            params.insert("include_svg".to_string(), Value::Bool(false));
            params.insert("engine".to_string(), Value::from(engine));
            params.insert("time_limit_ms".to_string(), Value::from(5000));
            params.remove("portfolio");
            params.remove("beam");
            params.remove("alns");
            if let Some(p) = profile {
                params.insert("cut_quality".to_string(), Value::from(p));
            }
        }
        let body = serde_json::to_string(&json).unwrap();
        let (status, resp) = post_json(&app, "/v1/optimize", &body).await;
        assert_eq!(status, StatusCode::OK, "body: {resp}");
        resp
    }

    let sheets = |v: &Value| {
        v.pointer("/summary/used_stock_count")
            .and_then(Value::as_u64)
            .unwrap()
    };
    let unplaced = |v: &Value| {
        v.pointer("/unplaced_items")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0)
    };

    let fast = run(Some("fast"), "heuristic").await;
    let balanced = run(Some("balanced"), "heuristic").await;
    let max = run(Some("max"), "heuristic").await;

    // fast == floor only: no consolidation telemetry.
    assert!(
        fast.pointer("/summary/consolidate").is_none(),
        "fast profile must not run consolidation"
    );
    // balanced/max expand into consolidation => telemetry present.
    assert!(
        balanced.pointer("/summary/consolidate").is_some(),
        "balanced profile must run consolidation"
    );
    assert!(
        max.pointer("/summary/consolidate").is_some(),
        "max profile must run consolidation"
    );

    // Monotone quality ladder + never-regress: each deeper tier uses no more
    // sheets than the shallower one, and never more than the fast floor.
    assert!(balanced.is_object() && fast.is_object());
    assert!(
        sheets(&balanced) <= sheets(&fast),
        "balanced ({}) must not exceed fast floor ({})",
        sheets(&balanced),
        sheets(&fast)
    );
    assert!(
        sheets(&max) <= sheets(&balanced),
        "max ({}) must not exceed balanced ({})",
        sheets(&max),
        sheets(&balanced)
    );

    // Post-process never drops parts (unplaced set identical across tiers).
    assert_eq!(unplaced(&fast), unplaced(&balanced));
    assert_eq!(unplaced(&fast), unplaced(&max));

    // engine=ga ignores cut_quality: no consolidation telemetry is attached.
    let ga_max = run(Some("max"), "ga").await;
    assert!(
        ga_max.pointer("/summary/consolidate").is_none(),
        "cut_quality must not enable post-processors on the GA path"
    );
}

#[tokio::test]
async fn optimize_standard_includes_restart_policy_telemetry() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(MULTISHEET_OVERSIZED_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("include_svg".to_string(), Value::Bool(false));
        params.insert("time_limit_ms".to_string(), Value::from(2000));
        params.insert("restarts".to_string(), Value::from(4));
        params.insert("seed".to_string(), Value::from(12345));
        params.remove("portfolio");
        params.remove("beam");
        params.remove("alns");
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    let rp = json
        .pointer("/summary/restart_policy")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        rp.get("profile").and_then(Value::as_str),
        Some("balanced"),
        "expected default profile in restart_policy, body: {json}"
    );
    assert!(
        rp.get("planned_slices_ms")
            .and_then(Value::as_array)
            .map(|arr| !arr.is_empty())
            .unwrap_or(false),
        "expected non-empty planned_slices_ms, body: {json}"
    );
    assert!(
        rp.get("restarts_effective")
            .and_then(Value::as_u64)
            .map(|v| v >= 1)
            .unwrap_or(false),
        "expected restarts_effective >= 1, body: {json}"
    );
}

#[tokio::test]
async fn optimize_sla_profile_changes_effective_restart_plan() {
    let app = app_for_test();
    let mut base: Value = serde_json::from_str(MULTISHEET_OVERSIZED_REQUEST).unwrap();
    if let Some(params) = base.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("include_svg".to_string(), Value::Bool(false));
        params.insert("time_limit_ms".to_string(), Value::from(2000));
        params.insert("restarts".to_string(), Value::from(6));
        params.insert("seed".to_string(), Value::from(12345));
        params.remove("portfolio");
        params.remove("beam");
        params.remove("alns");
    }

    let mut fast = base.clone();
    if let Some(params) = fast.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("sla_profile".to_string(), Value::from("fast"));
    }
    let fast_body = serde_json::to_string(&fast).unwrap();
    let (status_fast, json_fast) = post_json(&app, "/v1/optimize", &fast_body).await;
    assert_eq!(status_fast, StatusCode::OK, "body: {json_fast}");

    let mut quality = base;
    if let Some(params) = quality.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("sla_profile".to_string(), Value::from("quality"));
    }
    let quality_body = serde_json::to_string(&quality).unwrap();
    let (status_quality, json_quality) = post_json(&app, "/v1/optimize", &quality_body).await;
    assert_eq!(status_quality, StatusCode::OK, "body: {json_quality}");

    assert_eq!(
        json_fast
            .pointer("/summary/restart_policy/profile")
            .and_then(Value::as_str),
        Some("fast")
    );
    assert_eq!(
        json_quality
            .pointer("/summary/restart_policy/profile")
            .and_then(Value::as_str),
        Some("quality")
    );

    let fast_effective = json_fast
        .pointer("/summary/restart_policy/restarts_effective")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let quality_effective = json_quality
        .pointer("/summary/restart_policy/restarts_effective")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    assert!(
        quality_effective >= fast_effective,
        "expected quality profile to allow >= fast restarts, fast={fast_effective}, quality={quality_effective}"
    );
}

#[tokio::test]
async fn optimize_layout_mode_default_guillotine() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.remove("layout_mode");
        params.insert("time_limit_ms".to_string(), Value::from(2000));
        params.insert("restarts".to_string(), Value::from(2));
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json.pointer("/summary/layout_mode").and_then(Value::as_str),
        Some("guillotine")
    );
}

#[tokio::test]
async fn optimize_vacuum_table_profile_clusters_homogeneous_parts() {
    let app = app_for_test();
    let body = serde_json::json!({
        "units": "mm",
        "stock": [
            { "id": "vacuum_2800x1050", "width_mm": 2800.0, "height_mm": 1050.0, "qty": 1 }
        ],
        "items": [
            {
                "id": "mdf",
                "width_mm": 600.0,
                "height_mm": 300.0,
                "qty": 11,
                "rotation": "allow_90",
                "pattern_direction": "none"
            }
        ],
        "params": {
            "kerf_mm": 80.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
            "objective": "min_waste",
            "layout_mode": "vacuum_table",
            "vacuum": { "direction": "optimal" },
            "include_svg": true,
            "time_limit_ms": 2000,
            "restarts": 10
        }
    })
    .to_string();

    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(
        json.pointer("/summary/layout_mode").and_then(Value::as_str),
        Some("vacuum_table")
    );
    assert_eq!(
        json.pointer("/summary/restarts_used")
            .and_then(Value::as_u64),
        Some(0)
    );
    assert!(json.pointer("/summary/restart_policy").is_none());
    assert_eq!(
        json.pointer("/summary/vacuum/chosen_direction")
            .and_then(Value::as_str),
        Some("height")
    );
    assert_eq!(
        json.pointer("/summary/vacuum/strategy")
            .and_then(Value::as_str),
        Some("width_first_nested")
    );
    assert_eq!(
        json.pointer("/summary/vacuum/placed_count")
            .and_then(Value::as_u64),
        Some(11)
    );
    assert!(
        json.pointer("/summary/vacuum/min_clearance_mm")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            >= 80.0
    );

    let placements = json
        .pointer("/solutions/0/placements")
        .and_then(Value::as_array)
        .expect("expected placements");
    assert_eq!(placements.len(), 11);
    assert!(placements
        .iter()
        .any(|placement| placement.get("rotated").and_then(Value::as_bool) == Some(true)));
    assert!(placements
        .iter()
        .any(|placement| placement.get("rotated").and_then(Value::as_bool) == Some(false)));

    let min_x = placements
        .iter()
        .filter_map(|p| p.get("x_mm").and_then(Value::as_f64))
        .fold(f64::INFINITY, f64::min);
    let min_y = placements
        .iter()
        .filter_map(|p| p.get("y_mm").and_then(Value::as_f64))
        .fold(f64::INFINITY, f64::min);
    let max_x = placements
        .iter()
        .filter_map(|p| Some(p.get("x_mm")?.as_f64()? + p.get("width_mm")?.as_f64()?))
        .fold(f64::NEG_INFINITY, f64::max);
    let max_y = placements
        .iter()
        .filter_map(|p| Some(p.get("y_mm")?.as_f64()? + p.get("height_mm")?.as_f64()?))
        .fold(f64::NEG_INFINITY, f64::max);
    assert!((min_x - 0.0).abs() < 0.001, "min_x={min_x}");
    assert!((min_y - 0.0).abs() < 0.001, "min_y={min_y}");
    assert!(
        max_x <= 2640.001,
        "expected left-clustered bbox, max_x={max_x}"
    );
    assert!(
        max_y <= 980.001,
        "expected top-clustered bbox, max_y={max_y}"
    );
    assert_eq!(
        json.pointer("/summary/vacuum/used_bbox/x_mm")
            .and_then(Value::as_f64),
        Some(0.0)
    );
    assert_eq!(
        json.pointer("/summary/vacuum/used_bbox/y_mm")
            .and_then(Value::as_f64),
        Some(0.0)
    );
    assert!(json
        .pointer("/artifacts/svg")
        .and_then(Value::as_str)
        .is_some_and(|svg| svg.contains("<svg")));
}

#[tokio::test]
async fn optimize_vacuum_auto_fills_table_width_before_consuming_more_film_length() {
    let app = app_for_test();
    let body = serde_json::json!({
        "units": "mm",
        "stock": [
            { "id": "vacuum_1050x2080", "width_mm": 1050.0, "height_mm": 2080.0, "qty": 1 }
        ],
        "items": [
            { "id": "a", "width_mm": 417.0, "height_mm": 717.0, "qty": 1, "rotation": "allow_90", "pattern_direction": "none" },
            { "id": "b", "width_mm": 417.0, "height_mm": 717.0, "qty": 1, "rotation": "allow_90", "pattern_direction": "none" },
            { "id": "c", "width_mm": 416.0, "height_mm": 716.0, "qty": 1, "rotation": "allow_90", "pattern_direction": "none" },
            { "id": "d", "width_mm": 415.0, "height_mm": 715.0, "qty": 1, "rotation": "allow_90", "pattern_direction": "none" }
        ],
        "params": {
            "kerf_mm": 80.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
            "objective": "min_waste",
            "layout_mode": "vacuum_table",
            "vacuum": { "direction": "optimal" },
            "include_svg": false
        }
    })
    .to_string();

    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(
        json.pointer("/summary/vacuum/chosen_direction")
            .and_then(Value::as_str),
        Some("width")
    );

    let bbox = json
        .pointer("/summary/vacuum/used_bbox")
        .expect("expected vacuum bbox");
    let width = bbox.get("width_mm").and_then(Value::as_f64).unwrap();
    let height = bbox.get("height_mm").and_then(Value::as_f64).unwrap();
    assert!(
        width >= 913.0 - 0.001,
        "expected two columns to fill table width, bbox={bbox}"
    );
    assert!(
        height <= 1514.0 + 0.001,
        "expected two compact rows to reduce consumed film length, bbox={bbox}"
    );

    let placements = json
        .pointer("/solutions/0/placements")
        .and_then(Value::as_array)
        .expect("expected placements");
    assert_eq!(placements.len(), 4);
    let distinct_x = placements
        .iter()
        .filter_map(|placement| placement.get("x_mm").and_then(Value::as_f64))
        .map(|value| value.round() as i64)
        .collect::<std::collections::BTreeSet<_>>();
    assert!(
        distinct_x.len() >= 2,
        "expected width-filling rows: {placements:?}"
    );
    let top_row = placements
        .iter()
        .filter(|placement| {
            placement
                .get("y_mm")
                .and_then(Value::as_f64)
                .is_some_and(|value| value <= 1.0)
        })
        .count();
    let second_row = placements
        .iter()
        .filter(|placement| {
            placement
                .get("y_mm")
                .and_then(Value::as_f64)
                .is_some_and(|value| (795.0..=798.0).contains(&value))
        })
        .count();
    assert_eq!(
        top_row, 2,
        "expected two parts in first row: {placements:?}"
    );
    assert_eq!(
        second_row, 2,
        "expected two parts in second row: {placements:?}"
    );
}

#[tokio::test]
async fn optimize_vacuum_realistic_mixed_batch_keeps_width_first_planner() {
    let app = app_for_test();
    let dimensions: &[(f64, f64, u32)] = &[
        (97.0, 1200.0, 1),
        (797.0, 358.0, 1),
        (797.0, 324.0, 1),
        (97.0, 933.0, 1),
        (448.0, 715.0, 1),
        (448.0, 715.0, 1),
        (97.0, 600.0, 1),
        (597.0, 2197.0, 1),
        (97.0, 600.0, 1),
        (597.0, 358.0, 1),
        (597.0, 820.0, 1),
        (600.0, 65.0, 1),
        (600.0, 52.0, 1),
        (597.0, 512.0, 1),
        (597.0, 512.0, 1),
        (597.0, 512.0, 2),
        (597.0, 797.0, 1),
        (597.0, 797.0, 1),
        (597.0, 807.0, 1),
        (597.0, 512.0, 1),
        (2702.0, 52.0, 1),
        (40.0, 800.0, 1),
        (800.0, 52.0, 1),
        (1200.0, 90.0, 1),
        (2749.0, 90.0, 1),
        (40.0, 2702.0, 1),
        (97.0, 768.0, 1),
        (597.0, 512.0, 1),
        (184.0, 651.0, 1),
        (184.0, 2168.0, 1),
        (184.0, 2168.0, 1),
        (184.0, 651.0, 1),
        (97.0, 636.0, 1),
        (619.0, 2168.0, 1),
        (168.0, 619.0, 1),
        (184.0, 499.0, 1),
        (184.0, 499.0, 1),
        (184.0, 619.0, 1),
        (184.0, 651.0, 1),
        (619.0, 483.0, 1),
        (651.0, 90.0, 1),
        (800.0, 90.0, 1),
        (883.0, 512.0, 1),
    ];
    let items = dimensions
        .iter()
        .enumerate()
        .map(|(index, &(width_mm, height_mm, qty))| {
            serde_json::json!({
                "id": format!("part-{index}"),
                "width_mm": width_mm,
                "height_mm": height_mm,
                "qty": qty,
                "rotation": "allow_90",
                "pattern_direction": "none"
            })
        })
        .collect::<Vec<_>>();
    let body = serde_json::json!({
        "units": "mm",
        "stock": [
            { "id": "vacuum_1050x2080", "width_mm": 1050.0, "height_mm": 2080.0, "qty": 0 }
        ],
        "items": items,
        "params": {
            "kerf_mm": 80.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
            "objective": "min_waste",
            "layout_mode": "vacuum_table",
            "vacuum": { "direction": "optimal" },
            "include_svg": false
        }
    })
    .to_string();

    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(
        json.pointer("/summary/vacuum/strategy")
            .and_then(Value::as_str),
        Some("width_first_nested")
    );
    assert_eq!(
        json.pointer("/summary/used_stock_count")
            .and_then(Value::as_u64),
        Some(5)
    );
    assert_eq!(
        json.pointer("/summary/vacuum/placed_count")
            .and_then(Value::as_u64),
        Some(37)
    );
    assert_eq!(
        json.pointer("/summary/vacuum/unplaced_count")
            .and_then(Value::as_u64),
        Some(7)
    );

    let solutions = json
        .get("solutions")
        .and_then(Value::as_array)
        .expect("expected solutions");
    assert_eq!(solutions.len(), 5);
    let mut total_feed = 0.0_f64;
    let mut rotated_count = 0_usize;
    for (sheet_index, solution) in solutions.iter().enumerate() {
        let placements = solution
            .get("placements")
            .and_then(Value::as_array)
            .expect("expected placements");
        let max_x = placements
            .iter()
            .filter_map(|placement| {
                Some(placement.get("x_mm")?.as_f64()? + placement.get("width_mm")?.as_f64()?)
            })
            .fold(0.0_f64, f64::max);
        assert!(
            max_x >= 945.0 - 0.001,
            "expected sheet {sheet_index} to use at least 90% of the 1050 mm table width, max_x={max_x}"
        );
        total_feed += placements
            .iter()
            .filter_map(|placement| {
                Some(placement.get("y_mm")?.as_f64()? + placement.get("height_mm")?.as_f64()?)
            })
            .fold(0.0_f64, f64::max);
        rotated_count += placements
            .iter()
            .filter(|placement| placement.get("rotated").and_then(Value::as_bool) == Some(true))
            .count();
    }
    assert!(
        total_feed <= 10_100.0,
        "expected compact feed usage for job #29, total_feed={total_feed}, solutions={solutions:?}"
    );
    assert!(
        rotated_count >= 8,
        "expected auto profile to rotate fitting parts, rotated_count={rotated_count}"
    );
}

#[tokio::test]
async fn optimize_vacuum_width_first_balances_heterogeneous_parts_across_loads() {
    let app = app_for_test();
    let body = serde_json::json!({
        "units": "mm",
        "stock": [
            { "id": "vacuum_1050x1100", "width_mm": 1050.0, "height_mm": 1100.0, "qty": 2 }
        ],
        "items": [
            { "id": "a", "width_mm": 600.0, "height_mm": 400.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" },
            { "id": "b", "width_mm": 600.0, "height_mm": 400.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" },
            { "id": "c", "width_mm": 400.0, "height_mm": 600.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" },
            { "id": "d", "width_mm": 400.0, "height_mm": 600.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" }
        ],
        "params": {
            "kerf_mm": 50.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 200.0 },
            "objective": "min_waste",
            "layout_mode": "vacuum_table",
            "vacuum": { "direction": "optimal" },
            "include_svg": false
        }
    })
    .to_string();

    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(
        json.pointer("/summary/vacuum/chosen_direction")
            .and_then(Value::as_str),
        Some("width")
    );
    assert_eq!(
        json.pointer("/summary/vacuum/placed_count")
            .and_then(Value::as_u64),
        Some(4)
    );
    assert_eq!(
        json.pointer("/summary/vacuum/unplaced_count")
            .and_then(Value::as_u64),
        Some(0)
    );

    let solutions = json
        .get("solutions")
        .and_then(Value::as_array)
        .expect("expected solutions");
    assert_eq!(
        solutions.len(),
        2,
        "expected two table loads: {solutions:?}"
    );

    let expected = [
        [
            ("c", 0.0, 0.0, 400.0, 600.0),
            ("a", 450.0, 0.0, 600.0, 400.0),
        ],
        [
            ("d", 0.0, 0.0, 400.0, 600.0),
            ("b", 450.0, 0.0, 600.0, 400.0),
        ],
    ];
    for (solution, expected_placements) in solutions.iter().zip(expected) {
        let placements = solution
            .get("placements")
            .and_then(Value::as_array)
            .expect("expected placements");
        assert_eq!(placements.len(), 2);
        for (placement, (id, x, y, width, height)) in placements.iter().zip(expected_placements) {
            assert_eq!(placement.get("item_id").and_then(Value::as_str), Some(id));
            assert_eq!(placement.get("x_mm").and_then(Value::as_f64), Some(x));
            assert_eq!(placement.get("y_mm").and_then(Value::as_f64), Some(y));
            assert_eq!(
                placement.get("width_mm").and_then(Value::as_f64),
                Some(width)
            );
            assert_eq!(
                placement.get("height_mm").and_then(Value::as_f64),
                Some(height)
            );
        }
    }
}

#[tokio::test]
async fn optimize_vacuum_explicit_width_keeps_directional_legacy() {
    let app = app_for_test();
    let body = serde_json::json!({
        "units": "mm",
        "stock": [
            { "id": "vacuum_1050x900", "width_mm": 1050.0, "height_mm": 900.0, "qty": 2 }
        ],
        "items": [
            { "id": "a", "width_mm": 600.0, "height_mm": 400.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" },
            { "id": "b", "width_mm": 600.0, "height_mm": 400.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" },
            { "id": "c", "width_mm": 400.0, "height_mm": 600.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" },
            { "id": "d", "width_mm": 400.0, "height_mm": 600.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" }
        ],
        "params": {
            "kerf_mm": 50.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
            "objective": "min_waste",
            "layout_mode": "vacuum_table",
            "vacuum": { "direction": "width" },
            "include_svg": false
        }
    })
    .to_string();

    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(
        json.pointer("/summary/vacuum/chosen_direction")
            .and_then(Value::as_str),
        Some("width")
    );
    assert_eq!(
        json.pointer("/summary/vacuum/strategy")
            .and_then(Value::as_str),
        Some("mixed")
    );
    let memberships = json
        .get("solutions")
        .and_then(Value::as_array)
        .expect("expected solutions")
        .iter()
        .map(|solution| {
            solution
                .get("placements")
                .and_then(Value::as_array)
                .expect("expected placements")
                .iter()
                .filter_map(|placement| placement.get("item_id").and_then(Value::as_str))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(memberships, vec![vec!["a", "b"], vec!["c", "d"]]);
}

#[tokio::test]
async fn optimize_vacuum_width_first_is_invariant_to_stock_transpose() {
    let app = app_for_test();
    let body = serde_json::json!({
        "units": "mm",
        "stock": [
            { "id": "vacuum_1100x1050", "width_mm": 1100.0, "height_mm": 1050.0, "qty": 2 }
        ],
        "items": [
            { "id": "a", "width_mm": 400.0, "height_mm": 600.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" },
            { "id": "b", "width_mm": 400.0, "height_mm": 600.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" },
            { "id": "c", "width_mm": 600.0, "height_mm": 400.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" },
            { "id": "d", "width_mm": 600.0, "height_mm": 400.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" }
        ],
        "params": {
            "kerf_mm": 50.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 200.0, "top": 0.0, "bottom": 0.0 },
            "objective": "min_waste",
            "layout_mode": "vacuum_table",
            "vacuum": { "direction": "optimal" },
            "include_svg": false
        }
    })
    .to_string();

    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(
        json.pointer("/summary/vacuum/chosen_direction")
            .and_then(Value::as_str),
        Some("height")
    );

    let solutions = json
        .get("solutions")
        .and_then(Value::as_array)
        .expect("expected solutions");
    assert_eq!(solutions.len(), 2);
    let expected = [
        [
            ("c", 0.0, 0.0, 600.0, 400.0),
            ("a", 0.0, 450.0, 400.0, 600.0),
        ],
        [
            ("d", 0.0, 0.0, 600.0, 400.0),
            ("b", 0.0, 450.0, 400.0, 600.0),
        ],
    ];
    for (solution, expected_placements) in solutions.iter().zip(expected) {
        let placements = solution
            .get("placements")
            .and_then(Value::as_array)
            .expect("expected placements");
        for (placement, (id, x, y, width, height)) in placements.iter().zip(expected_placements) {
            assert_eq!(placement.get("item_id").and_then(Value::as_str), Some(id));
            assert_eq!(placement.get("x_mm").and_then(Value::as_f64), Some(x));
            assert_eq!(placement.get("y_mm").and_then(Value::as_f64), Some(y));
            assert_eq!(
                placement.get("width_mm").and_then(Value::as_f64),
                Some(width)
            );
            assert_eq!(
                placement.get("height_mm").and_then(Value::as_f64),
                Some(height)
            );
        }
    }
}

#[tokio::test]
async fn optimize_vacuum_width_axis_is_selected_before_trim() {
    let app = app_for_test();
    let body = serde_json::json!({
        "units": "mm",
        "stock": [
            { "id": "vacuum_1050x1100", "width_mm": 1050.0, "height_mm": 1100.0, "qty": 1 }
        ],
        "items": [
            { "id": "a", "width_mm": 400.0, "height_mm": 300.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" }
        ],
        "params": {
            "kerf_mm": 50.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 200.0, "bottom": 200.0 },
            "objective": "min_waste",
            "layout_mode": "vacuum_table",
            "vacuum": { "direction": "optimal" },
            "include_svg": false
        }
    })
    .to_string();

    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(
        json.pointer("/summary/vacuum/chosen_direction")
            .and_then(Value::as_str),
        Some("width")
    );
    assert_eq!(
        json.pointer("/summary/vacuum/placed_count")
            .and_then(Value::as_u64),
        Some(1)
    );
}

#[tokio::test]
async fn optimize_vacuum_width_first_preserves_qty_limit_conservation() {
    let app = app_for_test();
    let body = serde_json::json!({
        "units": "mm",
        "stock": [
            { "id": "vacuum_1050x1100", "width_mm": 1050.0, "height_mm": 1100.0, "qty": 1 }
        ],
        "items": [
            { "id": "a", "width_mm": 600.0, "height_mm": 400.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" },
            { "id": "b", "width_mm": 600.0, "height_mm": 400.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" },
            { "id": "c", "width_mm": 400.0, "height_mm": 600.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" },
            { "id": "d", "width_mm": 400.0, "height_mm": 600.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" }
        ],
        "params": {
            "kerf_mm": 50.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 100.0 },
            "objective": "min_waste",
            "layout_mode": "vacuum_table",
            "vacuum": { "direction": "optimal" },
            "include_svg": false
        }
    })
    .to_string();

    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(
        json.pointer("/summary/vacuum/placed_count")
            .and_then(Value::as_u64),
        Some(3)
    );
    assert_eq!(
        json.pointer("/summary/vacuum/unplaced_count")
            .and_then(Value::as_u64),
        Some(1)
    );
    assert!(json
        .get("unplaced_items")
        .and_then(Value::as_array)
        .is_some_and(|items| items.len() == 1
            && items
                .iter()
                .all(|item| item.get("reason").and_then(Value::as_str) == Some("qty_limit"))));
}

#[tokio::test]
async fn optimize_vacuum_nested_respects_texture_rotation_and_asymmetric_trim() {
    let app = app_for_test();
    let body = serde_json::json!({
        "units": "mm",
        "stock": [
            { "id": "vacuum_trimmed", "width_mm": 1150.0, "height_mm": 1200.0, "qty": 1 }
        ],
        "items": [
            { "id": "a", "width_mm": 600.0, "height_mm": 400.0, "qty": 2, "rotation": "allow_90", "pattern_direction": "along_width" },
            { "id": "b", "width_mm": 400.0, "height_mm": 600.0, "qty": 2, "rotation": "allow_90", "pattern_direction": "along_width" }
        ],
        "params": {
            "kerf_mm": 50.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 50.0, "right": 50.0, "top": 60.0, "bottom": 40.0 },
            "objective": "min_waste",
            "layout_mode": "vacuum_table",
            "vacuum": { "direction": "optimal" },
            "include_svg": false
        }
    })
    .to_string();

    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(
        json.pointer("/summary/vacuum/strategy")
            .and_then(Value::as_str),
        Some("width_first_nested")
    );
    assert_eq!(
        json.pointer("/summary/vacuum/placed_count")
            .and_then(Value::as_u64),
        Some(4)
    );
    let placements = json
        .pointer("/solutions/0/placements")
        .and_then(Value::as_array)
        .expect("expected placements");
    assert_eq!(placements.len(), 4);
    assert_eq!(json["summary"]["vacuum"]["unplaced_count"], 0);
    assert!(placements.iter().all(|placement| {
        placement.get("rotated").and_then(Value::as_bool) == Some(false)
            && placement.get("pattern_direction").and_then(Value::as_str) == Some("along_width")
            && placement
                .get("x_mm")
                .and_then(Value::as_f64)
                .unwrap_or(-1.0)
                >= 0.0
            && placement
                .get("y_mm")
                .and_then(Value::as_f64)
                .unwrap_or(-1.0)
                >= 0.0
            && placement
                .get("x_mm")
                .and_then(Value::as_f64)
                .zip(placement.get("width_mm").and_then(Value::as_f64))
                .is_some_and(|(x, width)| x + width <= 1050.001)
            && placement
                .get("y_mm")
                .and_then(Value::as_f64)
                .zip(placement.get("height_mm").and_then(Value::as_f64))
                .is_some_and(|(y, height)| y + height <= 1100.001)
    }));
    assert!(
        json.pointer("/summary/vacuum/min_clearance_mm")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            >= 50.0
    );
}

#[tokio::test]
async fn optimize_vacuum_directional_textured_fills_sheet_tail_before_new_sheet() {
    // Real «вдоль полотна» job: the shelf planner left the 985 mm part alone on
    // a second sheet although the first sheet tail (y 2690..2790) was free.
    let app = app_for_test();
    let body = serde_json::json!({
        "units": "mm",
        "stock": [
            { "id": "bath", "width_mm": 1050.0, "height_mm": 2800.0, "qty": 0 }
        ],
        "items": [
            { "id": "a", "width_mm": 490.0, "height_mm": 1265.0, "qty": 2, "rotation": "forbid", "pattern_direction": "along_height" },
            { "id": "b", "width_mm": 469.0, "height_mm": 315.0, "qty": 2, "rotation": "forbid", "pattern_direction": "along_height" },
            { "id": "c", "width_mm": 186.0, "height_mm": 1368.0, "qty": 1, "rotation": "forbid", "pattern_direction": "along_height" },
            { "id": "d", "width_mm": 985.0, "height_mm": 100.0, "qty": 1, "rotation": "forbid", "pattern_direction": "along_height" }
        ],
        "params": {
            "kerf_mm": 80.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
            "objective": "min_sheets",
            "layout_mode": "vacuum_table",
            "vacuum": { "direction": "height" },
            "include_svg": false
        }
    })
    .to_string();

    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(
        json.pointer("/summary/used_stock_count")
            .and_then(Value::as_u64),
        Some(1),
        "body: {json}"
    );
    assert_eq!(
        json.pointer("/summary/vacuum/chosen_direction")
            .and_then(Value::as_str),
        Some("height")
    );
    assert_eq!(
        json.pointer("/summary/vacuum/placed_count")
            .and_then(Value::as_u64),
        Some(6)
    );
    assert!(
        json.pointer("/summary/vacuum/min_clearance_mm")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            >= 80.0 - 0.001
    );
    let placements = json
        .pointer("/solutions/0/placements")
        .and_then(Value::as_array)
        .expect("expected placements");
    assert_eq!(placements.len(), 6);
    assert!(placements.iter().all(|placement| {
        let x = placement.get("x_mm").and_then(Value::as_f64).unwrap_or(-1.0);
        let y = placement.get("y_mm").and_then(Value::as_f64).unwrap_or(-1.0);
        let width = placement.get("width_mm").and_then(Value::as_f64).unwrap_or(f64::MAX);
        let height = placement.get("height_mm").and_then(Value::as_f64).unwrap_or(f64::MAX);
        placement.get("rotated").and_then(Value::as_bool) == Some(false)
            && placement.get("pattern_direction").and_then(Value::as_str) == Some("along_height")
            && x >= 0.0
            && y >= 0.0
            && x + width <= 1050.001
            && y + height <= 2800.001
    }));
    assert!(placements.iter().any(|placement| {
        placement.get("item_id").and_then(Value::as_str) == Some("d")
            && placement.get("width_mm").and_then(Value::as_f64) == Some(985.0)
            && placement.get("height_mm").and_then(Value::as_f64) == Some(100.0)
    }));
}

/// Real «вдоль полотна» bath (order 2967): 18 textured parts, kerf 80 mm.
fn film_bath_request(algorithm: Option<&str>) -> String {
    let parts: [(&str, f64, f64); 18] = [
        ("66347", 476.0, 907.0),
        ("66349", 447.0, 907.0),
        ("66348", 476.0, 397.0),
        ("66350", 447.0, 397.0),
        ("66342", 246.0, 397.0),
        ("66346", 621.0, 397.0),
        ("66353", 1025.0, 100.0),
        ("66402", 900.0, 100.0),
        ("66345", 621.0, 907.0),
        ("66341", 246.0, 907.0),
        ("66343", 597.0, 860.0),
        ("66352", 325.0, 1410.0),
        ("66340", 613.0, 757.0),
        ("66344", 597.0, 397.0),
        ("66351", 100.0, 1307.0),
        ("66355", 850.0, 100.0),
        ("66354", 616.0, 100.0),
        ("66403", 550.0, 100.0),
    ];
    let mut vacuum = serde_json::json!({ "direction": "height" });
    if let Some(algorithm) = algorithm {
        vacuum["algorithm"] = Value::from(algorithm);
    }
    serde_json::json!({
        "units": "mm",
        "stock": [{ "id": "bath", "width_mm": 1050.0, "height_mm": 2800.0, "qty": 0 }],
        "items": parts.iter().map(|(id, width, height)| serde_json::json!({
            "id": format!("det-{id}"), "width_mm": width, "height_mm": height, "qty": 1,
            "rotation": "forbid", "pattern_direction": "along_height"
        })).collect::<Vec<_>>(),
        "params": {
            "kerf_mm": 80.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
            "objective": "min_sheets",
            "layout_mode": "vacuum_table",
            "vacuum": vacuum,
            "include_svg": false
        }
    })
    .to_string()
}

/// End of each sheet along the film (y on a portrait bath sheet).
fn film_ends(json: &Value) -> Vec<f64> {
    json.get("solutions")
        .and_then(Value::as_array)
        .expect("expected solutions")
        .iter()
        .map(|solution| {
            solution
                .get("placements")
                .and_then(Value::as_array)
                .expect("expected placements")
                .iter()
                .map(|placement| {
                    placement.get("y_mm").and_then(Value::as_f64).unwrap()
                        + placement.get("height_mm").and_then(Value::as_f64).unwrap()
                })
                .fold(0.0, f64::max)
        })
        .collect()
}

#[tokio::test]
async fn optimize_vacuum_min_film_ends_last_sheet_before_first_film_mark() {
    // Standard planning ends all three sheets past 1.8 m (9.3 m of film); a
    // hand-made layout reaches 937 mm on the last one (8.3 m). Min-film keeps
    // three sheets and stops the last one before the 0.8 m mark (7.3 m).
    let app = app_for_test();
    let (status, json) =
        post_json(&app, "/v1/optimize", &film_bath_request(Some("min_film"))).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(
        json.pointer("/summary/vacuum/strategy").and_then(Value::as_str),
        Some("min_film_search")
    );
    assert_eq!(
        json.pointer("/summary/vacuum/placed_count").and_then(Value::as_u64),
        Some(18)
    );
    assert!(
        json.pointer("/summary/vacuum/min_clearance_mm")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            >= 80.0 - 0.001,
        "body: {json}"
    );
    let ends = film_ends(&json);
    assert_eq!(ends.len(), 3, "ends: {ends:?}");
    assert!(ends[2] <= 800.0, "ends: {ends:?}");
    let placements = json
        .get("solutions")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .flat_map(|solution| solution.get("placements").and_then(Value::as_array).unwrap())
        .collect::<Vec<_>>();
    assert!(placements.iter().all(|placement| {
        let x = placement.get("x_mm").and_then(Value::as_f64).unwrap();
        let width = placement.get("width_mm").and_then(Value::as_f64).unwrap();
        placement.get("rotated").and_then(Value::as_bool) == Some(false)
            && x >= 0.0
            && x + width <= 1050.001
    }));
}

#[tokio::test]
async fn optimize_vacuum_standard_algorithm_is_the_default() {
    let app = app_for_test();
    let (_, implicit) = post_json(&app, "/v1/optimize", &film_bath_request(None)).await;
    let (status, explicit) =
        post_json(&app, "/v1/optimize", &film_bath_request(Some("standard"))).await;
    assert_eq!(status, StatusCode::OK, "body: {explicit}");
    assert_eq!(implicit.get("solutions"), explicit.get("solutions"));
    assert_eq!(
        explicit
            .pointer("/summary/vacuum/strategy")
            .and_then(Value::as_str),
        Some("width_first_nested")
    );
    assert_eq!(film_ends(&explicit).len(), 3);
}

#[tokio::test]
async fn optimize_vacuum_min_film_rotates_parts_that_allow_it() {
    let app = app_for_test();
    let body = serde_json::json!({
        "units": "mm",
        "stock": [{ "id": "bath", "width_mm": 1050.0, "height_mm": 2800.0, "qty": 0 }],
        "items": [
            { "id": "long", "width_mm": 2000.0, "height_mm": 500.0, "qty": 2, "rotation": "allow_90", "pattern_direction": "none" }
        ],
        "params": {
            "kerf_mm": 20.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
            "objective": "min_sheets",
            "layout_mode": "vacuum_table",
            "vacuum": { "direction": "optimal", "algorithm": "min_film" },
            "include_svg": false
        }
    })
    .to_string();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(
        json.pointer("/summary/used_stock_count").and_then(Value::as_u64),
        Some(1),
        "body: {json}"
    );
    let placements = json
        .pointer("/solutions/0/placements")
        .and_then(Value::as_array)
        .expect("expected placements");
    assert_eq!(placements.len(), 2);
    assert!(placements.iter().all(|placement| {
        placement.get("width_mm").and_then(Value::as_f64) == Some(500.0)
            && placement.get("height_mm").and_then(Value::as_f64) == Some(2000.0)
    }));
}

#[tokio::test]
async fn optimize_vacuum_unknown_algorithm_returns_422() {
    let app = app_for_test();
    let body = film_bath_request(Some("fastest"));
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {json}");
}

#[tokio::test]
async fn optimize_vacuum_5000_instances_uses_bounded_fallback() {
    let app = app_for_test();
    let body = serde_json::json!({
        "units": "mm",
        "stock": [
            { "id": "vacuum_1050x1100", "width_mm": 1050.0, "height_mm": 1100.0, "qty": 1 }
        ],
        "items": [
            { "id": "tiny", "width_mm": 10.0, "height_mm": 10.0, "qty": 5000, "rotation": "forbid", "pattern_direction": "none" }
        ],
        "params": {
            "kerf_mm": 0.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
            "objective": "min_waste",
            "layout_mode": "vacuum_table",
            "vacuum": { "direction": "optimal" },
            "include_svg": false
        }
    })
    .to_string();

    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(
        json.pointer("/summary/vacuum/strategy")
            .and_then(Value::as_str),
        Some("homogeneous")
    );
    assert_eq!(
        json.pointer("/summary/vacuum/placed_count")
            .and_then(Value::as_u64),
        Some(5000)
    );
    assert_eq!(
        json.pointer("/summary/vacuum/unplaced_count")
            .and_then(Value::as_u64),
        Some(0)
    );
}

#[tokio::test]
async fn optimize_vacuum_5000_exact_width_rows_stay_bounded() {
    let app = app_for_test();
    let body = serde_json::json!({
        "units": "mm",
        "stock": [
            { "id": "vacuum_1050x1100", "width_mm": 1050.0, "height_mm": 1100.0, "qty": 1 }
        ],
        "items": [
            { "id": "full_table", "width_mm": 1050.0, "height_mm": 1100.0, "qty": 5000, "rotation": "forbid", "pattern_direction": "none" }
        ],
        "params": {
            "kerf_mm": 0.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
            "objective": "min_waste",
            "layout_mode": "vacuum_table",
            "vacuum": { "direction": "optimal" },
            "include_svg": false
        }
    })
    .to_string();

    let started = std::time::Instant::now();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "vacuum planner exceeded its bounded-search deadline"
    );
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(
        json.pointer("/summary/vacuum/strategy")
            .and_then(Value::as_str),
        Some("homogeneous")
    );
    assert_eq!(
        json.pointer("/summary/vacuum/placed_count")
            .and_then(Value::as_u64),
        Some(1)
    );
    assert_eq!(
        json.pointer("/summary/vacuum/unplaced_count")
            .and_then(Value::as_u64),
        Some(4999)
    );
}

#[tokio::test]
async fn optimize_vacuum_table_does_not_retry_into_nested() {
    let app = app_for_test();
    let body = serde_json::json!({
        "units": "mm",
        "stock": [
            { "id": "vacuum_2800x1050", "width_mm": 2800.0, "height_mm": 1050.0, "qty": 1 }
        ],
        "items": [
            {
                "id": "mdf",
                "width_mm": 600.0,
                "height_mm": 300.0,
                "qty": 11,
                "rotation": "allow_90",
                "pattern_direction": "none"
            }
        ],
        "params": {
            "kerf_mm": 80.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
            "objective": "min_waste",
            "layout_mode": "vacuum_table",
            "vacuum": { "direction": "height" },
            "include_svg": false,
            "retry_strategy": "smart",
            "time_limit_ms": 2000,
            "restarts": 10
        }
    })
    .to_string();

    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(
        json.pointer("/summary/layout_mode").and_then(Value::as_str),
        Some("vacuum_table")
    );
    assert!(json.pointer("/summary/retry").is_none());
    assert_eq!(
        json.pointer("/summary/restarts_used")
            .and_then(Value::as_u64),
        Some(0)
    );
    assert_eq!(
        json.pointer("/summary/vacuum/chosen_direction")
            .and_then(Value::as_str),
        Some("height")
    );
    assert_eq!(
        json.pointer("/summary/vacuum/placed_count")
            .and_then(Value::as_u64),
        Some(11)
    );
    // The 2D nested planner now runs for directional profiles too and fits all
    // 11 parts on the single sheet the shelf rows could only fill with 8.
    assert_eq!(
        json.pointer("/summary/vacuum/unplaced_count")
            .and_then(Value::as_u64),
        Some(0)
    );
    assert!(
        json.pointer("/summary/vacuum/min_clearance_mm")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            >= 80.0 - 0.001
    );
    let placements = json
        .pointer("/solutions/0/placements")
        .and_then(Value::as_array)
        .expect("expected compact height placements");
    let min_x = placements
        .iter()
        .filter_map(|p| p.get("x_mm").and_then(Value::as_f64))
        .fold(f64::INFINITY, f64::min);
    let min_y = placements
        .iter()
        .filter_map(|p| p.get("y_mm").and_then(Value::as_f64))
        .fold(f64::INFINITY, f64::min);
    let max_x = placements
        .iter()
        .filter_map(|p| Some(p.get("x_mm")?.as_f64()? + p.get("width_mm")?.as_f64()?))
        .fold(f64::NEG_INFINITY, f64::max);
    let max_y = placements
        .iter()
        .filter_map(|p| Some(p.get("y_mm")?.as_f64()? + p.get("height_mm")?.as_f64()?))
        .fold(f64::NEG_INFINITY, f64::max);
    assert!((min_x - 0.0).abs() < 0.001, "min_x={min_x}");
    assert!((min_y - 0.0).abs() < 0.001, "min_y={min_y}");
    assert!(max_x <= 2800.001, "max_x={max_x}");
    assert!(max_y <= 1050.001, "max_y={max_y}");
}

#[tokio::test]
async fn optimize_vacuum_table_requires_single_stock_profile() {
    let app = app_for_test();
    let body = serde_json::json!({
        "units": "mm",
        "stock": [
            { "id": "a", "width_mm": 2800.0, "height_mm": 1050.0, "qty": 1 },
            { "id": "b", "width_mm": 2400.0, "height_mm": 1200.0, "qty": 1 }
        ],
        "items": [
            {
                "id": "mdf",
                "width_mm": 600.0,
                "height_mm": 300.0,
                "qty": 1,
                "rotation": "allow_90",
                "pattern_direction": "none"
            }
        ],
        "params": {
            "kerf_mm": 80.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
            "objective": "min_waste",
            "layout_mode": "vacuum_table",
            "include_svg": false
        }
    })
    .to_string();

    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {json}");
    assert_eq!(
        json.get("error_code").and_then(Value::as_str),
        Some("VALIDATION_ERROR")
    );
}

#[tokio::test]
async fn optimize_defaults_time_limit_and_restarts() {
    let config = AppConfig {
        port: 0,
        max_body_bytes: 5_242_880,
        max_instances: 5000,
        default_time_limit_ms: 2000,
        default_restarts: 10,
        max_concurrent_optimize: 4,
        optimize_queue_wait_ms: 60_000,
    };
    let app = app_with_config(config);
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.remove("time_limit_ms");
        params.remove("restarts");
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK);
    let restarts_used = json
        .pointer("/summary/restarts_used")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    assert_eq!(
        json.pointer("/summary/restarts_requested")
            .and_then(Value::as_u64),
        Some(10)
    );
    assert!(
        restarts_used >= 1,
        "expected at least one restart, got {restarts_used}"
    );
    assert!(
        restarts_used <= 10,
        "expected restarts_used <= restarts_requested (10), got {restarts_used}"
    );
    assert!(
        json.pointer("/summary/timeout_reason").is_none(),
        "timeout_reason should be absent for non-timeout result"
    );
}

#[tokio::test]
async fn optimize_invalid_trim_returns_422() {
    let app = app_for_test();
    let (status, json) = post_json(&app, "/v1/optimize", INVALID_TRIM_REQUEST).await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "unexpected status: {status}, body: {json}"
    );
    assert_eq!(json.get("status").and_then(Value::as_str), Some("error"));
}

#[tokio::test]
async fn optimize_invalid_portfolio_candidate_count_returns_422() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert(
            "portfolio".to_string(),
            serde_json::json!({
                "enabled": true,
                "deadline_ms": 1200,
                "candidate_count": 0
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {json}");
    assert_eq!(
        json.get("error_code").and_then(Value::as_str),
        Some("VALIDATION_ERROR")
    );
}

#[tokio::test]
async fn optimize_invalid_profile_pool_returns_422() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert(
            "profile_pool".to_string(),
            serde_json::json!({
                "enabled": true,
                "zone_penalties": [0.3, 1.2],
                "max_lead_drop_pp": 0.4
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {json}");
    assert_eq!(
        json.get("error_code").and_then(Value::as_str),
        Some("VALIDATION_ERROR")
    );
}

#[tokio::test]
async fn optimize_invalid_profile_pool_seed_offsets_returns_422() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert(
            "profile_pool".to_string(),
            serde_json::json!({
                "enabled": true,
                "zone_penalties": [0.3, 0.5],
                "seed_offsets": [0],
                "rescue_when_zones_gt": 5
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {json}");
    assert_eq!(
        json.get("error_code").and_then(Value::as_str),
        Some("VALIDATION_ERROR")
    );
}

#[tokio::test]
async fn optimize_invalid_profile_pool_rescue_params_returns_422() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert(
            "profile_pool".to_string(),
            serde_json::json!({
                "enabled": true,
                "zone_penalties": [0.3, 0.5],
                "rescue_zone_penalties": [0.4, 1.2],
                "rescue_accept_min_max_corner_mm2": -1.0
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {json}");
    assert_eq!(
        json.get("error_code").and_then(Value::as_str),
        Some("VALIDATION_ERROR")
    );
}

#[tokio::test]
async fn optimize_invalid_beam_width_returns_422() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert(
            "beam".to_string(),
            serde_json::json!({
                "deadline_ms": 1200,
                "beam_width": 0,
                "beam_depth": 2,
                "branch_factor": 2
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize/beam", &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {json}");
    assert_eq!(
        json.get("error_code").and_then(Value::as_str),
        Some("VALIDATION_ERROR")
    );
}

#[tokio::test]
async fn optimize_invalid_alns_iterations_returns_422() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert(
            "alns".to_string(),
            serde_json::json!({
                "deadline_ms": 1200,
                "iterations": 0,
                "segment_size": 4
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize/alns", &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {json}");
    assert_eq!(
        json.get("error_code").and_then(Value::as_str),
        Some("VALIDATION_ERROR")
    );
}

#[tokio::test]
async fn optimize_invalid_sla_profile_returns_422() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("sla_profile".to_string(), Value::from("ultra"));
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {json}");
}

#[tokio::test]
async fn optimize_invalid_ga_override_returns_422() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert(
            "ga_override".to_string(),
            serde_json::json!({
                "epochs": 0,
                "breed_factor": 1.2,
                "survival_factor": -0.1,
                "top_k_candidates": 100
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {json}");
    assert_eq!(
        json.get("error_code").and_then(Value::as_str),
        Some("VALIDATION_ERROR")
    );
}

#[tokio::test]
async fn optimize_accepts_ga_profile_and_override() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("ga_profile".to_string(), Value::from("quality"));
        params.insert(
            "ga_override".to_string(),
            serde_json::json!({
                "epochs": 120,
                "breed_factor": 0.55,
                "survival_factor": 0.7,
                "top_k_candidates": 8
            }),
        );
        params.insert("include_svg".to_string(), Value::from(false));
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");
    assert_eq!(json.get("status").and_then(Value::as_str), Some("ok"));
}

#[tokio::test]
async fn optimize_accepts_group_shift_and_reports_telemetry() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("time_limit_ms".to_string(), Value::from(300));
        params.insert("restarts".to_string(), Value::from(1));
        params.insert("include_svg".to_string(), Value::from(false));
        params.insert("retry_strategy".to_string(), Value::from("disabled"));
        params.insert(
            "group_shift".to_string(),
            serde_json::json!({
                "enabled": true,
                "min_shift_mm": 5.0,
                "max_passes": 3
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");

    let group_shift = json
        .pointer("/summary/group_shift")
        .and_then(Value::as_object)
        .expect("expected summary.group_shift telemetry");
    assert_eq!(
        group_shift.get("enabled").and_then(Value::as_bool),
        Some(true)
    );
    assert!(group_shift
        .get("moves_applied")
        .and_then(Value::as_u64)
        .is_some());
    assert!(group_shift.get("time_ms").and_then(Value::as_u64).is_some());
    assert!(group_shift
        .get("corridor_opportunity_before_mm2")
        .and_then(Value::as_f64)
        .is_some());
    assert!(group_shift
        .get("corridor_opportunity_after_mm2")
        .and_then(Value::as_f64)
        .is_some());
    assert!(group_shift
        .get("corridor_opportunity_delta_mm2")
        .and_then(Value::as_f64)
        .is_some());
}

#[tokio::test]
async fn optimize_group_shift_debug_artifacts_are_opt_in() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("time_limit_ms".to_string(), Value::from(300));
        params.insert("restarts".to_string(), Value::from(1));
        params.insert("include_svg".to_string(), Value::from(true));
        params.insert("retry_strategy".to_string(), Value::from("disabled"));
        params.insert(
            "group_shift".to_string(),
            serde_json::json!({
                "enabled": true,
                "min_shift_mm": 5.0,
                "max_passes": 3
            }),
        );
    }

    let body = serde_json::to_string(&json).unwrap();
    let (status, json_without_debug) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json_without_debug}");
    assert!(json_without_debug
        .pointer("/artifacts/svg")
        .and_then(Value::as_str)
        .is_some_and(|svg| svg.contains("<svg")));
    assert!(json_without_debug
        .pointer("/artifacts/group_shift_before_svg")
        .is_none());
    assert!(json_without_debug
        .pointer("/artifacts/group_shift_diff_svg")
        .is_none());

    if let Some(group_shift) = json
        .pointer_mut("/params/group_shift")
        .and_then(Value::as_object_mut)
    {
        group_shift.insert("debug_artifacts".to_string(), Value::Bool(true));
    }

    let body = serde_json::to_string(&json).unwrap();
    let (status, json_with_debug) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json_with_debug}");
    assert!(json_with_debug
        .pointer("/artifacts/group_shift_before_svg")
        .and_then(Value::as_str)
        .is_some_and(|svg| svg.contains("<svg")));
    assert!(json_with_debug
        .pointer("/artifacts/group_shift_diff_svg")
        .and_then(Value::as_str)
        .is_some_and(|svg| svg.contains("Group shift diff")));
}

#[tokio::test]
async fn optimize_rejects_invalid_group_shift_min_shift() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert(
            "group_shift".to_string(),
            serde_json::json!({
                "enabled": true,
                "min_shift_mm": -1.0
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "body: {json}");
    assert_eq!(
        json.get("error_code").and_then(Value::as_str),
        Some("VALIDATION_ERROR")
    );
    assert!(json
        .get("message")
        .and_then(Value::as_str)
        .is_some_and(|message| message.contains("group_shift.min_shift_mm")));
}

#[tokio::test]
async fn optimize_profile_pool_returns_telemetry() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("time_limit_ms".to_string(), Value::from(300));
        params.insert("restarts".to_string(), Value::from(1));
        params.insert("include_svg".to_string(), Value::from(false));
        params.insert("retry_strategy".to_string(), Value::from("disabled"));
        params.insert(
            "profile_pool".to_string(),
            serde_json::json!({
                "enabled": true,
                "zone_penalties": [0.3, 0.5],
                "fill_penalty": 0.1,
                "max_lead_drop_pp": 0.4
            }),
        );
        params.insert(
            "group_shift".to_string(),
            serde_json::json!({
                "enabled": true,
                "min_shift_mm": 5.0,
                "max_passes": 2
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");

    let pool = json
        .pointer("/summary/profile_pool")
        .and_then(Value::as_object)
        .expect("expected summary.profile_pool telemetry");
    assert_eq!(
        pool.get("candidates_total").and_then(Value::as_u64),
        Some(2)
    );
    assert_eq!(
        pool.get("profiles_requested")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(2)
    );
    let winner = pool
        .get("winner_zone_penalty")
        .and_then(Value::as_f64)
        .expect("expected winner_zone_penalty");
    assert!((winner - 0.3).abs() < f64::EPSILON || (winner - 0.5).abs() < f64::EPSILON);
    assert!(pool
        .get("winner_visual_waste_regions")
        .and_then(Value::as_u64)
        .is_some());
    assert!(pool
        .get("winner_group_shift_opportunity_after_mm2")
        .and_then(Value::as_f64)
        .is_some());
    assert!(pool
        .get("winner_group_shift_opportunity_delta_mm2")
        .and_then(Value::as_f64)
        .is_some());
    assert!(pool
        .get("winner_group_shift_contact_gain_mm")
        .and_then(Value::as_f64)
        .is_some());
    assert!(json.pointer("/summary/group_shift").is_some());
}

#[tokio::test]
async fn optimize_profile_pool_defaults_use_zp02_zp04_profiles_and_wider_guard() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("time_limit_ms".to_string(), Value::from(300));
        params.insert("restarts".to_string(), Value::from(1));
        params.insert("include_svg".to_string(), Value::from(false));
        params.insert("retry_strategy".to_string(), Value::from("disabled"));
        params.insert(
            "profile_pool".to_string(),
            serde_json::json!({
                "enabled": true
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");

    let pool = json
        .pointer("/summary/profile_pool")
        .and_then(Value::as_object)
        .expect("expected summary.profile_pool telemetry");
    assert_eq!(
        pool.get("candidates_total").and_then(Value::as_u64),
        Some(4)
    );
    assert_eq!(
        pool.get("max_lead_drop_pp").and_then(Value::as_f64),
        Some(0.8)
    );
    let profiles = pool
        .get("profiles_requested")
        .and_then(Value::as_array)
        .expect("expected profiles_requested");
    assert_eq!(profiles.len(), 4);
    assert_eq!(profiles.first().and_then(Value::as_f64), Some(0.2));
    assert!(profiles.iter().any(|profile| profile.as_f64() == Some(0.4)));
}

#[tokio::test]
async fn optimize_profile_pool_cheap_preset_expands_to_gt5_rescue() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("time_limit_ms".to_string(), Value::from(300));
        params.insert("restarts".to_string(), Value::from(1));
        params.insert("include_svg".to_string(), Value::from(false));
        params.insert("retry_strategy".to_string(), Value::from("disabled"));
        params.insert(
            "profile_pool".to_string(),
            serde_json::json!({
                "enabled": true,
                "preset": "cheap"
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");

    let pool = json
        .pointer("/summary/profile_pool")
        .and_then(Value::as_object)
        .expect("expected summary.profile_pool telemetry");
    assert_eq!(pool.get("preset").and_then(Value::as_str), Some("cheap"));
    let profiles = pool
        .get("profiles_requested")
        .and_then(Value::as_array)
        .expect("expected profiles_requested");
    assert_eq!(
        profiles
            .iter()
            .filter_map(Value::as_f64)
            .collect::<Vec<_>>(),
        vec![0.2, 0.3, 0.5]
    );
    assert_eq!(
        pool.get("rescue_zone_penalties_requested")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_f64).collect::<Vec<_>>()),
        Some(vec![0.4])
    );
    assert_eq!(
        pool.get("rescue_when_zones_gt").and_then(Value::as_u64),
        Some(5)
    );
}

#[tokio::test]
async fn optimize_profile_pool_balanced_quality_preset_expands_to_corner_guarded_rescue() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("time_limit_ms".to_string(), Value::from(300));
        params.insert("restarts".to_string(), Value::from(1));
        params.insert("include_svg".to_string(), Value::from(false));
        params.insert("retry_strategy".to_string(), Value::from("disabled"));
        params.insert(
            "profile_pool".to_string(),
            serde_json::json!({
                "enabled": true,
                "preset": "balanced_quality"
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");

    let pool = json
        .pointer("/summary/profile_pool")
        .and_then(Value::as_object)
        .expect("expected summary.profile_pool telemetry");
    assert_eq!(
        pool.get("preset").and_then(Value::as_str),
        Some("balanced_quality")
    );
    assert_eq!(
        pool.get("profiles_requested")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_f64).collect::<Vec<_>>()),
        Some(vec![0.2, 0.3, 0.5])
    );
    assert_eq!(
        pool.get("rescue_zone_penalties_requested")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_f64).collect::<Vec<_>>()),
        Some(vec![0.4])
    );
    assert_eq!(
        pool.get("rescue_when_zones_gt").and_then(Value::as_u64),
        Some(4)
    );
    assert_eq!(
        pool.get("rescue_accept_min_max_corner_mm2")
            .and_then(Value::as_f64),
        Some(300_000.0)
    );
}

#[tokio::test]
async fn optimize_profile_pool_aggressive_preset_expands_to_v22_full_pool() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("time_limit_ms".to_string(), Value::from(300));
        params.insert("restarts".to_string(), Value::from(1));
        params.insert("include_svg".to_string(), Value::from(false));
        params.insert("retry_strategy".to_string(), Value::from("disabled"));
        params.insert(
            "profile_pool".to_string(),
            serde_json::json!({
                "enabled": true,
                "preset": "aggressive"
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");

    let pool = json
        .pointer("/summary/profile_pool")
        .and_then(Value::as_object)
        .expect("expected summary.profile_pool telemetry");
    assert_eq!(
        pool.get("preset").and_then(Value::as_str),
        Some("aggressive")
    );
    assert_eq!(
        pool.get("profiles_requested")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_f64).collect::<Vec<_>>()),
        Some(vec![0.2, 0.3, 0.4, 0.5])
    );
    assert!(
        pool.get("rescue_zone_penalties_requested").is_none(),
        "aggressive preset should not use delayed rescue profiles"
    );
}

#[tokio::test]
async fn optimize_profile_pool_preset_allows_explicit_profile_override() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("time_limit_ms".to_string(), Value::from(300));
        params.insert("restarts".to_string(), Value::from(1));
        params.insert("include_svg".to_string(), Value::from(false));
        params.insert("retry_strategy".to_string(), Value::from("disabled"));
        params.insert(
            "profile_pool".to_string(),
            serde_json::json!({
                "enabled": true,
                "preset": "cheap",
                "zone_penalties": [0.3]
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");

    let pool = json
        .pointer("/summary/profile_pool")
        .and_then(Value::as_object)
        .expect("expected summary.profile_pool telemetry");
    assert_eq!(pool.get("preset").and_then(Value::as_str), Some("cheap"));
    assert_eq!(
        pool.get("profiles_requested")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_f64).collect::<Vec<_>>()),
        Some(vec![0.3])
    );
    assert_eq!(
        pool.get("rescue_zone_penalties_requested")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_f64).collect::<Vec<_>>()),
        Some(vec![0.4])
    );
}

#[tokio::test]
async fn optimize_profile_pool_adaptive_seed_rescue_returns_telemetry() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("seed".to_string(), Value::from(12345));
        params.insert("time_limit_ms".to_string(), Value::from(300));
        params.insert("restarts".to_string(), Value::from(1));
        params.insert("include_svg".to_string(), Value::from(false));
        params.insert("retry_strategy".to_string(), Value::from("disabled"));
        params.insert(
            "profile_pool".to_string(),
            serde_json::json!({
                "enabled": true,
                "zone_penalties": [0.3, 0.5],
                "fill_penalty": 0.1,
                "max_lead_drop_pp": 0.4,
                "seed_offsets": [1000003],
                "rescue_when_zones_gt": 0
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");

    let pool = json
        .pointer("/summary/profile_pool")
        .and_then(Value::as_object)
        .expect("expected summary.profile_pool telemetry");
    assert_eq!(
        pool.get("candidates_total").and_then(Value::as_u64),
        Some(4)
    );
    assert_eq!(
        pool.get("rescue_triggered").and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        pool.get("seed_offsets_used")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );
    let winner_seed = pool
        .get("winner_seed")
        .and_then(Value::as_u64)
        .expect("expected winner_seed");
    assert!(
        winner_seed == 12345 || winner_seed == 12345 + 1000003,
        "unexpected winner_seed: {winner_seed}"
    );
}

#[tokio::test]
async fn optimize_profile_pool_rescue_zone_penalties_return_telemetry() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("seed".to_string(), Value::from(12345));
        params.insert("time_limit_ms".to_string(), Value::from(300));
        params.insert("restarts".to_string(), Value::from(1));
        params.insert("include_svg".to_string(), Value::from(false));
        params.insert("retry_strategy".to_string(), Value::from("disabled"));
        params.insert(
            "profile_pool".to_string(),
            serde_json::json!({
                "enabled": true,
                "zone_penalties": [0.3, 0.5],
                "rescue_zone_penalties": [0.4],
                "fill_penalty": 0.1,
                "max_lead_drop_pp": 0.4,
                "rescue_when_zones_gt": 0
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");

    let pool = json
        .pointer("/summary/profile_pool")
        .and_then(Value::as_object)
        .expect("expected summary.profile_pool telemetry");
    assert_eq!(
        pool.get("candidates_total").and_then(Value::as_u64),
        Some(3)
    );
    assert_eq!(
        pool.get("rescue_triggered").and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        pool.get("rescue_zone_penalties_requested")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(
        pool.get("rescue_zone_penalties_used")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );
}

#[tokio::test]
async fn optimize_profile_pool_rescue_corner_guard_rejects_rescue_winner() {
    let app = app_for_test();
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(params) = json.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("seed".to_string(), Value::from(12345));
        params.insert("time_limit_ms".to_string(), Value::from(300));
        params.insert("restarts".to_string(), Value::from(1));
        params.insert("include_svg".to_string(), Value::from(false));
        params.insert("retry_strategy".to_string(), Value::from("disabled"));
        params.insert(
            "profile_pool".to_string(),
            serde_json::json!({
                "enabled": true,
                "zone_penalties": [0.3, 0.5],
                "rescue_zone_penalties": [0.4],
                "fill_penalty": 0.1,
                "max_lead_drop_pp": 0.4,
                "rescue_when_zones_gt": 0,
                "rescue_accept_min_max_corner_mm2": 1_000_000_000.0
            }),
        );
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");

    let pool = json
        .pointer("/summary/profile_pool")
        .and_then(Value::as_object)
        .expect("expected summary.profile_pool telemetry");
    assert_eq!(
        pool.get("candidates_total").and_then(Value::as_u64),
        Some(3)
    );
    assert_eq!(
        pool.get("rescue_candidates_rejected_by_guard")
            .and_then(Value::as_u64),
        Some(1)
    );
    assert_eq!(
        pool.get("rescue_accept_min_max_corner_mm2")
            .and_then(Value::as_f64),
        Some(1_000_000_000.0)
    );
    assert_ne!(
        pool.get("winner_zone_penalty").and_then(Value::as_f64),
        Some(0.4)
    );
}

#[tokio::test]
async fn optimize_returns_429_when_overloaded() {
    let config = AppConfig {
        port: 0,
        max_body_bytes: 5_242_880,
        max_instances: 5000,
        default_time_limit_ms: 2000,
        default_restarts: 10,
        max_concurrent_optimize: 1,
        // queueing disabled: assert the immediate-429 admission path.
        optimize_queue_wait_ms: 0,
    };
    let app = app_with_config(config);

    let mut items = Vec::new();
    for i in 0..10 {
        items.push(serde_json::json!({
            "id": format!("L{i}"),
            "width_mm": 120.0 + (i as f64) * 10.0,
            "height_mm": 160.0 + (i as f64) * 8.0,
            "qty": 3,
            "rotation": "allow_90",
            "pattern_direction": "none"
        }));
    }

    let heavy_body = serde_json::json!({
        "units": "mm",
        "params": {
            "kerf_mm": 2.0,
            "spacing_mm": 1.0,
            "trim_mm": { "left": 10.0, "right": 10.0, "top": 10.0, "bottom": 10.0 },
            "time_limit_ms": 2000,
            "restarts": 10,
            "objective": "min_waste",
            "seed": 12345,
            "layout_mode": "guillotine"
        },
        "stock": [{ "id": "sheet", "width_mm": 2500.0, "height_mm": 1250.0, "qty": 0 }],
        "items": items
    })
    .to_string();

    let first = tokio::spawn(post_json_owned(app.clone(), "/v1/optimize", heavy_body));
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let (status, json) = post_json(&app, "/v1/optimize", VALID_REQUEST).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "body: {json}");
    assert_eq!(
        json.get("error_code").and_then(Value::as_str),
        Some("OVERLOADED")
    );

    let _ = first.await.unwrap();
}

#[tokio::test]
async fn optimize_queues_and_waits_instead_of_429() {
    // With queueing enabled (optimize_queue_wait_ms > 0) and a single permit, a
    // second concurrent request must WAIT for the in-flight one to release the
    // permit and then succeed (200), rather than being rejected with 429.
    let config = AppConfig {
        port: 0,
        max_body_bytes: 5_242_880,
        max_instances: 5000,
        default_time_limit_ms: 2000,
        default_restarts: 10,
        max_concurrent_optimize: 1,
        optimize_queue_wait_ms: 30_000,
    };
    let app = app_with_config(config);

    // First request holds the only permit for its (short) duration.
    let first = tokio::spawn(post_json_owned(
        app.clone(),
        "/v1/optimize",
        VALID_REQUEST.to_string(),
    ));
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    // Second request arrives while the permit is busy. It must block in the
    // queue and then complete OK — not 429.
    let (status, json) = post_json(&app, "/v1/optimize", VALID_REQUEST).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "queued request must wait and succeed, got: {json}"
    );

    let (first_status, _) = first.await.unwrap();
    assert_eq!(first_status, StatusCode::OK);
}

#[tokio::test]
async fn invalid_json_returns_400() {
    let app = app_for_test();
    let request = Request::builder()
        .method("POST")
        .uri("/v1/optimize")
        .header("content-type", "application/json")
        .body(Body::from("{".to_string()))
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&bytes).unwrap();

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(json.get("status").and_then(Value::as_str), Some("error"));
    assert_eq!(
        json.get("error_code").and_then(Value::as_str),
        Some("VALIDATION_ERROR")
    );
}

#[tokio::test]
async fn version_matches_package_and_openapi() {
    let app = app_for_test();
    let expected = env!("CARGO_PKG_VERSION");
    let (status, version) = get_json(&app, "/version").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(version["service"], "freecut");
    assert_eq!(version["version"], expected);

    let (status, schema) = get_json(&app, "/openapi.json").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(schema["info"]["version"], expected);
    let snapshot: Value = serde_json::from_str(include_str!("../openapi.json")).unwrap();
    assert_eq!(snapshot["info"]["version"], expected);
}

#[tokio::test]
async fn openapi_available() {
    let app = app_for_test();
    let (status, json) = get_json(&app, "/openapi.json").await;
    assert_eq!(status, StatusCode::OK);
    assert!(json.get("openapi").is_some());
}

#[tokio::test]
async fn docs_available() {
    let app = app_for_test();
    let (status, text) = get_text(&app, "/docs").await;
    if status.is_redirection() {
        let request = Request::builder()
            .method("GET")
            .uri("/docs/")
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        assert_eq!(status, StatusCode::OK);
        assert!(text.to_lowercase().contains("swagger"));
    } else {
        assert_eq!(status, StatusCode::OK);
        assert!(text.to_lowercase().contains("swagger"));
    }
}

#[tokio::test]
async fn max_instances_limit_enforced() {
    let config = AppConfig {
        port: 0,
        max_body_bytes: 5_242_880,
        max_instances: 2,
        default_time_limit_ms: 1200,
        default_restarts: 7,
        max_concurrent_optimize: 4,
        optimize_queue_wait_ms: 60_000,
    };
    let app = app_with_config(config);
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    if let Some(items) = json.get_mut("items").and_then(Value::as_array_mut) {
        if let Some(first) = items.get_mut(0) {
            if let Some(obj) = first.as_object_mut() {
                obj.insert("qty".to_string(), Value::from(3));
            }
        }
    }
    let body = serde_json::to_string(&json).unwrap();
    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        json.get("error_code").and_then(Value::as_str),
        Some("CONSTRAINT_ERROR")
    );
}

#[tokio::test]
async fn max_stock_types_limit_enforced() {
    let mut stock = Vec::new();
    for i in 0..51 {
        stock.push(serde_json::json!({
            "id": format!("sheet-{i}"),
            "width_mm": 100.0,
            "height_mm": 100.0,
            "qty": 1
        }));
    }
    let body = serde_json::json!({
        "units": "mm",
        "params": {
            "kerf_mm": 1.0,
            "spacing_mm": 1.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
            "time_limit_ms": 200,
            "restarts": 2,
            "objective": "min_waste",
            "seed": 1,
            "layout_mode": "nested"
        },
        "stock": stock,
        "items": [
            { "id": "A", "width_mm": 10.0, "height_mm": 10.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" }
        ]
    });
    let app = app_for_test();
    let (status, json) = post_json(&app, "/v1/optimize", &body.to_string()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        json.get("error_code").and_then(Value::as_str),
        Some("VALIDATION_ERROR")
    );
}

#[tokio::test]
async fn duplicate_stock_ids_rejected() {
    let body = serde_json::json!({
        "units": "mm",
        "params": {
            "kerf_mm": 1.0,
            "spacing_mm": 1.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
            "time_limit_ms": 200,
            "restarts": 2,
            "objective": "min_waste",
            "seed": 1,
            "layout_mode": "nested"
        },
        "stock": [
            { "id": "sheet-A", "width_mm": 1000.0, "height_mm": 500.0, "qty": 1 },
            { "id": "sheet-A", "width_mm": 2000.0, "height_mm": 1000.0, "qty": 1 }
        ],
        "items": [
            { "id": "A", "width_mm": 10.0, "height_mm": 10.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" }
        ]
    });
    let app = app_for_test();
    let (status, json) = post_json(&app, "/v1/optimize", &body.to_string()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        json.get("error_code").and_then(Value::as_str),
        Some("VALIDATION_ERROR")
    );
    let duplicates = json
        .pointer("/details/duplicate_stock_ids")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(
        duplicates
            .iter()
            .any(|v| v.as_str().map(|s| s == "sheet-A").unwrap_or(false)),
        "expected duplicate_stock_ids to contain sheet-A, body: {json}"
    );
}

#[tokio::test]
async fn same_usable_size_different_stock_ids_do_not_trigger_false_qty_limit() {
    let app = app_for_test();
    let body = serde_json::json!({
        "units": "mm",
        "params": {
            "kerf_mm": 0.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
            "time_limit_ms": 3000,
            "restarts": 3,
            "objective": "min_sheets",
            "seed": 42,
            "layout_mode": "guillotine"
        },
        "stock": [
            { "id": "oak", "width_mm": 1000.0, "height_mm": 1000.0, "qty": 1 },
            { "id": "pine", "width_mm": 1000.0, "height_mm": 1000.0, "qty": 0 }
        ],
        "items": [
            { "id": "P", "width_mm": 490.0, "height_mm": 490.0, "qty": 5, "rotation": "allow_90", "pattern_direction": "none" }
        ]
    })
    .to_string();

    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");

    let solutions = json
        .get("solutions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(
        solutions.len() >= 2,
        "expected at least two sheets, got {}",
        solutions.len()
    );

    let has_pine = solutions.iter().any(|s| {
        s.get("stock_id")
            .and_then(Value::as_str)
            .map(|id| id == "pine")
            .unwrap_or(false)
    });
    assert!(has_pine, "expected at least one sheet mapped to 'pine'");

    let has_qty_limit = json
        .get("unplaced_items")
        .and_then(Value::as_array)
        .map(|items| {
            items.iter().any(|item| {
                item.get("reason")
                    .and_then(Value::as_str)
                    .map(|reason| reason == "qty_limit")
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false);
    assert!(
        !has_qty_limit,
        "unexpected qty_limit in unplaced_items for unlimited alternative stock"
    );
}

#[tokio::test]
async fn early_stop_no_improve_can_reduce_restarts() {
    let app = app_for_test();
    let body = serde_json::json!({
        "units": "mm",
        "params": {
            "kerf_mm": 0.0,
            "spacing_mm": 0.0,
            "trim_mm": { "left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0 },
            "time_limit_ms": 5000,
            "restarts": 20,
            "objective": "min_waste",
            "seed": 7,
            "layout_mode": "guillotine"
        },
        "stock": [
            { "id": "sheet", "width_mm": 1000.0, "height_mm": 1000.0, "qty": 1 }
        ],
        "items": [
            { "id": "A", "width_mm": 100.0, "height_mm": 100.0, "qty": 1, "rotation": "forbid", "pattern_direction": "none" }
        ]
    })
    .to_string();

    let (status, json) = post_json(&app, "/v1/optimize", &body).await;
    assert_eq!(status, StatusCode::OK, "body: {json}");

    let restarts_requested = json
        .pointer("/summary/restarts_requested")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let restarts_used = json
        .pointer("/summary/restarts_used")
        .and_then(Value::as_u64)
        .unwrap_or(0);

    assert_eq!(restarts_requested, 20);
    assert!(restarts_used >= 1);
    assert!(
        restarts_used < restarts_requested,
        "expected early-stop to reduce restarts, used={restarts_used}, requested={restarts_requested}, body: {json}"
    );
    assert!(
        json.pointer("/summary/timeout_reason").is_none(),
        "early-stop by no-improve should not set timeout_reason"
    );
}

#[tokio::test]
async fn body_size_limit_enforced() {
    let config = AppConfig {
        port: 0,
        max_body_bytes: 200,
        max_instances: 5000,
        default_time_limit_ms: 1200,
        default_restarts: 7,
        max_concurrent_optimize: 4,
        optimize_queue_wait_ms: 60_000,
    };
    let app = app_with_config(config);
    let mut json: Value = serde_json::from_str(VALID_REQUEST).unwrap();
    json["padding"] = Value::from("x".repeat(1024));
    let body = serde_json::to_string(&json).unwrap();
    let request = Request::builder()
        .method("POST")
        .uri("/v1/optimize")
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap();

    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(
        json.get("error_code").and_then(Value::as_str),
        Some("CONSTRAINT_ERROR")
    );
}

#[tokio::test]
#[ignore = "perf-gate heavy fixture; run manually to guard restart regression"]
async fn perf_gate_standard_heavy_restarts_4() {
    const N: usize = 40;
    let app = app_for_test();
    let mut base: Value = serde_json::from_str(MULTISHEET_OVERSIZED_REQUEST).unwrap();
    if let Some(params) = base.get_mut("params").and_then(Value::as_object_mut) {
        params.insert("include_svg".to_string(), Value::Bool(false));
        params.insert("time_limit_ms".to_string(), Value::from(2000));
        params.insert("restarts".to_string(), Value::from(4));
        params.remove("portfolio");
        params.remove("beam");
        params.remove("alns");
    }

    let mut ok_runs = 0usize;
    let mut p95_samples: Vec<f64> = Vec::with_capacity(N);
    for i in 0..N {
        if let Some(params) = base.get_mut("params").and_then(Value::as_object_mut) {
            params.insert("seed".to_string(), Value::from((10_000 + i) as u64));
        }
        let body = serde_json::to_string(&base).unwrap();
        let (status, json) = post_json(&app, "/v1/optimize", &body).await;
        if status == StatusCode::OK {
            ok_runs += 1;
            if let Some(v) = json.pointer("/summary/time_ms").and_then(Value::as_f64) {
                p95_samples.push(v);
            }
        }
    }

    p95_samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p95 = if p95_samples.is_empty() {
        None
    } else {
        Some(p95_samples[((p95_samples.len() - 1) as f64 * 0.95) as usize])
    };

    assert_eq!(
        ok_runs, N,
        "expected no 408 regressions for heavy fixture with restarts=4; ok_runs={ok_runs}/{N}, p95={p95:?}"
    );
}

#[tokio::test]
#[ignore = "benchmark-style test; run manually for stage metrics"]
async fn benchmark_portfolio_vs_standard_250() {
    const N: usize = 250;
    let app = app_for_test();

    async fn run_series(app: &Router, mut base: Value, use_portfolio: bool, n: usize) -> Value {
        if let Some(params) = base.get_mut("params").and_then(Value::as_object_mut) {
            params.insert("include_svg".to_string(), Value::Bool(false));
            params.insert("time_limit_ms".to_string(), Value::from(2000));
            params.insert("restarts".to_string(), Value::from(2));
            if use_portfolio {
                params.insert(
                    "portfolio".to_string(),
                    serde_json::json!({
                        "enabled": true,
                        "deadline_ms": 2000,
                        "candidate_count": 2
                    }),
                );
            } else {
                params.remove("portfolio");
            }
        }

        let mut ok_runs: u64 = 0;
        let mut status_counts: std::collections::BTreeMap<String, u64> =
            std::collections::BTreeMap::new();
        let mut time_ms: Vec<f64> = Vec::new();
        let mut waste_percent: Vec<f64> = Vec::new();
        let mut sheets_used: Vec<f64> = Vec::new();
        let mut placeable_ratios: Vec<f64> = Vec::new();
        let mut full_placeable: u64 = 0;
        let mut timeout_reasons: std::collections::BTreeMap<String, u64> =
            std::collections::BTreeMap::new();

        for _ in 0..n {
            let body = serde_json::to_string(&base).unwrap();
            let (status, json) = post_json(app, "/v1/optimize", &body).await;
            *status_counts
                .entry(status.as_u16().to_string())
                .or_insert(0) += 1;

            if status == StatusCode::OK {
                ok_runs += 1;
                let summary = json.get("summary").cloned().unwrap_or(Value::Null);
                if let Some(v) = summary.get("time_ms").and_then(Value::as_f64) {
                    time_ms.push(v);
                }
                if let Some(v) = summary.get("waste_percent").and_then(Value::as_f64) {
                    waste_percent.push(v);
                }
                if let Some(v) = summary.get("used_stock_count").and_then(Value::as_f64) {
                    sheets_used.push(v);
                }
                if let Some(reason) = summary.get("timeout_reason").and_then(Value::as_str) {
                    *timeout_reasons.entry(reason.to_string()).or_insert(0) += 1;
                }

                let placed = json
                    .get("solutions")
                    .and_then(Value::as_array)
                    .map(|solutions| {
                        solutions
                            .iter()
                            .map(|s| {
                                s.get("placements")
                                    .and_then(Value::as_array)
                                    .map(|p| p.len())
                                    .unwrap_or(0)
                            })
                            .sum::<usize>()
                    })
                    .unwrap_or(0);
                let placeable_unplaced = json
                    .get("unplaced_items")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter(|item| {
                                item.get("reason")
                                    .and_then(Value::as_str)
                                    .map(|r| r != "oversized")
                                    .unwrap_or(false)
                            })
                            .count()
                    })
                    .unwrap_or(0);
                let placeable_total = placed + placeable_unplaced;
                let ratio = if placeable_total > 0 {
                    placed as f64 / placeable_total as f64
                } else {
                    1.0
                };
                placeable_ratios.push(ratio);
                if placeable_unplaced == 0 {
                    full_placeable += 1;
                }
            }
        }

        fn avg(vals: &[f64]) -> Option<f64> {
            if vals.is_empty() {
                None
            } else {
                Some(vals.iter().sum::<f64>() / vals.len() as f64)
            }
        }
        fn percentile(vals: &mut [f64], q: f64) -> Option<f64> {
            if vals.is_empty() {
                return None;
            }
            vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let idx = ((vals.len() - 1) as f64 * q) as usize;
            vals.get(idx).copied()
        }

        let mut time_sorted = time_ms.clone();
        let mut waste_sorted = waste_percent.clone();

        serde_json::json!({
            "runs": n,
            "ok_runs": ok_runs,
            "status_counts": status_counts,
            "avg_time_ms": avg(&time_ms),
            "p50_time_ms": percentile(&mut time_sorted, 0.50),
            "p95_time_ms": percentile(&mut time_sorted, 0.95),
            "avg_waste_percent": avg(&waste_percent),
            "p50_waste_percent": percentile(&mut waste_sorted, 0.50),
            "avg_sheets_used": avg(&sheets_used),
            "avg_placeable_placed_ratio": avg(&placeable_ratios),
            "full_placeable_rate": if ok_runs > 0 { Some(full_placeable as f64 / ok_runs as f64) } else { None::<f64> },
            "timeout_reasons": timeout_reasons,
        })
    }

    let base: Value = serde_json::from_str(MULTISHEET_OVERSIZED_REQUEST).unwrap();
    let standard = run_series(&app, base.clone(), false, N).await;
    let portfolio = run_series(&app, base, true, N).await;

    let report = serde_json::json!({
        "fixture": "tests/fixtures/multisheet_oversized.json",
        "standard": standard,
        "portfolio": portfolio,
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}

#[tokio::test]
#[ignore = "benchmark-style test; run manually for stage metrics"]
async fn benchmark_portfolio_vs_standard_250_qty_limit() {
    const N: usize = 250;
    let app = app_for_test();

    async fn run_series(app: &Router, mut base: Value, use_portfolio: bool, n: usize) -> Value {
        if let Some(params) = base.get_mut("params").and_then(Value::as_object_mut) {
            params.insert("include_svg".to_string(), Value::Bool(false));
            if use_portfolio {
                params.insert(
                    "portfolio".to_string(),
                    serde_json::json!({
                        "enabled": true,
                        "deadline_ms": 1200,
                        "candidate_count": 2
                    }),
                );
            } else {
                params.remove("portfolio");
            }
        }

        let mut ok_runs: u64 = 0;
        let mut status_counts: std::collections::BTreeMap<String, u64> =
            std::collections::BTreeMap::new();
        let mut time_ms: Vec<f64> = Vec::new();
        let mut waste_percent: Vec<f64> = Vec::new();
        let mut sheets_used: Vec<f64> = Vec::new();
        let mut placeable_ratios: Vec<f64> = Vec::new();
        let mut full_placeable: u64 = 0;
        let mut timeout_reasons: std::collections::BTreeMap<String, u64> =
            std::collections::BTreeMap::new();

        for _ in 0..n {
            let body = serde_json::to_string(&base).unwrap();
            let (status, json) = post_json(app, "/v1/optimize", &body).await;
            *status_counts
                .entry(status.as_u16().to_string())
                .or_insert(0) += 1;

            if status == StatusCode::OK {
                ok_runs += 1;
                let summary = json.get("summary").cloned().unwrap_or(Value::Null);
                if let Some(v) = summary.get("time_ms").and_then(Value::as_f64) {
                    time_ms.push(v);
                }
                if let Some(v) = summary.get("waste_percent").and_then(Value::as_f64) {
                    waste_percent.push(v);
                }
                if let Some(v) = summary.get("used_stock_count").and_then(Value::as_f64) {
                    sheets_used.push(v);
                }
                if let Some(reason) = summary.get("timeout_reason").and_then(Value::as_str) {
                    *timeout_reasons.entry(reason.to_string()).or_insert(0) += 1;
                }

                let placed = json
                    .get("solutions")
                    .and_then(Value::as_array)
                    .map(|solutions| {
                        solutions
                            .iter()
                            .map(|s| {
                                s.get("placements")
                                    .and_then(Value::as_array)
                                    .map(|p| p.len())
                                    .unwrap_or(0)
                            })
                            .sum::<usize>()
                    })
                    .unwrap_or(0);
                let placeable_unplaced = json
                    .get("unplaced_items")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter(|item| {
                                item.get("reason")
                                    .and_then(Value::as_str)
                                    .map(|r| r != "oversized")
                                    .unwrap_or(false)
                            })
                            .count()
                    })
                    .unwrap_or(0);
                let placeable_total = placed + placeable_unplaced;
                let ratio = if placeable_total > 0 {
                    placed as f64 / placeable_total as f64
                } else {
                    1.0
                };
                placeable_ratios.push(ratio);
                if placeable_unplaced == 0 {
                    full_placeable += 1;
                }
            }
        }

        fn avg(vals: &[f64]) -> Option<f64> {
            if vals.is_empty() {
                None
            } else {
                Some(vals.iter().sum::<f64>() / vals.len() as f64)
            }
        }
        fn percentile(vals: &mut [f64], q: f64) -> Option<f64> {
            if vals.is_empty() {
                return None;
            }
            vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let idx = ((vals.len() - 1) as f64 * q) as usize;
            vals.get(idx).copied()
        }

        let mut time_sorted = time_ms.clone();
        let mut waste_sorted = waste_percent.clone();

        serde_json::json!({
            "runs": n,
            "ok_runs": ok_runs,
            "status_counts": status_counts,
            "avg_time_ms": avg(&time_ms),
            "p50_time_ms": percentile(&mut time_sorted, 0.50),
            "p95_time_ms": percentile(&mut time_sorted, 0.95),
            "avg_waste_percent": avg(&waste_percent),
            "p50_waste_percent": percentile(&mut waste_sorted, 0.50),
            "avg_sheets_used": avg(&sheets_used),
            "avg_placeable_placed_ratio": avg(&placeable_ratios),
            "full_placeable_rate": if ok_runs > 0 { Some(full_placeable as f64 / ok_runs as f64) } else { None::<f64> },
            "timeout_reasons": timeout_reasons,
        })
    }

    let base: Value = serde_json::from_str(MULTISHEET_QTY_LIMIT_REQUEST).unwrap();
    let standard = run_series(&app, base.clone(), false, N).await;
    let portfolio = run_series(&app, base, true, N).await;

    let report = serde_json::json!({
        "fixture": "tests/fixtures/multisheet_qty_limit.json",
        "standard": standard,
        "portfolio": portfolio,
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}

#[tokio::test]
#[ignore = "probe helper for selecting benchmark scenario"]
async fn probe_standard_status_on_mdf_scenarios() {
    let app = app_for_test();
    let scenarios = [
        ("multisheet_qty_limit", MULTISHEET_QTY_LIMIT_REQUEST),
        ("multisheet_oversized", MULTISHEET_OVERSIZED_REQUEST),
    ];
    let time_limits = [1000_u64, 2000_u64, 5000_u64, 10000_u64];

    for (name, body) in scenarios {
        let base: Value = serde_json::from_str(body).unwrap();
        for tl in time_limits {
            let mut status_counts: std::collections::BTreeMap<String, u64> =
                std::collections::BTreeMap::new();
            for _ in 0..10 {
                let mut req = base.clone();
                if let Some(params) = req.get_mut("params").and_then(Value::as_object_mut) {
                    params.insert("include_svg".to_string(), Value::Bool(false));
                    params.insert("time_limit_ms".to_string(), Value::from(tl));
                    params.insert("restarts".to_string(), Value::from(2));
                    params.remove("portfolio");
                }
                let (status, _) =
                    post_json(&app, "/v1/optimize", &serde_json::to_string(&req).unwrap()).await;
                *status_counts
                    .entry(status.as_u16().to_string())
                    .or_insert(0) += 1;
            }
            println!("scenario={name}, time_limit_ms={tl}, statuses={status_counts:?}");
        }
    }
}

#[tokio::test]
#[ignore = "benchmark-style test; run manually for stage metrics"]
async fn benchmark_beam_vs_standard_250() {
    const N: usize = 250;
    let app = app_for_test();

    async fn run_series(
        app: &Router,
        mut base: Value,
        endpoint: &str,
        with_beam: bool,
        n: usize,
    ) -> Value {
        if let Some(params) = base.get_mut("params").and_then(Value::as_object_mut) {
            params.insert("include_svg".to_string(), Value::Bool(false));
            params.insert("time_limit_ms".to_string(), Value::from(2000));
            params.insert("restarts".to_string(), Value::from(2));
            if with_beam {
                params.insert(
                    "beam".to_string(),
                    serde_json::json!({
                        "enabled": true,
                        "deadline_ms": 2000,
                        "beam_width": 2,
                        "beam_depth": 2,
                        "branch_factor": 2
                    }),
                );
            } else {
                params.remove("beam");
            }
            // Ensure portfolio does not affect baseline comparison
            params.remove("portfolio");
        }

        let mut ok_runs: u64 = 0;
        let mut status_counts: std::collections::BTreeMap<String, u64> =
            std::collections::BTreeMap::new();
        let mut time_ms: Vec<f64> = Vec::new();
        let mut waste_percent: Vec<f64> = Vec::new();
        let mut sheets_used: Vec<f64> = Vec::new();
        let mut placeable_ratios: Vec<f64> = Vec::new();
        let mut full_placeable: u64 = 0;
        let mut timeout_reasons: std::collections::BTreeMap<String, u64> =
            std::collections::BTreeMap::new();

        for idx in 0..n {
            if idx % 25 == 0 {
                println!("progress endpoint={} run={}/{}", endpoint, idx, n);
            }
            let body = serde_json::to_string(&base).unwrap();
            let (status, json) = post_json(app, endpoint, &body).await;
            *status_counts
                .entry(status.as_u16().to_string())
                .or_insert(0) += 1;

            if status == StatusCode::OK {
                ok_runs += 1;
                let summary = json.get("summary").cloned().unwrap_or(Value::Null);
                if let Some(v) = summary.get("time_ms").and_then(Value::as_f64) {
                    time_ms.push(v);
                }
                if let Some(v) = summary.get("waste_percent").and_then(Value::as_f64) {
                    waste_percent.push(v);
                }
                if let Some(v) = summary.get("used_stock_count").and_then(Value::as_f64) {
                    sheets_used.push(v);
                }
                if let Some(reason) = summary.get("timeout_reason").and_then(Value::as_str) {
                    *timeout_reasons.entry(reason.to_string()).or_insert(0) += 1;
                }

                let placed = json
                    .get("solutions")
                    .and_then(Value::as_array)
                    .map(|solutions| {
                        solutions
                            .iter()
                            .map(|s| {
                                s.get("placements")
                                    .and_then(Value::as_array)
                                    .map(|p| p.len())
                                    .unwrap_or(0)
                            })
                            .sum::<usize>()
                    })
                    .unwrap_or(0);
                let placeable_unplaced = json
                    .get("unplaced_items")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter(|item| {
                                item.get("reason")
                                    .and_then(Value::as_str)
                                    .map(|r| r != "oversized")
                                    .unwrap_or(false)
                            })
                            .count()
                    })
                    .unwrap_or(0);
                let placeable_total = placed + placeable_unplaced;
                let ratio = if placeable_total > 0 {
                    placed as f64 / placeable_total as f64
                } else {
                    1.0
                };
                placeable_ratios.push(ratio);
                if placeable_unplaced == 0 {
                    full_placeable += 1;
                }
            }
        }

        fn avg(vals: &[f64]) -> Option<f64> {
            if vals.is_empty() {
                None
            } else {
                Some(vals.iter().sum::<f64>() / vals.len() as f64)
            }
        }
        fn percentile(vals: &mut [f64], q: f64) -> Option<f64> {
            if vals.is_empty() {
                return None;
            }
            vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let idx = ((vals.len() - 1) as f64 * q) as usize;
            vals.get(idx).copied()
        }

        let mut time_sorted = time_ms.clone();
        let mut waste_sorted = waste_percent.clone();

        serde_json::json!({
            "endpoint": endpoint,
            "runs": n,
            "ok_runs": ok_runs,
            "status_counts": status_counts,
            "avg_time_ms": avg(&time_ms),
            "p50_time_ms": percentile(&mut time_sorted, 0.50),
            "p95_time_ms": percentile(&mut time_sorted, 0.95),
            "avg_waste_percent": avg(&waste_percent),
            "p50_waste_percent": percentile(&mut waste_sorted, 0.50),
            "avg_sheets_used": avg(&sheets_used),
            "avg_placeable_placed_ratio": avg(&placeable_ratios),
            "full_placeable_rate": if ok_runs > 0 { Some(full_placeable as f64 / ok_runs as f64) } else { None::<f64> },
            "timeout_reasons": timeout_reasons,
        })
    }

    let base: Value = serde_json::from_str(MULTISHEET_OVERSIZED_REQUEST).unwrap();
    let standard = run_series(&app, base.clone(), "/v1/optimize", false, N).await;
    let beam = run_series(&app, base, "/v1/optimize/beam", true, N).await;

    let report = serde_json::json!({
        "fixture": "tests/fixtures/multisheet_oversized.json",
        "standard": standard,
        "beam": beam,
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}

#[tokio::test]
#[ignore = "benchmark-style test; run manually for stage metrics"]
async fn benchmark_alns_vs_standard_250() {
    const N: usize = 250;
    let app = app_for_test();

    async fn run_series(
        app: &Router,
        mut base: Value,
        endpoint: &str,
        with_alns: bool,
        n: usize,
    ) -> Value {
        if let Some(params) = base.get_mut("params").and_then(Value::as_object_mut) {
            params.insert("include_svg".to_string(), Value::Bool(false));
            params.insert("restarts".to_string(), Value::from(2));
            if with_alns {
                params.insert("time_limit_ms".to_string(), Value::from(3000));
                params.insert(
                    "alns".to_string(),
                    serde_json::json!({
                        "enabled": true,
                        "deadline_ms": 3000,
                        "iterations": 24,
                        "segment_size": 6,
                        "temperature_start": 1.0,
                        "temperature_end": 0.12,
                        "reaction_factor": 0.3
                    }),
                );
            } else {
                params.insert("time_limit_ms".to_string(), Value::from(2000));
                params.remove("alns");
            }
            params.remove("portfolio");
            params.remove("beam");
        }

        let mut ok_runs: u64 = 0;
        let mut status_counts: std::collections::BTreeMap<String, u64> =
            std::collections::BTreeMap::new();
        let mut time_ms: Vec<f64> = Vec::new();
        let mut waste_percent: Vec<f64> = Vec::new();
        let mut sheets_used: Vec<f64> = Vec::new();
        let mut placeable_ratios: Vec<f64> = Vec::new();
        let mut full_placeable: u64 = 0;
        let mut timeout_reasons: std::collections::BTreeMap<String, u64> =
            std::collections::BTreeMap::new();

        for idx in 0..n {
            if idx % 25 == 0 {
                println!("progress endpoint={} run={}/{}", endpoint, idx, n);
            }
            let body = serde_json::to_string(&base).unwrap();
            let (status, json) = post_json(app, endpoint, &body).await;
            *status_counts
                .entry(status.as_u16().to_string())
                .or_insert(0) += 1;

            if status == StatusCode::OK {
                ok_runs += 1;
                let summary = json.get("summary").cloned().unwrap_or(Value::Null);
                if let Some(v) = summary.get("time_ms").and_then(Value::as_f64) {
                    time_ms.push(v);
                }
                if let Some(v) = summary.get("waste_percent").and_then(Value::as_f64) {
                    waste_percent.push(v);
                }
                if let Some(v) = summary.get("used_stock_count").and_then(Value::as_f64) {
                    sheets_used.push(v);
                }
                if let Some(reason) = summary.get("timeout_reason").and_then(Value::as_str) {
                    *timeout_reasons.entry(reason.to_string()).or_insert(0) += 1;
                }

                let placed = json
                    .get("solutions")
                    .and_then(Value::as_array)
                    .map(|solutions| {
                        solutions
                            .iter()
                            .map(|s| {
                                s.get("placements")
                                    .and_then(Value::as_array)
                                    .map(|p| p.len())
                                    .unwrap_or(0)
                            })
                            .sum::<usize>()
                    })
                    .unwrap_or(0);
                let placeable_unplaced = json
                    .get("unplaced_items")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter(|item| {
                                item.get("reason")
                                    .and_then(Value::as_str)
                                    .map(|r| r != "oversized")
                                    .unwrap_or(false)
                            })
                            .count()
                    })
                    .unwrap_or(0);
                let placeable_total = placed + placeable_unplaced;
                let ratio = if placeable_total > 0 {
                    placed as f64 / placeable_total as f64
                } else {
                    1.0
                };
                placeable_ratios.push(ratio);
                if placeable_unplaced == 0 {
                    full_placeable += 1;
                }
            }
        }

        fn avg(vals: &[f64]) -> Option<f64> {
            if vals.is_empty() {
                None
            } else {
                Some(vals.iter().sum::<f64>() / vals.len() as f64)
            }
        }
        fn percentile(vals: &mut [f64], q: f64) -> Option<f64> {
            if vals.is_empty() {
                return None;
            }
            vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let idx = ((vals.len() - 1) as f64 * q) as usize;
            vals.get(idx).copied()
        }

        let mut time_sorted = time_ms.clone();
        let mut waste_sorted = waste_percent.clone();

        serde_json::json!({
            "endpoint": endpoint,
            "runs": n,
            "ok_runs": ok_runs,
            "status_counts": status_counts,
            "avg_time_ms": avg(&time_ms),
            "p50_time_ms": percentile(&mut time_sorted, 0.50),
            "p95_time_ms": percentile(&mut time_sorted, 0.95),
            "avg_waste_percent": avg(&waste_percent),
            "p50_waste_percent": percentile(&mut waste_sorted, 0.50),
            "avg_sheets_used": avg(&sheets_used),
            "avg_placeable_placed_ratio": avg(&placeable_ratios),
            "full_placeable_rate": if ok_runs > 0 { Some(full_placeable as f64 / ok_runs as f64) } else { None::<f64> },
            "timeout_reasons": timeout_reasons,
        })
    }

    let base: Value = serde_json::from_str(MULTISHEET_OVERSIZED_REQUEST).unwrap();
    let standard = run_series(&app, base.clone(), "/v1/optimize", false, N).await;
    let alns = run_series(&app, base, "/v1/optimize/alns", true, N).await;

    let report = serde_json::json!({
        "fixture": "tests/fixtures/multisheet_oversized.json",
        "standard": standard,
        "alns": alns,
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}

#[tokio::test]
async fn vacuum_packs_a_single_load_in_both_directions_without_rotating() {
    // Two rows would be 1250 mm high. A non-slicing arrangement uses only
    // 1050 x 1050 mm with a full 50 mm between each neighbouring pair.
    let app = app_for_test();
    for (width, height, axis) in [(1050, 1100, "width"), (1100, 1050, "height")] {
        for (direction, qty) in [("optimal", 2), (axis, 2), ("optimal", 1), (axis, 1)] {
            let body = serde_json::json!({
                "units": "mm",
                "stock": [{ "id":"table", "width_mm":width, "height_mm":height, "qty":qty }],
                "items": [
                    { "id":"a", "width_mm":600, "height_mm":400, "qty":2,
                      "rotation":"forbid", "pattern_direction":"none" },
                    { "id":"b", "width_mm":400, "height_mm":600, "qty":2,
                      "rotation":"forbid", "pattern_direction":"none" }
                ],
                "params":{
                    "kerf_mm":50, "spacing_mm":0, "objective":"min_waste",
                    "trim_mm":{"left":0,"right":0,"top":0,"bottom":0},
                    "layout_mode":"vacuum_table", "vacuum":{"direction":direction},
                    "include_svg":true
                }
            });
            let (status, json) = post_json(&app, "/v1/optimize", &body.to_string()).await;
            assert_eq!(status, StatusCode::OK, "{json}");
            assert_eq!(json["summary"]["used_stock_count"], 1);
            let summary = &json["summary"]["vacuum"];
            assert_eq!(summary["chosen_direction"], axis);
            assert_eq!(summary["strategy"], "width_first_nested");
            assert_eq!(summary["placed_count"], 4);
            assert_eq!(summary["unplaced_count"], 0);
            let placements = json["solutions"][0]["placements"].as_array().unwrap();
            let svg = json["artifacts"]["svg"].as_str().unwrap();
            let mut ids = Vec::new();
            for (i, p) in placements.iter().enumerate() {
                let id = p["item_id"].as_str().unwrap();
                ids.push((id, p["instance"].as_u64().unwrap()));
                assert_eq!(p["rotated"], false);
                let x = p["x_mm"].as_f64().unwrap();
                let y = p["y_mm"].as_f64().unwrap();
                let w = p["width_mm"].as_f64().unwrap();
                let h = p["height_mm"].as_f64().unwrap();
                assert_eq!(
                    (w, h),
                    if id == "a" {
                        (600.0, 400.0)
                    } else {
                        (400.0, 600.0)
                    }
                );
                assert!(x >= 0.0 && x + w <= width as f64);
                assert!(y >= 0.0 && y + h <= height as f64);
                assert!(svg.contains(&placement_rect_snippet(p).unwrap()));
                for q in &placements[..i] {
                    let dx = x - q["x_mm"].as_f64().unwrap();
                    let dy = y - q["y_mm"].as_f64().unwrap();
                    assert!(
                        dx >= q["width_mm"].as_f64().unwrap() + 50.0
                            || -dx >= w + 50.0
                            || dy >= q["height_mm"].as_f64().unwrap() + 50.0
                            || -dy >= h + 50.0
                    );
                }
            }
            ids.sort_unstable();
            assert_eq!(ids, [("a", 1), ("a", 2), ("b", 1), ("b", 2)]);
        }
    }
}

fn mixed_rotation_order() -> Value {
    let parts = [
        (130, 320, "allow_90"),
        (360, 320, "forbid"),
        (140, 260, "allow_90"),
        (280, 120, "forbid"),
        (200, 290, "forbid"),
        (120, 140, "forbid"),
        (240, 90, "allow_90"),
        (1000, 1000, "forbid"),
    ];
    let items = parts
        .iter()
        .enumerate()
        .map(|(i, &(w, h, rotation))| {
            serde_json::json!({
                "id":format!("part{i}"),"width_mm":w,"height_mm":h,
                "qty":1,"rotation":rotation,"pattern_direction":"none"
            })
        })
        .collect::<Vec<_>>();
    serde_json::json!({
        "units":"mm",
        "params":{
            "objective":"min_sheets", "layout_mode":"nested", "engine":"heuristic",
            "retry_strategy":"disabled", "cut_quality":"fast", "seed":6678623,
            "kerf_mm":0, "spacing_mm":0, "trim_mm":{"left":0,"right":0,"top":0,"bottom":0},
            "group_shift":{"enabled":true, "debug_artifacts":true}
        },
        "stock":[{"id":"board","width_mm":500,"height_mm":700,"qty":0}],
        "items":items
    })
}

#[tokio::test]
async fn nested_recovers_last_piece_and_reports_only_the_real_oversize() {
    let app = app_for_test();
    for qty in [0, 1] {
        let mut req = mixed_rotation_order();
        req["stock"][0]["qty"] = qty.into();
        let (status, response) = post_json(&app, "/v1/optimize", &req.to_string()).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        let summary = &response["summary"];
        assert_eq!(summary["used_stock_count"], 1);
        assert_eq!(response["solutions"].as_array().unwrap().len(), 1);
        let missed = response["unplaced_items"].as_array().unwrap();
        assert_eq!(missed.len(), 1);
        assert_eq!(missed[0]["reason"], "oversized");
        assert_eq!(missed[0]["item_id"], "part7");
        let winner = &summary["candidate_selection"];
        assert_eq!(winner["source"], "placement_refinement");
        assert_eq!(winner["winner_used_stock_count"], 1);
        assert_eq!(
            winner["winner_waste_area_mm2"],
            summary["total_waste_area_mm2"]
        );
        assert!(summary["remnant"].is_object());
        let artifacts = &response["artifacts"];
        for key in ["svg", "group_shift_before_svg", "group_shift_diff_svg"] {
            assert!(artifacts[key].as_str().unwrap().contains("<svg"));
        }
        let placed = response["solutions"][0]["placements"].as_array().unwrap();
        assert_eq!(placed.len(), 7);
        let mut used = 0.0;
        for item in &req["items"].as_array().unwrap()[..7] {
            let p = placed.iter().find(|p| p["item_id"] == item["id"]).unwrap();
            assert_eq!(p["instance"], 1);
            if item["rotation"] == "forbid" {
                assert_eq!(p["rotated"], false);
            }
            used += item["width_mm"].as_f64().unwrap() * item["height_mm"].as_f64().unwrap();
            assert!(artifacts["svg"]
                .as_str()
                .unwrap()
                .contains(&placement_rect_snippet(p).unwrap()));
        }
        assert_eq!(
            summary["total_waste_area_mm2"].as_f64(),
            Some(500.0 * 700.0 - used)
        );
    }
}

#[tokio::test]
async fn smart_retry_keeps_default_and_explicit_guillotine_cuttable() {
    for default in [true, false] {
        let mut req = mixed_rotation_order();
        req["params"]["retry_strategy"] = "smart".into();
        if default {
            req["params"].as_object_mut().unwrap().remove("layout_mode");
        } else {
            req["params"]["layout_mode"] = "guillotine".into();
        }
        let result = crate::optimizer::optimize_request(
            serde_json::from_value(req).unwrap(),
            &AppConfig::from_env(),
        )
        .await
        .unwrap();
        assert_eq!(
            result.summary.layout_mode,
            crate::models::LayoutMode::Guillotine
        );
        assert_eq!(result.unplaced_items.len(), 1);
        assert_eq!(result.solutions.len(), 2);
        assert!(result
            .solutions
            .iter()
            .all(|s| crate::packing::valid_sheet(s, 0.0, true)));
    }
}

#[tokio::test]
async fn full_width_piece_keeps_legacy_edge_clearance_per_mode() {
    let app = app_for_test();
    for (mode, placed) in [("nested", 1), ("guillotine", 1), ("vacuum_table", 2)] {
        let mut req = mixed_rotation_order();
        req["params"]["layout_mode"] = mode.into();
        req["params"]["kerf_mm"] = 5.into();
        req["params"].as_object_mut().unwrap().remove("group_shift");
        req["items"] = serde_json::json!([
            {"id":"wide","width_mm":500,"height_mm":100,"qty":1,"rotation":"forbid","pattern_direction":"none"},
            {"id":"small","width_mm":100,"height_mm":100,"qty":1,"rotation":"forbid","pattern_direction":"none"}
        ]);
        let (status, response) = post_json(&app, "/v1/optimize", &req.to_string()).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(
            response["solutions"][0]["placements"]
                .as_array()
                .unwrap()
                .len(),
            placed
        );
        if placed == 1 {
            assert_eq!(response["unplaced_items"][0]["item_id"], "wide");
            assert_eq!(response["unplaced_items"][0]["reason"], "oversized");
        }
    }
}

#[tokio::test]
async fn smart_ga_retry_cannot_use_an_unsliceable_one_sheet_pinwheel() {
    for default in [true, false] {
        let mut req = serde_json::json!({
            "units":"mm",
            "params":{
                "engine":"ga","ga_profile":"fast","ga_override":{"epochs":10},
                "objective":"min_waste","restarts":1,"seed":978,
                "time_limit_ms":1200,"retry_strategy":"smart","max_retry_attempts":2,
                "trim_mm":{"left":0,"right":0,"top":0,"bottom":0},
                "kerf_mm":0,"spacing_mm":0
            },
            "stock":[{"id":"board","width_mm":500,"height_mm":500,"qty":2}],
            "items":[
                {"id":"a","width_mm":300,"height_mm":200,"qty":2,"rotation":"forbid","pattern_direction":"none"},
                {"id":"b","width_mm":200,"height_mm":300,"qty":2,"rotation":"forbid","pattern_direction":"none"}
            ]
        });
        if !default {
            req["params"]["layout_mode"] = "guillotine".into();
        }
        let result = crate::optimizer::optimize_request(
            serde_json::from_value(req.clone()).unwrap(),
            &AppConfig::from_env(),
        )
        .await
        .unwrap();
        assert_eq!(
            result.summary.layout_mode,
            crate::models::LayoutMode::Guillotine
        );
        let retry = result.summary.retry.unwrap();
        assert_eq!(retry.attempts, 2);
        assert_eq!(retry.strategies, ["maxrects_cut_tree"]);
        assert!(result.unplaced_items.is_empty());
        assert_eq!(result.solutions.len(), 2);
        assert!(result
            .solutions
            .iter()
            .all(|s| crate::packing::valid_sheet(s, 0., true)));
        req["params"]["layout_mode"] = "nested".into();
        let other = crate::optimizer::optimize_request(
            serde_json::from_value(req).unwrap(),
            &AppConfig::from_env(),
        )
        .await
        .unwrap();
        assert_eq!(other.solutions.len(), 1);
        assert!(other.unplaced_items.is_empty());
        assert!(!crate::packing::sliceable(
            &other.solutions[0].placements,
            0.
        ));
    }
}

fn repeated_id_request(mode: &str, algorithm: &str) -> Value {
    let mut body = serde_json::json!({
        "units": "mm",
        "stock": [{"id":"table","width_mm":1000,"height_mm":1000,"qty":1}],
        "items": [
            {"id":"A","width_mm":600,"height_mm":700,"qty":1,"rotation":"forbid","pattern_direction":"none"},
            {"id":"A","width_mm":600,"height_mm":700,"qty":1,"rotation":"forbid","pattern_direction":"none"},
            {"id":"B","width_mm":1000,"height_mm":300,"qty":1,"rotation":"forbid","pattern_direction":"none"}
        ],
        "params": {
            "layout_mode":mode,"kerf_mm":0,"spacing_mm":0,"seed":7,
            "trim_mm":{"left":0,"right":0,"top":0,"bottom":0},"objective":"min_sheets",
            "include_svg":true, "engine":"heuristic","retry_strategy":"disabled"
        }
    });
    if mode == "vacuum_table" {
        body["params"]["vacuum"] = serde_json::json!({"direction":"width","algorithm":algorithm});
    }
    body
}

#[tokio::test]
async fn repeated_ids_keep_placed_and_missing_copies_distinct() {
    let app = app_for_test();
    for (mode, algorithm) in [
        ("vacuum_table", "standard"),
        ("vacuum_table", "min_film"),
        ("nested", ""),
        ("guillotine", ""),
    ] {
        let body = repeated_id_request(mode, algorithm);
        let (status, data) = post_json(&app, "/v1/optimize", &body.to_string()).await;
        assert_eq!(status, StatusCode::OK, "{data}");
        let placed = data["solutions"][0]["placements"].as_array().unwrap();
        let pending = data["unplaced_items"].as_array().unwrap();
        assert_eq!((placed.len(), pending.len()), (2, 1), "{mode} {algorithm}");
        assert_eq!(pending[0]["reason"], "qty_limit");
        let mut keys: Vec<_> = placed
            .iter()
            .chain(pending)
            .map(|p| {
                (
                    p["item_id"].as_str().unwrap(),
                    p["instance"].as_u64().unwrap(),
                )
            })
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, [("A", 1), ("A", 2), ("B", 1)]);
        if mode == "vacuum_table" {
            assert_eq!(data["summary"]["vacuum"]["unplaced_count"], 1);
            assert_eq!(data["summary"]["vacuum"]["placed_count"], 2);
        }
    }
}

#[tokio::test]
async fn repeated_ids_keep_their_own_geometry_and_rotation_after_an_oversized_row() {
    let app = app_for_test();
    for mode in ["nested", "guillotine", "vacuum_table"] {
        let mut body = repeated_id_request(mode, "min_film");
        body["items"] = serde_json::json!([
            {"id":"A","width_mm":1250,"height_mm":80,"qty":2,"rotation":"forbid","pattern_direction":"none"},
            {"id":"B","width_mm":50,"height_mm":120,"qty":1,"rotation":"forbid","pattern_direction":"none"},
            {"id":"A","width_mm":260,"height_mm":170,"qty":2,"rotation":"allow_90","pattern_direction":"none"},
            {"id":"A","width_mm":480,"height_mm":200,"qty":1,"rotation":"allow_90","pattern_direction":"along_width"}
        ]);
        let (status, data) = post_json(&app, "/v1/optimize", &body.to_string()).await;
        assert_eq!(status, StatusCode::OK, "{data}");
        let missing = data["unplaced_items"].as_array().unwrap();
        assert_eq!(missing.len(), 2);
        for (i, p) in missing.iter().enumerate() {
            assert_eq!(p["reason"], "oversized");
            assert_eq!(p["item_id"], "A");
            assert_eq!(p["instance"], i + 1);
        }
        let mut ids = Vec::new();
        for p in data["solutions"][0]["placements"].as_array().unwrap() {
            let k = p["instance"].as_u64().unwrap();
            let id = p["item_id"].as_str().unwrap();
            let rotated = p["rotated"].as_bool().unwrap();
            let (mut w, mut h) = match (id, k) {
                ("B", 1) => (50., 120.),
                ("A", 3 | 4) => (260., 170.),
                ("A", 5) => {
                    assert!(!rotated);
                    assert_eq!(p["pattern_direction"], "along_width");
                    (480., 200.)
                }
                _ => panic!("unexpected placement {p}"),
            };
            if rotated {
                std::mem::swap(&mut w, &mut h);
            }
            assert_eq!(p["width_mm"].as_f64(), Some(w));
            assert_eq!(p["height_mm"].as_f64(), Some(h));
            ids.push((id, k));
        }
        ids.sort_unstable();
        assert_eq!(ids, [("A", 3), ("A", 4), ("A", 5), ("B", 1)]);
    }
}

#[test]
fn validation_checks_the_total_before_assigning_copy_numbers() {
    let mut body = repeated_id_request("nested", "");
    body["items"][0]["qty"] = u32::MAX.into();
    let req = serde_json::from_value(body).unwrap();
    let limits = crate::validation::ValidationLimits {
        max_instances: 5000,
        max_stock_types: 50,
    };
    let err = crate::validation::validate_request(&req, &limits).unwrap_err();
    assert_eq!(err.error_code, "CONSTRAINT_ERROR");
    assert_eq!(
        err.details.unwrap()["total_instances"],
        u64::from(u32::MAX) + 2
    );
}

#[tokio::test]
async fn mixed_retry_keeps_the_requested_material_objective() {
    let app = app_for_test();
    for mode in ["nested", "guillotine"] {
        for (objective, sheets, waste) in
            [("min_waste", 2, 400_000.), ("min_sheets", 1, 1_400_000.)]
        {
            let body = serde_json::json!({
                "units":"mm",
                "params":{
                    "layout_mode":mode,"kerf_mm":0,"spacing_mm":0,
                    "trim_mm":{"left":0,"right":0,"top":0,"bottom":0},
                    "seed":12,"objective":objective,"engine":"heuristic","retry_strategy":"smart",
                    "ga_profile":"fast","ga_override":{"epochs":1},"restarts":1,
                    "time_limit_ms":500,"max_retry_attempts":2,"include_svg":false
                },
                "stock":[{"id":"small","width_mm":1000,"height_mm":1000},
                         {"id":"large","width_mm":3000,"height_mm":1000}],
                "items":[{"id":"p","width_mm":800,"height_mm":1000,"qty":2,
                          "rotation":"forbid","pattern_direction":"none"}]
            });
            let (status, json) = post_json(&app, "/v1/optimize", &body.to_string()).await;
            assert_eq!(status, StatusCode::OK, "{json}");
            assert_eq!(json["summary"]["used_stock_count"], sheets, "{json}");
            assert_eq!(json["summary"]["total_waste_area_mm2"], waste);
            assert!(json.get("unplaced_items").is_none());
            assert_eq!(
                json["solutions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| s["placements"].as_array().unwrap().len())
                    .sum::<usize>(),
                2
            );
        }
    }
}

#[tokio::test]
async fn oversized_rows_do_not_disable_packing_or_shift_instances() {
    let app = app_for_test();
    for algorithm in ["standard", "min_film"] {
        for split in [true, false] {
            let mut rows = vec![
                serde_json::json!({
                    "id":"a","width_mm":2000,"height_mm":2000,"qty":if split {1} else {511},
                    "rotation":"forbid","pattern_direction":"none"
                });
                if split { 511 } else { 1 }
            ];
            for (id, w, h) in [("a", 600, 400), ("b", 400, 600)] {
                rows.push(serde_json::json!({
                    "id":id,"width_mm":w,"height_mm":h,"qty":2,
                    "rotation":"forbid","pattern_direction":"none"
                }));
            }
            let body = serde_json::json!({
                "units":"mm",
                "stock":[{"id":"table","width_mm":1050,"height_mm":1100,"qty":1}],
                "items":rows,
                "params":{
                    "kerf_mm":50,"spacing_mm":0,"objective":"min_waste",
                    "trim_mm":{"left":0,"right":0,"top":0,"bottom":0},
                    "layout_mode":"vacuum_table","vacuum":{"direction":"width","algorithm":algorithm},
                    "include_svg":false
                }
            });
            let (status, json) = post_json(&app, "/v1/optimize", &body.to_string()).await;
            assert_eq!(status, StatusCode::OK, "{status}");
            assert_eq!(json["summary"]["used_stock_count"], 1);
            let mut placed: Vec<_> = json["solutions"][0]["placements"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| {
                    (
                        p["item_id"].as_str().unwrap(),
                        p["instance"].as_u64().unwrap(),
                    )
                })
                .collect();
            placed.sort_unstable();
            assert_eq!(placed, [("a", 512), ("a", 513), ("b", 1), ("b", 2)]);
            let mut missed: Vec<_> = json["unplaced_items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| {
                    assert_eq!(p["item_id"], "a");
                    p["instance"].as_u64().unwrap()
                })
                .collect();
            missed.sort_unstable();
            assert_eq!(missed, (1..=511).collect::<Vec<_>>());
        }
    }
}

#[tokio::test]
async fn mixed_uses_each_small_stock_once_before_opening_a_larger_sheet() {
    let app = app_for_test();
    for mode in ["nested", "guillotine"] {
        for objective in ["min_sheets", "min_waste"] {
            let body = serde_json::json!({
                "units":"mm",
                "params":{
                    "layout_mode":mode,"kerf_mm":2.5,"spacing_mm":0.5,
                    "trim_mm":{"left":1.5,"right":8.5,"top":2,"bottom":2},
                    "seed":7,"objective":objective,"engine":"heuristic","retry_strategy":"disabled",
                    "include_svg":true
                },
                "stock":[{"id":"large","width_mm":1510,"height_mm":1004},
                         {"id":"small","width_mm":1010,"height_mm":1004,"qty":1},
                         {"id":"tight","width_mm":808,"height_mm":1004,"qty":3}],
                "items":[{"id":"p","width_mm":800,"height_mm":997,"qty":3,
                          "rotation":"forbid","pattern_direction":"none"}]
            });
            let (status, json) = post_json(&app, "/v1/optimize", &body.to_string()).await;
            assert_eq!(status, StatusCode::OK, "{json}");
            assert!(json.get("unplaced_items").is_none());
            assert_eq!(json["summary"]["used_stock_count"], 3);
            let mut ids = json["solutions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| {
                    (
                        s["stock_id"].as_str().unwrap(),
                        s["index"].as_u64().unwrap(),
                    )
                })
                .collect::<Vec<_>>();
            ids.sort_unstable();
            assert_eq!(ids, [("large", 0), ("large", 1), ("small", 0)]);
            assert_eq!(json["summary"]["total_waste_area_mm2"], 1_607_200.);
        }
    }
}

#[tokio::test]
async fn mixed_recovery_measures_waste_and_keeps_the_sheet_limit() {
    let app = app_for_test();
    for mode in ["nested", "guillotine"] {
        for objective in ["min_sheets", "min_waste"] {
            for retry in ["disabled", "smart"] {
                for (width, placed, waste) in [(1500, 1, 200_000.), (1600, 2, 0.)] {
                    let body = serde_json::json!({
                        "units":"mm",
                        "params":{
                            "layout_mode":mode,"kerf_mm":0,"spacing_mm":0,
                            "trim_mm":{"left":0,"right":0,"top":0,"bottom":0},
                            "seed":12,"objective":objective,"engine":"heuristic","retry_strategy":retry,
                            "ga_profile":"fast","ga_override":{"epochs":1},"restarts":1,
                            "time_limit_ms":500,"max_retry_attempts":2,"include_svg":true
                        },
                        "stock":[{"id":"small","width_mm":1000,"height_mm":1000,"qty":1},
                                 {"id":"large","width_mm":width,"height_mm":1000}],
                        "items":[{"id":"p","width_mm":800,"height_mm":1000,"qty":2,
                                  "rotation":"forbid","pattern_direction":"none"}]
                    });
                    let (status, json) = post_json(&app, "/v1/optimize", &body.to_string()).await;
                    assert_eq!(status, StatusCode::OK, "{json}");
                    assert_eq!(
                        json["summary"]["used_stock_count"], 1,
                        "{objective} {retry} {width}"
                    );
                    assert_eq!(json["summary"]["total_waste_area_mm2"], waste);
                    let sheet = &json["solutions"][0];
                    assert_eq!(
                        sheet["stock_id"],
                        if placed == 2 { "large" } else { "small" }
                    );
                    assert_eq!(sheet["placements"].as_array().unwrap().len(), placed);
                    if placed == 1 {
                        assert_eq!(json["unplaced_items"][0]["reason"], "qty_limit");
                        assert_ne!(
                            json["unplaced_items"][0]["instance"],
                            sheet["placements"][0]["instance"]
                        );
                    } else {
                        assert!(json.get("unplaced_items").is_none());
                    }
                }
            }
        }
    }
}

#[tokio::test]
async fn mixed_retry_compares_the_final_assignments() {
    let app = app_for_test();
    let mut baseline = None;
    for retry in ["disabled", "smart"] {
        let items: Vec<_> = [
            (1035, 770, 1),
            (585, 970, 2),
            (1060, 425, 1),
            (635, 975, 1),
            (590, 835, 2),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (w, h, n))| {
            serde_json::json!({
                "id":format!("part{i}"),"width_mm":w,"height_mm":h,"qty":n,
                "rotation":if i==0 {"forbid"}else{"allow_90"},
                "pattern_direction":if i==0 {"along_width"}else{"none"}
            })
        })
        .collect();
        let body = serde_json::json!({
            "units":"mm",
            "params":{"layout_mode":"guillotine","kerf_mm":0,"spacing_mm":0,
                      "trim_mm":{"left":0,"right":0,"top":0,"bottom":0},
                      "seed":2980254,"objective":"min_waste","engine":"heuristic",
                      "cut_quality":"fast","include_svg":false,"time_limit_ms":800,
                      "restarts":1,"retry_strategy":retry,"max_retry_attempts":3},
            "stock":[{"id":"sheet","width_mm":1200,"height_mm":2400},
                     {"id":"larger","width_mm":1800,"height_mm":2750}],
            "items":items
        });
        let (status, json) = post_json(&app, "/v1/optimize", &body.to_string()).await;
        assert_eq!(status, StatusCode::OK, "{json}");
        assert!(json.get("unplaced_items").is_none());
        let waste = json["summary"]["total_waste_area_mm2"].as_f64().unwrap();
        if let Some(first) = baseline {
            assert!(waste <= first);
            assert!(json["summary"]["retry"]["attempts"].as_u64().unwrap() > 1);
        } else {
            baseline = Some(waste);
        }
    }
}
