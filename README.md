<div align="center">

<img src="crates/anineko-desktop/assets/app-icon.png" width="96" alt="Anineko Logo" />

# Anineko

**基于 Rust 与 NanaUI 构建的 Windows 原生追番、播放与下载管理桌面客户端**

[![License: AGPL v3+](https://img.shields.io/badge/License-AGPL--3.0--or--later-blue.svg)](./LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.98%2B%20(Edition%202024)-orange.svg)](./rust-toolchain.toml)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011-0078D6.svg)](#快速开始)
[![UI Framework](https://img.shields.io/badge/UI-NanaUI-2580F5.svg)](https://github.com/sena-nana/NanaUI)
[![Inspired by Animeko](https://img.shields.io/badge/Inspired%20by-Animeko-ff69b4.svg)](https://github.com/open-ani/animeko)

[核心特性](#核心特性) · [界面预览](#界面预览) · [架构设计](#架构设计) · [快速开始](#快速开始) · [开发与测试](#开发与测试) · [路线图](#路线图) · [参与贡献](#参与贡献) · [开源协议](#开源协议)

</div>

> [!IMPORTANT]
> **来源说明**：本项目的设计理念、交互思路与功能规划来源参考自开源项目 **[Animeko (`open-ani/animeko`)](https://github.com/open-ani/animeko)**，特此向 Animeko 原作者及开源社区致谢。
>
> **开源协议**：本项目遵循 **GNU Affero General Public License v3.0 (`AGPL-3.0-or-later`)** 协议开源，完整条款见根目录 [LICENSE](./LICENSE)。

---

## 界面预览

### 首页（深色 / 浅色自适应）

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/tracking-dark.png" />
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/tracking-light.png" />
  <img src="docs/screenshots/tracking-dark.png" alt="Anineko 首页" width="100%" />
</picture>

### 核心视图一览

<table>
  <tr>
    <td width="50%" align="center">
      <b>流媒体风格找番（精选推荐 / 按季度 / 分类索引）</b><br />
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/discover-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/discover-light.png" />
        <img src="docs/screenshots/discover-dark.png" alt="流媒体风格找番" width="100%" />
      </picture>
    </td>
    <td width="50%" align="center">
      <b>统一观影页（选集切换 · 数据源 · 原生播放）</b><br />
      <img src="docs/screenshots/watch-dark.png" alt="统一观影页" width="100%" />
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <b>媒体库 · 下载任务（按状态分组，速率曲线与分片位图在「技术详情」）</b><br />
      <img src="docs/screenshots/cache-dark.png" alt="媒体库的下载任务" width="100%" />
    </td>
    <td width="50%" align="center">
      <b>媒体库 · 本地番剧（已缓存汇聚 · 本地目录扫描）</b><br />
      <img src="docs/screenshots/library-dark.png" alt="本地媒体库" width="100%" />
    </td>
  </tr>
</table>

---

## 核心特性

### 1. 首页与 Bangumi 追番管理
- **接着看**：首页只推荐一件事，点一下就续播或播放新的一话；**本周更新** 列出其余在追的番，并标出未放送、等资源、下载中还是可以看。
- **追这部**：一个按钮同时加入「在看」并留意新集，只在第一次问是仅提醒还是自动下载；看完、搁置或抛弃后自动停下。点击新集通知直接播放。
- **放送日历**：显示具体播出时间和每部在追番剧的状态。
- 支持 **在看 / 想看 / 看过 / 搁置 / 抛弃** 五类追番状态分组与实时筛选。
- 提供 **海报网格** 与 **追番条** 双视图切换，直连 Bangumi 在线条目、评分、简介与高清封面。
- 追番同步凭据安全托管于 Windows OS 凭据存储。

### 2. 流媒体风格找番
- **精选推荐货架**：默认展示当季新番（支持 `2026秋 / 夏 / 春 / 冬` 胶囊快切）、**同类型推荐（因为你在看《…》）**、题材探索与 Bangumi 高分口碑榜。
- **多维检索视图**：涵盖 **按季度**（年份 × 季度 × 排序胶囊筛选 + 5 列封面网格）、**每日放送** 时间表及 **分类索引**。

### 3. 统一观影与数据源
- **详情与播放合一**：集选集导航、番外与 OVA、相关动画、追番操作与作品元信息于同一页面。播放时只显示当前片源和「换一个」，完整列表在「高级」。
- **双模式选集**：右上角一键切换单行状态图标 **列表** 与胶囊 **格子** 视图。
- **流媒体与多协议数据源聚合**：支持 Animeko 订阅源（`json-api` / `rss`）、自建媒体库（Jellyfin / Emby / WebDAV / Alist）、自定义 HTTP API，以及 Mikan / Mikanime / DMHY / Animes.Garden / ACG.RIP / Nyaa / 萌番组 / 爱恋漫猫等多站磁力源并发聚合与智能评分排序。

### 4. 原生 `libmpv` 播放管线
- **零编译期强依赖**：运行时动态探测并加载 `libmpv-2.dll` / `mpv-2.dll`，未安装时亦可降级预览。
- **Windows DX12 / ANGLE 零拷贝渲染**：将 `libmpv` 解码帧直通 NanaUI `HostTexture`，不支持时自动回退至 CPU RGBA 上传，保证播放流畅与低功耗。

### 5. 纯 Rust BT/HTTP 下载与双域存储
- 基于 `librqbit` 构建纯 Rust BitTorrent 引擎，支持 DHT 节点发现、顺序优先（Sequential）流式下载、分片位图（Piece Map）、实时传输速率曲线、全局/分时段限速及本地 HTTP `206 Partial Content` 边下边播桥接。
- 采用 **流缓存（LRU 自动清理）+ 永久媒体库（Jellyfin 规范命名）** 双域存储策略；下载完成在同卷下调用 Windows `CreateHardLinkW` 自动建立 NTFS 硬链接归档，实现做种零移动与零双倍磁盘占用。

### 6. 本地媒体库与 Windows 原生体验
- 默认汇聚已缓存完结的番剧文件，同时支持通过 Windows 原生文件夹选择器添加本地目录并递归扫描解析剧名与话数（移除目录仅清理索引，不删除磁盘文件）。
- 快捷键可在「设置 → 快捷键」查看，按 `Ctrl+K` 搜索番剧与命令。
- 原生支持 **晴空蓝浅色** / **深石板深色** 主题即时切换，以及 Windows 11 **Mica / Acrylic / 纯色** 窗口材质。

---

## 架构设计

Anineko 采用清晰的多 Crate 分层架构，将核心契约、Bangumi 追踪、数据源聚合、纯 Rust 下载引擎、播放管线与桌面 UI 解耦：

```mermaid
flowchart TD
    UI["anineko-desktop (NanaUI 桌面界面与视图)"] --> APP["anineko-app (状态机 / Action / 在线服务调度)"]
    APP --> TRACKER["anineko-tracker (Bangumi API & Windows 凭据)"]
    APP --> SOURCE["anineko-source (Animeko / 自建库 / RSS 流媒体聚合)"]
    APP --> DOWNLOAD["anineko-download (librqbit / HTTP Range / NTFS 硬链接)"]
    APP --> MEDIA["anineko-media (libmpv 动态加载 & DX12 零拷贝)"]
    TRACKER --> CORE["anineko-core (领域模型 / 剧名解析 / 原子 JSON 存储)"]
    SOURCE --> CORE
    DOWNLOAD --> CORE
    MEDIA --> CORE
    APP --> CORE
```

| Crate | 路径 | 职责说明 | 核心技术 / 依赖 |
| :--- | :--- | :--- | :--- |
| `anineko-core` | [crates/anineko-core](./crates/anineko-core) | 领域模型、番剧标题解析、Jellyfin 命名规范、版本化原子 JSON 存储 | `serde`, `directories`, `thiserror` |
| `anineko-tracker` | [crates/anineko-tracker](./crates/anineko-tracker) | Bangumi 搜索、季度与每日放送抓取、账号状态与凭据管理 | `ureq`, Windows Credential Store |
| `anineko-source` | [crates/anineko-source](./crates/anineko-source) | Animeko 协议 / Jellyfin / Emby / WebDAV / Alist / HTTP API / Mikan·DMHY·ACG.RIP·Nyaa·萌番组·爱恋 多源聚合与评分 | `ureq`, `url`, `regex`, `base64` |
| `anineko-download` | [crates/anineko-download](./crates/anineko-download) | BT / HTTP 下载引擎、速率限制、LRU 流缓存、Range 本地服务与 NTFS 硬链接 | `librqbit`, `tokio`, `CreateHardLinkW` |
| `anineko-media` | [crates/anineko-media](./crates/anineko-media) | `libmpv` 运行时动态加载、DX12/ANGLE 共享表面零拷贝与 CPU 回退 | `libmpv`, `ANGLE` / `DX12` |
| `anineko-app` | [crates/anineko-app](./crates/anineko-app) | 跨视图应用状态、Action 处理、异步任务桥接与在线数据集成 | `tokio`, `anineko-*` |
| `anineko-desktop` | [crates/anineko-desktop](./crates/anineko-desktop) | 基于 NanaUI 的 Windows 原生桌面壳、晴空蓝胶囊主题与各页面视图 | `nana-ui`, `nana-gpu`, `windows` |

---

## 快速开始

### 环境要求
- **操作系统**：Windows 10 / Windows 11（x64）
- **工具链**：Rust `1.99.0`（项目根目录 [rust-toolchain.toml](./rust-toolchain.toml) 会自动选择；最低支持版本 Rust `1.98`，Edition `2024`）
- **构建依赖**：Visual Studio Build Tools（MSVC C++ 工具链与 Windows 10/11 SDK）

### 克隆与运行

```bash
# 1. 克隆仓库
git clone https://github.com/sena-nana/Anineko.git
cd Anineko

# 2. 开发模式运行桌面客户端
cargo run -p anineko-desktop

# 3. 构建正式发布版本
cargo build --release -p anineko-desktop

# 或使用体积优化的 dist 配置
cargo build --profile dist -p anineko-desktop
```

### 配置 `libmpv` 运行时（可选，用于硬件解码播放）

`anineko-media` 采用动态加载机制，编译时无需链接 `libmpv` SDK。如需启用原生视频解码播放，请将 `libmpv-2.dll` 或 `mpv-2.dll` 放置于以下任一路径（按优先级搜索）：

1. 环境变量 `LIBMPV_PATH` 指定的完整 DLL 路径或目录
2. `anineko-desktop.exe` 同级目录
3. `%LOCALAPPDATA%\Anineko\runtime\`

### 本地配置与存储路径

应用启动后通过 `AppPaths::resolve()`（`moe.anineko.Anineko`）自动管理本地路径：
- **配置文件**：`%APPDATA%\anineko\Anineko\config\settings.json`（账号令牌、密码和密钥保存在 Windows 凭据管理器；直接写在订阅地址或接口参数里的令牌仍在此文件中，请勿公开分享，可改用应用内「导出备份」）
- **应用数据与下载状态**：`%LOCALAPPDATA%\anineko\Anineko\data\`
- **临时缓存**：`%LOCALAPPDATA%\anineko\Anineko\cache\`

---

## 开发与测试

```bash
# 代码格式检查
cargo fmt --all -- --check

# 静态检查（零警告要求）
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p anineko-desktop --all-targets --features visual-capture -- -D warnings

# 运行全部工作区测试
cargo test --workspace

# 无头离线/在线视觉截图捕获（输出各页面 1440×900 PNG）
cargo run -p anineko-desktop --features visual-capture -- --visual-capture visual-captures
```

### 发布新版本

1. 修改根目录 [Cargo.toml](./Cargo.toml) 的 `version` 并提交。
2. 推送同名标签（如 `v0.2.0`）。[release.yml](./.github/workflows/release.yml) 会运行测试、构建安装包并创建草稿发布。
3. 检查草稿后发布。发布之后，应用内「检查更新」才会看到新版本。

发布流程会读取以下可选的仓库 Secrets，缺少时照常构建并给出警告：

| Secret | 作用 |
| :--- | :--- |
| `BANGUMI_CLIENT_ID`、`BANGUMI_CLIENT_SECRET` | 一键登录。在 [Bangumi 开发者平台](https://bgm.tv/dev/app) 创建应用，回调地址填 `http://127.0.0.1:38479/oauth/callback`。凭据会编译进程序，任何人都能提取，请使用专门的应用 |
| `SIGN_PFX_BASE64`、`SIGN_PFX_PASSWORD` | 用 PFX 证书签名程序、安装包和卸载程序。使用云签名服务时，改写 [sign.ps1](./packaging/windows/sign.ps1) 即可 |

> [!NOTE]
> Workspace 根 [Cargo.toml](./Cargo.toml) 中所有 `nana-*` 依赖均统一锁定到同一个 Git commit，以确保 `Cargo.lock` 中仅存在单一版本的 `nana-wgpu` 与 `ureq`。修改依赖时请保持统一版本对齐。

---

## 路线图

- [x] **M0**：7-Crate Workspace 骨架与版本化原子 JSON 存储
- [x] **M1**：Bangumi API 集成、Windows 凭据管理与 Mikan/DMHY RSS 数据源评分
- [x] **M2**：纯 Rust `librqbit` 下载引擎、速率曲线、LRU 流缓存、HTTP Range 桥接与 NTFS 硬链接归档
- [x] **M3**：动态 `libmpv` + DX12/ANGLE 零拷贝播放管线
- [x] 晴空蓝胶囊桌面 UI、统一观影页、流媒体风格找番与本地媒体库
- [x] Animeko 协议订阅 / JSON API / 自建媒体库流媒体源聚合
- [x] Bangumi 观看进度回传（断网时暂存、之后补传）与 OAuth2 登录
- [x] 自动追新订阅与定时 RSS 下载规则
- [x] 持续集成（Windows）
- [x] 安装包构建与应用内更新
- [x] 「追这部」、每集统一状态、番外与续作、具体播出时间
- [x] 安装包代码签名流程（正式签名需要配置证书）

产品定位、用户故事与后续计划见 [产品定位](./docs/design/product-positioning.md)。更完整的检查结论与待办见 [整体检查：架构、产品与交互](./docs/design/product-architecture-review.md)。

---

## 参与贡献

欢迎提交 Issue 与 Pull Request！提交前请确保：
1. 已通过 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings` 及 `cargo test --workspace`。
2. 保持各 Crate 职责边界清晰，不破坏核心领域模型与存储格式兼容性。
3. 所有代码贡献均需同意在 **AGPL-3.0-or-later** 协议下发布。

---

## 免责声明

- 本项目仅作为开源的番剧进度管理工具与本地/网络媒体客户端框架开发与技术研究使用，**不提供、不存储也不分发任何受版权保护的影视资源**。
- 所有元数据与数据源均来自第三方公开接口或用户自行配置的检索源，请遵守当地法律法规及第三方站点服务条款。

---

## 致谢

- **[Animeko (`open-ani/animeko`)](https://github.com/open-ani/animeko)** — 本项目设计理念、界面交互与功能规划的核心灵感来源
- **[NanaUI](https://github.com/sena-nana/NanaUI)** — 现代化纯 Rust GPU 桌面 UI 框架
- **[Bangumi 番组计划](https://bgm.tv/)** — 番剧条目与资料元数据服务
- **[bangumi-data](https://github.com/bangumi-data/bangumi-data)** — 番剧播出时间数据（[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)），应用只取其中的每周播出时刻
- **[librqbit](https://github.com/ikatson/rqbit)** — 纯 Rust 高性能 BitTorrent 引擎
- **[mpv](https://mpv.io/)** — 强大可靠的跨平台开源媒体播放内核

---

## 开源协议

本项目基于 **[GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later)](./LICENSE)** 开源。
