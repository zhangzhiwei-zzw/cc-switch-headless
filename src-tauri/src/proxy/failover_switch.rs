//! 故障转移切换模块
//!
//! 处理故障转移成功后的供应商切换逻辑，包括：
//! - 去重控制（避免多个请求同时触发）
//! - 托盘菜单更新（仅桌面版）
//! - 前端事件发射（经 `event_sink`，两种构建一致）

use crate::{
    error::AppError,
    services::proxy::WeakProxyService,
    store::{AppState, WeakAppState},
};
use std::collections::HashSet;
use std::sync::Arc;
#[cfg(test)]
use tokio::sync::mpsc;
use tokio::sync::RwLock;

/// 无 `tauri::AppHandle` 时用于还原 `AppState` 的弱引用句柄（避免 `ProxyService -> ProxyServer -> AppState -> ProxyService` 强引用环）
#[derive(Clone)]
pub(crate) struct HeadlessAppStateHandle {
    state: WeakAppState,
    proxy_service: WeakProxyService,
}

impl HeadlessAppStateHandle {
    pub(crate) fn new(state: WeakAppState, proxy_service: WeakProxyService) -> Self {
        Self {
            state,
            proxy_service,
        }
    }

    pub(crate) fn upgrade(&self) -> Option<AppState> {
        let proxy_service = self.proxy_service.upgrade()?;
        self.state.upgrade(proxy_service)
    }
}

/// 故障转移切换管理器
///
/// 负责处理故障转移成功后的供应商切换，确保 UI 与持久化路由状态保持一致。
#[derive(Clone, Default)]
pub struct FailoverSwitchManager {
    /// 正在处理中的切换（同一应用、供应商和请求路由版本）
    pending_switches: Arc<RwLock<HashSet<String>>>,
    /// 可选的弱引用应用状态：让纯路由写回脱离对 `tauri::AppHandle` 的硬依赖
    headless_state: Option<HeadlessAppStateHandle>,
    #[cfg(test)]
    test_switch: Option<TestSwitch>,
}

#[cfg(test)]
#[derive(Clone)]
struct TestSwitch {
    state: AppState,
    completed: mpsc::UnboundedSender<Result<bool, String>>,
}

impl FailoverSwitchManager {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn with_headless_state(headless_state: Option<HeadlessAppStateHandle>) -> Self {
        Self {
            pending_switches: Arc::new(RwLock::new(HashSet::new())),
            headless_state,
            #[cfg(test)]
            test_switch: None,
        }
    }

    /// Supply the application state without a desktop runtime and observe the real writeback.
    #[cfg(test)]
    pub(crate) fn for_test(
        state: AppState,
    ) -> (Self, mpsc::UnboundedReceiver<Result<bool, String>>) {
        let (completed, receiver) = mpsc::unbounded_channel();
        let mut manager = Self::new();
        manager.test_switch = Some(TestSwitch { state, completed });
        (manager, receiver)
    }

    /// 尝试执行故障转移切换
    ///
    /// 如果相同的切换已在进行中，则跳过；否则执行切换逻辑。
    ///
    /// # Returns
    /// - `Ok(true)` - 切换成功执行
    /// - `Ok(false)` - 切换已在进行中，或当前不具备切换条件
    /// - `Err(e)` - 切换过程中发生错误
    pub async fn try_switch(
        &self,
        app_type: &str,
        provider_id: &str,
        provider_name: &str,
        route_revision: u64,
    ) -> Result<bool, AppError> {
        let switch_key = format!("{app_type}:{provider_id}:{route_revision}");

        // 去重检查：如果相同切换已在进行中，跳过
        {
            let mut pending = self.pending_switches.write().await;
            if pending.contains(&switch_key) {
                log::debug!("[Failover] 切换已在进行中，跳过: {app_type} -> {provider_id}");
                return Ok(false);
            }
            pending.insert(switch_key.clone());
        }

        // 执行切换（确保最后清理 pending 标记）
        let result = self
            .do_switch(app_type, provider_id, provider_name, route_revision)
            .await;

        // 清理 pending 标记
        {
            let mut pending = self.pending_switches.write().await;
            pending.remove(&switch_key);
        }

        result
    }

    async fn do_switch(
        &self,
        app_type: &str,
        provider_id: &str,
        provider_name: &str,
        route_revision: u64,
    ) -> Result<bool, AppError> {
        // 只有处于代理模式的应用才允许执行故障转移切换
        let Ok(app_enum) = app_type.parse::<crate::app_config::AppType>() else {
            return Ok(false);
        };
        if !crate::mode::current::is_proxy(&app_enum) {
            log::debug!("[Failover] {app_type} 不在路由模式，跳过切换");
            return Ok(false);
        }

        let bound_state = self
            .headless_state
            .as_ref()
            .and_then(HeadlessAppStateHandle::upgrade);
        let state = bound_state.as_ref();
        #[cfg(test)]
        let state = self.test_switch.as_ref().map(|test| &test.state).or(state);
        let Some(state) = state else {
            log::warn!("[Failover] AppState 尚未注册，跳过切换");
            return Ok(false);
        };

        log::info!("[FO-001] 切换: {app_type} → {provider_name}");

        // 只换代理的路由，不写客户端文件。
        let result = crate::mode::controller::record_failover_route(
            state,
            &app_enum,
            provider_id,
            route_revision,
        )
        .await;
        #[cfg(test)]
        if let Some(test) = &self.test_switch {
            let _ = test.completed.send(result.clone());
        }
        let switched = result.map_err(AppError::Message)?;

        if !switched {
            return Ok(false);
        }

        // Linux 重建原生菜单，其它桌面平台通知托盘面板。
        #[cfg(feature = "desktop")]
        if let Some(handle) = crate::host::handle() {
            crate::tray::refresh_tray_menu(&handle);
        }

        // 发射事件到前端（两种构建同名同 payload）
        crate::event_sink::emit(
            "provider-switched",
            serde_json::json!({
                "appType": app_type,
                "providerId": provider_id,
                "source": "failover"  // 标识来源是故障转移
            }),
        );

        Ok(true)
    }
}
