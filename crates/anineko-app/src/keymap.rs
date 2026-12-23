//! Declarative keyboard shortcut table.
//!
//! The shell resolves key presses through [`resolve`], while the command palette and the
//! `设置 → 快捷键` page render labels from the same rows, so documentation cannot drift from behaviour.

use crate::actions::{
    AppAction, DanmakuAction, DownloadAction, PlaybackAction, SettingsAction, ShellAction,
};
use crate::types::Route;

/// Where a shortcut applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutScope {
    Global,
    Playback,
    Downloads,
}

impl ShortcutScope {
    pub const ALL: [Self; 3] = [Self::Global, Self::Playback, Self::Downloads];

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Global => "全局",
            Self::Playback => "播放页",
            Self::Downloads => "下载任务",
        }
    }

    #[must_use]
    pub const fn applies_to(self, route: Route) -> bool {
        match self {
            Self::Global => true,
            Self::Playback => matches!(route, Route::Watch(_)),
            Self::Downloads => matches!(route, Route::Cache),
        }
    }
}

/// Modifier state of a key press (`Meta` chords are never bound).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Modifiers {
    pub const NONE: Self = Self {
        ctrl: false,
        alt: false,
        shift: false,
    };
    pub const CTRL: Self = Self {
        ctrl: true,
        ..Self::NONE
    };
    pub const ALT: Self = Self {
        alt: true,
        ..Self::NONE
    };
    pub const SHIFT: Self = Self {
        shift: true,
        ..Self::NONE
    };
}

/// One documented key binding.
pub struct Shortcut {
    pub scope: ShortcutScope,
    pub modifiers: Modifiers,
    /// Logical key names accepted (ASCII case-insensitive).
    pub keys: &'static [&'static str],
    /// Human-readable chord, e.g. `Alt+1`.
    pub label: &'static str,
    pub description: &'static str,
    /// The focused control gets first refusal (arrow keys on a slider, space on a button).
    pub yields_to_focus: bool,
    /// Produces the bound action. `None` rows (Esc, Delete) need live state and are handled by the shell.
    pub action: Option<fn() -> AppAction>,
}

const fn bind(
    scope: ShortcutScope,
    modifiers: Modifiers,
    keys: &'static [&'static str],
    label: &'static str,
    description: &'static str,
    action: fn() -> AppAction,
) -> Shortcut {
    Shortcut {
        scope,
        modifiers,
        keys,
        label,
        description,
        yields_to_focus: false,
        action: Some(action),
    }
}

const fn transport(
    keys: &'static [&'static str],
    label: &'static str,
    description: &'static str,
    action: fn() -> AppAction,
) -> Shortcut {
    Shortcut {
        scope: ShortcutScope::Playback,
        modifiers: Modifiers::NONE,
        keys,
        label,
        description,
        yields_to_focus: true,
        action: Some(action),
    }
}

const fn shell_handled(
    scope: ShortcutScope,
    keys: &'static [&'static str],
    label: &'static str,
    description: &'static str,
) -> Shortcut {
    Shortcut {
        scope,
        modifiers: Modifiers::NONE,
        keys,
        label,
        description,
        yields_to_focus: false,
        action: None,
    }
}

use Modifiers as M;
use ShortcutScope::{Downloads, Global, Playback};

/// Every shortcut the desktop client binds. `Alt+1..5` follow the sidebar order.
pub const SHORTCUTS: &[Shortcut] = &[
    bind(Global, M::ALT, &["1"], "Alt+1", "首页", || {
        AppAction::Shell(ShellAction::Navigate(Route::Tracking))
    }),
    bind(Global, M::ALT, &["2"], "Alt+2", "放送日历", || {
        AppAction::Shell(ShellAction::Navigate(Route::Schedule))
    }),
    bind(Global, M::ALT, &["3"], "Alt+3", "找番", || {
        AppAction::Shell(ShellAction::Navigate(Route::Discover))
    }),
    bind(Global, M::ALT, &["4"], "Alt+4", "媒体库", || {
        AppAction::Shell(ShellAction::Navigate(Route::Library))
    }),
    bind(Global, M::ALT, &["5"], "Alt+5", "设置", || {
        AppAction::Shell(ShellAction::Navigate(Route::Settings))
    }),
    bind(Global, M::ALT, &["ArrowLeft"], "Alt+←", "后退", || {
        AppAction::Shell(ShellAction::GoBack)
    }),
    bind(Global, M::ALT, &["ArrowRight"], "Alt+→", "前进", || {
        AppAction::Shell(ShellAction::GoForward)
    }),
    bind(
        Global,
        M::CTRL,
        &["k"],
        "Ctrl+K",
        "搜索番剧与命令",
        || AppAction::Shell(ShellAction::ToggleCommandPalette),
    ),
    bind(
        Global,
        M::CTRL,
        &["n"],
        "Ctrl+N",
        "新建下载任务",
        || AppAction::Download(DownloadAction::OpenNewDownloadDialog(None)),
    ),
    bind(Global, M::CTRL, &["t"], "Ctrl+T", "切换主题", || {
        AppAction::Settings(SettingsAction::CycleTheme)
    }),
    bind(Global, M::CTRL, &[","], "Ctrl+,", "打开设置", || {
        AppAction::Shell(ShellAction::Navigate(Route::Settings))
    }),
    shell_handled(Global, &["Escape"], "Esc", "关闭弹窗、面板或退出全屏"),
    transport(&[" ", "Space"], "空格", "播放 / 暂停", || {
        AppAction::Playback(PlaybackAction::TogglePlayback)
    }),
    transport(&["ArrowLeft"], "←", "后退 5 秒", || {
        AppAction::Playback(PlaybackAction::SeekRelative(-5.0))
    }),
    transport(&["ArrowRight"], "→", "前进 5 秒", || {
        AppAction::Playback(PlaybackAction::SeekRelative(5.0))
    }),
    transport(&["ArrowUp"], "↑", "提高音量", || {
        AppAction::Playback(PlaybackAction::AdjustVolume(0.05))
    }),
    transport(&["ArrowDown"], "↓", "降低音量", || {
        AppAction::Playback(PlaybackAction::AdjustVolume(-0.05))
    }),
    bind(Playback, M::NONE, &["m"], "M", "静音", || {
        AppAction::Playback(PlaybackAction::ToggleMute)
    }),
    bind(Playback, M::NONE, &["n"], "N", "下一话", || {
        AppAction::Playback(PlaybackAction::PlayNextEpisode)
    }),
    bind(Playback, M::SHIFT, &["n"], "Shift+N", "上一话", || {
        AppAction::Playback(PlaybackAction::PlayPreviousEpisode)
    }),
    bind(
        Playback,
        M::NONE,
        &["k"],
        "K",
        "跳过片头 / 片尾",
        || AppAction::Playback(PlaybackAction::SkipOpEd),
    ),
    bind(Playback, M::NONE, &["["], "[", "减慢播放", || {
        AppAction::Playback(PlaybackAction::CyclePlaybackSpeed(-1))
    }),
    bind(Playback, M::NONE, &["]"], "]", "加快播放", || {
        AppAction::Playback(PlaybackAction::CyclePlaybackSpeed(1))
    }),
    bind(
        Playback,
        M::NONE,
        &["Backspace"],
        "Backspace",
        "恢复 1.0x 倍速",
        || AppAction::Playback(PlaybackAction::SetPlaybackSpeed(1.0)),
    ),
    bind(Playback, M::NONE, &["s"], "S", "切换字幕轨", || {
        AppAction::Playback(PlaybackAction::CycleSubtitleTrack)
    }),
    bind(Playback, M::NONE, &["a"], "A", "切换音轨", || {
        AppAction::Playback(PlaybackAction::CycleAudioTrack)
    }),
    bind(Playback, M::NONE, &["d"], "D", "开关弹幕", || {
        AppAction::Danmaku(DanmakuAction::ToggleDanmaku)
    }),
    bind(Playback, M::NONE, &["r"], "R", "切换画面比例", || {
        AppAction::Playback(PlaybackAction::CycleAspectRatio)
    }),
    bind(Playback, M::SHIFT, &["s"], "Shift+S", "截图", || {
        AppAction::Playback(PlaybackAction::TakeScreenshot)
    }),
    bind(Playback, M::NONE, &["f"], "F", "显示器全屏", || {
        AppAction::Playback(PlaybackAction::ToggleMonitorFullscreen)
    }),
    bind(
        Playback,
        M::NONE,
        &["t", "w"],
        "T / W",
        "页面全屏",
        || AppAction::Playback(PlaybackAction::TogglePageFullscreen),
    ),
    bind(Playback, M::NONE, &["p"], "P", "画中画", || {
        AppAction::Playback(PlaybackAction::TogglePip)
    }),
    shell_handled(Downloads, &["Delete"], "Delete", "删除选中的任务"),
];

/// Resolves a key press on `route` to its shortcut row, or `None` when unbound.
#[must_use]
pub fn resolve(route: Route, modifiers: Modifiers, key: &str) -> Option<&'static Shortcut> {
    SHORTCUTS.iter().find(|row| {
        row.modifiers == modifiers
            && row.scope.applies_to(route)
            && row.keys.iter().any(|k| k.eq_ignore_ascii_case(key))
    })
}

/// Display label of the first shortcut producing `action`, used by the command palette.
#[must_use]
pub fn label_for(action: &AppAction) -> Option<&'static str> {
    SHORTCUTS
        .iter()
        .find(|row| row.action.is_some_and(|make| make() == *action))
        .map(|row| row.label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_are_unambiguous_within_every_scope() {
        for (i, a) in SHORTCUTS.iter().enumerate() {
            for b in &SHORTCUTS[i + 1..] {
                let overlaps = a.scope == b.scope
                    || a.scope == ShortcutScope::Global
                    || b.scope == ShortcutScope::Global;
                let same_key = a
                    .keys
                    .iter()
                    .any(|k| b.keys.iter().any(|o| o.eq_ignore_ascii_case(k)));
                assert!(
                    !(overlaps && a.modifiers == b.modifiers && same_key),
                    "{} and {} are bound twice",
                    a.label,
                    b.label
                );
            }
        }
    }

    #[test]
    fn playback_keys_only_resolve_on_the_watch_route() {
        assert!(resolve(Route::Tracking, Modifiers::NONE, "n").is_none());
        let hit = resolve(Route::Watch(1), Modifiers::NONE, "N").expect("next episode");
        assert_eq!(
            hit.action.map(|f| f()),
            Some(AppAction::Playback(PlaybackAction::PlayNextEpisode))
        );
        assert!(resolve(Route::Watch(1), Modifiers::CTRL, "k").is_some());
    }

    #[test]
    fn palette_labels_match_real_bindings() {
        let app = crate::state::AninekoApp::default();
        let entries = app.search_commands("");
        let shortcut = |id: &str| entries.iter().find(|e| e.id == id).and_then(|e| e.shortcut);
        assert_eq!(shortcut("route:schedule"), Some("Alt+2"));
        assert_eq!(shortcut("route:discover"), Some("Alt+3"));
        assert_eq!(shortcut("route:library"), Some("Alt+4"));
        assert_eq!(shortcut("route:cache"), None);
        for entry in entries.iter().filter(|e| e.shortcut.is_some()) {
            assert!(
                SHORTCUTS.iter().any(|s| Some(s.label) == entry.shortcut),
                "{} advertises an unbound shortcut",
                entry.id
            );
        }
    }
}
