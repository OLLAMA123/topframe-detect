"""Command line entry point shared by packaged engines."""
import argparse
from collections import Counter
import json
from pathlib import Path
import sys

from options import PROFILES, Options
from workspace import activity_record, export, folder_files, group_files, preferences, verify_models


def main(args, models):
    if args in ([], ["--gui"], ["--ui-smoke"], ["--preview"]):
        from workbench import launch
        return launch(args)
    from detect import Detector, MAX_TEXT, reply
    parser = argparse.ArgumentParser(prog="topframe-detect", description=__doc__)
    parser.add_argument("files", nargs="*", type=Path)
    parser.add_argument("--stdin", action="store_true", help="read text from standard input")
    parser.add_argument("--folder", type=Path, help="scan supported files in a folder")
    parser.add_argument("--recursive", action="store_true")
    parser.add_argument("--profile", choices=PROFILES, default="balanced")
    parser.add_argument("--options", type=Path, help="read scan options from a local JSON file")
    parser.add_argument("--output", type=Path, help="write results to CSV or JSON")
    parser.add_argument("--ndjson", action="store_true", help="stream one JSON result per line")
    parser.add_argument("--summary", action="store_true")
    parser.add_argument("--fail-on-ai", action="store_true", help="exit 3 when an item is flagged")
    parser.add_argument("--verify-models", action="store_true")
    parser.add_argument("--version", action="version", version="Top Frame Detect 0.2.0")
    opts = parser.parse_args(args)
    if opts.verify_models:
        try:
            verified = verify_models(models)
        except (OSError, ValueError) as error:
            parser.exit(2, f"{error}\n")
        print(json.dumps(verified, sort_keys=True))
        return 0 if all(item["ok"] for item in verified.values()) else 2
    scan = {"profile": opts.profile}
    if opts.options:
        try:
            source = json.loads(opts.options.read_text(encoding="utf-8"))
            if not isinstance(source, dict):
                raise ValueError("Expected a JSON object.")
            scan.update(source)
        except (OSError, ValueError) as error:
            parser.exit(2, f"{error}\n")
    scan = Options.parse(scan).as_dict()
    requests = []
    if opts.stdin:
        requests.append(("text", sys.stdin.read(MAX_TEXT + 1)))
    files = opts.files
    if opts.folder:
        files += list(folder_files(opts.folder, preferences(), opts.recursive))
    requests += [("file", str(file)) for file in group_files(files)]
    if not requests:
        parser.error("Choose files, --folder or --stdin.")
    detector = Detector(models)
    rows = []
    for kind, data in requests:
        response = reply(detector, {"kind": kind, "data": data, "options": scan})
        rows.append(activity_record(response, "CLI", data if kind == "file" else None))
        if opts.ndjson:
            print(json.dumps(rows[-1]), flush=True)
    if opts.output:
        export(opts.output, rows)
    if opts.summary:
        print(json.dumps(dict(Counter(row.get("verdict", "error") for row in rows))), file=sys.stderr if opts.ndjson else sys.stdout)
    elif not opts.ndjson:
        if len(rows) == 1:
            print(json.dumps({key: value for key, value in rows[0].items() if key not in {"source", "at", "name"}}))
        else:
            print(json.dumps(rows))
    if any("error" in row for row in rows):
        return 2
    return 3 if opts.fail_on_ai and any(row.get("verdict") in {"likely_ai", "declared_ai"} for row in rows) else 0
