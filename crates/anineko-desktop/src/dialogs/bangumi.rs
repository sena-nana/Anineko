use crate::capsule::{
    CapsuleTabItem, accent_pill_badge, capsule_tab_bar_fill, emerald_pill_badge, status_dot,
};
use crate::design::{
    ALERT_CIRCLE_ICON, INFO_CIRCLE_ICON, LINK_ICON, REFRESH_ICON, body_text, muted_text,
    primary_button, prose_text, quiet_badge, secondary_button, styled_text,
};
use crate::dialogs::forms::BangumiForm;
use crate::layout::{
    buttons, cluster, column, dialog_body, dialog_footer, field, info_block, soft_block, wrap_row,
};
use crate::views::{UiMsg, send_action};
use anineko_app::{
    AccountAction, AninekoApp, BangumiAuthMethod, OAUTH_CALLBACK_PORT, TrackingAction,
};
use anineko_core::CollectionStatus;
use nana_ui::runtime::view::{self, IntoView, callout, text_input};
use nana_ui::runtime::{
    Activate, ControlSize, SemanticColorRole, Stack, StatusTone, TextChanged, TextInput,
    TextSubmitted,
};
use nana_ui::theme::{SpacingRole, TextWeight, TypeRole};

pub(crate) fn build_bangumi_dialog_body(app: &AninekoApp, form: BangumiForm) -> view::AnyView {
    if app.settings.bangumi.connected {
        let nickname = app
            .settings
            .bangumi
            .nickname
            .as_deref()
            .or(app.settings.bangumi.username.as_deref())
            .unwrap_or("Bangumi 用户");
        let username_str = app
            .settings
            .bangumi
            .username
            .as_deref()
            .map(|u| format!("@{u}"))
            .unwrap_or_default();
        let uid_badge = app
            .settings
            .bangumi
            .user_id
            .map(|uid| accent_pill_badge(format!("UID {uid}"), false));

        let identity_row = view::widget(cluster(SpacingRole::Label)).with(|row| {
            row.add(status_dot(SemanticColorRole::Success));
            row.add(view::widget(styled_text(
                nickname,
                TypeRole::Section,
                TextWeight::Bold,
                None,
                Some(1),
            )));
            if !username_str.is_empty() {
                row.add(view::widget(muted_text(username_str)));
            }
            if let Some(badge) = uid_badge {
                row.add(badge);
            }
        });

        let total_synced = app.total_bangumi_collection_count();
        let sync_time_str = if app.account.sync_busy {
            "正在从 Bangumi 同步追番列表…".to_owned()
        } else {
            format!(
                "共同步 {total_synced} 部番剧 · 上次同步：{}",
                app.format_last_sync_zh()
            )
        };

        let counts_row = view::widget(wrap_row(SpacingRole::Cluster)).with(|row| {
            for st in CollectionStatus::all() {
                let cnt = app.subjects_in_collection(st).len();
                row.add(quiet_badge(
                    format!("{} {cnt}", st.label_zh()),
                    SemanticColorRole::Surface,
                    if cnt > 0 {
                        SemanticColorRole::Text
                    } else {
                        SemanticColorRole::Muted
                    },
                ));
            }
        });

        let account_card = view::widget(soft_block(SpacingRole::GroupInCard)).children((
            identity_row,
            view::widget(column(SpacingRole::Label))
                .children((counts_row, view::widget(muted_text(sync_time_str)))),
            view::widget(cluster(SpacingRole::Label))
                .children((emerald_pill_badge("凭据已加密保存于 Windows 凭据管理器"),)),
        ));

        return view::widget(dialog_body())
            .children((account_card,))
            .into_any();
    }

    if app.account.session_checking {
        let checking_card = view::widget(soft_block(SpacingRole::Label)).children((
            view::widget(cluster(SpacingRole::Label)).children((
                status_dot(SemanticColorRole::Accent),
                view::widget(styled_text(
                    "正在验证 Bangumi 账号凭据…",
                    TypeRole::Section,
                    TextWeight::Semibold,
                    None,
                    Some(1),
                )),
            )),
            view::widget(muted_text(
                "正在检查 Windows 凭据管理器中的已保存令牌并同步追番进度，请稍候。",
            )),
        ));

        return view::widget(dialog_body())
            .children((checking_card,))
            .into_any();
    }

    let method_tabs = capsule_tab_bar_fill(
        [BangumiAuthMethod::AccessToken, BangumiAuthMethod::OAuth2]
            .into_iter()
            .map(|method| CapsuleTabItem {
                label: method.label_zh().into(),
                icon: None,
                active: app.account.auth_method == method,
                on_select: Box::new(move |cx| {
                    send_action(cx, AccountAction::SetBangumiAuthMethod(method));
                }),
            })
            .collect(),
    );

    let error_banner = app
        .account
        .auth_error
        .as_ref()
        .map(|err| callout(ALERT_CIRCLE_ICON, StatusTone::Danger, err.clone()).into_any());

    let waiting_banner = app.account.oauth_waiting.then(|| {
        callout(
            INFO_CIRCLE_ICON,
            StatusTone::Info,
            "已在浏览器打开 Bangumi，在那边点「允许」就会自动回来",
        )
        .into_any()
    });

    match app.account.auth_method {
        BangumiAuthMethod::OneClick => view::widget(dialog_body())
            .with(|col| {
                col.add(info_block(
                    "登录后自动同步追番和看到第几话",
                    "会在浏览器打开 Bangumi，点一次「允许」就好。登录信息只保存在这台电脑的 Windows 凭据管理器。",
                ));
                if let Some(wait) = waiting_banner {
                    col.add(wait);
                }
                if let Some(banner) = error_banner {
                    col.add(banner);
                }
            })
            .into_any(),
        BangumiAuthMethod::AccessToken => {
            let guide_box = view::widget(soft_block(SpacingRole::GroupInCard)).children((
                view::widget(column(SpacingRole::Cluster)).children((
                    view::widget(body_text(
                        "1. 点击下方按钮在浏览器打开 Bangumi 令牌页，创建个人访问令牌。",
                    )),
                    view::widget(body_text(
                        "2. 将生成的令牌粘贴到下方，校验通过后仅加密保存于 Windows 凭据管理器。",
                    )),
                )),
                view::widget(buttons()).children((view::widget(
                    secondary_button("打开 Bangumi 令牌页面", ControlSize::Small).icon(LINK_ICON),
                )
                .on_cx::<Activate>(|_, _, cx| {
                    cx.dispatch_program_all(UiMsg::OpenExternalUrl(
                        "https://next.bgm.tv/demo/access-token".into(),
                    ));
                }),)),
            ));

            let token_ti = TextInput::new("")
                .secure(true)
                .placeholder("粘贴 Bangumi Personal Access Token…");
            let token_input = view::widget(token_ti)
                .model(form.token)
                .on_cx::<TextChanged>(|_, ev, cx| {
                    send_action(
                        cx,
                        AccountAction::SetBangumiTokenInput(ev.value.to_string()),
                    );
                })
                .on_cx::<TextSubmitted>(|_, ev, cx| {
                    send_action(cx, AccountAction::SetBangumiTokenInput(ev.value.clone()));
                    send_action(cx, AccountAction::SubmitBangumiTokenLogin);
                });

            view::widget(dialog_body())
                .with(|col| {
                    col.add(method_tabs);
                    col.add(guide_box);
                    col.add(field("个人访问令牌 (Personal Access Token)", token_input));
                    if let Some(banner) = error_banner {
                        col.add(banner);
                    }
                })
                .into_any()
        }
        BangumiAuthMethod::OAuth2 => {
            let note_box = view::widget(
                soft_block(SpacingRole::GroupInCard),
            )
            .children((
                view::widget(column(SpacingRole::Cluster)).children((
                view::widget(body_text(
                    format!("在 Bangumi 开发者平台创建应用，回调地址填 http://127.0.0.1:{OAUTH_CALLBACK_PORT}/oauth/callback"),
                )),
                view::widget(prose_text(
                    "App Secret 只保存在 Windows 凭据管理器，用来自动续期登录，不会写进 settings.json。",
                )),
                )),
                view::widget(buttons())
                .children((view::widget(
                    secondary_button("打开 Bangumi 开发者平台", ControlSize::Small).icon(LINK_ICON),
                )
                .on_cx::<Activate>(|_, _, cx| {
                    cx.dispatch_program_all(UiMsg::OpenExternalUrl("https://bgm.tv/dev/app".into()));
                }),)),
            ));

            let id_input = text_input()
                .placeholder("Bangumi OAuth2 App ID (client_id)")
                .model(form.oauth_id)
                .on_cx::<TextChanged>(|_, ev, cx| {
                    send_action(
                        cx,
                        AccountAction::SetBangumiOAuthClientId(ev.value.to_string()),
                    );
                });

            let secret_input = view::widget(
                TextInput::new("")
                    .secure(true)
                    .placeholder("Bangumi 授权应用密钥"),
            )
            .model(form.oauth_secret)
            .on_cx::<TextChanged>(|_, ev, cx| {
                send_action(
                    cx,
                    AccountAction::SetBangumiOAuthClientSecret(ev.value.to_string()),
                );
            })
            .on_cx::<TextSubmitted>(|_, ev, cx| {
                send_action(
                    cx,
                    AccountAction::SetBangumiOAuthClientSecret(ev.value.clone()),
                );
                send_action(cx, AccountAction::StartBangumiOAuthLogin);
            });

            view::widget(dialog_body())
                .with(|col| {
                    col.add(method_tabs);
                    col.add(note_box);
                    col.add(field("App ID", id_input));
                    col.add(field("App Secret", secret_input));
                    if let Some(wait) = waiting_banner {
                        col.add(wait);
                    }
                    if let Some(banner) = error_banner {
                        col.add(banner);
                    }
                })
                .into_any()
        }
    }
}

pub(crate) fn build_bangumi_dialog_footer(app: &AninekoApp) -> view::AnyView {
    if app.settings.bangumi.connected {
        let mut logout_btn = secondary_button("退出登录", ControlSize::Medium);
        logout_btn.style.foreground = Some(SemanticColorRole::Danger);

        let sync_label = if app.account.sync_busy {
            "同步中…"
        } else {
            "立即同步追番"
        };

        return dialog_footer(
            Some(
                view::widget(logout_btn)
                    .on_cx::<Activate>(|_, _, cx| {
                        send_action(cx, AccountAction::DisconnectBangumi);
                    })
                    .into_any(),
            ),
            vec![
                close_button("关闭"),
                view::widget(primary_button(sync_label, ControlSize::Medium).icon(REFRESH_ICON))
                    .on_cx::<Activate>(|_, _, cx| {
                        send_action(cx, AccountAction::SyncBangumiCollections);
                    })
                    .into_any(),
            ],
        );
    }

    if app.account.session_checking {
        return dialog_footer(None, vec![close_button("关闭")]);
    }

    let submit = |label, icon, action: AccountAction| {
        let mut button = primary_button(label, ControlSize::Medium);
        button.icon = icon;
        view::widget(button)
            .on_cx::<Activate>(move |_, _, cx| send_action(cx, action.clone()))
            .into_any()
    };
    if app.account.oauth_waiting {
        return dialog_footer(
            None,
            vec![
                view::widget(secondary_button("取消登录", ControlSize::Medium))
                    .on_cx::<Activate>(|_, _, cx| {
                        send_action(cx, AccountAction::CancelBangumiOAuthLogin);
                    })
                    .into_any(),
            ],
        );
    }
    let busy = app.account.auth_busy;
    let primary = match app.account.auth_method {
        BangumiAuthMethod::OneClick => submit(
            if busy {
                "登录中…"
            } else {
                "用 Bangumi 登录"
            },
            Some(LINK_ICON),
            AccountAction::StartBangumiOAuthLogin,
        ),
        BangumiAuthMethod::AccessToken => submit(
            if busy {
                "验证中…"
            } else {
                "验证并登录"
            },
            None,
            AccountAction::SubmitBangumiTokenLogin,
        ),
        BangumiAuthMethod::OAuth2 => submit(
            if busy {
                "授权中…"
            } else {
                "在浏览器中授权"
            },
            Some(LINK_ICON),
            AccountAction::StartBangumiOAuthLogin,
        ),
    };
    // Builds without their own Bangumi app have nothing to switch back to.
    let switch = app.account.one_click_available().then(|| {
        let (label, method) = if app.account.auth_method == BangumiAuthMethod::OneClick {
            ("其他登录方式", BangumiAuthMethod::AccessToken)
        } else {
            ("返回一键登录", BangumiAuthMethod::OneClick)
        };
        view::widget(secondary_button(label, ControlSize::Medium))
            .on_cx::<Activate>(move |_, _, cx| {
                send_action(cx, AccountAction::SetBangumiAuthMethod(method));
            })
            .into_any()
    });
    dialog_footer(switch, vec![close_button("取消"), primary])
}

fn close_button(label: &'static str) -> view::AnyView {
    view::widget(secondary_button(label, ControlSize::Medium))
        .on_cx::<Activate>(|_, _, cx| {
            send_action(cx, AccountAction::CloseBangumiAccountDialog);
        })
        .into_any()
}

pub(crate) fn build_merge_dialog_body(app: &AninekoApp) -> view::AnyView {
    let Some(summary) = &app.account.pending_local_merge else {
        return view::widget(Stack::column(0.0)).into_any();
    };
    info_block(
        format!(
            "检测到未同步的本地追番记录：{} 部收藏与 {} 话已看进度。",
            summary.collection_count, summary.watched_episode_count
        ),
        "合并后将把本地收藏状态与已看集数同步至当前 Bangumi 账号，不会覆盖已有云端进度。",
    )
}

pub(crate) fn build_merge_dialog_footer() -> view::AnyView {
    dialog_footer(
        None,
        vec![
            view::widget(secondary_button("暂不", ControlSize::Medium))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, TrackingAction::DismissLocalBangumiMerge);
                })
                .into_any(),
            view::widget(primary_button("立即合并", ControlSize::Medium))
                .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, TrackingAction::ConfirmMergeLocalToBangumi);
                })
                .into_any(),
        ],
    )
}
