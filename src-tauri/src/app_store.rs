use serde_json::Value;
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

#[cfg(feature = "desktop")]
use tauri_plugin_store::StoreExt;

#[cfg(feature = "desktop")]
use crate::error::AppError;

/// Store 中的键名
const STORE_KEY_APP_CONFIG_DIR: &str = "app_config_dir_override";

/// Store 文件名（Tauri Store 与「服务端直接读文件」用的是同一个）
pub const APP_PATHS_STORE_FILE: &str = "app_paths.json";

/// 缓存当前的 app_config_dir 覆盖路径，避免存储 AppHandle
static APP_CONFIG_DIR_OVERRIDE: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();

fn override_cache() -> &'static RwLock<Option<PathBuf>> {
    APP_CONFIG_DIR_OVERRIDE.get_or_init(|| RwLock::new(None))
}

fn update_cached_override(value: Option<PathBuf>) {
    if let Ok(mut guard) = override_cache().write() {
        *guard = value;
    }
}

/// 获取缓存中的 app_config_dir 覆盖路径
pub fn get_app_config_dir_override() -> Option<PathBuf> {
    override_cache().read().ok()?.clone()
}

/// 直接设置缓存中的覆盖路径（服务端模式用：来源是 `CC_SWITCH_CONFIG_DIR` 环境变量）。
#[cfg(feature = "server")]
pub fn set_app_config_dir_override(value: Option<PathBuf>) {
    update_cached_override(value);
}

/// 把 Store 里的原始值解析成可用路径：空串/类型不对/路径不存在都返回 `None`。
fn parse_override_value(value: Option<&Value>) -> Option<PathBuf> {
    match value {
        Some(Value::String(path_str)) => {
            let path_str = path_str.trim();
            if path_str.is_empty() {
                return None;
            }

            let path = resolve_path(path_str);

            if !path.exists() {
                log::warn!(
                    "Store 中配置的 app_config_dir 不存在: {path:?}\n\
                     将使用默认路径。"
                );
                return None;
            }

            log::info!("使用 Store 中的 app_config_dir: {path:?}");
            Some(path)
        }
        Some(_) => {
            log::warn!("Store 中的 {STORE_KEY_APP_CONFIG_DIR} 类型不正确，应为字符串");
            None
        }
        None => None,
    }
}

/// 直接从 `app_paths.json` 读取覆盖值并更新缓存（服务端模式用）。
///
/// 桌面版通过 Tauri Store 读写同一个文件；这里只用 `serde_json`，因此不依赖 Tauri。
#[cfg(feature = "server")]
pub fn load_override_from_json_file(store_path: &std::path::Path) -> Option<PathBuf> {
    let raw = match std::fs::read_to_string(store_path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            update_cached_override(None);
            return None;
        }
        Err(e) => {
            log::warn!("读取 {store_path:?} 失败: {e}");
            update_cached_override(None);
            return None;
        }
    };

    let value = match serde_json::from_str::<Value>(&raw) {
        Ok(value) => value,
        Err(e) => {
            log::warn!("解析 {store_path:?} 失败: {e}");
            update_cached_override(None);
            return None;
        }
    };

    let resolved = parse_override_value(value.get(STORE_KEY_APP_CONFIG_DIR));
    update_cached_override(resolved.clone());
    resolved
}

#[cfg(feature = "desktop")]
fn read_override_from_store(app: &tauri::AppHandle) -> Option<PathBuf> {
    let store = match app.store_builder(APP_PATHS_STORE_FILE).build() {
        Ok(store) => store,
        Err(e) => {
            log::warn!("无法创建 Store: {e}");
            return None;
        }
    };

    parse_override_value(store.get(STORE_KEY_APP_CONFIG_DIR).as_ref())
}

/// 从 Store 刷新 app_config_dir 覆盖值并更新缓存
#[cfg(feature = "desktop")]
pub fn refresh_app_config_dir_override(app: &tauri::AppHandle) -> Option<PathBuf> {
    let value = read_override_from_store(app);
    update_cached_override(value.clone());
    value
}

/// 写入 app_config_dir 到 Tauri Store
#[cfg(feature = "desktop")]
pub fn set_app_config_dir_to_store(
    app: &tauri::AppHandle,
    path: Option<&str>,
) -> Result<(), AppError> {
    let store = app
        .store_builder(APP_PATHS_STORE_FILE)
        .build()
        .map_err(|e| AppError::Message(format!("创建 Store 失败: {e}")))?;

    match path {
        Some(p) => {
            let trimmed = p.trim();
            if !trimmed.is_empty() {
                store.set(STORE_KEY_APP_CONFIG_DIR, Value::String(trimmed.to_string()));
                log::info!("已将 app_config_dir 写入 Store: {trimmed}");
            } else {
                store.delete(STORE_KEY_APP_CONFIG_DIR);
                log::info!("已从 Store 中删除 app_config_dir 配置");
            }
        }
        None => {
            store.delete(STORE_KEY_APP_CONFIG_DIR);
            log::info!("已从 Store 中删除 app_config_dir 配置");
        }
    }

    store
        .save()
        .map_err(|e| AppError::Message(format!("保存 Store 失败: {e}")))?;

    refresh_app_config_dir_override(app);
    Ok(())
}

/// 解析路径，支持 ~ 开头的相对路径
fn resolve_path(raw: &str) -> PathBuf {
    if raw == "~" {
        return crate::config::get_home_dir();
    }
    if let Some(stripped) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        return crate::config::get_home_dir().join(stripped);
    }

    PathBuf::from(raw)
}

/// 从旧的 settings.json 迁移 app_config_dir 到 Store
#[cfg(feature = "desktop")]
pub fn migrate_app_config_dir_from_settings(app: &tauri::AppHandle) -> Result<(), AppError> {
    // app_config_dir 已从 settings.json 移除，此函数保留但不再执行迁移
    // 如果用户在旧版本设置过 app_config_dir，需要在 Store 中手动配置
    log::info!("app_config_dir 迁移功能已移除，请在设置中重新配置");

    let _ = refresh_app_config_dir_override(app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::resolve_path;
    use crate::test_support::EnvVars;

    #[test]
    #[serial_test::serial]
    fn resolve_path_honors_test_home_override() {
        let temp = tempfile::tempdir().expect("tempdir");
        let _guard = EnvVars::new().set("CC_SWITCH_TEST_HOME", temp.path());

        assert_eq!(resolve_path("~"), temp.path());
        assert_eq!(resolve_path("~/custom/dir"), temp.path().join("custom/dir"));
        assert_eq!(
            resolve_path(r"~\custom\dir"),
            temp.path().join(r"custom\dir")
        );
    }
}
