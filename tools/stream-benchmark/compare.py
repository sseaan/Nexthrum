#!/usr/bin/env python3
"""Render docs/benchmarks/stream-comparison.md from baseline + new reports."""

import json
import sys
from pathlib import Path


def main():
    if len(sys.argv) != 4:
        raise SystemExit("usage: compare.py <baseline.json> <new.json> <output.md>")
    baseline = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
    new = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))
    output = Path(sys.argv[3])

    env = baseline["environment"]
    burst = baseline["burst"]
    new_burst = new["burst"]
    if (
        burst["messages"] != new_burst["messages"]
        or burst["duplicates"] != new_burst["duplicates"]
        or burst["total_frames"] != new_burst["total_frames"]
    ):
        raise SystemExit("baseline and new reports use different burst loads")

    lines = []
    lines.append("# 流式消息数据路径前后对照 — 旧 `BridgeService` vs 新 `nexthrum-client`")
    lines.append("")
    lines.append(f"- 生成时间：`{new['generated_at']}`")
    lines.append(f"- 基线：`{baseline['commit']}`（`git archive` 隔离）")
    lines.append(f"- 新版：`{new['commit']}`（隔离工作区副本）")
    lines.append(f"- 系统：{env['os']} {env['os_version']} ({env['arch']})，{env['cpu']}，{env['rustc']}")
    lines.append(
        f"- 负载：{burst['messages']} 唯一消息 + {burst['duplicates']} 重复帧 = "
        f"{burst['total_frames']} 帧；保留 {burst['retention_days']} 天；DND {burst['do_not_disturb']}；"
        "每轮独立临时 SQLite + loopback WS。"
    )
    lines.append("")
    lines.append("> **口径说明**：旧版为模拟 `AppModel` 收消息逻辑（`poll_event` 定时器轮询 + "
                 "`MacSettingsPolicy` 未读规则 + 本地去重列表 + 最终权威快照）；"
                 "新版为运行时推送 `async_channel` 事件、阻塞接收立即消费，以最终 `Event::Snapshot` 为完成点。")
    lines.append("> 两个结果都**不代表 UI 帧耗时、渲染延迟或 GPUI 帧调度**。")
    lines.append("")

    lines.append("## 汇总（中位值，ms）")
    lines.append("")
    lines.append("| 数据路径 | 调度方式 | 总耗时中位 | 最小 | 最大 | 相对新版慢倍数 (中位) |")
    lines.append("|---|---|---:|---:|---:|---:|")
    rows = []
    for variant in baseline["variants"]:
        stats = variant["summary"]["total_ms"]
        rows.append(
            (
                f"旧版 poll_event {variant['polling_interval_ms']}ms"
                + ("（原 AppModel 轮询）" if variant["polling_interval_ms"] == 200 else "（近零等待对照）"),
                "定时轮询排空事件",
                stats["median_ms"],
                stats["min_ms"],
                stats["max_ms"],
            )
        )
    new_stats = new["summary"]["total_ms"]
    rows.append(
        (
            "新版 nexthrum-client",
            "Channel 推送（阻塞接收）",
            new_stats["median_ms"],
            new_stats["min_ms"],
            new_stats["max_ms"],
        )
    )
    new_median = new_stats["median_ms"]
    for label, scheduling, median, min_ms, max_ms in rows:
        ratio = f"{median / new_median:.2f}x" if new_median > 0 else "—"
        lines.append(
            f"| {label} | {scheduling} | {median:.3f} | {min_ms:.3f} | {max_ms:.3f} | {ratio} |"
        )
    lines.append("")

    lines.append("## 每轮原始总耗时（ms）")
    lines.append("")
    columns = [f"旧版{v['polling_interval_ms']}ms" for v in baseline["variants"]] + ["新版"]
    lines.append("| 轮次 | " + " | ".join(columns) + " |")
    lines.append("|---:|" + "|".join(["---:"] * len(columns)) + "|")
    max_rounds = max(
        [len(v["rounds"]) for v in baseline["variants"]] + [len(new["rounds"])]
    )
    for index in range(max_rounds):
        cells = []
        for variant in baseline["variants"]:
            rounds = variant["rounds"]
            cells.append(f"{rounds[index]['total_ms']:.3f}" if index < len(rounds) else "—")
        cells.append(f"{new['rounds'][index]['total_ms']:.3f}" if index < len(new["rounds"]) else "—")
        lines.append(f"| {index + 1} | " + " | ".join(cells) + " |")
    lines.append("")

    lines.append("## 校验与观察")
    lines.append("")
    lines.append(f"- 基线校验：{baseline['validated']}；新版校验：{new['validated']}。")
    lines.append(
        f"- 校验口径：最终快照条数 = {burst['messages']}、未读 = {burst['messages']}、"
        "唯一 id 1..=N、重复帧不增加行数和未读计数、settings.json 不落 token、无事件错误。"
    )
    lines.append(
        "- 旧版 200ms 结果包含 AppModel 定时器最多一个轮询周期的等待；1ms 快速轮询是对照其处理下限。"
    )
    lines.append(
        "- 新版批处理入站事件并推送合并后的权威快照，无轮询等待；两版耗时都不含通知投递、UI 渲染或帧调度。"
    )
    lines.append("")
    lines.append("## 复现")
    lines.append("")
    lines.append("```bash")
    lines.append(
        f"tools/stream-benchmark/run.sh --mode both --messages {burst['messages']} "
        f"--duplicate-every {burst['duplicate_every']} "
        f"--rounds {baseline['variants'][0]['config']['rounds']} --poll-intervals 200,1"
    )
    lines.append("```")
    lines.append("")
    lines.append(
        "- 原始数据：`docs/benchmarks/stream-baseline.json`、`docs/benchmarks/stream-new.json`。"
    )
    lines.append("")

    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text("\n".join(lines), encoding="utf-8")


if __name__ == "__main__":
    main()
