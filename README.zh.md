<div align="center">

<img alt="Nexthrum" src="./docs/images/logo.png" width="140">

# Nexthrum

**面向 Windows 与 macOS 的 Gotify 桌面客户端 —— Rust + GPUI Kit 0.9.0，共用一套 Rust 内核。**

<a title="English" href="./README.md"><img src="https://img.shields.io/badge/-English-545759?style=for-the-badge" alt="English"></a> <img src="https://img.shields.io/badge/-简体中文-155EEF?style=for-the-badge" alt="简体中文">

[![Release](https://img.shields.io/github/v/release/sseaan/Nexthrum?logo=github&logoColor=white&labelColor=24292f&color=155eef)](https://github.com/sseaan/Nexthrum/releases)
[![License](https://img.shields.io/github/license/sseaan/Nexthrum?labelColor=7d89b0&color=5d6b98)](./LICENSE)
[![CI](https://img.shields.io/github/actions/workflow/status/sseaan/Nexthrum/ci.yml?logo=github&logoColor=white&label=CI&labelColor=32b583&color=12b76a)](https://github.com/sseaan/Nexthrum/actions/workflows/ci.yml)
[![Release build](https://img.shields.io/github/actions/workflow/status/sseaan/Nexthrum/build.yml?logo=github&logoColor=white&label=release&labelColor=7a5af8&color=9b8afb)](https://github.com/sseaan/Nexthrum/actions/workflows/build.yml)
<br>
![Platforms](https://img.shields.io/badge/Windows-10%20%7C%2011-5cadf6?logo=windows&logoColor=white&labelColor=2496ed&color=1570ef)
![macOS](https://img.shields.io/badge/macOS-14%2B%20arm64-000000?logo=apple&logoColor=white&labelColor=545759&color=1d1d1f)
![Rust](https://img.shields.io/badge/Rust-共享内核-000000?logo=rust&logoColor=white&labelColor=545759&color=000000)
![GPUI Kit](https://img.shields.io/badge/GPUI%20Kit-0.9.0-155eef?labelColor=1d1d1f&color=155eef)
[![Last commit](https://img.shields.io/github/last-commit/sseaan/Nexthrum?logo=github&logoColor=white&labelColor=8098f9&color=444ce7)](https://github.com/sseaan/Nexthrum/commits/main)

</div>

> 自建 [Gotify](https://gotify.net/) 服务器的桌面客户端：消息经 WebSocket 实时到达，写入本地 SQLite 历史，并以系统原生通知、托盘 / 菜单栏入口呈现 —— 无遥测，不依赖任何第三方服务。

> **版本状态：** 本工作树已切换为统一的 **Rust + GPUI Kit 0.9.0** 桌面应用（`apps/desktop`），版本号 **2.1.0**（发布准备中，**尚未正式发布**）。最新已发布版本仍为 **2.0.1**（Windows Tauri/React，macOS SwiftUI）。本机 macOS 已完成窗口运行与截图验证；Windows 原生 CI 与真机验收仍待完成。详见 [`docs/gpui-migration.md`](docs/gpui-migration.md)。

**适合你，如果你想要：**
- 在桌面上阅读、搜索 Gotify 历史，而不是一直开网页
- 支持真实免打扰时段的系统原生通知
- 把客户端令牌放进系统凭据库，而不是配置文件
- 一个只跟你自己服务器通信、代码可审计的小客户端

**可能不适合你，如果你需要：**
- 手机端（目前没有）
- 托管服务或多账号切换
- 除 Gotify 之外的通用通知中心

<div align="center">

### 界面截图 —— 2.0.1 正式版

<table>
  <tr>
    <td align="center" width="50%"><img src="./docs/images/macos-messages.png" alt="macOS 消息列表（2.0.1）" width="420"><br><sub>macOS 2.0.1 · 消息列表</sub></td>
    <td align="center" width="50%"><img src="./docs/images/windows-messages.png" alt="Windows 消息列表（2.0.1）" width="420"><br><sub>Windows 2.0.1 · 消息列表</sub></td>
  </tr>
  <tr>
    <td align="center"><img src="./docs/images/macos-settings.png" alt="macOS 设置（2.0.1）" width="420"><br><sub>macOS 2.0.1 · 设置</sub></td>
    <td align="center"><img src="./docs/images/windows-settings.png" alt="Windows 设置（2.0.1）" width="420"><br><sub>Windows 2.0.1 · 设置</sub></td>
  </tr>
</table>

<sub>以上为已发布的 2.0.1 正式版历史截图（Windows Tauri/React、macOS SwiftUI）。GPUI 新工作树目前仅有本机 macOS 窗口截图验证，待 2.1.0 正式发布后更新截图。</sub>

</div>

---

<details>
<summary><strong>目录</strong></summary>

- [功能特性](#功能特性)
- [安装 2.1.0](#安装-210)
- [快速开始](#快速开始)
- [从源码构建 GPUI 工作树](#从源码构建-gpui-工作树)
- [架构](#架构)
- [数据与隐私](#数据与隐私)
- [文档](#文档)
- [版本历史](#版本历史)
- [许可](#许可)

</details>

---

## 功能特性

<details open>
<summary><strong>消息</strong></summary>

- **实时消息流** — Gotify WebSocket 客户端支持自动重连与退避、停止即取消，以及 10 秒握手超时。
- **本地历史** — SQLite 存储，保留天数可配置（1–365 天，默认 7 天）。重复投递保留本地已读状态与首次收到时间，且不会重复通知。
- **可读列表与详情视图** — 消息行以细分割线分隔，未读使用多重冗余线索（圆点、字重、强调色时间），并带来源与优先级徽标；打开消息可查看完整详情并复制、标读或删除。
- **搜索** — 对标题与正文做防抖、不区分大小写的匹配（最多 500 条）；搜索期间未读数仍为全局值。
- **来源筛选** — 消息来自两个以上 Gotify 应用时出现；名称取自 `/application`，取不到时回退为 `App <id>`。
</details>

<details>
<summary><strong>桌面集成</strong></summary>

- **系统原生通知** — Windows toast（带激活回调）与 macOS `UserNotifications`，都受内核统一的免打扰时段（默认 22:00–08:00）约束；点击通知打开应用并定位对应消息。
- **常驻入口** — Windows 托盘带未读红点、tooltip 与菜单；macOS 状态栏显示未读数，菜单列出最近三条消息并支持打开 / 标读 / 删除。
- **窗口行为** — 竖版窗口（默认 400×680，最小 340×420），支持登录时启动、启动时隐藏、最小化/关闭到托盘，以及明确退出；关闭窗口后后台连接继续运行。macOS 还可隐藏程序坞图标，仅保留菜单栏入口。
- **外观与语言** — 支持跟随系统 / 白天 / 深色主题，以及简体中文、英文。
</details>

<details>
<summary><strong>安全与更新</strong></summary>

- **安全的凭据存储** — 客户端令牌保存在 Windows 凭据管理器或 macOS 钥匙串，绝不写入 `settings.json`；旧版明文令牌支持幂等迁移与失败回滚。
- **签名更新** — Windows 读取 minisign 签名的 `latest.json`；macOS 运行时加载 Sparkle 并使用 EdDSA 签名的 `appcast.xml`。安装前校验签名；设置页提供自动检查、上次检查时间与手动检查按钮。
- **本地数据** — 消息、设置与宿主偏好只保存在本机；Nexthrum 只与你配置的 Gotify 服务器及发布更新地址通信。
</details>

---

## 安装 2.1.0

从 [GitHub Releases](https://github.com/sseaan/Nexthrum/releases) 下载。**2.1.0** 正在准备发布，产物文件名如下；在 2.1.0 正式发布前，最新已发布版本仍为 **2.0.1**。

### Windows

| 文件 | 说明 |
|---|---|
| `Nexthrum_2.1.0_x64-setup.exe` | NSIS 安装包（当前用户安装，无需管理员，安装到 `%LOCALAPPDATA%\Nexthrum`） |
| `Nexthrum_2.1.0_x64-portable.zip` | 便携版，解压后双击 `Nexthrum.exe` 运行 |

2.1.0 的 Windows 版本**未做** Authenticode 签名，首次运行会出现 SmartScreen「Windows 已保护你的电脑」提示：选择「更多信息 → 仍要运行」。

### macOS

| 文件 | 说明 |
|---|---|
| `Nexthrum-2.1.0-arm64.dmg` | 拖拽安装包（Apple Silicon，macOS 14+） |
| `Nexthrum-2.1.0.zip` | 供 Sparkle 自动更新使用的应用包 |

应用使用稳定自签身份签名，**未做公证**（没有付费 Apple Developer 账号），首次打开需要右键 → 打开，或执行：

```bash
xattr -dr com.apple.quarantine /Applications/Nexthrum.app
```

由 Sparkle 安装的更新不带隔离标记，后续升级不会再提示。发布资产中没有独立 `*.sig` 文件：更新签名位于 `latest.json` 与 `appcast.xml` 内。

> **升级提示：** 首次启动 2.1.0 之前请先备份 v1 数据库（首次启动会把数据库迁移到 v2，旧版本 2.0.1 及更早无法打开 v2 数据库）。Windows 从 2.0.1 升级后，旧 WebView `localStorage` 中的主题与语言不会迁移，请在设置中重新选择。

---

## 快速开始

1. 启动 Nexthrum —— 窗口打开，同时出现托盘图标 / 菜单栏图标。
2. 打开**设置**，填入 **Gotify 服务器地址**（例如 `https://gotify.example.com`）与**客户端令牌**（Gotify 网页端 → *Clients*）。
3. 点击**测试连接**，再**保存** —— WebSocket 会自动开始工作。
4. 从 Gotify 发一条消息：它会出现在列表里，并在非免打扰时段弹出系统通知。

消息支持复制、标记已读、单条删除与清空本地历史；清空本地历史与同步删除服务器消息是两个独立操作，后者需要明确确认。

---

## 从源码构建 GPUI 工作树

新工作区是纯 Rust 桌面应用，不再需要 Node.js、npm、WebView2、UniFFI 或 Xcode 应用工程。工作树代码切换已完成，版本号已设为 2.1.0，签名发布仍待完成；本机 macOS 已有窗口运行与截图验证，Windows 原生 CI 与真机验收仍待完成。打包、签名与发布规则见 [`docs/release.md`](docs/release.md)，迁移范围与验证状态见 [`docs/gpui-migration.md`](docs/gpui-migration.md)。

### 环境要求

| 平台 | 要求 |
|---|---|
| Windows | Windows 10 1809+ / Windows 11 x64、Rust stable（MSVC 工具链）、Visual Studio C++ Build Tools 与 Windows SDK；构建安装包需要 NSIS |
| macOS | macOS 14+、Apple Silicon（arm64）、Rust stable、Xcode 26+ / 当前 macOS SDK |
| 通用 | Git，`cargo` 在 `PATH` 中；版本/打包脚本需要 Python 3 |

`apps/macos/Vendor/Sparkle.framework` 会复制到应用包的 `Contents/Frameworks/Sparkle.framework`，由运行时通过 `dlopen` 加载（非编译期链接）。Windows 应用清单由 GPUI 嵌入；`apps/desktop/build.rs` 只补充图标与版本资源。

### 构建与检查

```bash
git clone https://github.com/sseaan/Nexthrum.git
cd Nexthrum

cargo build -p nexthrum          # 调试二进制：target/debug/nexthrum
cargo run -p nexthrum            # 本地运行
cargo build --release -p nexthrum
```

```bash
cargo fmt --all --check
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
python3 scripts/check_version.py
```

- `apps/desktop/Cargo.toml` 将 `gpui-kit` 固定为 `=0.9.0`。
- 本地冒烟运行：`cargo run -p nexthrum -- --smoke-test`（隔离临时数据、内存凭据、禁用网络）、`--smoke-demo`（加入演示消息）、`--settings`（直接打开设置）。
- 性能基线与复现步骤见 [`docs/benchmarks/README.md`](docs/benchmarks/README.md) 与 [`tools/stream-benchmark/README.md`](tools/stream-benchmark/README.md)；目前实测仅来自本机 macOS，Windows 原生 CI 与真机验证仍待完成。
- 详细环境搭建与开发流程见 [`docs/development-guide.md`](docs/development-guide.md)；Windows 真机清单见 [`docs/windows-testing.md`](docs/windows-testing.md)。

---

## 架构

```text
apps/desktop（GPUI Kit 0.9.0 界面）
      │ Command / Event（async-channel）
crates/nexthrum-client（串行化后台运行时、凭据、路径）
      ├── nexthrum-core
      ├── nexthrum-storage（SQLite）
      └── nexthrum-gotify（HTTP / WebSocket）
crates/nexthrum-platform（托盘 / 菜单栏、通知、开机启动、
                          宿主偏好、更新）
```

- `nexthrum-core` 负责业务规则：消息入库、去重、已读状态、免打扰、保留策略与快照，不依赖 UI 或平台路径。
- `nexthrum-gotify` 负责 HTTP API 与 WebSocket 客户端，包含重连退避、取消、类型化错误与 rustls crypto provider 初始化。
- `nexthrum-storage` 负责 SQLite 迁移、查询与设置读写，路径由宿主注入。schema v2 新增单列 `idx_messages_received_at(received_at)` 索引、由插入/删除/已读更新触发器维护的 `message_stats` 未读计数表；数据路径与格式沿用 2.0.1。
- `nexthrum-client` 负责共享后台运行时：单个 actor 线程独占 SQLite，串行化命令与入站流事件，并输出权威快照；同时负责平台凭据（Windows 凭据管理器 / macOS 钥匙串）与路径解析。UI 不直接访问存储或网络。
- `nexthrum-platform` 负责原生系统集成：基于 `tray-icon` 的托盘/菜单栏、Windows toast / macOS `UserNotifications`、开机启动、本机偏好与签名更新。
- `apps/desktop` 负责 GPUI 视图与表单，只发送命令/动作并渲染运行时事件，不直接打开 SQLite 或调用系统凭据/更新接口。

### 仓库结构

```text
apps/
  desktop/            Rust + GPUI Kit 0.9.0 客户端、打包（NSIS、发布说明）与资源
  macos/              保留的 macOS bundle 输入：Info.plist、AppIcon.icns、Vendor/Sparkle.framework
crates/
  nexthrum-core/      领域模型、用例、免打扰与通知策略
  nexthrum-gotify/    Gotify HTTP / WebSocket 客户端
  nexthrum-storage/   SQLite 仓储、迁移、设置
  nexthrum-client/    共享后台运行时、凭据、路径、传输策略
  nexthrum-platform/  托盘 / 菜单栏、通知、开机启动、偏好、更新
scripts/              版本校验、更新签名、打包、签名与图标脚本
tools/stream-benchmark/  本机 loopback WebSocket 基准工具
docs/                 需求、架构、设计、技术规范、发布手册、基准
devlog/               每日开发日志
```

旧的 Tauri/React Windows 前端、macOS Swift/Xcode 工程与 UniFFI 桥已从当前工作树移除；`apps/macos/` 仅保留 `Info.plist`、`AppIcon.icns` 与 `Vendor/`。详见 [`docs/gpui-migration.md`](docs/gpui-migration.md)。

### 技术栈

| 层 | 实现 |
|---|---|
| 界面 | Rust + GPUI Kit 0.9.0（`apps/desktop`） |
| 运行时 | `nexthrum-client` actor（`Command` / `Event`，基于 `async-channel`；Tokio + rusqlite） |
| 平台 | `nexthrum-platform`（`tray-icon` 与原生 Windows/macOS API，macOS 运行时加载 Sparkle） |
| 内核 | `nexthrum-core` |
| 存储 | SQLite（`rusqlite`） |
| 实时流 | `tokio-tungstenite` + rustls |
| 通知 | Windows toast / macOS `UserNotifications` |
| 更新 | Windows minisign `latest.json` + NSIS；macOS Sparkle `appcast.xml` |
| 凭据 | Windows 凭据管理器（`Nexthrum/GotifyClientToken`）/ macOS 钥匙串（`com.nexthrum.gotify`） |

---

## 数据与隐私

- Nexthrum 只与你配置的 Gotify 服务器及 GitHub Releases 更新地址通信；没有遥测，也不经过任何第三方服务。
- 令牌保存在平台凭据库中，绝不写入 `settings.json`；日志会脱敏，旧版明文令牌支持幂等迁移。
- 本地数据位置与 2.0.1 保持一致，升级不会丢失消息、设置与凭据：
  - Windows：`%APPDATA%\Nexthrum\nexthrum_messages.db` 与 `%APPDATA%\Nexthrum\nexthrum_data\settings.json`；令牌在 Windows 凭据管理器（`Nexthrum/GotifyClientToken`）
  - macOS：`~/Library/Application Support/Nexthrum/nexthrum_messages.db` 与 `~/Library/Application Support/Nexthrum/settings.json`；令牌在钥匙串（service `com.nexthrum.gotify`，account `client-token`）
- 宿主偏好（主题、语言、隐藏程序坞图标、自动检查更新）按本机保存，不进入共享设置文件：
  - Windows 使用注册表 `HKCU\Software\Nexthrum\Preferences`（`Theme`、`Language`、`HideDock`、`AutoUpdate`）；旧版 2.0.1 存在 WebView `localStorage` 中的主题和语言**不会自动迁移**。
  - macOS 复用原有 `UserDefaults` 键 `preferences.language` 与 `preferences.hideDockIcon`；主题和自动更新使用 `preferences.theme` / `preferences.autoUpdate`（自动更新兼容旧 Sparkle `SUEnableAutomaticChecks` 回退），并同步 `AppleLanguages`。
- **升级前备份：** 首次启动 2.1.0（会把数据库从 v1 迁移到 v2）之前先备份 v1 数据库；旧版本（2.0.1 及更早）会拒绝打开 v2 数据库，回退需恢复该 v1 备份。
- 除非在清空对话框中勾选「同时删除服务器上的消息」，本地删除不会影响服务器。

---

## 文档

| 文档 | 内容 |
|---|---|
| [`docs/requirements.md`](docs/requirements.md) | 产品需求与验收标准 |
| [`docs/gpui-migration.md`](docs/gpui-migration.md) | GPUI 迁移范围、已完成代码切换与验证状态 |
| [`docs/architecture.md`](docs/architecture.md) | 运行时/平台边界、事件、持久化、更新通道 |
| [`docs/tech-spec.md`](docs/tech-spec.md) | 工作区结构、分层规则、平台与发布约束 |
| [`docs/design-spec.md`](docs/design-spec.md) | 统一 GPUI 视觉语言、布局与可访问性规则 |
| [`docs/release.md`](docs/release.md) | 版本号来源、NSIS/DMG/Sparkle 打包、签名、更新、测试版 |
| [`docs/development-guide.md`](docs/development-guide.md) | 环境搭建、开发流程与检查 |
| [`docs/windows-testing.md`](docs/windows-testing.md) | Windows 真机测试清单 |
| [`docs/benchmarks/README.md`](docs/benchmarks/README.md) | 存储基线、流对比数据与复现步骤 |
| [`docs/history.md`](docs/history.md) | 版本历史与已归档的规划记录 |
| [`AGENTS.md`](AGENTS.md) | 面向自动化助手的工作约定 |

---

## 版本历史

| 版本 | 日期 | 亮点 |
|---|---|---|
| **2.1.0** | 2026-12-30 | 待发布：Windows 与 macOS 统一为 Rust + GPUI Kit 0.9.0 原生客户端，紧凑原生消息收件箱重绘、共享 Rust 内核、SQLite schema v2 并保留既有数据/凭据路径；首次启动前需备份 v1 数据库，Windows 需重新选择主题/语言；Windows 原生 CI/真机验收仍待完成 |
| 2.0.1 | 2026-10-24 | 最新已发布版本（Windows Tauri/React，macOS SwiftUI）：Windows 界面重做（竖版窗口、类 macOS 扁平视觉、主题切换按钮、更清晰的行内层级）；macOS 新增隐藏程序坞图标与语言切换、设置页更新入口；依赖与发布工具链修复 |
| 2.0.0 | 2026-10-23 | 首个跨平台版本，共用 Rust 内核：卡片列表、搜索、来源筛选、托盘未读红点、菜单栏面板、凭据入系统凭据库、双平台自动更新 |
| 1.0.1 | 2026-07-02 | 仅 Windows 的维护版本 |
| 1.0.0 | 2026-07-02 | 仅 Windows 的首个版本 |

2.1.0 发布准备：版本号由 2.0.1 升级，更详细的记录与已归档的规划文档见 [`docs/history.md`](docs/history.md)。

---

## 许可

Copyright © 2026 Sean.

Nexthrum 是以 **GNU Affero 通用公共许可证 v3.0**（AGPL-3.0）发布的自由软件，完整条款见 [LICENSE](LICENSE)。

你可以依据该许可证使用、研究、修改与再分发。由于 AGPL-3.0 同样约束通过网络提供的软件，如果你把修改后的 Nexthrum 作为网络服务提供，需要向使用者提供对应源码。许可证不提供任何担保。
