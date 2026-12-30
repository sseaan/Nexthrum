# 流式消息数据路径基准 — 新版 `nexthrum-client`

- 生成时间：`2026-12-30T02:50:45Z`
- 代码版本：`527b020+working-tree`（工作区隔离副本）
- 实现：nexthrum-client Client::start_loopback(root) + Command::Save(AppSettings), async_channel Event consumer draining immediately (no polling), final authority from Event::Snapshot after last unique frame

> **口径说明**：新版运行时通过 `async_channel` 主动推送事件，
> 消费者阻塞接收并立即处理（无 200ms 轮询等待）；`total_ms` 从触发突发发送
> 到收到最终权威 `Event::Snapshot`。它测量运行时处理与事件通道交付，
> **不代表 UI 帧耗时或渲染延迟**。

## 环境与隔离

- 系统：macos 27.3 (aarch64)
- CPU：Apple M5
- Rust：rustc 1.99.1 (58cf8f9c3 2026-10-13)（release profile）
- 服务端：`127.0.0.1:0 (loopback only, NetworkPolicy::Loopback127)`（仅 loopback，临时端口）
- 存储：process tempdir SQLite + settings.json only; in-memory credential vault
- 凭据/数据：不访问真实 Gotify、真实数据目录或系统 Keychain；内存凭据库，dummy token 不落盘
- 隔离校验：token_persisted=False, keychain_accessed=False, real_server_accessed=False

## 负载

- 唯一消息 500 条；每第 10 条随后重发一次（最后一条不重复，保证末帧为唯一消息），重复帧 49 条，总帧数 549。
- 保留期 7 天；快照上限 1000 条；DND：00:00-00:00 (disabled)。
- 每轮全新临时目录 SQLite/settings.json 与独立 loopback WebSocket 服务端；
  通过 `Client::start_loopback(root)` + `Command::Save(AppSettings)` 触发连接。
- 每轮先预热连接，再触发突发；以含全部唯一 id 与未读数的最终 `Event::Snapshot` 为完成点。

- 预热耗时（不计入统计）：191.422 ms

| 轮次 | 总耗时ms | 首个快照ms | 首Notifyms | 末Notifyms | 快照事件数 | Notify事件数 | 最终快照条数 | 唯一id数 | 未读 | 校验 |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 1 | 173.224 | 36.219 | 36.187 | 173.224 | 5 | 500 | 500 | 500 | 500 | OK |
| 2 | 178.179 | 37.256 | 37.244 | 178.174 | 5 | 500 | 500 | 500 | 500 | OK |
| 3 | 177.007 | 42.794 | 42.772 | 177.007 | 5 | 500 | 500 | 500 | 500 | OK |
| 4 | 172.138 | 37.256 | 37.214 | 172.138 | 5 | 500 | 500 | 500 | 500 | OK |
| 5 | 172.176 | 35.893 | 35.864 | 172.176 | 5 | 500 | 500 | 500 | 500 | OK |
| 6 | 172.989 | 36.713 | 36.693 | 172.989 | 5 | 500 | 500 | 500 | 500 | OK |
| 7 | 171.582 | 35.964 | 35.923 | 171.582 | 5 | 500 | 500 | 500 | 500 | OK |
| 8 | 185.946 | 37.757 | 37.725 | 185.946 | 5 | 500 | 500 | 500 | 500 | OK |
| 9 | 172.758 | 36.433 | 36.384 | 172.757 | 5 | 500 | 500 | 500 | 500 | OK |
| 10 | 189.732 | 37.276 | 37.229 | 189.732 | 5 | 500 | 500 | 500 | 500 | OK |

| 指标 | 最小 / 中位 / 最大 (ms) |
|---|---|
| 总耗时（发送→最终权威快照事件） | 171.582 / 173.106 / 189.732 |
| 首个快照事件 | 35.893 / 36.984 / 42.794 |
| 首 Notify 事件 | 35.864 / 36.953 / 42.772 |
| 末 Notify 事件 | 171.582 / 173.106 / 189.732 |
| 快照事件数 / Notify 事件数（中位） | 5.0 / 500.0 |

校验：全部通过 （条数、唯一 id、未读、重复帧去重、settings token 清空、无运行时/连接错误）。

## 复现

```bash
tools/stream-benchmark/run.sh --mode new --messages 500 --duplicate-every 10 --rounds 10
tools/stream-benchmark/run.sh --mode both  # 基线 + 新版 + 对照
```

- 脚本只把 `tools/stream-benchmark/harness` 拷入隔离工作区：基线用 `git archive 527b020`，新版拷贝工作区 `nexthrum-core/gotify/storage/client` 到临时 workspace。
- 不修改项目根 workspace，也不在项目中留下旧 bridge 源码；临时工作区、空 `HOME` 与专用 `TMPDIR` 运行后清理。
- 基线/新版使用独立的 `/tmp/nexthrum-stream-bench-target/{baseline,new}` 目标目录（`BENCH_TARGET_DIR` 可覆盖根路径），避免同构建产物复用旧缓存。
- 完整原始每轮数据与配置见同名 JSON（`docs/benchmarks/stream-new.json`）。
