//! Appearance, proxy, startup and settings persistence.

use std::path::Path;

use anineko_core::{AppSettings, ProxyMode, ThemePreference, resolve_system_proxy_url};

use crate::actions::SettingsAction;
use crate::persistence::{load_settings, save_settings};
use crate::services::ProxyTestResult;
use crate::state::AninekoApp;
use crate::types::*;
use crate::updater::{self, UpdateState};

impl AninekoApp {
    pub(super) fn dispatch_settings(&mut self, action: SettingsAction) {
        match action {
            SettingsAction::CycleTheme => {
                let next = match self.settings.theme {
                    ThemePreference::System => ThemePreference::Dark,
                    ThemePreference::Dark => ThemePreference::Light,
                    ThemePreference::Light => ThemePreference::System,
                };
                self.settings.theme = next;
                self.persist_settings_quiet();
                self.push_toast(
                    format!(
                        "已切换外观主题：{}",
                        match next {
                            ThemePreference::System => "跟随系统",
                            ThemePreference::Dark => "深色模式",
                            ThemePreference::Light => "浅色模式",
                        }
                    ),
                    None,
                    ToastSeverity::Info,
                );
            }
            SettingsAction::SetTheme(theme) => {
                self.settings.theme = theme;
                self.persist_settings_quiet();
            }
            SettingsAction::SetWindowMaterial(material) => {
                self.settings.window_material = material;
                self.persist_settings_quiet();
            }
            SettingsAction::SetProxyMode(mode) => {
                self.settings.proxy.mode = mode;
                if mode == ProxyMode::System {
                    self.system.detected_system_proxy = resolve_system_proxy_url();
                }
                self.apply_proxy_change();
            }
            SettingsAction::SetProxyProtocol(protocol) => {
                self.settings.proxy.protocol = protocol;
                self.apply_proxy_change();
            }
            SettingsAction::SetProxyHost(host) => {
                self.settings.proxy.host = host.trim().to_owned();
                self.apply_proxy_change();
            }
            SettingsAction::SetProxyPort(port_str) => {
                if let Ok(port) = port_str.trim().parse::<u16>()
                    && port > 0
                {
                    self.settings.proxy.port = port;
                    self.apply_proxy_change();
                }
            }
            SettingsAction::SetProxyUsername(username) => {
                self.settings.proxy.username = username.trim().to_owned();
                self.apply_proxy_change();
            }
            SettingsAction::SetProxyPassword(password) => {
                self.settings.proxy.password = password;
                self.apply_proxy_change();
            }
            SettingsAction::SetProxyBtSocks5(enabled) => {
                self.settings.proxy.apply_to_bt_socks5 = enabled;
                self.apply_proxy_change();
                self.push_toast(
                    if enabled {
                        "已开启 BT 下载 SOCKS5 代理"
                    } else {
                        "已关闭 BT 下载代理"
                    },
                    Some("BT 会话代理设置将在下次重启下载引擎后完全生效".into()),
                    ToastSeverity::Info,
                );
            }
            SettingsAction::TestProxyConnectivity => {
                if self.settings.proxy.mode == ProxyMode::System {
                    self.system.detected_system_proxy = resolve_system_proxy_url();
                }
                if !self.system.proxy_test_busy {
                    if self.services.submit_proxy_test(self.settings.proxy.clone()) {
                        self.system.proxy_test_busy = true;
                        self.system.proxy_test_result = None;
                    } else {
                        self.system.proxy_test_result = Some(ProxyTestResult {
                            success: false,
                            latency_ms: None,
                            message: "离线模式无法探测网络代理".into(),
                        });
                    }
                }
            }
            SettingsAction::SaveSettings => match save_settings(&self.paths, &self.settings) {
                Ok(()) => self.push_toast(
                    "设置已原子保存",
                    Some(self.paths.settings_file().to_string_lossy().into_owned()),
                    ToastSeverity::Success,
                ),
                Err(err) => {
                    self.push_toast("保存设置失败", Some(err.to_string()), ToastSeverity::Error)
                }
            },
            SettingsAction::ReloadSettings => match load_settings(&self.paths) {
                Ok(loaded) => {
                    self.apply_loaded_settings(loaded);
                    self.push_toast("已重新载入本地设置", None, ToastSeverity::Info);
                }
                Err(err) => self.push_toast(
                    "读取本地设置失败",
                    Some(err.to_string()),
                    ToastSeverity::Error,
                ),
            },
            SettingsAction::SetCloseBehavior(behavior) => {
                self.settings.close_behavior = behavior;
                self.persist_settings_quiet();
            }
            SettingsAction::SetAutoStart(enabled) => {
                self.settings.auto_start = enabled;
                self.persist_settings_quiet();
            }
            SettingsAction::SetStartMinimized(minimized) => {
                self.settings.start_minimized = minimized;
                self.persist_settings_quiet();
            }
            SettingsAction::ExportBackup(path) => match self.export_backup(Path::new(&path)) {
                Ok(()) => self.push_toast("已导出备份", Some(path), ToastSeverity::Success),
                Err(err) => self.push_toast("导出备份失败", Some(err), ToastSeverity::Error),
            },
            SettingsAction::ImportBackup(path) => match self.import_backup(Path::new(&path)) {
                Ok(summary) => {
                    let mut message = format!("设置已生效，更新了 {} 条观看记录", summary.history);
                    let mut severity = ToastSeverity::Success;
                    if summary.missing_tokens > 0 {
                        message.push_str(&format!(
                            "；数据源或订阅中有 {} 处令牌需要重新填写（显示为 ***）",
                            summary.missing_tokens
                        ));
                        severity = ToastSeverity::Warning;
                    }
                    self.push_toast("已从备份恢复", Some(message), severity);
                }
                Err(err) => self.push_toast("恢复备份失败", Some(err), ToastSeverity::Error),
            },
            SettingsAction::SetCheckUpdatesOnStart(enabled) => {
                self.settings.check_updates_on_start = enabled;
                self.persist_settings_quiet();
            }
            SettingsAction::CheckForUpdates => {
                if !self.system.update_state.is_busy() {
                    self.system.update_state = UpdateState::Checking;
                    self.system.update_rx = Some(updater::spawn_check(
                        self.settings.proxy.effective_http_proxy_url(),
                    ));
                }
            }
            SettingsAction::DownloadUpdate => {
                if let UpdateState::Available(update) = self.system.update_state.clone() {
                    self.system.update_state = UpdateState::Downloading {
                        version: update.version.clone(),
                        percent: 0,
                    };
                    self.system.update_rx = Some(updater::spawn_download(
                        update,
                        self.paths.data_dir.join("updates"),
                        self.settings.proxy.effective_http_proxy_url(),
                    ));
                }
            }
            // The desktop shell starts the installer because it has to exit right after.
            SettingsAction::InstallUpdate => {}
        }
    }

    /// Replaces the settings and brings every running service in line with them.
    pub(crate) fn apply_loaded_settings(&mut self, settings: AppSettings) {
        self.settings = settings;
        self.playback.volume = self.settings.player.volume;
        self.playback.speed = self.settings.player.default_speed.clamp(0.25, 4.0);
        self.apply_video_enhancement_settings();
        self.sync_danmaku_engine_settings();
        self.services
            .on_streaming_sources_changed(&self.settings.streaming_sources);
        self.services.on_proxy_changed(&self.settings.proxy);
        self.services.on_source_preferences_changed(&self.settings);
        self.services
            .on_download_speed_settings_changed(&self.settings.download);
        self.services.on_download_runtime_options_changed(
            &self.settings.download,
            self.downloads.sequential,
        );
        self.request_local_library_rescan(false);
    }

    /// Applies progress from the update thread. Returns `true` if the state changed.
    pub(crate) fn poll_update_state(&mut self) -> bool {
        let Some(rx) = &self.system.update_rx else {
            return false;
        };
        let Some(state) = rx.try_iter().last() else {
            return false;
        };
        let was_asked = self.system.update_state == UpdateState::Checking;
        if !state.is_busy() {
            self.system.update_rx = None;
        }
        match &state {
            UpdateState::Available(update) if !was_asked => self.push_toast(
                format!("发现新版本 {}", update.version),
                Some("可在「设置 → 高级与系统」下载安装".into()),
                ToastSeverity::Info,
            ),
            // A failed automatic check is not worth interrupting anyone for.
            UpdateState::Failed(_) if self.system.update_state == UpdateState::Idle => {
                return false;
            }
            _ => {}
        }
        self.system.update_state = state;
        true
    }
}
