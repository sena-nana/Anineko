//! Bangumi sign-in, sync and sign-out.

use crate::services::BangumiHooks;
use anineko_core::BangumiAccountConfig;

use crate::actions::AccountAction;
use crate::formatters::*;
use crate::persistence::save_settings;
use crate::state::AninekoApp;
use crate::types::*;

impl AninekoApp {
    pub(super) fn dispatch_account(&mut self, action: AccountAction) {
        match action {
            AccountAction::OpenBangumiAccountDialog => {
                self.bangumi_dialog_open = true;
                self.bangumi_auth_error = None;
                if self.bangumi_oauth_client_id.is_empty()
                    && let Some(saved_id) = &self.settings.bangumi_oauth_client_id
                {
                    self.bangumi_oauth_client_id = saved_id.clone();
                }
            }
            AccountAction::CloseBangumiAccountDialog => {
                self.bangumi_dialog_open = false;
                self.bangumi_token_input.clear();
                self.bangumi_oauth_client_secret.clear();
                self.bangumi_auth_error = None;
                if self.bangumi_oauth_waiting {
                    self.services.cancel_bangumi_oauth_login();
                    self.bangumi_oauth_waiting = false;
                    self.bangumi_auth_busy = false;
                }
            }
            AccountAction::SetBangumiAuthMethod(method) => {
                self.bangumi_auth_method = method;
                self.bangumi_auth_error = None;
            }
            AccountAction::SetBangumiTokenInput(token) => {
                self.bangumi_token_input = token;
                self.bangumi_auth_error = None;
            }
            AccountAction::SetBangumiOAuthClientId(client_id) => {
                self.bangumi_oauth_client_id = client_id;
                self.bangumi_auth_error = None;
            }
            AccountAction::SetBangumiOAuthClientSecret(client_secret) => {
                self.bangumi_oauth_client_secret = client_secret;
                self.bangumi_auth_error = None;
            }
            AccountAction::SubmitBangumiTokenLogin => {
                if self.bangumi_auth_busy {
                    return;
                }
                let token = self.bangumi_token_input.trim().to_owned();
                if token.is_empty() {
                    self.bangumi_auth_error = Some("请输入 Bangumi Personal Access Token".into());
                    return;
                }
                self.bangumi_auth_error = None;
                self.bangumi_token_input.clear();

                if self.services.submit_bangumi_token_login(&token) {
                    self.bangumi_auth_busy = true;
                } else if let Some(account) = self.services.on_bangumi_connect(&token, None) {
                    let display = account
                        .nickname
                        .clone()
                        .or_else(|| account.username.clone())
                        .unwrap_or_else(|| "Bangumi".into());
                    self.settings.bangumi = account;
                    self.settings.bangumi_last_sync_unix = Some(now_unix_secs());
                    self.bangumi_dialog_open = false;
                    let _ = save_settings(&self.paths, &self.settings);
                    self.push_toast(
                        format!("已登录 Bangumi · {display}"),
                        Some("凭据已加密保存于 Windows 凭据管理器".into()),
                        ToastSeverity::Success,
                    );
                } else if !self.services.is_live_bangumi_service() {
                    self.settings.bangumi = BangumiAccountConfig {
                        user_id: None,
                        username: Some("bangumi_user".into()),
                        nickname: Some("Bangumi 离线用户".into()),
                        avatar_url: None,
                        connected: true,
                    };
                    self.settings.bangumi_last_sync_unix = Some(now_unix_secs());
                    self.bangumi_dialog_open = false;
                    self.push_toast("Bangumi 令牌已配置（离线模式）", None, ToastSeverity::Info);
                } else {
                    self.bangumi_auth_error =
                        Some("无法验证 Bangumi 令牌，请检查网络或令牌是否有效".into());
                }
            }
            AccountAction::StartBangumiOAuthLogin => {
                if self.bangumi_auth_busy || self.bangumi_oauth_waiting {
                    return;
                }
                let client_id = self.bangumi_oauth_client_id.trim().to_owned();
                let client_secret = self.bangumi_oauth_client_secret.trim().to_owned();
                if client_id.is_empty() {
                    self.bangumi_auth_error = Some("请输入 Bangumi OAuth2 App ID".into());
                    return;
                }
                if client_secret.is_empty() {
                    self.bangumi_auth_error = Some("请输入 Bangumi OAuth2 App Secret".into());
                    return;
                }
                self.bangumi_auth_error = None;
                self.settings.bangumi_oauth_client_id = Some(client_id.clone());
                self.bangumi_oauth_client_secret.clear();
                let _ = save_settings(&self.paths, &self.settings);

                if self
                    .services
                    .start_bangumi_oauth_login(&client_id, &client_secret)
                {
                    self.bangumi_auth_busy = true;
                    self.bangumi_oauth_waiting = true;
                } else {
                    self.bangumi_auth_error =
                        Some("当前处于离线模式，无法启动本地 OAuth2 浏览器授权".into());
                }
            }
            AccountAction::CancelBangumiOAuthLogin => {
                self.services.cancel_bangumi_oauth_login();
                self.bangumi_oauth_waiting = false;
                self.bangumi_auth_busy = false;
                self.bangumi_oauth_client_secret.clear();
                self.bangumi_auth_error = Some("已取消浏览器授权".into());
            }
            AccountAction::SyncBangumiCollections => {
                if self.bangumi_session_checking || self.bangumi_sync_busy {
                    return;
                }
                if !self.settings.bangumi.connected {
                    self.push_toast(
                        "请先登录 Bangumi 账号",
                        Some("登录后即可拉取真实追番列表".into()),
                        ToastSeverity::Warning,
                    );
                    return;
                }
                if self.services.request_sync_bangumi_collections() {
                    self.bangumi_sync_busy = true;
                } else {
                    self.settings.bangumi_last_sync_unix = Some(now_unix_secs());
                    self.push_toast("已完成本地追番列表刷新", None, ToastSeverity::Info);
                }
            }
            AccountAction::ConnectBangumiToken {
                access_token,
                username,
            } => {
                if access_token.trim().is_empty() {
                    self.push_toast("Bangumi 令牌不能为空", None, ToastSeverity::Warning);
                    return;
                }
                if let Some(account) = self
                    .services
                    .on_bangumi_connect(&access_token, username.as_deref())
                {
                    self.settings.bangumi = account;
                    self.settings.bangumi_last_sync_unix = Some(now_unix_secs());
                    let _ = save_settings(&self.paths, &self.settings);
                    self.push_toast("已连接 Bangumi 账号", None, ToastSeverity::Success);
                } else if !self.services.is_live_bangumi_service() {
                    self.settings.bangumi.connected = true;
                    if username.is_some() {
                        self.settings.bangumi.username = username;
                    }
                    self.push_toast("Bangumi 令牌已配置", None, ToastSeverity::Info);
                } else {
                    self.settings.bangumi = BangumiAccountConfig::default();
                    self.push_toast(
                        "Bangumi 令牌验证失败",
                        Some("Token 无效或网络不可达".into()),
                        ToastSeverity::Error,
                    );
                }
            }
            AccountAction::DisconnectBangumi => {
                self.services.cancel_bangumi_oauth_login();
                self.services.on_bangumi_disconnect();
                self.settings.bangumi = BangumiAccountConfig::default();
                self.settings.bangumi_last_sync_unix = None;
                self.bangumi_auth_busy = false;
                self.bangumi_oauth_waiting = false;
                self.bangumi_sync_busy = false;
                self.bangumi_session_checking = false;
                self.bangumi_cached_session_unverified = false;
                self.bangumi_auth_error = None;
                self.bangumi_token_input.clear();
                self.bangumi_oauth_client_secret.clear();
                self.clear_all_collection_flags();
                let _ = save_settings(&self.paths, &self.settings);
                self.push_toast(
                    "已退出 Bangumi 账号",
                    Some("已清除 Windows 凭据管理器中的登录凭据".into()),
                    ToastSeverity::Info,
                );
            }
        }
    }
}
