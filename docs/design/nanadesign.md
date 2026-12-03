# NanaDesign 规范（Anineko Desktop）

NanaDesign 是 Anineko 面向年轻动漫用户的桌面设计语言：**严格基于 NanaUI 主题配方、组合规范（`look.md` / `composition.md` / `workspace.md`）与 Windows Fluent 2 系统材质构建，兼顾清晰的层次对比度与轻巧的胶囊触感**。

---

## 1. 核心原则

1. **克制底座，聚焦作品**：窗口背景、主工作区和通用列表保持低饱和中性底色；主工作区在所有窗口材质下始终采用 **100% 不透明 `SemanticColorRole::Background`**，彻底杜绝桌面壁纸透底破坏对比度，确保番剧海报与视频画面成为视觉主角。
2. **标准组件与主题配方优先**：界面优先使用 NanaUI 官方组件与语义角色（`Card`、`SegmentedControl`、`Chip`、`SidebarFrame`/`SidebarRow`、`ListItem`、`EmptyState`、`callout`、`Toolbar`、`StatusBar`、`heading_row`、`group_row_on_line`），并通过 `ThemeDefinition` 与 `ShapeRecipe` 统一注入 Anineko 的圆角、配色与间距刻度，不在页面代码内散落裸色值与手动描边盒子。
3. **内容层级不套娃（Flat-Inside-Card）**：顶层 `Card`（`CardKind::Surface`、`ElevationRole::Surface`）通过清晰的表面阶梯与阴影与底板拉开层次，卡片内部以 `Stack` + `SpacingStep`/`SpacingRole` 留白或单层 `Subtle` 行组织信息，禁止 Card 套 Card 或冗余内边框。
4. **语言与排版**：Shell 初始化强制设置 `LanguageTag::new("zh-CN")`，保证 CJK 标点与中文度量规则一致；标题区采用官方 `heading_row`，严禁手工装饰性下划线。

---

## 2. 色彩系统与线性光对比度约束

主色调为**清澈晴空蓝**，辅以薄荷绿 / 蜂蜜金 / 樱花粉语义点缀色；表面阶梯按 `Background` → `Surface` → `Raised` 递进，`Subtle` 作为柔和内嵌行底色：

| 语义角色 | Light Mode | Dark Mode | 用途 |
| :--- | :--- | :--- | :--- |
| `Background` | `#F1F4F8` | `#111318` | 主工作区（`primary_workspace`）100% 不透明中性底板 |
| `Surface` | `#FFFFFF` | `#1D2129` | 顶层内容卡片（`Card`）、表单控件、浮层底面 |
| `Raised` | `#FFFFFF` | `#242933` | 深色模式下卡片内部浮起面，亮色下与 `Surface` 同层 |
| `Subtle` / `Header` | `#EAEEF4` / `#ECF1F7` | `#171A21` / `#14171D` | 次级内嵌行底色、标题栏/侧边栏固态回退底色 |
| `Border` / `BorderSoft` | `#BAC4D2` / `#D6DDE7` | `#424A59` / `#2E3440` | 标准分隔线与高对比轮廓微调 |
| `Text` / `Muted` / `Faint` | `#161F2D` / `#546071` / `#707C8D` | `#EDF1F7` / `#A3AEBE` / `#7A8698` | 正文、次要描述、辅助提示文字 |
| `Accent` / `AccentStrong` | `#0969C6` / `#0656A8` | `#74BCFF` / `#98D0FF` | 主操作按钮、激活指示条、核心进度徽章 |
| `AccentOnSoft` | `#074B91` | `#B8DFFF` | 选中态胶囊/分段条/导航标签上的高可读文字 |
| `Selected` | `#DAEDFF` | `#1E3854` | 选中胶囊、激活列表项的轻柔冰蓝底色 |
| `Success`（薄荷绿） | `#087A57` | `#58E0B6` | 缓存完成、健康度、同步成功 |
| `Warning`（蜂蜜金） | `#985C00` | `#FCCE56` | 评分星标、警告、可更新提示 |
| `Danger`（樱花粉红） | `#C4244D` | `#FC9CB4` | 危险确认与异常状态 |

### 强制守护约束（`theme::tests` 线性光单测校验）

- **WCAG AA 文本对比度**：在 NanaUI 的 **线性光混合规则** 下，`Text`、`Muted`、`Accent`、`AccentOnSoft`、`Success`、`Warning`、`Danger` 相对于 `Background`、`Surface`、`Subtle`、`Selected` 以及 `0.10` 透明语义微章背景（`SemanticColorMix::alpha(role, 0.10)`）均满足 **`>= 4.5:1`**；`Faint` 相对于 `Background` 与 `Surface` 满足 **`>= 3.5:1`**。
- **NanaUI 官方文字层级比率**：结合 `OpacityTokens::for_appearance(mode).secondary_text`，列表与分组控件上的次要说明（`detail`）与主标题（`label`）在 `Surface`、`Hover`、`Selected` 上同时满足 **`detail >= 4.5:1`** 与 **`label >= detail * 1.5`**。
- **WCAG 2.4.11 焦点指示**：`FocusSurface` 相对于 `Background` 对比度 **`>= 3.0:1`**，且 `FocusText` 相对于 `FocusSurface` **`>= 4.5:1`**。
- **禁止页面内硬编码非媒体 `paint_rgba`**：非视频/海报覆盖层统一走语义角色或 `SemanticColorMix::alpha(...)`；海报评分胶囊与播放器 HUD 半透明黑纱集中收敛于 `design::{apply_media_scrim_style, apply_cinema_canvas_style, apply_media_emerald_badge_style}`，文本统一使用 `SemanticColorRole::OnMedia`。

---

## 3. 曲率、ShapeRecipe 与空间刻度

通过 `ThemeDefinition` 注入软超椭圆 **`CornerShape::Superellipse(1.35)`** 与 `ShapeRecipe`（`crates/anineko-desktop/src/theme.rs`）：

| 层级 | 像素值 | 应用范围 |
| :--- | :--- | :--- |
| `Xs` | `3px` | 迷你角标 |
| `Sm` | `7px` | 列表小型缩略图、紧凑按钮、滚动条滑块 |
| `Md` | `11px` | 侧边栏导航项、搜索框、输入框、选择器、`ListItem`（`SHAPE.list_item = Md`）、内嵌行 `subtle_row` |
| `Lg` | `14px` | 番剧海报框、主工作区左上衔接圆角、`Card`（`surface_card`）、`16:9` 视频舞台 |
| `Xl` | `18px` | 对话框（`Dialog`）、Toast 通知气泡 |
| `Xxl` | `22px` | 大型浮层/展示面板 |
| `Full` | 胶囊 / 正圆 | 按钮、图标按钮、筛选 `Chip`、分段控制（`SHAPE.segmented = Full`）、`Tab` 胶囊（`SHAPE.tab = Full`）、徽章、状态点 |

- **间距刻度**：视图内外边距与组件间距优先使用 `SpacingStep`（`Xxs`/`Xs`/`Sm`/`Md`/`Lg`/`Xl`/`Page`）与 `SpacingRole`（`Attach`/`Group`/`GroupInPage`/`Buttons`），确保同组贴紧、组间拉开、多按钮工具条通过 `FlexWrap::Wrap` 在窄屏下自动换行不挤压。

---

## 4. 窗口材质与空间层次（Windows 11 DX12）

- **Surface 首选**：`main.rs` 使用 `WindowSurfacePreference::Auto`，确保 NanaUI 在 Windows 11 上优先启用 DX12 DirectComposition 原生 Mica（支持切换 Acrylic / Solid）。
- **L 形半透明 Chrome（`root_shell` titlebar + 180px 侧边栏）**：
  - `Mica`：Light 为极浅天青薄纱（`rgba(180, 218, 250, 0.08)`），Dark 为微透冰蓝薄纱（`rgba(116, 188, 255, 0.04)`），由系统桌面 Mica 决定底色质感。
  - `Acrylic`：轻度冰雾半透明玻璃（Light `rgba(224, 240, 253, 0.28)` / Dark `rgba(22, 30, 42, 0.24)`）。
  - `Solid`：退回不透明 `Header` 底色。
- **主工作区（`primary_workspace`）**：
  - 始终保持 **`100%` 不透明 `SemanticColorRole::Background`**；常规窗口下保留左上 `Lg` (`14px`) 圆角与顶/左 `1px BorderSoft` 细线；全屏/画中画时去掉圆角与边框。

---

## 5. 官方组件映射与页面规范

- **导航栏（`capsule.rs`）**：使用 `SidebarFrame` + `SidebarRow` + `SidebarRowIcon`（`180px` 宽，底部细线 + `设置`），通过 `SidebarRowState::Active` / `Idle` 表达当前路由，取消非激活导航项悬停缩放抖动。
- **分段栏与筛选标签**：`capsule_tab_bar` / `capsule_tab_bar_fill` 与 `episode_mode_switcher` 均由 NanaUI `SegmentedControl` + `SegmentedOption` 驱动；筛选条 `filter_pill` 由可高亮、可关闭的 `Chip`（支持 `ChipDismissed`）实现并自动换行。
- **消息横幅与空状态**：仅关键运行报错与上下文内联异常（如 Watch 源加载告警、Cache 引擎状态错误）使用 `callout(icon, StatusTone, ...)`；登录后本地追番记录合并确认改用模态 `Dialog`，不占用主页面顶部空间；所有页面空数据状态统一使用 `empty_state(...)`（支持图标、描述与动作按钮，可在追番空态附带次级「登录 Bangumi」按钮）。
- **播放与列表**：追番/发现/本地库采用 `surface_card`；主列表页（「我的追番」「找番」「本地库」）顶栏筛选条下方**直接呈现主内容网格/列表**，禁止在顶栏下常驻整排登录引导横幅或重复的「继续观看」次级货架（断点续播统一收口于「观看历史」Tab 与追番条目本身，登录入口复用右上角标题栏与空态页）；缓存页顶/底栏采用 `Toolbar` + `StatusBar`，Inspector 内部信息扁平直接铺在卡片面；设置页每个 `settings_group` 内子项包裹于 `group_row_on_line(...)`，路径摘要启用 `.hint_is_path(true)`，多按钮导入行采用 `.stacked(true)` + `FlexWrap::Wrap`；观看页分集列表采用 `ListItem`（`.selected(active)` + 语义图标 + 尾部打卡/缓存图标）。

---

## 6. 微物理动效与视觉红线（Guardrails）

- **`NANA_SETTLE`**：`Easing::CubicBezier([0.22, 1.3, 0.36, 1.0])`（仅用于海报悬停 `1.03×` GPU 抬升与 Dialog / Toast 入场回弹；侧边栏与筛选胶囊不再做缩放抖动）。
1. **严禁海报封面蓝色悬浮遮罩**：`poster_hit_button` 与 `poster_title_hit_button` 的 `hovered.background_mix` 必须保持 `None`（由 `shell.rs` 单测强制校验），悬停反馈仅允许 `1.5px` 亮边描边与 GPU `1.03×` 微放大。
2. **海报角标防遮挡与视频比例锁定**：评分与集数角标设置 `PointerEventsSpec::None`；观看页播放器舞台锁定 `16:9` + `ContentFit::Contain` 并支持无重载（zero-remount）原位更新播放状态与进度。
