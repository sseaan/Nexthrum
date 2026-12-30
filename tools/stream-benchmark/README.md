# Stream benchmark harness

真实客户端数据路径的前后对照基准：固定本地 loopback WebSocket 服务端 + 真实临时 SQLite，
测量同一消息突发从发送到最终权威快照的耗时，并校验条数、未读与去重。

## 范围与隔离

- 所有存储只写进程临时目录（`tempfile` + `TMPDIR`）里的 SQLite / settings.json；脚本以空
  `HOME` 与专用 `TMPDIR` 运行 harness。
- 服务端仅绑定 `127.0.0.1:0`；新版 `Client::start_loopback` 使用 `NetworkPolicy::Loopback127`
  与内存凭据库。不访问真实 Gotify 服务器、真实数据或系统 Keychain。
- dummy token 只在内存中；两版 harness 都校验 settings.json 写入后 token 为空。
- 基线不把旧 bridge 源码带入项目：脚本用 `git archive 527b020` 解压到临时目录，把
  `harness/` 拷入临时 checkout 后只改临时 `Cargo.toml` 的 workspace 成员。
- 新版同样在临时 workspace 操作：拷贝工作区 `nexthrum-core/gotify/storage/client` 到临时
  目录，用本地 harness 替换旧 `apps/` 成员；不修改项目根 workspace 或生产代码。
- 仅写 `tools/stream-benchmark/` 与 `docs/benchmarks/stream*`。

## 测量口径

- 负载：500 条唯一消息，每第 10 条随后重发一次；最后一条不重复（保证末帧是唯一消息，使
  “快照包含全部 N 条”同时证明全部重复帧已处理），因此为 49 条重复帧、共 549 帧。
- 消息时间戳围绕运行时刻生成，落在 7 天保留期内；DND 设为 `00:00-00:00`（禁用）保证通知
  路径与时间无关；每轮全新临时 SQLite / settings.json。
- 基线实现（`nexthrum-ffi` 公开 `BridgeService` + `poll_event`）模拟旧宿主 `AppModel`：
  - 定时器轮询：原生 200ms 与 1ms 快速对照两种，覆盖相位分布；
  - 每个 tick `while let Some(event) = poll_event()` 排空事件；
  - 按 `MacSettingsPolicy.shouldReplaceUnreadCount` 更新未读；
  - 消息事件按 id `removeAll` 后插入表头（AppModel 的本地列表行为）；
  - 启动时读取初始快照，突发结束后调用 `get_message_snapshot()` 取得最终权威快照。
- 新版实现（`nexthrum-client`）：`Client::start_loopback(root)` → `Command::Save(AppSettings)`
  触发连接；`async_channel::Receiver<Event>` 阻塞接收并立即消费，以包含全部唯一 id 与未读数的
  最终 `Event::Snapshot` 为完成点。
- **口径提醒**：旧版结果是“模拟旧版收消息逻辑”的服务端到快照时间（含 200ms/1ms 轮询等待与
  列表/未读逻辑）；新版是运行时处理 + 推送通道交付时间。**两者都不代表 UI 帧耗时、渲染延迟
  或 GPUI 帧调度**。
- 计时定义：
  - `total_ms`：从触发服务端发送突发（服务端仅在收到触发后写帧）到最终权威快照完成；
  - 基线另记录 `first_event_ms` / `last_event_ms` / `snapshot_call_ms`、轮询 tick 与
    `poll_event` 调用次数（含排空时的 `None`）；
  - 新版记录首个快照/末个 Notify 时间、快照事件数与 Notify 事件数。
- 校验：快照条数 = 唯一消息数、未读 = 唯一消息数、快照 id 唯一且等于 1..=N、基线宿主去重后
  唯一列表 = N、重复事件数 = 重复帧数、无后端/运行时/连接错误、settings.json 不含 token。
- 每轮前有 1 轮预热（默认，不计入统计）。

## 运行

```bash
# 旧版 527b020 基线（200ms + 1ms 轮询对照）
tools/stream-benchmark/run.sh --mode baseline

# 新版 nexthrum-client
tools/stream-benchmark/run.sh --mode new

# 基线 + 新版 + 前后对照表
tools/stream-benchmark/run.sh --mode both \
  --messages 500 --duplicate-every 10 --rounds 5 --poll-intervals 200,1
```

输出：

- `docs/benchmarks/stream-baseline.json` / `.md`（原始每轮数据 + 汇总 + 复现）
- `docs/benchmarks/stream-new.json` / `.md`
- `docs/benchmarks/stream-comparison.md`（中位与每轮对照，仅 `--mode both`）

单模式可用 `--output-json` / `--output-md` 覆盖输出路径。基线/新版分别使用独立的
`/tmp/nexthrum-stream-bench-target/{baseline,new}` 目标目录（`BENCH_TARGET_DIR` 可覆盖根路径），
避免两份同构建产物混用旧缓存；脚本默认清理临时 checkout
（`--keep-temp` 可保留排查）。构建仅从 Cargo 注册表拉取缺失依赖，不访问任何 Gotify 或用户数据。
