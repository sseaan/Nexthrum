# Nexthrum 开发指南

## 1. 项目现状

- **最新已发布版本 2.0.1**：Windows 为 Tauri/React，macOS 为 SwiftUI + UniFFI；安装说明见 README。
- **当前工作树**：代码已切换到 Rust + **GPUI Kit 0.9.0** 桌面应用（`apps/desktop`），共享运行时/凭据/路径在 `crates/nexthrum-client`，原生系统集成在 `crates/nexthrum-platform`。版本号 2.1.0（待签名发布，尚未正式发布）；本机 macOS 已完成窗口运行与截图验证，Windows 原生 CI 构建与真机验收仍待完成。

开始前先读 [`gpui-migration.md`](gpui-migration.md)、最新 `devlog/` 与 [`requirements.md`](requirements.md)、[`architecture.md`](architecture.md)、[`tech-spec.md`](tech-spec.md)、[`design-spec.md`](design-spec.md)；发布/签名见 [`release.md`](release.md)。

## 2. 仓库导航

```text
apps/desktop/            Rust + GPUI Kit 0.9.0 客户端、build.rs、图标、NSIS/发布元数据
apps/macos/              保留的 macOS bundle 输入：Info.plist、AppIcon.icns、Vendor/Sparkle.framework
crates/nexthrum-core/    领域模型、用例、DND/通知策略、MessageRepository port
crates/nexthrum-gotify/  Gotify HTTP/WebSocket、重连、取消
crates/nexthrum-storage/ SQLite repository、schema migration、设置读写
crates/nexthrum-client/  共享后台运行时、凭据、路径、传输策略
crates/nexthrum-platform/ 托盘/菜单栏、通知、开机启动、偏好、更新
scripts/                 版本校验、更新签名（updater-sign/）、打包/签名与图标脚本
tools/stream-benchmark/  本机 loopback WebSocket 基准
docs/  devlog/           规范文档、基准与每日开发日志
```

2.0.1 的旧前端与桥（`apps/windows`、`apps/macos` 的 Swift/Xcode 源码、`crates/nexthrum-ffi`、`tools/uniffi-bindgen`）已从当前工作树移除；`apps/macos/` 仅保留 `Info.plist`、`AppIcon.icns` 与 `Vendor/Sparkle.framework`。

## 3. 开发环境

### 依赖与本机工具
- Rust stable（当前实测 Rust 1.99.1）；Windows 使用 MSVC 工具链与 Visual Studio C++ Build Tools（含 Windows SDK），macOS 使用 Apple Silicon 与 Xcode 26+（当前 SDK）。
- 不再需要 Node.js、npm、WebView2、UniFFI 或 Xcode 应用工程。
- Python 3 用于 `scripts/check_version.py` 等版本/打包辅助脚本；Windows 构建安装包需要 NSIS。
- `apps/desktop/Cargo.toml` 将 `gpui-kit` 固定为 `=0.9.0`；平台依赖位于 `nexthrum-client` / `nexthrum-platform` 的 target 配置中。
- Windows 应用清单由 GPUI 嵌入；`apps/desktop/build.rs` 仅嵌入 `assets/icon.ico` 与版本资源（非 Windows 宿主交叉构建使用 `windres`）。macOS 不编译期链接 Sparkle，而是在运行时从 `.app` 的 `Contents/Frameworks/Sparkle.framework` 通过 `dlopen` 加载。

### 运行与构建
```bash
cargo build -p nexthrum                 # 调试二进制：target/debug/nexthrum
cargo run -p nexthrum                   # 本地运行
RUST_LOG=debug cargo run -p nexthrum    # 输出分级日志
cargo build --release -p nexthrum       # 发布构建二进制
```

- 本地冒烟：`cargo run -p nexthrum -- --smoke-test`（隔离临时数据、内存凭据、禁用网络）、`--smoke-demo`（同时注入演示消息）、`--settings`（直接打开设置页）；`--smoke-timeout-ms <ms>` 可调整冒烟等待时间。
- 平台打包、签名与发布流程见 [`release.md`](release.md)：Windows 使用 NSIS 当前用户安装器，macOS 打包成 `.app`（纯 Rust 可执行文件 + 运行时加载的 `Sparkle.framework` + `Info.plist`）。
- 数据/凭据调试：沿用 2.0.1 路径，见第 6 节；重置首次运行状态时退出应用后删除对应数据目录与系统凭据。

### 检查与测试
```bash
cargo fmt --all --check
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
python3 scripts/check_version.py
```

- `scripts/check_version.py` 校验 `apps/desktop/Cargo.toml` 与 `apps/macos/Info.plist` 的版本/元数据一致性（`--verify-bundle-plist` 用于校验打包后的 `DTSDKName` 等）。
- 基准：存储基准见 `crates/nexthrum-storage/examples/benchmark.rs`（用法与基线见 [`docs/benchmarks/README.md`](benchmarks/README.md)）；流基准见 [`tools/stream-benchmark/README.md`](../tools/stream-benchmark/README.md)（`tools/stream-benchmark/run.sh --mode baseline|new|both`）。目前实测记录仅来自本机 macOS，Windows 原生 CI 与真机验收仍待完成。
- Windows 真机验收清单见 [`windows-testing.md`](windows-testing.md)；macOS 需在真机验证通知授权/点击定位、菜单栏、开机启动、Sparkle 更新与签名。
- `.github/workflows/` 与 `scripts/` 已按新工作区组织，打包与签名命令见 [`release.md`](release.md)；迁移状态与验收口径见 [`gpui-migration.md`](gpui-migration.md)。

### macOS 签名与 SDK 约束（摘要，详见 release.md）
- 使用 `scripts/create-local-signing-identity.sh` 创建的稳定自签身份 `Nexthrum Local Signing`，不要退回 ad-hoc；无 Apple Developer 账号，不公证。
- 发布/打包构建使用当前 SDK（`macos-26` runner），产物校验 `DTSDKName` 主版本 ≥ 26；旧 SDK 会导致新系统退回旧界面。
- `CFBundleVersion` 每次发布递增；Sparkle 更新清单 `appcast.xml` 使用 EdDSA 签名（密钥经显式文件传入，不导入钥匙串）。
- 不要用固定 offset 做视觉对齐，字形留白随 SDK 变化。

## 4. 代码边界与约定

- **业务只在 Core**：消息规则、保留期、DND、搜索、快照先在 `nexthrum-core` 实现；新增端口方法需更新 `MessageRepository` 并补契约测试。
- **运行时**：`nexthrum-client` 的单 actor 独占 SQLite，串行化命令与入站事件；UI 只发 `Command`、消费 `Event`。设置先持久化再重连，重连失败保留新设置并返回明确错误。
- **平台**：系统托盘/菜单栏、通知、开机启动、偏好与更新放在 `nexthrum-platform`；原生 API 错误显式返回，不吞错。宿主偏好放 `Preferences`（本机保存），不进入共享 `AppSettings`。
- **存储**：schema 变更必须走 migration 并兼容旧 schema/路径；v2 的未读计数由 `message_stats` 上的 insert/delete/read update 触发器维护（不暂停触发器）。回退旧版前需先备份当前数据库，在备份完成前不要用旧版打开 v2 数据库。
- **安全**：token 只通过系统凭据库或内存凭据库流转；日志/错误不得包含 token 或带 token 的 URL；服务器删除失败不得清空本地。
- **界面**：遵循 `docs/design-spec.md`，复用 `gpui-kit` 组件与主题语义色；文案中英双语，不在业务逻辑里比较本地化字符串。UI 是缓存，权威状态以运行时快照为准。
- **设置项**：新增时同时更新 `AppSettings`（core）、表单/校验（`apps/desktop`）、README 与相关文档；平台专属项放 `Preferences`；凭据类字段走凭据模块。

## 5. 开发流程

1. 动手前读最新 `devlog/` 与相关标准文档；涉及需求/行为变更先更新对应文档。
2. 新增/修改 Core 用例：写入 `MessageRepository` port → 用例函数 → 契约测试；同步 `docs/architecture.md` 的命令/事件或接口说明。
3. 新增平台动作或运行时命令：在 `nexthrum-client` / `nexthrum-platform` 边界内实现并补单元/集成测试，`apps/desktop` 只做展示与动作转发；更新 `docs/architecture.md`。
4. 完成后在当日 `devlog/YYYY-MM-DD.md` 记录完成事项、实际验证结果与遗留问题。
5. Git 提交格式：`<type>(<scope>): <subject>`（`feat` / `fix` / `docs` / `refactor` / `test` / `chore`）。不要提交 `target/`、`dist/`、`*.db`、`.env*`、`.DS_Store`、`screenshot/` 等构建或本地产物。

## 6. 数据与凭据位置

- Windows：`%APPDATA%\Nexthrum\nexthrum_messages.db`、`%APPDATA%\Nexthrum\nexthrum_data\settings.json`；token 在 Windows Credential Manager（目标 `Nexthrum/GotifyClientToken`）。
- macOS：`~/Library/Application Support/Nexthrum/nexthrum_messages.db`、`~/Library/Application Support/Nexthrum/settings.json`；token 在 Keychain（service `com.nexthrum.gotify`，account `client-token`）。
- 宿主偏好：Windows 存于注册表 `HKCU\Software\Nexthrum\Preferences`（`Theme`、`Language`、`HideDock`、`AutoUpdate`），旧 2.0.1 WebView `localStorage` 中的主题和语言不会自动迁移；macOS 复用原 `UserDefaults` 键 `preferences.language` / `preferences.hideDockIcon`，主题/自动更新使用 `preferences.theme` / `preferences.autoUpdate`（自动更新兼容旧 Sparkle `SUEnableAutomaticChecks` 回退）并同步 `AppleLanguages`。
- 回退旧版前需先备份 `nexthrum_messages.db`；备份完成前不要用旧版打开 v2 数据库。
