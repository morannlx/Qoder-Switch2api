//! OpenAI / Anthropic 兼容反代网关（每个档位一个实例）。

use axum::{
    body::Body,
    extract::State,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::mpsc;
use tower_http::cors::{Any, CorsLayer};

use crate::chat::TokenUsage;
use crate::chat::{normalize_model_key, stream_chat, ChatEvent, ChatRequest};
use crate::info::fetch_model_list;
use crate::state::AppState;
use crate::usage::{record_usage, usage_stats, UsageRecord};

const DEFAULT_MODELS: &[(&str, &str)] = &[("auto", "Auto（默认）"), ("lite", "Lite")];

pub fn create_gateway(edition_value: &str, state: Arc<AppState>) -> Router {
    let edition_value = edition_value.to_string();
    Router::new()
        .route("/healthz", get(healthz))
        .route("/v1/models", get(list_models))
        .route("/v1/chat/completions", post(chat_completions))
        .route("/v1/responses", post(responses))
        .route("/v1/messages", post(messages))
        .route("/v1/messages/count_tokens", post(count_tokens))
        .route("/usage-stats", get(usage_stats_handler))
        .layer(axum::middleware::from_fn_with_state(
            (state.clone(), edition_value.clone()),
            auth_middleware,
        ))
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers(Any),
        )
        .with_state((state, edition_value))
}

async fn auth_middleware(
    State((state, edition_value)): State<(Arc<AppState>, String)>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let config = state.proxy_config(&edition_value).await;
    if config.api_key.is_empty() {
        return next.run(req).await;
    }
    let is_messages = req.uri().path().starts_with("/v1/messages");
    let headers = req.headers();
    let header_token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim_start_matches("Bearer ").trim().to_string())
        .or_else(|| {
            headers
                .get("x-api-key")
                .and_then(|v| v.to_str().ok())
                .map(|v| v.to_string())
        })
        .unwrap_or_default();
    if header_token == config.api_key {
        next.run(req).await
    } else if is_messages {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "type": "error", "error": { "type": "authentication_error", "message": "API Key 无效" } })),
        )
            .into_response()
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": { "message": "API Key 无效", "type": "invalid_api_key", "code": "invalid_api_key", "status": 401 } })),
        )
            .into_response()
    }
}

async fn healthz(State((state, edition_value)): State<(Arc<AppState>, String)>) -> Json<Value> {
    let counts = state.accounts.read().await.counts();
    let accounts = if edition_value == "domestic" {
        counts["proxyDomestic"].as_i64().unwrap_or(0)
    } else {
        counts["proxyInternational"].as_i64().unwrap_or(0)
    };
    Json(json!({
        "ok": true,
        "edition": edition_value,
        "accounts": accounts,
    }))
}

async fn usage_stats_handler(State((state, edition_value)): State<(Arc<AppState>, String)>) -> Json<Value> {
    let _ = state;
    Json(serde_json::to_value(usage_stats(Some(&edition_value))).unwrap_or_default())
}

async fn list_models(State((state, edition_value)): State<(Arc<AppState>, String)>) -> Json<Value> {
    let config = state.proxy_config(&edition_value).await;
    let mut models: Vec<Value> = DEFAULT_MODELS
        .iter()
        .map(|(id, name)| {
            json!({
                "id": id,
                "object": "model",
                "created": now_secs(),
                "owned_by": "qoder",
                "display_name": name,
            })
        })
        .collect();

    // 上游模型列表（有账号时尝试）
    let (edition, account) = {
        let mut accounts = state.accounts.write().await;
        let account = accounts.pick(&edition_value, &config.account_group);
        let edition = state.effective_edition(&edition_value).await;
        (edition, account)
    };
    if let Some(account) = account {
        if let Ok(upstream) = fetch_model_list(&edition, &account).await {
            for m in upstream {
                let id = m.get("id").and_then(|v| v.as_str()).unwrap_or("");
                if !id.is_empty() && !models.iter().any(|x| x.get("id").and_then(|v| v.as_str()) == Some(id)) {
                    models.push(json!({
                        "id": id,
                        "object": "model",
                        "created": now_secs(),
                        "owned_by": "qoder",
                        "display_name": m.get("displayName").and_then(|v| v.as_str()).unwrap_or(id),
                    }));
                }
            }
        }
    }
    for id in &config.extra_models {
        if !models.iter().any(|x| x.get("id").and_then(|v| v.as_str()) == Some(id.as_str())) {
            models.push(json!({
                "id": id,
                "object": "model",
                "created": now_secs(),
                "owned_by": "qoder",
                "display_name": id,
            }));
        }
    }
    Json(json!({ "object": "list", "data": models.iter().map(|m| model_entry(m, &edition_value)).collect::<Vec<Value>>() }))
}

/// 上游 model_config 声明的是 180000（见 chat.rs 的 legacy 模板）。
/// ZCode 的上下文条 = contextUsed / contextWindow，窗口取自 provider 配置里
/// 该模型的 properties.contextWindow；网关这边先把同一个数广播出去。
const MODEL_CONTEXT_WINDOW: i64 = 180_000;
const MODEL_MAX_OUTPUT: i64 = 32_768;

/// 容量限制时的网关内重试。
///
/// 上游这类限流通常只持续几秒（retryAfterSeconds 常见 30s 以内，实际往往更短）。
/// 如果立刻把 503 甩给客户端，ZCode 重试 3 次后放弃，用户看到的就是"一直失败"。
/// 网关在这里多扛几轮，把短暂抖动吸收掉，客户端无感。
const CAPACITY_RETRY_ROUNDS: usize = 3;
const CAPACITY_RETRY_DELAY_MS: u64 = 4000;

/// /v1/models 的单条记录：兼容各家客户端的字段拼写。
/// capabilities.vision / supports_vision / input_modalities / limit.context 都是
/// 同一份事实的不同写法，一并给出，客户端读哪种都能拿到。
fn model_entry(model: &Value, edition_value: &str) -> Value {
    let id = model.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let name = model
        .get("display_name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(id);
    let vision = model.get("isVl").and_then(|v| v.as_bool()).unwrap_or(true);
    let reasoning = model.get("isReasoning").and_then(|v| v.as_bool()).unwrap_or(false);
    let inputs = if vision { json!(["text", "image"]) } else { json!(["text"]) };
    // 上下文：取上游支持的最大档（contextMaxTokens，如 1M）；maxInputTokens
    // 只是默认 200K 档的输入预算，写它会让客户端在 180K 就以为满了
    let ctx = model
        .get("contextMaxTokens")
        .and_then(|v| v.as_i64())
        .filter(|v| *v > 0)
        .or_else(|| model.get("maxInputTokens").and_then(|v| v.as_i64()).filter(|v| *v > 0))
        .unwrap_or(MODEL_CONTEXT_WINDOW);
    let mut entry = json!({
        "id": id,
        "object": "model",
        "created": model.get("created").cloned().unwrap_or_else(|| json!(now_secs())),
        "owned_by": model.get("owned_by").and_then(|v| v.as_str()).unwrap_or("qoder"),
        "display_name": name,
        "name": name,
        // 上下文窗口：各家拼写不同，全部给出
        "context_length": ctx,
        "max_input_tokens": ctx,
        "max_output_tokens": MODEL_MAX_OUTPUT,
        "max_completion_tokens": MODEL_MAX_OUTPUT,
        "limit": { "context": ctx, "output": MODEL_MAX_OUTPUT },
        "capabilities": { "vision": vision, "tool_calls": true, "reasoning": reasoning },
        "supports_vision": vision,
        "supports_tool_calls": true,
        "supports_reasoning": reasoning,
        "input_modalities": inputs,
        "output_modalities": ["text"],
        "modalities": { "input": inputs, "output": ["text"] },
        "edition": edition_value,
    });
    // 倍率：priceFactor 是数值，credits 是 workbuddy 形状的展示串
    let free = model.get("isFree").and_then(|v| v.as_bool()).unwrap_or(false);
    if let Some(factor) = model.get("priceFactor").and_then(|v| v.as_f64()) {
        let credits = if free {
            "x0.00".to_string()
        } else {
            format!("x{:.2}", factor)
        };
        entry["credits"] = json!(credits);
        entry["price_factor"] = json!(factor);
    }
    if let Some(orig) = model.get("originalPriceFactor").and_then(|v| v.as_f64()) {
        entry["original_price_factor"] = json!(orig);
    }
    if free {
        entry["is_free"] = json!(true);
    }
    if model.get("isDefault").and_then(|v| v.as_bool()).unwrap_or(false) {
        entry["is_default"] = json!(true);
    }
    if let Some(efforts) = model.get("reasoningEfforts").and_then(|v| v.as_array()) {
        if !efforts.is_empty() {
            entry["reasoning_efforts"] = json!(efforts);
        }
    }
    if let Some(def) = model.get("defaultEffort").and_then(|v| v.as_str()) {
        entry["reasoning_default_effort"] = json!(def);
    }
    if let Some(can) = model.get("canDisableThinking").and_then(|v| v.as_bool()) {
        entry["reasoning_can_disable"] = json!(can);
    }
    entry
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/* ---------------- 账号选择与上游调用 ---------------- */

struct UpstreamResult {
    account_id: String,
    account_name: String,
    events: Vec<ChatEvent>,
}

/// 上游失败时保留最后尝试的账号，用于用量归因（避免「未知账号」）
struct UpstreamFailure {
    status: StatusCode,
    message: String,
    account_id: String,
    account_name: String,
}

fn account_display_name(account: &crate::account::Account) -> String {
    for value in [
        &account.name,
        &account.email,
        &account.phone,
        &account.label,
        &account.uid,
        &account.id,
    ] {
        if !value.is_empty() {
            return value.clone();
        }
    }
    "未知账号".to_string()
}

fn alias_key(raw: &str) -> Option<&'static str> {
    let value = raw.trim().to_ascii_lowercase();
    let exact = match value.as_str() {
        "auto" => "auto",
        "lite" => "lite",
        "qmodel_38max" => "qmodel_38max",
        "qfmodel" => "qfmodel",
        "qmodel_latest" => "qmodel_latest",
        "qmodel" => "qmodel",
        "q37fmodel" => "q37fmodel",
        "dmodel" => "dmodel",
        "dfmodel" => "dfmodel",
        "gmodel" => "gmodel",
        "gfmodel" => "gfmodel",
        "gm51model" => "gm51model",
        "kmodel_latest" => "kmodel_latest",
        "kmodel" => "kmodel",
        "mmodel" => "mmodel",
        _ => "",
    };
    if !exact.is_empty() {
        return Some(exact);
    }
    let normalized = value
        .trim_start_matches("qoder/")
        .trim_start_matches("qoder:")
        .trim_start_matches("qoder-")
        .replace([' ', '_'], "-");
    match normalized.as_str() {
        "qwen3.8-max" | "qwen-3.8-max" | "qwen38max" => Some("qmodel_38max"),
        "qwen3.8-flash" | "qwen-3.8-flash" => Some("qfmodel"),
        "qwen3.7-max" | "qwen-3.7-max" => Some("qmodel_latest"),
        "qwen3.7-plus" | "qwen-3.7-plus" => Some("qmodel"),
        "qwen3.7-flash" | "qwen-3.7-flash" => Some("q37fmodel"),
        "deepseek-v4-pro" | "deepseek-4-pro" | "deepseek-v4" | "deepseek-pro" => Some("dmodel"),
        "deepseek-flash" | "deepseek-chat" | "deepseek-v3" => Some("dfmodel"),
        "glm-5.3" | "glm5.3" => Some("gmodel"),
        "glm-5.3-flash" | "glm5.3-flash" => Some("gfmodel"),
        "glm-5.2" | "glm5.2" => Some("gm51model"),
        "kimi-k3" => Some("kmodel_latest"),
        "kimi-k2.8-preview" | "kimi-k2.8" => Some("kmodel"),
        "minimax-m3.1-flash" | "minimax" => Some("mmodel"),
        _ => None,
    }
}

/// 客户端常发 display name 或带 effort 后缀，上游需要 model key
fn resolve_model_request(raw: &str) -> (String, Option<String>) {
    let value = raw.trim();
    if value.is_empty() {
        return ("auto".into(), None);
    }
    if let Some(key) = alias_key(value) {
        return (key.into(), None);
    }
    let lower = value.to_ascii_lowercase();
    for suffix in ["xhigh", "high", "medium", "low", "max"] {
        for separator in [' ', '-', '_'] {
            let pattern = format!("{}{}", separator, suffix);
            if let Some(base) = lower.strip_suffix(&pattern) {
                if let Some(key) = alias_key(base) {
                    let effort = if suffix == "xhigh" { "xhigh" } else { suffix };
                    return (key.into(), Some(effort.into()));
                }
            }
        }
    }
    (value.to_string(), None)
}

/// 统计口径的模型归并键（供 usage 聚合用）。
///
/// 用户可能用 `deepseek-flash`、`DeepSeek-Flash` 或 `dfmodel` 指同一个模型，
/// 按原始字符串分组会在统计里裂成好几条。这里统一解析成上游 key 作为分组键。
pub fn stats_model_key(raw: &str) -> String {
    resolve_model_request(raw).0
}

/// 上游 key → 展示名，供统计里显示可读名字（解析不出时原样返回）
pub fn stats_model_label(key: &str) -> String {
    match key {
        "auto" => "Auto",
        "lite" => "Lite",
        "qmodel_38max" => "Qwen3.8-Max",
        "qfmodel" => "Qwen3.8-Flash",
        "qmodel_latest" => "Qwen3.7-Max",
        "qmodel" => "Qwen3.7-Plus",
        "q37fmodel" => "Qwen3.7-Flash",
        "dmodel" => "DeepSeek-V4-Pro",
        "dfmodel" => "DeepSeek-Flash",
        "gmodel" => "GLM-5.3",
        "gfmodel" => "GLM-5.3-Flash",
        "gm51model" => "GLM-5.2",
        "kmodel_latest" => "Kimi-K3",
        "kmodel" => "Kimi-K2.8",
        "mmodel" => "MiniMax",
        other => other,
    }
    .to_string()
}

/// 带轮转和重试的上游调用
async fn run_with_account(
    state: &Arc<AppState>,
    edition_value: &str,
    model: &str,
    req_messages: &[Value],
    tools: Option<Value>,
    image_urls: Vec<String>,
    api: &str,
    reasoning_effort: Option<String>,
    thinking_type: Option<String>,
    thinking_budget: Option<i64>,
) -> Result<UpstreamResult, UpstreamFailure> {
    let max_attempts = CAPACITY_RETRY_ROUNDS * 3;
    let mut last_error = "没有可用账号".to_string();
    let mut last_status = StatusCode::SERVICE_UNAVAILABLE;
    let mut last_account: Option<(String, String)> = None;
    let (upstream_model, suffix_effort) = resolve_model_request(model);
    let effective_effort = reasoning_effort.clone().or(suffix_effort);

    // 容量限制时排除刚失败的账号：按额度分档会一直选中同一个号，反复撞同一堵墙
    let mut tried_ids: Vec<String> = Vec::new();
    for attempt in 0..max_attempts {
        let (edition, account) = {
            let mut accounts = state.accounts.write().await;
            let config = state.proxy_config(edition_value).await;
            let account = accounts.pick_excluding(edition_value, &config.account_group, &tried_ids);
            let edition = state.effective_edition(edition_value).await;
            (edition, account)
        };
        let Some(account) = account else {
            // 首次就选不到账号：确实没有可用账号；重试时选不到：说明前面有真实上游错误，透传
            if attempt > 0 && last_error != "没有可用账号" {
                let (account_id, account_name) = last_account.clone().unwrap_or_default();
                return Err(UpstreamFailure {
                    status: last_status,
                    message: last_error,
                    account_id,
                    account_name,
                });
            }
            return Err(UpstreamFailure {
                status: StatusCode::SERVICE_UNAVAILABLE,
                message: format!(
                    "没有可用的{}账号：请先在账号管理页添加账号，或检查账号状态/冷却",
                    crate::editions::edition_of(edition_value).label
                ),
                account_id: String::new(),
                account_name: "无可用账号".into(),
            });
        };
        last_account = Some((account.id.clone(), account_display_name(&account)));
        tried_ids.push(account.id.clone());

        // token 临期且有刷新令牌时先续期
        let needs_refresh = account
            .token_expire_at
            .map(|t| t < crate::crypto::now_ms() + 5 * 60 * 1000)
            .unwrap_or(false)
            && !account.refresh_token.is_empty();
        if needs_refresh {
            crate::account::try_refresh_account(&state.accounts, &account.id).await;
        }
        let account = state.accounts.read().await.get(&account.id).cloned().unwrap_or(account);

        let req = ChatRequest {
            account: account.clone(),
            model: upstream_model.clone(),
            messages: req_messages.to_vec(),
            tools: tools.clone(),
            reasoning_effort: effective_effort.clone(),
            thinking_type: thinking_type.clone(),
            thinking_budget,
            image_urls: image_urls.clone(),
            workspace_root: String::new(),
            timeout_ms: 300_000,
        };

        let mut events = Vec::new();
        let mut failed: Option<String> = None;
        let mut stream = Box::pin(stream_chat(req, edition));
        while let Some(event) = stream.next().await {
            match event {
                ChatEvent::Error(e) => {
                    failed = Some(e);
                    break;
                }
                other => events.push(other),
            }
        }
        drop(stream);

        match failed {
            None => {
                state.accounts.write().await.mark_success(&account.id);
                return Ok(UpstreamResult {
                    account_id: account.id.clone(),
                    account_name: account_display_name(&account),
                    events,
                });
            }
            Some(err) => {
                let status_code = parse_status_code(&err);
                // 请求/模型本身的错误：换号也不会成功，也不能把健康账号打进冷却
                if matches!(status_code, 400 | 404 | 413 | 415 | 422) {
                    let message = format!(
                        "{}（模型 {} 拒绝了请求，已停止重试；请检查上下文长度、工具/参数兼容性或更换模型）",
                        err, model
                    );
                    return Err(UpstreamFailure {
                        status: StatusCode::from_u16(status_code).unwrap_or(StatusCode::BAD_REQUEST),
                        message,
                        account_id: account.id.clone(),
                        account_name: account_display_name(&account),
                    });
                }
                // 容量/排队限制（403 + RESOURCE_LIMIT）不是鉴权失败、与账号健康无关：
                // 不冷却账号、不续 token，换号继续试，最终报 503 而不是 403
                if status_code == 403 && is_capacity_limited(&err) {
                    last_error = format!(
                        "上游容量不足：模型 {} 当前不可用（{}）",
                        model,
                        if capacity_detail(&err).is_empty() { "请稍后重试".into() } else { capacity_detail(&err) }
                    );
                    last_status = StatusCode::SERVICE_UNAVAILABLE;
                    // 网关内部消化短暂限流：等一小段再换号重试，别让客户端看到 503
                    if attempt + 1 < max_attempts {
                        tokio::time::sleep(std::time::Duration::from_millis(CAPACITY_RETRY_DELAY_MS)).await;
                        tried_ids.clear();
                    }
                    continue;
                }
                {
                    let mut accounts = state.accounts.write().await;
                    accounts.mark_failure(&account.id, status_code, &err);
                }
                if status_code == 401 || status_code == 403 {
                    let refreshed = crate::account::try_refresh_account(&state.accounts, &account.id).await;
                    if refreshed && attempt == 0 {
                        let account2 = state.accounts.read().await.get(&account.id).cloned().unwrap();
                        let req = ChatRequest {
                            account: account2.clone(),
                            model: upstream_model.clone(),
                            messages: req_messages.to_vec(),
                            tools: tools.clone(),
                            reasoning_effort: effective_effort.clone(),
                            thinking_type: thinking_type.clone(),
                            thinking_budget,
                            image_urls: image_urls.clone(),
                            workspace_root: String::new(),
                            timeout_ms: 300_000,
                        };
                        let mut retry_events = Vec::new();
                        let mut retry_failed = None;
                        let mut stream = Box::pin(stream_chat(req, state.effective_edition(edition_value).await));
                        while let Some(event) = stream.next().await {
                            match event {
                                ChatEvent::Error(e) => {
                                    retry_failed = Some(e);
                                    break;
                                }
                                other => retry_events.push(other),
                            }
                        }
                        drop(stream);
                        if retry_failed.is_none() {
                            state.accounts.write().await.mark_success(&account.id);
                            return Ok(UpstreamResult {
                                account_id: account.id.clone(),
                                account_name: account_display_name(&account),
                                events: retry_events,
                            });
                        }
                        last_error = retry_failed.unwrap_or_default();
                    } else {
                        last_error = err;
                    }
                } else {
                    last_error = err;
                }
                last_status = if (400..600).contains(&status_code) {
                    StatusCode::from_u16(status_code).unwrap_or(StatusCode::BAD_GATEWAY)
                } else {
                    StatusCode::BAD_GATEWAY
                };
            }
        }
    }
    let (account_id, account_name) = last_account.unwrap_or_default();
    Err(UpstreamFailure {
        status: last_status,
        message: last_error,
        account_id,
        account_name,
    })
}

/// 上游 403 是否其实是「容量/排队限制」而非鉴权失败。
///
/// Qoder 对资源受限模型返回 HTTP 403 + body.code 10605 / subCode RESOURCE_LIMIT，
/// body 里有 isQueued / queueCount / serviceAvailable / waitTime。这类错误：
///  - 不是鉴权问题（token 完全有效）；
///  - 换号可能有用（不同账号容量池不同）；
///  - 等一会儿会恢复（serviceAvailable 回到 true）。
///
/// 之前把所有 403 都当鉴权失败：先续 token（无用），再把账号打进冷却，
/// 最后把 403 原样透传 —— ZCode 见到 403 判定 auth_failed 且 retryable=false，
/// 整个 provider 被弃用，连别的模型也跟着不可用。
fn is_capacity_limited(err: &str) -> bool {
    err.contains("RESOURCE_LIMIT")
        || err.contains("\"code\":\"10605\"")
        || err.contains("\"code\": \"10605\"")
        || err.contains("isQueued\":true")
        || err.contains("isQueued\": true")
        || err.contains("serviceAvailable\":false")
        || err.contains("serviceAvailable\": false")
        || err.contains("queueType")
}

/// 从上游 403 文本里取出排队信息，给用户一句能看懂的话
fn capacity_detail(err: &str) -> String {
    let pick = |key: &str| -> Option<String> {
        let idx = err.find(&format!("\"{}\":", key))?;
        let rest = &err[idx + key.len() + 3..];
        let rest = rest.trim_start();
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            None
        } else {
            Some(digits)
        }
    };
    let queued = err.contains("isQueued\":true") || err.contains("isQueued\": true");
    let mut parts = Vec::new();
    if queued {
        if let Some(c) = pick("queueCount") {
            parts.push(format!("排队 {} 个请求", c));
        }
    }
    if let Some(w) = pick("waitTime") {
        parts.push(format!("预计等待 {}s", w));
    }
    if let Some(r) = pick("retryAfterSeconds") {
        parts.push(format!("{}s 后可重试", r));
    }
    parts.join("，")
}

fn parse_status_code(err: &str) -> u16 {
    // 形如 "HTTP 401: ..." 或 "上游 HTTP 401"
    if let Some(rest) = err.split("HTTP ").nth(1) {
        let digits: String = rest.chars().take(3).collect();
        if let Ok(n) = digits.parse::<u16>() {
            return n;
        }
    }
    0
}

fn aggregate(events: &[ChatEvent]) -> (String, String, Vec<Value>, Option<TokenUsage>) {
    let mut content = String::new();
    let mut reasoning = String::new();
    let mut tool_calls: Vec<Value> = Vec::new();
    let mut usage: Option<TokenUsage> = None;
    for event in events {
        match event {
            ChatEvent::Content(t) => content.push_str(t),
            ChatEvent::Reasoning(t) => reasoning.push_str(t),
            ChatEvent::ToolCalls(tc) => tool_calls = merge_tool_calls(tool_calls, tc),
            ChatEvent::Usage(u) => usage = Some(u.clone()),
            _ => {}
        }
    }
    (content, reasoning, tool_calls, usage)
}

fn merge_tool_calls(acc: Vec<Value>, incoming: &Value) -> Vec<Value> {
    let mut list = acc;
    let items = match incoming {
        Value::Array(arr) => arr.clone(),
        other => vec![other.clone()],
    };
    for call in items {
        let index = call.get("index").and_then(|v| v.as_u64()).unwrap_or(list.len() as u64) as usize;
        while list.len() <= index {
            list.push(json!({ "index": list.len(), "id": "", "type": "function", "function": { "name": "", "arguments": "" } }));
        }
        let target = &mut list[index];
        if let Some(obj) = target.as_object_mut() {
            if let Some(id) = call.get("id").and_then(|v| v.as_str()) {
                if !id.is_empty() {
                    obj.insert("id".into(), json!(id));
                }
            }
            if let Some(t) = call.get("type").and_then(|v| v.as_str()) {
                obj.insert("type".into(), json!(t));
            }
            if let Some(function) = call.get("function").and_then(|v| v.as_object()) {
                let entry = obj.entry("function").or_insert_with(|| json!({ "name": "", "arguments": "" }));
                if let Some(name) = function.get("name").and_then(|v| v.as_str()) {
                    if !name.is_empty() {
                        entry["name"] = json!(name);
                    }
                }
                if let Some(args) = function.get("arguments").and_then(|v| v.as_str()) {
                    let existing = entry.get("arguments").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    entry["arguments"] = json!(format!("{}{}", existing, args));
                }
            }
        }
    }
    list
}

fn estimate_tokens(messages: &[Value]) -> i64 {
    let mut chars = 0usize;
    for m in messages {
        if let Some(content) = m.get("content") {
            chars += content.to_string().len();
        }
    }
    (chars / 4) as i64
}

/// 上游未返回 usage 时使用估算，且保证 total = prompt + completion
fn token_totals(usage: Option<&TokenUsage>, messages: &[Value], content: &str) -> (i64, i64, i64) {
    let prompt = usage.map(|u| u.prompt_tokens).unwrap_or_else(|| estimate_tokens(messages));
    let completion = usage
        .map(|u| u.completion_tokens)
        .unwrap_or_else(|| estimate_tokens(&[json!({ "role": "assistant", "content": content })]));
    let total = usage
        .map(|u| if u.total_tokens > 0 { u.total_tokens } else { prompt + completion })
        .unwrap_or(prompt + completion);
    (prompt, completion, total)
}

/// OpenAI 形状的 usage 块（流式收尾帧与非流式响应共用）。
///
/// prompt_tokens 按 OpenAI 语义**含**缓存命中部分，命中数同时写进
/// prompt_tokens_details.cached_tokens —— ZCode / Cherry Studio / LobeChat
/// 都从这里读 cacheReads，读不到就当成「没有缓存」，上下文条与命中率都不对。
fn chat_usage(usage: Option<&TokenUsage>, messages: &[Value], content: &str) -> Value {
    let (prompt, completion, total) = token_totals(usage, messages, content);
    let cached = usage.map(|u| u.cached_tokens.max(0).min(prompt)).unwrap_or(0);
    let mut block = json!({
        "prompt_tokens": prompt,
        "completion_tokens": completion,
        "total_tokens": total,
    });
    if cached > 0 {
        block["prompt_tokens_details"] = json!({ "cached_tokens": cached });
        // 兼容别名：部分客户端只认下面两种拼写
        block["cache_read_input_tokens"] = json!(cached);
        block["cached_tokens"] = json!(cached);
    }
    let reasoning = usage.map(|u| u.reasoning_tokens).unwrap_or(0);
    if reasoning > 0 {
        block["completion_tokens_details"] = json!({ "reasoning_tokens": reasoning });
    }
    block
}

/// Anthropic 形状的 usage 块。
///
/// Anthropic 的 input_tokens 是**未命中缓存**的那部分，客户端把
/// input + cache_read + cache_creation 三者相加才是整段上下文。上游给的是
/// OpenAI 语义（prompt_tokens 已包含缓存命中），直接照抄会让上下文看起来
/// 是实际的两倍，所以要减掉命中部分。
fn anthropic_usage(usage: Option<&TokenUsage>, messages: &[Value], content: &str) -> Value {
    let (prompt, completion, _) = token_totals(usage, messages, content);
    let cached = usage.map(|u| u.cached_tokens.max(0).min(prompt)).unwrap_or(0);
    json!({
        "input_tokens": (prompt - cached).max(0),
        "output_tokens": completion,
        "cache_read_input_tokens": cached,
        "cache_creation_input_tokens": 0,
    })
}

/// Responses 形状的 usage 块：与 chat 同语义，命中数放 details
fn responses_usage(usage: Option<&TokenUsage>, messages: &[Value], content: &str) -> Value {
    let (prompt, completion, total) = token_totals(usage, messages, content);
    let cached = usage.map(|u| u.cached_tokens.max(0).min(prompt)).unwrap_or(0);
    json!({
        "input_tokens": prompt,
        "input_tokens_details": { "cached_tokens": cached },
        "output_tokens": completion,
        "output_tokens_details": { "reasoning_tokens": usage.map(|u| u.reasoning_tokens).unwrap_or(0) },
        "total_tokens": total,
    })
}

fn record(
    edition_value: &str,
    account_id: &str,
    account_name: &str,
    model: &str,
    usage: Option<&TokenUsage>,
    messages: &[Value],
    content: &str,
    api: &str,
    duration_ms: i64,
    success: bool,
    error: &str,
) {
    let prompt = usage.map(|u| u.prompt_tokens).unwrap_or_else(|| estimate_tokens(messages));
    let completion = usage
        .map(|u| u.completion_tokens)
        .unwrap_or_else(|| estimate_tokens(&[json!({ "role": "assistant", "content": content })]));
    record_usage(UsageRecord {
        ts: 0,
        edition: edition_value.to_string(),
        account_id: account_id.to_string(),
        account_name: account_name.to_string(),
        model: if model.is_empty() { "auto".into() } else { model.to_string() },
        prompt_tokens: prompt,
        completion_tokens: completion,
        total_tokens: usage
            .map(|u| if u.total_tokens > 0 { u.total_tokens } else { prompt + completion })
            .unwrap_or(prompt + completion),
        duration_ms,
        success,
        error: error.to_string(),
        api: api.to_string(),
    });
}

/* ---------------- Chat Completions ---------------- */

/// OpenAI Chat Completions 真流式：首个内容事件前允许换号，之后直接转发
async fn chat_stream(
    state: Arc<AppState>,
    edition_value: String,
    model: String,
    messages: Vec<Value>,
    tools: Option<Value>,
    image_urls: Vec<String>,
    reasoning_effort: Option<String>,
    thinking_type: Option<String>,
    thinking_budget: Option<i64>,
    want_usage: bool,
) -> Response {
    let (tx, rx) = mpsc::channel::<Result<String, std::io::Error>>(64);
    tokio::spawn(async move {
        let started_at = std::time::Instant::now();
        let completion_id = format!("chatcmpl-{}", uuid_simple());
        let created = now_secs();
        let (upstream_model, suffix_effort) = resolve_model_request(&model);
        let effective_effort = reasoning_effort.clone().or(suffix_effort);
        let mut last_error = "没有可用账号".to_string();
        let mut last_account = (String::new(), String::new());
        macro_rules! send_json {
            ($obj:expr) => {
                if tx.send(Ok(format!("data: {}\n\n", $obj.to_string()))).await.is_err() {
                    return;
                }
            };
        }
        macro_rules! role_chunk {
            () => {
                send_json!(json!({
                    "id": completion_id,
                    "object": "chat.completion.chunk",
                    "created": created,
                    "model": model,
                    "choices": [{ "index": 0, "delta": { "role": "assistant" }, "finish_reason": null }]
                }));
            };
        }
        let mut tried_ids: Vec<String> = Vec::new();
        for _attempt in 0..(CAPACITY_RETRY_ROUNDS * 3) {
            let (edition, account) = {
                let mut accounts = state.accounts.write().await;
                let config = state.proxy_config(&edition_value).await;
                let account = accounts.pick_excluding(&edition_value, &config.account_group, &tried_ids);
                let edition = state.effective_edition(&edition_value).await;
                (edition, account)
            };
            let Some(account) = account else { break; };
            last_account = (account.id.clone(), account_display_name(&account));
            tried_ids.push(account.id.clone());
            let mut current = account.clone();
            let expires_soon = current
                .token_expire_at
                .map(|t| t < crate::crypto::now_ms() + 5 * 60 * 1000)
                .unwrap_or(false);
            if expires_soon && !current.refresh_token.is_empty() {
                let _ = crate::account::try_refresh_account(&state.accounts, &current.id).await;
                if let Some(latest) = state.accounts.read().await.get(&current.id).cloned() {
                    current = latest;
                }
            }
            let mut started = false;
            let mut content = String::new();
            let mut usage: Option<TokenUsage> = None;
            let mut has_tools = false;
            let mut failed: Option<String> = None;
            let request = ChatRequest {
                account: current.clone(),
                model: upstream_model.clone(),
                messages: messages.clone(),
                tools: tools.clone(),
                reasoning_effort: effective_effort.clone(),
                thinking_type: thinking_type.clone(),
                thinking_budget,
                image_urls: image_urls.clone(),
                workspace_root: String::new(),
                timeout_ms: 300_000,
            };
            let mut stream = Box::pin(stream_chat(request, edition));
            while let Some(event) = stream.next().await {
                match event {
                    ChatEvent::Error(e) => {
                        failed = Some(e);
                        break;
                    }
                    ChatEvent::Content(t) => {
                        if !started {
                            role_chunk!();
                            started = true;
                        }
                        content.push_str(&t);
                        send_json!(json!({
                            "id": completion_id,
                            "object": "chat.completion.chunk",
                            "created": created,
                            "model": model,
                            "choices": [{ "index": 0, "delta": { "content": t }, "finish_reason": null }]
                        }));
                    }
                    ChatEvent::Reasoning(t) => {
                        if !started {
                            role_chunk!();
                            started = true;
                        }
                        send_json!(json!({
                            "id": completion_id,
                            "object": "chat.completion.chunk",
                            "created": created,
                            "model": model,
                            "choices": [{ "index": 0, "delta": { "reasoning_content": t }, "finish_reason": null }]
                        }));
                    }
                    ChatEvent::ToolCalls(tc) => {
                        if !started {
                            role_chunk!();
                            started = true;
                        }
                        has_tools = true;
                        send_json!(json!({
                            "id": completion_id,
                            "object": "chat.completion.chunk",
                            "created": created,
                            "model": model,
                            "choices": [{ "index": 0, "delta": { "tool_calls": tc }, "finish_reason": null }]
                        }));
                    }
                    ChatEvent::Usage(u) => usage = Some(u),
                    ChatEvent::Done => {}
                }
            }
            drop(stream);
            if failed.is_none() {
                state.accounts.write().await.mark_success(&current.id);
                if !started {
                    role_chunk!();
                }
                send_json!(json!({
                    "id": completion_id,
                    "object": "chat.completion.chunk",
                    "created": created,
                    "model": model,
                    "choices": [{ "index": 0, "delta": {}, "finish_reason": if has_tools { "tool_calls" } else { "stop" } }]
                }));
                // usage 收尾帧：OpenAI 的 include_usage 契约要求它在 finish 帧
                // 之后、[DONE] 之前，且 choices 必须为空。ZCode 等客户端只认
                // 这一帧来算上下文用量（contextUsed），缺了它上下文条就是空的。
                if want_usage {
                    send_json!(json!({
                        "id": completion_id,
                        "object": "chat.completion.chunk",
                        "created": created,
                        "model": model,
                        "choices": [],
                        "usage": chat_usage(usage.as_ref(), &messages, &content)
                    }));
                }
                let _ = tx.send(Ok("data: [DONE]\n\n".to_string())).await;
                record(
                    &edition_value,
                    &current.id,
                    &account_display_name(&current),
                    &model,
                    usage.as_ref(),
                    &messages,
                    &content,
                    "chat",
                    started_at.elapsed().as_millis() as i64,
                    true,
                    "",
                );
                return;
            }
            let error = failed.unwrap_or_default();
            let code = parse_status_code(&error);
            // 容量/排队限制（403 + RESOURCE_LIMIT）不是鉴权失败、与账号健康无关：
            // 不冷却、不续 token，换号继续试，最终报 503 而不是 403
            if code == 403 && is_capacity_limited(&error) {
                last_error = format!(
                    "上游容量不足：模型 {} 当前不可用（{}）",
                    model,
                    if capacity_detail(&error).is_empty() { "请稍后重试".into() } else { capacity_detail(&error) }
                );
                // 网关内部消化短暂限流：等一小段再换号重试
                if _attempt + 1 < 3 {
                    tokio::time::sleep(std::time::Duration::from_millis(CAPACITY_RETRY_DELAY_MS)).await;
                    tried_ids.clear();
                }
                continue;
            }
            state.accounts.write().await.mark_failure(&current.id, code, &error);
            if code == 401 || code == 403 {
                let _ = crate::account::try_refresh_account(&state.accounts, &current.id).await;
            }
            if started || matches!(code, 400 | 404 | 413 | 415 | 422) {
                send_json!(json!({ "error": { "message": error, "type": "api_error", "code": "upstream_error", "status": code } }));
                let _ = tx.send(Ok("data: [DONE]\n\n".to_string())).await;
                record(
                    &edition_value,
                    &current.id,
                    &account_display_name(&current),
                    &model,
                    usage.as_ref(),
                    &messages,
                    &content,
                    "chat",
                    started_at.elapsed().as_millis() as i64,
                    false,
                    &error,
                );
                return;
            }
            last_error = error;
        }
        send_json!(json!({ "error": { "message": last_error, "type": "api_error", "code": "upstream_error", "status": 502 } }));
        let _ = tx.send(Ok("data: [DONE]\n\n".to_string())).await;
        record(
            &edition_value,
            &last_account.0,
            &last_account.1,
            &model,
            None,
            &messages,
            "",
            "chat",
            started_at.elapsed().as_millis() as i64,
            false,
            &last_error,
        );
    });
    let stream = tokio_stream::wrappers::ReceiverStream::new(rx);
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache")
        .header("X-Accel-Buffering", "no")
        .body(Body::from_stream(stream))
        .unwrap()
}

async fn chat_completions(
    State((state, edition_value)): State<(Arc<AppState>, String)>,
    Json(body): Json<Value>,
) -> Response {
    let started = std::time::Instant::now();
    let model = body.get("model").and_then(|v| v.as_str()).unwrap_or("auto").trim().to_string();
    let want_stream = body.get("stream").and_then(|v| v.as_bool()).unwrap_or(false);
    let messages = normalize_messages(body.get("messages"));
    let image_urls = collect_image_urls(&messages);

    if want_stream {
        let want_usage = body
            .get("stream_options")
            .and_then(|v| v.get("include_usage"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        return chat_stream(
            state,
            edition_value,
            model,
            messages,
            body.get("tools").cloned(),
            image_urls,
            body.get("reasoning_effort").and_then(|v| v.as_str()).map(|v| v.to_string()),
            body.get("thinking").and_then(|v| v.get("type")).and_then(|v| v.as_str()).map(|v| v.to_string()),
            body.get("thinking").and_then(|v| v.get("budget_tokens")).and_then(|v| v.as_i64()),
            want_usage,
        )
        .await;
    }

    let result = run_with_account(
        &state,
        &edition_value,
        &normalize_model_key(&model),
        &messages,
        body.get("tools").cloned(),
        image_urls,
        "chat",
        body.get("reasoning_effort").and_then(|v| v.as_str()).map(|v| v.to_string()),
        body.get("thinking")
            .and_then(|v| v.get("type"))
            .and_then(|v| v.as_str())
            .map(|v| v.to_string()),
        body.get("thinking")
            .and_then(|v| v.get("budget_tokens"))
            .and_then(|v| v.as_i64()),
    )
    .await;
    let result = match result {
        Ok(r) => r,
        Err(failure) => {
            let message = failure.message;
            record(
                &edition_value,
                &failure.account_id,
                &failure.account_name,
                &model,
                None,
                &messages,
                "",
                "chat",
                started.elapsed().as_millis() as i64,
                false,
                &message,
            );
            return (failure.status, Json(json!({ "error": { "message": message, "type": "api_error", "code": "upstream_error" } }))).into_response();
        }
    };
    let (content, reasoning, tool_calls, usage) = aggregate(&result.events);
    let duration = started.elapsed().as_millis() as i64;
    let completion_id = format!("chatcmpl-{}", uuid_simple());
    let created = now_secs();

    if !want_stream {
        record(
            &edition_value,
            &result.account_id,
            &result.account_name,
            &model,
            usage.as_ref(),
            &messages,
            &content,
            "chat",
            duration,
            true,
            "",
        );
        let mut message = json!({
            "role": "assistant",
            "content": if content.is_empty() { Value::Null } else { json!(content) }
        });
        if !reasoning.is_empty() {
            message["reasoning_content"] = json!(reasoning);
        }
        if !tool_calls.is_empty() {
            message["tool_calls"] = json!(tool_calls);
        }
        let (prompt_tokens, completion_tokens, total_tokens) = token_totals(usage.as_ref(), &messages, &content);
        let _ = (prompt_tokens, completion_tokens, total_tokens);
        return Json(json!({
            "id": completion_id,
            "object": "chat.completion",
            "created": created,
            "model": model,
            "choices": [{
                "index": 0,
                "message": message,
                "finish_reason": if tool_calls.is_empty() { "stop" } else { "tool_calls" }
            }],
            "usage": chat_usage(usage.as_ref(), &messages, &content)
        }))
        .into_response();
    }
    unreachable!("want_stream handled above")
}

/* ---------------- Responses（Codex CLI） ---------------- */

async fn responses(
    State((state, edition_value)): State<(Arc<AppState>, String)>,
    Json(body): Json<Value>,
) -> Response {
    let started = std::time::Instant::now();
    let model = body.get("model").and_then(|v| v.as_str()).unwrap_or("auto").trim().to_string();
    let messages = responses_to_messages(&body);
    let image_urls = collect_image_urls(&messages);
    let result = run_with_account(
        &state,
        &edition_value,
        &normalize_model_key(&model),
        &messages,
        body.get("tools").cloned(),
        image_urls,
        "responses",
        None,
        None,
        None,
    )
    .await;
    let result = match result {
        Ok(r) => r,
        Err(failure) => {
            let message = failure.message;
            record(
                &edition_value,
                &failure.account_id,
                &failure.account_name,
                &model,
                None,
                &messages,
                "",
                "responses",
                started.elapsed().as_millis() as i64,
                false,
                &message,
            );
            return (failure.status, Json(json!({ "error": { "message": message, "type": "api_error", "code": "upstream_error" } }))).into_response();
        }
    };
    let (content, reasoning, tool_calls, usage) = aggregate(&result.events);
    let response_id = format!("resp-{}", uuid_simple());
    let created = now_secs();
    record(
        &edition_value,
        &result.account_id,
        &result.account_name,
        &model,
        usage.as_ref(),
        &messages,
        &content,
        "responses",
        started.elapsed().as_millis() as i64,
        true,
        "",
    );

    let mut output: Vec<Value> = Vec::new();
    if !reasoning.is_empty() {
        output.push(json!({ "type": "reasoning", "summary": [{ "type": "summary_text", "text": &reasoning }] }));
    }
    if !content.is_empty() {
        output.push(json!({ "type": "message", "role": "assistant", "content": [{ "type": "output_text", "text": &content, "annotations": [] }] }));
    }
    for tc in &tool_calls {
        output.push(json!({
            "type": "function_call",
            "id": tc.get("id").and_then(|v| v.as_str()).unwrap_or(""),
            "call_id": tc.get("id").and_then(|v| v.as_str()).unwrap_or(""),
            "name": tc.get("function").and_then(|f| f.get("name")).and_then(|v| v.as_str()).unwrap_or(""),
            "arguments": tc.get("function").and_then(|f| f.get("arguments")).and_then(|v| v.as_str()).unwrap_or("")
        }));
    }
    let (input_tokens, output_tokens, total_tokens) = token_totals(usage.as_ref(), &messages, &content);

    if body.get("stream").and_then(|v| v.as_bool()).unwrap_or(false) {
        let usage_json = json!({
            "input_tokens": input_tokens,
            "output_tokens": output_tokens,
            "total_tokens": total_tokens
        });
        let mut sse = String::new();
        sse.push_str(&format!(
            "event: response.created\ndata: {}\n\n",
            json!({ "type": "response.created", "response": { "id": &response_id, "status": "in_progress", "model": &model } })
        ));
        if !content.is_empty() {
            sse.push_str(&format!(
                "event: response.output_text.delta\ndata: {}\n\n",
                json!({ "type": "response.output_text.delta", "item_id": &response_id, "output_index": 0, "content_index": 0, "delta": &content })
            ));
        }
        sse.push_str(&format!(
            "event: response.completed\ndata: {}\n\n",
            json!({ "type": "response.completed", "response": { "id": &response_id, "status": "completed", "model": &model, "output": output, "usage": usage_json } })
        ));
        sse.push_str("data: [DONE]\n\n");
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/event-stream")
            .header(header::CACHE_CONTROL, "no-cache")
            .header("X-Accel-Buffering", "no")
            .body(Body::from(sse))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    Json(json!({
        "id": response_id,
        "object": "response",
        "created_at": created,
        "status": "completed",
        "model": model,
        "output": output,
        "usage": responses_usage(usage.as_ref(), &messages, &content)
    }))
    .into_response()
}

/* ---------------- Messages（Anthropic） ---------------- */

async fn count_tokens(Json(body): Json<Value>) -> Response {
    let messages = anthropic_to_messages(&body);
    let mut tokens = estimate_tokens(&messages);
    let extras = format!(
        "{}{}",
        body.get("system").map(|v| v.to_string()).unwrap_or_default(),
        body.get("tools").map(|v| v.to_string()).unwrap_or_default()
    );
    tokens += (extras.chars().count() / 4) as i64;
    Json(json!({ "input_tokens": tokens })).into_response()
}

async fn messages(
    State((state, edition_value)): State<(Arc<AppState>, String)>,
    Json(body): Json<Value>,
) -> Response {
    let started = std::time::Instant::now();
    let model = body.get("model").and_then(|v| v.as_str()).unwrap_or("auto").trim().to_string();
    let messages = anthropic_to_messages(&body);
    let image_urls = collect_image_urls(&messages);
    let tools = anthropic_tools_to_openai(body.get("tools"));
    let result = run_with_account(
        &state,
        &edition_value,
        &normalize_model_key(&model),
        &messages,
        tools,
        image_urls,
        "messages",
        None,
        None,
        None,
    )
    .await;
    let result = match result {
        Ok(r) => r,
        Err(failure) => {
            let message = failure.message;
            record(
                &edition_value,
                &failure.account_id,
                &failure.account_name,
                &model,
                None,
                &messages,
                "",
                "messages",
                started.elapsed().as_millis() as i64,
                false,
                &message,
            );
            return (failure.status, Json(json!({ "type": "error", "error": { "type": "api_error", "message": message } }))).into_response();
        }
    };
    let (content, reasoning, tool_calls, usage) = aggregate(&result.events);
    let msg_id = format!("msg-{}", uuid_simple());
    record(
        &edition_value,
        &result.account_id,
        &result.account_name,
        &model,
        usage.as_ref(),
        &messages,
        &content,
        "messages",
        started.elapsed().as_millis() as i64,
        true,
        "",
    );

    let mut content_blocks: Vec<Value> = Vec::new();
    if !reasoning.is_empty() {
        content_blocks.push(json!({ "type": "thinking", "thinking": &reasoning }));
    }
    if !content.is_empty() {
        content_blocks.push(json!({ "type": "text", "text": &content }));
    }
    for tc in &tool_calls {
        content_blocks.push(json!({
            "type": "tool_use",
            "id": tc.get("id").and_then(|v| v.as_str()).unwrap_or(""),
            "name": tc.get("function").and_then(|f| f.get("name")).and_then(|v| v.as_str()).unwrap_or(""),
            "input": safe_json(tc.get("function").and_then(|f| f.get("arguments")).and_then(|v| v.as_str()).unwrap_or("{}"))
        }));
    }
    if content_blocks.is_empty() {
        content_blocks.push(json!({ "type": "text", "text": "" }));
    }
    let stop_reason = if tool_calls.is_empty() { "end_turn" } else { "tool_use" };
    let anthropic_usage_block = anthropic_usage(usage.as_ref(), &messages, &content);

    if body.get("stream").and_then(|v| v.as_bool()).unwrap_or(false) {
        let mut sse = String::new();
        // message_start 的 usage 必须与 message_delta 同语义（input 为未命中
        // 缓存部分），否则 ZCode 的上下文累加器会把命中算两遍
        let start_usage = json!({
            "input_tokens": anthropic_usage_block["input_tokens"],
            "output_tokens": 0,
            "cache_read_input_tokens": anthropic_usage_block["cache_read_input_tokens"],
            "cache_creation_input_tokens": 0
        });
        sse.push_str(&format!(
            "event: message_start\ndata: {}\n\n",
            json!({
                "type": "message_start",
                "message": { "id": &msg_id, "type": "message", "role": "assistant", "model": &model, "content": [], "usage": start_usage }
            })
        ));
        for (index, block) in content_blocks.iter().enumerate() {
            sse.push_str(&format!(
                "event: content_block_start\ndata: {}\n\n",
                json!({ "type": "content_block_start", "index": index, "content_block": block })
            ));
            let delta = match block.get("type").and_then(|v| v.as_str()) {
                Some("text") => json!({ "type": "text_delta", "text": block.get("text").cloned().unwrap_or(json!("")) }),
                Some("thinking") => json!({ "type": "thinking_delta", "thinking": block.get("thinking").cloned().unwrap_or(json!("")) }),
                _ => json!({ "type": "input_json_delta", "partial_json": block.get("input").map(|v| v.to_string()).unwrap_or_default() }),
            };
            sse.push_str(&format!(
                "event: content_block_delta\ndata: {}\n\n",
                json!({ "type": "content_block_delta", "index": index, "delta": delta })
            ));
            sse.push_str(&format!(
                "event: content_block_stop\ndata: {}\n\n",
                json!({ "type": "content_block_stop", "index": index })
            ));
        }
        sse.push_str(&format!(
            "event: message_delta\ndata: {}\n\n",
            json!({ "type": "message_delta", "delta": { "stop_reason": stop_reason, "stop_sequence": null }, "usage": anthropic_usage_block })
        ));
        sse.push_str(&format!("event: message_stop\ndata: {}\n\n", json!({ "type": "message_stop" })));
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/event-stream")
            .header(header::CACHE_CONTROL, "no-cache")
            .header("X-Accel-Buffering", "no")
            .body(Body::from(sse))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }

    Json(json!({
        "id": msg_id,
        "type": "message",
        "role": "assistant",
        "model": model,
        "content": content_blocks,
        "stop_reason": stop_reason,
        "usage": anthropic_usage_block
    }))
    .into_response()
}

/* ---------------- 格式转换 ---------------- */

fn normalize_messages(messages: Option<&Value>) -> Vec<Value> {
    messages
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|m| {
                    json!({
                        "role": m.get("role").and_then(|v| v.as_str()).unwrap_or("user"),
                        "content": m.get("content").cloned().unwrap_or(json!("")),
                        "tool_calls": m.get("tool_calls").cloned(),
                        "tool_call_id": m.get("tool_call_id").cloned()
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn collect_image_urls(messages: &[Value]) -> Vec<String> {
    let mut urls = Vec::new();
    for m in messages {
        if let Some(arr) = m.get("content").and_then(|v| v.as_array()) {
            for part in arr {
                if part.get("type").and_then(|v| v.as_str()) == Some("image_url") {
                    if let Some(url) = part.get("image_url") {
                        let u = url
                            .as_str()
                            .map(|s| s.to_string())
                            .or_else(|| url.get("url").and_then(|v| v.as_str()).map(|s| s.to_string()))
                            .unwrap_or_default();
                        if !u.is_empty() {
                            urls.push(u);
                        }
                    }
                }
            }
        }
    }
    urls
}

fn extract_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(arr) => arr
            .iter()
            .filter_map(|c| {
                let t = c.get("type").and_then(|v| v.as_str());
                if t == Some("text") || t == Some("output_text") {
                    c.get("text").and_then(|v| v.as_str()).map(|s| s.to_string())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn responses_to_messages(body: &Value) -> Vec<Value> {
    let mut messages = Vec::new();
    if let Some(instructions) = body.get("instructions").and_then(|v| v.as_str()) {
        if !instructions.is_empty() {
            messages.push(json!({ "role": "system", "content": instructions }));
        }
    }
    match body.get("input") {
        Some(Value::String(s)) => messages.push(json!({ "role": "user", "content": s })),
        Some(Value::Array(arr)) => {
            for item in arr {
                let Some(obj) = item.as_object() else { continue };
                if let Some(role) = obj.get("role").and_then(|v| v.as_str()) {
                    let content = obj.get("content").cloned().unwrap_or(json!(""));
                    messages.push(json!({ "role": role, "content": content }));
                } else if obj.get("type").and_then(|v| v.as_str()) == Some("function_call_output") {
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": obj.get("call_id").and_then(|v| v.as_str()).unwrap_or(""),
                        "content": obj.get("output").map(|v| v.to_string()).unwrap_or_default()
                    }));
                } else if obj.get("type").and_then(|v| v.as_str()) == Some("message") {
                    if let Some(content) = obj.get("content") {
                        messages.push(json!({
                            "role": obj.get("role").and_then(|v| v.as_str()).unwrap_or("user"),
                            "content": extract_text(content)
                        }));
                    }
                }
            }
        }
        _ => {}
    }
    if messages.is_empty() {
        messages.push(json!({ "role": "user", "content": " " }));
    }
    messages
}

/// Anthropic {name,input_schema} → OpenAI {type:function,function:{name,parameters}}
fn anthropic_tools_to_openai(tools: Option<&Value>) -> Option<Value> {
    let list = tools?.as_array()?;
    let converted: Vec<Value> = list
        .iter()
        .filter_map(|tool| {
            if tool.get("type").and_then(|v| v.as_str()) == Some("function")
                && tool.get("function").and_then(|f| f.get("name")).is_some()
            {
                return Some(tool.clone());
            }
            let name = tool
                .get("name")
                .or_else(|| tool.get("function").and_then(|f| f.get("name")))
                .and_then(|v| v.as_str())?;
            Some(json!({
                "type": "function",
                "function": {
                    "name": name,
                    "description": tool.get("description").and_then(|v| v.as_str()).unwrap_or(""),
                    "parameters": tool.get("input_schema")
                        .or_else(|| tool.get("parameters"))
                        .cloned()
                        .unwrap_or_else(|| json!({ "type": "object", "properties": {} }))
                }
            }))
        })
        .collect();
    Some(Value::Array(converted))
}

fn anthropic_to_messages(body: &Value) -> Vec<Value> {
    let mut messages = Vec::new();
    if let Some(system) = body.get("system") {
        let text = extract_text(system);
        if !text.is_empty() {
            messages.push(json!({ "role": "system", "content": text }));
        }
    }
    if let Some(arr) = body.get("messages").and_then(|v| v.as_array()) {
        for m in arr {
            let role = if m.get("role").and_then(|v| v.as_str()) == Some("assistant") {
                "assistant"
            } else {
                "user"
            };
            match m.get("content") {
                Some(Value::String(s)) => messages.push(json!({ "role": role, "content": s })),
                Some(Value::Array(arr)) => {
                    let mut parts: Vec<Value> = Vec::new();
                    for block in arr {
                        let Some(obj) = block.as_object() else { continue };
                        match obj.get("type").and_then(|v| v.as_str()) {
                            Some("text") => parts.push(json!({ "type": "text", "text": obj.get("text").and_then(|v| v.as_str()).unwrap_or("") })),
                            Some("image") => {
                                let source = obj.get("source");
                                let url = source
                                    .and_then(|s| s.get("url"))
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_string())
                                    .or_else(|| {
                                        source
                                            .and_then(|s| s.get("data"))
                                            .and_then(|v| v.as_str())
                                            .map(|data| {
                                                format!(
                                                    "data:{};base64,{}",
                                                    source.and_then(|s| s.get("media_type")).and_then(|v| v.as_str()).unwrap_or("image/png"),
                                                    data
                                                )
                                            })
                                    })
                                    .unwrap_or_default();
                                if !url.is_empty() {
                                    parts.push(json!({ "type": "image_url", "image_url": { "url": url } }));
                                }
                            }
                            Some("tool_use") => {
                                messages.push(json!({
                                    "role": role,
                                    "content": "",
                                    "tool_calls": [{
                                        "id": obj.get("id").and_then(|v| v.as_str()).unwrap_or(""),
                                        "type": "function",
                                        "function": {
                                            "name": obj.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                                            "arguments": obj.get("input").map(|v| v.to_string()).unwrap_or_default()
                                        }
                                    }]
                                }));
                            }
                            Some("tool_result") => {
                                let text = obj.get("content").map(|c| extract_text(c)).unwrap_or_default();
                                messages.push(json!({
                                    "role": "tool",
                                    "tool_call_id": obj.get("tool_use_id").and_then(|v| v.as_str()).unwrap_or(""),
                                    "content": text
                                }));
                            }
                            _ => {}
                        }
                    }
                    if !parts.is_empty() {
                        if parts.len() == 1 && parts[0].get("type").and_then(|v| v.as_str()) == Some("text") {
                            messages.push(json!({ "role": role, "content": parts[0].get("text").and_then(|v| v.as_str()).unwrap_or("") }));
                        } else {
                            messages.push(json!({ "role": role, "content": parts }));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if messages.is_empty() {
        messages.push(json!({ "role": "user", "content": " " }));
    }
    messages
}

fn safe_json(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or_else(|_| json!({}))
}

fn uuid_simple() -> String {
    crate::crypto::uuid().replace('-', "")
}

#[cfg(test)]
mod tests {
    use super::{anthropic_tools_to_openai, resolve_model_request};
    use serde_json::json;

    #[test]
    fn resolves_display_names_and_effort_suffixes() {
        assert_eq!(resolve_model_request("DeepSeek-Flash Low"), ("dfmodel".into(), Some("low".into())));
        assert_eq!(resolve_model_request("DeepSeek-Flash"), ("dfmodel".into(), None));
        assert_eq!(resolve_model_request("DeepSeek-V4-Pro"), ("dmodel".into(), None));
        assert_eq!(resolve_model_request("Qwen3.8-Max"), ("qmodel_38max".into(), None));
        assert_eq!(resolve_model_request("Qwen3.8-Max High"), ("qmodel_38max".into(), Some("high".into())));
        assert_eq!(resolve_model_request("qoder/DeepSeek-Flash"), ("dfmodel".into(), None));
        assert_eq!(resolve_model_request("glm-5.3-flash"), ("gfmodel".into(), None));
    }

    #[test]
    fn keeps_unknown_models_unchanged() {
        assert_eq!(resolve_model_request("my-custom-model"), ("my-custom-model".into(), None));
    }

    #[test]
    fn converts_anthropic_tools_to_openai() {
        let input = json!([{
            "name": "Read",
            "description": "read a file",
            "input_schema": { "type": "object", "properties": { "path": { "type": "string" } } }
        }]);
        let converted = anthropic_tools_to_openai(Some(&input)).unwrap();
        let first = &converted.as_array().unwrap()[0];
        assert_eq!(first["type"], "function");
        assert_eq!(first["function"]["name"], "Read");
        assert_eq!(first["function"]["parameters"]["type"], "object");
    }
}
