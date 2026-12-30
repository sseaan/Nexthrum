#!/usr/bin/env python3
"""Render Markdown reports from the stream benchmark JSON outputs."""

import json
import sys
from pathlib import Path


def fmt_ms(value):
    if value is None:
        return "—"
    return f"{value:.3f}"


def stats_text(stats):
    if stats is None:
        return "—"
    return f"{stats['min_ms']:.3f} / {stats['median_ms']:.3f} / {stats['max_ms']:.3f}"


def render_baseline(report):
    env = report["environment"]
    burst = report["burst"]
    lines = []
    lines.append("# 流式消息数据路径基准 — 基线（527b020）")
    lines.append("")
    lines.append(f"- 生成时间：`{report['generated_at']}`")
    lines.append(f"- 基线提交：`{report['commit']}`")
    lines.append(f"- 实现：{report['implementation']}")
    lines.append("")
    lines.append("> **口径说明**：本报告测量的是**模拟旧版宿主 AppModel 收消息逻辑**的端到端耗时：")
    lines.append("> `BridgeService.poll_event` 定时器轮询（200ms 原生轮询 / 1ms 快速轮询两种对照）")
    lines.append("> + `MacSettingsPolicy` 未读更新 + 按 id 去重插列表 + 最终 `get_message_snapshot`。")
    lines.append("> 它**不代表 UI 帧耗时、渲染延迟或新版 GPUI 客户端帧调度**。")
    lines.append("")
    lines.append("## 环境与隔离")
    lines.append("")
    lines.append(f"- 系统：{env['os']} {env['os_version']} ({env['arch']})")
    lines.append(f"- CPU：{env['cpu']}")
    lines.append(f"- Rust：{env['rustc']}（{env['profile']} profile）")
    lines.append(f"- 服务端：`{report['isolation']['server_bind']}`（仅 loopback，临时端口）")
    lines.append(f"- 存储：{report['isolation']['storage']}")
    lines.append("- 凭据/数据：不访问真实 Gotify、真实数据目录或系统 Keychain；dummy token 不落盘")
    lines.append(
        f"- 隔离校验：token_persisted={report['isolation']['token_persisted']}, "
        f"keychain_accessed={report['isolation']['keychain_accessed']}, "
        f"real_server_accessed={report['isolation']['real_server_accessed']}"
    )
    lines.append("")
    lines.append("## 负载")
    lines.append("")
    lines.append(
        f"- 唯一消息 {burst['messages']} 条；每第 {burst['duplicate_every']} 条随后重发一次"
        f"（最后一条不重复，保证末帧为唯一消息），重复帧 {burst['duplicates']} 条，"
        f"总帧数 {burst['total_frames']}。"
    )
    lines.append(
        f"- 保留期 {burst['retention_days']} 天；快照上限 {burst['snapshot_limit']} 条；"
        f"DND：{burst['do_not_disturb']}。"
    )
    lines.append("- 每轮使用全新临时 SQLite 与 settings.json；每轮独立 loopback WebSocket 服务端。")
    lines.append(
        "- 每轮先预热连接，再触发突发；`total_ms` 从突发发送触发时刻计到最终权威快照返回；"
        "`first_event_ms`/`last_event_ms` 为宿主消费到首/末条消息事件的时间；"
        "`snapshot_call_ms` 为最终 `get_message_snapshot()` 调用耗时。"
    )
    lines.append("")
    for variant in report["variants"]:
        lines.append(f"## 变体：`{variant['variant']}`")
        lines.append("")
        lines.append(
            f"- 轮询间隔：{variant['polling_interval_ms']}ms；"
            f"测量 {variant['config']['rounds']} 轮 + {variant['config']['warmup_rounds']} 轮预热；"
            f"触发起始相位（ms）：{variant['config']['trigger_phases_ms']}"
        )
        if variant.get("warmup_ms") is not None:
            lines.append(f"- 预热耗时（不计入统计）：{fmt_ms(variant['warmup_ms'])} ms")
        lines.append("")
        lines.append(
            "| 轮次 | 相位ms | 总耗时ms | 首事件ms | 末事件ms | 最终快照调用ms | 轮询tick | "
            "poll_event调用 | 消息事件 | 去重事件 | 宿主列表 | 快照条数 | 未读 | 校验 |"
        )
        lines.append(
            "|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|"
        )
        for row in variant["rounds"]:
            lines.append(
                f"| {row['round']} | {row['configured_phase_ms']} ({row['actual_phase_ms']:.2f}) | "
                f"{fmt_ms(row['total_ms'])} | {fmt_ms(row['first_event_ms'])} | "
                f"{fmt_ms(row['last_event_ms'])} | {fmt_ms(row['snapshot_call_ms'])} | "
                f"{row['poll_ticks']} | {row['poll_calls']} | {row['message_events']} | "
                f"{row['duplicate_events']} | {row['host_unique_messages']} | "
                f"{row['snapshot_messages']} | {row['snapshot_unread_count']} | "
                f"{'OK' if row['valid'] else 'FAIL'} |"
            )
        summary = variant["summary"]
        lines.append("")
        lines.append("| 指标 | 最小 / 中位 / 最大 (ms) |")
        lines.append("|---|---|")
        lines.append(f"| 总耗时（发送→最终权威快照） | {stats_text(summary['total_ms'])} |")
        lines.append(f"| 首消息事件 | {stats_text(summary['first_event_ms'])} |")
        lines.append(f"| 末消息事件 | {stats_text(summary['last_event_ms'])} |")
        lines.append(f"| 最终快照调用 | {stats_text(summary['snapshot_call_ms'])} |")
        lines.append(
            f"| 轮询 tick / poll_event 调用（中位） | "
            f"{summary['poll_ticks_median']:.1f} / {summary['poll_calls_median']:.1f} |"
        )
        lines.append("")
        lines.append(
            f"校验：{'全部通过' if variant['validated'] else '存在失败'} "
            "（条数、唯一 id、未读、重复帧去重、settings token 清空）。"
        )
        lines.append("")
    append_reproduction(lines, report, "baseline", burst, "200,1")
    lines.append(
        "> 新版 `nexthrum-client` 对照见 `docs/benchmarks/stream-new.md` 与 "
        "`docs/benchmarks/stream-comparison.md`。"
    )
    return "\n".join(lines)


def render_new(report):
    env = report["environment"]
    burst = report["burst"]
    lines = []
    lines.append("# 流式消息数据路径基准 — 新版 `nexthrum-client`")
    lines.append("")
    lines.append(f"- 生成时间：`{report['generated_at']}`")
    lines.append(f"- 代码版本：`{report['commit']}`（工作区隔离副本）")
    lines.append(f"- 实现：{report['implementation']}")
    lines.append("")
    lines.append("> **口径说明**：新版运行时通过 `async_channel` 主动推送事件，")
    lines.append("> 消费者阻塞接收并立即处理（无 200ms 轮询等待）；`total_ms` 从触发突发发送")
    lines.append("> 到收到最终权威 `Event::Snapshot`。它测量运行时处理与事件通道交付，")
    lines.append("> **不代表 UI 帧耗时或渲染延迟**。")
    lines.append("")
    lines.append("## 环境与隔离")
    lines.append("")
    lines.append(f"- 系统：{env['os']} {env['os_version']} ({env['arch']})")
    lines.append(f"- CPU：{env['cpu']}")
    lines.append(f"- Rust：{env['rustc']}（{env['profile']} profile）")
    lines.append(f"- 服务端：`{report['isolation']['server_bind']}`（仅 loopback，临时端口）")
    lines.append(f"- 存储：{report['isolation']['storage']}")
    lines.append("- 凭据/数据：不访问真实 Gotify、真实数据目录或系统 Keychain；内存凭据库，dummy token 不落盘")
    lines.append(
        f"- 隔离校验：token_persisted={report['isolation']['token_persisted']}, "
        f"keychain_accessed={report['isolation']['keychain_accessed']}, "
        f"real_server_accessed={report['isolation']['real_server_accessed']}"
    )
    lines.append("")
    lines.append("## 负载")
    lines.append("")
    lines.append(
        f"- 唯一消息 {burst['messages']} 条；每第 {burst['duplicate_every']} 条随后重发一次"
        f"（最后一条不重复，保证末帧为唯一消息），重复帧 {burst['duplicates']} 条，"
        f"总帧数 {burst['total_frames']}。"
    )
    lines.append(
        f"- 保留期 {burst['retention_days']} 天；快照上限 {burst['snapshot_limit']} 条；"
        f"DND：{burst['do_not_disturb']}。"
    )
    lines.append("- 每轮全新临时目录 SQLite/settings.json 与独立 loopback WebSocket 服务端；")
    lines.append("  通过 `Client::start_loopback(root)` + `Command::Save(AppSettings)` 触发连接。")
    lines.append("- 每轮先预热连接，再触发突发；以含全部唯一 id 与未读数的最终 `Event::Snapshot` 为完成点。")
    lines.append("")
    if report.get("warmup_ms") is not None:
        lines.append(f"- 预热耗时（不计入统计）：{fmt_ms(report['warmup_ms'])} ms")
        lines.append("")
    lines.append(
        "| 轮次 | 总耗时ms | 首个快照ms | 首Notifyms | 末Notifyms | 快照事件数 | Notify事件数 | "
        "最终快照条数 | 唯一id数 | 未读 | 校验 |"
    )
    lines.append("|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|")
    for row in report["rounds"]:
        lines.append(
            f"| {row['round']} | {fmt_ms(row['total_ms'])} | "
            f"{fmt_ms(row['first_snapshot_ms'])} | {fmt_ms(row['first_notify_ms'])} | "
            f"{fmt_ms(row['last_notify_ms'])} | {row['snapshot_events']} | "
            f"{row['notify_events']} | {row['final_snapshot_messages']} | "
            f"{row['final_snapshot_unique_ids']} | {row['final_snapshot_unread_count']} | "
            f"{'OK' if row['valid'] else 'FAIL'} |"
        )
    summary = report["summary"]
    lines.append("")
    lines.append("| 指标 | 最小 / 中位 / 最大 (ms) |")
    lines.append("|---|---|")
    lines.append(f"| 总耗时（发送→最终权威快照事件） | {stats_text(summary['total_ms'])} |")
    lines.append(f"| 首个快照事件 | {stats_text(summary['first_snapshot_ms'])} |")
    lines.append(f"| 首 Notify 事件 | {stats_text(summary.get('first_notify_ms'))} |")
    lines.append(f"| 末 Notify 事件 | {stats_text(summary.get('last_notify_ms'))} |")
    lines.append(
        f"| 快照事件数 / Notify 事件数（中位） | "
        f"{summary['snapshot_events_median']:.1f} / {summary['notify_events_median']:.1f} |"
    )
    lines.append("")
    lines.append(
        f"校验：{'全部通过' if report['validated'] else '存在失败'} "
        "（条数、唯一 id、未读、重复帧去重、settings token 清空、无运行时/连接错误）。"
    )
    lines.append("")
    append_reproduction(lines, report, "new", burst, None)
    return "\n".join(lines)


def append_reproduction(lines, report, mode, burst, poll_intervals):
    rounds = (
        report["variants"][0]["config"]["rounds"]
        if "variants" in report
        else len(report["rounds"])
    )
    lines.append("## 复现")
    lines.append("")
    lines.append("```bash")
    if mode == "baseline":
        lines.append(
            f"tools/stream-benchmark/run.sh --mode baseline "
            f"--messages {burst['messages']} --duplicate-every {burst['duplicate_every']} "
            f"--rounds {rounds} --poll-intervals {poll_intervals}"
        )
    else:
        lines.append(
            f"tools/stream-benchmark/run.sh --mode new "
            f"--messages {burst['messages']} --duplicate-every {burst['duplicate_every']} "
            f"--rounds {rounds}"
        )
        lines.append("tools/stream-benchmark/run.sh --mode both  # 基线 + 新版 + 对照")
    lines.append("```")
    lines.append("")
    lines.append(
        "- 脚本只把 `tools/stream-benchmark/harness` 拷入隔离工作区：基线用 `git archive 527b020`，"
        "新版拷贝工作区 `nexthrum-core/gotify/storage/client` 到临时 workspace。"
    )
    lines.append(
        "- 不修改项目根 workspace，也不在项目中留下旧 bridge 源码；"
        "临时工作区、空 `HOME` 与专用 `TMPDIR` 运行后清理。"
    )
    lines.append(
        "- 基线/新版使用独立的 `/tmp/nexthrum-stream-bench-target/{baseline,new}` 目标目录（`BENCH_TARGET_DIR` 可覆盖根路径），避免同构建产物复用旧缓存。"
    )
    lines.append(
        "- 完整原始每轮数据与配置见同名 JSON"
        + (
            "（`docs/benchmarks/stream-baseline.json`）。"
            if mode == "baseline"
            else "（`docs/benchmarks/stream-new.json`）。"
        )
    )
    lines.append("")


def main():
    if len(sys.argv) != 4:
        raise SystemExit("usage: summarize.py <baseline|new> <report.json> <output.md>")
    mode = sys.argv[1]
    report_path = Path(sys.argv[2])
    output_path = Path(sys.argv[3])
    report = json.loads(report_path.read_text(encoding="utf-8"))
    if mode == "baseline":
        text = render_baseline(report)
    elif mode == "new":
        text = render_new(report)
    else:
        raise SystemExit(f"unknown mode: {mode}")
    output_path.parent.mkdir(parents=True, exist_ok=True)
    output_path.write_text(text, encoding="utf-8")


if __name__ == "__main__":
    main()
