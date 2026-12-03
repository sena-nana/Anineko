# NanaDesign 规范（Anineko Desktop）

NanaDesign 是 Anineko 面向年轻动漫用户的桌面设计语言：**以 Windows Fluent 2 的克制极简与真实系统材质为骨架，融合 Nana 系列灵动柔和的胶囊触感与微弹性动效**。

---

## 1. 核心原则

1. **克制底座，聚焦作品**：窗口背景、工作区和通用列表保持低饱和中性底色，确保彩色番剧封面与视频画面始终是视觉主角。
2. **灵动触感，不过度装饰**：交互入口使用饱满的超椭圆胶囊与柔和的弹性回落（spring settle），同时严禁整页涂蓝或花哨的多区撞色导航。
3. **真实半透明与空间层次**：Windows 11 默认启用 DX12 DirectComposition 原生 Mica（支持切换 Acrylic / Solid），让 L 形顶栏 + 侧边栏（chrome）透出系统桌面质感。

---

## 2. 色彩系统与对比度约束

主色调为**清澈晴空蓝**，辅以青春低刺激度的薄荷绿 / 蜂蜜金 / 樱花粉语义点缀色：

| 语义角色 | Light Mode | Dark Mode | 用途 |
| :--- | :--- | :--- | :--- |
| `Background` | `#F7F8FA` | `#141519` | 中性窗口/工作区底色（Solid 或全屏时 100% 不透明） |
| `Surface` | `#FFFFFF` | `#1E2026` | 内容卡片、表单控件、浮层底面 |
| `Subtle` / `Header` | `#F0F2F5` / `#EFF3F8` | `#191B20` / `#181B21` | 次级容器、标题栏/侧边栏固态回退底色 |
| `Accent` | `#0B76D6` | `#74BCFF` | 主操作按钮、激活指示条、核心进度徽章 |
| `AccentOnSoft` | `#095298` | `#AEDAFF` | 选中态胶囊/导航标签上的高可读文字 |
| `Selected` | `#DEF0FF` | `#20364E` | 选中胶囊、激活列表项的轻柔冰蓝底色 |
| `Success`（薄荷绿） | `#0B8F6A` | `#52D6AE` | 缓存完成、健康度、同步成功 |
| `Warning`（蜂蜜金） | `#CC8600` | `#FAC84A` | 评分、提醒、可更新提示 |
| `Danger`（樱花粉红） | `#E03E66` | `#F67E9C` | 危险确认与异常状态 |

- **WCAG 约束**：正文、次级文本（`Text` / `Muted`）、主按钮文字（`AccentText` on `Accent`）及软选中文字（`AccentOnSoft` on `Selected`）均满足 **WCAG AA `>= 4.5:1`** 对比度（由 `theme.rs` 单测强制守护）。
- **中性次级交互**：`ButtonKind::Subtle` 在悬停/按下时使用中性 `Hover` / `Active` 表面，不染蓝底。

---

## 3. 曲率、形状阶梯与圆角层级

采用柔和超椭圆 **`CornerShape::Superellipse(1.35)`**（`crates/anineko-desktop/src/theme.rs`）：

| 层级 | 像素值 | 应用范围 |
| :--- | :--- | :--- |
| `Xs` | `3px` | 迷你角标、极小徽章 |
| `Sm` | `7px` | 列表中小型缩略图（如 52×72 条目封面） |
| `Md` | `11px` | 侧边栏导航项、搜索框、输入框、选择器、内容列表行 |
| `Lg` | `14px` | 番剧海报框、主工作区左上衔接圆角、`surface_panel` 卡片 |
| `Xl` | `18px` | 对话框（Dialog）、Toast 通知气泡 |
| `Xxl` | `22px` | 大型浮层/展示面板 |
| `Full` | 胶囊 / 正圆 | 按钮、图标按钮、`filter_pill`、分段标签栏（`capsule_tab_bar` / `episode_mode_switcher`）、徽章、状态点、`icon_medallion` |

### 导航与分段控件约定
- **左侧边栏（180px）**：直接悬浮于透出 Mica 的 L 形 chrome 上；导航项高 `36px`、`RadiusTier::Md` (`11px`)，激活态配备 `Surface`（Light）/ `Selected`（Dark）+ `1px BorderSoft` 描边与左侧 `3px × 16px` `Accent` 竖向指示条。
- **分段胶囊条**：外槽与高亮项均为 `RadiusTier::Full` 胶囊，激活项使用软 `Selected` 底色 + `AccentOnSoft` 文字 + `1px BorderSoft` 描边。

---

## 4. 窗口材质与视觉层级（Windows 11 DX12）

- **Surface 首选**：`main.rs` 使用 `WindowSurfacePreference::Auto`，确保 NanaUI 在 Windows 11 上走 DX12 DirectComposition 合成通道，避免 Mica/Acrylic 被降级为纯色。
- **L 形半透明 Chrome（`root_shell`）**：
  - `Mica`：Light 为极浅天青薄纱（`rgba(180, 218, 250, 0.08)`），Dark 为微透冰蓝薄纱（`rgba(116, 188, 255, 0.04)`），主色由系统 Mica 壁纸透出决定。
  - `Acrylic`：轻度冰雾半透明玻璃（Light `rgba(224, 240, 253, 0.28)` / Dark `rgba(22, 30, 42, 0.24)`）。
  - `Solid`：退回不透明 `Header` 底色。
- **主工作区（`primary_workspace`）**：
  - 常规窗口视图下启用亮/暗高透表面（`workspace_backdrop_paint`），带左上 `Lg` (`14px`) 圆角与顶/左 `1px BorderSoft` 细线分隔，形成层次明晰的阅读/海报浏览区。
  - 进入播放器全屏或画中画（PiP）时自动去除圆角和边框并切换为 `100%` 不透明 `Background`，避免透底干扰观影。

---

## 5. 微物理动效（Spring Settle）

在尊重减少动画（reduced motion）的前提下，采用 Nana 系列标志性轻量回弹曲线：

- **`NANA_SETTLE`**：`Easing::CubicBezier([0.22, 1.3, 0.36, 1.0])`
- **`NANA_SNAPPY`**：`Easing::CubicBezier([0.22, 1.18, 0.36, 1.0])`

| 元素 | 触发行为 | 时长与曲线 |
| :--- | :--- | :--- |
| 海报卡片（`poster_art_frame`） | 悬停 GPU 缩放 `1.03×` + 抬升至 `Overlay` (`z_index: 4`) | 进入 `200ms NANA_SETTLE` / 退出 `160ms EaseOutCubic` |
| 筛选胶囊（`filter_pill`） | 悬停微浮缩放 `1.025×` + 边框强化 | 进入 `170ms NANA_SNAPPY` / 退出 `130ms EaseOutCubic` |
| 未激活侧边栏导航项 | 悬停微浮缩放 `1.015×` + `Hover` 底色 | 进入 `160ms NANA_SNAPPY` / 退出 `120ms EaseOutCubic` |
| Dialog & Toast | 轻位移缩放入场（Dialog `-10px / 0.96×`，Toast `12px / 0.96×`） | `210–220ms NANA_SETTLE` |

---

## 6. 视觉红线（Guardrails）

1. **严禁海报封面蓝色悬浮遮罩**：`poster_hit_button` 与 `poster_title_hit_button` 不得在封面/标题上方绘制纯色或半透明彩色悬停遮罩（`hovered.background_mix` 必须保持 `None`，由 `shell.rs` 单测强制校验）。悬停反馈仅允许 `1.5px` Fluent 亮边描边（`BorderSoft` → `AccentStrong`）与 GPU 微放大 `1.03×`。
2. **海报角标透明防遮挡**：海报角落的评分胶囊与进度胶囊必须设置 `PointerEventsSpec::None` 防止吞噬点击，并附带轻柔玻璃感 `1px` 高光描边。
3. **空状态与引导徽章**：追番授权引导栏、追番/本地库空状态使用圆形 `icon_medallion` 作为视觉锚点，保持轻量亲和力。
