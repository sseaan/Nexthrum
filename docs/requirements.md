# Nexthrum 产品需求

## 1. 产品定位

Nexthrum 是 Gotify 桌面消息客户端，连接用户配置的 Gotify 服务器，实时接收消息并在本机展示和通知。产品面向 Windows 与 macOS，使用统一的 Rust + GPUI 桌面界面与共享 Rust 内核，系统集成遵循各平台习惯。

## 2. 平台与实现状态

| 平台 | 2.0.1 正式版（最新已发布旧前端） | 当前工作树（Rust + GPUI，2.1.0 待发布） |
|---|---|---|
| Windows | Tauri 2 + React 18/TypeScript；NSIS 安装器 | Rust + GPUI Kit 0.9.0（`apps/desktop`）；共享运行时、凭据与路径在 `crates/nexthrum-client`；托盘/通知/开机启动/偏好/更新在 `crates/nexthrum-platform`；NSIS 安装器 |
| macOS | SwiftUI + UniFFI；Sparkle 更新 | Rust + GPUI Kit 0.9.0（`apps/desktop`）与同一共享运行时/平台层；Apple Silicon（arm64），最低 macOS 14.0；保留 `apps/macos/Info.plist`、`AppIcon.icns`、`Vendor/Sparkle.framework` |

2.0.1 是最新已发布版本，旧前端（Tauri/React、SwiftUI/Xcode、UniFFI 桥）已从工作树移除。工作树代码切换已完成，版本号已同步为 2.1.0，处于签名发布准备中，**尚未正式发布**。本机 macOS 已完成窗口运行与截图验证；Windows 原生 CI 构建与真机验收仍待完成。迁移范围、基准与验收见 `docs/gpui-migration.md`；发布与签名见 `docs/release.md`。

## 3. 核心需求

### 3.0 消息搜索

- 消息列表提供搜索框，按**标题与正文**做不区分大小写的子串匹配（`%`、`_` 按普通字符处理）。
- 搜索在本地 SQLite 中执行，最多返回 500 条；未读计数始终显示全局值，不随搜索变化。
- 输入停顿 250ms 后才发起查询，过期请求结果必须丢弃；清空搜索立即恢复完整列表与来源筛选。
- 无匹配时显示明确的空状态并带出查询词。

### 3.0.1 首次运行引导

- 未配置服务器时展示引导页，说明需要填写服务器地址与客户端令牌，并指出令牌在 Gotify 网页端 *Clients* 获取。
- 引导页提供连接测试、保存并连接、暂时跳过与进入完整设置四类操作；保存成功后自动进入消息列表。
- 不得因访问钥匙串而阻塞首次启动：未配置时不读取系统凭据。

### 3.1 Gotify 连接与更新
- 配置一个 Gotify Server URL 与 Client Token，提供连接测试并清晰显示成功、鉴权失败、网络失败等结果。
- 通过 Gotify WebSocket 实时接收消息；连接中断后自动恢复，并显示连接状态（未连接 / 正在连接 / 已连接，不仅靠颜色）。
- 修改或清空连接配置后，旧连接必须按新配置重连或断开；设置持久化成功后即使重连失败也保留新设置并返回明确错误。
- 桌面端启动后按偏好自动检查更新；发现新版本以非阻塞横幅显示「下载更新 / 立即重启 / 暂不更新」，也可在设置页手动检查。
- 更新包必须带有效签名，校验失败不得安装；离线、清单缺失或失败的提示不阻塞正常使用；保留旧版更新通道与升级路径。

### 3.2 消息管理
- 消息去重：按 Gotify message ID 幂等更新；重复投递保留本地已读状态与首次收到时间，不重复触发新消息通知。
- 支持按 Gotify App 来源筛选；消息支持查看详情、复制内容、标记已读、删除单条和清空本地消息。
- 清空本地记录与删除服务器端记录是不同操作；选择同步删除时，服务器失败必须明确报错并保留本地记录，不得静默报告成功。
- 展示未读数量；消息变更后计数必须一致，未读数与列表来自运行时权威快照。

### 3.3 通知与免打扰
- 新消息默认发送系统原生通知；用户可在系统权限中控制授权，应用内显示通知权限状态并提供管理入口。
- Windows 使用 toast 激活回调、macOS 使用 `UserNotifications` 通知标识；点击通知打开主界面并尽可能定位对应消息。
- 免打扰时段内不发送通知，但仍接收和保存消息；支持跨午夜时间范围（默认 22:00–08:00）。
- 通知标题优先使用消息标题，空标题回退为本地化默认标题；正文显示消息摘要。

### 3.3.1 窗口与外观
- 窗口为竖版：默认 400×680，最小 340×420，可缩放；消息是单列时间流。
- 标题栏高 34px：Windows 自绘最小化 / 最大化-还原 / 关闭，支持双击标题栏最大化；macOS 使用透明原生标题栏与交通灯位置。拖动区与按钮区互不干扰。
- 外观支持跟随系统 / 白天 / 深色，在设置中切换并持久化；主题只通过语义色 Token 实现。
- 消息头部固定重新连接（图标）、主题切换（图标）、设置（纯文字，**不使用**齿轮图标）三个动作。

### 3.4 常驻与生命周期
- Windows 提供系统托盘入口：未读红点、tooltip 与菜单（打开消息、设置、退出），左键点击打开主窗口。
- macOS 提供状态栏入口：未读计数与最近 3 条消息菜单（打开、标读、删除），并提供打开消息、设置、退出。关闭最后一个主窗口后连接继续运行，明确退出才结束应用。
- macOS 可隐藏程序坞图标（`.accessory` 策略，同时从 ⌘-Tab 移除），隐藏后仅通过菜单栏访问；偏好持久化，启动时直接停在菜单栏而不弹主窗口。
- 支持登录时启动、启动时隐藏、最小化/关闭到托盘等窗口行为；关闭窗口不应意外终止后台连接，用户可通过明确退出结束应用。
- 开机启动（Windows 启动项 / macOS `SMAppService.mainApp`）失败时返回明确错误，不回滚已保存的服务器配置或凭据。

### 3.5 设置
- 设置页分组包含：服务器连接（Server URL、Client Token、测试连接）；启动与窗口（登录时启动、启动时隐藏、最小化到托盘）；历史与免打扰（消息保留天数 1–365，默认 7；DND 开始/结束时间，默认 22:00–08:00）；外观（主题、语言、隐藏程序坞图标）；通知（权限状态与管理入口）；更新（自动检查更新、检查更新按钮、上次检查时间）。
- 设置保存失败必须保留旧配置并向用户显示错误；宿主偏好保存/应用失败单独报告，不破坏已保存的服务器配置或凭据。
- 宿主偏好按本机保存，不进入共享 `AppSettings`：
  - Windows 使用注册表 `HKCU\Software\Nexthrum\Preferences`（`Theme`、`Language`、`HideDock`、`AutoUpdate`）。2.0.1 Windows WebView `localStorage` 中的主题和语言**不会自动迁移**，新版按默认偏好启动。
  - macOS 复用原 `UserDefaults` 键 `preferences.language`、`preferences.hideDockIcon`；主题和自动更新使用 `preferences.theme` / `preferences.autoUpdate`（自动更新兼容旧 Sparkle `SUEnableAutomaticChecks` 回退），语言选择同步 `AppleLanguages`。

## 4. 非功能需求
- 本地消息使用 SQLite；schema 通过 `PRAGMA user_version` 事务迁移，兼容旧 `messages` 表缺列与未版本化数据库，拒绝打开未来 schema 版本。
- 当前 SQLite schema v2：新增单列 `idx_messages_received_at(received_at)` 索引、`message_stats` 精确未读计数表（由插入/删除/已读更新触发器维护，不暂停触发器）。`save_incoming` 在单一 IMMEDIATE 事务中完成入库、过期清理与未读计数。
- **回退约束：** schema v2 比 2.0.1 的数据库 schema 更新；回退旧版前需先备份当前数据库，在备份完成前不要用旧版打开 v2 数据库。
- 平台数据路径与 2.0.1 兼容：Windows `%APPDATA%\Nexthrum`（`nexthrum_messages.db`、`nexthrum_data\settings.json`）；macOS `~/Library/Application Support/Nexthrum/`（`nexthrum_messages.db`、`settings.json`）。迁移不得丢失既有消息、设置与凭据。
- Rust 核心逻辑可独立测试，不依赖 GPUI、平台路径、SQLite 具体实现或网络客户端。
- 客户端统一使用 Rust + GPUI：界面在 `apps/desktop`，共享运行时/凭据/路径在 `crates/nexthrum-client`，系统集成在 `crates/nexthrum-platform`；系统原生 API 经 Rust 平台层调用。
- 凭据保存在 Windows Credential Manager（`Nexthrum/GotifyClientToken`）或 macOS Keychain（`com.nexthrum.gotify` / `client-token`），`settings.json` 不含 token，日志/错误脱敏；旧明文 token 幂等迁移，写入失败可重试且不破坏已有设置。
- 性能基准位于 `crates/nexthrum-storage/examples/benchmark.rs`（1k/50k 消息）与 `tools/stream-benchmark/`（本机 loopback WS），原始与对比数据在 `docs/benchmarks/`，存储基线/复现见 `docs/benchmarks/README.md`，流基准复现见 `tools/stream-benchmark/README.md`；目前实测记录仅来自本机 macOS，Windows 原生 CI 构建与真机验收仍待完成。
- 发行格式与签名策略见 `docs/release.md`：Windows NSIS 当前用户安装包、macOS arm64 最低 14.0、稳定自签身份与 Sparkle 更新；Windows 无 Authenticode、macOS 无公证。

## 5. 暂不纳入范围

多服务器、富文本渲染、复杂优先级规则。需另行评估并更新需求。

## 6. 验收要点

- 两个平台均能配置、验证并连接 Gotify，断线可恢复。
- 新消息可靠落库，列表、已读状态和未读计数一致。
- DND、保留期、删除与清空行为符合上述定义。
- UI 使用 Rust + GPUI，通知、托盘/菜单栏入口、启动项与更新采用原生系统能力（经 `nexthrum-platform` 适配）；当前工作树版本为 2.1.0，待签名发布，尚未正式发布。
- Windows 与 macOS 既有用户数据、配置和凭据在迁移及升级后兼容；失败结果明确反馈；回退旧版前先备份数据库。
- 双平台构建/打包、旧数据升级、功能回归与基准复测按 `docs/gpui-migration.md` 执行；本机 macOS 窗口截图验证与基准实测已完成，Windows 原生 CI 与真机验收仍待完成。
