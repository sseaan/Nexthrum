# Nexthrum 发布与签名手册

本文覆盖 Rust + GPUI 桌面客户端的发布流程、签名方式与刻意做出的取舍。**没有付费证书的项目在 CI 中不会失败**，需要人工确认：Windows 无 Authenticode、macOS 无 Developer ID / 公证。

## 1. 版本号唯一来源

客户端只有一个二进制包：`apps/desktop`（Cargo package / bin 均为 `nexthrum`，当前版本 `2.1.0`）。版本号只来自以下两处，发布前必须一致：

| 文件 | 字段 | 用途 |
|---|---|---|
| `apps/desktop/Cargo.toml` | `package.version` | 唯一版本来源；`cargo build`、安装包、更新清单均由此派生 |
| `apps/macos/Info.plist` | `CFBundleShortVersionString` / `CFBundleVersion` | macOS 应用版本与单调递增构建号（Sparkle 依赖） |

- `scripts/check_version.py` 会校验 `Cargo.toml` 与 `Info.plist` 版本一致、bundle id 为 `com.nexthrum.app`、`CFBundleExecutable` 为 `Nexthrum`、`CFBundleIconFile` 为 `AppIcon`、最低系统版本为 `14.0` 且 `CFBundleVersion` 为整数；CI 的 Windows 与 macOS job 都会运行。
- `CFBundleVersion` 每次发布必须递增（当前 2.1.0 为 `2004`），`CFBundleShortVersionString` 与 `Cargo.toml` 保持一致。
- **2.1.0 是当前发布准备版本**；已解除之前的 2.0.1 迁移期冻结，后续发布按唯一版本来源递增并沿用既有产物命名。
- **Windows 更新器/User-Agent 的版本来源**：`crates/nexthrum-platform/build.rs` 在编译期读取工作区 `apps/desktop/Cargo.toml` 的 `[package] version`，通过 `cargo:rustc-env=NEXTHRUM_APP_VERSION=...` 注入本包；`cargo:rerun-if-changed` 跟踪该文件，文件缺失或解析失败会显式终止构建，不会回退到各 crate 自己的 `0.1.0`。Windows 更新器仍优先读取 exe 文件版本资源，缺失时回退到该注入版本；HTTP User-Agent 统一为 `Nexthrum/<desktop version>`。crates 自身包版本（`0.1.0`）不参与发布版本号。
- **CI 版本读取与标签校验**：`scripts/check_version.py --version/--build-number` 只向 stdout 写 LF（避免 Windows TextIO 输出 CRLF）；两个发布工作流的 Bash 步骤用 `tr -d '\r\n'` 清洗输出，并对版本/构建号做精确白名单断言（`^[0-9]+\.[0-9]+\.[0-9]+$`、`^[0-9]+$`）。仅在 `refs/tags/*` 时校验 `GITHUB_REF_NAME == v<package.version>`，任何其他 `v*` 标签或版本不一致都会在构建/打包前立刻失败。Bash 优先使用 `python`，不可用时回退 `python3`，兼容 Windows Git Bash。
- 构建命令统一为 `cargo build --release -p nexthrum`（CI 使用 `--locked`），产物位于 `target/release/nexthrum`（Windows 为 `nexthrum.exe`）。不需要 Node、npm、Xcode 工程或 UniFFI 生成步骤。
- 工具链：Rust stable（当前实测 **Rust 1.99.1**；`apps/desktop` 使用 edition 2024，不对更低版本作兼容声明）；macOS 所有提交/测试/发布构建均设置 `MACOSX_DEPLOYMENT_TARGET=14.0`，产物校验 `minos 14.0` 与 `LSMinimumSystemVersion=14.0`。

## 2. 仓库内的打包元数据

| 路径 | 用途 |
|---|---|
| `apps/desktop/assets/icon.ico` | Windows 可执行文件/安装器图标（**必须保留**） |
| `apps/desktop/assets/AppIcon.icns` | macOS bundle 图标（复制到 `Contents/Resources/AppIcon.icns`） |
| `apps/desktop/assets/tray-icon.png` 等 | 托盘/窗口图标素材 |
| `apps/desktop/build.rs` | Windows 仅嵌入图标与版本资源（manifest 由 GPUI 自带）；macOS 不产生 Sparkle 链接参数或 rpath |
| `crates/nexthrum-platform/build.rs` + `src/version.rs` | 从 `apps/desktop/Cargo.toml` 读取 `package.version` 并注入 `NEXTHRUM_APP_VERSION`，供 Windows 更新器回退版本与 HTTP User-Agent 使用 |
| `apps/desktop/packaging/windows/nexthrum.nsi` | NSIS 安装器脚本（currentUser 安装） |
| `apps/desktop/packaging/release-body.md` | 发布说明模板（只写四段） |
| `apps/desktop/packaging/updater-pubkey.txt` | Windows 更新签名公钥（base64 minisign 公钥，与客户端内置校验一致） |
| `apps/macos/Info.plist` | macOS bundle 元数据模板（打包时复制并注入当前 SDK 字段） |
| `apps/macos/Vendor/Sparkle.framework` | Sparkle 2.10.0，运行时复制到 `Contents/Frameworks` |
| `apps/macos/AppIcon.icns` | 保留的 macOS 图标源文件 |

Windows 应用清单由 GPUI（`gpui-pre` / `gpui-pre-platform` 的 `windows-manifest` feature）自动嵌入，包含 PerMonitorV2 DPI、SegmentHeap、Common Controls 与 Windows 10 兼容声明；`apps/desktop/build.rs` 只补充 `assets/icon.ico` 与文件版本信息，避免重复 MANIFEST 资源。native Windows 宿主使用 `winresource` 嵌入图标与版本信息；非 Windows 宿主交叉编译 Windows 目标时，使用 `WINDRES` 或按目标架构查找 `x86_64-w64-mingw32-windres` / `llvm-windres` / `windres`，调用真实 windres 把同一份 `.rc` 编译为 COFF 对象并链接；依赖位于 `apps/desktop/Cargo.toml` 的 `[target.'cfg(windows)'.build-dependencies]`（交叉构建宿主无需该依赖参与编译）。

## 3. Windows 发布

**产物**

| 文件 | 说明 |
|---|---|
| `Nexthrum_<version>_x64-setup.exe` | NSIS 安装包，按当前用户安装到 `%LOCALAPPDATA%\Nexthrum`，无需管理员权限 |
| `Nexthrum_<version>_x64-portable.zip` | 便携版，压缩包根目录为 `Nexthrum.exe` |
| `latest.json` | 更新清单，内嵌 minisign 签名；平台键同时包含 `windows-x86_64` 与 `windows-x86_64-nsis` |

**流程**

1. 确认版本号与 `apps/macos/Info.plist` 一致（`python3 scripts/check_version.py`）。
2. 本地验证：`cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo build --release --locked -p nexthrum`。
3. 打标签推送：`git tag vX.Y.Z && git push origin vX.Y.Z`；标签必须精确等于 `v` + `apps/desktop/Cargo.toml` 的 `package.version`（当前 `v2.1.0`），其他标签会触发 `build.yml` 但在构建前因标签/版本不匹配而失败。
4. `.github/workflows/build.yml` 在 `windows-latest` 上执行：
   - `cargo build --release --locked -p nexthrum`；
   - `python scripts/package_windows.py --out-dir dist`：用 `apps/desktop/packaging/windows/nexthrum.nsi` 生成 NSIS 安装包与便携 zip；
   - 标签构建再执行 `cargo run --quiet --release --locked --manifest-path scripts/updater-sign/Cargo.toml --target-dir target/updater-sign -- latest-json ...`：用旧通道的 minisign 私钥给安装包签名，生成 `dist/latest.json`；
   - `verify-latest-json` 用 `minisign-verify` 校验签名与版本，`python scripts/verify_release.py` 校验资产结构与 appcast；
   - 上传 Actions artifact，由 `release` job 统一创建 GitHub Release（不使用独立 `*.sig` 资产）。
5. 安装器会等待正在运行的 `Nexthrum.exe` 自行退出后覆盖安装；若文件仍被占用则提示重试或取消，不会强制结束进程或静默忽略覆盖失败。支持更新器参数 `/P`（仅显示安装进度并自动关闭）、`/UPDATE`（优先沿用有效安装目录，其次使用 HKCU 卸载键 `InstallLocation` 下存在 `Nexthrum.exe` 的路径）、`/R`（安装成功后启动一次应用）。登记当前用户卸载信息（`HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Nexthrum`），创建开始菜单与桌面快捷方式；卸载只删除程序与快捷方式，保留 `%APPDATA%\Nexthrum` 下的数据库/设置与 Credential Manager 条目。

**代码签名：未配置（维护者无证书，暂不计划）**

当前安装包未做 Authenticode 签名，用户首次运行会看到 SmartScreen「Windows 已保护你的电脑」提示。

- 自签名证书对公开发布**没有实际帮助**（其他人机器不信任该证书，警告依旧），因此不作为方案。
- 若将来购买 OV/EV 证书，需要在发布流程中添加证书导入并对 `Nexthrum.exe` 与安装包执行 `signtool`；在此之前，发布说明必须写明：**未签名安装包**，选择「更多信息 → 仍要运行」。
- 更新签名（minisign）只保护更新清单/安装包的完整性与版本绑定，不等同于 Windows Authenticode 代码签名或 macOS 公证；未签名安装包首次运行仍会触发 SmartScreen，不能把更新签名表述为完整的系统级信任。
- `scripts/verify_release.py` 只做资产结构、plist 与 appcast 结构校验；`latest.json` 的 minisign 密码学校验由 `scripts/updater-sign` 的 `verify-latest-json` 完成，`appcast.xml` 的 EdDSA 签名由 Sparkle `generate_appcast` 生成/校验。发布脚本是发布前检查辅助，不替代人工核对系统签名/未公证提示与真实升级验收。

## 4. macOS 发布

**现状**：仅 arm64、最低 macOS 14.0。维护者**没有付费 Apple Developer 账号**，因此使用「稳定自签身份 + 未公证 DMG + Sparkle 自动更新」；有账号时可按 4.3 的完整流程升级。

**应用包结构**（由 `scripts/package-macos.sh` 生成）

```text
Nexthrum.app/
  Contents/
    Info.plist            # 来自 apps/macos/Info.plist，注入当前 DTSDKName
    MacOS/Nexthrum        # 直接打包 cargo build --release -p nexthrum 的 Rust 可执行文件
    Resources/AppIcon.icns
    Frameworks/Sparkle.framework/...
    PkgInfo
```

- Rust 可执行文件直接位于 `Contents/MacOS/Nexthrum`，不再有 Swift/UniFFI dylib。
- Sparkle 不在编译期链接：`crates/nexthrum-platform/src/update/macos.rs` 用 `dlopen` 从 `Contents/Frameworks/Sparkle.framework/Versions/B/Sparkle` 加载框架并通过 Objective-C runtime 驱动。`apps/desktop/build.rs` 不为 macOS 输出 `-framework Sparkle` 或任何 rpath，避免把开发者私有绝对路径写进产物。
- 打包脚本把 `apps/macos/Vendor/Sparkle.framework` 完整复制到 `Contents/Frameworks/Sparkle.framework`（保留 `Versions/Current` 等符号链接），校验 framework 位置/架构/`Info.plist`（bundle id `org.sparkle-project.Sparkle`、版本 `2.10.0`），校验主可执行文件含 arm64、无 Sparkle 动态链接、无私有绝对 rpath，且 `LC_BUILD_VERSION` 使用当前 SDK 与 `minos 14.0`。
- `Info.plist` 的 `CFBundleIconFile=AppIcon` 与 `Contents/Resources/AppIcon.icns` 必须同时存在；`scripts/check_version.py --verify-bundle-plist` 校验版本号、构建号、bundle id、可执行名、图标、最低系统版本与 `DTSDKName`。

### 4.0 构建 SDK 决定外观（重要）

macOS 的界面设计随「链接 SDK」切换：用旧 SDK 构建的 app 在新系统上会退回旧外观（材质、控件度量、侧边栏与工具栏样式都不同），表现为「和别的原生 app 不一样」「有轻微错位」。

- 发布 job 必须使用较新的 runner：当前为 `macos-26`（Xcode 26.x / macOS 26 SDK）。
- `macos-14` 镜像已于 2026-07-06 起进入弃用流程、2026-11-02 后不再支持，且只带 macOS 14 SDK，**不要再用**。
- 打包脚本从 `xcrun --sdk macosx --show-sdk-version` 读取当前 SDK 版本，要求主版本号 `>= 26`，把 `DTSDKName=macosx<SDK>` 注入 bundle 的 `Info.plist`（保留源文件 `apps/macos/Info.plist` 不变），并校验二进制 `LC_BUILD_VERSION` 的 SDK 与当前 SDK 一致；`DTSDKName` 应为 `macosx26.x` 或更新。
- 修改界面度量时不要用固定 offset 硬凑对齐，字形留白随 SDK 变化。

### 4.1 无开发者账号（当前路线）：稳定自签身份 + Sparkle

**稳定自签名身份**（解决「每次重装钥匙串都重新授权」）

```bash
scripts/create-local-signing-identity.sh        # 一次性创建，私钥备份在 ~/.tauri/nexthrum-signing
CODE_SIGNING_ALLOWED=YES CODE_SIGN_IDENTITY="Nexthrum Local Signing" \
  scripts/package-macos.sh
```

- 发布流显式开启签名（默认不签，便于本地快速构建）；`scripts/package-macos.sh` 逐层签名 Sparkle 的 XPC 服务/`Updater.app`/`Autoupdate`/framework，再签 app，并执行 `codesign --verify --deep --strict` 与 `Authority=Nexthrum Local Signing` 校验。
- 签名稳定 → designated requirement 不变 → Keychain「始终允许」与通知/登录项授权不再反复重置。
- CI 通过 `MACOS_SIGNING_CERT_P12` / `MACOS_SIGNING_CERT_PASSWORD` 两个 secret 导入同一身份。
- Gatekeeper 限制仍在：首次从 DMG 安装需右键打开或 `xattr -dr com.apple.quarantine`。

**产物**

| 文件 | 说明 |
|---|---|
| `Nexthrum-<version>-arm64.dmg` | 人工安装镜像，拖入「应用程序」 |
| `Nexthrum-<version>.zip` | Sparkle 更新包（`ditto -c -k --sequesterRsrc --keepParent`） |
| `appcast.xml` | Sparkle 更新清单，带 `sparkle:edSignature` |

DMG 与 Sparkle zip 必须分目录产出（脚本默认 `out/` 与 `dist/`）：`generate_appcast` 会扫描整个目录，同构建号的 DMG 与 zip 放在一起会报 `Duplicate updates are not supported`。

**Sparkle 自动更新**

- `Sparkle.framework` 以二进制形式内嵌在 `apps/macos/Vendor/`（当前 2.10.0），打包时复制到 `Contents/Frameworks`。
- `Info.plist`：`SUFeedURL` 指向 Release 的 `appcast.xml`、`SUPublicEDKey` 为 EdDSA 公钥、`SUEnableAutomaticChecks`；`CFBundleVersion` 必须单调递增。
- 更新包由 `scripts/make_appcast.sh` 调用 `generate_appcast` 签名，使用 `--ed-key-file` 直接读私钥文件，**不导入钥匙串**（runner 上导入会触发无法应答的授权弹窗）；CI 用 `SPARKLE_EDDSA_PRIVATE_KEY` secret。
- 私钥本机备份 `~/.tauri/sparkle-ed25519.key`；更新包由 EdDSA 私钥签名，客户端校验后才安装。
- 构建 job 下载 Sparkle 2.10.0 官方 release 的 `bin` 工具，CI 通过 `SPARKLE_BIN` 传给 `scripts/make_appcast.sh`，并校验 appcast 只有一个 item、`sparkle:version` 等于 `CFBundleVersion`、`shortVersionString` 等于版本号、enclosure 指向 `Nexthrum-<version>.zip` 且含 `edSignature`。

**从 `NexthrumMac.app` 迁移**：2.0 早期构建的 bundle 名为 `NexthrumMac.app`，现在统一为 `Nexthrum.app`。升级时先手动删除旧的 `NexthrumMac.app`，否则 `/Applications` 里会同时存在两份；`~/Library/Application Support/Nexthrum`、Keychain 条目与 bundle id（`com.nexthrum.app`）都不变，设置与凭据会沿用。

### 4.2 签名、公证与升级路径（有开发者账号时）

1. **签名**：使用 Developer ID Application 身份对嵌套代码与 app 签名并开启 hardened runtime（替换 `scripts/package-macos.sh` 中的自签身份即可，签名顺序保持由内到外）。
2. **公证**：`xcrun notarytool submit <dmg> --keychain-profile <profile> --wait`。
3. **装订**：`xcrun stapler staple <dmg>`，再用 `spctl --assess --type execute --verbose=4` 验证返回 accepted。
4. **嵌套代码**：先签 Sparkle 的 XPC/Updater/Autoupdate/framework，再签 app；确保 `Contents/MacOS/Nexthrum` 直接是 Rust 可执行文件。

### 4.3 macOS 验证

```bash
MACOSX_DEPLOYMENT_TARGET=14.0 cargo test --workspace
MACOSX_DEPLOYMENT_TARGET=14.0 cargo build --release --locked -p nexthrum
CODE_SIGNING_ALLOWED=NO scripts/package-macos.sh \
  --binary target/release/nexthrum \
  --app-path target/macos/Nexthrum.app \
  --dist-dir dist --dmg-dir out
python3 scripts/check_version.py --verify-bundle-plist target/macos/Nexthrum.app/Contents/Info.plist --min-sdk-major 26
vtool -show-build target/macos/Nexthrum.app/Contents/MacOS/Nexthrum   # sdk 当前 SDK，minos 14.0
otool -L target/macos/Nexthrum.app/Contents/MacOS/Nexthrum            # 不含 Sparkle.framework
codesign --verify --deep --strict target/macos/Nexthrum.app           # 已签名时
```

## 5. 更新策略

### Windows：`latest.json` + 旧 minisign 通道

- 客户端 Rust 更新器读取 `https://github.com/sseaan/Nexthrum/releases/latest/download/latest.json`，下载安装包后用内置公钥校验 minisign 签名；**minisign 签名与操作系统代码签名无关**，用于校验更新清单/安装包完整性与版本绑定，但不提供 Authenticode 系统信任，首次安装仍受 SmartScreen 提示。
- 清单格式与旧版保持兼容：
  ```json
  {
    "version": "2.0.1",
    "notes": "...",
    "pub_date": "2026-...T...Z",
    "platforms": {
      "windows-x86_64": { "url": "...", "signature": "..." },
      "windows-x86_64-nsis": { "url": "...", "signature": "..." }
    }
  }
  ```
  `signature` 是 Tauri 兼容的 base64 编码 minisign 签名文本；trusted comment 含 `version:<version>`，客户端可拒绝版本不匹配的签名包。
- 公钥（base64 编码 minisign 公钥）保存在 `apps/desktop/packaging/updater-pubkey.txt`，与客户端 Rust 校验使用的公钥必须相同；当前公钥沿用 2.0.1 旧通道：
  `dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDNCODZGNjAzOTJFNTU3MTUKUldRVlYrV1NBL2FHTzhJZTVraUYrQXE1QlFMKzFUWS9VVUFneDJUVzZvdGFTMnI0VjBQaHNWN0IK`
- 私钥位置：`~/.tauri/nexthrum-updater.key`（本机备份）；CI 使用原有 secrets `TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`（内容/密码格式与 Tauri CLI 一致：base64 编码的 minisign 加密私钥）。签名由 `scripts/updater-sign`（Rust，使用维护中的 `minisign` crate 签名、`minisign-verify` 校验）完成，不依赖 Node/Tauri CLI，不读取默认用户密钥路径，只使用显式传入的环境变量。
- 应用启动后检查更新；发现新版本显示非阻塞横幅，可下载安装并重启，也可暂不更新；失败（离线、清单缺失、签名无效）静默回到 idle，不安装未通过校验的包。
- **轮换密钥**：用 minisign 兼容工具生成新密钥并更新 `apps/desktop/packaging/updater-pubkey.txt` 与客户端内置公钥，再更新 `TAURI_SIGNING_PRIVATE_KEY(_PASSWORD)` secrets。已发布版本的旧签名会失效，需要发一个新版本让用户过渡。

### macOS：Sparkle

通过 Sparkle 读取 `https://github.com/sseaan/Nexthrum/releases/latest/download/appcast.xml`，使用 `SUPublicEDKey` 校验 EdDSA 签名；与 Windows 的 `latest.json` 各自独立，互不影响。

## 6. 发布说明结构

`apps/desktop/packaging/release-body.md` 是发布说明模板，**只保留四段**，其余内容（长段安装教程、双语长文、已知限制清单）不写进 Release：

| 段落 | 内容 |
|---|---|
| 简介 | 一句话定位：Windows/macOS 统一 Rust + GPUI 客户端 + 共享 Rust 内核；核心能力（实时消息、来源筛选、搜索、未读快照） |
| 下载文件 | 表格逐项说明每个产物的用途（安装包 / 便携版 / DMG / Sparkle zip / 更新清单），并用引用块写清未签名与未公证的首次运行提示、首次启动前备份 v1 数据库（旧版不支持 v2）与 Windows 主题/语言需重新选择 |
| 系统要求 | Windows 10 1809+ / Windows 11（不再依赖 WebView2）、macOS 14.0+ Apple Silicon、Gotify 服务器与令牌前提 |
| 本版亮点 | 面向用户的改动要点，按平台分组，不写内部实现细节 |

每次发版同步模板里的文件名版本号（当前为 `2.1.0`）。

## 7. 发布前检查清单

- [ ] `python3 scripts/check_version.py` 通过（`apps/desktop/Cargo.toml` 与 `apps/macos/Info.plist` 版本一致，`CFBundleVersion` 已递增）
- [ ] `cargo fmt --all --check`、`cargo test --workspace --locked`、`cargo clippy --workspace --all-targets --locked -- -D warnings` 通过（CI 双平台）
- [ ] `cargo build --release --locked -p nexthrum` 双平台通过
- [ ] Windows：`python scripts/package_windows.py --out-dir dist` 产出安装包与便携版；NSIS 安装/卸载测试通过
- [ ] Windows：安装包可在干净环境安装/卸载，托盘、通知、开机启动、关闭到托盘行为正常
- [ ] Windows：凭证保存在 Windows Credential Manager，`settings.json` 不含 token
- [ ] Windows：`cargo run --quiet --release --locked --manifest-path scripts/updater-sign/Cargo.toml --target-dir target/updater-sign -- self-test` 通过；使用发布 secrets 生成的 `latest.json` 经 `verify-latest-json` 校验通过
- [ ] macOS：`MACOSX_DEPLOYMENT_TARGET=14.0 CODE_SIGNING_ALLOWED=YES CODE_SIGN_IDENTITY="Nexthrum Local Signing" scripts/package-macos.sh` 通过（arm64、`minos 14.0`、`Contents/MacOS/Nexthrum` 不链接 Sparkle、`Contents/Frameworks/Sparkle.framework` 位置/架构/Info.plist 2.10.0 正确、app plist/`DTSDKName`/AppIcon 正确、无私有 rpath）
- [ ] macOS：`codesign --verify --deep --strict` 通过，`codesign -dv` 显示 `Authority=Nexthrum Local Signing`
- [ ] macOS：`scripts/make_appcast.sh` 产出带 `edSignature` 的 `appcast.xml`，enclosure 指向 zip，且 dist 目录没有 DMG
- [ ] macOS 实机：通知授权/拒绝、点击通知跳转、Launch at login、退出清理连接；Sparkle 更新链路可用
- [ ] Release 资产齐全：`Nexthrum_<v>_x64-setup.exe`、`Nexthrum_<v>_x64-portable.zip`、`Nexthrum-<v>-arm64.dmg`、`Nexthrum-<v>.zip`、`latest.json`、`appcast.xml`，且没有 `*.sig`
- [ ] `latest.json` 含 `windows-x86_64` / `windows-x86_64-nsis` 条目与可验证的 minisign 签名；`appcast.xml` 含 `sparkle:version` 与 `edSignature`
- [ ] 发布说明符合第 6 节四段结构（简介 / 下载文件 / 系统要求 / 本版亮点），未签名与未公证提示写在「下载文件」段，并提醒首次启动前备份 v1 数据库与 Windows 重新选择主题/语言

## 8. 测试版构建（不进入更新通道）

需要在真实 Windows 机器上验收 UI/安装流程，但正式发布链路（tag → `build.yml` → `latest.json`/`appcast.xml`）不该为每次试验重打版本号。`.github/workflows/test-build.yml` 专门解决这件事：

**触发方式**

| 方式 | 行为 |
|---|---|
| 推送到 `test/**` 分支 | 自动构建；改动涉及 `apps/desktop/**`、`crates/**`、`scripts/**` 或该工作流本身时触发 |
| Actions → *Test build (Windows)* → Run workflow | 手动构建，可选是否生成预发布 |

**产物与命名**

| 文件 | 说明 |
|---|---|
| `Nexthrum_<version>_x64-test.<sha7>-setup.exe` | NSIS 安装包（复用正式版安装器配置） |
| `Nexthrum_<version>_x64-test.<sha7>-portable.zip` | 便携版，解压即用，推荐测试用 |

- 每次构建同时上传 Actions artifact（保留 14 天），并可创建/更新**预发布** `test-<sha7>` 附加两个文件。
- 版本号保持 `apps/desktop/Cargo.toml` 里的正式版本，**测试版不改版本号**；区分只看 tag 与文件名后缀。
- 测试版不生成 `latest.json`/`appcast.xml`；预发布不会出现在 `releases/latest`，已安装的正式版**不会**被升级到测试版。
- 与正式包一样未做 Authenticode 签名，首次运行需在 SmartScreen 选择「更多信息 → 仍要运行」。

**清理**：预发布可随时删除；`gh release list --limit 50` 查看，`gh release delete test-<sha7> --cleanup-tag --yes` 删除。

## 9. 相关文件

- `.github/workflows/ci.yml`：每次推送的双平台 Rust 检查（fmt/test/clippy/check/打包 smoke）
- `.github/workflows/build.yml`：标签触发的双平台发布（Windows 安装包/便携版/latest.json + macOS DMG/zip/appcast）
- `.github/workflows/test-build.yml`：Windows 测试版构建（`test/**` 推送或手动触发，产出预发布）
- `apps/desktop/Cargo.toml`：唯一版本来源与 `nexthrum` 二进制
- `apps/desktop/build.rs`：仅 Windows 图标/版本资源嵌入（清单由 GPUI 自带，macOS 由运行时 `dlopen` 加载 Sparkle）
- `apps/desktop/packaging/windows/nexthrum.nsi`：NSIS 安装器
- `apps/desktop/packaging/release-body.md`：四段式发布说明
- `apps/desktop/assets/icon.ico` / `AppIcon.icns`：应用图标
- `apps/macos/Info.plist` / `apps/macos/Vendor/Sparkle.framework` / `apps/macos/AppIcon.icns`：macOS bundle 与 Sparkle 运行时资产
- `scripts/check_version.py`：版本与 plist 一致性校验（`--version/--build-number` 使用 LF-only 输出）
- `scripts/test_check_version.py`：`check_version.py` 的 stdout 换行跨平台单元测试
- `crates/nexthrum-platform/build.rs` / `src/version.rs` / `src/version_parse.rs`：桌面版本编译期注入与更新器/User-Agent 版本来源
- `scripts/package-macos.sh`：macOS `.app`/zip/DMG 打包、签名与校验
- `scripts/make_appcast.sh`：Sparkle appcast 生成与校验
- `scripts/package_windows.py`：Windows 便携版与 NSIS 安装包
- `scripts/updater-sign/`：兼容旧通道的 minisign 签名、`latest.json` 与 `minisign-verify` 校验（Rust）
- `scripts/verify_release.py`：发布资产结构/appcast 校验（签名由 Rust helper 校验）
- `scripts/create-local-signing-identity.sh`：稳定自签身份创建（保留）
- `scripts/generate-icons.sh` / `scripts/icon_normalize.py` / `scripts/make_ico.py`：图标再生成
