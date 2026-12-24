# Anineko NanaDesign v4 Design Specification

Anineko combines **NanaUI**'s native semantic token system, crisp geometry, and built-in controls with **Seanime**'s atmospheric full-bleed anime proportions across all 8 desktop views.

## 1. Frameless Window Shell & Navigation Rail

- **Full-Bleed Workspace (`y = 0`)**: The left navigation rail (`SidebarFrame`) and right main stage start directly at `y = 0` with a crisp `1px` `SemanticColorRole::BorderSoft` right divider on `sidebar_slot`.
- **Floating `AppTitleBar`**: A transparent `36px` `AppTitleBar` (`transparent(true)`, `controls_capsule(false)`) floats in an `Absolute` overlay over the top of the right stage:
  - `.over_media(true)` ONLY for `Detail` and `Watch` (`shell::is_over_media_route`), the two routes that place dark media behind the titlebar.
  - `.over_media(false)` everywhere else; those views reserve top clearance via `views::titlebar_clearance()` (`36px`).
  - Top-leading titlebar controls render browser-style Back (`BACK_ICON`) / Forward (`FORWARD_ICON`) buttons (`disabled` when history stack is empty), switching to compact translucent dark-scrim pills when `.over_media(true)`; `Detail` and `Watch` also show the active anime title.
- **Five destinations**: 首页, 放送日历, 找番, 媒体库, 设置 (`Alt+1`–`Alt+5`). Downloads and auto-follow rules are tabs of 媒体库 (`capsule::library_hub_tabs`), so `Route::Cache` keeps the 媒体库 entry active and carries its badge.
- **Collapsible Left `SidebarFrame` (`56px` / `180px`)**: Built with NanaUI `SidebarFrame` + `SidebarRow` (`ControlSize::Small`) in both collapsed rail (`56px`) and expanded (`180px`) modes:
  - Collapsed rail highlights the active route with `Selected` surface, `AccentOnSoft` glyph ink, and a `3×16px` `Accent` left indicator pill; active download count badge uses calm `Accent` (`Danger` only when `failed_dl_count > 0`).
  - Expanded rail places a `Divider::horizontal()` above `搜索 · Ctrl+K` (`CommandPalette`), uses `USER_ICON` + `SidebarRowState::Idle` for the Bangumi account trigger, and includes Light/Dark toggle, collapse toggle, and `设置`.

## 2. Semantic Palette, Typography & Layout Invariants

- **Obsidian Dark (`#09090B`) & Editorial Zinc Light (`#FAFAFB`)**: Defined in `crates/anineko-desktop/src/theme.rs` with WCAG AA verified pairs (`palettes_satisfy_wcag_aa_and_nanaui_hierarchy_in_both_modes`).
- **Primary Brand CTA Discipline**: `ButtonKind::Primary` renders `AccentText` on `Accent` (`#2563EB` Light / `#38BDF8` Dark), reserved strictly for **1 Primary CTA per screen**; secondary row/toolbar/panel actions use `ButtonKind::Subtle`, `ButtonKind::Ghost`, or `ButtonKind::Selected`.
- **Shared Page Header & Legends**: Non-Hero pages use `design::page_header(title, badge, trailing)` (`Title` heading + optional pill + `SegmentedControl`/controls) below `titlebar_clearance()`. Multi-state status legends (`Detail`/`Watch` Episode Grid, `Cache` Piece Map) use compact `8px` `design::legend_dot_item(color, label)` indicators instead of noisy badge walls.
- **Surface Cards**: `capsule::surface_card` renders borderless `CardKind::Surface`; `capsule::framed_surface_card` adds a hairline `BorderSoft` frame only for structured tables and inspectors (`Cache` table & bottom inspector).
- **Theme-Adaptive Media Contrast**: Hero banners, `Detail`, and media tiles use layered `css!` scrims (`hero_top_scrim()`, `hero_left_scrim()`, `hero_bottom_fade()`, `poster_bottom_scrim()`). Non-artwork fallback surfaces never paint fixed white `OnMedia` text or dark bottom scrims.

## 3. Spacing & Grouping

`crates/anineko-desktop/src/layout.rs` owns every margin and gap; views, panels and dialogs compose its blocks instead of choosing numbers. Three rules:

1. **Grouping reads from whitespace.** The distance between two groups is at least twice the distance inside them.
2. **Each distance has one owner.** Siblings are spaced by their parent's gap, never by a padding or margin of their own as well.
3. **No box in a box.** A card holds plain rows (`list_card` + `list_row`, `plain_row`); a soft block holds neither a card nor another soft block. Hairlines separate a fixed area from a scrolling one, or table rows, not groups.

| Relation | Distance | Block |
| --- | --- | --- |
| Icon tools in one cluster; name ↔ description | 2 | `cluster(IconTools)`, `column(Copy)` |
| Chips, mixed trailing items, list rows | 4 | `wrap_row(Cluster)`, `LIST_GAP` |
| Buttons in one row; caption ↔ poster; group title ↔ rows | 6 | `buttons()`, `panel_group` |
| Label ↔ control | 8 | `filter_row`, `labelled_row` |
| Section title ↔ content; header rows; groups inside a card | 12 | `section`, `page`, `TITLE_GAP` |
| Grid cells; groups in a panel; fields in a dialog | 16 | `GRID_GAP`, `dialog_body` |
| Page sides and bottom; section ↔ section | 24 | `PAGE_INSET`, `SECTION_GAP` |
| Card padding | 16 | `CARD_INSET`, dialog recipe |
| Soft block padding | 12 × 10 | `soft_block`, `info_block` |

- **Pages**: `titlebar_clearance` → fixed header → body. Titles, toolbars and content share one left and one right edge on every non-Hero page; only the body scrolls.
- **Dialogs**: the theme's `DialogRecipe` owns the header, body and footer insets and the footer hairline; `dialog_footer` is only the row of `Medium` actions, with cancel before confirm. Fields use `field`, `field_with_hint` or `field_checked`, never a loose label above an input.
- **Player overlays**: everything drawn over the picture keeps `STAGE_INSET` (`12`) from its edges.
- **Settings**: segmented controls with three or more options take their own line under the label; every other control sits in one right-hand column.
- A size that is neither a gap nor a token is a named constant next to its use.

## 4. Texture Loading & Portrait Backdrop Blur

- `BannerImageLoader` (`cover_loader.rs`) resolves horizontal AniList `bannerImage` URLs over the configured HTTP proxy with `banner_cache/` disk persistence and 7-day `.miss` negative caching (strictly disabled under `--offline`).
- `textures::render_atmospheric_backdrop` produces a crisp `960×540` upper-biased crop when a wide banner loads (`src_aspect >= 1.2`), and applies a 2-pass separable box blur (`radius = 12`, `0.78` exposure) when falling back to a portrait poster (`src_aspect < 1.2`) so stretched poster bands do not distract behind Hero typography.
- `shell::collect_visible_texture_plan` + `textures::ensure_visible_textures` bind shared `HostTexture` placeholders for all visible subjects across `Tracking`, `Discover` (`Featured`/`Seasonal`/`Index`), `Schedule` (`DailyGrid`), `Detail`, and `Watch` while capping concurrent HTTP cover enqueues per plan at `48`.

## 5. Responsive Layouts Across All 8 Views

- **`Tracking` (首页)**: `page_header` with a one-line day summary; `快速上手` strip until dismissed; one full-width `接着看` recommendation (`views/home_focus.rs`, the only `Primary` CTA), then the `本周更新` strip (`update_cols`), which excludes the recommended item; poster wall tiles carry a play button only when an episode is `可以看`. There is no carousel here — that belongs to `Discover`.
- **`Schedule` (放送日历)**: Unified `page_header` with today pill + `全部放送 | 仅看在追` + `按日卡片 | 7日简表` switchers. Default `DailyGrid` renders 7-day selector tabs + responsive `2:3` poster grid; optional `WeeklyCompact` renders 7 theme-adaptive `surface_card` columns with zero stretched backdrop images.
- **`Discover` (找番)**: Fixed `page_header` + `精选推荐 | 按季度 | 分类索引` tabs pinned above the `ScrollView` (zero vertical tab jump); rounded `340px` Spotlight Hero (`full_bleed = false`) on `精选推荐`; inline search removed in favor of global `Ctrl+K`.
- **`Detail` (番剧详情)**: Full-bleed `320px` Hero (`more_menu` via `media_secondary_trigger_style()`, clickable `☆ 评分 / 短评` shortcut pill) followed immediately by `选集 | 片源 | 简介与评价` (`WatchSideTab::Info`); episode cards replace repeated poster thumbnails with crisp `54×48` status-tinted episode number tiles; `保存评价` uses `secondary_button`.
- **`Watch` (播放舞台)**: `Normal` stage clears the titlebar by `6px` (`12px` radius) so the `16:9` stage clears the `36px` titlebar even at `1280×720`; top-left HUD deduplicates title to episode heading; bottom trailing bar consolidates `音轨/字幕` + `画质增强` into a single scrollable `播放设置` popover (`ButtonKind::Selected` audio tracks, conditional Anime4K/VSR pills, subtitle delay/size steppers, aspect-ratio pills); `片源` shows the current source with `换一个`; the ranked list, filters and scores are under `高级`.
- **`Cache` (媒体库 · 下载任务 / 自动追新)**: One toolbar row (filters, search, `新建任务`, `⋯` for bulk actions). Seven columns; protocol, upload and peers live in the inspector, which opens from the task menu. Tasks are grouped `需要处理 | 正在下载 | 排队与暂停 | 已完成`. Row actions are play, pause/resume and `⋯`; a row opens the anime, and `⋯ → 技术详情` opens the inspector.
- **`Library` (媒体库 · 本地番剧)**: Shares title and hub tabs with `Cache` at the same offset (KPI + actions on Row 1; filter tabs + search + dismissible directory `Chip`s + sort tabs on Row 2). Poster tiles scope `title_hit` strictly to the left caption column alongside a trailing `DOTS_ICON` `ActionMenu`, and omit `poster_bottom_scrim` on fallback non-cover tiles.
- **`Settings` (应用设置)**: Left category rail built with left-aligned `SidebarRow` + Tabler icons; `Select` dropdowns constrained to `220px` for `1024px` narrow viewports; progressive disclosure hides irrelevant threshold/Anime4K/VSR sub-rows; per-source actions consolidated into `DOTS_ICON` `ActionMenu`; secondary button when runtime is already available. Data-driven groups (bandwidth, danmaku service, shortcuts) live in `views/settings_groups.rs`; the shortcut page renders `keymap::SHORTCUTS`.
- **Dialogs**: `home_layout` adds leading `GRIP_ICON`; `bangumi` adds `"打开 Bangumi 开发者平台"` link under OAuth2; `rss` & `source` show inline `Danger` validation hints; secondary actions on `local_episodes` / `bangumi_bind` rows and preset imports.

## 6. Automated & Visual Verification

Verified via `cargo fmt --all -- --check`, `cargo clippy` (`--workspace --all-targets` & `--features visual-capture`, `-D warnings`), `cargo test --workspace`, and offline + online `--visual-capture` suites enforcing accessibility tree integrity, Watch `Normal` stage `y >= 34.0` clearance (`1280×720` and `1440×900`), interactive element right-edge viewport bounds (including `1024×720` narrow scenarios), and pixel diff hover assertions.
