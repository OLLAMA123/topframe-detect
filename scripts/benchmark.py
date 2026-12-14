#!/usr/bin/env python3
"""Measure the shipped engine on local, source-labeled benchmark samples."""
import argparse
import json
from pathlib import Path
import resource
import statistics
import struct
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
PROFILES = ("balanced", "quick", "detailed", "cautious", "provenance")


def summarize(records):
    positives = [r["score"] for r in records if r["ai"] and r["score"] is not None]
    negatives = [r["score"] for r in records if not r["ai"] and r["score"] is not None]
    auc = None
    if positives and negatives:
        auc = sum((a > b) + .5 * (a == b) for a in positives for b in negatives) / (len(positives) * len(negatives))
    flagged = {"likely_ai", "declared_ai"}
    latency = [r["ms"] for r in records if r["ms"] is not None]
    warm = latency[1:]
    return {
        "cases": len(records),
        "positive_cases": sum(r["ai"] for r in records),
        "negative_cases": sum(not r["ai"] for r in records),
        "false_positive_flags": sum(not r["ai"] and r["verdict"] in flagged for r in records),
        "true_positive_flags": sum(r["ai"] and r["verdict"] in flagged for r in records),
        "uncertain": sum(r["verdict"] == "uncertain" for r in records),
        "errors": sum(r["verdict"] == "error" for r in records),
        "scored_auc": round(auc, 3) if auc is not None else None,
        "first_ms": latency[0] if latency else None,
        "warm_median_ms": statistics.median(warm) if warm else None,
        "warm_p95_ms": statistics.quantiles(warm, n=20)[18] if len(warm) >= 2 else None,
        "peak_rss_mib": round(resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss / (1024**2 if sys.platform == "darwin" else 1024), 1),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("data", type=Path)
    parser.add_argument("kind", choices=["text", "image"])
    parser.add_argument("--worker", type=Path, default=ROOT / "target" / "release" / "topframe-detect")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--profile", choices=PROFILES, default="balanced")
    args = parser.parse_args()
    worker = subprocess.Popen([str(args.worker), "--desktop"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)

    def reply(request):
        body = json.dumps(request).encode()
        worker.stdin.write(struct.pack("<I", len(body)) + body)
        worker.stdin.flush()
        return json.loads(worker.stdout.read(struct.unpack("<I", worker.stdout.read(4))[0]))
    records = []
    for row in json.loads(args.data.read_text()):
        if args.kind == "text":
            request = {"kind": "text", "data": row["text"][:24_000]}
        else:
            request = {"kind": "file", "data": str(args.data.parent / row["file"])}
        result = reply({**request, "options": {"profile": args.profile, "cache_entries": 0}})
        records.append({
            "id": row["row_idx"],
            "source": row.get("src", row.get("model")),
            "ai": row["label"] in (0, "fake"),
            "score": result.get("score"),
            "verdict": result.get("verdict", "error"),
            "ms": result.get("milliseconds"),
            "error": result.get("error"),
        })
    worker.stdin.close()
    worker.wait()
    summary = summarize(records)
    print(json.dumps(summary, indent=2))
    if args.output:
        args.output.write_text(json.dumps({"summary": summary, "rows": records}, indent=2) + "\n")


if __name__ == "__main__":
    main()
