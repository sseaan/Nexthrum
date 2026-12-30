# Nexthrum 架构设计

## 1. 现状与范围

- **最新已发布版本 2.0.1**：Windows 为 Tauri 2 + React 18，macOS 为 SwiftUI + UniFFI，共用 `nexthrum-core` / `nexthrum-gotify` / `nexthrum-storage`。
- **当前工作树（版本 2.1.0，待签名发布，尚未正式发布）**：Windows 与 macOS 统一为 **Rust + GPUI Kit 0.9.0** 桌面应用（`apps/desktop`），共享运行时与凭据/路径位于 `crates/nexthrum-client`，原生系统集成位于 `crates/nexthrum-platform`。本机 macOS 已完成窗口运行与截图验证；Windows 原生 CI 构建与真机验收仍待完成。迁移状态见 [`gpui-migration.md`](gpui-migration.md)，产品行为见 [`requirements.md`](requirements.md)。

本文件描述当前工作树的分层。2.0.1 的旧宿主适配器（`apps/windows`、Swift/Xcode 工程、`crates/nexthrum-ffi` 与 `tools/uniffi-bindgen`）已从工作树移除；`apps/macos/` 仅保留 `Info.plist`、`AppIcon.icns` 与 `Vendor/Sparkle.framework`；发布与签名规则见 [`release.md`](release.md)。

## 2. 架构图

```text
apps/desktop（GPUI Kit 0.9.0）
        │ Command / Event（async-channel）
crates/nexthrum-client（单 actor 后台运行时、凭据、路径、传输策略）
        ├── nexthrum-core（领域、用例、MessageRepository port、DND/通知策略）
        ├── nexthrum-storage（SQLite repository、迁移、设置文件）
        └── nexthrum-gotify（HTTP API、WebSocket、重连/取消）
crates/nexthrum-platform（原生托盘/菜单栏、通知、开机启动、宿主偏好、更新）
```

`nexthrum-platform` 不访问 SQLite；`apps/desktop` 不直接访问 SQLite、系统凭据或网络，只向运行时发命令并消费事件。

## 3. 模块职责

### `nexthrum-core`
- 领域模型：`AppSettings`、`GotifyMessage`、`MessageListItem`、`MessageSnapshot`、`GotifyApplication`。
- `message_service`：入站消息处理 `receive_message`、快照/搜索、标读、删除、清空；通过 `MessageRepository` port 隔离存储。
- `MessageRepository::save_incoming` 默认组合入库、过期清理与未读计数，事务型仓储可覆盖为单事务实现。
- `message_policy`：免打扰时段（支持跨午夜）、时间解析与通知判断。
- 不依赖 UI、网络或平台路径。

### `nexthrum-gotify`
- Gotify HTTP API（`/version`、`/application`、`/message`）与 WebSocket 客户端、URL 构造、payload 解码。
- 退避重连、停止即取消、连接状态事件（`Connecting` / `Connected` / `Disconnected { reason }`）。
- 类型化 `GotifyError`；`ensure_crypto_provider()` 幂等安装 rustls provider，避免宿主或测试首次 TLS 握手 panic。
- `*_with_client` 变体允许宿主传入受限 HTTP client（如禁用代理/重定向的 loopback 客户端）。

### `nexthrum-storage`
- `SqliteMessageRepository` 与 `StoragePaths`（数据库、设置文件路径由宿主注入）。
- SQLite `PRAGMA user_version` 迁移：
  - v1：兼容未版本化的旧 `messages` 表；`ensure_local_columns` 补齐旧 schema 缺失的 `priority` / `extras` / `read` / `received_at` 并回填。
  - v2：新增单列索引 `idx_messages_received_at(received_at)` 与 `message_stats` 未读计数表；由 insert/delete/read-update 三个触发器维护精确未读数（不暂停触发器），清理/清空同样依靠触发器更新计数。
- 文件数据库在打开时设置 32 MiB `mmap_size` 上限（`:memory:` / 空路径跳过）；同一 fixture 的直接 ABBA 对照证明该上限可改善大库扫描和清理，已采用。对照方法与复现见 [`benchmarks/README.md`](benchmarks/README.md) 与 [`benchmarks/stream-comparison.md`](benchmarks/stream-comparison.md)。
- `save_incoming` 在 IMMEDIATE 事务内完成幂等入库、保留期清理与未读数读取；重复投递保留本地 `read` 与 `received_at`。
- 设置文件采用同目录临时文件 + rename 原子替换；`AppSettings` 对缺省字段应用默认值。

### `nexthrum-client`
- 入口：`Client::start()`（平台数据目录 + 系统凭据库 + 正常网络）、`start_isolated(root)`（内存凭据库、禁用网络，用于 GUI 冒烟/测试）、`start_loopback(root)`（仅允许直连 `127.0.0.1`，无代理/重定向，用于本机流基准）。
- 后台运行时 actor：单线程 Tokio runtime；独占 `SqliteMessageRepository`，串行处理 `Command` 与入站 Gotify 事件；周期性清理过期消息。
- `Command`：`Save`、`Test`、`Reconnect`、`Disconnect`、`Search`、`MarkRead`、`Delete`、`Clear { remote }`、`Shutdown`。
- `Event`：`Loaded`、`Saved`、`SaveFailed`、`Snapshot`、`Search`、`SearchFailed`、`Applications`、`Connection`、`Notify`、`Tested`、`Error`；状态类事件（`Snapshot` / `Search` / `Applications` / `Connection`）在出站队列合并为最新值，避免 UI 阻塞时无界增长。`SaveFailed` / `SearchFailed` 为独立失败事件，UI 不依赖错误文案判断状态，保存失败载荷已做凭据与 URL 脱敏。
- 连接配置：保存成功后先持久化设置，再停止旧连接并按新配置重连或断开；设置保存失败或重连失败返回明确错误，不回滚已保存设置。
- 凭据与路径：Windows 凭据管理器（target `Nexthrum/GotifyClientToken`）、macOS Keychain（service `com.nexthrum.gotify`、account `client-token`）；沿用旧版路径与迁移语义（见第 5 节）。
- 传输策略：`Platform`、`Disabled`、`Loopback127`；错误与日志移除 token 与 URL 明文（`redact_secret` / `redact_urls`）。

### `nexthrum-platform`
- 入口与动作通道：`Platform::new()` 在应用主线程创建托盘/状态栏项、通知代理与更新器，返回 `Action` 接收端；UI 通过 `Action`（打开/设置/显示消息/标读/删除/退出、权限状态、更新状态、错误）响应原生事件。`Platform` 提供 `refresh(snapshot)`、`notify(message)`、`set_autostart`、`request_permission`、`set_preferences`。
- 托盘/菜单栏（`tray-icon`）：
  - Windows 彩色铃铛图标 + 未读红点 + tooltip，左键打开主窗口，右键菜单 `Open Messages / Settings / Quit`；使用固定 GUID 保持系统图标固定状态。
  - macOS 模板图标 + 状态栏未读数标题，菜单展示最近 3 条消息（打开/标读/删除）以及打开消息、设置、退出。
- 通知：纯逻辑部分提供权限状态归一化、标题回退、转义、Windows toast XML 与通知标识（`nexthrum-message:<id>` / `nexthrum-message-<id>-<nonce>`）；原生投递位于 `src/native/`：Windows 注册 AUMID 并挂接 toast 激活回调（解析消息 ID 后发送 `Action::Show(id)`），macOS 通过 `UNUserNotificationCenter` 委托处理授权、展示与点击定位。
- 宿主偏好：`Preferences { theme, language, hide_dock, auto_update }`，独立于 `AppSettings`。Windows 存于注册表 `HKCU\Software\Nexthrum\Preferences`（`Theme`、`Language`、`HideDock`、`AutoUpdate`）；旧 2.0.1 WebView `localStorage` 中的主题和语言**不自动迁移**。macOS 复用原 `UserDefaults` 键 `preferences.language`、`preferences.hideDockIcon`，主题/自动更新使用 `preferences.theme` / `preferences.autoUpdate`，自动更新兼容旧 Sparkle `SUEnableAutomaticChecks` 回退，语言同步 `AppleLanguages`。
- 更新：
  - Windows：读取 GitHub `latest.json`，用内置旧 Tauri 通道的 minisign 公钥校验签名与已签名版本号，拒绝降级；下载后再次校验字节再启动 NSIS 安装器（`/P /UPDATE /R`）。
  - macOS：运行时通过 `dlopen` 加载 bundle 内 `Contents/Frameworks/Sparkle.framework/Versions/B/Sparkle` 并驱动 Sparkle 更新检查（`appcast.xml`，EdDSA 签名）；编译期不链接 Sparkle、无私有 rpath，framework 缺失时返回错误而不崩溃。
  - 状态机：`UpdateState { Idle, Checking, Available, Downloading, Ready, Failed }`；检查/下载/安装不阻塞调用方，完成后发出 `Action`。

### `apps/desktop`
- 基于 GPUI Kit 0.9.0 的统一界面：`src/app.rs` 持有窗口状态、客户端事件/平台动作分发、消息列表/详情/更新横幅/确认弹窗/toast、启动隐藏与关闭到托盘；`src/model.rs` 负责纯 UI 派生（来源统计、筛选、搜索有效性、时间格式）；`src/theme.rs` 提供浅/深色语义配色与窗口选项（400×680，最小 340×420）；`src/i18n.rs` 与 `src/forms.rs` 提供中英文文案。
- `src/forms.rs` 持有设置/引导表单草稿、本地校验与中英文文案，并通过 `FormAction`（`Save`、`Test`、`Skip`、`Advanced`、`Back`、`Permission`、`CheckUpdates`、`Error`）把持久化与平台动作交给 `app.rs`。
- 界面只消费 `nexthrum-client` 的 `Event` 与 `nexthrum-platform` 的 `Action`，不直接打开数据库或调用系统 API。

## 4. 状态与事件流

- 状态权威归后台：未读数与消息列表来自 `Event::Snapshot` / `Event::Search` 的 SQLite 快照；标读、删除、清空与入站消息处理后都推送最新快照，UI 不自行推算未读数。
- 搜索：`Command::Search(query)` 由运行时调用 `search_messages`；空查询恢复完整列表并清除运行时 `active_search`，避免后续入站/变更重复刷新旧查询。运行时内部按代次丢弃过期结果，并在活动搜索期间的消息变化后刷新搜索结果；搜索失败以 `SearchFailed` 通知 UI 结束加载态。
- 保存设置：先写凭据再原子替换设置 JSON；失败时回滚旧凭据并发出带脱敏信息的 `SaveFailed`，UI 仅在收到 `SaveFailed` 时放弃本次待应用偏好，不按文案匹配。
- 清空：`Clear { remote: false }` 只清本地；`Clear { remote: true }` 先调用 Gotify `DELETE /message`，失败则报错且保留本地记录，成功后再清空本地。
- 通知：仅首次入库且 Core `should_notify` 为 true 的消息产生 `Event::Notify`；重连重复投递不重复通知。

## 5. 持久化、凭据与兼容

- 路径沿用旧宿主，升级不丢消息/设置/凭据：
  - Windows：`%APPDATA%\Nexthrum\nexthrum_messages.db`、`%APPDATA%\Nexthrum\nexthrum_data\settings.json`。
  - macOS：`~/Library/Application Support/Nexthrum/nexthrum_messages.db`、`~/Library/Application Support/Nexthrum/settings.json`。
- `settings.json` 只保存非敏感设置；token 不在其中。
- 读取设置时若发现旧明文 `client_token`，写入系统凭据库并将 JSON 中的 token 清空；失败保留明文可继续使用并在下次启动重试。未配置服务器时不读取凭据库，避免首次启动触发钥匙串弹窗。
- 保存设置先写凭据再原子替换 JSON；JSON 写入失败时回滚为旧凭据（回滚失败会在错误中同时报告）。凭据读取失败保留非敏感设置并返回明确错误。
- 宿主偏好独立保存，不进入 `AppSettings`；Windows 使用注册表 `HKCU\Software\Nexthrum\Preferences`，旧 WebView `localStorage` 的主题/语言不自动迁移；macOS 复用原 `UserDefaults` 键（见第 3 节）。
- **备份与回退：** 首次启动新版（会把 v1 迁移为 v2）之前先备份 v1 数据库；旧版本（2.0.1）拒绝打开 v2 数据库，无法就地降级，回退需使用该 v1 备份恢复。

## 6. 平台行为

| 功能 | Windows | macOS |
|---|---|---|
| 界面 | GPUI Kit 0.9.0 | 同一 GPUI 界面 |
| 常驻入口 | 系统托盘图标 + 菜单 | 状态栏项 + 菜单（含最近 3 条消息） |
| 通知 | Windows toast | `UserNotifications`（需系统授权） |
| 开机启动 | 系统启动项 | `SMAppService.mainApp` |
| 凭据 | Windows Credential Manager | Keychain |
| 数据 | `%APPDATA%\Nexthrum` | `Application Support/Nexthrum` |
| 更新 | `latest.json` minisign → NSIS | Sparkle `appcast.xml` EdDSA（运行时 `dlopen`） |
| 宿主偏好 | 注册表 `HKCU\Software\Nexthrum\Preferences` | `UserDefaults` 复用原偏好键 |
| 打包 | NSIS 当前用户安装（`%LOCALAPPDATA%\Nexthrum`） | `.app` + DMG + Sparkle zip |

## 7. 关键约束

- 业务规则只在 `nexthrum-core`；平台差异留在 `nexthrum-client` / `nexthrum-platform`。
- UI 不接触存储与系统凭据；运行时 actor 串行化命令与事件。
- 凭据不写入 JSON；日志与错误不含 token 或带 token 的 URL。
- 迁移向后兼容：旧 schema、旧数据路径、旧凭据与旧更新通道保持可用；签名、SDK 与发布约束见 [`tech-spec.md`](tech-spec.md) 与 [`release.md`](release.md)。
- 2.0.1 旧实现与历史记录见 [`history.md`](history.md)；当前工作树状态与验收范围见 [`gpui-migration.md`](gpui-migration.md)。
