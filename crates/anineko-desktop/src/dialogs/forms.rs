//! Editable field state of the form dialogs, grouped so views take one `Copy` handle per dialog.

use std::sync::Arc;

use anineko_app::AninekoApp;
use anineko_core::{
    RssRuleAction, RssRuleKind, RssSubscriptionRule, StreamingSourceConfig, StreamingSourceKind,
};
use nana_ui::runtime::view::{Signal, signal};

/// Returns the trimmed value, or `None` when it is blank.
fn non_blank(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// `Bangumi 账号` login fields.
#[derive(Clone, Copy)]
pub(crate) struct BangumiForm {
    pub token: Signal<String>,
    pub oauth_id: Signal<String>,
    pub oauth_secret: Signal<String>,
}

impl BangumiForm {
    pub(crate) fn new() -> Self {
        Self {
            token: signal(String::new()),
            oauth_id: signal(String::new()),
            oauth_secret: signal(String::new()),
        }
    }

    pub(crate) fn load(self, app: &AninekoApp) {
        self.oauth_id.set(app.account.oauth_client_id.clone());
        self.clear_secrets();
    }

    /// Drops credentials typed into the dialog as soon as they are submitted or abandoned.
    pub(crate) fn clear_secrets(self) {
        self.token.set(String::new());
        self.oauth_secret.set(String::new());
    }
}

/// `RSS 自动追新规则` editor fields.
#[derive(Clone, Copy)]
pub(crate) struct RssForm {
    pub name: Signal<String>,
    pub name_error: Signal<bool>,
    pub url: Signal<String>,
    pub include: Signal<String>,
    pub exclude: Signal<String>,
    pub fansub: Signal<String>,
    pub resolution: Signal<String>,
    pub auto_download: Signal<bool>,
}

impl RssForm {
    pub(crate) fn new() -> Self {
        Self {
            name: signal(String::new()),
            name_error: signal(false),
            url: signal(String::new()),
            include: signal(String::new()),
            exclude: signal(String::new()),
            fansub: signal(String::new()),
            resolution: signal(String::new()),
            auto_download: signal(true),
        }
    }

    pub(crate) fn load(self, rule: Option<&RssSubscriptionRule>) {
        let fresh = RssSubscriptionRule {
            preferred_resolution: Some("1080p".to_owned()),
            ..RssSubscriptionRule::default()
        };
        let rule = rule.unwrap_or(&fresh);
        self.name_error.set(false);
        self.name.set(rule.name.clone());
        self.url.set(rule.rss_url.clone().unwrap_or_default());
        self.include.set(rule.include_regex.clone());
        self.exclude.set(rule.exclude_regex.clone());
        self.fansub
            .set(rule.preferred_fansub.clone().unwrap_or_default());
        self.resolution
            .set(rule.preferred_resolution.clone().unwrap_or_default());
        self.auto_download
            .set(rule.action == RssRuleAction::AutoDownload);
    }

    /// Applies the fields on top of `existing`, or flags the missing name and returns `None`.
    pub(crate) fn build(
        self,
        existing: Option<RssSubscriptionRule>,
    ) -> Option<RssSubscriptionRule> {
        let Some(name) = non_blank(&self.name.get_untracked()) else {
            self.name_error.set(true);
            return None;
        };
        self.name_error.set(false);
        let is_new = existing.is_none();
        let mut rule = existing.unwrap_or_default();
        rule.name = name;
        rule.rss_url = non_blank(&self.url.get_untracked());
        rule.include_regex = self.include.get_untracked().trim().to_owned();
        rule.exclude_regex = self.exclude.get_untracked().trim().to_owned();
        rule.preferred_fansub = non_blank(&self.fansub.get_untracked());
        rule.preferred_resolution = non_blank(&self.resolution.get_untracked());
        rule.action = if self.auto_download.get_untracked() {
            RssRuleAction::AutoDownload
        } else {
            RssRuleAction::NotifyOnly
        };
        if is_new && rule.rss_url.is_none() {
            rule.kind = RssRuleKind::GlobalFeed;
        }
        Some(rule)
    }
}

/// Which optional credential fields a source protocol uses.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourceFieldSet {
    pub key: bool,
    pub user: bool,
    pub root: bool,
}

/// One protocol offered by the custom source form.
pub(crate) struct SourceKindSpec {
    pub code: &'static str,
    pub option_label: &'static str,
    pub default_name: &'static str,
    pub tier: u8,
    pub fields: SourceFieldSet,
}

const fn spec(
    code: &'static str,
    option_label: &'static str,
    default_name: &'static str,
    tier: u8,
    (key, user, root): (bool, bool, bool),
) -> SourceKindSpec {
    SourceKindSpec {
        code,
        option_label,
        default_name,
        tier,
        fields: SourceFieldSet { key, user, root },
    }
}

/// Protocols selectable in `自定义服务器`, in menu order. The first entry is the default.
pub(crate) const SOURCE_KINDS: [SourceKindSpec; 13] = [
    spec(
        "jellyfin",
        "Jellyfin 媒体库",
        "Jellyfin 媒体库",
        0,
        (true, true, false),
    ),
    spec("emby", "Emby 媒体库", "Emby 媒体库", 0, (true, true, false)),
    spec(
        "webdav",
        "WebDAV 网盘",
        "WebDAV 网盘",
        0,
        (true, true, true),
    ),
    spec(
        "alist",
        "Alist 挂载网盘",
        "Alist 网盘",
        0,
        (true, false, true),
    ),
    spec(
        "custom_api",
        "自定义 HTTP 接口",
        "自定义 HTTP API",
        1,
        (true, false, false),
    ),
    spec(
        "rss",
        "通用 RSS / Atom 订阅",
        "自定义 RSS 源",
        2,
        (false, false, false),
    ),
    spec(
        "mikan",
        "Mikan 镜像站",
        "Mikan 镜像站",
        2,
        (false, false, false),
    ),
    spec(
        "dmhy",
        "DMHY 镜像站",
        "DMHY 镜像站",
        2,
        (false, false, false),
    ),
    spec(
        "animes_garden",
        "Animes.Garden 镜像源",
        "Animes.Garden 镜像 API",
        2,
        (false, false, false),
    ),
    spec(
        "acg_rip",
        "ACG.RIP BT 源",
        "ACG.RIP",
        2,
        (false, false, false),
    ),
    spec("nyaa", "Nyaa BT 源", "Nyaa", 2, (false, false, false)),
    spec(
        "bangumi_moe",
        "萌番组 Bangumi.moe",
        "萌番组 (Bangumi.moe)",
        2,
        (false, false, false),
    ),
    spec(
        "kisssub",
        "爱恋 / 漫猫 RSS 源",
        "爱恋/漫猫 RSS",
        2,
        (false, false, false),
    ),
];

/// Looks up a protocol by its form code, defaulting to the first entry.
pub(crate) fn source_kind_spec(code: &str) -> &'static SourceKindSpec {
    SOURCE_KINDS
        .iter()
        .find(|s| s.code == code)
        .unwrap_or(&SOURCE_KINDS[0])
}

/// Flat field values shared by every protocol.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct SourceFields {
    url: String,
    key: String,
    user: String,
    root: String,
}

/// Splits a stored source into its form code and flat fields (`None` for kinds the form cannot edit).
fn flatten_kind(kind: &StreamingSourceKind) -> Option<(&'static str, SourceFields)> {
    use StreamingSourceKind as K;
    let plain = |code, url: &String| {
        (
            code,
            SourceFields {
                url: url.clone(),
                root: "/".to_owned(),
                ..SourceFields::default()
            },
        )
    };
    Some(match kind {
        K::Jellyfin {
            server_url,
            api_key,
            user_id,
        }
        | K::Emby {
            server_url,
            api_key,
            user_id,
        } => (
            if matches!(kind, K::Emby { .. }) {
                "emby"
            } else {
                "jellyfin"
            },
            SourceFields {
                url: server_url.clone(),
                key: api_key.clone(),
                user: user_id.clone().unwrap_or_default(),
                root: "/".to_owned(),
            },
        ),
        K::WebDav {
            base_url,
            username,
            password,
            root_path,
        } => (
            "webdav",
            SourceFields {
                url: base_url.clone(),
                key: password.clone().unwrap_or_default(),
                user: username.clone().unwrap_or_default(),
                root: root_path.clone(),
            },
        ),
        K::Alist {
            server_url,
            token,
            root_path,
        } => (
            "alist",
            SourceFields {
                url: server_url.clone(),
                key: token.clone().unwrap_or_default(),
                user: String::new(),
                root: root_path.clone(),
            },
        ),
        K::CustomHttpApi {
            endpoint_url,
            api_key,
            ..
        } => (
            "custom_api",
            SourceFields {
                url: endpoint_url.clone(),
                key: api_key.clone().unwrap_or_default(),
                user: String::new(),
                root: "/".to_owned(),
            },
        ),
        K::GenericRss { feed_url } => plain("rss", feed_url),
        K::Mikan { base_url } => plain("mikan", base_url),
        K::Dmhy { base_url } => plain("dmhy", base_url),
        K::AnimesGarden { base_url } => plain("animes_garden", base_url),
        K::AcgRip { base_url } => plain("acg_rip", base_url),
        K::Nyaa { base_url } => plain("nyaa", base_url),
        K::BangumiMoe { base_url } => plain("bangumi_moe", base_url),
        K::Kisssub { base_url } => plain("kisssub", base_url),
        K::AnimekoJsonApi { .. } => return None,
    })
}

/// Inverse of [`flatten_kind`].
fn unflatten_kind(code: &str, fields: SourceFields) -> StreamingSourceKind {
    use StreamingSourceKind as K;
    let url = fields.url.trim().to_owned();
    let key = non_blank(&fields.key);
    let user = non_blank(&fields.user);
    let root_path = non_blank(&fields.root).unwrap_or_else(|| "/".to_owned());
    match code {
        "emby" => K::Emby {
            server_url: url,
            api_key: key.unwrap_or_default(),
            user_id: user,
        },
        "webdav" => K::WebDav {
            base_url: url,
            username: user,
            password: key,
            root_path,
        },
        "alist" => K::Alist {
            server_url: url,
            token: key,
            root_path,
        },
        "custom_api" => K::CustomHttpApi {
            endpoint_url: url,
            api_key: key,
            headers: Vec::new(),
        },
        "rss" => K::GenericRss { feed_url: url },
        "mikan" => K::Mikan { base_url: url },
        "dmhy" => K::Dmhy { base_url: url },
        "animes_garden" => K::AnimesGarden { base_url: url },
        "acg_rip" => K::AcgRip { base_url: url },
        "nyaa" => K::Nyaa { base_url: url },
        "bangumi_moe" => K::BangumiMoe { base_url: url },
        "kisssub" => K::Kisssub { base_url: url },
        _ => K::Jellyfin {
            server_url: url,
            api_key: key.unwrap_or_default(),
            user_id: user,
        },
    }
}

/// `配置流媒体数据源` fields across its three tabs.
#[derive(Clone, Copy)]
pub(crate) struct SourceForm {
    pub sub_name: Signal<String>,
    pub sub_url: Signal<String>,
    pub json: Signal<String>,
    pub url_error: Signal<bool>,
    pub kind: Signal<Option<Arc<str>>>,
    pub name: Signal<String>,
    pub url: Signal<String>,
    pub key: Signal<String>,
    pub user: Signal<String>,
    pub root: Signal<String>,
}

impl SourceForm {
    pub(crate) fn new() -> Self {
        Self {
            sub_name: signal(String::new()),
            sub_url: signal(String::new()),
            json: signal(String::new()),
            url_error: signal(false),
            kind: signal(Some(Arc::from(SOURCE_KINDS[0].code))),
            name: signal(String::new()),
            url: signal(String::new()),
            key: signal(String::new()),
            user: signal(String::new()),
            root: signal("/".to_owned()),
        }
    }

    /// Fills the custom-server tab from an existing source, or resets it for a new one.
    pub(crate) fn load(self, editing: Option<&StreamingSourceConfig>) {
        self.url_error.set(false);
        let (code, fields) = editing
            .and_then(|src| flatten_kind(&src.kind))
            .unwrap_or_else(|| {
                let url = editing
                    .and_then(|src| src.kind.probe_url())
                    .unwrap_or_default()
                    .to_owned();
                (
                    SOURCE_KINDS[0].code,
                    SourceFields {
                        url,
                        root: "/".to_owned(),
                        ..SourceFields::default()
                    },
                )
            });
        self.kind.set(Some(Arc::from(code)));
        self.name
            .set(editing.map(|src| src.name.clone()).unwrap_or_default());
        self.url.set(fields.url);
        self.key.set(fields.key);
        self.user.set(fields.user);
        self.root.set(fields.root);
    }

    pub(crate) fn kind_spec(self) -> &'static SourceKindSpec {
        source_kind_spec(self.kind.get_untracked().as_deref().unwrap_or_default())
    }

    /// Builds the source described by the custom-server tab, or flags the missing URL.
    pub(crate) fn build(self) -> Option<StreamingSourceConfig> {
        let url = self.url.get_untracked();
        if url.trim().is_empty() {
            self.url_error.set(true);
            return None;
        }
        self.url_error.set(false);
        let spec = self.kind_spec();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        Some(StreamingSourceConfig {
            id: format!("custom-{}-{stamp}", spec.code),
            name: non_blank(&self.name.get_untracked())
                .unwrap_or_else(|| spec.default_name.to_owned()),
            enabled: true,
            tier: spec.tier,
            tags: Vec::new(),
            subscription_url: None,
            kind: unflatten_kind(
                spec.code,
                SourceFields {
                    url,
                    key: self.key.get_untracked(),
                    user: self.user.get_untracked(),
                    root: self.root.get_untracked(),
                },
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_offered_protocol_round_trips_through_the_form() {
        for spec in &SOURCE_KINDS {
            let kind = unflatten_kind(
                spec.code,
                SourceFields {
                    url: "https://example.test".into(),
                    key: "k".into(),
                    user: "u".into(),
                    root: "/anime".into(),
                },
            );
            let (code, fields) = flatten_kind(&kind).expect("editable kind");
            assert_eq!(code, spec.code);
            assert_eq!(fields.url, "https://example.test");
            assert_eq!(fields.key == "k", spec.fields.key, "{code} key");
            assert_eq!(fields.user == "u", spec.fields.user, "{code} user");
            assert_eq!(fields.root == "/anime", spec.fields.root, "{code} root");
        }
    }

    #[test]
    fn blank_optional_fields_become_none() {
        let kind = unflatten_kind(
            "webdav",
            SourceFields {
                url: " https://dav.test ".into(),
                key: "  ".into(),
                ..SourceFields::default()
            },
        );
        assert_eq!(
            kind,
            StreamingSourceKind::WebDav {
                base_url: "https://dav.test".into(),
                username: None,
                password: None,
                root_path: "/".into(),
            }
        );
    }
}
