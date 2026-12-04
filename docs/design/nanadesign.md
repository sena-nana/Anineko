# NanaDesign v2 — Obsidian Cinema × Halo Capsule Visual Language

> Anineko Desktop visual design system & NanaUI token mapping, iterated referencing Seanime (`https://seanime.app`) while retaining NanaDesign continuous-curvature capsule geometry, Anineko restrained sky-blue identity (`#74BCFF` / `#98D0FF`), and Windows 11 native desktop transparency.

---

## 1. Core Principles

1. **Obsidian Cinema Canvas & Flat Borders**
   - Dark mode adopts Seanime's deep zinc obsidian scale (`#09090B` canvas, `#111114` flat bordered card surface, `#18181C` raised controls) with crisp `1px` `BorderSoft` outlines (`#202026`).
   - Light mode adopts matching **Editorial Zinc Light** (`#FAFAFB` canvas, `#FFFFFF` elevated cards, `#F4F4F6` subtle rows, `#E4E4EA` crisp hairlines).
   - High-contrast active selection pills follow Seanime: `#FAFAFA` pill + `#09090B` ink in Dark mode; `#18181B` pill + `#FAFAFA` ink in Light mode (`SemanticColorRole::Highlight` / `HighlightText`).
2. **Restrained Brand Accent & Semantic Discipline**
   - Retained Anineko sky-blue accent (`#74BCFF` in Dark, `#0969C6` in Light) reserved strictly for primary Play / Sync CTAs, buffering/progress indicators, today's schedule focus, and active playback state.
   - WCAG AA (`>= 4.5:1` text/label on Surface, Subtle, Card, Selection, Header, and `>= 1.5x` hierarchy between Label & Detail) is verified by `theme::tests::palettes_satisfy_wcag_aa_and_nanaui_hierarchy_in_both_modes`.
3. **Continuous Geometry & Protective Guardrails**
   - `CurveStyle::Superellipse(1.35)` across cards, posters, thumbnails, and dialogs; `DEFAULT_RADIUS_LG = 14.0`; `RadiusTier::Full` capsules via `ShapeRecipe` on buttons, icon buttons, tags, segmented controls, tabs, and badges.
   - Poster hit guardrail (`poster_hit_button`): `hovered.background == None` and `hovered.background_mix == None`, surfacing only a crisp `Accent` rim border on hover/focus so cover art is never veiled by solid blue masks.
   - Zero ad-hoc `paint_rgba` on non-media UI surfaces; all non-media UI chrome uses `SemanticColorRole` tokens (`apply_media_scrim_style` / `apply_badge_dark_scrim_style` / `apply_hero_scrim_style` / `apply_media_poster_border_style` / `apply_media_progress_track_style` are scoped strictly to media overlays).
4. **Windows 11 Material Chrome**
   - Supports `WindowMaterialPreference::{Mica, Acrylic, Solid}` (default `Mica` on Windows 11 with transparent `Header` + `AppTitleBar(controls_capsule = false)`).

---

## 2. Token Palette Summary

| Token Role | Obsidian Dark (`#09090B`) | Editorial Zinc Light (`#FAFAFB`) | Usage |
| :--- | :--- | :--- | :--- |
| `Background` | `#09090B` | `#FAFAFB` | Main workspace viewport canvas |
| `Surface` | `#111114` | `#FFFFFF` | Cards, group containers, inputs |
| `Subtle` | `#141418` | `#F4F4F6` | Nested rows, secondary pills, KPI strips |
| `BorderSoft` | `#202026` | `#E4E4EA` | Default `1px` hairline card/separator stroke |
| `Highlight` / `HighlightText` | `#FAFAFA` / `#09090B` | `#18181B` / `#FAFAFA` | Active capsule tabs, filter pills, Primary CTA |
| `Selected` / `SelectedHover` | `#1D2736` / `#253245` | `#E6EFFA` / `#D7E7FA` | Selected table/list rows, connected account pill |
| `Accent` / `AccentOnSoft` | `#74BCFF` / `#B8DFFF` | `#0969C6` / `#074B91` | Progress fills, focus rings, sky-blue emphasis |
| `Danger` | `#FB7B7B` (badge `Surface`) | `#C81E3A` (badge `Surface`) | Unwatched/download count pill, destructive confirm |

---

## 3. Window Chrome & Navigation (`shell.rs` + `capsule.rs`)

- **Top Titlebar (`44px` band wrapping `AppTitleBar`)**:
  - Left: Brand emblem + `"Anineko"` wordmark on primary routes; `← 返回` capsule pill + anime title on `Route::Detail` and `Route::Watch`.
  - Center: Streamlined `340px` search & command trigger pill (`搜索番剧或指令…  Ctrl+K`) opening `CommandPalette` (replacing the wide persistent text field).
  - Right: Bangumi account status pill + Dark/Light toggle button + native OS window buttons.
- **Collapsible Left Sidebar (`AppSettings::sidebar_expanded`)**:
  - **Default Collapsed Rail (`60px`)**: Compact icon buttons with unread/active badges (watching/schedule badge, active downloads badge) and an expand toggle (`SIDEBAR_EXPAND_ICON`).
  - **Expanded Mode (`180px`)**: Official NanaUI `SidebarFrame` + `SidebarRow` across `首页` / `新番周历` / `发现找番` / `本地库` / `下载缓存` / `系统设置` plus a collapse toggle (`SIDEBAR_COLLAPSE_ICON`).

---

## 4. Information Architecture & Page Surfaces

1. **Modular Home Dashboard (`Route::Tracking`) + `HomeLayoutDialog`**:
   - Driven by ordered `AppSettings::home_sections` (`HomeSectionConfig { kind, visible }`) configurable via `首页布局` (`HomeLayoutDialog` with ↑/↓ reordering, visibility switches, and `恢复默认`):
     - `Hero`: Top spotlight carousel with blurred atmospheric backdrop (`backdrop:{id}`), synopsis, episode progress, Watch/Detail CTAs, Bangumi sync & layout triggers.
     - `ContinueWatching`: 4-column `16:9` blurred resume cards (`第 N 话 · 进度条`) launching straight into `Route::Watch`.
     - `TrackingGrid`: Bangumi 5-state pill bar (`想看/在看/看过/搁置/抛弃`), `观看历史` drawer toggle, `海报名墙 / 列表` switcher, and 6-column poster grid.
     - `TodaySchedule`: Horizontal 6-column preview strip of today's broadcast anime with `"完整周历 →"` shortcut.
     - `LocalLibraryQuick`: Optional 6-column quick grid of cached/local matched anime.
2. **6-Column Poster Wall & Local Atmospheric Backdrops (`views/mod.rs` + `textures.rs`)**:
   - `POSTER_GRID_COLS = 6`, `POSTER_GAP_X = 14.0`, `POSTER_GAP_Y = 18.0`, `POSTER_FRAME_HEIGHT = 256.0`.
   - Understated dark scrim corner badges (`rgba(9, 9, 11, 0.78)` + subtle white hairline): bottom-left episode progress (`6/12` / `24 话`), bottom-right `★ score`; tracking crimson pill for unwatched catch-up.
   - Clicking any poster opens `Route::Detail(subject_id)`.
   - Zero-external-network local `backdrop:{subject_id}` (`320×180`) synthesized in `textures.rs` from decoded Bangumi covers (upper-biased 16:9 crop + 2-pass blur + obsidian edge vignette) under dual VRAM LRU budgeting.
3. **Standalone Detail Page (`Route::Detail(SubjectId)`)**:
   - Atmospheric `backdrop:{id}` Hero Header (`280px`), `152×220` overlapping cover, score/rank/metadata pills, primary `"继续观看 / 立即播放"`, Bangumi 5-state collection pills, batch cache / +1 签到 / 转入永久库 / RSS 追更 CTAs, synopsis & clickable genre tags card, plus `选集` (`卡片`/`列表`/`格子`) and `数据源` tabs.
4. **Pure Cinema Stage (`Route::Watch(SubjectId)`)**:
   - Maximized 16:9 stage only (zero permanent bottom metadata or side drawer; `GoBack` returns `Watch -> Detail -> Origin`).
   - Top floating pill displays title, episode, speed & resolution badges; bottom floating transport capsule embeds progress scrubber, play/pause/step, volume, viewport mode (`正常/影院/置顶小窗/全屏`), and floating overlay popovers (`WatchOverlayPanel`: `选集` / `数据源` / `倍速` / `音轨·字幕` / `设置`) pinned cleanly above the control bar.
5. **7-Column Weekly Calendar (`Route::Schedule`)**:
   - Promoted to a top-level sidebar route below Home; `Mon`–`Sun` 7-column grid highlighting `今日` with sky-blue accent border, `"全部放送 / 仅看在追"` filter pill, and compact poster cards opening `Route::Detail`.
6. **Streamlined Discover (`Route::Discover`) & Local Library KPIs (`Route::Library`)**:
   - `Discover` streamlined to 3 tabs (`精选推荐` with Spotlight Hero + 6-col curated shelves, `按季度`, `分类索引`) plus a `"放送日历 →"` button.
   - `Library` adds a 6-column KPI summary strip (`本地动画总数 / 总集数 / 文件大小 / 分辨率统计 / 已关联 Bangumi / 监控目录`), 6-column poster grid, understated `已缓存` dark scrim badge, and click-to-Detail navigation for Bangumi-matched groups.
