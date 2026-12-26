//! Usage script execution
//!
//! Handles executing and formatting usage query results.

use crate::app_config::AppType;
use crate::error::AppError;
use crate::provider::Provider;
use crate::provider::{UsageData, UsageResult, UsageScript};
use crate::settings;
use crate::store::AppState;
use crate::usage_script;

/// 日志用的错误文本：HTTP 错误只留状态（正文是上游回显、截断过，没法可靠脱敏）；其余
/// 文本里的 URL 只留 origin（请求错误会带上完整地址，凭据可能在路径或查询参数里），
/// 再按已知凭据精确脱敏。
fn usage_error_for_log(
    text: &str,
    api_key: &str,
    access_token: Option<&str>,
    user_id: Option<&str>,
) -> String {
    // 从协议头一直吃到下一个空白：路径和查询里可能有括号、引号，提前截断会把后面的
    // 凭据漏出去。宁可把紧跟的标点一起吞掉，日志只剩 origin。
    static URL_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)[a-z][a-z0-9+.-]*://\S+").expect("valid regex")
    });
    let text = match text.strip_prefix("HTTP ") {
        Some(rest) => {
            let status = rest.split(" : ").next().unwrap_or(rest);
            return format!("HTTP {status}（响应正文未记录）");
        }
        None => text,
    };
    let without_urls = URL_RE.replace_all(text, |caps: &regex::Captures<'_>| {
        crate::redact_url_origin_for_log(&caps[0])
    });
    let secrets: Vec<String> = [Some(api_key), access_token, user_id]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    crate::redact_known_secrets_strict(&without_urls, &secrets)
}

/// Execute usage script and format result (private helper method)
pub(crate) async fn execute_and_format_usage_result(
    script_code: &str,
    api_key: &str,
    base_url: &str,
    timeout: u64,
    access_token: Option<&str>,
    user_id: Option<&str>,
    template_type: Option<&str>,
) -> Result<UsageResult, AppError> {
    match usage_script::execute_usage_script(
        script_code,
        api_key,
        base_url,
        timeout,
        access_token,
        user_id,
        template_type,
    )
    .await
    {
        Ok(data) => {
            let format_error = |e: serde_json::Error| {
                log::warn!(
                    "[Usage] 用量脚本返回的数据格式错误 ({}): {}",
                    crate::redact_url_origin_for_log(base_url),
                    usage_error_for_log(&e.to_string(), api_key, access_token, user_id)
                );
                AppError::localized(
                    "usage_script.data_format_error",
                    format!("数据格式错误: {e}"),
                    format!("Data format error: {e}"),
                )
            };
            let usage_list: Vec<UsageData> = if data.is_array() {
                serde_json::from_value(data).map_err(format_error)?
            } else {
                let single: UsageData = serde_json::from_value(data).map_err(format_error)?;
                vec![single]
            };

            Ok(UsageResult {
                success: true,
                data: Some(usage_list),
                error: None,
            })
        }
        Err(err) => {
            // 失败原因前端已经显示，这里留一条日志方便事后排查（#7098）。只记 origin，
            // 错误文本按已知凭据脱敏。
            log::warn!(
                "[Usage] 用量脚本查询失败 ({}): {}",
                crate::redact_url_origin_for_log(base_url),
                usage_error_for_log(&err.to_string(), api_key, access_token, user_id)
            );

            // 瞬时传输失败（send 失败/超时、读体中断）以 Err 传播，让前端 invoke
            // reject → react-query retry 并保留上次成功值；按错误 key 判定而非
            // 文案匹配。其余脚本/配置/HTTP 业务错误折叠成 success:false 展示文案。
            if let AppError::Localized { key, .. } = &err {
                if matches!(
                    *key,
                    "usage_script.request_failed" | "usage_script.read_response_failed"
                ) {
                    return Err(err);
                }
            }

            let lang = settings::get_settings()
                .language
                .unwrap_or_else(|| "zh".to_string());

            let msg = match err {
                AppError::Localized { zh, en, .. } => {
                    if lang == "en" || lang == "de" || lang == "tr" || lang == "ko" || lang == "ru"
                    {
                        en
                    } else {
                        zh
                    }
                }
                other => other.to_string(),
            };

            Ok(UsageResult {
                success: false,
                data: None,
                error: Some(msg),
            })
        }
    }
}

/// Resolve `(api_key, base_url)` for the JS-script path: explicit non-empty
/// script values win, otherwise fall back to the provider's stored config via
/// `Provider::resolve_usage_credentials` — the same per-app resolver the
/// native balance/coding-plan path and the frontend `getProviderCredentials`
/// use, so `{{apiKey}}`/`{{baseUrl}}` match what the UI shows for them.
fn resolve_script_credentials(
    app_type: &AppType,
    provider: &crate::provider::Provider,
    api_key: Option<&str>,
    base_url: Option<&str>,
) -> (String, String) {
    let (provider_base_url, provider_api_key) = provider.resolve_usage_credentials(app_type);

    let api_key = api_key
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or(provider_api_key);

    let base_url = base_url
        .map(str::trim)
        .filter(|value| !value.is_empty())
        // Trim like the provider path so `{{baseUrl}}/path` never doubles the slash.
        .map(|value| value.trim_end_matches('/').to_owned())
        .unwrap_or(provider_base_url);

    // Qoder 的 Key 可以写成 `${VAR}` 引用环境变量，脚本里显式填的也按同样规则解析。
    let api_key = if matches!(app_type, AppType::Qoder) {
        crate::qoder_config::resolve_credential(&api_key)
    } else {
        api_key
    };
    (api_key, base_url)
}

fn load_usage_provider(
    state: &AppState,
    app_type: &AppType,
    provider_id: &str,
) -> Result<Option<crate::provider::Provider>, AppError> {
    let mut provider = state
        .db
        .get_provider_rows(app_type)?
        .get(provider_id)?
        .cloned();
    // Qoder 的地址和 Key 以 settings.json 为准：在 Qoder 里改过之后，不等刷新列表也按新的查。
    if matches!(app_type, AppType::Qoder) {
        if let Some(provider) = provider.as_mut() {
            if let Some(native) =
                crate::qoder_models::providers(crate::qoder_config::current_edition())?
                    .shift_remove(provider_id)
            {
                provider.settings_config = native;
            }
        }
    }
    Ok(provider)
}

/// Query provider usage (using saved script configuration)
pub async fn query_usage(
    state: &AppState,
    app_type: AppType,
    provider_id: &str,
) -> Result<UsageResult, AppError> {
    let (script_code, timeout, api_key, base_url, access_token, user_id, template_type) = {
        let provider = load_usage_provider(state, &app_type, provider_id)?;
        let provider = provider.as_ref().ok_or_else(|| {
            AppError::localized(
                "provider.not_found",
                format!("供应商不存在: {provider_id}"),
                format!("Provider not found: {provider_id}"),
            )
        })?;

        let usage_script = provider
            .meta
            .as_ref()
            .and_then(|m| m.usage_script.as_ref())
            .ok_or_else(|| {
                AppError::localized(
                    "provider.usage.script.missing",
                    "未配置用量查询脚本",
                    "Usage script is not configured",
                )
            })?;
        if !usage_script.enabled {
            return Err(AppError::localized(
                "provider.usage.disabled",
                "用量查询未启用",
                "Usage query is disabled",
            ));
        }

        // Get credentials: prioritize UsageScript values, fallback to provider config
        let (api_key, base_url) = resolve_script_credentials(
            &app_type,
            provider,
            usage_script.api_key.as_deref(),
            usage_script.base_url.as_deref(),
        );

        (
            usage_script.code.clone(),
            usage_script.timeout.unwrap_or(10),
            api_key,
            base_url,
            usage_script.access_token.clone(),
            usage_script.user_id.clone(),
            usage_script.template_type.clone(),
        )
    };

    execute_and_format_usage_result(
        &script_code,
        &api_key,
        &base_url,
        timeout,
        access_token.as_deref(),
        user_id.as_deref(),
        template_type.as_deref(),
    )
    .await
}

// Web 用量分发由 server feature 编译；Coding Plan 查询由两个运行时共用。
/// UsageScript 的模板类型标记。
#[cfg(feature = "server")]
pub const TEMPLATE_TYPE_GITHUB_COPILOT: &str = "github_copilot";
#[cfg(feature = "server")]
pub const TEMPLATE_TYPE_TOKEN_PLAN: &str = "token_plan";
#[cfg(feature = "server")]
pub const TEMPLATE_TYPE_BALANCE: &str = "balance";
#[cfg(feature = "server")]
pub const TEMPLATE_TYPE_OFFICIAL_SUBSCRIPTION: &str = "official_subscription";

/// 配额百分比 → 前端用的用量结果（0..100，`extra` 放重置时间）。
#[cfg(feature = "server")]
pub fn subscription_quota_to_usage_result(
    quota: crate::services::subscription::SubscriptionQuota,
) -> UsageResult {
    if !quota.success {
        return UsageResult {
            success: false,
            data: None,
            error: quota.error.or(quota.credential_message),
        };
    }

    let data: Vec<UsageData> = quota
        .tiers
        .iter()
        .map(|tier| UsageData {
            pace_window: tier.pace_window,
            plan_name: Some(tier.name.clone()),
            remaining: Some(100.0 - tier.utilization),
            remaining_kind: None,
            total: Some(100.0),
            used: Some(tier.utilization),
            unit: Some("%".to_string()),
            is_valid: Some(true),
            invalid_message: None,
            extra: tier.resets_at.clone(),
        })
        .collect();

    UsageResult {
        success: true,
        data: if data.is_empty() { None } else { Some(data) },
        error: None,
    }
}

/// Resolve `(base_url, api_key)` for native usage queries, delegating to the
/// per-app resolver on `Provider`. Missing provider → empty credentials.
pub fn resolve_native_credentials(
    app_type: &AppType,
    provider: Option<&Provider>,
) -> (String, String) {
    provider
        .map(|p| p.resolve_usage_credentials(app_type))
        .unwrap_or_default()
}

/// ZenMux 这类把额度信息放在脚本里的供应商，优先用脚本里的凭据。
pub(crate) fn resolve_coding_plan_credentials(
    app_type: &AppType,
    provider: Option<&Provider>,
    usage_script: Option<&UsageScript>,
) -> (String, String) {
    let is_zenmux = usage_script
        .and_then(|s| s.coding_plan_provider.as_deref())
        .map(|provider| provider.eq_ignore_ascii_case("zenmux"))
        .unwrap_or(false);

    if !is_zenmux {
        return resolve_native_credentials(app_type, provider);
    }

    let script_base_url = usage_script
        .and_then(|s| s.base_url.as_deref())
        .unwrap_or("")
        .trim_end_matches('/')
        .to_string();
    let script_api_key = usage_script
        .and_then(|s| s.api_key.as_deref())
        .unwrap_or("")
        .to_string();

    if !script_base_url.is_empty() && !script_api_key.is_empty() {
        return (script_base_url, script_api_key);
    }

    let native = resolve_native_credentials(app_type, provider);
    if !native.0.is_empty() && !native.1.is_empty() {
        native
    } else {
        (script_base_url, script_api_key)
    }
}

/// 两种运行时共用 Coding Plan 查询、智谱余额回退和用量结果转换。
pub(crate) async fn query_coding_plan_usage(
    app_type: &AppType,
    provider: Option<&Provider>,
    usage_script: Option<&UsageScript>,
) -> Result<UsageResult, String> {
    let (base_url, api_key) = resolve_coding_plan_credentials(app_type, provider, usage_script);

    // 火山方舟用账号 AK/SK 签名查询用量（存于 usage_script，与推理 api_key 分离）；
    // 其他供应商为 None，service 层沿用 api_key。
    let access_key_id = usage_script.and_then(|s| s.access_key_id.clone());
    let secret_access_key = usage_script.and_then(|s| s.secret_access_key.clone());
    // 智谱团队版：显式 provider 标识 + 组织/项目 ID（与个人版智谱 base_url 相同，
    // 靠 coding_plan_provider == "zhipu_team" 在 service 层路由）。
    let coding_plan_provider = usage_script.and_then(|s| s.coding_plan_provider.clone());
    let team_organization_id = usage_script.and_then(|s| s.team_organization_id.clone());
    let team_project_id = usage_script.and_then(|s| s.team_project_id.clone());

    let outcome = crate::services::coding_plan::query_coding_plan(
        &base_url,
        &api_key,
        access_key_id.as_deref(),
        secret_access_key.as_deref(),
        coding_plan_provider.as_deref(),
        team_organization_id.as_deref(),
        team_project_id.as_deref(),
    )
    .await
    .map_err(|e| format!("Failed to query coding plan: {e}"))?;

    // 智谱按量账户没有 Coding Plan：有套餐显示套餐，没有就显示账户余额（#8465），
    // 不再显示「查询失败」让人以为供应商坏了。卡片和托盘都按余额样式显示这条结果。
    let quota = match outcome {
        crate::services::coding_plan::CodingPlanOutcome::Quota(quota) => quota,
        crate::services::coding_plan::CodingPlanOutcome::ZhipuNoPlan(_) => {
            return crate::services::balance::query_zhipu_balance(&base_url, &api_key)
                .await
                .map_err(|e| format!("Failed to query balance: {e}"));
        }
    };

    // 将 SubscriptionQuota 转换为 UsageResult
    if !quota.success {
        return Ok(UsageResult {
            success: false,
            data: None,
            error: quota.error,
        });
    }

    // ZenMux 的 tier 携带 USD 额度信息，需要编码为 JSON extra
    let has_usd = quota
        .tiers
        .first()
        .map(|t| t.used_value_usd.is_some())
        .unwrap_or(false);
    let plan_label = quota
        .credential_message
        .as_deref()
        .and_then(|msg| msg.split(' ').next())
        .map(|tier| format!("ZenMux·{}", tier.to_uppercase()));
    let mut first_tier = true;

    let data: Vec<UsageData> = quota
        .tiers
        .iter()
        .map(|tier| {
            let total = 100.0;
            let used = tier.utilization;
            let remaining = total - used;
            let extra = if has_usd {
                let mut extra_json = serde_json::json!({
                    "resetsAt": tier.resets_at,
                });
                if let Some(v) = tier.used_value_usd {
                    extra_json["usedValueUsd"] = serde_json::json!(v);
                }
                if let Some(v) = tier.max_value_usd {
                    extra_json["maxValueUsd"] = serde_json::json!(v);
                }
                if first_tier {
                    if let Some(ref label) = plan_label {
                        extra_json["planLabel"] = serde_json::json!(label);
                    }
                    first_tier = false;
                }
                Some(extra_json.to_string())
            } else {
                tier.resets_at.clone()
            };
            UsageData {
                pace_window: tier.pace_window,
                plan_name: Some(tier.name.clone()),
                remaining: Some(remaining),
                remaining_kind: None,
                total: Some(total),
                used: Some(used),
                unit: Some("%".to_string()),
                is_valid: Some(true),
                invalid_message: None,
                extra,
            }
        })
        .collect();

    Ok(UsageResult {
        success: true,
        data: if data.is_empty() { None } else { Some(data) },
        error: None,
    })
}

/// 供应商用量查询里**不依赖托管账号**的那几条路径：
/// Coding Plan（token_plan）、官方余额（balance）、官方订阅额度
/// （official_subscription）、通用 JS 脚本。
///
/// GitHub Copilot 与 xAI OAuth 托管账号要拿 OAuth 管理器去查，只有桌面版有，
/// 由调用方（`commands/provider.rs`）先行处理——服务端这两条路径直接报错。
///
/// `provider` 由调用方查表后传入，避免在两条路径里重复查库。
#[cfg(feature = "server")]
pub async fn query_provider_usage(
    state: &AppState,
    app_type: AppType,
    provider: Option<&Provider>,
    provider_id: &str,
) -> Result<UsageResult, String> {
    let usage_script = provider
        .and_then(|p| p.meta.as_ref())
        .and_then(|m| m.usage_script.as_ref());
    let template_type = usage_script
        .and_then(|s| s.template_type.as_deref())
        .unwrap_or("");

    // ── Coding Plan 专用路径 ──
    if template_type == TEMPLATE_TYPE_TOKEN_PLAN {
        return query_coding_plan_usage(&app_type, provider, usage_script).await;
    }

    // ── 官方余额查询路径 ──
    if template_type == TEMPLATE_TYPE_BALANCE {
        // 按 app 区分的凭据存储格式提取 Base URL 与 API Key
        let (base_url, api_key) = resolve_native_credentials(&app_type, provider);

        return crate::services::balance::get_balance(&base_url, &api_key)
            .await
            .map_err(|e| format!("Failed to query balance: {e}"));
    }

    // ── 官方订阅额度查询路径 ──
    if template_type == TEMPLATE_TYPE_OFFICIAL_SUBSCRIPTION {
        if !usage_script.map(|s| s.enabled).unwrap_or(false) {
            return Ok(UsageResult {
                success: false,
                data: None,
                error: Some("Usage query is disabled".to_string()),
            });
        }

        let quota = crate::services::subscription::get_subscription_quota(app_type.as_str())
            .await
            .map_err(|e| format!("Failed to query subscription quota: {e}"))?;

        return Ok(subscription_quota_to_usage_result(quota));
    }

    // ── 通用 JS 脚本路径 ──
    crate::services::provider::ProviderService::query_usage(state, app_type, provider_id)
        .await
        .map_err(|e| e.to_string())
}

/// Test usage script (using temporary script content, not saved)
#[allow(clippy::too_many_arguments)]
pub async fn test_usage_script(
    state: &AppState,
    app_type: AppType,
    provider_id: &str,
    script_code: &str,
    timeout: u64,
    api_key: Option<&str>,
    base_url: Option<&str>,
    access_token: Option<&str>,
    user_id: Option<&str>,
    template_type: Option<&str>,
) -> Result<UsageResult, AppError> {
    let provider = load_usage_provider(state, &app_type, provider_id)?;
    let provider = provider.as_ref().ok_or_else(|| {
        AppError::localized(
            "provider.not_found",
            format!("供应商不存在: {provider_id}"),
            format!("Provider not found: {provider_id}"),
        )
    })?;

    // Resolve like the real query so testing matches what a saved script does:
    // explicit values win, empty ones fall back to the provider config.
    let (api_key, base_url) = resolve_script_credentials(&app_type, provider, api_key, base_url);

    execute_and_format_usage_result(
        script_code,
        &api_key,
        &base_url,
        timeout,
        access_token,
        user_id,
        template_type,
    )
    .await
}

/// Validate UsageScript configuration (boundary checks)
pub(crate) fn validate_usage_script(script: &UsageScript) -> Result<(), AppError> {
    // Validate auto query interval (0-1440 minutes, max 24 hours)
    if let Some(interval) = script.auto_query_interval {
        if interval > 1440 {
            return Err(AppError::localized(
                "usage_script.interval_too_large",
                format!("自动查询间隔不能超过 1440 分钟（24小时），当前值: {interval}"),
                format!(
                    "Auto query interval cannot exceed 1440 minutes (24 hours), current: {interval}"
                ),
            ));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::resolve_script_credentials;
    use crate::app_config::AppType;
    use crate::provider::Provider;
    use serde_json::json;

    fn provider_with_settings(settings_config: serde_json::Value) -> Provider {
        Provider::with_id(
            "provider-1".to_string(),
            "Provider".to_string(),
            settings_config,
            None,
        )
    }

    #[test]
    fn script_values_override_provider_credentials() {
        let provider = provider_with_settings(json!({
            "env": {
                "ANTHROPIC_AUTH_TOKEN": "provider-key",
                "ANTHROPIC_BASE_URL": "https://provider.example.com/"
            }
        }));

        let (api_key, base_url) = resolve_script_credentials(
            &AppType::Claude,
            &provider,
            Some(" script-key "),
            Some(" https://script.example.com/ "),
        );
        assert_eq!(api_key, "script-key");
        assert_eq!(base_url, "https://script.example.com");
    }

    #[test]
    fn empty_script_values_fall_back_to_provider_credentials() {
        let provider = provider_with_settings(json!({
            "env": {
                "ANTHROPIC_AUTH_TOKEN": "provider-key",
                "ANTHROPIC_BASE_URL": "https://provider.example.com/"
            }
        }));

        let (api_key, base_url) =
            resolve_script_credentials(&AppType::Claude, &provider, Some(""), None);
        assert_eq!(api_key, "provider-key");
        assert_eq!(base_url, "https://provider.example.com");
    }

    #[test]
    fn codex_fallback_reads_auth_and_config_toml() {
        let provider = provider_with_settings(json!({
            "auth": {
                "OPENAI_API_KEY": "openai-key"
            },
            "config": r#"model_provider = "azure"

[model_providers.azure]
base_url = "https://azure.example.com/v1/"

[model_providers.other]
base_url = "https://other.example.com/v1"
"#
        }));

        let (api_key, base_url) =
            resolve_script_credentials(&AppType::Codex, &provider, None, None);
        assert_eq!(api_key, "openai-key");
        assert_eq!(base_url, "https://azure.example.com/v1");
    }

    // ── 原生用量查询的凭据解析（原在 commands/provider.rs，随实现一起下沉）──

    use super::{resolve_coding_plan_credentials, resolve_native_credentials};
    use crate::provider::UsageScript;

    fn usage_script(
        coding_plan_provider: Option<&str>,
        base_url: Option<&str>,
        api_key: Option<&str>,
    ) -> UsageScript {
        UsageScript {
            enabled: true,
            language: "javascript".to_string(),
            code: String::new(),
            timeout: Some(10),
            api_key: api_key.map(str::to_string),
            base_url: base_url.map(str::to_string),
            access_token: None,
            user_id: None,
            template_type: Some("token_plan".to_string()),
            auto_query_interval: None,
            coding_plan_provider: coding_plan_provider.map(str::to_string),
            access_key_id: None,
            secret_access_key: None,
            team_organization_id: None,
            team_project_id: None,
        }
    }

    #[test]
    fn delegates_to_provider_for_codex() {
        let provider = Provider::with_id(
            "test".to_string(),
            "Test".to_string(),
            json!({
                "auth": { "OPENAI_API_KEY": "sk-codex" },
                "config": "model_provider = \"deepseek\"\n\
                           [model_providers.deepseek]\n\
                           base_url = \"https://api.deepseek.com\"\n",
            }),
            None,
        );
        let (base_url, api_key) = resolve_native_credentials(&AppType::Codex, Some(&provider));
        assert_eq!(base_url, "https://api.deepseek.com");
        assert_eq!(api_key, "sk-codex");
    }

    #[test]
    fn missing_provider_yields_empty() {
        let (base_url, api_key) = resolve_native_credentials(&AppType::Codex, None);
        assert!(base_url.is_empty());
        assert!(api_key.is_empty());
    }

    #[test]
    fn zenmux_coding_plan_uses_script_credentials_first() {
        let provider = provider_with_settings(json!({
            "env": {
                "ANTHROPIC_BASE_URL": "https://provider.zenmux.example/v1",
                "ANTHROPIC_AUTH_TOKEN": "sk-provider"
            }
        }));
        let script = usage_script(
            Some("zenmux"),
            Some("https://script.zenmux.example/api/usage/"),
            Some("sk-script"),
        );

        let (base_url, api_key) =
            resolve_coding_plan_credentials(&AppType::Claude, Some(&provider), Some(&script));

        assert_eq!(base_url, "https://script.zenmux.example/api/usage");
        assert_eq!(api_key, "sk-script");
    }

    #[test]
    fn zenmux_coding_plan_falls_back_to_provider_credentials() {
        let provider = provider_with_settings(json!({
            "env": {
                "ANTHROPIC_BASE_URL": "https://provider.zenmux.example/v1",
                "ANTHROPIC_AUTH_TOKEN": "sk-provider"
            }
        }));
        let script = usage_script(Some("zenmux"), Some("https://script.zenmux.example"), None);

        let (base_url, api_key) =
            resolve_coding_plan_credentials(&AppType::Claude, Some(&provider), Some(&script));

        assert_eq!(base_url, "https://provider.zenmux.example/v1");
        assert_eq!(api_key, "sk-provider");
    }
}

#[cfg(test)]
mod usage_log_tests {
    use super::usage_error_for_log;

    #[test]
    fn usage_error_log_drops_url_path_query_and_known_secrets() {
        let text = "error sending request for url (https://relay.example/sk-path-secret/v1/usage?token=q-secret): connection refused; key sk-live-123";
        let logged = usage_error_for_log(text, "sk-live-123", None, None);
        assert!(!logged.contains("sk-path-secret"), "{logged}");
        assert!(!logged.contains("q-secret"), "{logged}");
        assert!(!logged.contains("sk-live-123"), "{logged}");
        assert!(logged.contains("https://relay.example"), "{logged}");
        assert!(logged.contains("connection refused"), "{logged}");

        let with_parens = "error sending request for url (https://relay.example/v1/usage?label=(default)&token=q-secret)";
        let logged = usage_error_for_log(with_parens, "unrelated-key", None, None);
        assert!(!logged.contains("q-secret"), "{logged}");
        assert!(logged.contains("https://relay.example"), "{logged}");

        let cjk = "请求https://relay.example/path-secret/usage?token=query-secret失败";
        let logged = usage_error_for_log(cjk, "unrelated-key", None, None);
        assert!(!logged.contains("path-secret"), "{logged}");
        assert!(!logged.contains("query-secret"), "{logged}");

        let http = "HTTP 401 Unauthorized : {\"error\":\"bad key sk-live-1234567890abc";
        let logged = usage_error_for_log(http, "sk-live-1234567890abcdef", None, None);
        assert_eq!(logged, "HTTP 401 Unauthorized（响应正文未记录）");
    }
}
