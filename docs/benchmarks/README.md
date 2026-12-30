# Storage 基准（before / after）

对比 `527b020`（before，schema v1）与最终工作树（after，schema v2 + 32 MiB mmap 上限）。两侧使用同一份当前 `crates/nexthrum-storage/examples/benchmark.rs`、同一当前 `Cargo.lock`、相同依赖（bundled SQLite 3.45.0）、release 构建与独立临时 workspace；每次运行使用各自独立的新 fixture 目录。原始输出见 `before-macos-arm64.txt`、`after-macos-arm64.txt`；直接 0 vs 32 MiB 探针见 `mmap-comparison.txt`；流式路径对照见 [stream-comparison.md](stream-comparison.md)。

## 口径

- 环境：macOS 27.3 arm64（Apple M5，10 核，24 GiB），rustc/cargo 1.99.1。
- 数据集：临时文件 SQLite，1000 / 50000 行；200 appid；未读 35%；连续主键；ASCII + 中文样本；`deploy` 命中 25%；90 天固定相对锚点。
- 稳态：入站新消息、重复入站、`cleanup_retention` 使用保留 120 天（无过期、`removed=0`）；`cleanup_expired_bulk` 使用 7 天单独测集中过期删除。
- 每 case 独立复位：每次预热/校验/测量从只读模板复制到新 `tempfile` 临时目录；预热 5 次、测量 31 次，nearest-rank p50/p95；计时仅含对应 core 用例调用。
- 模板通过真实 `save_message` 创建 schema/migration（before=v1，after=v2）后再批量写入固定数据；**schema migration 与 fixture 创建不计时**。计时不含 UI/渲染/网络/迁移；运行期 `open_db` 的版本检查与 32 MiB mmap 配置属于实际调用路径。
- ABBA 交错两轮共 8 轮（`A1 B1 B2 A2 A3 B3 B4 A4`，A=before，B=after），全部在 `rustc=0` 低负载运行且不与其他 benchmark 并行；表中为 4 轮 p50/p95 的轮次均值；全部 72×2 个 case 校验 `check=ok`。

## 结果（4 轮均值，ms）

| 数据集 | Case | before p50 | after p50 | p50 变化 | before p95 | after p95 | p95 变化 |
|---|---:|---:|---:|---:|---:|---:|---:|
| 1k | `inbound_new` | 1.584 | 1.045 | -34.0% | 4.969 | 4.316 | -13.2% |
| 1k | `inbound_duplicate` | 1.476 | 0.805 | -45.5% | 3.887 | 3.988 | **+2.6%** |
| 1k | `cleanup_retention` | 1.016 | 0.340 | -66.5% | 1.077 | 0.391 | -63.6% |
| 1k | `cleanup_expired_bulk` | 2.074 | 2.492 | **+20.1%** | 4.291 | 5.062 | **+18.0%** |
| 1k | `unread` | 0.200 | 0.255 | **+27.7%** | 0.579 | 0.316 | -45.4% |
| 1k | `snapshot` | 1.511 | 1.498 | -0.9% | 1.564 | 1.534 | -1.9% |
| 1k | `mark_read_snapshot` | 1.867 | 1.962 | **+5.1%** | 3.983 | 4.976 | **+24.9%** |
| 1k | `search_common` | 1.466 | 1.460 | -0.4% | 1.515 | 1.508 | -0.5% |
| 1k | `search_no_result` | 1.373 | 1.384 | **+0.8%** | 1.418 | 1.456 | **+2.7%** |
| 50k | `inbound_new` | 32.886 | 1.317 | -96.0% | 36.601 | 3.164 | -91.4% |
| 50k | `inbound_duplicate` | 33.003 | 0.979 | -97.0% | 36.995 | 4.001 | -89.2% |
| 50k | `cleanup_retention` | 29.505 | 0.412 | -98.6% | 30.095 | 0.455 | -98.5% |
| 50k | `cleanup_expired_bulk` | 71.071 | 61.639 | -13.3% | 77.174 | 64.860 | -16.0% |
| 50k | `unread` | 2.384 | 0.295 | -87.6% | 2.573 | 0.346 | -86.6% |
| 50k | `snapshot` | 4.147 | 1.874 | -54.8% | 4.483 | 1.947 | -56.6% |
| 50k | `mark_read_snapshot` | 4.455 | 2.375 | -46.7% | 7.493 | 4.864 | -35.1% |
| 50k | `search_common` | 5.282 | 2.767 | -47.6% | 5.467 | 3.344 | -38.8% |
| 50k | `search_no_result` | 44.103 | 40.648 | -7.8% | 46.125 | 41.969 | -9.0% |

## 结论

- **主要收益**：v1 清理 `DELETE FROM messages WHERE received_at < datetime('now', ?1)` 无索引，50k 稳态每次全表扫描约 29.5ms 且入站必经；v2 使用同一 SQL + 单列 `idx_messages_received_at`（`SEARCH messages USING COVERING INDEX idx_messages_received_at (received_at<?)`），并把入站写入/清理/未读合并为单事务；`cleanup_retention` 降 98.6%，入站新/重复降 96.0%/97.0%。`message_stats` 单行主键替代 17.5k 索引项计数，未读降 87.6%，快照降 54.8%，标读后快照降 46.7%，常见搜索降 47.6%。
- **1k 回退说明**：小库绝对耗时低，固定开销占比高：`cleanup_expired_bulk` +20.1%（2.07→2.49ms，触发器逐行维护计数）、`unread` +27.7% p50（0.20→0.26ms，+0.055ms；p95 反而 -45.4%）、`mark_read_snapshot` +5.1%/+24.9%、`inbound_duplicate` p95 +2.6%；其余 1k 项接近持平或改善。50k 全部用例均改善（含集中清理 -13.3%、无结果搜索 -7.8%）。
- **mmap 32 MiB**：在 `open_db` 对磁盘库设置 `conn.pragma_update(None, "mmap_size", 32 * 1024 * 1024_i64)`（仅磁盘、错误返回明确）；32 MiB 是连接级上限，不承诺固定收益。`mmap-comparison.txt` 的 0 vs 32 MiB 同 fixture ABBA 探针存在短期噪声，仅作方向参考；最终以本表全量 ABBA 为准。此前多窗口探针无稳定收益，未保留其它 mmap 配置。
- **放弃覆盖索引**：尝试把消息全文/查询列复制进覆盖索引；`lower()`+`instr()` 子串与 `OR` 无法走索引定位，SQLite 仍全扫索引，且复制大文本膨胀 B-tree 页、降低缓存/写入效率，无结果查询仍无法提前终止，因此放弃。
- **数据兼容与回退**：v1→v2 migration 增加 `idx_messages_received_at`、`message_stats`（按现有未读回填）与维护触发器，保留消息与已读状态。**首次启动新版本前必须备份 v1 数据库**；旧 `527b020`（`SCHEMA_VERSION=1`）会拒绝 `user_version=2` 数据库，回退旧版只能恢复升级前备份。

## 复现（完整命令）

```bash
set -e
ROOT=$(git rev-parse --show-toplevel)
WORK=$(mktemp -d)
mkdir -p "$WORK/archive" "$WORK/before/crates" "$WORK/after/crates"
git -C "$ROOT" archive 527b020 | tar -x -C "$WORK/archive"
cp -R "$WORK/archive/crates/nexthrum-core" "$WORK/archive/crates/nexthrum-storage" "$WORK/before/crates/"
cp -R "$ROOT/crates/nexthrum-core" "$ROOT/crates/nexthrum-storage" "$WORK/after/crates/"
printf '\nchrono = "0.4"\n' >> "$WORK/before/crates/nexthrum-storage/Cargo.toml"
for side in before after; do
  mkdir -p "$WORK/$side/crates/nexthrum-storage/examples"
  cp "$ROOT/crates/nexthrum-storage/examples/benchmark.rs" "$WORK/$side/crates/nexthrum-storage/examples/benchmark.rs"
  cp "$ROOT/Cargo.lock" "$WORK/$side/Cargo.lock"
  printf '[workspace]\nmembers = ["crates/nexthrum-core", "crates/nexthrum-storage"]\nresolver = "2"\n' > "$WORK/$side/Cargo.toml"
  (cd "$WORK/$side" && cargo build --release --example benchmark)
done
for r in A1 B1 B2 A2 A3 B3 B4 A4; do
  case "$r" in A*) side=before; wd="$WORK/run-before";; *) side=after; wd="$WORK/run-after";; esac
  NEXTHRUM_GIT_HEAD=527b020 NEXTHRUM_RUSTC="$(rustc --version)" \
    "$WORK/$side/target/release/examples/benchmark" \
    --sizes 1000,50000 --iterations 31 --warmup 5 --work-dir "$wd" \
    > "$WORK/out-$r.txt"
done
```

说明：`before` 为 `527b020` 核心源码 + `chrono = "0.4"` dev-dependency（示例需要）；`after` 为最终工作区源码；两侧使用当前仓库同一份 `benchmark.rs` 与 `Cargo.lock`，各用独立 `mktemp -d` 工作目录与 fixture。
