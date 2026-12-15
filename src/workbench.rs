//! Desktop Workbench: manual and batch scans, activity, background sources and
//! settings. The window process stays small; models run in a child worker that
//! exits when idle, so memory returns to the system between scans.
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use base64::Engine;
use eframe::egui::{self, Color32, RichText};
use serde_json::{Value, json};

use crate::detect::MAX_TEXT;
use crate::options::{BOOLEANS, IMAGE_VIEWS, Options, PROFILES};
use crate::protocol::{read_frame, write_frame};
use crate::workspace::{
    BROWSERS, Preferences, activity_record, config_directory, eligible, export, folder_files, group_files, is_image, model_directory, read_json, register_browser,
    set_start_at_login, verdict_label, verify_models,
};

const THEMES: [(&str, [u32; 7]); 3] = [
    ("graphite", [0x151920, 0x202630, 0x2b3442, 0xf2f6ff, 0xa8b6c9, 0x74b7ff, 0x293f5a]),
    ("daylight", [0xeaf0f8, 0xf8fbff, 0xdde6f2, 0x172738, 0x465e77, 0x095da9, 0xd1e4ff]),
    ("high contrast", [0x000000, 0x0e0e0e, 0x393939, 0xffffff, 0xdfdfdf, 0x8dcaff, 0x254b73]),
];
const LARGE_BATCH: usize = 40;
const QUEUE_LIMIT: usize = 64;

fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub fn verdict_color(verdict: &str) -> Color32 {
    match verdict {
        "likely_ai" | "declared_ai" => rgb(0xff5a4f),
        "mixed" => rgb(0xffa23a),
        "low_signal" => rgb(0x4cc38a),
        "error" => rgb(0x9a9a9a),
        _ => rgb(0xe0b84a),
    }
}

fn describe(row: &Value) -> String {
    let mut bits = vec![row.get("error").and_then(Value::as_str).map_or_else(|| verdict_label(row["verdict"].as_str().unwrap_or("")).to_string(), String::from)];
    if let Some(score) = row["score"].as_f64() {
        bits.push(format!("{:.0}% AI score", score * 100.0));
    }
    if row["cached"] == true {
        bits.push("Cached".into());
    }
    if let Some(ms) = row["milliseconds"].as_u64() {
        bits.push(format!("{ms} ms"));
    }
    bits.extend(row["evidence"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from));
    if let Some(passages) = row["passages"].as_array().filter(|p| !p.is_empty()) {
        bits.push(format!("Passages · {}", passages.iter().filter_map(Value::as_f64).map(|s| format!("{:.0}%", s * 100.0)).collect::<Vec<_>>().join(" · ")));
    }
    if let (Some(w), Some(h)) = (row["width"].as_u64(), row["height"].as_u64()) {
        bits.push(format!("{w} × {h} px"));
    }
    bits.join("\n")
}

struct Job {
    request: Value,
    source: String,
    name: Option<String>,
    manual: bool,
}

struct Done {
    job: Job,
    answer: Value,
}

/// Owns the model worker process; one request at a time, restart on failure.
fn worker_loop(jobs: Receiver<Job>, done: Sender<Done>, ctx: egui::Context) {
    let mut child: Option<(Arc<Mutex<Child>>, ChildStdin, ChildStdout)> = None;
    for job in jobs {
        let mut answer = None;
        for _ in 0..2 {
            let alive = child.as_ref().is_some_and(|(c, ..)| c.lock().unwrap().try_wait().ok().flatten().is_none());
            if !alive {
                child = spawn_worker();
            }
            let Some((process, stdin, stdout)) = child.as_mut() else { break };
            // A stuck scan is killed after 60 s; the watchdog ends as soon as the reply arrives.
            let (finished, watchdog) = mpsc::channel::<()>();
            let guard = Arc::clone(process);
            std::thread::spawn(move || {
                if watchdog.recv_timeout(Duration::from_secs(60)) == Err(mpsc::RecvTimeoutError::Timeout) {
                    let _ = guard.lock().unwrap().kill();
                }
            });
            let reply = write_frame(stdin, &job.request).ok().and_then(|_| read_frame(stdout)).and_then(|b| serde_json::from_slice::<Value>(&b).ok());
            drop(finished);
            if reply.is_some() {
                answer = reply;
                break;
            }
            child = None;
        }
        let answer = answer.unwrap_or_else(|| json!({"error": "Local worker unavailable. Reinstall Top Frame Detect or try again."}));
        if done.send(Done { job, answer }).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

fn spawn_worker() -> Option<(Arc<Mutex<Child>>, ChildStdin, ChildStdout)> {
    let mut command = Command::new(std::env::current_exe().ok()?);
    command.arg("--desktop").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command.spawn().ok()?;
    let (stdin, stdout) = (child.stdin.take()?, child.stdout.take()?);
    Some((Arc::new(Mutex::new(child)), stdin, stdout))
}

#[derive(PartialEq, Clone, Copy)]
enum Page {
    Scan,
    Activity,
    Sources,
    Settings,
}

enum Background {
    Clipboard(String),
    Changed(PathBuf),
    FolderLost(PathBuf),
    Updated(String),
}

struct App {
    prefs: Preferences,
    scan: Options,
    page: Page,
    draft: String,
    jobs: Sender<Job>,
    done: Receiver<Done>,
    queue: VecDeque<Job>,
    in_flight: bool,
    batch: (usize, usize),
    latest: Option<Value>,
    last_manual: Option<Job>,
    activity: Vec<Value>,
    selected: Option<usize>,
    filter_verdict: String,
    filter_source: String,
    search: String,
    sort_score: bool,
    paused: bool,
    notice: Option<String>,
    events: Receiver<Background>,
    event_sender: Sender<Background>,
    clipboard_stop: Option<Arc<AtomicBool>>,
    watchers: HashMap<String, notify::RecommendedWatcher>,
    changed: HashMap<PathBuf, Instant>,
    seen: HashMap<PathBuf, (u64, SystemTime)>,
    pending_batch: Option<Vec<PathBuf>>,
    models: Option<String>,
    smoke: bool,
    focused: bool,
    minimize: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext, smoke: bool, minimize: bool) -> Self {
        let prefs = Preferences::load();
        let (jobs, job_receiver) = mpsc::channel();
        let (done_sender, done) = mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        std::thread::Builder::new().name("worker".into()).spawn(move || worker_loop(job_receiver, done_sender, ctx)).expect("thread");
        let (event_sender, events) = mpsc::channel();
        let activity = if prefs.record_activity {
            read_json(&config_directory().join("activity.json")).and_then(|v| v.as_array().cloned()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut scan_raw = prefs.scan.clone();
        scan_raw.entry("profile").or_insert("balanced".into());
        let mut app = Self {
            scan: Options::parse(Some(&Value::Object(scan_raw))),
            prefs,
            page: Page::Scan,
            draft: String::new(),
            jobs,
            done,
            queue: VecDeque::new(),
            in_flight: false,
            batch: (0, 0),
            latest: None,
            last_manual: None,
            activity,
            selected: None,
            filter_verdict: "All".into(),
            filter_source: "All".into(),
            search: String::new(),
            sort_score: false,
            paused: false,
            notice: None,
            events,
            event_sender,
            clipboard_stop: None,
            watchers: HashMap::new(),
            changed: HashMap::new(),
            seen: HashMap::new(),
            pending_batch: None,
            models: None,
            smoke,
            focused: true,
            minimize,
        };
        app.apply_style(&cc.egui_ctx);
        app.restart_sources(&cc.egui_ctx);
        // The macOS menu bar app runs the updater itself; elsewhere the Workbench checks once a day.
        if cfg!(not(target_os = "macos")) && !smoke {
            crate::update::clean_up();
            let (sender, ctx) = (app.event_sender.clone(), cc.egui_ctx.clone());
            std::thread::Builder::new().name("update".into()).spawn(move || loop {
                if Preferences::load().auto_update
                    && let Ok(Some(tag)) = crate::update::update() {
                        let _ = sender.send(Background::Updated(tag));
                        ctx.request_repaint();
                        return;
                    }
                std::thread::sleep(Duration::from_secs(24 * 3600));
            }).expect("thread");
        }
        app
    }

    fn apply_style(&self, ctx: &egui::Context) {
        let colors = THEMES.iter().find(|(name, _)| *name == self.prefs.theme).map_or(THEMES[0].1, |t| t.1);
        let [bg, surface, edge, fg, sub, accent, focus] = colors.map(rgb);
        let mut visuals = if self.prefs.theme == "daylight" { egui::Visuals::light() } else { egui::Visuals::dark() };
        visuals.panel_fill = bg;
        visuals.window_fill = surface;
        visuals.extreme_bg_color = surface;
        visuals.faint_bg_color = edge;
        visuals.override_text_color = Some(fg);
        visuals.hyperlink_color = accent;
        visuals.selection.bg_fill = focus;
        visuals.selection.stroke.color = fg;
        visuals.widgets.noninteractive.bg_stroke.color = edge;
        visuals.widgets.noninteractive.fg_stroke.color = sub;
        visuals.widgets.inactive.weak_bg_fill = surface;
        visuals.widgets.inactive.bg_fill = surface;
        visuals.widgets.hovered.weak_bg_fill = edge;
        visuals.widgets.active.weak_bg_fill = focus;
        ctx.set_visuals(visuals);
        let size = self.prefs.font_size as f32;
        let compact = self.prefs.density == "compact";
        ctx.style_mut(|style| {
            for (text, font) in style.text_styles.iter_mut() {
                font.size = match text {
                    egui::TextStyle::Heading => size * 1.45,
                    egui::TextStyle::Small => size * 0.82,
                    _ => size,
                };
            }
            style.spacing.item_spacing = if compact { egui::vec2(6.0, 4.0) } else { egui::vec2(9.0, 8.0) };
            style.spacing.button_padding = if compact { egui::vec2(7.0, 3.0) } else { egui::vec2(11.0, 6.0) };
        });
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(if self.prefs.always_on_top { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal }));
    }

    fn save_prefs(&mut self) {
        self.prefs.scan = self.scan.as_value().as_object().cloned().unwrap_or_default();
        if let Err(error) = self.prefs.save() {
            self.notice = Some(format!("Settings were not saved: {error}"));
        }
    }

    fn request(&self, kind: &str, data: Value) -> Value {
        json!({"kind": kind, "data": data, "options": self.scan.as_value()})
    }

    fn enqueue(&mut self, job: Job) {
        if job.manual {
            self.notice = None;
            self.queue.push_front(job);
        } else if !self.paused && self.queue.len() < QUEUE_LIMIT {
            self.queue.push_back(job);
        }
        self.pump();
    }

    fn pump(&mut self) {
        if self.in_flight {
            return;
        }
        if let Some(job) = self.queue.pop_front() {
            if job.manual && job.request["kind"] != "file" {
                self.last_manual = Some(Job { request: job.request.clone(), source: job.source.clone(), name: job.name.clone(), manual: true });
            }
            self.in_flight = self.jobs.send(job).is_ok();
        }
    }

    fn scan_text(&mut self) {
        let text = self.draft.trim().to_string();
        if text.is_empty() {
            return;
        }
        if text.chars().count() > MAX_TEXT {
            self.notice = Some("Text limit is 24,000 characters.".into());
            return;
        }
        let request = self.request("text", text.into());
        self.enqueue(Job { request, source: "Manual text".into(), name: None, manual: true });
    }

    fn scan_clipboard(&mut self) {
        let Ok(mut board) = arboard::Clipboard::new() else {
            self.notice = Some("Clipboard unavailable.".into());
            return;
        };
        if let Some(text) = board.get_text().ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) {
            self.draft = text.chars().take(MAX_TEXT).collect();
            return self.scan_text();
        }
        match board.get_image() {
            Ok(picture) => {
                let encoded = image::RgbaImage::from_raw(picture.width as u32, picture.height as u32, picture.bytes.into_owned()).and_then(|rgba| {
                    let mut png = Vec::new();
                    rgba.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
                    Some(base64::engine::general_purpose::STANDARD.encode(png))
                });
                match encoded {
                    Some(data) => {
                        let request = self.request("image", data.into());
                        self.enqueue(Job { request, source: "Clipboard".into(), name: None, manual: true });
                    }
                    None => self.notice = Some("Clipboard image could not be read.".into()),
                }
            }
            Err(_) => self.notice = Some("Clipboard contains no supported text or image.".into()),
        }
    }

    fn start_batch(&mut self, files: Vec<PathBuf>) {
        if files.is_empty() {
            self.notice = Some("No supported files found.".into());
            return;
        }
        if files.len() > LARGE_BATCH && self.prefs.confirm_large_batch && self.pending_batch.is_none() {
            self.pending_batch = Some(files);
            return;
        }
        let files = group_files(files);
        self.batch = (0, files.len());
        for file in files {
            let name = file.to_string_lossy().into_owned();
            let request = self.request("file", name.clone().into());
            self.queue.push_back(Job { request, source: "Batch".into(), name: Some(name), manual: true });
        }
        self.notice = None;
        self.pump();
    }

    fn cancel(&mut self) {
        let before = self.queue.len();
        self.queue.retain(|job| job.source != "Batch");
        self.batch = (0, 0);
        if before != self.queue.len() {
            self.notice = Some("Batch cancelled.".into());
        }
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(Done { job, answer }) = self.done.try_recv() {
            self.in_flight = false;
            if job.source == "Batch" && self.batch.1 > 0 {
                self.batch.0 += 1;
                if self.batch.0 >= self.batch.1 {
                    self.batch = (0, 0);
                }
            }
            let flagged = matches!(answer["verdict"].as_str(), Some("likely_ai" | "declared_ai"));
            let name = job.name.as_deref().filter(|_| self.prefs.show_names || job.source == "Batch");
            let mut record = activity_record(&answer, &job.source, name);
            if !self.prefs.show_names {
                record.as_object_mut().map(|r| r.remove("name"));
            }
            if job.manual {
                let mut shown = record.clone();
                if let (Some(map), Some(name)) = (shown.as_object_mut(), job.name.as_deref()) {
                    map.insert("name".into(), Path::new(name).file_name().map(|n| n.to_string_lossy().into_owned()).into());
                }
                self.latest = Some(shown);
            } else if flagged {
                self.notice = Some(format!("{} flagged likely AI content{}.", job.source, job.name.as_deref().and_then(|n| Path::new(n).file_name()).map(|n| format!(": {}", n.to_string_lossy())).unwrap_or_default()));
                if self.prefs.notify_flags && !self.focused {
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
                }
            } else if let Some(error) = answer["error"].as_str() {
                self.notice = Some(format!("{} scan skipped · {error}", job.source));
            }
            self.activity.insert(0, record);
            self.activity.truncate(self.prefs.history_limit as usize);
            self.selected = self.selected.map(|s| s + 1);
            self.persist_activity();
        }
        self.pump();
    }

    fn persist_activity(&mut self) {
        let path = config_directory().join("activity.json");
        let result = if self.prefs.record_activity {
            crate::workspace::atomic_json(&path, &Value::Array(self.activity.clone()))
        } else {
            std::fs::remove_file(&path).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
        };
        if let Err(error) = result {
            self.notice = Some(format!("Activity was not saved: {error}"));
        }
    }

    /// Clipboard polling thread and folder watchers follow the preferences.
    fn restart_sources(&mut self, ctx: &egui::Context) {
        if let Some(stop) = self.clipboard_stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
        if self.prefs.watch_clipboard && !self.paused {
            let stop = Arc::new(AtomicBool::new(false));
            self.clipboard_stop = Some(Arc::clone(&stop));
            let (sender, interval, ctx) = (self.event_sender.clone(), Duration::from_secs(self.prefs.watch_interval as u64), ctx.clone());
            std::thread::spawn(move || {
                let Ok(mut board) = arboard::Clipboard::new() else { return };
                let mut last = board.get_text().ok();
                while !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(interval);
                    let text = board.get_text().ok();
                    if text != last && !stop.load(Ordering::Relaxed) {
                        if let Some(value) = text.as_ref().map(|t| t.trim()).filter(|t| !t.is_empty() && t.chars().count() <= MAX_TEXT) {
                            if sender.send(Background::Clipboard(value.to_string())).is_err() {
                                return;
                            }
                            ctx.request_repaint();
                        }
                        last = text;
                    }
                }
            });
        }
        let wanted: Vec<String> = if self.paused { Vec::new() } else { self.prefs.folders.clone() };
        self.watchers.retain(|folder, _| wanted.contains(folder));
        for folder in wanted {
            if self.watchers.contains_key(&folder) {
                continue;
            }
            let (sender, ctx2, root) = (self.event_sender.clone(), ctx.clone(), PathBuf::from(&folder));
            let watched = root.clone();
            let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                match event {
                    Ok(event) if matches!(event.kind, notify::EventKind::Create(_) | notify::EventKind::Modify(_)) => {
                        for path in event.paths.into_iter().filter(|p| p.parent() == Some(watched.as_path())) {
                            let _ = sender.send(Background::Changed(path));
                        }
                        ctx2.request_repaint_after(Duration::from_millis(700));
                    }
                    Ok(event) if matches!(event.kind, notify::EventKind::Remove(_)) && event.paths.iter().any(|p| p == &watched) => {
                        let _ = sender.send(Background::FolderLost(watched.clone()));
                        ctx2.request_repaint();
                    }
                    _ => {}
                }
            });
            match watcher.and_then(|mut w| notify::Watcher::watch(&mut w, &root, notify::RecursiveMode::NonRecursive).map(|_| w)) {
                Ok(watcher) => {
                    self.watchers.insert(folder.clone(), watcher);
                    if self.prefs.watch_existing {
                        for file in folder_files(&root, &self.prefs, false) {
                            self.changed.insert(file, Instant::now());
                        }
                    }
                }
                Err(_) => self.notice = Some(format!("{folder} could not be watched.")),
            }
        }
    }

    fn background(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                Background::Clipboard(text) if !self.paused => {
                    let request = self.request("text", text.into());
                    self.enqueue(Job { request, source: "Clipboard".into(), name: None, manual: false });
                }
                Background::Changed(path) => {
                    self.changed.insert(path, Instant::now());
                }
                Background::FolderLost(path) => {
                    let folder = path.to_string_lossy().into_owned();
                    self.prefs.folders.retain(|f| *f != folder);
                    self.watchers.remove(&folder);
                    self.notice = Some(format!("{folder} moved or became unavailable."));
                    self.save_prefs();
                }
                Background::Updated(tag) => {
                    self.notice = Some(format!("Updated to {tag}. Restart Top Frame Detect to use it."));
                }
                _ => {}
            }
        }
        // Debounce: scan a file once it has been quiet for half a second.
        let settled: Vec<PathBuf> = self.changed.iter().filter(|(_, t)| t.elapsed() > Duration::from_millis(500)).map(|(p, _)| p.clone()).collect();
        for path in settled {
            self.changed.remove(&path);
            let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
            let image = is_image(&path);
            let stamp = (meta.len(), meta.modified().unwrap_or(SystemTime::UNIX_EPOCH));
            if !meta.is_file() || !eligible(&path, &self.prefs) || (image && !self.prefs.watch_images) || (!image && !self.prefs.watch_text) || self.seen.get(&path) == Some(&stamp) {
                continue;
            }
            self.seen.insert(path.clone(), stamp);
            let name = path.to_string_lossy().into_owned();
            let request = self.request("file", name.clone().into());
            self.enqueue(Job { request, source: "Watched folder".into(), name: Some(name), manual: false });
        }
    }

    fn filtered(&self) -> Vec<usize> {
        let needle = self.search.to_lowercase();
        let mut rows: Vec<usize> = (0..self.activity.len()).filter(|i| {
            let row = &self.activity[*i];
            let verdict = if row.get("error").is_some() { "error" } else { row["verdict"].as_str().unwrap_or("") };
            (self.filter_verdict == "All" || verdict_label(verdict) == self.filter_verdict)
                && (self.filter_source == "All" || row["source"] == self.filter_source.as_str())
                && (needle.is_empty() || describe(row).to_lowercase().contains(&needle) || row["name"].as_str().is_some_and(|n| n.to_lowercase().contains(&needle)))
        }).collect();
        if self.sort_score {
            rows.sort_by(|a, b| self.activity[*b]["score"].as_f64().unwrap_or(-1.0).total_cmp(&self.activity[*a]["score"].as_f64().unwrap_or(-1.0)));
        }
        rows
    }

    fn result_card(ui: &mut egui::Ui, row: &Value) {
        let verdict = if row.get("error").is_some() { "error" } else { row["verdict"].as_str().unwrap_or("uncertain") };
        egui::Frame::group(ui.style()).inner_margin(12.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("●").color(verdict_color(verdict)));
                ui.heading(verdict_label(verdict));
                if let Some(score) = row["score"].as_f64() {
                    ui.label(RichText::new(format!("{:.0}%", score * 100.0)).strong().color(verdict_color(verdict)));
                }
                if let Some(name) = row["name"].as_str() {
                    ui.weak(name);
                }
            });
            if let Some(score) = row["score"].as_f64() {
                ui.add(egui::ProgressBar::new(score as f32).desired_height(6.0).fill(verdict_color(verdict)));
            }
            ui.label(describe(row).lines().skip(1).collect::<Vec<_>>().join("\n"));
        });
    }

    fn scan_page(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Scan text").on_hover_text("Ctrl/⌘ + Enter").clicked() {
                self.scan_text();
            }
            if ui.button("Scan clipboard").clicked() {
                self.scan_clipboard();
            }
            if ui.button("Choose files…").clicked()
                && let Some(files) = rfd::FileDialog::new().add_filter("Text, documents and images", &["txt", "md", "log", "srt", "vtt", "html", "htm", "docx", "epub", "pdf", "jpg", "jpeg", "png", "webp", "tif", "tiff", "bmp", "avif", "gif"]).pick_files() {
                    self.start_batch(files.into_iter().take(self.prefs.batch_limit as usize).collect());
                }
            if ui.button("Scan folder…").clicked()
                && let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    let files = folder_files(&folder, &self.prefs, self.prefs.batch_recursive);
                    self.start_batch(files);
                }
            if ui.add_enabled(self.last_manual.is_some(), egui::Button::new("Rescan")).clicked()
                && let Some(job) = &self.last_manual {
                    let job = Job { request: job.request.clone(), source: job.source.clone(), name: job.name.clone(), manual: true };
                    self.enqueue(job);
                }
            if self.batch.1 > 0 && ui.button("Cancel batch").clicked() {
                self.cancel();
            }
            if ui.add_enabled(self.latest.is_some(), egui::Button::new("Copy result")).clicked()
                && let Some(latest) = &self.latest {
                    ui.ctx().copy_text(describe(latest));
                }
        });
        if self.batch.1 > 0 {
            ui.add(egui::ProgressBar::new(self.batch.0 as f32 / self.batch.1 as f32).text(format!("{} of {} files", self.batch.0, self.batch.1)).animate(true));
        } else if self.in_flight {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Scanning locally…");
            });
        }
        if let Some(latest) = &self.latest {
            Self::result_card(ui, latest);
        }
        let words = crate::normalize::words(&self.draft).len();
        ui.horizontal(|ui| {
            ui.weak(format!("{words} words · {} characters", self.draft.chars().count()));
            if !self.draft.is_empty() && ui.small_button("Clear").clicked() {
                self.draft.clear();
            }
        });
        egui::ScrollArea::vertical().show(ui, |ui| {
            let edit = egui::TextEdit::multiline(&mut self.draft).hint_text("Paste English prose, or drop files and folders on this window.").desired_width(f32::INFINITY).desired_rows(14);
            let response = ui.add(edit);
            if response.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter)) {
                self.scan_text();
            }
        });
    }

    fn activity_page(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_label("Verdict").selected_text(self.filter_verdict.clone()).show_ui(ui, |ui| {
                for option in ["All", "Likely AI", "AI declared", "Mixed signals", "Uncertain", "Low AI signal", "Could not scan"] {
                    ui.selectable_value(&mut self.filter_verdict, option.to_string(), option);
                }
            });
            egui::ComboBox::from_label("Source").selected_text(self.filter_source.clone()).show_ui(ui, |ui| {
                for option in ["All", "Manual text", "Clipboard", "Batch", "Watched folder"] {
                    ui.selectable_value(&mut self.filter_source, option.to_string(), option);
                }
            });
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search").desired_width(160.0));
            ui.checkbox(&mut self.sort_score, "Highest score first");
        });
        let rows = self.filtered();
        ui.horizontal(|ui| {
            for (label, suffix) in [("Export CSV…", "csv"), ("Export JSON…", "json")] {
                if ui.add_enabled(!rows.is_empty(), egui::Button::new(label)).clicked()
                    && let Some(path) = rfd::FileDialog::new().set_file_name(format!("top-frame-detect.{suffix}")).save_file() {
                        let selected: Vec<Value> = rows.iter().map(|i| self.activity[*i].clone()).collect();
                        self.notice = Some(match export(&path, &selected, self.prefs.export_timestamps) {
                            Ok(()) => format!("Exported {} rows.", selected.len()),
                            Err(error) => format!("Export failed: {error}"),
                        });
                    }
            }
            if ui.add_enabled(self.selected.is_some(), egui::Button::new("Copy selected")).clicked()
                && let Some(row) = self.selected.and_then(|i| self.activity.get(i)) {
                    ui.ctx().copy_text(describe(row));
                }
            if ui.button("Clear history").clicked() {
                self.activity.clear();
                self.selected = None;
                self.persist_activity();
            }
        });
        ui.separator();
        let details = self.selected.and_then(|i| self.activity.get(i)).map(describe);
        egui::TopBottomPanel::bottom("details").resizable(true).min_height(70.0).show_inside(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.label(details.unwrap_or_else(|| if rows.is_empty() { "No matching activity.".into() } else { "Select a result to inspect its evidence.".into() }));
            });
        });
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, ui.text_style_height(&egui::TextStyle::Body) + 6.0, rows.len(), |ui, range| {
            for index in &rows[range] {
                let row = &self.activity[*index];
                let verdict = if row.get("error").is_some() { "error" } else { row["verdict"].as_str().unwrap_or("") };
                let time = row["at"].as_str().map(|t| t.get(11..19).unwrap_or(t)).unwrap_or("");
                let score = row["score"].as_f64().map_or("—".to_string(), |s| format!("{:.0}%", s * 100.0));
                let text = format!("{time}  {:<15} {:<14} {:>5}  {}", row["source"].as_str().unwrap_or(""), verdict_label(verdict), score, row["name"].as_str().unwrap_or(""));
                let label = RichText::new(text).monospace().color(if verdict == "likely_ai" || verdict == "declared_ai" { verdict_color(verdict) } else { ui.visuals().text_color() });
                if ui.selectable_label(self.selected == Some(*index), label).clicked() {
                    self.selected = Some(*index);
                }
            }
        });
    }

    fn sources_page(&mut self, ui: &mut egui::Ui) {
        let mut restart = false;
        ui.heading("Background sources");
        ui.weak("Sources keep running while this window is minimized. Nothing leaves this device.");
        if ui.checkbox(&mut self.paused, "Pause background sources").changed() {
            if self.paused {
                self.queue.retain(|job| job.manual);
            }
            restart = true;
        }
        if ui.checkbox(&mut self.prefs.watch_clipboard, "Watch clipboard text").changed() {
            restart = true;
        }
        ui.add_space(6.0);
        ui.label(RichText::new("Watched folders").strong());
        let mut remove = None;
        for (index, folder) in self.prefs.folders.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(folder);
                if ui.small_button("Remove").clicked() {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            self.prefs.folders.remove(index);
            restart = true;
        }
        if ui.add_enabled(self.prefs.folders.len() < 12, egui::Button::new("Add folder…")).clicked()
            && let Some(folder) = rfd::FileDialog::new().pick_folder() {
                let folder = folder.to_string_lossy().into_owned();
                if !self.prefs.folders.contains(&folder) {
                    self.prefs.folders.push(folder);
                    restart = true;
                }
            }
        if !cfg!(target_os = "macos") && ui.checkbox(&mut self.prefs.start_at_login, "Start minimized at login").changed() {
            if let Err(error) = set_start_at_login(self.prefs.start_at_login) {
                self.notice = Some(error);
                self.prefs.start_at_login = !self.prefs.start_at_login;
            }
            self.save_prefs();
        }
        ui.add_space(10.0);
        ui.heading("Browser overlay");
        ui.weak("The browser extension outlines likely AI images in red and underlines likely AI paragraphs, using this device's models.");
        ui.horizontal_wrapped(|ui| {
            for browser in BROWSERS {
                if ui.button(format!("Install for {browser}")).clicked() {
                    self.notice = Some(match register_browser(browser) {
                        Ok(folder) => {
                            open_path(&folder);
                            format!("Connector ready. In {browser}'s extensions page, enable Developer mode, choose Load unpacked, and select {}.", folder.display())
                        }
                        Err(error) => error,
                    });
                }
            }
        });
        if restart {
            self.save_prefs();
            self.restart_sources(ui.ctx());
        }
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        let before = (self.scan.clone(), self.prefs.clone());
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("scan").num_columns(2).spacing([24.0, 8.0]).show(ui, |ui| {
                let s = &mut self.scan;
                ui.heading("Scoring");
                ui.end_row();
                for (label, value) in [("Text AI threshold", &mut s.text_threshold), ("Image AI threshold", &mut s.image_threshold)] {
                    ui.label(label);
                    ui.add(egui::Slider::new(value, 0.55..=0.99).fixed_decimals(2));
                    ui.end_row();
                }
                ui.label("Low AI signal threshold");
                ui.add(egui::Slider::new(&mut s.low_threshold, 0.01..=0.45).fixed_decimals(2));
                ui.end_row();
                ui.label("Disagreement threshold");
                ui.add(egui::Slider::new(&mut s.disagreement, 0.25..=0.98).fixed_decimals(2));
                ui.end_row();
                ui.heading("Text");
                ui.end_row();
                for (label, value, range) in [("Minimum input words", &mut s.min_words, 25..=250), ("Minimum words for a verdict", &mut s.verdict_words, 35..=450), ("Maximum passages", &mut s.max_passages, 1..=6)] {
                    ui.label(label);
                    ui.add(egui::Slider::new(value, range));
                    ui.end_row();
                }
                ui.heading("Images");
                ui.end_row();
                ui.label("Model views");
                egui::ComboBox::from_id_salt("views").selected_text(s.image_views.clone()).show_ui(ui, |ui| {
                    for view in IMAGE_VIEWS {
                        ui.selectable_value(&mut s.image_views, view.to_string(), view);
                    }
                });
                ui.end_row();
                ui.label("Minimum side for an image verdict (px)");
                ui.add(egui::Slider::new(&mut s.thumbnail_side, 64..=512));
                ui.end_row();
                ui.heading("Resources");
                ui.end_row();
                let cpus = std::thread::available_parallelism().map_or(1, |n| n.get() as u32).min(4);
                ui.label("CPU inference threads");
                ui.add(egui::Slider::new(&mut s.threads, 1..=cpus));
                ui.end_row();
                ui.label("Unload models after idle seconds");
                ui.add(egui::Slider::new(&mut s.idle_seconds, 2..=120));
                ui.end_row();
                ui.label("Cached results (0 disables)");
                ui.add(egui::Slider::new(&mut s.cache_entries, 0..=96));
                ui.end_row();
            });
            ui.add_space(6.0);
            for (key, label) in BOOLEANS.iter().zip(["Require English prose", "Omit URLs", "Remove repeated lines", "Show individual passage scores", "Check image metadata and Content Credentials", "Scan the first frame of animations"]) {
                ui.checkbox(self.scan.bool_mut(key), label);
            }
            ui.horizontal(|ui| {
                if ui.button("Reset scan settings").clicked() {
                    self.scan = Options::profile(&self.scan.profile);
                }
                if ui.button("Verify models").clicked() {
                    let models = model_directory();
                    self.models = Some(match verify_models(&models) {
                        Ok(result) => result.iter().map(|(name, v)| format!("{name}: {}", if v["ok"] == true { "verified" } else { "missing or changed" })).collect::<Vec<_>>().join(" · "),
                        Err(error) => error,
                    });
                }
            });
            if let Some(models) = &self.models {
                ui.weak(models);
            }
            ui.separator();
            let p = &mut self.prefs;
            egui::Grid::new("prefs").num_columns(2).spacing([24.0, 8.0]).show(ui, |ui| {
                ui.heading("Appearance");
                ui.end_row();
                ui.label("Theme");
                egui::ComboBox::from_id_salt("theme").selected_text(p.theme.clone()).show_ui(ui, |ui| {
                    for (name, _) in THEMES {
                        ui.selectable_value(&mut p.theme, name.to_string(), name);
                    }
                });
                ui.end_row();
                ui.label("Density");
                egui::ComboBox::from_id_salt("density").selected_text(p.density.clone()).show_ui(ui, |ui| {
                    for name in ["comfortable", "compact"] {
                        ui.selectable_value(&mut p.density, name.to_string(), name);
                    }
                });
                ui.end_row();
                ui.label("Interface text size");
                ui.add(egui::Slider::new(&mut p.font_size, 10..=20));
                ui.end_row();
                ui.heading("Batch and activity");
                ui.end_row();
                ui.label("Maximum files per batch");
                ui.add(egui::Slider::new(&mut p.batch_limit, 10..=500));
                ui.end_row();
                ui.label("Maximum remembered scans");
                ui.add(egui::Slider::new(&mut p.history_limit, 10..=500));
                ui.end_row();
                ui.heading("Background");
                ui.end_row();
                ui.label("Seconds between clipboard checks");
                ui.add(egui::Slider::new(&mut p.watch_interval, 1..=30));
                ui.end_row();
                ui.label("Ignore file patterns (comma-separated)");
                ui.text_edit_singleline(&mut p.ignore_patterns);
                ui.end_row();
            });
            for (value, label) in [
                (&mut p.always_on_top, "Keep window above other apps"),
                (&mut p.start_minimized, "Start minimized"),
                (&mut p.batch_recursive, "Include subfolders in batch scans"),
                (&mut p.confirm_large_batch, "Confirm batches over 40 files"),
                (&mut p.record_activity, "Save verdict history on this device"),
                (&mut p.show_names, "Keep file names in activity"),
                (&mut p.export_timestamps, "Include times in exported reports"),
                (&mut p.watch_text, "Scan text files in watched folders"),
                (&mut p.watch_images, "Scan images in watched folders"),
                (&mut p.watch_existing, "Scan existing files when starting watches"),
                (&mut p.notify_flags, "Request attention when a background scan flags AI"),
                (&mut p.auto_update, "Install updates from GitHub automatically"),
            ] {
                ui.checkbox(value, label);
            }
        });
        if (self.scan.clone(), self.prefs.clone()) != before {
            if !self.prefs.show_names && before.1.show_names {
                for row in &mut self.activity {
                    row.as_object_mut().map(|r| r.remove("name"));
                }
            }
            if self.prefs.record_activity != before.1.record_activity || self.prefs.show_names != before.1.show_names {
                self.persist_activity();
            }
            if self.prefs.history_limit < before.1.history_limit {
                self.activity.truncate(self.prefs.history_limit as usize);
            }
            self.apply_style(ui.ctx());
            self.save_prefs();
        }
    }
}

fn open_path(path: &Path) {
    let program = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let _ = Command::new(program).arg(path).spawn();
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if std::mem::take(&mut self.minimize) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        self.focused = ctx.input(|i| i.focused);
        self.receive(ctx);
        self.background();
        if !self.changed.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() {
            let mut files = Vec::new();
            for path in dropped {
                if path.is_dir() {
                    files.extend(folder_files(&path, &self.prefs, self.prefs.batch_recursive));
                } else if eligible(&path, &self.prefs) {
                    files.push(path);
                }
            }
            self.page = Page::Scan;
            self.start_batch(files);
        }
        egui::TopBottomPanel::top("bar").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("⌖ Top Frame Detect").strong());
                ui.separator();
                for (page, label) in [(Page::Scan, "Scan"), (Page::Activity, "Activity"), (Page::Sources, "Sources"), (Page::Settings, "Settings")] {
                    ui.selectable_value(&mut self.page, page, label);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut profile = self.scan.profile.clone();
                    egui::ComboBox::from_id_salt("profile").selected_text(if profile == "provenance" { "Provenance only".into() } else { capitalize(&profile) }).show_ui(ui, |ui| {
                        for name in PROFILES {
                            ui.selectable_value(&mut profile, name.to_string(), if name == "provenance" { "Provenance only".into() } else { capitalize(name) });
                        }
                    });
                    if profile != self.scan.profile {
                        let keep = (self.scan.threads, self.scan.idle_seconds, self.scan.cache_entries);
                        self.scan = Options::profile(&profile);
                        (self.scan.threads, self.scan.idle_seconds, self.scan.cache_entries) = keep;
                        self.save_prefs();
                    }
                    if self.paused {
                        ui.label(RichText::new("Paused").color(verdict_color("uncertain")));
                    } else if !self.watchers.is_empty() || self.clipboard_stop.is_some() {
                        ui.weak(format!("Watching {} source{}", self.watchers.len() + usize::from(self.clipboard_stop.is_some()), if self.watchers.len() + usize::from(self.clipboard_stop.is_some()) == 1 { "" } else { "s" }));
                    }
                });
            });
            ui.add_space(4.0);
        });
        if let Some(notice) = self.notice.clone() {
            egui::TopBottomPanel::bottom("notice").show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(notice);
                    if ui.small_button("Dismiss").clicked() {
                        self.notice = None;
                    }
                });
            });
        }
        egui::CentralPanel::default().show(ctx, |ui| match self.page {
            Page::Scan => self.scan_page(ui),
            Page::Activity => self.activity_page(ui),
            Page::Sources => self.sources_page(ui),
            Page::Settings => self.settings_page(ui),
        });
        if let Some(files) = self.pending_batch.clone() {
            egui::Modal::new(egui::Id::new("confirm")).show(ctx, |ui| {
                ui.label(format!("Scan {} files? Large batches can take a while.", files.len()));
                ui.horizontal(|ui| {
                    if ui.button("Scan").clicked() {
                        self.start_batch(files.clone());
                        self.pending_batch = None;
                    }
                    if ui.button("Cancel").clicked() {
                        self.pending_batch = None;
                    }
                });
            });
        }
        if self.smoke {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(stop) = self.clipboard_stop.take() {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

#[cfg(windows)]
fn detach_console() {
    // Started from Explorer, the console belongs to us alone: hide it for the GUI.
    unsafe extern "system" {
        fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
        fn FreeConsole() -> i32;
    }
    let mut pids = [0u32; 2];
    unsafe {
        if GetConsoleProcessList(pids.as_mut_ptr(), 2) == 1 {
            FreeConsole();
        }
    }
}

pub fn launch(args: &[String]) -> i32 {
    #[cfg(windows)]
    detach_console();
    let smoke = args.iter().any(|a| a == "--ui-smoke");
    let prefs = Preferences::load();
    let minimized = args.iter().any(|a| a == "--minimized") || prefs.start_minimized;
    let viewport = egui::ViewportBuilder::default()
        .with_title("Top Frame Detect")
        .with_inner_size([980.0, 700.0])
        .with_min_inner_size([680.0, 460.0])
        .with_app_id("topframe-detect")
        .with_drag_and_drop(true);
    let run = |renderer| {
        let options = eframe::NativeOptions { viewport: viewport.clone(), persist_window: false, renderer, ..Default::default() };
        eframe::run_native("Top Frame Detect", options, Box::new(move |cc| Ok(Box::new(App::new(cc, smoke, minimized && !smoke)))))
    };
    let result = run(eframe::Renderer::Glow);
    #[cfg(windows)]
    let result = result.or_else(|error| {
        eprintln!("OpenGL unavailable ({error}); using Direct3D.");
        run(eframe::Renderer::Wgpu)
    });
    match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("Top Frame Detect could not open a window: {error}");
            1
        }
    }
}
