//! Stream transcript chunks without constructing one huge HTTP JSON response.
use super::{sessions, Context};
use axum::{
    extract::State,
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::Deserialize;
use serde_json::json;
use std::convert::Infallible;
use std::{sync::Arc, time::Instant};

// The worker holds only a Weak reference. Dropping the response cancels the
// next parser checkpoint even when the blocking task outlives the request.
struct StreamTrace {
    id: String,
    started: Instant,
    outcome: &'static str,
    first_ms: Option<u128>,
    parse_ms: u64,
    cached: bool,
    bytes: usize,
}

impl Drop for StreamTrace {
    fn drop(&mut self) {
        log::info!("web transcript request_id={} outcome={} first_ms={:?} parse_ms={} elapsed_ms={} cached={} payload_bytes={}",
            self.id, self.outcome, self.first_ms, self.parse_ms, self.started.elapsed().as_millis(), self.cached, self.bytes);
    }
}

#[derive(serde::Serialize)]
struct MessageBatch<'a> {
    r#type: &'static str,
    start: usize,
    messages: &'a [crate::session_manager::SessionMessage],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    provider_id: String,
    source_path: String,
}

pub async fn stream(
    State(context): State<Arc<Context>>,
    request_id: Option<Extension<super::diagnostics::RequestId>>,
    Json(args): Json<Request>,
) -> Response {
    let id = request_id
        .map(|Extension(value)| value.0)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let permit = match sessions::acquire() {
        Ok(permit) => permit,
        Err(error) => {
            let mut response = (
                axum::http::StatusCode::TOO_MANY_REQUESTS,
                Json(json!({"ok":false,"error":error,"code":"E_BUSY","requestId":id})),
            )
                .into_response();
            response.headers_mut().insert(
                axum::http::header::RETRY_AFTER,
                axum::http::HeaderValue::from_static("1"),
            );
            response
                .extensions_mut()
                .insert(super::diagnostics::Outcome {
                    command: "session_transcript",
                    code: Some("E_BUSY"),
                });
            return response;
        }
    };
    let trace = StreamTrace {
        id: id.clone(),
        started: Instant::now(),
        outcome: "disconnected",
        first_ms: None,
        parse_ms: 0,
        cached: false,
        bytes: 0,
    };
    let worker_permit = permit.clone();
    let mut shutdown = context.shutdown.subscribe();
    let mut generation = context.auth_generation.subscribe();
    let stream = async_stream::stream! {
        // Both the worker and the response own the slot: disconnects cannot admit extra parsers.
        let _permit = permit;
        let mut trace = trace;
        let active = Arc::new(());
        let worker = Arc::downgrade(&active);
        let loaded = tokio::select! {
            biased;
            _ = shutdown.changed() => { trace.outcome = "shutdown"; return },
            _ = generation.changed() => { trace.outcome = "rotated"; return },
            result = tokio::task::spawn_blocking(move || {
                let _permit = worker_permit;
                sessions::load_until(&args.provider_id, &args.source_path, || worker.strong_count() == 0)
            }) => result,
        };
        let loaded = match loaded {
            Ok(Ok(loaded)) => loaded,
            error => {
                let code = match &error {
                    Ok(Err(error)) if error.starts_with("E_SESSION_LIMIT:") => "E_SESSION_LIMIT",
                    _ => "E_SESSION_READ",
                };
                trace.outcome = code;
                log::warn!("web session request_id={id} code={code}");
                let message = if code == "E_SESSION_LIMIT" {
                    "会话超过 Web 读取限额（源 64 MiB、结果 32 MiB、单条消息 2 MiB），请在 CLI 中查看"
                } else { "会话读取失败，请检查文件与服务端日志" };
                yield Ok::<_, Infallible>(bytes::Bytes::from(format!("{}\n", json!({"type":"error","message":message,"code":code,"requestId":id}))));
                return;
            }
        };
        let header = json!({"type":"header", "total":loaded.transcript.messages.len(), "turns":loaded.transcript.turns,
            "cached":loaded.cached, "parseMs":loaded.parse_ms});
        trace.cached = loaded.cached;
        trace.parse_ms = loaded.parse_ms;
        trace.first_ms = Some(trace.started.elapsed().as_millis());
        yield Ok(bytes::Bytes::from(format!("{header}\n")));
        for (start, end) in crate::session_manager::cache::chunk_ranges(&loaded.transcript.message_bytes) {
            if *shutdown.borrow() { trace.outcome = "shutdown"; return; }
            if generation.has_changed().unwrap_or(true) { trace.outcome = "rotated"; return; }
            let batch = MessageBatch { r#type: "messages", start, messages: &loaded.transcript.messages[start..end] };
            let Ok(mut chunk) = serde_json::to_vec(&batch) else { trace.outcome = "serialize_error"; return };
            chunk.push(b'\n');
            trace.bytes += chunk.len();
            yield Ok(bytes::Bytes::from(chunk));
            tokio::task::yield_now().await;
        }
        trace.outcome = "done";
        yield Ok(bytes::Bytes::from(format!("{}\n",json!({"type":"done","payloadBytes":loaded.transcript.approx_bytes}))));
    };
    let mut response = axum::body::Body::from_stream(stream).into_response();
    response
        .extensions_mut()
        .insert(super::diagnostics::Outcome {
            command: "session_transcript",
            code: None,
        });
    response.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("application/x-ndjson"),
    );
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}
