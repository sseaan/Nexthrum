## 简介

Nexthrum 是连接 Gotify 服务器的桌面消息客户端：Windows 与 macOS 统一使用 Rust + GPUI 原生界面，共享同一套 Rust 内核（消息、存储、连接规则只实现一次）。消息实时到达，支持按来源筛选与搜索，未读数以本地 SQLite 快照为准。

## 下载文件

| 文件 | 用途 |
|---|---|
| `Nexthrum_2.1.0_x64-setup.exe` | Windows 安装包，按当前用户安装，无需管理员权限 |
| `Nexthrum_2.1.0_x64-portable.zip` | Windows 便携版，解压后双击 `Nexthrum.exe` 直接运行 |
| `Nexthrum-2.1.0-arm64.dmg` | macOS（Apple Silicon）安装镜像，打开后拖入「应用程序」 |
| `Nexthrum-2.1.0.zip` | macOS 应用包压缩版，供 Sparkle 自动更新使用 |
| `latest.json`、`appcast.xml` | 更新清单，由应用自动读取，无需手动下载 |

> Windows 安装包未做 Authenticode 签名，首次运行若出现 SmartScreen 提示，选择「更多信息 → 仍要运行」。
> macOS 使用稳定自签身份签名，未做公证，首次打开请右键 → 打开（或执行 `xattr -dr com.apple.quarantine /Applications/Nexthrum.app`）。
> **升级前请先备份 v1 数据库**：首次启动 2.1.0 会把数据库从 v1 迁移到 v2，旧版本（2.0.1 及更早）不支持打开 v2 数据库，回退前需用备份恢复。
> Windows 从 2.0.1 升级后，旧版 WebView 中的主题与语言不会迁移，请在设置中重新选择。

## 系统要求

- Windows 10 1809+ 或 Windows 11（原生 GPUI 界面，不再依赖 WebView2）
- macOS 14.0 Sonoma 及以上，Apple Silicon（arm64）
- 可访问的 Gotify 服务器，以及其在 Gotify 网页端「Clients」中创建的客户端令牌

## 本版亮点

- 全新紧凑原生界面：消息列表改为连续消息流，来源标签直接显示未读数，详情与设置页重排，提供浅色/深色/跟随系统主题与中英文界面
- Windows 与 macOS 统一为 Rust + GPUI 原生客户端：不再依赖 Tauri、WebView2 或 SwiftUI/UniFFI 桥
- 保留既有数据目录、设置与系统凭据存储（Windows Credential Manager / macOS Keychain），继续支持 Windows minisign 更新（`latest.json`）与 macOS Sparkle 更新（`appcast.xml`）
- 保留实时消息、来源筛选、本地搜索、未读数快照、系统通知与免打扰、托盘/菜单栏等既有能力
