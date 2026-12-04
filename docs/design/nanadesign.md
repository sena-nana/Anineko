# Anineko NanaDesign v3 Design Specification

Anineko combines **NanaUI**'s native semantic token system, crisp geometry, and built-in controls with **Seanime**'s atmospheric full-bleed anime proportions across all 8 desktop views.

## 1. Frameless Window Shell & Navigation Rail

- **Full-Bleed Workspace (`y = 0`)**: The left navigation rail (`SidebarFrame`) and right main stage start directly at `y = 0` with no permanent `44px` top header bar cutting off Hero banners.
- **Floating `AppTitleBar`**: A transparent `36px` `AppTitleBar` (`transparent(true)`, `controls_capsule(false)`) floats in an `Absolute` overlay over the top of the right stage:
  - `.over_media(true)` on Hero routes (`Tracking` when the Hero section is visible at top, `Discover::Featured`, `Detail`), switching window control icons (`—`, `□`, `×`) cleanly to `SemanticColorRole::OnMedia` in both Dark and Light themes.
  - `.over_media(false)` on non-Hero routes (`Schedule`, `Discover::Seasonal/Index`, `Library`, `Cache`, `Settings`, `Watch`), which reserve top space via `views::titlebar_clearance()` (`36px`).
  - Only `Detail` and `Watch` populate the leading titlebar slot with a compact `← 返回` button + active anime title.
- **Collapsible Left `SidebarFrame` (`56px` / `180px`)**: Built directly with NanaUI `SidebarFrame` + `SidebarRow` (`ControlSize::Small`) in both collapsed rail (`56px`) and expanded (`180px`) modes:
  - Top: App brand mark (`Anineko` in expanded mode) + 5 primary route tabs (`首页`, `放送日历`, `找番`, `本地库`, `缓存` with live transfer badge) + Search trigger (`搜索 · Ctrl+K` opening `CommandPalette`).
  - Footer: Bangumi account status/sync trigger, Dark/Light appearance toggle, Expand/Collapse rail toggle, and `设置`.

## 2. Semantic Palette, Typography & Shape Tokens

- **Obsidian Dark (`#09090B`) & Editorial Zinc Light (`#FAFAFB`)**: Defined in `crates/anineko-desktop/src/theme.rs` with WCAG AA verified pairs (`palettes_satisfy_wcag_aa_and_nanaui_hierarchy_in_both_modes`).
- **Primary Brand CTA Discipline**: `ButtonKind::Primary` renders `AccentText` on `Accent` (`#2563EB` Light / `#38BDF8` Dark), reserved strictly for **1 Primary CTA per screen**; secondary row/toolbar actions use `ButtonKind::Secondary`, `ButtonKind::Subtle`, or `ButtonKind::Selected`.
- **Steep Editorial Type Scale**: `Display = 34px`, `Title = 24px`, `Heading = 20px`, `Section = 18px`, `CardTitle = 15px`, `Body = 13px`, `Meta = 12px`, `Micro = 11px`.
- **Refined Geometry (`ShapeRecipe`)**: `RadiusTier::Sm` (`6px`) for `button`, `icon_button`, `field`, `select`, `segmented`, `tab`, `menu_row`, `radio_row`, and `tree_row`; `RadiusTier::Md` (`10px`) for `list_item`; `RadiusTier::Lg` (`12px`) for media cards/thumbnails; `RadiusTier::Full` for badges/tags.
- **Surface Cards**: `capsule::surface_card` renders borderless `CardKind::Surface` (`ElevationRole::Surface`); `capsule::framed_surface_card` adds a hairline `BorderSoft` frame only for structured tables and inspectors (`Cache` table & bottom inspector).

## 3. Native NanaUI Controls & Theme-Aware Media Scrims

- **Tabs & Filter Chips**: `capsule::capsule_tab_bar` / `capsule_tab_bar_fill` use NanaUI `SegmentedControl` + `SegmentedOption` (`ControlSize::Small`); `capsule::filter_pill` uses NanaUI `Chip::new(...).selected(...)`; secondary detail actions (`Detail`) consolidate into NanaUI `ActionMenu` + `ActionMenuItem`.
- **Hero Artwork & `css!` Blending**:
  - `BannerImageLoader` (`cover_loader.rs`) resolves horizontal AniList `bannerImage` URLs over the configured HTTP proxy with `banner_cache/` disk persistence and 7-day `.miss` negative caching (strictly disabled under `--offline`).
  - `textures::render_atmospheric_backdrop` produces a crisp `960×540` upper-biased 16:9 crop (`0.84` exposure, zero blur/baked fade) when no separate horizontal banner is loaded.
  - `design.rs` applies layered NanaUI `css!` overlays: `hero_top_scrim()`, `hero_left_scrim()`, `hero_bottom_fade()` (`30%`-height `mask-image: linear-gradient(...)` over `SemanticColorRole::Background` so Hero edges dissolve seamlessly into both `#09090B` Dark and `#FAFAFB` Light), `poster_bottom_scrim()`, and `calendar_artwork_scrim()`.

## 4. Responsive Layouts Across All 8 Views

- **`Tracking` (首页 / 我的追番)**: Full-bleed `400px` Hero at `y = 0` (`show_mini_poster = false`, 1 Primary CTA, carousel dots + `‹`/`›` arrows), 3-column (2/3/4 responsive) `16:9` `aspect_ratio` Continue Watching thumbnails (`2px` bottom `Accent` track, zero permanent play circle/corner pills, 2-line clean captions), and responsive `poster_cols_for_width(content_width)` `2:3` `aspect_ratio` poster walls (`16px × 22px` gaps).
- **`Discover` (找番)**: Full-bleed `380px` Spotlight Hero (`show_mini_poster = true`) fading cleanly into the `SegmentedControl` view switcher, responsive `2:3` poster shelves, `SegmentedControl` quick seasons, and genre `Chip` filters.
- **`Detail` (番剧详情)**: Full-bleed `340px` Hero at `y = 0` with `2:3` poster, `Display` title, metadata row, 5-state collection pills, single `Primary` play CTA + `批量缓存未看集` + `ActionMenu` (`更多操作`), borderless synopsis card, and full-card clickable `2–3` column episode cards.
- **`Schedule` (放送日历)**: Header with today pill + `SegmentedControl` (`全部放送` / `仅看在追`), and a 7-column Seanime-style calendar where days with entries fill with `backdrop` + `calendar_artwork_scrim()` and full-width single-line clickable rows (`Today` marked by an `Accent` pill + `3px` top bar).
- **`Library` (本地库)**: Consolidated single header row merging filter tabs, inline `N 部 · X GiB · M 目录` summary, single `Primary` `+ 添加本地目录`, `重新扫描`, and grid/list switcher; dismissible directory `Chip`s; responsive `2:3` `aspect_ratio` local poster tiles.
- **`Cache`, `Watch`, `Settings`**: `Cache` pairs `titlebar_clearance()` with `framed_surface_card` table/inspector + single `Primary` CTA; `Watch` removes outer stage borders around the `16:9` cinema stage and uses `ButtonKind::Selected`/`Subtle` in overlay panels; `Settings` adds `titlebar_clearance()` above the centered `900px` `SettingsGroup` rail with a single bottom `Primary` save button.

## 5. Theme Hardcoding Audit Baseline

Audited via `g:\NanaUI\scripts\audit-theme-hardcoding.py --check docs/design/theme-hardcoding-baseline.json` (total reduced from `328` to `283` across `crates/anineko-desktop/src`):

- `color_literal`: `78` (`66` palette entries in `theme.rs` + `12` RGBA stops across the 5 `css!` media scrim/fade gradients in `design.rs`)
- `pixel_length`: `154` (down from `206` via `SpacingStep`, `ThemeToken::Space`, `ControlSize`, and `aspect_ratio`)
- `design_number`: `36` (down from `42`)
- `motion`: `14`
