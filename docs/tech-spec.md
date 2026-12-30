# Nexthrum 技术规范

## 1. 工作树与版本状态

- **最新已发布版本 2.0.1**：Windows Tauri 2 + React 18/TypeScript，macOS SwiftUI + UniFFI；在 2.1.0 发布前对外正式版本仍为该版本。
- **当前工作树**：已切换为统一的 Rust + **GPUI Kit 0.9.0** 桌面应用，版本号 2.1.0（待签名发布，尚未正式发布）。workspace 测试与严格检查通过；本机 macOS arm64（部署目标 14.0、SDK 27.3）已完成真实构建、未签名打包 smoke、隔离截图与窗口验证。Windows x64 GNU 完成真实交叉 clippy、PE 链接与便携/NSIS 打包，但不等同于标准 MSVC release；Windows 原生 CI/真机、凭据/通知/系统启动项与真实升级待验收。迁移范围见 [`gpui-migration.md`](gpui-migration.md)，发布细节见 [`release.md`](release.md)。

## 2. 技术栈与工作区

| 层 | 实现 |
|---|---|
| 界面 | `apps/desktop`：Rust package/bin `nexthrum`，`gpui-kit = "=0.9.0"`（精确锁定），edition 2024 |
| 共享运行时 | `crates/nexthrum-client`：单 actor 后台线程，`async-channel` 命令/事件，Tokio + `rusqlite` 仓储 |
| 平台集成 | `crates/nexthrum-platform`：`tray-icon`、Windows toast/Win32、macOS AppKit/UserNotifications/SMAppService/Sparkle 运行时；Rust 原生 API |
| 核心 | `crates/nexthrum-core`：领域模型、用例、DND/通知策略、`MessageRepository` port |
| 网络 | `crates/nexthrum-gotify`：reqwest HTTP、tokio-tungstenite + rustls WebSocket、退避重连、取消 |
| 存储 | `crates/nexthrum-storage`：SQLite（`rusqlite`）、schema migration、设置文件原子读写 |
| 宿主偏好 | 平台本机存储：Windows 注册表 `HKCU\Software\Nexthrum\Preferences`（旧 WebView `localStorage` 主题/语言不迁移）；macOS 复用原键 `preferences.language` / `preferences.hideDockIcon`，主题/自动更新使用 `preferences.theme` / `preferences.autoUpdate`（兼容旧 Sparkle `SUEnableAutomaticChecks`）并同步 `AppleLanguages` |

Cargo workspace 成员为 `apps/desktop`、`nexthrum-core`、`nexthrum-gotify`、`nexthrum-storage`、`nexthrum-client`、`nexthrum-platform`。不再需要 Node/npm、WebView2、UniFFI 生成或 Xcode 应用工程。

### 目标目录结构

```text
apps/
  desktop/                   # Rust + GPUI 客户端、build.rs、图标、NSIS/发布元数据
  macos/                     # 仅保留 Info.plist、AppIcon.icns、Vendor/Sparkle.framework
crates/
  nexthrum-core/             # 领域模型、用例、策略、port
  nexthrum-gotify/           # Gotify HTTP/WebSocket
  nexthrum-storage/          # SQLite repository、migration、设置
  nexthrum-client/           # 共享运行时、凭据、路径、传输策略
  nexthrum-platform/         # 托盘/菜单栏、通知、开机启动、偏好、更新
scripts/                     # 版本校验、更新签名、打包/签名与图标脚本
tools/stream-benchmark/      # 本机 loopback WebSocket 基准
docs/  devlog/               # 规范文档与开发日志
```

2.0.1 的旧前端/桥（`apps/windows`、`apps/macos` Swift/Xcode 源码、`crates/nexthrum-ffi`、`tools/uniffi-bindgen`）已从工作树移除；`apps/macos/` 只保留上述三项 bundle 输入。

## 3. 分层约束

1. **Core**：业务规则、消息入库/去重/已读/清理/搜索/快照、DND 与通知策略；不依赖 GPUI、平台路径、SQLite 或网络实现。
2. **Runtime（`nexthrum-client`）**：单个 actor 独占 SQLite，串行化 `Command` 与入站 `GotifyEvent`；向 UI 输出权威 `Event`；负责凭据库、路径兼容、网络策略与脱敏。UI 不接触存储、网络或系统凭据。
3. **Platform（`nexthrum-platform`）**：托盘/菜单栏、通知、开机启动、宿主偏好与更新；不访问 SQLite。系统原生 API 在此层封装，错误返回 UI 不吞掉。
4. **UI（`apps/desktop`）**：只持有视图与表单草稿状态，通过命令/动作请求变更并渲染快照；不自行计算未读数，不直接调用平台或存储 API。
5. **更新与设置**：设置持久化成功后再重连，重连失败保留新设置并返回明确错误；清空本地与同步删除服务器分离，服务器失败不得清空本地。

## 4. 数据、凭据与迁移

- 沿用 2.0.1 路径与格式：Windows `%APPDATA%\Nexthrum\nexthrum_messages.db` + `%APPDATA%\Nexthrum\nexthrum_data\settings.json`、Credential Manager target `Nexthrum/GotifyClientToken`；macOS `~/Library/Application Support/Nexthrum/{nexthrum_messages.db,settings.json}`、Keychain service `com.nexthrum.gotify` / account `client-token`。
- 消息按 Gotify ID 幂等保存：重复投递可更新服务器字段，但保留本地 `read`/`received_at` 且不重复通知。
- SQLite schema 通过 `PRAGMA user_version` 事务迁移；v1 兼容旧表并补齐 `priority`/`extras`/`read`/`received_at`，v2 增加单列 `idx_messages_received_at(received_at)`、`message_stats` 未读计数表与 insert/delete/read update 三个触发器（不暂停触发器，清理/清空同样由触发器维护计数）；未来版本拒绝打开。
- 文件数据库打开时设置 32 MiB `mmap_size` 上限（`:memory:` / 空路径跳过）。同一 fixture 的直接 ABBA 对照证明该上限能改善大库扫描与清理，已采用；对照与复现见 [`benchmarks/README.md`](benchmarks/README.md) 与 [`benchmarks/stream-comparison.md`](benchmarks/stream-comparison.md)。
- `save_incoming` 在单个 IMMEDIATE 事务内完成入库、过期清理与未读计数；设置保存使用临时文件 + rename。
- **备份与回退：** 首次启动新版（会把 v1 迁移为 v2）之前先备份 v1 数据库；旧版本（2.0.1）拒绝打开 v2 数据库，无法就地降级，回退需用该 v1 备份恢复。
- Token 不进入 `settings.json` 或日志；旧明文 token 幂等迁移，写入失败保留可用状态并下次重试；保存时先写凭据、JSON 失败回滚旧凭据，凭据读取失败保留非敏感设置。
- WebSocket URL 保留安全构造与 token 编码；HTTPS 校验证书；超时、HTTP 状态、鉴权、TLS、无效响应分类处理。
- 网络策略：`Platform` 为正常网络；`isolated` 禁用网络且使用内存凭据库；`loopback` 仅允许 `http(s)://127.0.0.1` 直连、禁用代理与重定向。

## 5. 平台打包与发布约束

### Windows
- 原生 GPUI 应用，不再依赖 WebView2/Tauri；Windows 应用清单（DPI、Common Controls 等）由 GPUI 自带嵌入；`apps/desktop/build.rs` 只嵌入 `assets/icon.ico` 与版本资源（本机 `winresource`，非 Windows 宿主交叉构建使用 `windres`）。
- NSIS 当前用户安装到 `%LOCALAPPDATA%\Nexthrum`，无需管理员；安装/升级前结束运行中的 `Nexthrum.exe`，保留 `%APPDATA%\Nexthrum` 数据与凭据管理器条目；卸载清理程序/快捷方式/卸载注册表项并保留用户数据。
- 产物：`Nexthrum_<v>_x64-setup.exe`、`Nexthrum_<v>_x64-portable.zip`、`latest.json`（含 `windows-x86_64` 与 `windows-x86_64-nsis` 条目）。
- 更新：GitHub `latest.json` + minisign（沿用旧 Tauri 通道公钥，见 `apps/desktop/packaging/updater-pubkey.txt`）；校验签名和已签名版本，拒绝降级，启动安装器前重新校验字节。
- **无 Authenticode 签名**（无证书）：发布说明必须提示首次运行 SmartScreen 选择「更多信息 → 仍要运行」；更新签名与 Authenticode 无关。

### macOS
- 仅 Apple Silicon（arm64）、最低 macOS 14.0。`apps/macos/Info.plist` 的 `CFBundleShortVersionString` 必须与 `apps/desktop/Cargo.toml` 的 `package.version` 一致，`CFBundleVersion` 每次发布单调递增（当前 2.1.0 为 `2004`，后续递增）。
- bundle 由 `apps/desktop` 的 Rust 可执行文件构成：`Contents/MacOS/Nexthrum`（无 Swift/UniFFI dylib）、`Contents/Resources/AppIcon.icns`、`Contents/Frameworks/Sparkle.framework`（来自 `apps/macos/Vendor/Sparkle.framework` 2.10.0）。`crates/nexthrum-platform/src/update/macos.rs` 在运行时通过 `dlopen` 加载 `Contents/Frameworks/Sparkle.framework/Versions/B/Sparkle`；编译期不链接 Sparkle、`build.rs` 不输出 `-framework Sparkle` 或 rpath。`Info.plist` 模板保留在 `apps/macos/`，打包时注入当前 SDK 字段 `DTSDKName`。
- **当前 SDK 约束**：发布构建使用 `macos-26` runner / 当前 Xcode SDK；旧 SDK 会让应用在 macOS 26/27 退回旧界面设计。产物校验 `DTSDKName` 主版本 ≥ 26；对齐问题改布局结构，不用固定 offset 补偿。
- 签名使用稳定自签身份 `Nexthrum Local Signing`（保留 `scripts/create-local-signing-identity.sh` 创建的稳定身份，不用 ad-hoc，否则 Keychain 授权与 Sparkle 身份每次重建重置）；**未公证**，首次安装需右键打开或 `xattr -dr com.apple.quarantine`。
- 更新：内嵌 Sparkle 2，`Info.plist` 配置 `SUFeedURL` / `SUPublicEDKey`；`appcast.xml` 使用 EdDSA 签名，DMG 与 Sparkle zip 分目录产出避免同构建号重复归档；产物 `Nexthrum-<v>-arm64.dmg`、`Nexthrum-<v>.zip`。

### 通用发布
- 版本唯一来源：`apps/desktop/Cargo.toml` 的 `package.version` 与 `apps/macos/Info.plist` 的 `CFBundleShortVersionString`；`python3 scripts/check_version.py` 校验一致性及 plist 字段，`--verify-bundle-plist` 可校验打包后的 `DTSDKName`。
- 发布说明只写四段（简介 / 下载文件 / 系统要求 / 本版亮点），模板为 `apps/desktop/packaging/release-body.md`；未签名/未公证提示写在「下载文件」段；不发独立 `*.sig` 资产。
- 完整流程、产物命名与测试版说明以 [`release.md`](release.md) 为准；`.github/workflows/` 与 `scripts/` 已按新工作区组织。当前工作树代码已切换但未正式发布，验证证据仅为本机 macOS（窗口/截图与基准实测），Windows 原生 CI 与真机验收待完成。

## 6. 测试与基准

- Rust：`cargo fmt --all --check`、`cargo test --workspace --locked`、`cargo clippy --workspace --all-targets --locked -- -D warnings`。
- 版本/元数据：`python3 scripts/check_version.py`。
- 领域与存储测试：去重/已读/保留期/DND 跨午夜/搜索/设置兼容、SQLite v1/v2 迁移、旧 schema 补齐、损坏数据库与设置原子替换。
- 运行时测试：凭据迁移与回滚、路径布局、网络策略（隔离/loopback 限制）、命令/事件流、本地 loopback WebSocket mock、并发与错误脱敏。
- 平台纯逻辑测试：托盘菜单映射与标签、通知标识/toast XML、偏好解析与旧键回退、更新清单解析与签名校验（Windows）及状态机；系统原生集成（真实通知、托盘、开机启动、更新）需在对应平台真机验证。
- 存储基准：`crates/nexthrum-storage/examples/benchmark.rs`（1k/50k 固定数据，ABBA 对照与复现见 [`benchmarks/README.md`](benchmarks/README.md)）；流基准：`tools/stream-benchmark/`（本机 loopback，见 [`benchmarks/stream-comparison.md`](benchmarks/stream-comparison.md) 与 [`../tools/stream-benchmark/README.md`](../tools/stream-benchmark/README.md)）。基线与对比数据在 `docs/benchmarks/`。已通过的 workspace 测试与严格检查包括 `cargo test --workspace --locked`、fmt、clippy（`-D warnings`）与 `check_version.py`；目前实机验证来自本机 macOS，Windows x64 GNU 交叉验证不等同于标准 MSVC release，Windows 原生 CI/真机、凭据/通知/系统启动项与真实升级待验收。
- macOS/Windows 打包与真机验收见 [`release.md`](release.md)、[`windows-testing.md`](windows-testing.md)。

## 7. 依赖治理

- `gpui-kit` 固定 `=0.9.0`；升级需同步核对 GPUI/平台依赖与双平台编译，不在文档中维护易过期的补丁版本。
- 平台专属依赖放在 `target.'cfg(...)'.dependencies`；`nexthrum-core` 不引入 UI/OS 框架依赖。
- 新依赖需说明用途并保持锁文件可复现；安全相关更新（签名、TLS、凭据）先跑跨平台测试，再更新 [`release.md`](release.md) 对应说明。
