# AGENTS.md — Nexthrum 项目工作指引

## 1. 项目概述

Nexthrum 是连接 Gotify 服务器的桌面消息客户端。

- **当前版本 2.1.0（待签名发布）**：**Rust + GPUI Kit 0.9.0** 统一桌面应用（`apps/desktop`），共享后台运行时在 `crates/nexthrum-client`，原生托盘/通知/开机启动/偏好/更新在 `crates/nexthrum-platform`；尚未正式发布。本机 macOS 已完成窗口运行与截图验证，Windows 原生 CI 构建与真机验收仍待完成。
- **最新已发布版本 2.0.1**：Windows 为 Tauri 2 + React 18 + TypeScript，macOS 为 SwiftUI + UniFFI；在 2.1.0 发布前仍是最新正式版，安装说明见 README。
- **共享内核**：Rust workspace（`crates/`），消息、存储、连接规则只在 `nexthrum-core` / `nexthrum-storage` / `nexthrum-gotify` 实现一次。
- 迁移范围与验收口径见 `docs/gpui-migration.md`。

## 2. 仓库结构

| 路径 | 职责 |
|------|------|
| `apps/desktop/` | Rust + GPUI Kit 0.9.0 客户端、`build.rs`（仅 Windows 图标/版本资源）、图标、NSIS 打包与发布元数据 |
| `apps/macos/` | 仅保留 macOS bundle 输入：`Info.plist`、`AppIcon.icns`、`Vendor/Sparkle.framework` |
| `crates/nexthrum-core/` | 领域模型、用例（`message_service`）、DND/通知策略、`MessageRepository` port。**不得依赖 UI、GPUI 或平台路径** |
| `crates/nexthrum-gotify/` | Gotify HTTP/WebSocket、URL 构造、解码、退避重连、取消、rustls provider |
| `crates/nexthrum-storage/` | SQLite repository、schema migration、设置读写（路径由宿主注入） |
| `crates/nexthrum-client/` | 共享后台运行时 actor、凭据库（Windows Credential Manager / macOS Keychain）、旧路径兼容、传输策略 |
| `crates/nexthrum-platform/` | 托盘/菜单栏、通知、开机启动、宿主偏好、签名更新（Windows `latest.json` / macOS Sparkle） |
| `scripts/` | 版本校验（`check_version.py`）、更新签名（`updater-sign/`）、打包/签名与图标脚本 |
| `tools/stream-benchmark/` | 本机 loopback WebSocket 基准工具 |
| `docs/ devlog/` | 标准文档、基准数据与每日开发日志 |
| `.github/workflows/` | CI、发布与测试版工作流（新 Rust 工作区） |

2.0.1 的旧前端/桥（`apps/windows/`、`apps/macos/` 的 Swift/Xcode 工程、`crates/nexthrum-ffi/`、`tools/uniffi-bindgen/`）已从当前工作树移除，仅存在于已发布版本与历史提交。

## 3. 标准文档

| 文档 | 路径 | 内容 |
|------|------|------|
| 开发需求 | `docs/requirements.md` | 功能需求、用户故事、验收标准 |
| GPUI 迁移 | `docs/gpui-migration.md` | 最终变更范围、当前工作树状态、验收与实测口径 |
| 技术规范 | `docs/tech-spec.md` | 技术栈、目录、分层约束、平台与发布约束、测试 |
| 设计规范 | `docs/design-spec.md` | 统一 GPUI 界面、设置/引导、平台差异与交互 |
| 架构设计 | `docs/architecture.md` | 架构图、runtime/platform 边界、Command/Event、持久化与凭据 |
| 更新历史 | `docs/history.md` | 版本历史、已完成重构与已归档文档去向 |
| 真机测试 | `docs/windows-testing.md` | Windows 真机验收清单、NSIS 安装/卸载/凭据核对 |
| 发布手册 | `docs/release.md` | 版本同步、NSIS/DMG/Sparkle 打包、签名/公证、更新策略、测试版、发布清单 |
| 性能基准 | `docs/benchmarks/README.md`、`tools/stream-benchmark/README.md` | 存储基线、本机 WS 基准与复现方式 |
| 项目说明 | `README.md` / `README.zh.md` | 英文主文档与简体中文版（安装、构建、架构、许可） |
| 开发指南 | `docs/development-guide.md` | 环境搭建、开发流程、代码规范 |
| 开发日志 | `devlog/YYYY-MM-DD.md` | 完成事项 + 待办（先看最新一篇了解进度） |

## 4. 硬性架构约定

1. **业务只在 Core**：消息规则、保留期、DND、搜索与快照先在 `nexthrum-core` 实现；不要在 `nexthrum-client`、`nexthrum-platform` 或 `apps/desktop` 重复编排。
2. **UI 不接触存储与系统接口**：`apps/desktop` 只能通过 `nexthrum-client` 的 `Command`/`Event` 或 `nexthrum-platform` 的动作通道交互，不直接打开 SQLite、读取凭据库或调用网络/更新接口。
3. **后端拥有状态权威**：未读数与消息列表以 SQLite 快照（`Event::Snapshot` / `Event::Search`）为准；UI 不得自行递增未读数或猜测变更结果。`Clear { remote }` 本地清空与服务器删除分离，服务器失败必须报错且保留本地记录。
4. **凭据不进 JSON**：Windows token 存 Windows Credential Manager（`Nexthrum/GotifyClientToken`），macOS 存 Keychain（service `com.nexthrum.gotify` / account `client-token`），实现位于 `crates/nexthrum-client/src/credential.rs`；`settings.json` 只放非敏感字段，日志与错误必须移除 token 与 URL 明文。
5. **运行时串行化**：`nexthrum-client` 的单 actor 独占 SQLite，串行处理命令与入站流事件；`Client::send` 不阻塞 UI。设置持久化成功后即使重连失败也保留新设置并返回明确错误。
6. **保留旧数据、偏好与旧凭据兼容**：数据路径与格式沿用 2.0.1（Windows `%APPDATA%\Nexthrum` 与 `nexthrum_data\settings.json`，macOS Application Support/Nexthrum 与 Keychain 标识）；Windows 偏好存注册表 `HKCU\Software\Nexthrum\Preferences`，旧 WebView `localStorage` 中的主题/语言不自动迁移；macOS 复用原 `UserDefaults` 偏好键；旧明文 token 迁移必须幂等且写入失败可重试，凭据写入失败不得破坏已有设置。
7. **迁移要向后兼容**：新增列/索引必须走 `PRAGMA user_version` migration，并兼容早期 schema 缺列（参考 `ensure_local_columns`）；v2 使用单列 `idx_messages_received_at(received_at)`、`message_stats` 与 insert/delete/read update 触发器（不暂停触发器）；未来 schema 版本拒绝打开。回退旧版前需先备份当前数据库，在备份完成前不要用旧版打开 v2 数据库。
8. **macOS 签名与更新**：使用 `scripts/create-local-signing-identity.sh` 建立稳定自签身份（不要退回 ad-hoc，否则 Keychain 授权与 Sparkle 身份每次重建都会重置）；Sparkle 位于 `apps/macos/Vendor/Sparkle.framework` 并复制到 bundle 的 `Contents/Frameworks`，由运行时通过 `dlopen` 加载（非编译期链接）；`CFBundleVersion` 每次发布必须递增。
9. **GPUI 界面统一走组件与主题**：使用 `apps/desktop/Cargo.toml` 中精确锁定的 `gpui-kit = "=0.9.0"` 组件与主题语义色；不硬编码主题颜色或复制控件样式；界面文案中英双语，不用本地化字符串做逻辑判断。
10. **不要用固定 offset 做视觉对齐**：字形留白随链接 SDK 变化，实测同一 `offset` 在不同 SDK 下会反向偏移；对齐问题要改布局结构，不补贴偏移量。
11. **macOS 发布必须用当前 SDK**：发布/打包构建跑在 `macos-26` runner（`macos-14` 已停止支持且只带 macOS 14 SDK，产物在新系统上会退回旧界面）；校验产物 `Info.plist` 的 `DTSDKName` 主版本 ≥ 26。
12. **Windows 打包使用 NSIS**：安装器脚本为 `apps/desktop/packaging/windows/nexthrum.nsi`；Windows 应用清单由 GPUI 自带嵌入，`apps/desktop/build.rs` 只嵌入图标与版本资源；当前用户安装到 `%LOCALAPPDATA%\Nexthrum`，卸载保留 `%APPDATA%\Nexthrum` 与 Credential Manager 条目。
13. **发布说明只写四段**：简介 / 下载文件用途 / 系统要求 / 本版亮点；未签名与未公证提示写在「下载文件」段。模板见 `apps/desktop/packaging/release-body.md`，每次发版同步文件名版本号。
14. **发布变更先读手册**：版本号唯一来源为 `apps/desktop/Cargo.toml` 的 `package.version`，并与 `apps/macos/Info.plist` 的 `CFBundleShortVersionString` 保持一致（`python3 scripts/check_version.py` 校验）；`CFBundleVersion` 必须递增（当前 2.1.0 为 2004）。已解除 2.0.1 迁移期冻结，当前发布准备版本为 2.1.0；签名/公证/更新与产物命名见 `docs/release.md`。
15. **发布产物固定**：`Nexthrum_<v>_x64-setup.exe`、`Nexthrum_<v>_x64-portable.zip`、`Nexthrum-<v>-arm64.dmg`、`Nexthrum-<v>.zip`、`latest.json`、`appcast.xml`；不要上传独立 `*.sig`。

## 5. 开发流程

1. **动手前**：读 `devlog/` 最新日志 + `docs/gpui-migration.md` 与相关标准文档；修改功能前先更新对应文档。
2. **开发中**：
   - 新 Core 用例：写 `MessageRepository` port 方法 → 用例函数 → 契约测试
   - 新运行时命令/事件：在 `crates/nexthrum-client` 实现并串行化 → 更新 `docs/architecture.md` 的接口说明
   - 新平台能力：在 `crates/nexthrum-platform` 封装原生 API 与动作 → `apps/desktop` 只做展示/动作转发
   - 新设置项：`AppSettings`（core）+ 表单与校验（`apps/desktop`）+ README/文档；宿主本机偏好放 `Preferences`，凭据类字段走凭据模块
   - 界面组件：遵循 `docs/design-spec.md`，使用 `gpui-kit` 组件与主题，不直接拼后端状态
3. **提交前必须跑**（在仓库根执行）：

```bash
cargo fmt --all --check
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
python3 scripts/check_version.py
```

涉及打包、签名、macOS/Windows 平台集成或发布时，按 `docs/release.md` 与 `docs/windows-testing.md` 验证；存储/流改动可按 `docs/benchmarks/README.md` 复测基准。

4. **收尾**：更新 `devlog/YYYY-MM-DD.md`（完成事项 + 待办）。

## 6. 代码风格

- **Rust**：`rustfmt` 默认格式、`log` 分级日志、错误用 `String`/明确分类而不吞错；涉及凭据与 URL 的日志/错误必须脱敏。
- **平台边界**：`nexthrum-core` 保持无 UI/平台依赖；系统原生调用限定在 `nexthrum-client`（凭据/路径/传输）与 `nexthrum-platform`（托盘/通知/启动项/偏好/更新）。
- **界面**：优先 `gpui-kit` 原生控件与主题 Token；中英文案由 UI 层维护；可访问性标签、焦点态与键盘操作不省略。
- **测试**：新业务规则补 Core/存储契约测试；迁移必须包含旧 schema 与旧数据兼容用例；凭据/路径/网络策略改动补不触真实系统凭据的单元或隔离测试。

## 7. 数据位置

- Windows：SQLite `%APPDATA%\Nexthrum\nexthrum_messages.db`，设置 `%APPDATA%\Nexthrum\nexthrum_data\settings.json`，token 在 Credential Manager（`Nexthrum/GotifyClientToken`）
- macOS：SQLite 与设置位于 `~/Library/Application Support/Nexthrum/`（`nexthrum_messages.db`、`settings.json`），token 在 Keychain（`com.nexthrum.gotify` / `client-token`）
- 宿主偏好（主题、语言、隐藏程序坞图标、自动检查更新）按本机保存，不进入 `AppSettings`：Windows 在注册表 `HKCU\Software\Nexthrum\Preferences`（旧 WebView `localStorage` 主题/语言不迁移）；macOS 复用原 `UserDefaults` 键 `preferences.language` / `preferences.hideDockIcon`，主题/自动更新另用 `preferences.theme` / `preferences.autoUpdate`（兼容旧 Sparkle `SUEnableAutomaticChecks`）并同步 `AppleLanguages`
- 调试日志：`RUST_LOG=debug cargo run -p nexthrum`

## 8. Git 约定

```
<type>(<scope>): <subject>
```

`feat` / `fix` / `docs` / `refactor` / `test` / `chore`

**不要提交**：`target/`、`dist/`、`*.db`、`.env*`、`.DS_Store`、`screenshot/`、`__pycache__/`。
