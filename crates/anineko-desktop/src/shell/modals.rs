//! Mounts every modal dialog and keeps it in step with application state.
//!
//! [`ModalHost::sync`] is the only entry point: it compares [`AninekoApp`]'s open modals and their
//! [`ModalContent`] with what is on screen and mounts, refreshes, activates or dismisses as needed.
//! Callers never have to know which action or background event touched which dialog.

use std::sync::Arc;

use anineko_app::{
    AninekoApp, BangumiAuthMethod, DeleteConfirmTarget, DownloadAction, FollowTarget,
    LocalBangumiMergeSummary, LocalLibraryGroup, ModalKind, SourceDialogTab, SubjectId,
};
use anineko_core::{CollectionStatus, HomeSectionConfig};
use nana_ui::runtime::view::{self, IntoView, Signal, signal};
use nana_ui::runtime::{
    AlignSpec, AppContext, Button, ConfirmDialog, ConfirmIntent, Dialog, DialogToggled, Entity,
    FrameworkError, LengthSpec, MountedView, OverlayHost, StableNodeId, Stack, View,
};
use nana_ui::{ButtonKind, DialogSize};

use crate::dialogs::*;
use crate::views::send_action;

/// Everything a mounted dialog renders from application state. A change means a refresh.
///
/// Text being typed lives in form signals, not here, so typing never rebuilds a dialog.
#[derive(Debug, Clone, PartialEq)]
enum ModalContent {
    Static,
    Bangumi(Box<BangumiContent>),
    Delete {
        target: Option<DeleteConfirmTarget>,
        remove_files: bool,
    },
    Source {
        tab: SourceDialogTab,
        editing: Option<String>,
    },
    Rss {
        editing: Option<String>,
    },
    Merge(Option<LocalBangumiMergeSummary>),
    HomeLayout(Vec<HomeSectionConfig>),
    Follow(Option<FollowTarget>),
    LocalEpisodes(Option<Box<LocalLibraryGroup>>),
    BangumiBind {
        group: Option<String>,
        query: String,
        remote_results: Vec<SubjectId>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BangumiContent {
    connected: bool,
    session_checking: bool,
    user_id: Option<u64>,
    username: Option<String>,
    nickname: Option<String>,
    auth_method: BangumiAuthMethod,
    auth_busy: bool,
    oauth_waiting: bool,
    sync_busy: bool,
    auth_error: Option<String>,
    collection_counts: [usize; 5],
    last_sync_unix: Option<u64>,
}

impl ModalContent {
    fn capture(kind: ModalKind, app: &AninekoApp) -> Self {
        match kind {
            ModalKind::NewDownload | ModalKind::AddLibrary | ModalKind::CloseConfirm => {
                Self::Static
            }
            ModalKind::Follow => Self::Follow(app.tracking.follow_prompt),
            ModalKind::BangumiAccount => {
                let account = &app.settings.bangumi;
                let statuses = CollectionStatus::all();
                Self::Bangumi(Box::new(BangumiContent {
                    connected: account.connected,
                    session_checking: app.account.session_checking,
                    user_id: account.user_id,
                    username: account.username.clone(),
                    nickname: account.nickname.clone(),
                    auth_method: app.account.auth_method,
                    auth_busy: app.account.auth_busy,
                    oauth_waiting: app.account.oauth_waiting,
                    sync_busy: app.account.sync_busy,
                    auth_error: app.account.auth_error.clone(),
                    collection_counts: std::array::from_fn(|i| {
                        app.subjects_in_collection(statuses[i]).len()
                    }),
                    last_sync_unix: app.settings.bangumi_last_sync_unix,
                }))
            }
            ModalKind::DeleteConfirm => Self::Delete {
                target: app.downloads.delete_confirm_target.clone(),
                remove_files: app.downloads.delete_confirm_remove_files,
            },
            ModalKind::Source => Self::Source {
                tab: app.sources.dialog_tab,
                editing: app.sources.editing_id.clone(),
            },
            ModalKind::RssRule => Self::Rss {
                editing: app.rss.editing_rule.as_ref().map(|r| r.id.clone()),
            },
            ModalKind::MergeLocal => Self::Merge(app.account.pending_local_merge.clone()),
            ModalKind::HomeLayout => Self::HomeLayout(app.settings.home_sections.clone()),
            ModalKind::LocalEpisodes => Self::LocalEpisodes(
                app.library
                    .drawer_group
                    .as_deref()
                    .and_then(|key| app.find_local_library_group(key))
                    .map(Box::new),
            ),
            ModalKind::BangumiBind => Self::BangumiBind {
                group: app.library.bind_dialog_group.clone(),
                query: app.library.bind_query.clone(),
                remote_results: app.palette.remote_results.clone(),
            },
        }
    }
}

/// The overlay component a modal is built on.
#[derive(Clone, Copy)]
enum Surface {
    Dialog(Entity<Dialog>),
    Confirm(Entity<ConfirmDialog>),
}

impl Surface {
    fn node(self) -> StableNodeId {
        match self {
            Self::Dialog(entity) => entity.stable_id(),
            Self::Confirm(entity) => entity.stable_id(),
        }
    }

    fn activate(
        self,
        cx: &mut AppContext,
        host: Entity<OverlayHost>,
    ) -> Result<(), FrameworkError> {
        match self {
            Self::Dialog(entity) => cx.activate_overlay(host, entity)?,
            Self::Confirm(entity) => cx.activate_overlay(host, entity)?,
        };
        Ok(())
    }
}

struct ModalSlot {
    kind: ModalKind,
    surface: Surface,
    /// `(body, footer)` hosts for dialogs whose content is rebuilt from state.
    body_host: Option<StableNodeId>,
    footer_host: Option<StableNodeId>,
    mounted: Vec<MountedView>,
    content: Option<ModalContent>,
    open: bool,
}

/// Form state that outlives a single dialog refresh.
#[derive(Clone, Copy)]
struct ModalForms {
    bangumi: BangumiForm,
    source: SourceForm,
    rss: RssForm,
    delete_files: Signal<bool>,
    close_remember: Signal<bool>,
}

pub(super) struct ModalHost {
    overlay_host: Entity<OverlayHost>,
    slots: Vec<ModalSlot>,
    forms: ModalForms,
}

impl ModalHost {
    /// Mounts every dialog shell (closed, without content) under `overlay_host`.
    pub(super) fn mount(
        cx: &mut AppContext,
        overlay_host: Entity<OverlayHost>,
    ) -> Result<Self, FrameworkError> {
        let slots = ModalKind::ALL
            .into_iter()
            .map(|kind| mount_slot(cx, overlay_host.stable_id(), kind))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            overlay_host,
            slots,
            forms: ModalForms {
                bangumi: BangumiForm::new(),
                source: SourceForm::new(),
                rss: RssForm::new(),
                delete_files: signal(false),
                close_remember: signal(false),
            },
        })
    }

    /// Brings every dialog in line with `app`. Returns `true` when anything on screen changed.
    pub(super) fn sync(
        &mut self,
        cx: &mut AppContext,
        app: &AninekoApp,
    ) -> Result<bool, FrameworkError> {
        let (mut changed, mut closed_any, mut opened_any) = (false, false, false);
        // Dismiss first so a dialog replacing another never has its activation undone.
        for slot in &mut self.slots {
            if slot.open && !app.is_modal_open(slot.kind) {
                slot.open = false;
                slot.content = None;
                self.forms.on_close(slot.kind);
                dismiss_if_active(cx, self.overlay_host, slot.surface.node())?;
                changed = true;
                closed_any = true;
            }
        }
        for slot in &mut self.slots {
            if !app.is_modal_open(slot.kind) {
                continue;
            }
            let opening = !slot.open;
            let content = ModalContent::capture(slot.kind, app);
            if opening || slot.content.as_ref() != Some(&content) {
                self.forms
                    .before_refresh(slot.content.as_ref(), &content, app);
                slot.refresh(cx, app, self.forms)?;
                slot.content = Some(content);
                changed = true;
            }
            if opening {
                slot.open = true;
                opened_any = true;
                slot.surface.activate(cx, self.overlay_host)?;
            }
        }
        // A confirmation opened on top of another dialog hands focus back when it closes.
        if closed_any
            && !opened_any
            && !app.palette.open
            && let Some(kind) = app.active_modal()
        {
            self.slot(kind).surface.activate(cx, self.overlay_host)?;
        }
        Ok(changed)
    }

    /// Forgets credentials typed into the Bangumi dialog.
    pub(super) fn clear_bangumi_secrets(&self) {
        self.forms.bangumi.clear_secrets();
    }

    fn slot(&self, kind: ModalKind) -> &ModalSlot {
        self.slots
            .iter()
            .find(|slot| slot.kind == kind)
            .expect("every modal kind is mounted")
    }

    #[cfg(test)]
    pub(super) fn node(&self, kind: ModalKind) -> StableNodeId {
        self.slot(kind).surface.node()
    }

    #[cfg(test)]
    pub(super) fn is_shown(&self, cx: &AppContext, kind: ModalKind) -> bool {
        match self.slot(kind).surface {
            Surface::Dialog(entity) => cx.read(entity, |d| d.open).expect("read dialog"),
            Surface::Confirm(entity) => cx.read(entity, |d| d.open).expect("read dialog"),
        }
    }
}

impl ModalForms {
    fn before_refresh(self, prev: Option<&ModalContent>, next: &ModalContent, app: &AninekoApp) {
        match next {
            ModalContent::Bangumi(_) if prev.is_none() => self.bangumi.load(app),
            ModalContent::Delete { remove_files, .. } => self.delete_files.set(*remove_files),
            ModalContent::Source { editing, .. } => {
                self.source.url_error.set(false);
                let target_changed = !matches!(
                    prev,
                    Some(ModalContent::Source { editing: prev, .. }) if prev == editing
                );
                if target_changed {
                    let source = editing
                        .as_ref()
                        .and_then(|id| app.settings.streaming_sources.iter().find(|s| s.id == *id));
                    self.source.load(source);
                }
            }
            ModalContent::Rss { .. } => self.rss.load(app.rss.editing_rule.as_ref()),
            _ => {}
        }
    }

    fn on_close(self, kind: ModalKind) {
        match kind {
            ModalKind::BangumiAccount => self.bangumi.clear_secrets(),
            ModalKind::CloseConfirm => self.close_remember.set(false),
            _ => {}
        }
    }
}

impl ModalSlot {
    fn refresh(
        &mut self,
        cx: &mut AppContext,
        app: &AninekoApp,
        forms: ModalForms,
    ) -> Result<(), FrameworkError> {
        let (body, footer) = match self.kind {
            ModalKind::NewDownload | ModalKind::AddLibrary => return Ok(()),
            ModalKind::DeleteConfirm => {
                if let Surface::Confirm(dialog) = self.surface {
                    style_delete_confirm(cx, dialog, app.downloads.delete_confirm_remove_files)?;
                }
                (build_delete_dialog_body(app, forms.delete_files), None)
            }
            ModalKind::BangumiAccount => (
                build_bangumi_dialog_body(app, forms.bangumi),
                Some(build_bangumi_dialog_footer(app)),
            ),
            ModalKind::Source => (
                build_source_dialog_body(app, forms.source),
                Some(build_source_dialog_footer(app, forms.source)),
            ),
            ModalKind::RssRule => (
                build_rss_dialog_body(forms.rss),
                Some(build_rss_dialog_footer(app, forms.rss)),
            ),
            ModalKind::MergeLocal => (
                build_merge_dialog_body(app),
                Some(build_merge_dialog_footer()),
            ),
            ModalKind::HomeLayout => (
                build_home_layout_dialog_body(app),
                Some(build_home_layout_dialog_footer()),
            ),
            ModalKind::LocalEpisodes => (
                build_local_episodes_dialog_body(app),
                Some(build_local_episodes_dialog_footer()),
            ),
            ModalKind::BangumiBind => (
                build_bangumi_bind_dialog_body(app),
                Some(build_bangumi_bind_dialog_footer(app)),
            ),
            ModalKind::Follow => (
                build_follow_dialog_body(app),
                Some(build_follow_dialog_footer()),
            ),
            ModalKind::CloseConfirm => (
                build_close_confirm_dialog_body(app, forms.close_remember),
                Some(build_close_confirm_dialog_footer(forms.close_remember)),
            ),
        };
        for prev in self.mounted.drain(..) {
            prev.unmount(cx)?;
        }
        if let Some(host) = self.body_host {
            self.mounted.push(cx.mount_view(host, || body)?);
        }
        if let (Some(host), Some(footer)) = (self.footer_host, footer) {
            self.mounted.push(cx.mount_view(host, || footer)?);
        }
        Ok(())
    }
}

const fn title_zh(kind: ModalKind) -> &'static str {
    match kind {
        ModalKind::NewDownload => "新建下载任务",
        ModalKind::AddLibrary => "添加本地番剧目录",
        ModalKind::BangumiAccount => "Bangumi 账号",
        ModalKind::DeleteConfirm => "确认移除 / 删除",
        ModalKind::Source => "配置流媒体数据源",
        ModalKind::RssRule => "编辑自动追新规则",
        ModalKind::MergeLocal => "合并本地追番记录",
        ModalKind::HomeLayout => "自定义首页模块",
        ModalKind::LocalEpisodes => "本地剧集列表",
        ModalKind::BangumiBind => "关联 Bangumi 条目",
        ModalKind::CloseConfirm => "关闭主窗口",
        ModalKind::Follow => "开启追番",
    }
}

fn mount_slot(
    cx: &mut AppContext,
    parent: StableNodeId,
    kind: ModalKind,
) -> Result<ModalSlot, FrameworkError> {
    let (surface, body_host, footer_host) = match kind {
        ModalKind::NewDownload => {
            let (_, entity) = cx.mount_view(parent, || {
                let dialog_ref = view::entity_ref::<Dialog>();
                view::with_refs(build_new_download_dialog(dialog_ref), dialog_ref)
            })?;
            (Surface::Dialog(entity), None, None)
        }
        ModalKind::AddLibrary => {
            let (_, entity) = cx.mount_view(parent, || {
                let dialog_ref = view::entity_ref::<Dialog>();
                view::with_refs(build_add_library_dialog(dialog_ref), dialog_ref)
            })?;
            (Surface::Dialog(entity), None, None)
        }
        ModalKind::DeleteConfirm => {
            let (_, (entity, body)) = cx.mount_view(parent, || {
                let dialog_ref = view::entity_ref::<ConfirmDialog>();
                let body_ref = view::node_ref();
                let dialog = view::widget(
                    ConfirmDialog::new(title_zh(kind), "")
                        .size(DialogSize::Medium)
                        .cancel_label("取消")
                        .confirm_label("仅移除任务"),
                )
                .entity_ref(dialog_ref)
                .body(body_slot(body_ref))
                .on_cx::<ConfirmIntent>(|_, intent, cx| match intent {
                    ConfirmIntent::Confirm { .. } => {
                        send_action(cx, DownloadAction::ConfirmDeleteDialog);
                    }
                    ConfirmIntent::Cancel | ConfirmIntent::Secondary => {
                        send_action(cx, DownloadAction::CloseDeleteConfirmDialog);
                    }
                })
                .on_cx::<DialogToggled>(move |_, ev, cx| {
                    if !ev.open {
                        send_action(cx, kind.close_action());
                    }
                });
                view::with_refs(dialog, (dialog_ref, body_ref))
            })?;
            (Surface::Confirm(entity), Some(body), None)
        }
        _ => {
            let (_, (entity, body, footer)) = cx.mount_view(parent, || {
                let dialog_ref = view::entity_ref::<Dialog>();
                let body_ref = view::node_ref();
                let footer_ref = view::node_ref();
                let footer = view::widget(
                    Stack::row(0.0)
                        .width(LengthSpec::Fill)
                        .with_layout(|l| l.align_items = AlignSpec::Center),
                )
                .node_ref(footer_ref);
                let dialog = view::widget(Dialog::new(title_zh(kind)).size(DialogSize::Medium))
                    .entity_ref(dialog_ref)
                    .body(body_slot(body_ref))
                    .footer(footer)
                    .on_cx::<DialogToggled>(move |_, ev, cx| {
                        if !ev.open {
                            send_action(cx, kind.close_action());
                        }
                    });
                view::with_refs(dialog, (dialog_ref, body_ref, footer_ref))
            })?;
            (Surface::Dialog(entity), Some(body), Some(footer))
        }
    };
    Ok(ModalSlot {
        kind,
        surface,
        body_host,
        footer_host,
        mounted: Vec::new(),
        content: None,
        open: false,
    })
}

fn body_slot(body_ref: view::NodeRef) -> impl IntoView {
    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .node_ref(body_ref)
}

/// Deleting files turns the confirm button destructive; merely removing the entry does not.
fn style_delete_confirm(
    cx: &mut AppContext,
    dialog: Entity<ConfirmDialog>,
    remove_files: bool,
) -> Result<(), FrameworkError> {
    let label: Arc<str> = Arc::from(if remove_files {
        "确认删除本地文件"
    } else {
        "仅移除任务"
    });
    cx.update_component(dialog, |d, _| {
        d.danger = remove_files;
        d.confirm_label = Some(Arc::clone(&label));
    })?;
    cx.assemble_confirm_dialog(dialog)?;
    if let Some((cancel_id, confirm_id)) =
        cx.read(dialog, |d| d.confirm_slots().map(|s| (s.cancel, s.confirm)))?
    {
        cx.update_component(Entity::<Button>::from_stable_id(cancel_id), |btn, _| {
            *btn = btn.clone().kind(ButtonKind::Subtle);
        })?;
        cx.update_component(Entity::<Button>::from_stable_id(confirm_id), |btn, _| {
            *btn = btn.clone().kind(if remove_files {
                ButtonKind::Danger
            } else {
                ButtonKind::Primary
            });
        })?;
    }
    Ok(())
}

fn active_overlay(cx: &AppContext, host: Entity<OverlayHost>) -> Option<StableNodeId> {
    cx.world()
        .overlay_host(host.stable_id())
        .and_then(|state| state.active)
}

fn dismiss_if_active(
    cx: &mut AppContext,
    host: Entity<OverlayHost>,
    node: StableNodeId,
) -> Result<(), FrameworkError> {
    if active_overlay(cx, host) == Some(node) {
        cx.dismiss_overlay(host)?;
    }
    Ok(())
}

/// Opens or closes a standalone overlay (the command palette) on the shared host.
pub(super) fn set_overlay_open<O: View>(
    cx: &mut AppContext,
    host: Entity<OverlayHost>,
    overlay: Entity<O>,
    open: bool,
) -> Result<(), FrameworkError> {
    if open {
        cx.activate_overlay(host, overlay)?;
        Ok(())
    } else {
        dismiss_if_active(cx, host, overlay.stable_id())
    }
}
