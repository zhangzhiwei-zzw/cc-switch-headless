//! `/api/invoke` 命令分发表。
//!
//! 桌面版的 302 个 `#[tauri::command]` 定义在 `commands/` 里，而那个模块只在
//! `desktop` feature 下编译。服务端因此**不复用命令函数**，而是把命令体里那层
//! 薄封装（解析参数 → 调 service 层）在这里重写一遍——业务逻辑仍然只有一份，
//! 在 `services/` 里。
//!
//! 目前实现的范围：启动链路、供应商页、设置保存、本地路由（代理）与故障转移队列、
//! 导入导出与数据库备份、会话浏览，以及 MCP / Skills / Prompts / 用量统计四页
//! （后四页各自成表，见 [`super::mcp`] 等同级模块）。
//! 未实现的命令返回 `E_NOT_IMPLEMENTED:<cmd>`，前端会以普通错误提示，不会白屏。
//! 凡是命令体里有真实逻辑的（如故障转移的开启流程），逻辑都放在 `services/` 里
//! 由两种构建共用——这里只做参数解析与调用。

use std::collections::HashMap;
use std::pin::Pin;
use std::str::FromStr;
use std::sync::{Arc, OnceLock};

use axum::extract::State as AxumState;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};

use super::Context;
use crate::app_config::AppType;
use crate::provider::Provider;
use crate::services::provider::{ProviderService, ProviderSortUpdate};

/// 分发表的函数指针类型。
pub type HandlerFuture = Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send>>;
pub type Handler = fn(Arc<Context>, Value) -> HandlerFuture;

/// 前端发来的调用请求（与 Tauri 的 `invoke(cmd, args)` 一一对应）。
#[derive(serde::Deserialize)]
pub struct InvokeRequest {
    pub cmd: String,
    #[serde(default)]
    pub args: Value,
}

/// `POST /api/invoke`
pub async fn invoke(
    AxumState(context): AxumState<Arc<Context>>,
    request_id: Option<Extension<super::diagnostics::RequestId>>,
    Json(request): Json<InvokeRequest>,
) -> Response {
    let id = request_id
        .map(|Extension(value)| value.0)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let entry = dispatch_table().get_key_value(request.cmd.as_str());
    let command = entry.map(|(name, _)| *name).unwrap_or("<unknown>");
    if context.state.is_none() && request.cmd != "get_init_error" {
        return invoke_result(
            &id,
            command,
            Err("E_INIT: 数据库未就绪，请查看服务端日志".into()),
        );
    }
    let Some((_, &handler)) = entry else {
        return invoke_result(
            &id,
            command,
            Err("E_NOT_IMPLEMENTED: 此命令未接入 Web".into()),
        );
    };
    invoke_result(&id, command, handler(context, request.args).await)
}

fn invoke_result(id: &str, command: &'static str, result: Result<Value, String>) -> Response {
    let (mut response, code) = match result {
        Ok(data) => (
            Json(json!({"ok": true, "data": data})).into_response(),
            None,
        ),
        Err(error) => {
            let code = [
                "E_INIT",
                "E_NOT_IMPLEMENTED",
                "E_ARGUMENT",
                "E_INTERNAL",
                "E_BUSY",
                "E_SESSION_LIMIT",
                "E_SESSION_READ",
            ]
            .into_iter()
            .find(|code| error.starts_with(&format!("{code}:")))
            .unwrap_or("E_COMMAND");
            (
                Json(json!({"ok": false, "error": error, "code": code, "requestId": id}))
                    .into_response(),
                Some(code),
            )
        }
    };
    response
        .extensions_mut()
        .insert(super::diagnostics::Outcome { command, code });
    response
}

/// `GET /api/commands`：已实现的命令名（便于排查）。
pub async fn list_commands() -> Response {
    let mut names: Vec<&str> = dispatch_table().keys().copied().collect();
    names.sort_unstable();
    Json(json!({ "commands": names })).into_response()
}

/// `GET /api/capabilities`：这个服务端有哪些能力。
///
/// 前端据此**主动隐藏**不可用的入口，而不是让用户点进去看报错。键名按界面概念命名
/// （页面级 / 页面内动作），布尔值直接对应"能不能用"。
pub async fn capabilities() -> Response {
    let table = dispatch_table();
    // One contract drives the advertised features and the CI coverage check.
    let contract: Value =
        serde_json::from_str(include_str!("../../../src/web-shims/command-contract.json"))
            .expect("validated Web command contract");
    let app_specs = contract["apps"].as_object().expect("Web app contract");
    let has_all = |spec: &Value| {
        spec["commands"]
            .as_array()
            .expect("Web command list")
            .iter()
            .all(|cmd| table.contains_key(cmd.as_str().expect("Web command name")))
    };
    let features: serde_json::Map<String, Value> = contract["features"]
        .as_object()
        .expect("Web feature contract")
        .iter()
        .map(|(name, spec)| {
            let available = spec.get("enabled").and_then(Value::as_bool) != Some(false)
                && has_all(spec)
                && app_specs
                    .values()
                    .filter(|app| app["feature"].as_str() == Some(name.as_str()))
                    .all(has_all);
            (name.clone(), Value::Bool(available))
        })
        .collect();
    let apps: serde_json::Map<String, Value> = app_specs
        .iter()
        .map(|(name, spec)| {
            let available = features.get(spec["feature"].as_str().expect("Web app feature"))
                == Some(&Value::Bool(true))
                && has_all(spec);
            (name.clone(), Value::Bool(available))
        })
        .collect();

    let mut commands: Vec<&str> = table.keys().copied().collect();
    commands.sort_unstable();

    Json(json!({
        "mode": "web",
        "version": env!("CARGO_PKG_VERSION"),
        "platform": std::env::consts::OS,
        "features": features,
        "apps": apps,
        "commands": commands,
    }))
    .into_response()
}

fn dispatch_table() -> &'static HashMap<&'static str, Handler> {
    static TABLE: OnceLock<HashMap<&'static str, Handler>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = HashMap::new();

        // ---- 启动 ----
        table.insert("get_init_error", get_init_error as Handler);
        table.insert("get_migration_result", get_migration_result as Handler);
        table.insert(
            "get_skills_migration_result",
            get_skills_migration_result as Handler,
        );
        table.insert(
            "take_startup_attach_failures",
            take_startup_attach_failures as Handler,
        );
        table.insert("take_tray_navigation", take_tray_navigation as Handler);
        table.insert("tray_app_page_seen", tray_app_page_seen as Handler);
        table.insert("check_env_conflicts", check_env_conflicts as Handler);

        // ---- 设置 ----
        table.insert("get_settings", get_settings as Handler);
        table.insert(
            "get_app_config_dir_override",
            get_app_config_dir_override as Handler,
        );
        table.insert("get_log_config", get_log_config as Handler);
        table.insert("set_log_config", set_log_config as Handler);
        table.insert("save_settings", save_settings as Handler);
        table.insert("get_config_dir", get_config_dir as Handler);
        table.insert("open_config_folder", open_config_folder as Handler);
        table.insert("update_tray_menu", update_tray_menu as Handler);

        // ---- 供应商 ----
        table.insert(
            "set_qoder_default_model",
            set_qoder_default_model as Handler,
        );
        table.insert(
            "get_zcode_live_provider_ids",
            get_zcode_live_provider_ids as Handler,
        );
        table.insert(
            "import_zcode_providers_from_live",
            import_zcode_providers_from_live as Handler,
        );
        table.insert("get_providers", get_providers as Handler);
        table.insert(
            "get_unreadable_providers",
            get_unreadable_providers as Handler,
        );
        table.insert("get_current_provider", get_current_provider as Handler);
        table.insert("add_provider", add_provider as Handler);
        table.insert("update_provider", update_provider as Handler);
        table.insert("delete_provider", delete_provider as Handler);
        table.insert(
            "remove_provider_from_live_config",
            remove_provider_from_live_config as Handler,
        );
        table.insert("switch_provider", switch_provider as Handler);
        table.insert(
            "get_provider_editor_view",
            get_provider_editor_view as Handler,
        );
        table.insert("import_default_config", import_default_config as Handler);
        // 累加模式应用各自的 live 导入（桌面版是三条同名命令）
        table.insert(
            "import_opencode_providers_from_live",
            import_opencode_providers_from_live as Handler,
        );
        table.insert(
            "import_openclaw_providers_from_live",
            import_openclaw_providers_from_live as Handler,
        );
        table.insert(
            "import_hermes_providers_from_live",
            import_hermes_providers_from_live as Handler,
        );
        table.insert(
            "get_opencode_live_provider_ids",
            get_opencode_live_provider_ids as Handler,
        );
        table.insert(
            "get_opencode_default_model",
            get_opencode_default_model as Handler,
        );
        table.insert(
            "set_opencode_default_model",
            set_opencode_default_model as Handler,
        );
        table.insert(
            "get_agy_admin_gateway_path",
            get_agy_admin_gateway_path as Handler,
        );
        table.insert("get_agy_models", get_agy_models as Handler);
        table.insert(
            "fetch_models_for_config",
            fetch_models_for_config as Handler,
        );
        table.insert(
            "get_openclaw_live_provider_ids",
            get_openclaw_live_provider_ids as Handler,
        );
        table.insert(
            "get_hermes_live_provider_ids",
            get_hermes_live_provider_ids as Handler,
        );
        table.insert(
            "get_hermes_model_config",
            get_hermes_model_config as Handler,
        );
        table.insert(
            "get_openclaw_default_model",
            get_openclaw_default_model as Handler,
        );
        table.insert(
            "set_openclaw_default_model",
            set_openclaw_default_model as Handler,
        );
        table.insert(
            "get_openclaw_model_catalog",
            get_openclaw_model_catalog as Handler,
        );
        table.insert(
            "get_openclaw_live_provider",
            get_openclaw_live_provider as Handler,
        );
        table.insert(
            "get_hermes_live_provider",
            get_hermes_live_provider as Handler,
        );

        table.insert("get_pi_current_state", get_pi_current_state as Handler);
        table.insert("get_omp_current_state", get_omp_current_state as Handler);
        table.insert(
            "add_provider_to_live_config",
            add_provider_to_live_config as Handler,
        );
        table.insert(
            "get_pi_session_discovery",
            get_pi_session_discovery as Handler,
        );
        table.insert(
            "update_pi_provider_usage_script",
            update_pi_provider_usage_script as Handler,
        );
        table.insert(
            "update_providers_sort_order",
            update_providers_sort_order as Handler,
        );
        table.insert(
            "ensure_codex_official_provider",
            ensure_codex_official_provider as Handler,
        );
        table.insert(
            "ensure_grokbuild_official_provider",
            ensure_grokbuild_official_provider as Handler,
        );
        table.insert(
            "ensure_claude_desktop_official_provider",
            ensure_claude_desktop_official_provider as Handler,
        );
        table.insert(
            "get_claude_desktop_status",
            get_claude_desktop_status as Handler,
        );
        table.insert(
            "get_claude_desktop_default_routes",
            get_claude_desktop_default_routes as Handler,
        );

        // ---- 自定义图标库 ----
        table.insert("get_custom_icons", get_custom_icons as Handler);
        table.insert("add_custom_icon", add_custom_icon as Handler);
        table.insert("rename_custom_icon", rename_custom_icon as Handler);
        table.insert("delete_custom_icon", delete_custom_icon as Handler);

        // ---- 代理状态 / 本地路由 ----
        table.insert("get_proxy_status", get_proxy_status as Handler);
        table.insert(
            "get_proxy_takeover_status",
            get_proxy_takeover_status as Handler,
        );
        table.insert("start_proxy_server", start_proxy_server as Handler);
        table.insert("stop_proxy_server", stop_proxy_server as Handler);
        table.insert(
            "stop_proxy_with_restore",
            stop_proxy_with_restore as Handler,
        );
        table.insert(
            "get_global_proxy_config",
            get_global_proxy_config as Handler,
        );
        table.insert(
            "update_global_proxy_config",
            update_global_proxy_config as Handler,
        );
        table.insert(
            "get_proxy_config_for_app",
            get_proxy_config_for_app as Handler,
        );
        table.insert(
            "update_proxy_config_for_app",
            update_proxy_config_for_app as Handler,
        );

        // ---- 模式（直连 / 路由）----
        table.insert("get_app_mode", get_app_mode as Handler);
        table.insert(
            "set_proxy_takeover_for_app",
            set_proxy_takeover_for_app as Handler,
        );
        table.insert("set_proxy_route", set_proxy_route as Handler);
        table.insert("get_direct_provider", get_direct_provider as Handler);

        // ---- 故障转移队列 ----
        table.insert("get_failover_queue", get_failover_queue as Handler);
        table.insert(
            "get_available_providers_for_failover",
            get_available_providers_for_failover as Handler,
        );
        table.insert("add_to_failover_queue", add_to_failover_queue as Handler);
        table.insert(
            "remove_from_failover_queue",
            remove_from_failover_queue as Handler,
        );
        table.insert(
            "get_auto_failover_enabled",
            get_auto_failover_enabled as Handler,
        );
        table.insert(
            "set_auto_failover_enabled",
            set_auto_failover_enabled as Handler,
        );

        // ---- 导入导出与数据库备份 ----
        table.insert("export_config_to_file", export_config_to_file as Handler);
        table.insert(
            "import_config_from_file",
            import_config_from_file as Handler,
        );
        table.insert("create_db_backup", create_db_backup as Handler);
        table.insert("list_db_backups", list_db_backups as Handler);
        table.insert("restore_db_backup", restore_db_backup as Handler);
        table.insert("rename_db_backup", rename_db_backup as Handler);
        table.insert("delete_db_backup", delete_db_backup as Handler);
        // 浏览器里没有"保存文件对话框"：由前端 shim 调它拿一个服务端导出路径
        table.insert(
            "web_allocate_export_path",
            web_allocate_export_path as Handler,
        );

        table.insert("workbuddy_model_owners", workbuddy_model_owners as Handler);
        table.insert(
            "get_privacy_filter_config",
            get_privacy_filter_config as Handler,
        );
        table.insert(
            "set_privacy_filter_config",
            set_privacy_filter_config as Handler,
        );

        // ---- 会话浏览 ----
        table.insert("list_sessions", list_sessions as Handler);
        table.insert("sync_session_index", sync_session_index as Handler);
        table.insert("search_session_content", search_session_content as Handler);
        table.insert(
            "cancel_session_content_search",
            cancel_session_content_search as Handler,
        );
        table.insert("clear_session_index", clear_session_index as Handler);
        table.insert("get_session_messages", get_session_messages as Handler);
        table.insert(
            "get_session_block_content",
            get_session_block_content as Handler,
        );
        table.insert("delete_session", delete_session as Handler);
        table.insert("delete_sessions", delete_sessions as Handler);
        table.insert(
            "export_session_markdown",
            export_session_markdown as Handler,
        );
        // 浏览器里没有 Channel：shim 用它读整段会话再分块喂回调
        table.insert("web_session_transcript", web_session_transcript as Handler);
        table.insert("reveal_session_path", reveal_session_path as Handler);
        table.insert(
            "launch_session_terminal",
            launch_session_terminal as Handler,
        );

        // ---- MCP / Prompts / Skills / 用量 ----
        // 这四页命令量大且各自独立，分表放在子模块里，这里只做注册。
        for (name, handler) in super::mcp::HANDLERS {
            table.insert(name, *handler);
        }
        for (name, handler) in super::prompts::HANDLERS {
            table.insert(name, *handler);
        }
        for (name, handler) in super::skills::HANDLERS {
            table.insert(name, *handler);
        }
        for (name, handler) in super::usage::HANDLERS {
            table.insert(name, *handler);
        }

        table
    })
}

// ============================================================================
// 工具函数
// ============================================================================

pub fn serializable<T: Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

pub fn parse<T: DeserializeOwned>(raw: Value) -> Result<T, String> {
    serde_json::from_value(raw).map_err(|error| format!("E_ARGUMENT: 参数解析失败: {error}"))
}

/// 在阻塞线程池里跑同步的 service 调用（SQLite、文件读写都在其中）。
pub async fn blocking<T, F>(work: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String> + Send + 'static,
    T: Send + 'static,
{
    crate::host::spawn_blocking(work).await.map_err(|_| {
        log::error!("Web blocking worker ended unexpectedly");
        "E_INTERNAL: 后台任务异常退出，请联系维护者并提供请求编号".to_string()
    })?
}

/// 把一个同步调用包成 handler，并丢进阻塞线程池：SQLite 聚合、文件读写用它。
pub fn deferred<T, F>(work: F) -> HandlerFuture
where
    F: FnOnce() -> Result<T, String> + Send + 'static,
    T: Serialize + Send + 'static,
{
    Box::pin(async move { blocking(work).await.and_then(serializable) })
}

pub fn to_app_type(app: &str) -> Result<AppType, String> {
    AppType::from_str(app).map_err(|error| error.to_string())
}

// ============================================================================
// 启动
// ============================================================================

fn get_init_error(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move { serializable(crate::init_status::get_init_error()) })
}

fn get_migration_result(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move { serializable(crate::init_status::take_migration_success()) })
}

fn get_skills_migration_result(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move { serializable(crate::init_status::take_skills_migration_result()) })
}

fn take_startup_attach_failures(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move { serializable(crate::mode::controller::take_startup_attach_failures()) })
}

/// 托盘导航在 web 模式没有对应物。
fn take_tray_navigation(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move { Ok(Value::Null) })
}

fn tray_app_page_seen(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move { Ok(Value::Null) })
}

fn check_env_conflicts(_context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            app: String,
        }
        let Args { app } = parse(args)?;
        serializable(crate::services::env_checker::check_env_conflicts(&app)?)
    })
}

// ============================================================================
// 设置
// ============================================================================

fn get_settings(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move { serializable(crate::settings::get_settings_for_frontend()) })
}

fn save_settings(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            settings: crate::settings::AppSettings,
        }
        let Args { settings } = parse(args)?;
        let state = context.require_state()?;

        // 保存本身是同步的文件写入，放阻塞线程池；聚合设置若要重写 Codex 配置，
        // 得等落盘之后再回异步上下文里做（失败时回滚，和桌面版一致）。
        let save_state = state.clone();
        let settings_state = state.clone();
        let (existing, stack_changed, unify_changed, without_login_changed, preserve_login_changed) =
            blocking(move || {
                let existing = crate::settings::get_settings();
                let merged = crate::settings::merge_settings_for_save(settings, &existing);
                let unify_changed =
                    merged.unify_codex_session_history != existing.unify_codex_session_history;
                let stack_changed = merged.codex_stack_classic_tools
                    != existing.codex_stack_classic_tools
                    || merged.codex_stack_subagent_model != existing.codex_stack_subagent_model
                    || merged.codex_stack_subagent_reasoning_effort
                        != existing.codex_stack_subagent_reasoning_effort
                    || merged.codex_stack_auto_review_model
                        != existing.codex_stack_auto_review_model;

                let without_login_changed = merged.codex_proxy_without_official_login
                    != existing.codex_proxy_without_official_login;
                let preserve_login_changed = merged.preserve_codex_official_auth_on_switch
                    != existing.preserve_codex_official_auth_on_switch;
                let qoder_changed = crate::qoder_config::edition_for(&merged)
                    != crate::qoder_config::edition_for(&existing)
                    || match crate::qoder_config::edition_for(&merged) {
                        crate::qoder_config::QoderEdition::Global => {
                            merged.qoder_config_dir != existing.qoder_config_dir
                        }
                        crate::qoder_config::QoderEdition::Cn => {
                            merged.qoder_cn_config_dir != existing.qoder_cn_config_dir
                        }
                    };
                let current_edition = crate::workbuddy_config::edition_for(&merged);
                let workbuddy_changed = current_edition
                    != crate::workbuddy_config::edition_for(&existing)
                    || match current_edition {
                        crate::workbuddy_config::WorkBuddyEdition::Cn => {
                            merged.workbuddy_config_dir != existing.workbuddy_config_dir
                        }
                        crate::workbuddy_config::WorkBuddyEdition::Global => {
                            merged.workbuddy_ai_config_dir != existing.workbuddy_ai_config_dir
                        }
                    };
                crate::settings::update_settings_from_frontend(merged)
                    .map_err(|error| error.to_string())?;
                if workbuddy_changed {
                    crate::workbuddy_config::reproject_edition(&settings_state);
                }
                if qoder_changed {
                    crate::qoder_config::reproject_edition(&settings_state);
                }
                Ok((
                    existing,
                    stack_changed,
                    unify_changed,
                    without_login_changed,
                    preserve_login_changed,
                ))
            })
            .await?;

        if stack_changed {
            if let Err(error) =
                crate::mode::controller::resync_codex_stack_catalog(&save_state).await
            {
                log::warn!("Codex 聚合设置变更后重写客户端配置失败，回滚设置: {error}");
                let mut rollback = crate::settings::get_settings();
                rollback.codex_stack_classic_tools = existing.codex_stack_classic_tools;
                rollback.codex_stack_subagent_model = existing.codex_stack_subagent_model.clone();
                rollback.codex_stack_subagent_reasoning_effort =
                    existing.codex_stack_subagent_reasoning_effort.clone();
                rollback.codex_stack_auto_review_model =
                    existing.codex_stack_auto_review_model.clone();
                if let Err(rollback_error) =
                    crate::settings::update_settings_from_frontend(rollback)
                {
                    log::error!("回滚 Codex 聚合设置失败: {rollback_error}");
                }
                return Err(format!("聚合设置未生效（Codex 配置重写失败）: {error}"));
            }
        }

        // 「暂停使用官方登录」只影响路由 / 聚合模式下写给 Codex 的内容：立即重写，失败回滚。
        if without_login_changed {
            if let Err(err) = crate::mode::controller::resync_codex_proxy(&save_state).await {
                log::warn!("「暂停使用官方登录」变更后重写 Codex 配置失败，回滚设置: {err}");
                let mut rollback = crate::settings::get_settings();
                rollback.codex_proxy_without_official_login =
                    existing.codex_proxy_without_official_login;
                if let Err(rollback_err) = crate::settings::update_settings_from_frontend(rollback)
                {
                    log::error!("回滚「暂停使用官方登录」设置失败: {rollback_err}");
                }
                return Err(format!(
                "「暂停使用官方登录」未生效（Codex 配置重写失败） (\"Pause the official login\" did not take effect: rewriting the Codex config failed): {err}"
            ));
            }
        }

        // 「非接管切换时保留官方登录」只影响直连切到第三方：当前就是直连第三方时立即重写，
        // 不必先切回官方卡再切回来；失败回滚。
        if preserve_login_changed {
            if let Err(err) =
                crate::services::provider::reapply_current_codex_third_party_live(&save_state)
            {
                log::warn!(
                    "「非接管切换时保留官方登录」变更后重写 Codex 配置失败，回滚设置: {err}"
                );
                let mut rollback = crate::settings::get_settings();
                rollback.preserve_codex_official_auth_on_switch =
                    existing.preserve_codex_official_auth_on_switch;
                if let Err(rollback_err) = crate::settings::update_settings_from_frontend(rollback)
                {
                    log::error!("回滚「非接管切换时保留官方登录」设置失败: {rollback_err}");
                }
                return Err(format!(
                "「非接管切换时保留官方登录」未生效（Codex 配置重写失败） (\"Keep official login for direct switches\" did not take effect: rewriting the Codex config failed): {err}"
            ));
            }
        }

        // Keep live config and migration state consistent with the desktop save flow.
        if unify_changed {
            if let Err(error) =
                crate::services::provider::reapply_current_codex_official_live(&save_state)
            {
                if let Err(rollback_error) =
                    crate::settings::update_settings_from_frontend(existing)
                {
                    log::error!("回滚统一会话开关设置失败: {rollback_error}");
                }
                return Err(format!(
                    "统一 Codex 会话历史开关未生效（live 配置重写失败）: {error}"
                ));
            }
            if crate::settings::get_settings().unify_codex_session_history {
                std::thread::spawn(|| {
                    let payload = match crate::codex_history_migration::maybe_migrate_codex_official_history_to_unified_bucket() {
                        Ok(outcome) if outcome.skipped_reason.is_some() => return,
                        Ok(outcome) => serde_json::json!({
                            "migratedStateRows": outcome.migrated_state_rows,
                            "migratedJsonlFiles": outcome.migrated_jsonl_files,
                            "error": null,
                        }),
                        Err(error) => serde_json::json!({
                            "migratedStateRows": 0, "migratedJsonlFiles": 0,
                            "error": error.to_string(),
                        }),
                    };
                    crate::event_sink::emit("codex-unify-migration-finished", payload);
                });
            } else {
                crate::settings::clear_codex_official_history_unify_migration()
                    .map_err(|e| e.to_string())?;
                crate::settings::clear_codex_unify_migrate_existing().map_err(|e| e.to_string())?;
            }
        }

        Ok(Value::Bool(true))
    })
}

fn get_config_dir(_context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            app: String,
        }
        let Args { app } = parse(args)?;
        let dir = match to_app_type(&app)? {
            AppType::Claude => crate::config::get_claude_config_dir(),
            AppType::ClaudeDesktop => crate::claude_desktop_config::get_config_library_path()
                .map_err(|e| e.to_string())?,
            AppType::Codex => crate::codex_config::get_codex_config_dir(),
            AppType::Gemini => crate::gemini_config::get_gemini_dir(),
            AppType::GrokBuild => crate::grok_config::get_grok_config_dir(),
            AppType::OpenCode => crate::opencode_config::get_opencode_dir(),
            AppType::OpenClaw => crate::openclaw_config::get_openclaw_dir(),
            AppType::Hermes => crate::hermes_config::get_hermes_dir(),
            AppType::Pi => crate::pi_config::get_pi_agent_dir().map_err(|e| e.to_string())?,
            AppType::Omp => crate::omp_config::get_omp_agent_dir().map_err(|e| e.to_string())?,
            AppType::Mcode => crate::mcode_config::config_path()
                .parent()
                .map(|path| path.to_path_buf())
                .ok_or_else(|| "无法解析 MiniMax Code 配置目录".to_string())?,
            AppType::Kimi => crate::kimi_config::data_dir(),
            AppType::Agy => crate::agy_config::effective_config_dir(),
            AppType::Dsh => crate::dsh_config::data_dir(),
            AppType::Copilot => crate::copilot_config::copilot_dir(),
            AppType::WorkBuddy => crate::workbuddy_config::data_dir(),
            AppType::Codebuddy => crate::codebuddy_config::data_dir(),
            AppType::ZCode => crate::zcode_config::get_zcode_dir(),
            AppType::Qoder => crate::qoder_config::data_dir(crate::qoder_config::current_edition()),
        };
        Ok(Value::String(dir.to_string_lossy().to_string()))
    })
}

/// 服务端没有桌面会话，打不开「配置目录」窗口。
fn open_config_folder(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move { Err("Web 模式下请在服务器上直接打开该目录".to_string()) })
}

/// 没有托盘；前端拿 `true` 当作「刷新成功」即可。
fn update_tray_menu(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move { Ok(Value::Bool(true)) })
}

// ============================================================================
// 供应商
// ============================================================================

fn get_providers(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            app: String,
        }
        let Args { app } = parse(args)?;
        let state = context.require_state()?;
        blocking(move || {
            let app_type = to_app_type(&app)?;
            let providers = ProviderService::list(&state, app_type).map_err(|e| e.to_string())?;
            serializable(providers)
        })
        .await
    })
}

fn get_unreadable_providers(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            app: String,
        }
        let Args { app } = parse(args)?;
        let app = to_app_type(&app)?;
        let state = context.require_state()?;
        deferred(move || ProviderService::list_unreadable(&state, app).map_err(|e| e.to_string()))
            .await
    })
}

fn get_current_provider(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            app: String,
        }
        let Args { app } = parse(args)?;
        let state = context.require_state()?;
        blocking(move || {
            let app_type = to_app_type(&app)?;
            let current = ProviderService::current(&state, app_type).map_err(|e| e.to_string())?;
            serializable(current)
        })
        .await
    })
}

fn add_provider(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            app: String,
            provider: Provider,
            add_to_live: Option<bool>,
            editor_save: Option<crate::services::provider::EditorSave>,
        }
        let Args {
            app,
            provider,
            add_to_live,
            editor_save,
        } = parse(args)?;
        let state = context.require_state()?;
        blocking(move || {
            let app_type = to_app_type(&app)?;
            if app_type == AppType::Agy && add_to_live.unwrap_or(true) {
                return crate::services::provider::agy_direct::save_with_account_manager(
                    &state,
                    None,
                    provider,
                    editor_save,
                )
                .map_err(|error| error.to_string())
                .and_then(serializable);
            }
            let added = ProviderService::add_from_editor_with_outcome(
                &state,
                app_type,
                provider,
                add_to_live.unwrap_or(true),
                editor_save,
            )
            .map_err(|e| e.to_string())?;
            serializable(added)
        })
        .await
    })
}

fn update_provider(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            app: String,
            provider: Provider,
            original_id: Option<String>,
            editor_save: Option<crate::services::provider::EditorSave>,
        }
        let Args {
            app,
            provider,
            original_id,
            editor_save,
        } = parse(args)?;
        let state = context.require_state()?;
        blocking(move || {
            let app_type = to_app_type(&app)?;
            if app_type == AppType::Agy && original_id.as_ref().is_none_or(|id| id == &provider.id)
            {
                return crate::services::provider::agy_direct::save_with_account_manager(
                    &state,
                    None,
                    provider,
                    editor_save,
                )
                .map_err(|error| error.to_string())
                .and_then(serializable);
            }
            let updated = ProviderService::update_from_editor_with_outcome(
                &state,
                app_type,
                original_id.as_deref(),
                provider,
                editor_save,
            )
            .map_err(|e| e.to_string())?;
            serializable(updated)
        })
        .await
    })
}

fn delete_provider(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            app: String,
            id: String,
        }
        let Args { app, id } = parse(args)?;
        let state = context.require_state()?;
        blocking(move || {
            let app_type = to_app_type(&app)?;
            serializable(
                ProviderService::delete_with_outcome(&state, app_type, &id)
                    .map_err(|e| e.to_string())?,
            )
        })
        .await
    })
}

fn add_provider_to_live_config(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            app: String,
            id: String,
        }
        let Args { app, id } = parse(args)?;
        let state = context.require_state()?;
        blocking(move || {
            let app_type = to_app_type(&app)?;
            ProviderService::add_to_live_config(&state, app_type, &id)
                .map_err(|e| e.to_string())?;
            Ok(Value::Bool(true))
        })
        .await
    })
}

fn remove_provider_from_live_config(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            app: String,
            id: String,
        }
        let Args { app, id } = parse(args)?;
        let state = context.require_state()?;
        blocking(move || {
            let app_type = to_app_type(&app)?;
            ProviderService::remove_from_live_config(&state, app_type, &id)
                .map_err(|e| e.to_string())?;
            Ok(Value::Bool(true))
        })
        .await
    })
}

fn switch_provider(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            app: String,
            id: String,
        }
        let Args { app, id } = parse(args)?;
        let state = context.require_state()?;
        blocking(move || {
            let app_type = to_app_type(&app)?;
            let result =
                ProviderService::switch(&state, app_type, &id).map_err(|e| e.to_string())?;
            serializable(result)
        })
        .await
    })
}

fn get_provider_editor_view(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            app: String,
            settings_config: Value,
            category: Option<String>,
            provider_id: Option<String>,
        }
        let Args {
            app,
            settings_config,
            category,
            provider_id,
        } = parse(args)?;
        let state = context.require_state()?;
        blocking(move || {
            let app_type = to_app_type(&app)?;
            let category = ProviderService::editor_category(
                &state,
                &app_type,
                provider_id.as_deref(),
                category,
            )
            .map_err(|e| e.to_string())?;
            let view = ProviderService::editor_view(
                &state,
                app_type,
                &settings_config,
                category.as_deref(),
            )
            .map_err(|e| e.to_string())?;
            serializable(view)
        })
        .await
    })
}

fn import_default_config(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            app: String,
        }
        let Args { app } = parse(args)?;
        let state = context.require_state()?;
        blocking(move || {
            let app_type = to_app_type(&app)?;
            let imported = ProviderService::import_default_config(&state, app_type)
                .map_err(|e| e.to_string())?;
            Ok(Value::Bool(imported))
        })
        .await
    })
}

/// 累加模式应用（OpenCode / OpenClaw / Hermes）的「从 live 导入供应商」。
///
/// 通用导入 `import_default_config` 对这几个应用直接返回 false，它们各自有专门的
/// 同步函数——桌面版是三条同名命令，这里把同一批 service 函数接上，逻辑不重复。
fn import_additive_providers(
    context: Arc<Context>,
    import: fn(&crate::store::AppState) -> Result<usize, crate::error::AppError>,
) -> HandlerFuture {
    Box::pin(async move {
        let state = context.require_state()?;
        blocking(move || {
            import(&state)
                .map(|count| json!(count))
                .map_err(|error| error.to_string())
        })
        .await
    })
}

fn import_opencode_providers_from_live(context: Arc<Context>, _args: Value) -> HandlerFuture {
    import_additive_providers(
        context,
        crate::services::provider::import_opencode_providers_from_live,
    )
}

fn import_openclaw_providers_from_live(context: Arc<Context>, _args: Value) -> HandlerFuture {
    import_additive_providers(
        context,
        crate::services::provider::import_openclaw_providers_from_live,
    )
}

fn import_hermes_providers_from_live(context: Arc<Context>, _args: Value) -> HandlerFuture {
    import_additive_providers(
        context,
        crate::services::provider::import_hermes_providers_from_live,
    )
}

/// OpenCode 页用它判断“某个供应商是否已经在 opencode.json 里”。
fn get_opencode_live_provider_ids(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    deferred(|| {
        crate::opencode_config::get_providers()
            .map(|providers| providers.keys().cloned().collect::<Vec<String>>())
            .map_err(|error| error.to_string())
    })
}

fn import_zcode_providers_from_live(context: Arc<Context>, _args: Value) -> HandlerFuture {
    import_additive_providers(
        context,
        crate::services::provider::import_zcode_providers_from_live,
    )
}

fn set_qoder_default_model(context: Arc<Context>, args: Value) -> HandlerFuture {
    deferred(move || {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            provider_id: String,
            model: Option<String>,
        }
        let Args { provider_id, model } = parse(args)?;
        let state = context.require_state()?;
        ProviderService::set_qoder_default(&state, &provider_id, model.as_deref())
            .map_err(|error| error.to_string())
    })
}

fn get_zcode_live_provider_ids(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    deferred(|| {
        crate::zcode_config::get_providers()
            .map(|providers| providers.keys().cloned().collect::<Vec<_>>())
            .map_err(|error| error.to_string())
    })
}

fn get_opencode_default_model(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    deferred(|| crate::opencode_config::get_default_model().map_err(|error| error.to_string()))
}

fn set_opencode_default_model(_context: Arc<Context>, args: Value) -> HandlerFuture {
    #[derive(serde::Deserialize)]
    struct Args {
        model: String,
    }
    match parse::<Args>(args) {
        Ok(args) => deferred(move || {
            crate::opencode_config::set_default_model(&args.model)
                .map_err(|error| error.to_string())
        }),
        Err(error) => Box::pin(async move { Err(error) }),
    }
}

fn get_agy_admin_gateway_path(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    deferred(|| {
        Ok(crate::agy_config::admin_gateway_path().map(|path| path.to_string_lossy().into_owned()))
    })
}

fn get_agy_models(_context: Arc<Context>, args: Value) -> HandlerFuture {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Args {
        api_key: Option<String>,
        base_url: Option<String>,
    }
    Box::pin(async move {
        let args: Args = parse(args)?;
        serializable(
            crate::services::agy_model_fetch::get_agy_models(args.api_key, args.base_url).await?,
        )
    })
}

fn get_pi_current_state(context: Arc<Context>, _args: Value) -> HandlerFuture {
    deferred(move || {
        let state = context.require_state()?;
        crate::services::pi_state::PiStateService::current(&state)
            .map_err(|error| error.to_string())
    })
}

fn get_omp_current_state(context: Arc<Context>, _args: Value) -> HandlerFuture {
    deferred(move || {
        let state = context.require_state()?;
        crate::services::pi_state::PiStateService::current_omp(&state)
            .map_err(|error| error.to_string())
    })
}

fn get_pi_session_discovery(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    deferred(|| Ok(crate::session_manager::providers::pi::session_discovery()))
}

fn update_pi_provider_usage_script(context: Arc<Context>, args: Value) -> HandlerFuture {
    deferred(move || {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            app: Option<String>,
            id: String,
            usage_script: crate::provider::UsageScript,
        }
        let args: Args = parse(args)?;
        let state = context.require_state()?;
        ProviderService::update_pi_usage_script(
            &state,
            to_app_type(args.app.as_deref().unwrap_or("pi"))?,
            &args.id,
            args.usage_script,
        )
        .map_err(|error| error.to_string())
    })
}

fn update_providers_sort_order(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        static SORT_ORDER_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        #[derive(serde::Deserialize)]
        struct Args {
            app: String,
            updates: Vec<ProviderSortUpdate>,
        }
        let Args { app, updates } = parse(args)?;
        let state = context.require_state()?;
        let app_type = to_app_type(&app)?;
        let _serial = SORT_ORDER_LOCK.lock().await;
        let sort_state = state.clone();
        let sort_app = app_type.clone();
        let changed = blocking(move || {
            ProviderService::update_sort_order(&sort_state, sort_app, updates)
                .map_err(|error| error.to_string())
        })
        .await?;
        crate::mode::controller::sync_stack_order(&state, &app_type).await.map_err(|error| {
            format!("排序已保存，但聚合模型顺序没能更新: {error} (Sort order saved, but the aggregated model order could not be updated)")
        })?;
        Ok(Value::Bool(changed))
    })
}

fn ensure_codex_official_provider(context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        let state = context.require_state()?;
        blocking(move || {
            let ensured = state
                .db
                .ensure_official_seed_by_id(
                    crate::database::CODEX_OFFICIAL_PROVIDER_ID,
                    AppType::Codex,
                )
                .map_err(|e| e.to_string())?;
            Ok(Value::Bool(ensured))
        })
        .await
    })
}

fn ensure_grokbuild_official_provider(context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        let state = context.require_state()?;
        blocking(move || {
            let ensured = state
                .db
                .ensure_official_seed_by_id(
                    crate::database::GROKBUILD_OFFICIAL_PROVIDER_ID,
                    AppType::GrokBuild,
                )
                .map_err(|e| e.to_string())?;
            Ok(Value::Bool(ensured))
        })
        .await
    })
}

fn ensure_claude_desktop_official_provider(context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        let state = context.require_state()?;
        blocking(move || {
            let ensured = state
                .db
                .ensure_official_seed_by_id(
                    crate::database::CLAUDE_DESKTOP_OFFICIAL_PROVIDER_ID,
                    AppType::ClaudeDesktop,
                )
                .map_err(|e| e.to_string())?;
            Ok(Value::Bool(ensured))
        })
        .await
    })
}

fn get_claude_desktop_status(context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        let state = context.require_state()?;
        let proxy_running = state.proxy_service.is_running().await;
        let status = crate::claude_desktop_config::get_status(state.db.as_ref(), proxy_running)
            .map_err(|e| e.to_string())?;
        serializable(status)
    })
}

fn get_claude_desktop_default_routes(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move { serializable(crate::claude_desktop_config::default_proxy_routes()) })
}

// ============================================================================
// 自定义图标库（「我的图标」）
// ============================================================================

fn get_custom_icons(context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        let state = context.require_state()?;
        blocking(move || {
            let icons = crate::services::provider::icon::list_library_icons(&state.db)
                .map_err(|e| e.to_string())?;
            serializable(icons)
        })
        .await
    })
}

fn add_custom_icon(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            name: String,
            data: String,
        }
        let Args { name, data } = parse(args)?;
        let state = context.require_state()?;
        blocking(move || {
            let result = crate::services::provider::icon::add_library_icon(&state.db, &name, &data)
                .map_err(|e| e.to_string())?;
            serializable(result)
        })
        .await
    })
}

fn rename_custom_icon(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            id: String,
            name: String,
        }
        let Args { id, name } = parse(args)?;
        let state = context.require_state()?;
        blocking(move || {
            let icon = crate::services::provider::icon::rename_library_icon(&state.db, &id, &name)
                .map_err(|e| e.to_string())?;
            serializable(icon)
        })
        .await
    })
}

fn delete_custom_icon(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            id: String,
        }
        let Args { id } = parse(args)?;
        let state = context.require_state()?;
        blocking(move || {
            crate::services::provider::icon::delete_library_icon(&state.db, &id)
                .map_err(|e| e.to_string())?;
            Ok(Value::Null)
        })
        .await
    })
}

// ============================================================================
// 代理状态（服务端不跑本地代理，但界面需要能渲染）
// ============================================================================

fn get_proxy_status(context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        let state = context.require_state()?;
        let status = state.proxy_service.get_status().await?;
        serializable(status)
    })
}

fn get_proxy_takeover_status(context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        let state = context.require_state()?;
        let status = state.proxy_service.get_takeover_status().await?;
        serializable(status)
    })
}

// ============================================================================
// 本地路由（代理）
// ============================================================================

/// 只有支持本地路由的应用才有代理配置、故障转移和熔断设置。
fn require_proxy_app(app_type: &str) -> Result<AppType, String> {
    let app = AppType::from_str(app_type).map_err(|error| format!("无效的应用类型: {error}"))?;
    if !app.spec().local_proxy {
        return Err(format!("{} 不支持本地路由", app.as_str()));
    }
    Ok(app)
}

/// 有直连 / 路由模式的应用（含 Claude Desktop）：进出路由、换路由、看模式。
/// 和桌面版 `commands::proxy::require_mode_app` 保持一致。
fn require_mode_app(app_type: &str) -> Result<AppType, String> {
    let app = AppType::from_str(app_type).map_err(|error| format!("无效的应用类型: {error}"))?;
    if !app.spec().route_mode {
        return Err(format!("{} 不支持本地路由", app.as_str()));
    }
    Ok(app)
}

fn start_proxy_server(context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        let state = context.require_state()?;
        let info = state.proxy_service.start().await?;
        serializable(info)
    })
}

fn stop_proxy_server(context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        let state = context.require_state()?;
        // 与桌面版一致：还有应用处于接管状态时先不停止，避免 CLI 指向一个已关闭的端口
        let takeover = state.proxy_service.get_takeover_status().await?;
        if takeover.claude
            || takeover.codex
            || takeover.gemini
            || takeover.grokbuild
            || takeover.claude_desktop
        {
            return Err(
                "仍有应用处于代理接管状态，请先在设置中关闭对应应用接管后再停止本地路由。"
                    .to_string(),
            );
        }
        state.proxy_service.stop().await?;
        Ok(Value::Bool(true))
    })
}

/// 关闭本地路由：所有应用退回直连，再停止代理服务器。
fn stop_proxy_with_restore(context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        let state = context.require_state()?;
        crate::mode::controller::exit_all(&state).await?;
        Ok(Value::Bool(true))
    })
}

fn get_global_proxy_config(context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        let state = context.require_state()?;
        let config = state
            .db
            .get_global_proxy_config()
            .await
            .map_err(|e| e.to_string())?;
        serializable(config)
    })
}

fn update_global_proxy_config(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            config: crate::proxy::types::GlobalProxyConfig,
        }
        let Args { config } = parse(args)?;
        let state = context.require_state()?;

        // 地址/端口变了就重启服务，并按新地址重写接上路由的客户端
        let restarted = state.proxy_service.update_global_config(&config).await?;
        if restarted {
            crate::mode::controller::resync_routes(&state).await?;
        }
        Ok(Value::Bool(true))
    })
}

fn get_proxy_config_for_app(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            app_type: String,
        }
        let Args { app_type } = parse(args)?;
        require_proxy_app(&app_type)?;

        let state = context.require_state()?;
        let config = state
            .db
            .get_proxy_config_for_app(&to_app_type(&app_type)?)
            .await
            .map_err(|e| e.to_string())?;
        serializable(config)
    })
}

fn update_proxy_config_for_app(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            config: crate::proxy::types::AppProxyConfig,
        }
        let Args { config } = parse(args)?;
        let state = context.require_state()?;

        let app_type = config.app_type.clone();
        let app = require_proxy_app(&app_type)?;
        let circuit_config = crate::proxy::CircuitBreakerConfig::from(&config);

        let mut config = config;
        // `enabled` 是模式的镜像，只由进入 / 退出代理改写
        config.enabled = crate::mode::current::is_proxy(&app);

        state
            .db
            .update_proxy_config_for_app(config)
            .await
            .map_err(|e| e.to_string())?;

        state
            .proxy_service
            .update_circuit_breaker_config_for_app(&app, circuit_config)
            .await?;
        Ok(Value::Bool(true))
    })
}

// ============================================================================
// 模式（直连 / 路由）
// ============================================================================

fn get_app_mode(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            app_type: String,
        }
        let Args { app_type } = parse(args)?;
        let app = require_mode_app(&app_type)?;
        let state = context.require_state()?;
        blocking(move || {
            let view =
                crate::mode::controller::app_mode_view(&state, &app).map_err(|e| e.to_string())?;
            serializable(view)
        })
        .await
    })
}

fn set_proxy_takeover_for_app(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            app_type: String,
            enabled: bool,
            stack: Option<bool>,
            route: Option<String>,
        }
        let Args {
            app_type,
            enabled,
            stack,
            route,
        } = parse(args)?;
        let app = require_mode_app(&app_type)?;
        let state = context.require_state()?;

        if enabled {
            crate::mode::controller::enter_with_route(
                &state,
                &app,
                stack.unwrap_or(false),
                route.as_deref(),
            )
            .await?;
        } else {
            crate::mode::controller::exit(&state, &app).await?;
        }
        Ok(Value::Bool(true))
    })
}

fn set_proxy_route(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            app_type: String,
            provider_id: String,
        }
        let Args {
            app_type,
            provider_id,
        } = parse(args)?;
        let app = require_mode_app(&app_type)?;
        let state = context.require_state()?;

        let result = crate::mode::controller::set_route(&state, &app, &provider_id).await?;
        serializable(result)
    })
}

fn get_direct_provider(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            app_type: String,
        }
        let Args { app_type } = parse(args)?;
        let app = require_mode_app(&app_type)?;
        let state = context.require_state()?;
        blocking(move || {
            let provider_id = crate::mode::controller::direct_provider_id(&state, &app)
                .map_err(|e| e.to_string())?;
            serializable(provider_id)
        })
        .await
    })
}

// ============================================================================
// 故障转移队列（与桌面命令共用 `services::failover`）
// ============================================================================

fn get_failover_queue(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            app_type: String,
        }
        let Args { app_type } = parse(args)?;
        let state = context.require_state()?;
        let queue = crate::services::failover::get_queue(&state, &app_type).await?;
        serializable(queue)
    })
}

fn get_available_providers_for_failover(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            app_type: String,
        }
        let Args { app_type } = parse(args)?;
        let state = context.require_state()?;
        let providers =
            crate::services::failover::get_available_providers(&state, &app_type).await?;
        serializable(providers)
    })
}

fn add_to_failover_queue(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            app_type: String,
            provider_id: String,
        }
        let Args {
            app_type,
            provider_id,
        } = parse(args)?;
        let state = context.require_state()?;
        crate::services::failover::add(&state, &app_type, &provider_id).await?;
        Ok(Value::Bool(true))
    })
}

fn remove_from_failover_queue(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            app_type: String,
            provider_id: String,
        }
        let Args {
            app_type,
            provider_id,
        } = parse(args)?;
        let state = context.require_state()?;
        crate::services::failover::remove(&state, &app_type, &provider_id).await?;
        Ok(Value::Bool(true))
    })
}

fn get_auto_failover_enabled(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            app_type: String,
        }
        let Args { app_type } = parse(args)?;
        let state = context.require_state()?;
        let enabled = crate::services::failover::auto_failover_enabled(&state, &app_type).await?;
        serializable(enabled)
    })
}

fn set_auto_failover_enabled(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            app_type: String,
            enabled: bool,
        }
        let Args { app_type, enabled } = parse(args)?;
        let state = context.require_state()?;

        let p1_provider_id =
            crate::services::failover::set_auto_failover_enabled(&state, &app_type, enabled)
                .await?;

        if let Some(provider_id) = p1_provider_id {
            // 与桌面命令同名同 payload：前端据此刷新当前供应商
            crate::event_sink::emit(
                "provider-switched",
                json!({
                    "appType": app_type,
                    "providerId": provider_id,
                    "source": "failoverEnabled"
                }),
            );
        }
        Ok(Value::Bool(true))
    })
}

// ============================================================================
// 导入导出与数据库备份
//
// 桌面的文件对话框在浏览器里没有对应物：shim 用 `open_file_dialog` 选择文件后
// POST 到 `/api/upload`，拿到**服务端路径**再交给下面这些命令；导出方向则由
// `web_allocate_export_path` 分配一个服务端路径，导出成功后 shim 触发
// `/api/download`。
// ============================================================================

/// 为一次导出分配服务端路径（仅前端 shim 使用）。
fn web_allocate_export_path(_context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            default_name: String,
        }
        let Args { default_name } = parse(args)?;

        let _transfer = super::files::TRANSFER_LOCK.lock().await;
        let path = super::files::allocate("exports", &default_name)?;
        Ok(Value::String(path.to_string_lossy().into_owned()))
    })
}

fn export_config_to_file(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            file_path: String,
        }
        let Args { file_path } = parse(args)?;
        let state = context.require_state()?;
        let _transfer = super::files::TRANSFER_LOCK.lock().await;
        let result = crate::services::import_export::export_to_file(&state, &file_path).await?;
        let export_root = crate::config::get_app_config_dir()
            .join("exports")
            .canonicalize()
            .map_err(|e| e.to_string())?;
        let path = std::path::Path::new(&file_path)
            .canonicalize()
            .map_err(|e| e.to_string())?;
        if path.starts_with(export_root)
            && super::files::usage()? > super::files::MAX_TRANSFER_BYTES
        {
            let _ = std::fs::remove_file(path);
            return Err("临时传输目录已达到 512 MiB，导出已取消".into());
        }
        Ok(result)
    })
}

fn import_config_from_file(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            file_path: String,
        }
        let Args { file_path } = parse(args)?;
        let state = context.require_state()?;
        crate::services::import_export::import_from_file(&state, &file_path).await
    })
}

fn create_db_backup(context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        let state = context.require_state()?;
        let file_name = crate::services::import_export::create_backup(&state).await?;
        Ok(Value::String(file_name))
    })
}

fn list_db_backups(context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        context.require_state()?;
        let backups = crate::services::import_export::list_backups()?;
        serializable(backups)
    })
}

fn restore_db_backup(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            filename: String,
        }
        let Args { filename } = parse(args)?;
        let state = context.require_state()?;
        crate::services::import_export::restore_backup(&state, &filename).await
    })
}

fn rename_db_backup(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            old_filename: String,
            new_name: String,
        }
        let Args {
            old_filename,
            new_name,
        } = parse(args)?;
        context.require_state()?;
        let renamed = crate::services::import_export::rename_backup(&old_filename, &new_name)?;
        Ok(Value::String(renamed))
    })
}

fn delete_db_backup(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            filename: String,
        }
        let Args { filename } = parse(args)?;
        context.require_state()?;
        crate::services::import_export::delete_backup(&filename)?;
        Ok(Value::Bool(true))
    })
}

// ============================================================================
// 会话浏览
//
// 读的是**服务端这台机器**上各 CLI 工具留下的会话文件——在服务器上跑 CLI
// 的场景里这正是要看的东西。桌面的终端/文件管理器相关命令在服务端没有对应物。
// ============================================================================

fn sync_session_index(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    deferred(|| {
        let status = crate::session_manager::search::start_sync_with_loader(
            |status| {
                if let Ok(value) = serde_json::to_value(status) {
                    crate::event_sink::emit("session-index-status", value);
                }
            },
            super::sessions::load_index_messages,
        );
        serializable(status)
    })
}

fn search_request_id(id: &str) -> Result<uuid::Uuid, String> {
    uuid::Uuid::parse_str(id).map_err(|_| "Invalid session search request ID".to_string())
}

fn cancel_session_content_search(_context: Arc<Context>, args: Value) -> HandlerFuture {
    deferred(move || {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            request_id: String,
        }
        let Args { request_id } = parse(args)?;
        let id = search_request_id(&request_id)?;
        crate::session_manager::search::cancel_search(&id.to_string());
        Ok(())
    })
}

fn search_session_content(_context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            query: String,
            provider_ids: Option<Vec<String>>,
            limit: Option<usize>,
            request_id: Option<String>,
        }
        let args: Args = parse(args)?;
        let id = args
            .request_id
            .as_deref()
            .map(search_request_id)
            .transpose()?
            .unwrap_or_else(uuid::Uuid::new_v4);
        let request = crate::session_manager::search::begin_search(id.to_string());
        blocking(move || {
            serializable(crate::session_manager::search::search(
                &args.query,
                args.provider_ids,
                args.limit
                    .unwrap_or(crate::session_manager::search::DEFAULT_LIMIT)
                    .min(crate::session_manager::search::DEFAULT_LIMIT),
                request,
            )?)
        })
        .await
    })
}

fn clear_session_index(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    deferred(|| {
        crate::session_manager::search::clear()?;
        Ok(true)
    })
}

fn list_sessions(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        let sessions = blocking(|| Ok(crate::session_manager::scan_sessions())).await?;
        serializable(sessions)
    })
}

fn get_session_messages(_context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            provider_id: String,
            source_path: String,
        }
        let Args {
            provider_id,
            source_path,
        } = parse(args)?;

        super::sessions::run(move || {
            let loaded = super::sessions::load(&provider_id, &source_path)?;
            serializable(&loaded.transcript.messages)
        })
        .await
    })
}

/// 一次性返回整段会话（含轮次索引）。
///
/// 兼容旧调用的完整 JSON 接口，同样受会话读取限额保护。
/// 当前浏览器优先使用 `/api/session-transcript` 的 NDJSON 分块传输。
fn web_session_transcript(_context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            provider_id: String,
            source_path: String,
        }
        let Args {
            provider_id,
            source_path,
        } = parse(args)?;

        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Payload<'a> {
            messages: &'a [crate::session_manager::SessionMessage],
            turns: &'a [crate::session_manager::model::TurnIndex],
            approx_bytes: u64,
            cached: bool,
            parse_ms: u64,
        }

        super::sessions::run(move || {
            let loaded = super::sessions::load(&provider_id, &source_path)?;
            serializable(Payload {
                messages: &loaded.transcript.messages,
                turns: &loaded.transcript.turns,
                approx_bytes: loaded.transcript.approx_bytes as u64,
                cached: loaded.cached,
                parse_ms: loaded.parse_ms,
            })
        })
        .await
    })
}

fn get_session_block_content(_context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            provider_id: String,
            source_path: String,
            content_ref: crate::session_manager::model::ContentRef,
            offset: Option<u32>,
            limit: Option<u32>,
        }
        let Args {
            provider_id,
            source_path,
            content_ref,
            offset,
            limit,
        } = parse(args)?;

        super::sessions::run(move || {
            let source =
                crate::session_manager::content::validate_source(&provider_id, &source_path)?;
            let full = crate::session_manager::content::resolve_content_ref(&source, &content_ref)?;
            Ok(crate::session_manager::content::paginate(
                &full, offset, limit,
            ))
        })
        .await
        .and_then(serializable)
    })
}

fn delete_session(_context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            provider_id: String,
            session_id: String,
            source_path: String,
        }
        let Args {
            provider_id,
            session_id,
            source_path,
        } = parse(args)?;

        blocking(move || {
            crate::session_manager::delete_session(&provider_id, &session_id, &source_path)
        })
        .await
        .and_then(serializable)
    })
}

fn delete_sessions(_context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            items: Vec<crate::session_manager::DeleteSessionRequest>,
        }
        let Args { items } = parse(args)?;
        blocking(move || Ok(crate::session_manager::delete_sessions(&items)))
            .await
            .and_then(serializable)
    })
}

/// 导出会话为 Markdown：服务端写进 `<配置目录>/exports/`，前端随后下载
/// （与配置导出一致，见 `web_allocate_export_path`）。
fn export_session_markdown(_context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            default_name: String,
            content: String,
        }
        let Args {
            default_name,
            content,
        } = parse(args)?;

        let _transfer = super::files::TRANSFER_LOCK.lock().await;
        let path = super::files::allocate("exports", &default_name)?;
        if super::files::usage()? + content.len() as u64 > super::files::MAX_TRANSFER_BYTES {
            return Err("临时传输目录已达到 512 MiB".into());
        }
        crate::config::atomic_write_private(&path, content.as_bytes())
            .map_err(|e| e.to_string())?;
        Ok(Value::String(path.to_string_lossy().into_owned()))
    })
}

/// 在文件管理器中显示路径：服务端没有桌面会话。
fn reveal_session_path(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        Err("Web 模式下没有文件管理器，请在服务器上直接查看该路径".to_string())
    })
}

/// 在终端里恢复会话：服务端没有桌面终端。
fn launch_session_terminal(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        Err("Web 模式下不能打开终端；请在服务器上用 CLI 自行恢复会话".to_string())
    })
}

fn get_openclaw_live_provider_ids(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    deferred(|| {
        crate::openclaw_config::get_providers()
            .map(|providers| providers.keys().cloned().collect::<Vec<String>>())
            .map_err(|error| error.to_string())
    })
}

fn get_hermes_live_provider_ids(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    deferred(|| {
        crate::hermes_config::get_providers()
            .map(|providers| providers.keys().cloned().collect::<Vec<String>>())
            .map_err(|error| error.to_string())
    })
}

fn get_hermes_model_config(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    deferred(|| crate::hermes_config::get_model_config().map_err(|error| error.to_string()))
}

fn get_openclaw_default_model(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    deferred(|| crate::openclaw_config::get_default_model().map_err(|error| error.to_string()))
}

fn get_openclaw_model_catalog(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    deferred(|| crate::openclaw_config::get_model_catalog().map_err(|error| error.to_string()))
}

fn set_openclaw_default_model(_context: Arc<Context>, args: Value) -> HandlerFuture {
    #[derive(serde::Deserialize)]
    struct Args {
        model: crate::openclaw_config::OpenClawDefaultModel,
    }
    match parse::<Args>(args) {
        Ok(args) => deferred(move || {
            crate::openclaw_config::set_default_model(&args.model).map_err(|e| e.to_string())
        }),
        Err(error) => Box::pin(async move { Err(error) }),
    }
}

fn get_openclaw_live_provider(_context: Arc<Context>, args: Value) -> HandlerFuture {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Args {
        provider_id: String,
    }
    match parse::<Args>(args) {
        Ok(args) => deferred(move || {
            crate::openclaw_config::get_provider(&args.provider_id).map_err(|e| e.to_string())
        }),
        Err(error) => Box::pin(async move { Err(error) }),
    }
}

fn get_hermes_live_provider(_context: Arc<Context>, args: Value) -> HandlerFuture {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Args {
        provider_id: String,
    }
    match parse::<Args>(args) {
        Ok(args) => deferred(move || {
            crate::hermes_config::get_provider(&args.provider_id).map_err(|e| e.to_string())
        }),
        Err(error) => Box::pin(async move { Err(error) }),
    }
}

fn get_app_config_dir_override(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    deferred(|| {
        Ok(crate::app_store::get_app_config_dir_override()
            .map(|path| path.to_string_lossy().into_owned()))
    })
}
fn get_log_config(context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        let state = context.require_state()?;
        deferred(move || state.db.get_log_config().map_err(|error| error.to_string())).await
    })
}
fn set_log_config(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            config: crate::proxy::types::LogConfig,
        }
        let args: Args = parse(args)?;
        let state = context.require_state()?;
        deferred(move || {
            state
                .db
                .set_log_config(&args.config)
                .map_err(|error| error.to_string())?;
            log::set_max_level(args.config.to_level_filter());
            Ok(true)
        })
        .await
    })
}

fn fetch_models_for_config(_context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Args {
            base_url: String,
            api_key: String,
            is_full_url: Option<bool>,
            models_url: Option<String>,
            custom_user_agent: Option<String>,
            api_format: Option<String>,
            request_headers: Option<std::collections::BTreeMap<String, String>>,
            include_non_chat_models: Option<bool>,
        }
        let args: Args = parse(args)?;
        let user_agent =
            crate::provider::parse_custom_user_agent(args.custom_user_agent.as_deref())
                .ok()
                .flatten();
        serializable(
            crate::services::model_fetch::fetch_models(
                &args.base_url,
                &args.api_key,
                args.is_full_url.unwrap_or(false),
                args.models_url.as_deref(),
                user_agent,
                args.api_format.as_deref(),
                args.request_headers.as_ref(),
                args.include_non_chat_models.unwrap_or(false),
            )
            .await?,
        )
    })
}

fn workbuddy_model_owners(_context: Arc<Context>, _args: Value) -> HandlerFuture {
    deferred(|| crate::workbuddy_config::model_owners().map_err(|e| e.to_string()))
}

fn get_privacy_filter_config(context: Arc<Context>, _args: Value) -> HandlerFuture {
    Box::pin(async move {
        let state = context.require_state()?;
        deferred(move || {
            state
                .db
                .get_privacy_filter_config()
                .map_err(|e| e.to_string())
        })
        .await
    })
}

fn set_privacy_filter_config(context: Arc<Context>, args: Value) -> HandlerFuture {
    Box::pin(async move {
        #[derive(serde::Deserialize)]
        struct Args {
            config: crate::proxy::types::PrivacyFilterConfig,
        }
        let Args { config } = parse(args)?;
        let state = context.require_state()?;
        deferred(move || {
            state
                .db
                .set_privacy_filter_config(&config)
                .map_err(|e| e.to_string())?;
            if config.enabled {
                std::thread::spawn(crate::proxy::privacy_filter::warm_up);
            }
            Ok(true)
        })
        .await
    })
}
