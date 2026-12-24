//! Single source of truth for which modal surfaces exist, which one is open, and how each one closes.
//!
//! The window shell (overlay mounting, Esc handling, shortcut gating) iterates [`ModalKind::ALL`]
//! instead of keeping its own list of `*_dialog_open` flags, so adding a dialog only touches this
//! file and the dialog's view.

use crate::actions::{
    AccountAction, AppAction, DownloadAction, LibraryAction, RssAction, ShellAction, SourceAction,
    TrackingAction,
};
use crate::state::AninekoApp;

/// Every modal dialog rendered above the workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModalKind {
    NewDownload,
    AddLibrary,
    BangumiAccount,
    DeleteConfirm,
    Source,
    RssRule,
    MergeLocal,
    HomeLayout,
    LocalEpisodes,
    BangumiBind,
    CloseConfirm,
    Follow,
}

impl ModalKind {
    /// All modals in Esc-dismiss priority order (first open entry is closed first).
    ///
    /// Confirmations come before the surfaces they can be opened from.
    pub const ALL: [Self; 12] = [
        Self::CloseConfirm,
        Self::DeleteConfirm,
        Self::Follow,
        Self::BangumiBind,
        Self::NewDownload,
        Self::AddLibrary,
        Self::BangumiAccount,
        Self::Source,
        Self::RssRule,
        Self::MergeLocal,
        Self::HomeLayout,
        Self::LocalEpisodes,
    ];

    /// Stable index into per-modal storage.
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Action that dismisses this modal without confirming it.
    #[must_use]
    pub const fn close_action(self) -> AppAction {
        match self {
            Self::NewDownload => AppAction::Download(DownloadAction::CloseNewDownloadDialog),
            Self::AddLibrary => AppAction::Library(LibraryAction::CloseAddLibraryDialog),
            Self::BangumiAccount => AppAction::Account(AccountAction::CloseBangumiAccountDialog),
            Self::DeleteConfirm => AppAction::Download(DownloadAction::CloseDeleteConfirmDialog),
            Self::Source => AppAction::Source(SourceAction::CloseSourceDialog),
            Self::RssRule => AppAction::Rss(RssAction::CloseRssRuleDialog),
            Self::MergeLocal => AppAction::Tracking(TrackingAction::DismissLocalBangumiMerge),
            Self::HomeLayout => AppAction::Shell(ShellAction::CloseHomeLayoutDialog),
            Self::LocalEpisodes => AppAction::Library(LibraryAction::CloseLocalEpisodesDrawer),
            Self::BangumiBind => AppAction::Library(LibraryAction::CloseBangumiBindDialog),
            Self::CloseConfirm => AppAction::Shell(ShellAction::CloseCloseConfirmDialog),
            Self::Follow => AppAction::Tracking(TrackingAction::CloseFollowPrompt),
        }
    }
}

impl AninekoApp {
    /// Whether the given modal is currently requested by application state.
    #[must_use]
    pub fn is_modal_open(&self, kind: ModalKind) -> bool {
        match kind {
            ModalKind::NewDownload => self.downloads.new_dialog_open,
            ModalKind::AddLibrary => self.library.add_dialog_open,
            ModalKind::BangumiAccount => self.account.dialog_open,
            ModalKind::DeleteConfirm => self.downloads.delete_confirm_target.is_some(),
            ModalKind::Source => self.sources.dialog_open,
            ModalKind::RssRule => self.rss.dialog_open,
            ModalKind::MergeLocal => self.account.pending_local_merge.is_some(),
            ModalKind::HomeLayout => self.tracking.home_layout_dialog_open,
            ModalKind::LocalEpisodes => self.library.drawer_group.is_some(),
            ModalKind::BangumiBind => self.library.bind_dialog_group.is_some(),
            ModalKind::CloseConfirm => self.system.close_confirm_dialog_open,
            ModalKind::Follow => self.tracking.follow_prompt.is_some(),
        }
    }

    /// The modal Esc should dismiss next, if any.
    #[must_use]
    pub fn active_modal(&self) -> Option<ModalKind> {
        ModalKind::ALL
            .into_iter()
            .find(|kind| self.is_modal_open(*kind))
    }

    /// Whether keyboard shortcuts must stay inert because a modal or the command palette is open.
    #[must_use]
    pub fn blocks_shortcuts(&self) -> bool {
        self.palette.open || self.active_modal().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indices_are_dense_and_unique() {
        let mut seen = [false; ModalKind::ALL.len()];
        for kind in ModalKind::ALL {
            assert!(!seen[kind.index()], "duplicate index for {kind:?}");
            seen[kind.index()] = true;
        }
        assert!(seen.into_iter().all(|hit| hit));
    }

    #[test]
    fn close_action_dismisses_every_modal() {
        for kind in ModalKind::ALL {
            let mut app = AninekoApp::default();
            assert_eq!(app.active_modal(), None);
            match kind {
                ModalKind::NewDownload => app.downloads.new_dialog_open = true,
                ModalKind::AddLibrary => app.library.add_dialog_open = true,
                ModalKind::BangumiAccount => app.account.dialog_open = true,
                ModalKind::DeleteConfirm => {
                    let id = app.catalog.downloads[0].id.clone();
                    app.dispatch(AppAction::Download(
                        DownloadAction::OpenDeleteDownloadDialog(id),
                    ));
                }
                ModalKind::Source => app.sources.dialog_open = true,
                ModalKind::RssRule => app.rss.dialog_open = true,
                ModalKind::MergeLocal => {
                    app.account.pending_local_merge =
                        Some(crate::types::LocalBangumiMergeSummary {
                            collection_count: 1,
                            watched_episode_count: 2,
                        });
                }
                ModalKind::HomeLayout => app.tracking.home_layout_dialog_open = true,
                ModalKind::LocalEpisodes => app.library.drawer_group = Some("g".into()),
                ModalKind::BangumiBind => app.library.bind_dialog_group = Some("g".into()),
                ModalKind::CloseConfirm => app.system.close_confirm_dialog_open = true,
                ModalKind::Follow => {
                    app.tracking.follow_prompt = Some(crate::types::FollowTarget::AllAiring)
                }
            }
            assert_eq!(app.active_modal(), Some(kind));
            assert!(app.blocks_shortcuts());
            app.dispatch(kind.close_action());
            assert!(!app.is_modal_open(kind), "{kind:?} did not close");
        }
    }

    #[test]
    fn confirmation_closes_before_the_surface_beneath_it() {
        let app = AninekoApp {
            library: crate::LibraryState {
                drawer_group: Some("g".into()),
                bind_dialog_group: Some("g".into()),
                ..Default::default()
            },
            ..AninekoApp::default()
        };
        assert_eq!(app.active_modal(), Some(ModalKind::BangumiBind));
    }
}
