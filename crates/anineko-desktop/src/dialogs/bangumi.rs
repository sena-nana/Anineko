use crate::capsule::{
    CapsuleTabItem, accent_pill_badge, capsule_tab_bar_fill, emerald_pill_badge, status_dot,
};
use crate::design::{
    ALERT_CIRCLE_ICON, INFO_CIRCLE_ICON, LINK_ICON, REFRESH_ICON, body_text, muted_text,
    primary_button, quiet_badge, secondary_button, styled_text,
};
use crate::dialogs::forms::BangumiForm;
use crate::views::{UiMsg, send_action};
use anineko_app::{AccountAction, AninekoApp, BangumiAuthMethod, TrackingAction};
use anineko_core::CollectionStatus;
use nana_ui::runtime::view::{self, IntoView, callout, footer_bar, text_input};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, JustifySpec, LengthSpec, RadiusTier, SemanticColorRole,
    Stack, StatusTone, TextChanged, TextInput, TextSubmitted,
};
use nana_ui::theme::{SpacingRole, SpacingStep, TextWeight, TypeRole};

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

        let identity_row =
            view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
                l.align_items = AlignSpec::Center;
            }))
            .with(|row| {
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

        let counts_row = view::widget(
            Stack::row(0.0)
                .gap_step(SpacingStep::Xs)
                .width(LengthSpec::Fill)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                }),
        )
        .with(|row| {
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

        let account_card = view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Md)
                .padding_step(SpacingStep::Lg, SpacingStep::Lg)
                .width(LengthSpec::Fill)
                .surface(SemanticColorRole::Subtle)
                .radius(RadiusTier::Md)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Stretch;
                }),
        )
        .children((
            identity_row,
            view::widget(
                Stack::row(0.0)
                    .gap_step(SpacingStep::Sm)
                    .with_layout(|l| l.align_items = AlignSpec::Center),
            )
            .children((emerald_pill_badge("凭据已加密保存于 Windows 凭据管理器"),)),
            counts_row,
            view::widget(muted_text(sync_time_str)),
        ));

        return view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Lg)
                .width(LengthSpec::Fill)
                .with_layout(|l| l.align_items = AlignSpec::Stretch),
        )
        .children((account_card,))
        .into_any();
    }

    if app.account.session_checking {
        let checking_card = view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Sm)
                .padding_step(SpacingStep::Lg, SpacingStep::Lg)
                .width(LengthSpec::Fill)
                .surface(SemanticColorRole::Subtle)
                .radius(RadiusTier::Md)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Stretch;
                }),
        )
        .children((
            view::widget(
                Stack::row(0.0)
                    .gap_step(SpacingStep::Sm)
                    .with_layout(|l| l.align_items = AlignSpec::Center),
            )
            .children((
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

        return view::widget(
            Stack::column(0.0)
                .gap_step(SpacingStep::Lg)
                .width(LengthSpec::Fill)
                .with_layout(|l| l.align_items = AlignSpec::Stretch),
        )
        .children((checking_card,))
        .into_any();
    }

    // Disconnected state: capsule tab bar (AccessToken vs OAuth2)
    let method_tabs = capsule_tab_bar_fill(vec![
        CapsuleTabItem {
            label: BangumiAuthMethod::AccessToken.label_zh().into(),
            icon: None,
            active: app.account.auth_method == BangumiAuthMethod::AccessToken,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    AccountAction::SetBangumiAuthMethod(BangumiAuthMethod::AccessToken),
                );
            }),
        },
        CapsuleTabItem {
            label: BangumiAuthMethod::OAuth2.label_zh().into(),
            icon: None,
            active: app.account.auth_method == BangumiAuthMethod::OAuth2,
            on_select: Box::new(|cx| {
                send_action(
                    cx,
                    AccountAction::SetBangumiAuthMethod(BangumiAuthMethod::OAuth2),
                );
            }),
        },
    ]);

    let error_banner = app
        .account
        .auth_error
        .as_ref()
        .map(|err| callout(ALERT_CIRCLE_ICON, StatusTone::Danger, err.clone()).into_any());

    match app.account.auth_method {
        BangumiAuthMethod::AccessToken => {
            let guide_box = view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Sm)
                    .padding_step(SpacingStep::Lg, SpacingStep::Md)
                    .width(LengthSpec::Fill)
                    .surface(SemanticColorRole::Subtle)
                    .radius(RadiusTier::Md)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Stretch;
                    }),
            )
            .children((
                view::widget(body_text(
                    "1. 点击下方按钮在浏览器打开 Bangumi 令牌页，创建个人访问令牌。",
                )),
                view::widget(body_text(
                    "2. 将生成的令牌粘贴到下方，校验通过后仅加密保存于 Windows 凭据管理器。",
                )),
                view::widget(
                    Stack::row(0.0)
                        .gap_step(SpacingRole::Buttons)
                        .with_layout(|l| {
                            l.padding_top = Some(LengthSpec::Px(4.0));
                            l.align_items = AlignSpec::Center;
                        }),
                )
                .children((view::widget(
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

            view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Lg)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .with(|col| {
                col.add(method_tabs);
                col.add(guide_box);
                col.add(view::widget(muted_text(
                    "个人访问令牌 (Personal Access Token)：",
                )));
                col.add(token_input);
                if let Some(banner) = error_banner {
                    col.add(banner);
                }
            })
            .into_any()
        }
        BangumiAuthMethod::OAuth2 => {
            let note_box = view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Xs)
                    .padding_step(SpacingStep::Lg, SpacingStep::Md)
                    .width(LengthSpec::Fill)
                    .surface(SemanticColorRole::Subtle)
                    .radius(RadiusTier::Md)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Stretch;
                    }),
            )
            .children((
                view::widget(body_text(
                    "使用本地环回回调 (http://127.0.0.1:<端口>/oauth/callback) 在系统浏览器中完成 Bangumi OAuth2 授权。",
                )),
                view::widget(muted_text(
                    "App Secret 仅用于本次令牌交换，关闭窗口即刻从内存清除，绝不写入 settings.json。",
                )),
                view::widget(
                    Stack::row(0.0)
                        .gap_step(SpacingRole::Buttons)
                        .with_layout(|l| {
                            l.padding_top = Some(LengthSpec::Px(4.0));
                            l.align_items = AlignSpec::Center;
                        }),
                )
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

            let waiting_banner = app.account.oauth_waiting.then(|| {
                callout(
                    INFO_CIRCLE_ICON,
                    StatusTone::Info,
                    "等待浏览器回调中… 请在已打开的 Bangumi 页面点击允许授权",
                )
                .into_any()
            });

            view::widget(
                Stack::column(0.0)
                    .gap_step(SpacingStep::Md)
                    .width(LengthSpec::Fill)
                    .with_layout(|l| l.align_items = AlignSpec::Stretch),
            )
            .with(|col| {
                col.add(method_tabs);
                col.add(note_box);
                col.add(view::widget(muted_text("App ID：")));
                col.add(id_input);
                col.add(view::widget(muted_text("App Secret：")));
                col.add(secret_input);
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
        let mut logout_btn = secondary_button("退出登录", ControlSize::Small);
        logout_btn.style.foreground = Some(SemanticColorRole::Danger);

        let sync_label = if app.account.sync_busy {
            "同步中…"
        } else {
            "立即同步追番"
        };

        return view::widget(footer_bar().with_layout(|l| {
            l.justify_content = JustifySpec::SpaceBetween;
            l.align_items = AlignSpec::Center;
        }))
        .children((
            view::widget(logout_btn).on_cx::<Activate>(|_, _, cx| {
                send_action(cx, AccountAction::DisconnectBangumi);
            }),
            view::widget(
                Stack::row(0.0)
                    .gap_step(SpacingStep::Sm)
                    .with_layout(|l| l.align_items = AlignSpec::Center),
            )
            .children((
                view::widget(secondary_button("关闭", ControlSize::Small)).on_cx::<Activate>(
                    |_, _, cx| {
                        send_action(cx, AccountAction::CloseBangumiAccountDialog);
                    },
                ),
                view::widget(primary_button(sync_label, ControlSize::Small).icon(REFRESH_ICON))
                    .on_cx::<Activate>(|_, _, cx| {
                    send_action(cx, AccountAction::SyncBangumiCollections);
                }),
            )),
        ))
        .into_any();
    }

    if app.account.session_checking {
        return view::widget(footer_bar().with_layout(|l| {
            l.justify_content = JustifySpec::End;
            l.align_items = AlignSpec::Center;
        }))
        .children((
            view::widget(secondary_button("关闭", ControlSize::Small)).on_cx::<Activate>(
                |_, _, cx| {
                    send_action(cx, AccountAction::CloseBangumiAccountDialog);
                },
            ),
        ))
        .into_any();
    }

    match app.account.auth_method {
        BangumiAuthMethod::AccessToken => {
            let submit_label = if app.account.auth_busy {
                "验证中…"
            } else {
                "验证并登录"
            };
            view::widget(footer_bar().with_layout(|l| {
                l.justify_content = JustifySpec::End;
                l.align_items = AlignSpec::Center;
            }))
            .children((
                view::widget(secondary_button("取消", ControlSize::Small)).on_cx::<Activate>(
                    |_, _, cx| {
                        send_action(cx, AccountAction::CloseBangumiAccountDialog);
                    },
                ),
                view::widget(primary_button(submit_label, ControlSize::Small)).on_cx::<Activate>(
                    |_, _, cx| {
                        send_action(cx, AccountAction::SubmitBangumiTokenLogin);
                    },
                ),
            ))
            .into_any()
        }
        BangumiAuthMethod::OAuth2 => {
            if app.account.oauth_waiting {
                view::widget(footer_bar().with_layout(|l| {
                    l.justify_content = JustifySpec::End;
                    l.align_items = AlignSpec::Center;
                }))
                .children((
                    view::widget(secondary_button("取消授权", ControlSize::Small))
                        .on_cx::<Activate>(|_, _, cx| {
                            send_action(cx, AccountAction::CancelBangumiOAuthLogin);
                        }),
                ))
                .into_any()
            } else {
                let auth_label = if app.account.auth_busy {
                    "授权中…"
                } else {
                    "在浏览器中授权"
                };
                view::widget(footer_bar().with_layout(|l| {
                    l.justify_content = JustifySpec::End;
                    l.align_items = AlignSpec::Center;
                }))
                .children((
                    view::widget(secondary_button("取消", ControlSize::Small)).on_cx::<Activate>(
                        |_, _, cx| {
                            send_action(cx, AccountAction::CloseBangumiAccountDialog);
                        },
                    ),
                    view::widget(primary_button(auth_label, ControlSize::Small).icon(LINK_ICON))
                        .on_cx::<Activate>(|_, _, cx| {
                        send_action(cx, AccountAction::StartBangumiOAuthLogin);
                    }),
                ))
                .into_any()
            }
        }
    }
}

pub(crate) fn build_merge_dialog_body(app: &AninekoApp) -> view::AnyView {
    let Some(summary) = &app.account.pending_local_merge else {
        return view::widget(Stack::column(0.0)).into_any();
    };
    let info_card = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .padding_step(SpacingStep::Md, SpacingStep::Md)
            .width(LengthSpec::Fill)
            .surface(SemanticColorRole::Subtle)
            .radius(RadiusTier::Md)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((
        view::widget(styled_text(
            format!(
                "检测到未同步的本地追番记录：{} 部收藏与 {} 话已看进度。",
                summary.collection_count, summary.watched_episode_count
            ),
            TypeRole::Body,
            TextWeight::Semibold,
            None,
            Some(2),
        )),
        view::widget(muted_text(
            "合并后将把本地收藏状态与已看集数同步至当前 Bangumi 账号，不会覆盖已有云端进度。",
        )),
    ));

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((info_card,))
    .into_any()
}

pub(crate) fn build_merge_dialog_footer() -> view::AnyView {
    view::widget(footer_bar().with_layout(|l| {
        l.justify_content = JustifySpec::End;
        l.align_items = AlignSpec::Center;
    }))
    .children((
        view::widget(secondary_button("暂不", ControlSize::Small)).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, TrackingAction::DismissLocalBangumiMerge);
        }),
        view::widget(primary_button("立即合并", ControlSize::Small)).on_cx::<Activate>(
            |_, _, cx| {
                send_action(cx, TrackingAction::ConfirmMergeLocalToBangumi);
            },
        ),
    ))
    .into_any()
}
