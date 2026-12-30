# GPUI 迁移计划

> 状态：当前工作树已完成代码切换到 **Rust + GPUI Kit 0.9.0**，版本号已同步为 **2.1.0**（待签名发布，尚未正式发布）；最新已发布版本仍为 2.0.1（Windows Tauri/React、macOS SwiftUI）。workspace 测试与严格检查通过；本机 macOS arm64 已完成真实构建、未签名打包 smoke、隔离截图与窗口验证。Windows x64 GNU 已完成真实交叉 clippy、PE 链接及便携/NSIS 打包验证，但该产物不等同于标准 MSVC release；Windows 原生 CI/真机、凭据/通知/系统启动项与真实升级验收仍待完成。

## 目标与结果

- 两个平台客户端统一为 Rust + GPUI，新应用位于 `apps/desktop`；旧 Tauri/React、SwiftUI/Xcode 与 UniFFI 桥已从工作树移除。
- `crates/nexthrum-client`：共享后台运行时、凭据与路径。
- `crates/nexthrum-platform`：托盘/菜单栏、通知、开机启动、宿主偏好与更新。
- 复用 `crates/nexthrum-core`、`crates/nexthrum-storage`、`crates/nexthrum-gotify`。
- 保留数据与升级兼容：数据库、设置与凭据路径/格式沿用 2.0.1；SQLite v2 新增单列 `idx_messages_received_at(received_at)`、`message_stats` 未读计数表（insert/delete/read update 触发器维护）。首次启动新版之前先备份 v1 数据库；旧版本（2.0.1）拒绝打开 v2 数据库，无法就地降级，回退需用该备份恢复。
- SQLite 文件数据库设置 32 MiB `mmap_size` 上限：同一 fixture 的直接 ABBA 对照证明该上限可改善大库扫描和清理，已采用（对照与复现见 [`benchmarks/README.md`](benchmarks/README.md) 与 [`benchmarks/stream-comparison.md`](benchmarks/stream-comparison.md)）。
- 宿主偏好：新版 Windows 主题/语言使用注册表，旧 2.0.1 WebView `localStorage` 中的主题与语言不自动迁移；macOS 复用原 `UserDefaults` 偏好键。
- 旧版更新通道保持可用：Windows minisign `latest.json` + NSIS，macOS Sparkle `appcast.xml`。

## 基准与实测口径

- 存储基准：`crates/nexthrum-storage/examples/benchmark.rs`，固定 1k 与 50k 消息数据集。
- 流基准：`tools/stream-benchmark/` 本机 loopback WebSocket 负载。
- 原始/对比数据在 `docs/benchmarks/`，复现与对照说明见 [`benchmarks/README.md`](benchmarks/README.md)、[`benchmarks/stream-comparison.md`](benchmarks/stream-comparison.md) 与 [`../tools/stream-benchmark/README.md`](../tools/stream-benchmark/README.md)。
- 存储 32 MiB `mmap_size` 上限经同一 fixture 的直接 ABBA 对照验证，已采用。
- 已完成的验证来自本机 macOS（arm64、部署目标 14.0、SDK 27.3）与 Windows x64 GNU 交叉构建；Windows 原生 CI/真机、凭据/通知/系统启动项及真实升级仍待验收，未验证项保持待验收。

## 最终变更范围（按模块拆分）

1. `docs(plan)`：迁移契约与计划。文件：`docs/gpui-migration.md`、`docs/requirements.md`。
2. `test(perf)`：固定 1k/50k 存储基准、本机 WS 基准与基线数据。文件：`crates/nexthrum-storage/examples/benchmark.rs`、`tools/stream-benchmark/**`、`docs/benchmarks/**` 基线；涉及存储或工具清单时同步 `Cargo.toml`/`Cargo.lock`。
3. `perf(storage)`：按基准优化存储。文件：`crates/nexthrum-storage/**`（v2 migration、索引、`message_stats`/触发器、32 MiB `mmap_size` 上限、事务化 `save_incoming`）、`crates/nexthrum-core/src/message_service.rs`（`MessageRepository::save_incoming` 端口/用例）及必要的 `crates/nexthrum-storage/Cargo.toml`；保持消息语义与旧数据兼容；32 MiB 映射上限以同一 fixture 直接 ABBA 对照验证（链接见 [`benchmarks/README.md`](benchmarks/README.md) 与 [`benchmarks/stream-comparison.md`](benchmarks/stream-comparison.md)）。
4. `feat(client)`：Rust 共享运行时与平台适配。文件：`crates/nexthrum-client/**`（运行时、凭据、路径、传输策略）、`crates/nexthrum-platform/**`（托盘、通知、开机启动、偏好、更新）、`crates/nexthrum-gotify/**`（受控 HTTP client `*_with_client` 等）、根 `Cargo.toml`/`Cargo.lock`（加入新成员并移除旧 Tauri/FFI 工作区成员）。
5. `feat(ui)`：GPUI 界面。文件：`apps/desktop/**`（`nexthrum` 入口、视图、表单、主题、i18n、资源）及根 `Cargo.toml`/`Cargo.lock`（GPUI 依赖）。
6. `build(desktop)`：双平台打包、CI 与旧前端/桥清理。文件：`.github/workflows/**`、`scripts/**`、`apps/desktop/packaging/**`、根 `Cargo.toml`/`Cargo.lock`；删除 `apps/windows/**`、`crates/nexthrum-ffi/**`、`tools/uniffi-bindgen/**`，仅删除 `apps/macos/**` 下的 Swift/Xcode 工程、源码与测试，不删除 `apps/macos/Info.plist`、`apps/macos/AppIcon.icns`、`apps/macos/Vendor/Sparkle.framework`。
7. `docs(perf)`：最终性能数据与对比结果（`docs/benchmarks/**`，说明见 [`benchmarks/README.md`](benchmarks/README.md) 与 [`benchmarks/stream-comparison.md`](benchmarks/stream-comparison.md)）、实测记录（本机 macOS 真实构建/截图与 Windows x64 GNU 交叉验证；Windows 原生待验收）、使用/架构/发布文档、`AGENTS.md` 与 `devlog/YYYY-MM-DD.md`。

## 验收口径

- 最终验收覆盖双平台构建与打包、旧版数据升级、功能回归与基准复测。
- 当前工作树代码切换已完成、版本同步为 2.1.0，待签名发布（尚未正式发布）；已有证据为本机 macOS 真实构建/未签名打包 smoke/隔离截图及基准实测，Windows x64 GNU 交叉 clippy/PE 链接/便携与 NSIS 打包（不等同于标准 MSVC release）；Windows 原生 CI/真机、凭据/通知/系统启动项与真实升级仍待验收。
- 旧前端/桥删除后，文档与脚本不再引用已删除路径；未执行项保持待验收。
