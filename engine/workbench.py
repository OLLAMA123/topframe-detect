"""Portable desktop workbench. Tk stays light while a separate worker runs models."""
import base64
from hashlib import blake2b
import io
from pathlib import Path
from queue import Empty, Queue
from threading import Event, Thread
import tkinter as tk
from tkinter import filedialog, font, messagebox, ttk
from uuid import uuid4

from formats import IMAGE_SUFFIXES, TEXT_SUFFIXES
from options import IMAGE_VIEWS, PROFILES, Options
from worker_client import WorkerClient
from workspace import (VERDICTS, activity_record, atomic_json, config_directory, eligible, export,
                       folder_files, group_files, preferences, read_json, register_browser, snapshot, verify_models)

THEMES = {
    "graphite": ("#151920", "#202630", "#2b3442", "#f2f6ff", "#a8b6c9", "#74b7ff", "#293f5a"),
    "daylight": ("#eaf0f8", "#f8fbff", "#dde6f2", "#172738", "#465e77", "#095da9", "#d1e4ff"),
    "high contrast": ("#000000", "#0e0e0e", "#393939", "#ffffff", "#dfdfdf", "#8dcaff", "#254b73"),
}
SCAN_FIELDS = [
    ("Scoring", "text_threshold", "Text AI threshold", "fraction"),
    ("Scoring", "image_threshold", "Image AI threshold", "fraction"),
    ("Scoring", "low_threshold", "Low AI signal threshold", "fraction"),
    ("Scoring", "disagreement", "Passage disagreement threshold", "fraction"),
    ("Text", "min_words", "Minimum input words", "integer"),
    ("Text", "verdict_words", "Minimum words for a verdict", "integer"),
    ("Text", "max_passages", "Maximum passages", "integer"),
    ("Text", "english_only", "Require English prose", "boolean"),
    ("Text", "strip_urls", "Omit URLs", "boolean"),
    ("Text", "strip_repeated_lines", "Remove repeated lines", "boolean"),
    ("Text", "report_passages", "Show individual passage scores", "boolean"),
    ("Images", "image_views", "Model views", IMAGE_VIEWS),
    ("Images", "thumbnail_side", "Minimum side for image verdict (px)", "integer"),
    ("Images", "metadata", "Check image metadata and credentials", "boolean"),
    ("Images", "allow_animated", "Scan the first frame of animations", "boolean"),
    ("Resources", "threads", "CPU inference threads", "integer"),
    ("Resources", "idle_seconds", "Unload worker after seconds", "integer"),
    ("Resources", "cache_entries", "Cached results (0 disables)", "integer"),
]

PREF_FIELDS = [
    ("Appearance", "theme", "Theme", tuple(THEMES)),
    ("Appearance", "density", "Density", ("comfortable", "compact")),
    ("Appearance", "font_size", "Interface text size", "integer"),
    ("Appearance", "always_on_top", "Keep window above other apps", "boolean"),
    ("Appearance", "start_minimized", "Start minimized", "boolean"),
    ("Batch", "batch_recursive", "Include subfolders in batch scans", "boolean"),
    ("Batch", "batch_limit", "Maximum files per batch", "integer"),
    ("Batch", "confirm_large_batch", "Confirm batches over 40 files", "boolean"),
    ("Activity", "record_activity", "Save verdict history locally", "boolean"),
    ("Activity", "show_names", "Keep file names in activity", "boolean"),
    ("Activity", "history_limit", "Maximum remembered scans", "integer"),
    ("Activity", "export_timestamps", "Include times in exported reports", "boolean"),
    ("Background", "watch_interval", "Seconds between source checks", "integer"),
    ("Background", "watch_text", "Scan text files in watched folders", "boolean"),
    ("Background", "watch_images", "Scan images in watched folders", "boolean"),
    ("Background", "watch_existing", "Scan existing files when starting watches", "boolean"),
    ("Background", "ignore_patterns", "Ignore file patterns (comma-separated)", "string"),
]


def describe(row):
    verify = row.get("error") or VERDICTS.get(row.get("verdict"), "Uncertain")
    bits = [verify]
    if row.get("score") is not None:
        bits.append(f'{row["score"]:.0%} AI score')
    if row.get("cached"):
        bits.append("Cached")
    if "milliseconds" in row:
        bits.append(f'{row["milliseconds"]} ms')
    for item in row.get("evidence", []):
        bits.append(item)
    passages = row.get("passages", [])
    if passages:
        bits.append("Passages · " + " · ".join(f"{score:.0%}" for score in passages))
    if row.get("width"):
        bits.append(f'{row["width"]} × {row["height"]} px')
    if len(row.get("views", [])) > 1:
        bits.append("Views · " + " · ".join(f"{score:.0%}" for score in row["views"]))
    return "\n".join(bits)


class Workbench:
    def __init__(self, root, smoke=False):
        self.root = root
        self.state = config_directory()
        self.prefs = preferences()
        self.history = []
        if self.prefs["record_activity"]:
            rows = read_json(self.state / "activity.json", [])
            if isinstance(rows, list):
                self.history = [{**x, "id": uuid4().hex} for x in rows[:self.prefs["history_limit"]] if isinstance(x, dict)]
        self.latest = None
        self.worker = WorkerClient()
        self.messages = Queue()
        self.cancelled = Event()
        self.busy = False
        self.background_batch = False
        self.watching_paused = False
        self.source_timer = None
        self.files_seen = None
        self.snapshot_pending = False
        self.clipboard_seen = None
        self.visible_rows = []
        self.draft = ""
        self.active = "Scan"
        self.profile = tk.StringVar(value=Options.parse(self.prefs["scan"]).profile)
        self.status = tk.StringVar(value="Ready to scan")
        self.amount = tk.DoubleVar()
        self.filter_verdict = tk.StringVar(value="All verdicts")
        self.filter_source = tk.StringVar(value="All sources")
        self.filter_search = tk.StringVar()
        self.sort_by = tk.StringVar(value="Newest first")
        self.pin = tk.BooleanVar(value=self.prefs["watch_clipboard"])
        self.root.title("Top Frame Detect")
        self.root.geometry("940x680")
        self.root.minsize(740, 510)
        self.root.option_add("*tearOff", False)
        self.root.protocol("WM_DELETE_WINDOW", self.exit)
        for keys in ("<Control-Return>", "<Command-Return>"):
            self._bind(keys, self.scan_text)
        for keys in ("<Control-o>", "<Command-o>"):
            self._bind(keys, self.choose_files)
        for keys in ("<Control-l>", "<Command-l>"):
            self._bind(keys, self.clear_input)
        self._bind("<Escape>", self.cancel_batch)
        self.build()
        if not smoke:
            self.schedule_sources()
            if self.prefs["start_minimized"]:
                root.iconify()

    def _bind(self, sequence, action):
        try:
            self.root.bind(sequence, lambda _event: action())
        except tk.TclError:
            pass

    def save(self):
        atomic_json(self.state / "settings.json", self.prefs)

    def remember_draft(self):
        if hasattr(self, "editor") and self.editor.winfo_exists():
            self.draft = self.editor.get("1.0", "end-1c")

    def build(self):
        self.remember_draft()
        for widget in self.root.winfo_children():
            widget.destroy()
        palette = THEMES.get(self.prefs["theme"], THEMES["graphite"])
        self.bg, self.surface, self.edge, self.fg, self.sub, self.blue, self.focus = palette
        self.gutter = 13 if self.prefs["density"] == "compact" else 21
        self.root.configure(bg=self.bg)
        self.root.attributes("-topmost", self.prefs["always_on_top"])
        size = self.prefs["font_size"]
        self.root.minsize(740 + max(0, size - 11) * 26, 510)
        for name in ("TkDefaultFont", "TkTextFont", "TkMenuFont"):
            font.nametofont(name).configure(size=size)
        style = ttk.Style(self.root)
        style.theme_use("clam")
        style.configure(".", background=self.surface, foreground=self.fg, fieldbackground=self.surface,
                        selectbackground=self.focus, selectforeground=self.fg, bordercolor=self.edge,
                        lightcolor=self.edge, darkcolor=self.edge, troughcolor=self.bg, arrowcolor=self.sub)
        style.configure("TButton", padding=(11, 7), background=self.surface, relief="flat")
        style.map("TButton", foreground=[("disabled", self.sub)], background=[("active", self.edge)])
        style.configure("Accent.TButton", background=self.focus, foreground=self.fg)
        style.map("Accent.TButton", background=[("active", self.edge)])
        style.configure("Treeview", rowheight=size + 18, background=self.surface, foreground=self.fg,
                        fieldbackground=self.surface, borderwidth=0)
        style.configure("Treeview.Heading", background=self.edge, foreground=self.fg, relief="flat")
        style.configure("Horizontal.TProgressbar", background=self.blue)

        header = tk.Frame(self.root, bg=self.bg)
        header.pack(fill="x", padx=self.gutter, pady=(16, 10))
        self.label(header, "Top Frame Detect", size + 11, bold=True, background=self.bg).pack(anchor="w")
        self.label(header, "Local AI text and image detection", size, True, background=self.bg).pack(anchor="w", pady=(2, 0))

        nav = tk.Frame(self.root, bg=self.bg)
        nav.pack(fill="x", padx=self.gutter, pady=(0, 12))
        for item in ("Scan", "Activity", "Sources", "Settings"):
            self.button(nav, item, lambda page=item: self.show(page), accent=self.active == item).pack(side="left", padx=(0, 5))
        if self.active == "Scan":
            profiles = ttk.Combobox(nav, textvariable=self.profile, values=PROFILES, state="readonly", width=12)
            profiles.pack(side="right")
            profiles.bind("<<ComboboxSelected>>", self.change_profile)
            self.label(nav, "Scan profile", size - 1, True, background=self.bg).pack(side="right", padx=8)
        self.body = tk.Frame(self.root, bg=self.bg)
        self.body.pack(fill="both", expand=True, padx=self.gutter)
        getattr(self, self.active.lower() + "_page")()
        bar = tk.Frame(self.root, bg=self.bg)
        bar.pack(fill="x", padx=self.gutter, pady=(8, 13))
        ttk.Label(bar, textvariable=self.status, background=self.bg, foreground=self.sub).pack(side="left")
        self.progress = ttk.Progressbar(bar, variable=self.amount, length=135)
        self.progress.pack(side="right")

    def label(self, parent, text, size=None, muted=False, bold=False, background=None, **kwargs):
        chosen = (font.nametofont("TkDefaultFont").actual("family"), size or self.prefs["font_size"], "bold" if bold else "normal")
        return tk.Label(parent, text=text, font=chosen, bg=background or self.surface,
                        fg=self.sub if muted else self.fg, justify="left", anchor="w", **kwargs)

    def button(self, parent, text, command, accent=False):
        return ttk.Button(parent, text=text, command=command, style="Accent.TButton" if accent else "TButton")

    def panel(self, parent):
        return tk.Frame(parent, bg=self.surface, highlightbackground=self.edge, highlightthickness=1, padx=15, pady=13)

    def show(self, page):
        self.active = page
        self.build()

    def change_profile(self, _event=None):
        self.prefs["scan"]["profile"] = self.profile.get()
        self.save()
        self.status.set(self.profile.get().capitalize() + " profile selected")

    def scan_page(self):
        columns = self.body
        columns.grid_rowconfigure(0, weight=1)
        columns.grid_columnconfigure(0, weight=3, minsize=390)
        columns.grid_columnconfigure(1, weight=2, minsize=245)
        self.scan_panel = self.panel(columns)
        self.scan_panel.grid(row=0, column=0, sticky="nsew", padx=(0, 8))
        self.label(self.scan_panel, "Scan", self.prefs["font_size"] + 5, bold=True).pack(fill="x")
        self.label(self.scan_panel, "Paste English text, pick multiple files, or scan a folder.", muted=True, wraplength=355).pack(fill="x", pady=(3, 12))
        self.editor = tk.Text(self.scan_panel, wrap="word", relief="flat", bg=self.bg, fg=self.fg,
                              insertbackground=self.blue, selectbackground=self.focus, selectforeground=self.fg,
                              padx=10, pady=10, height=7, undo=True)
        self.editor.pack(fill="both", expand=True)
        self.editor.insert("1.0", self.draft)
        self.char_label = self.label(self.scan_panel, "", muted=True)
        self.char_label.pack(anchor="e", pady=(4, 3))
        self.editor.bind("<KeyRelease>", lambda _event: self.count_text())
        self.count_text()
        controls = tk.Frame(self.scan_panel, bg=self.surface)
        controls.pack(fill="x")
        self.button(controls, "Scan Text", self.scan_text, True).pack(side="left")
        self.button(controls, "Clipboard", self.scan_clipboard).pack(side="left", padx=5)
        self.button(controls, "Clear", self.clear_input).pack(side="right")
        batch = tk.Frame(self.scan_panel, bg=self.surface)
        batch.pack(fill="x", pady=(6, 0))
        self.button(batch, "Choose Files", self.choose_files).pack(side="left")
        self.button(batch, "Scan Folder", self.choose_batch_folder).pack(side="left", padx=5)
        self.button(batch, "Cancel", self.cancel_batch).pack(side="right")

        self.result_panel = self.panel(columns)
        self.result_panel.grid(row=0, column=1, sticky="nsew", padx=(8, 0))
        self.label(self.result_panel, "Result", self.prefs["font_size"] + 5, bold=True).pack(fill="x", pady=(0, 10))
        self.score = self.label(self.result_panel, "", self.prefs["font_size"] + 14, bold=True)
        self.score.pack(fill="x")
        self.answer = tk.Text(self.result_panel, wrap="word", height=9, relief="flat", bg=self.surface,
                              fg=self.sub, padx=0, highlightthickness=0, cursor="arrow")
        self.answer.pack(fill="both", expand=True)
        self.answer.configure(state="disabled")
        result_actions = tk.Frame(self.result_panel, bg=self.surface)
        result_actions.pack(fill="x", pady=(7, 0))
        self.button(result_actions, "Copy Result", self.copy_latest).pack(side="left")
        self.button(result_actions, "Rescan", self.rescan).pack(side="right")
        self.display_latest()

    def count_text(self):
        if hasattr(self, "editor") and self.editor.winfo_exists():
            value = self.editor.get("1.0", "end-1c")
            self.char_label.configure(text=f"{len(value):,} characters · {len(value.split()):,} words")

    def clear_input(self):
        self.draft = ""
        if hasattr(self, "editor") and self.editor.winfo_exists():
            self.editor.delete("1.0", "end")
            self.count_text()

    def display_latest(self):
        if self.active != "Scan" or not hasattr(self, "score"):
            return
        row = self.latest or {}
        title = "Ready to scan" if not row else ("Scan could not finish" if "error" in row else VERDICTS.get(row.get("verdict"), "Uncertain"))
        self.score.configure(text=title, wraplength=284, fg=self.blue if not row else self.fg)
        explanation = describe(row) if row else "Results, evidence, and individual passage scores appear here."
        self.answer.configure(state="normal")
        self.answer.delete("1.0", "end")
        self.answer.insert("1.0", explanation)
        self.answer.configure(state="disabled")

    def scan_text(self):
        self.remember_draft()
        if not self.draft.strip():
            self.status.set("Paste text to scan.")
            return
        self.start([("text", self.draft.strip(), "Text", None)], retain=True)

    def clipboard(self):
        try:
            return self.root.clipboard_get()
        except tk.TclError:
            return ""

    def scan_clipboard(self):
        text = self.clipboard()
        if text.strip():
            self.start([("text", text, "Clipboard", None)], retain=False)
            return
        try:
            from PIL import Image, ImageGrab
            image = ImageGrab.grabclipboard()
            if isinstance(image, Image.Image):
                with io.BytesIO() as stream:
                    image.save(stream, "PNG")
                    if stream.tell() <= 12 * 1024 * 1024:
                        data = base64.b64encode(stream.getvalue()).decode()
                        self.start([("image", data, "Clipboard", None)], retain=False)
                        return
        except (OSError, NotImplementedError):
            pass
        self.status.set("Clipboard has no supported text or image.")

    def choose_files(self):
        filters = " ".join("*" + suffix for suffix in sorted(IMAGE_SUFFIXES | TEXT_SUFFIXES))
        chosen = filedialog.askopenfilenames(parent=self.root, title="Scan files", filetypes=[("Supported files", filters), ("All files", "*")])
        self.file_batch(chosen)

    def choose_batch_folder(self):
        folder = filedialog.askdirectory(parent=self.root, title="Select a folder to scan")
        if folder:
            self.file_batch(folder_files(folder, self.prefs, self.prefs["batch_recursive"]))

    def file_batch(self, files):
        chosen = group_files([path for path in files if eligible(path, self.prefs)])[:self.prefs["batch_limit"]]
        if not chosen:
            self.status.set("No supported files selected.")
            return
        if len(chosen) > 40 and self.prefs["confirm_large_batch"] and not messagebox.askokcancel(
                "Scan batch", f"Scan {len(chosen)} files locally?", parent=self.root):
            return
        self.start([("file", str(path), "Files", path) for path in chosen], retain=True)

    def start(self, items, retain=False, background=False):
        if not items or self.busy:
            if items:
                self.status.set("Scan already running. Cancel it to start another.")
            return False
        if retain:
            self.repeat_request = items[-1]
        self.busy = True
        self.background_batch = background
        self.amount.set(0)
        self.status.set(f"Scanning {len(items)} item{'s' if len(items) != 1 else ''} locally…")
        self.cancelled.clear()
        opts = Options.parse(self.prefs["scan"]).as_dict()

        def run():
            try:
                for index, (kind, data, source, path) in enumerate(items):
                    if self.cancelled.is_set():
                        break
                    response = self.worker.run({"kind": kind, "data": data, "options": opts})
                    row = activity_record(response, source, path if self.prefs["show_names"] else None)
                    row["id"] = uuid4().hex
                    self.messages.put(("row", row, (index + 1) * 100 / len(items)))
            finally:
                self.messages.put(("done", self.cancelled.is_set(), None))

        Thread(target=run, daemon=True, name="scan-batch").start()
        self.root.after(70, self.drain)
        return True

    def drain(self):
        changed = False
        try:
            while True:
                kind, value, progress = self.messages.get_nowait()
                if kind == "row":
                    self.latest = value
                    self.amount.set(progress)
                    self.history.insert(0, value)
                    self.history = self.history[:self.prefs["history_limit"]]
                    changed = True
                else:
                    self.busy = False
                    self.background_batch = False
                    self.status.set("Batch stopped." if value else "Scan complete.")
                    self.save_activity()
        except Empty:
            pass
        if changed:
            self.display_latest()
            if self.active == "Activity":
                self.refresh_activity()
        if self.busy:
            self.root.after(75, self.drain)

    def cancel_batch(self):
        if self.busy:
            self.cancelled.set()
            self.status.set("Stopping after the current scan…")

    def rescan(self):
        request = getattr(self, "repeat_request", None)
        if not request:
            self.status.set("Select a text or file scan first.")
        else:
            self.start([request], retain=True)

    def copy_latest(self):
        if self.latest:
            self.copy(describe(self.latest))
        else:
            self.status.set("Scan an item to copy its result.")

    def copy(self, text):
        self.root.clipboard_clear()
        self.root.clipboard_append(text)
        self.clipboard_seen = blake2b(text.encode(), digest_size=16).digest()
        self.status.set("Copied result.")

    def save_activity(self):
        dest = self.state / "activity.json"
        if self.prefs["record_activity"]:
            atomic_json(dest, self.history)
        else:
            dest.unlink(missing_ok=True)

    def activity_page(self):
        panel = self.panel(self.body)
        panel.pack(fill="both", expand=True)
        headings = tk.Frame(panel, bg=self.surface)
        headings.pack(fill="x", pady=(0, 9))
        self.label(headings, "Activity", self.prefs["font_size"] + 5, bold=True).pack(side="left")
        self.stats = self.label(headings, "", muted=True)
        self.stats.pack(side="right")
        filters = tk.Frame(panel, bg=self.surface)
        filters.pack(fill="x", pady=(0, 8))
        ttk.Label(filters, text="Search").pack(side="left", padx=(0, 6))
        search = ttk.Entry(filters, textvariable=self.filter_search)
        search.pack(side="left", fill="x", expand=True, padx=(0, 5))
        search.bind("<KeyRelease>", lambda _event: self.refresh_activity())
        for var, choices, width in (
            (self.filter_verdict, ["All verdicts", *VERDICTS.values()], 14),
            (self.filter_source, ["All sources", "Text", "Clipboard", "Files", "Watched folder"], 13),
            (self.sort_by, ["Newest first", "Oldest first", "Highest score"], 14),
        ):
            combo = ttk.Combobox(filters, state="readonly", values=choices, textvariable=var, width=width)
            combo.pack(side="left", padx=3)
            combo.bind("<<ComboboxSelected>>", lambda _event: self.refresh_activity())
        self.tree = ttk.Treeview(panel, columns=("verdict", "score", "source", "name", "time"), show="headings", selectmode="browse")
        for key, title, width in (("verdict", "Verdict", 145), ("score", "Score", 65), ("source", "Source", 110),
                                   ("name", "Item", 170), ("time", "UTC time", 95)):
            self.tree.heading(key, text=title)
            self.tree.column(key, width=width, minwidth=55, stretch=key in {"verdict", "name"})
        self.tree.pack(fill="both", expand=True)
        self.tree.bind("<<TreeviewSelect>>", lambda _event: self.show_details())
        self.details = self.label(panel, "", muted=True, wraplength=620)
        self.details.pack(fill="x", pady=(8, 5))
        controls = tk.Frame(panel, bg=self.surface)
        controls.pack(fill="x")
        self.button(controls, "Copy Selected", self.copy_selected).pack(side="left")
        self.button(controls, "Export CSV", lambda: self.export_rows(".csv")).pack(side="left", padx=5)
        self.button(controls, "Export JSON", lambda: self.export_rows(".json")).pack(side="left")
        self.button(controls, "Clear Activity", self.clear_history).pack(side="right")
        self.refresh_activity()

    def refresh_activity(self):
        term = self.filter_search.get().strip().casefold()
        verdict = self.filter_verdict.get()
        source = self.filter_source.get()
        rows = [row for row in self.history
                if (verdict == "All verdicts" or VERDICTS.get(row.get("verdict", "error")) == verdict)
                and (source == "All sources" or row.get("source") == source)
                and (not term or term in " ".join(str(row.get(key, "")) for key in ("name", "source", "kind", "verdict")).casefold())]
        if self.sort_by.get() == "Oldest first":
            rows.reverse()
        elif self.sort_by.get() == "Highest score":
            rows.sort(key=lambda row: row.get("score") if row.get("score") is not None else -1, reverse=True)
        self.visible_rows = rows
        old = self.tree.selection()
        self.tree.delete(*self.tree.get_children())
        for row in rows:
            score = "—" if row.get("score") is None else f'{row["score"]:.0%}'
            self.tree.insert("", "end", iid=row["id"], values=(VERDICTS.get(row.get("verdict", "error"), "Uncertain"),
                             score, row.get("source", ""), row.get("name", "—"), row.get("at", "")[11:19] + " UTC"))
        flagged = sum(row.get("verdict") in {"likely_ai", "declared_ai"} for row in rows)
        self.stats.configure(text=f"{len(rows)} shown · {flagged} flagged")
        if old and self.tree.exists(old[0]):
            self.tree.selection_set(old[0])
            self.show_details()
        else:
            self.details.configure(text="Select a result to inspect its evidence." if rows else "No matching activity.")

    def selected(self):
        ids = self.tree.selection()
        return next((row for row in self.visible_rows if row["id"] == ids[0]), None) if ids else None

    def show_details(self):
        row = self.selected()
        if row:
            self.details.configure(text=describe(row).replace("\n", " · "))

    def copy_selected(self):
        row = self.selected()
        if row:
            self.copy(describe(row))

    def export_rows(self, suffix):
        if not self.visible_rows:
            self.status.set("No results to export.")
            return
        path = filedialog.asksaveasfilename(parent=self.root, defaultextension=suffix, initialfile="scan-report" + suffix)
        if path:
            try:
                export(Path(path), self.visible_rows, self.prefs["export_timestamps"])
                self.status.set("Exported filtered results.")
            except OSError:
                self.status.set("Could not write this report. Choose a writable location.")

    def clear_history(self):
        self.history.clear()
        self.latest = None
        self.save_activity()
        self.refresh_activity()

    def sources_page(self):
        panel = self.panel(self.body)
        panel.pack(fill="x")
        self.label(panel, "Background sources", self.prefs["font_size"] + 5, bold=True).pack(fill="x")
        self.label(panel, "Scans run while the window is minimized. Clipboard and folders require opt-in.", muted=True).pack(fill="x", pady=(3, 12))
        tools = tk.Frame(panel, bg=self.surface)
        tools.pack(fill="x")
        ttk.Checkbutton(tools, text="Watch clipboard text", variable=self.pin, command=self.toggle_clipboard).pack(side="left")
        self.button(tools, "Resume Watches" if self.watching_paused else "Pause Watches", self.toggle_pause).pack(side="right")
        self.label(panel, "Watched folders", bold=True).pack(anchor="w", pady=(13, 5))
        self.folder_list = tk.Listbox(panel, height=4, bg=self.bg, fg=self.fg, relief="flat",
                                     selectbackground=self.focus, selectforeground=self.fg, exportselection=False)
        self.folder_list.pack(fill="x")
        for folder in self.prefs["folders"]:
            self.folder_list.insert("end", folder)
        actions = tk.Frame(panel, bg=self.surface)
        actions.pack(fill="x", pady=(6, 12))
        self.button(actions, "Add Folder", self.add_folder).pack(side="left")
        self.button(actions, "Stop Watching Selected", self.remove_folder).pack(side="left", padx=5)
        self.label(panel, "Browser connection", bold=True).pack(anchor="w", pady=(5, 3))
        browsers = tk.Frame(panel, bg=self.surface)
        browsers.pack(fill="x")
        self.browser_var = tk.StringVar(value="Chrome")
        ttk.Combobox(browsers, state="readonly", values=("Chrome", "Chromium", "Edge", "Brave"),
                     textvariable=self.browser_var, width=11).pack(side="left", padx=(0, 5))
        self.button(browsers, "Install Connector", self.install_browser).pack(side="left")

    def toggle_clipboard(self):
        self.prefs["watch_clipboard"] = self.pin.get()
        value = self.clipboard()
        self.clipboard_seen = blake2b(value.encode(), digest_size=16).digest() if value else None
        self.save()
        self.schedule_sources()

    def toggle_pause(self):
        self.watching_paused = not self.watching_paused
        if self.watching_paused and self.background_batch:
            self.cancelled.set()
        self.schedule_sources()
        self.status.set("Background watches paused." if self.watching_paused else "Background watches resumed.")
        self.show("Sources")

    def add_folder(self):
        folder = filedialog.askdirectory(parent=self.root, title="Watch a folder")
        if folder and folder not in self.prefs["folders"] and len(self.prefs["folders"]) < 12:
            self.prefs["folders"].append(folder)
            self.files_seen = None
            self.save()
            self.schedule_sources()
            self.show("Sources")

    def remove_folder(self):
        selected = self.folder_list.curselection()
        if selected:
            del self.prefs["folders"][selected[0]]
            self.save()
            self.schedule_sources()
            self.show("Sources")

    def schedule_sources(self):
        if self.source_timer is not None:
            self.root.after_cancel(self.source_timer)
            self.source_timer = None
        if not self.watching_paused and (self.prefs["watch_clipboard"] or self.prefs["folders"]):
            self.source_timer = self.root.after(self.prefs["watch_interval"] * 1000, self.check_sources)

    def check_sources(self):
        self.source_timer = None
        tasks = []
        if not self.busy and self.prefs["watch_clipboard"]:
            text = self.clipboard()
            if len(text) <= 24_000 and 35 <= len(text.split()):
                digest = blake2b(text.encode(), digest_size=16).digest()
                if digest != self.clipboard_seen:
                    self.clipboard_seen = digest
                    tasks.append(("text", text, "Clipboard", None))
        if tasks:
            self.start(tasks, background=True)
        if not self.busy and self.prefs["folders"] and not self.snapshot_pending:
            folders = tuple(self.prefs["folders"])
            current_prefs = dict(self.prefs)
            outcome = Queue()
            self.snapshot_pending = True

            def read_folders():
                outcome.put(snapshot(folders, current_prefs))

            def collect():
                try:
                    current = outcome.get_nowait()
                except Empty:
                    self.root.after(200, collect)
                    return
                self.snapshot_pending = False
                if self.busy or self.watching_paused or folders != tuple(self.prefs["folders"]) or current_prefs != self.prefs:
                    return
                prior = self.files_seen
                self.files_seen = current
                if prior is not None or self.prefs["watch_existing"]:
                    prior = prior or {}
                    changed = group_files([path for path, stamp in current.items() if prior.get(path) != stamp])
                    self.start([("file", str(path), "Watched folder", path) for path in changed[:self.prefs["batch_limit"]]], background=True)

            Thread(target=read_folders, daemon=True, name="watch-folders").start()
            self.root.after(100, collect)
        self.schedule_sources()

    def install_browser(self):
        try:
            path = register_browser(self.browser_var.get())
            self.copy(str(path))
            messagebox.showinfo("Browser connector ready", f"Load the unpacked extension from:\n\n{path}\n\nThe path was copied.", parent=self.root)
        except (ValueError, OSError) as error:
            self.status.set(str(error))

    def settings_page(self):
        frame = self.panel(self.body)
        frame.pack(fill="both", expand=True)
        self.label(frame, "Settings", self.prefs["font_size"] + 5, bold=True).pack(fill="x", pady=(0, 8))
        settings = ttk.Notebook(frame)
        settings.pack(fill="both", expand=True)
        selected = getattr(self, "section_name", None)
        fields = [(*f, True) for f in SCAN_FIELDS] + [(*f, False) for f in PREF_FIELDS]
        scan = Options.parse(self.prefs["scan"]).as_dict()
        self.controls = []
        tabs = {}
        for group, key, title, kind, is_scan in fields:
            if group not in tabs:
                tab = ttk.Frame(settings, padding=12)
                tab.grid_columnconfigure(0, weight=1)
                settings.add(tab, text=group)
                tabs[group] = (tab, 0)
            tab, row = tabs[group]
            tabs[group] = (tab, row + 1)
            ttk.Label(tab, text=title).grid(row=row, column=0, sticky="w", padx=(3, 10), pady=5)
            value = (scan if is_scan else self.prefs)[key]
            var = tk.BooleanVar(value=value) if kind == "boolean" else tk.StringVar(value=value)
            if kind == "boolean":
                widget = ttk.Checkbutton(tab, variable=var)
            elif isinstance(kind, tuple):
                widget = ttk.Combobox(tab, state="readonly", values=kind, textvariable=var, width=16)
            else:
                widget = ttk.Entry(tab, textvariable=var, width=20)
            widget.grid(row=row, column=1, sticky="e", pady=5)
            self.controls.append((key, kind, var, value, is_scan))
        if selected in tabs:
            settings.select(tabs[selected][0])
        settings.bind("<<NotebookTabChanged>>", lambda _e: setattr(self, "section_name", settings.tab(settings.select(), "text")))
        buttons = tk.Frame(frame, bg=self.surface)
        buttons.pack(fill="x", pady=(10, 0))
        self.button(buttons, "Save Settings", self.save_settings, True).pack(side="left")
        self.button(buttons, "Reset Scan Overrides", self.reset_scan).pack(side="left", padx=5)
        self.button(buttons, "Verify Models", self.check_models).pack(side="right")

    def save_settings(self):
        new_scan = self.prefs["scan"].copy()
        new_pref = self.prefs.copy()
        for key, kind, var, prior, is_scan in self.controls:
            try:
                value = var.get()
                value = int(value) if kind == "integer" else float(value) if kind == "fraction" else value
            except (ValueError, tk.TclError):
                self.status.set(f"Enter a valid value for {key.replace('_', ' ')}.")
                return
            if value != prior:
                (new_scan if is_scan else new_pref)[key] = value
        clean = Options.parse(new_scan).as_dict()
        if any(key in clean and clean[key] != value for key, value in new_scan.items()):
            self.status.set("A scan value is outside the supported range.")
            return
        for key, lo, hi in (("font_size", 10, 18), ("watch_interval", 1, 30), ("history_limit", 10, 500), ("batch_limit", 10, 500)):
            if not lo <= new_pref[key] <= hi:
                self.status.set(f"{key.replace('_', ' ').capitalize()} needs a value from {lo} to {hi}.")
                return
        self.prefs = {**new_pref, "scan": new_scan}
        self.history = self.history[:self.prefs["history_limit"]]
        if not self.prefs["show_names"]:
            for row in self.history:
                row.pop("name", None)
        self.files_seen = None
        self.save()
        self.save_activity()
        self.schedule_sources()
        self.build()
        self.status.set("Settings saved.")

    def reset_scan(self):
        self.prefs["scan"] = {"profile": self.profile.get()}
        self.save()
        self.build()
        self.status.set("Scan profile defaults restored.")

    def check_models(self):
        from detect import model_directory

        def run():
            try:
                checked = verify_models(model_directory())
                report = ", ".join(f"{name}: {'OK' if data['ok'] else 'missing or modified'}" for name, data in checked.items())
            except (OSError, ValueError) as error:
                report = str(error)
            outcomes.put(report)

        def update():
            try:
                self.status.set(outcomes.get_nowait())
            except Empty:
                self.root.after(100, update)

        outcomes = Queue()
        self.status.set("Verifying local model checksums…")
        Thread(target=run, daemon=True).start()
        self.root.after(110, update)

    def exit(self):
        self.cancelled.set()
        self.worker.stop()
        self.root.destroy()


def launch(args):
    root = tk.Tk()
    smoke = args == ["--ui-smoke"]
    app = Workbench(root, smoke=smoke)
    if smoke:
        for page in ("Settings", "Sources", "Activity", "Scan"):
            app.show(page)
            root.update_idletasks()
        assert app.editor.winfo_exists()
        app.exit()
        print("Workbench rendered Scan, Activity, Sources, and Settings.")
        return 0
    if args == ["--preview"]:
        app.latest = {"verdict": "mixed", "kind": "text", "score": .51, "milliseconds": 162,
                      "passages": [.09, .91], "evidence": ["Passages contain both high and low AI signals."]}
        app.display_latest()
    root.mainloop()
    return 0
