# Anineko

> [!IMPORTANT]
> **来源说明**：本项目的设计理念、交互思路与功能规划来源参考自开源项目 **[Animeko (`open-ani/animeko`)](https://github.com/open-ani/animeko)**，特此向 Animeko 原作者与开源社区致谢。
>
> **开源协议**：本项目采用 **GNU Affero General Public License v3.0 (AGPL-3.0-or-later)** 协议开源，完整条款请参见根目录 [LICENSE](./LICENSE)。

Anineko 是一款基于 **Rust** 与 **[NanaUI](https://github.com/sena-nana/NanaUI)** 构建的 Windows PC 原生桌面追番、播放与下载管理客户端。

## 核心功能

- **我的追番**：对接 Bangumi 实时条目与追番进度，展示海报网格、更新状态与观看记录。
- **流媒体风格找番**：集成 Bangumi 当季新番、按季度与年份筛选、同类型推荐、题材探索、高分口碑榜、每日放送时间表与多维分类索引。
- **统一观影页**：融合剧集列表/格子视图、BT 数据源切换、边下边播与 `libmpv`（DX12 / ANGLE 零拷贝及 CPU 回退）播放管线。
- **纯 Rust 下载与缓存管理**：基于 `librqbit` 的 BitTorrent / HTTP 下载引擎、速率限制、定时策略、LRU 边下边播缓存与 Windows NTFS 硬链接归档。
- **本地媒体库**：默认展示已缓存番剧，并支持通过系统原生目录选择器导入本地番剧文件夹。

## Workspace Crate 结构

- `anineko-core`：核心领域模型、配置与存储路径定义
- `anineko-tracker`：Bangumi API 客户端与凭据管理
- `anineko-source`：Mikan / DMHY 等 RSS 资源聚合与质量评分
- `anineko-download`：`librqbit` 下载引擎、LRU 缓存、Range 本地服务与 NTFS 硬链接
- `anineko-danmaku`：弹幕数据结构与底层模块
- `anineko-media`：动态 `libmpv` 播放与渲染管线封装
- `anineko-app`：应用状态机、动作分发与在线服务集成层
- `anineko-desktop`：基于 NanaUI 的 Windows 原生桌面界面与视图

## 快速构建与运行

环境要求：Windows 10/11、Rust `1.98+`（见 [rust-toolchain.toml](./rust-toolchain.toml)）。

```bash
# 运行桌面客户端
cargo run -p anineko-desktop

# 运行工作区单元测试
cargo test --workspace
```

## 开源协议与致谢

- 本项目遵循 **GNU Affero General Public License v3.0 or later (`AGPL-3.0-or-later`)** 发布，详情请参阅 [LICENSE](./LICENSE)。
- 项目设计与交互参考来源：[Animeko (`open-ani/animeko`)](https://github.com/open-ani/animeko)。
