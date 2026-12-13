"""Local preferences, bounded folder discovery, and explicit activity exports."""
import csv
from datetime import datetime, timezone
from fnmatch import fnmatch
from hashlib import file_digest, sha256
import json
import os
from pathlib import Path
import stat
import sys
import tempfile

from formats import IMAGE_SUFFIXES, TEXT_SUFFIXES

SUFFIXES = IMAGE_SUFFIXES | TEXT_SUFFIXES
VERDICTS = {
    "likely_ai": "Likely AI", "declared_ai": "AI declared", "low_signal": "Low AI signal",
    "mixed": "Mixed signals", "uncertain": "Uncertain", "error": "Could not scan",
}

PREFERENCES = {
    "theme": "graphite", "density": "comfortable", "font_size": 11, "always_on_top": False,
    "start_minimized": False, "watch_clipboard": False, "watch_interval": 3,
    "folders": [], "watch_text": True, "watch_images": True, "watch_existing": False,
    "ignore_patterns": "", "batch_recursive": False, "batch_limit": 100,
    "record_activity": False, "show_names": False, "history_limit": 100,
    "export_timestamps": True, "confirm_large_batch": True, "scan": {},
}


def config_directory():
    if "TOPFRAME_STATE" in os.environ:
        return Path(os.environ["TOPFRAME_STATE"])
    if sys.platform == "win32":
        return Path(os.environ.get("LOCALAPPDATA", Path.home() / "AppData" / "Local")) / "Top Frame Detect"
    if sys.platform == "darwin":
        return Path.home() / "Library" / "Application Support" / "Top Frame Detect"
    return Path(os.environ.get("XDG_CONFIG_HOME", Path.home() / ".config")) / "topframe-detect"


def read_json(path, default):
    try:
        if path.stat().st_size < 2_000_000:
            return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError, RecursionError):
        pass
    return default


def atomic_json(path, payload):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, mode="w", encoding="utf-8", delete=False) as temp:
        staging = Path(temp.name)
        json.dump(payload, temp, ensure_ascii=False, indent=2)
    try:
        staging.replace(path)
    finally:
        staging.unlink(missing_ok=True)


def preferences():
    stored = read_json(config_directory() / "settings.json", {})
    output = PREFERENCES.copy()
    if isinstance(stored, dict):
        for key, default in PREFERENCES.items():
            item = stored.get(key)
            if type(item) is type(default):
                output[key] = item
    output["folders"] = [p for p in output["folders"][:12] if isinstance(p, str)]
    for key, minimum, maximum in (("history_limit", 10, 500), ("watch_interval", 1, 30),
                                   ("font_size", 10, 18), ("batch_limit", 10, 500)):
        output[key] = max(minimum, min(maximum, output[key]))
    return output


def activity_record(answer, source, item=None):
    record = {"at": datetime.now(timezone.utc).isoformat(timespec="seconds"), "source": source, **answer}
    if item:
        record["name"] = Path(item).name
    return record


def export(path, rows, timestamps=True):
    fields = ["at", "source", "name", "kind", "verdict", "score", "milliseconds", "profile", "evidence", "error"]
    if not timestamps:
        fields.remove("at")
    selected = [{key: row[key] for key in fields if key in row} for row in rows]
    if path.suffix.lower() == ".csv":
        with path.open("w", newline="", encoding="utf-8") as dest:
            writer = csv.DictWriter(dest, fields)
            writer.writeheader()
            for row in selected:
                # Block spreadsheet formula interpretation of filenames or imported strings.
                writer.writerow({key: ("'" + value if isinstance(value, str) and value.lstrip().startswith(("=", "+", "-", "@")) else value)
                                 for key, value in row.items()})
    else:
        atomic_json(path, selected)


def eligible(file, prefs):
    path = Path(file)
    ext = path.suffix.lower()
    filters = [p.strip() for p in prefs["ignore_patterns"].split(",") if p.strip()]
    return (ext in SUFFIXES and not path.name.startswith(".")
            and not any(fnmatch(path.name, pattern) for pattern in filters))


def folder_files(directory, prefs, recursive=False):
    remaining = prefs["batch_limit"]
    for root, folders, files in os.walk(directory, followlinks=False):
        folders[:] = sorted(f for f in folders if recursive and not f.startswith("."))
        for name in sorted(files):
            item = Path(root) / name
            if eligible(item, prefs) and not item.is_symlink():
                yield item
                remaining -= 1
                if not remaining:
                    return


def group_files(items):
    return sorted(items, key=lambda item: Path(item).suffix.lower() in IMAGE_SUFFIXES)


def snapshot(folders, prefs):
    files = {}
    for folder in folders:
        try:
            with os.scandir(folder) as entries:
                for index, entry in enumerate(entries):
                    if index >= 12_000:
                        break
                    if not eligible(entry.path, prefs):
                        continue
                    ext = Path(entry.name).suffix.lower()
                    if ext in IMAGE_SUFFIXES and not prefs["watch_images"] or ext in TEXT_SUFFIXES and not prefs["watch_text"]:
                        continue
                    try:
                        meta = entry.stat(follow_symlinks=False)
                        if stat.S_ISREG(meta.st_mode):
                            files[entry.path] = (meta.st_size, meta.st_mtime_ns)
                    except OSError:
                        continue
        except OSError:
            continue
    return files


def verify_models(directory):
    candidates = [Path(__file__).parent / "models.json", directory / "models.json"]
    manifest = next((read_json(path, None) for path in candidates if path.is_file()), None)
    if not isinstance(manifest, dict):
        raise ValueError("Model manifest unavailable.")
    result = {}
    for name, asset in manifest.items():
        path = directory / Path(name).name
        ok = path.is_file() and path.stat().st_size == asset["bytes"]
        if ok:
            with path.open("rb") as source:
                ok = file_digest(source, "sha256").hexdigest() == asset["sha256"]
        result[name] = {"ok": ok, "bytes": asset["bytes"]}
    return result


def extension_path():
    if sys.platform == "darwin" and getattr(sys, "frozen", False):
        return Path(sys.executable).parent.parent / "BrowserExtension"
    root = Path(sys.executable).parent.parent if getattr(sys, "frozen", False) else Path(__file__).resolve().parent.parent
    return root / "browser"


def register_browser(browser):
    directory = config_directory()
    ext = extension_path()
    manifest = read_json(ext / "manifest.json", {})
    if "key" not in manifest or not getattr(sys, "frozen", False):
        raise ValueError("Use the packaged application to install the browser connector.")
    from base64 import b64decode

    host = "io.github.ollama123.topframe_detect"
    extension_id = sha256(b64decode(manifest["key"])).hexdigest()[:32].translate(str.maketrans("0123456789abcdef", "abcdefghijklmnop"))
    target = Path(sys.executable).resolve()
    values = {"name": host, "description": "Top Frame Detect local worker", "path": str(target),
              "type": "stdio", "allowed_origins": [f"chrome-extension://{extension_id}/"]}
    labels = {"Chrome": ("Google/Chrome", "google-chrome", r"Google\Chrome"),
              "Chromium": ("Chromium", "chromium", "Chromium"),
              "Edge": ("Microsoft Edge", "microsoft-edge", r"Microsoft\Edge"),
              "Brave": ("BraveSoftware/Brave-Browser", "BraveSoftware/Brave-Browser", r"BraveSoftware\Brave-Browser")}
    mac, linux, windows = labels[browser]
    if sys.platform == "win32":
        import winreg
        path = directory / f"{host}.json"
        atomic_json(path, values)
        with winreg.CreateKey(winreg.HKEY_CURRENT_USER, "Software\\" + windows + "\\NativeMessagingHosts\\" + host) as key:
            winreg.SetValueEx(key, "", 0, winreg.REG_SZ, str(path))
    else:
        base = Path.home() / "Library/Application Support" if sys.platform == "darwin" else Path(os.environ.get("XDG_CONFIG_HOME", Path.home() / ".config"))
        atomic_json(base / (mac if sys.platform == "darwin" else linux) / "NativeMessagingHosts" / f"{host}.json", values)
    return ext
