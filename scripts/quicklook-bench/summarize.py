#!/usr/bin/env python3
"""Summarize quicklook-bench samples (JSON lines).

  summarize.py samples.jsonl                       Kern vs QLMarkdown table
  summarize.py --phases samples.jsonl              Kern extension phase breakdown
  summarize.py --compare before.jsonl after.jsonl  Kern before/after table
"""
import json
import re
import statistics
import sys
from collections import defaultdict

EXPECTED = {"kern": "KernQuickLook", "qlmarkdown": "Markdown QL Extension", "floor": "QLFloorPreview"}
NAMES = {"kern": "Kern", "qlmarkdown": "QLMarkdown", "floor": "Floor (empty extension)"}
PHASES = ["processStartToPrepareMs", "readMs", "viewMs", "renderMs", "appearedMs"]


def pct(values, q):
    if not values:
        return None
    s = sorted(values)
    k = (len(s) - 1) * q
    lo, hi = int(k), min(int(k) + 1, len(s) - 1)
    return s[lo] + (s[hi] - s[lo]) * (k - lo)


def med(values):
    return statistics.median(values) if values else None


def fmt(v):
    return "–" if v is None else f"{v:,.0f}"


def load(path):
    return [json.loads(line) for line in open(path) if line.strip()]


def valid(r):
    want = EXPECTED[r["previewer"]]
    if not r["ok"] or want not in r["servedBy"]:
        return False
    if r["mode"] == "warm" and want not in r["extensionRunningBefore"]:
        return False
    if r["mode"] == "cold" and r["extensionRunningBefore"]:
        return False
    return True


def base_name(file):
    return re.sub(r"\.r\d+\.[a-z]+\.(cold|warm)\.md$", "", file)


def group(rows):
    cells = defaultdict(lambda: {"first": [], "complete": [], "rows": [], "bad": 0, "bytes": 0})
    for r in rows:
        c = cells[(base_name(r["file"]), r["mode"], r["previewer"])]
        c["bytes"] = r["bytes"]
        if not valid(r):
            c["bad"] += 1
            continue
        c["first"].append(r["firstContentMs"])
        c["complete"].append(r["visuallyCompleteMs"])
        c["rows"].append(r)
    return cells


def ordered_files(cells):
    sizes = {}
    for (b, _, _), c in cells.items():
        sizes[b] = c["bytes"]
    return sorted(sizes, key=sizes.get)


def versus(rows):
    cells = group(rows)
    other = next((p for p in ("qlmarkdown", "floor") if any(r["previewer"] == p for r in rows)), "qlmarkdown")
    on = NAMES[other]
    print("Times in ms from request to pixels (median / p90). n = valid samples; excluded samples are "
          "failed renders, wrong extension, or cold/warm state mismatch.\n")
    print(f"| file | size | mode | Kern first content | Kern complete | {on} first content | {on} complete | ratio | n (excluded) |")
    print("|---|---:|---|---:|---:|---:|---:|---:|---|")
    for b in ordered_files(cells):
        for mode in ("cold", "warm"):
            k, q = cells.get((b, mode, "kern")), cells.get((b, mode, other))
            if not k or not q:
                continue
            km, qm = med(k["complete"]), med(q["complete"])
            speed = f"{qm / km:.1f}×" if km and qm else "–"
            print(f"| {b} | {k['bytes']/1024:,.1f} KB | {mode} | {fmt(med(k['first']))} / {fmt(pct(k['first'], .9))} "
                  f"| {fmt(km)} / {fmt(pct(k['complete'], .9))} "
                  f"| {fmt(med(q['first']))} / {fmt(pct(q['first'], .9))} "
                  f"| {fmt(qm)} / {fmt(pct(q['complete'], .9))} | {speed} "
                  f"| K {len(k['complete'])} ({k['bad']}), Q {len(q['complete'])} ({q['bad']}) |")


def phases(rows):
    for previewer in ("kern", "floor"):
        phases_for(rows, previewer)


def phases_for(rows, previewer):
    cells = group([r for r in rows if r["previewer"] == previewer])
    if not cells:
        return
    print(f"\n{NAMES[previewer]} extension phases (median ms, from the extension's own log). launch = process start "
          "to prepare (cold only); appear = prepare start to viewDidAppear.\n")
    print("| file | mode | start→loadView | loadView | launch | read | view | render | appear | panel complete | n |")
    print("|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|")
    for b in ordered_files(cells):
        for mode in ("cold", "warm"):
            c = cells.get((b, mode, previewer))
            if not c:
                continue
            ph = defaultdict(list)
            for r in c["rows"]:
                for k, v in (r.get("phases") or {}).items():
                    ph[k].append(v)
            launch = med(ph["processStartToPrepareMs"]) if mode == "cold" else None
            to_lv = med([v for v in ph["processStartToLoadViewMs"] if v >= 0]) if mode == "cold" else None
            lv = med([v for v in ph["loadViewMs"] if v >= 0]) if mode == "cold" else None
            print(f"| {b} | {mode} | {fmt(to_lv)} | {'–' if lv is None else f'{lv:.1f}'} | {fmt(launch)} | {med(ph['readMs']) or 0:,.1f} | {fmt(med(ph['viewMs']))} "
                  f"| {fmt(med(ph['renderMs']))} | {fmt(med(ph['appearedMs']))} | {fmt(med(c['complete']))} | {len(c['rows'])} |")


def compare(before, after):
    b, a = group([r for r in before if r["previewer"] == "kern"]), group([r for r in after if r["previewer"] == "kern"])
    print("Kern before → after, ms (median; p90 in brackets). render = extension render phase.\n")
    print("| file | mode | complete before | complete after | change | render before | render after | n before/after |")
    print("|---|---|---:|---:|---:|---:|---:|---|")
    for f in ordered_files(b):
        for mode in ("cold", "warm"):
            cb, ca = b.get((f, mode, "kern")), a.get((f, mode, "kern"))
            if not cb or not ca:
                continue
            mb, ma = med(cb["complete"]), med(ca["complete"])
            rb = med([r["phases"]["renderMs"] for r in cb["rows"] if r.get("phases", {}) and "renderMs" in r["phases"]])
            ra = med([r["phases"]["renderMs"] for r in ca["rows"] if r.get("phases", {}) and "renderMs" in r["phases"]])
            change = f"{(ma - mb) / mb * 100:+.0f}%" if mb and ma else "–"
            print(f"| {f} | {mode} | {fmt(mb)} [{fmt(pct(cb['complete'], .9))}] | {fmt(ma)} [{fmt(pct(ca['complete'], .9))}] "
                  f"| {change} | {fmt(rb)} | {fmt(ra)} | {len(cb['rows'])}/{len(ca['rows'])} |")


if __name__ == "__main__":
    args = sys.argv[1:]
    if args[:1] == ["--phases"]:
        phases(load(args[1]))
    elif args[:1] == ["--compare"]:
        compare(load(args[1]), load(args[2]))
    else:
        versus(load(args[0]))
