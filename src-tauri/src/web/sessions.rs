//! Admission control and conservative size checks around the shared session parsers.
use crate::session_manager::{self, content::SourceLocation, LoadedTranscript};
use std::sync::{Arc, LazyLock};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_PAYLOAD_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_MESSAGE_BYTES: usize = 2 * 1024 * 1024;
static READS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(2)));

pub fn acquire() -> Result<Arc<OwnedSemaphorePermit>, String> {
    READS
        .clone()
        .try_acquire_owned()
        .map(Arc::new)
        .map_err(|_| "E_BUSY: 会话读取繁忙，请稍后重试".into())
}

/// The worker retains its permit even if the HTTP future is cancelled.
pub async fn run<T, F>(work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let permit = acquire()?;
    super::routes::blocking(move || {
        let _permit = permit;
        work()
    })
    .await
}

pub fn load(provider: &str, path: &str) -> Result<LoadedTranscript, String> {
    load_until(provider, path, || false)
}

pub fn load_until(
    provider: &str,
    path: &str,
    cancelled: impl Fn() -> bool,
) -> Result<LoadedTranscript, String> {
    let started = std::time::Instant::now();
    let source = session_manager::content::validate_source(provider, path)?;
    let fingerprint = session_manager::cache::source_fingerprint(&source)
        .map_err(|_| "E_SESSION_READ: 无法读取会话元数据".to_string())?;
    if matches!(&source.location, SourceLocation::Path { .. }) && fingerprint.len > MAX_SOURCE_BYTES
    {
        return Err("E_SESSION_LIMIT: 会话源超过 64 MiB，请在 CLI 中查看".into());
    }
    let key = (source.provider_id.clone(), source.raw.clone());
    let (transcript, cached) =
        session_manager::cache::global().get_or_load(key, fingerprint, || {
            if cancelled() {
                return Err("E_CANCELLED".into());
            }
            let messages = match &source.location {
                SourceLocation::Path { path, .. } if source.provider_id == "codex" => {
                    session_manager::providers::codex::load_messages_bounded(
                        path,
                        MAX_SOURCE_BYTES,
                        &cancelled,
                    )?
                }
                _ => session_manager::load_messages(&source.provider_id, &source.load_path())?,
            };
            if cancelled() {
                return Err("E_CANCELLED".into());
            }
            Ok(session_manager::cache::Transcript::new(messages))
        })?;
    let loaded = LoadedTranscript {
        transcript,
        cached,
        parse_ms: started.elapsed().as_millis() as u64,
    };
    if loaded.transcript.approx_bytes > MAX_PAYLOAD_BYTES
        || loaded
            .transcript
            .message_bytes
            .iter()
            .any(|bytes| *bytes > MAX_MESSAGE_BYTES)
    {
        session_manager::cache::global().remove(provider, path);
        return Err(
            "E_SESSION_LIMIT: 会话结果超过 32 MiB 或单条消息超过 2 MiB，请在 CLI 中查看".into(),
        );
    }
    Ok(loaded)
}

/// Background indexing shares the foreground readers' admission and size limits.
pub fn load_index_messages(
    provider: &str,
    path: &str,
) -> Result<session_manager::search::IndexRows, String> {
    // This loader only runs on the dedicated index thread. Queue behind active
    // readers without blocking a Tokio worker or dropping a source on E_BUSY.
    let _permit = futures::executor::block_on(READS.acquire()).map_err(|_| "E_CANCELLED")?;
    let loaded = load(provider, path)?;
    Ok(session_manager::search::message_rows(
        &loaded.transcript.messages,
    ))
}
