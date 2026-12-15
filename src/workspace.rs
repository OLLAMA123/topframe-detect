//! Local preferences, bounded folder discovery, exports and installation helpers.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::formats::{IMAGE_SUFFIXES, TEXT_SUFFIXES};

pub const HOST: &str = "io.github.ollama123.topframe_detect";
pub const MANIFEST: &str = include_str!("../models.json");
pub const BROWSERS: [&str; 4] = ["Chrome", "Chromium", "Edge", "Brave"];

pub fn verdict_label(verdict: &str) -> &'static str {
    match verdict {
        "likely_ai" => "Likely AI",
        "declared_ai" => "AI declared",
        "low_signal" => "Low AI signal",
        "mixed" => "Mixed signals",
        "error" => "Could not scan",
        _ => "Uncertain",
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub theme: String,
    pub density: String,
    pub font_size: u32,
    pub always_on_top: bool,
    pub start_minimized: bool,
    pub start_at_login: bool,
    pub watch_clipboard: bool,
    pub watch_interval: u32,
    pub folders: Vec<String>,
    pub watch_text: bool,
    pub watch_images: bool,
    pub watch_existing: bool,
    pub ignore_patterns: String,
    pub batch_recursive: bool,
    pub batch_limit: u32,
    pub record_activity: bool,
    pub show_names: bool,
    pub history_limit: u32,
    pub export_timestamps: bool,
    pub confirm_large_batch: bool,
    pub notify_flags: bool,
    pub auto_update: bool,
    pub scan: Map<String, Value>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: "graphite".into(),
            density: "comfortable".into(),
            font_size: 13,
            always_on_top: false,
            start_minimized: false,
            start_at_login: false,
            watch_clipboard: false,
            watch_interval: 3,
            folders: Vec::new(),
            watch_text: true,
            watch_images: true,
            watch_existing: false,
            ignore_patterns: String::new(),
            batch_recursive: false,
            batch_limit: 100,
            record_activity: false,
            show_names: false,
            history_limit: 100,
            export_timestamps: true,
            confirm_large_batch: true,
            notify_flags: true,
            auto_update: true,
            scan: Map::new(),
        }
    }
}

impl Preferences {
    /// Keep each stored value only when it deserializes on its own, so one bad field never resets the rest; then clamp.
    pub fn load() -> Self {
        Self::from_stored(&read_json(&config_directory().join("settings.json")).unwrap_or(Value::Null))
    }

    fn from_stored(stored: &Value) -> Self {
        let defaults = serde_json::to_value(Self::default()).unwrap();
        let mut merged = defaults.clone();
        if let (Some(target), Some(source)) = (merged.as_object_mut(), stored.as_object()) {
            for (key, slot) in target.iter_mut() {
                if let Some(value) = source.get(key) {
                    let mut trial = defaults.clone();
                    trial[key.as_str()] = value.clone();
                    if serde_json::from_value::<Self>(trial).is_ok() {
                        *slot = value.clone();
                    }
                }
            }
        }
        let mut prefs: Self = serde_json::from_value(merged).unwrap_or_default();
        prefs.folders.truncate(12);
        prefs.history_limit = prefs.history_limit.clamp(10, 500);
        prefs.watch_interval = prefs.watch_interval.clamp(1, 30);
        prefs.font_size = prefs.font_size.clamp(10, 20);
        prefs.batch_limit = prefs.batch_limit.clamp(10, 500);
        prefs
    }

    pub fn save(&self) -> std::io::Result<()> {
        atomic_json(&config_directory().join("settings.json"), &serde_json::to_value(self)?)
    }
}

pub fn config_directory() -> PathBuf {
    if let Some(state) = std::env::var_os("TOPFRAME_STATE") {
        return PathBuf::from(state);
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default();
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map_or(home.join("AppData/Local"), PathBuf::from).join("Top Frame Detect")
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Top Frame Detect")
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map_or(home.join(".config"), PathBuf::from).join("topframe-detect")
    }
}

pub fn read_json(path: &Path) -> Option<Value> {
    if std::fs::metadata(path).ok()?.len() >= 2_000_000 {
        return None;
    }
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

pub fn atomic_json(path: &Path, payload: &Value) -> std::io::Result<()> {
    atomic_write(path, &serde_json::to_vec_pretty(payload)?)
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let staging = parent.join(format!(".{}.{}.tmp", path.file_name().and_then(|n| n.to_str()).unwrap_or("file"), std::process::id()));
    let written = std::fs::File::create(&staging).and_then(|mut file| file.write_all(bytes).and_then(|_| file.sync_all()));
    let renamed = written.and_then(|_| std::fs::rename(&staging, path));
    if renamed.is_err() {
        let _ = std::fs::remove_file(&staging);
    }
    renamed
}

/// ISO 8601 UTC with seconds, e.g. 2026-12-14T18:03:09+00:00.
pub fn timestamp() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}+00:00", rest / 3600, rest % 3600 / 60, rest % 60)
}

pub fn activity_record(answer: &Value, source: &str, item: Option<&str>) -> Value {
    let mut record = Map::new();
    record.insert("at".into(), timestamp().into());
    record.insert("source".into(), source.into());
    if let Some(map) = answer.as_object() {
        record.extend(map.clone());
    }
    if let Some(name) = item.and_then(|p| Path::new(p).file_name()).and_then(|n| n.to_str()) {
        record.insert("name".into(), name.into());
    }
    Value::Object(record)
}

fn csv_cell(value: &Value) -> String {
    let text = match value {
        Value::Null => String::new(),
        Value::String(s) => {
            // Block spreadsheet formula interpretation of filenames or imported strings.
            if s.trim_start().starts_with(['=', '+', '-', '@']) { format!("'{s}") } else { s.clone() }
        }
        Value::Array(items) => items.iter().map(|v| v.as_str().map_or_else(|| v.to_string(), String::from)).collect::<Vec<_>>().join("; "),
        other => other.to_string(),
    };
    if text.contains([',', '"', '\n', '\r']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text }
}

pub fn export(path: &Path, rows: &[Value], timestamps: bool) -> std::io::Result<()> {
    let fields: Vec<&str> = ["at", "source", "name", "kind", "verdict", "score", "milliseconds", "profile", "evidence", "error"]
        .into_iter().filter(|f| timestamps || *f != "at").collect();
    let selected: Vec<Map<String, Value>> = rows.iter().map(|row| {
        fields.iter().filter_map(|f| row.get(*f).map(|v| (f.to_string(), v.clone()))).collect()
    }).collect();
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")) {
        let mut out = fields.join(",") + "\r\n";
        for row in &selected {
            out += &fields.iter().map(|f| row.get(*f).map_or(String::new(), csv_cell)).collect::<Vec<_>>().join(",");
            out += "\r\n";
        }
        atomic_write(path, out.as_bytes())
    } else {
        atomic_json(path, &Value::Array(selected.into_iter().map(Value::Object).collect()))
    }
}

/// Glob with `*` and `?`, case-insensitive.
pub fn glob(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.to_lowercase().chars().collect(), name.to_lowercase().chars().collect());
    let (mut pi, mut ni, mut star, mut mark) = (0, 0, None, 0);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

pub fn suffix(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase()
}

pub fn is_image(path: &Path) -> bool {
    IMAGE_SUFFIXES.contains(&suffix(path).as_str())
}

pub fn eligible(path: &Path, prefs: &Preferences) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let ext = suffix(path);
    (TEXT_SUFFIXES.contains(&ext.as_str()) || IMAGE_SUFFIXES.contains(&ext.as_str()))
        && !name.starts_with('.')
        && !prefs.ignore_patterns.split(',').map(str::trim).filter(|p| !p.is_empty()).any(|p| glob(p, name))
}

/// Supported files in a folder, sorted, without following links, capped at the batch limit.
pub fn folder_files(directory: &Path, prefs: &Preferences, recursive: bool) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        let mut folders = Vec::new();
        for entry in entries {
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_dir() {
                if recursive && !entry.file_name().to_string_lossy().starts_with('.') {
                    folders.push(path);
                }
            } else if kind.is_file() && eligible(&path, prefs) {
                found.push(path);
                if found.len() >= prefs.batch_limit as usize {
                    return found;
                }
            }
        }
        pending.extend(folders.into_iter().rev());
    }
    found
}

/// Text before images so each model loads once per batch.
pub fn group_files(mut items: Vec<PathBuf>) -> Vec<PathBuf> {
    items.sort_by_key(|p| is_image(p));
    items
}

pub fn verify_models(directory: &Path) -> Result<Map<String, Value>, String> {
    let manifest: Value = read_json(&directory.join("models.json")).or_else(|| serde_json::from_str(MANIFEST).ok()).ok_or("Model manifest unavailable.")?;
    let mut result = Map::new();
    for (name, asset) in manifest.as_object().ok_or("Model manifest unavailable.")? {
        let path = directory.join(name);
        let bytes = asset["bytes"].as_u64().unwrap_or(0);
        let ok = std::fs::metadata(&path).is_ok_and(|m| m.len() == bytes)
            && std::fs::File::open(&path).ok().and_then(|mut file| {
                let mut hasher = Sha256::new();
                std::io::copy(&mut file, &mut hasher).ok()?;
                Some(format!("{:x}", hasher.finalize()))
            }).as_deref() == asset["sha256"].as_str();
        result.insert(name.clone(), json!({"ok": ok, "bytes": bytes}));
    }
    Ok(result)
}

fn executable() -> PathBuf {
    std::env::current_exe().and_then(|p| p.canonicalize()).unwrap_or_default()
}

/// Packaged layouts keep models beside the binary or one level up.
pub fn model_directory() -> PathBuf {
    if let Some(models) = std::env::var_os("TOPFRAME_MODELS") {
        return PathBuf::from(models);
    }
    let exe = executable();
    let candidates: Vec<PathBuf> = exe.ancestors().skip(1).take(4).map(|p| p.join("models")).collect();
    candidates.iter().find(|p| p.join("text.onnx").is_file()).or(candidates.get(1)).cloned().unwrap_or_else(|| PathBuf::from("models"))
}

pub const RUNTIME: &str = if cfg!(windows) { "onnxruntime.dll" } else if cfg!(target_os = "macos") { "libonnxruntime.dylib" } else { "libonnxruntime.so" };

/// ONNX Runtime ships beside the models (or the binary); ORT_DYLIB_PATH overrides.
pub fn runtime_library(models: &Path) -> PathBuf {
    if let Some(path) = std::env::var_os("ORT_DYLIB_PATH").filter(|p| !p.is_empty()) {
        return PathBuf::from(path);
    }
    let beside = executable().parent().map(|p| p.join(RUNTIME));
    [Some(models.join(RUNTIME)), beside].into_iter().flatten().find(|p| p.is_file()).unwrap_or_else(|| models.join(RUNTIME))
}

pub fn extension_path() -> Option<PathBuf> {
    let exe = executable();
    exe.ancestors().skip(1).take(4).flat_map(|p| [p.join("BrowserExtension"), p.join("browser")]).find(|p| p.join("manifest.json").is_file())
}

pub fn extension_id(key: &str) -> Option<String> {
    use base64::Engine;
    let der = base64::engine::general_purpose::STANDARD.decode(key).ok()?;
    let hex = format!("{:x}", Sha256::digest(der));
    Some(hex[..32].chars().map(|c| (b'a' + c.to_digit(16).unwrap() as u8) as char).collect())
}

/// Register the Native Messaging host for one Chromium browser. Returns the extension folder.
pub fn register_browser(browser: &str) -> Result<PathBuf, String> {
    let folder = extension_path().ok_or("Use the packaged application to install the browser connector.")?;
    let manifest = read_json(&folder.join("manifest.json")).unwrap_or(Value::Null);
    let id = manifest["key"].as_str().and_then(extension_id).ok_or("The browser extension manifest is missing its key.")?;
    let values = json!({
        "name": HOST, "description": "Top Frame Detect local worker", "path": executable(),
        "type": "stdio", "allowed_origins": [format!("chrome-extension://{id}/")],
    });
    let (mac, linux, windows) = match browser {
        "Chrome" => ("Google/Chrome", "google-chrome", r"Google\Chrome"),
        "Chromium" => ("Chromium", "chromium", "Chromium"),
        "Edge" => ("Microsoft Edge", "microsoft-edge", r"Microsoft\Edge"),
        "Brave" => ("BraveSoftware/Brave-Browser", "BraveSoftware/Brave-Browser", r"BraveSoftware\Brave-Browser"),
        _ => return Err("Unknown browser.".into()),
    };
    let fail = |e: std::io::Error| e.to_string();
    if cfg!(windows) {
        let path = config_directory().join(format!("{HOST}.json"));
        atomic_json(&path, &values).map_err(fail)?;
        let key = format!(r"HKCU\Software\{windows}\NativeMessagingHosts\{HOST}");
        let status = std::process::Command::new("reg").args(["add", &key, "/ve", "/t", "REG_SZ", "/d"]).arg(&path).arg("/f").status().map_err(fail)?;
        if !status.success() {
            return Err("Could not register the browser connector.".into());
        }
    } else {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let base = if cfg!(target_os = "macos") {
            home.join("Library/Application Support").join(mac)
        } else {
            std::env::var_os("XDG_CONFIG_HOME").map_or(home.join(".config"), PathBuf::from).join(linux)
        };
        atomic_json(&base.join("NativeMessagingHosts").join(format!("{HOST}.json")), &values).map_err(fail)?;
    }
    Ok(folder)
}

/// Start the Workbench minimized at login (Windows and Linux; the Mac app uses Login Items).
pub fn set_start_at_login(enabled: bool) -> Result<(), String> {
    let exe = executable();
    if cfg!(windows) {
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        let mut command = std::process::Command::new("reg");
        if enabled {
            command.args(["add", key, "/v", "Top Frame Detect", "/t", "REG_SZ", "/d", &format!("\"{}\" --gui --minimized", exe.display()), "/f"]);
        } else {
            command.args(["delete", key, "/v", "Top Frame Detect", "/f"]);
        }
        let ok = command.status().map_err(|e| e.to_string())?.success();
        return if ok || !enabled { Ok(()) } else { Err("Could not update login items.".into()) };
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let entry = std::env::var_os("XDG_CONFIG_HOME").map_or(home.join(".config"), PathBuf::from).join("autostart/topframe-detect.desktop");
    if enabled {
        let desktop = format!("[Desktop Entry]\nType=Application\nName=Top Frame Detect\nExec=\"{}\" --gui --minimized\nX-GNOME-Autostart-enabled=true\n", exe.display());
        atomic_write(&entry, desktop.as_bytes()).map_err(|e| e.to_string())
    } else {
        match std::fs::remove_file(entry) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_bad_preference_keeps_the_rest() {
        let prefs = Preferences::from_stored(&serde_json::json!({"theme": "daylight", "folders": [1, 2], "font_size": 99, "watch_interval": 5_000_000_000u64}));
        assert_eq!(prefs.theme, "daylight");
        assert!(prefs.folders.is_empty());
        assert_eq!(prefs.font_size, 20);
        assert_eq!(prefs.watch_interval, Preferences::default().watch_interval);
    }

    #[test]
    fn globs_eligibility_and_order() {
        assert!(glob("*.tmp", "a.TMP"));
        assert!(glob("draft-??.md", "draft-01.md"));
        assert!(!glob("draft-?.md", "draft-01.md"));
        let prefs = Preferences { ignore_patterns: "*.log, secret*".into(), ..Default::default() };
        assert!(eligible(Path::new("a/notes.md"), &prefs));
        assert!(!eligible(Path::new("a/run.log"), &prefs));
        assert!(!eligible(Path::new("a/.hidden.md"), &prefs));
        assert!(!eligible(Path::new("a/secret.png"), &prefs));
        assert!(!eligible(Path::new("a/app.exe"), &prefs));
        let ordered = group_files(vec!["b.png".into(), "a.txt".into()]);
        assert_eq!(ordered[0], PathBuf::from("a.txt"));
    }

    #[test]
    fn csv_blocks_formulas_and_quotes() {
        let dir = std::env::temp_dir().join(format!("topframe-export-{}", std::process::id()));
        let path = dir.join("out.csv");
        export(&path, &[json!({"name": "=cmd()", "verdict": "likely_ai", "evidence": ["a, b", "c"], "score": 0.9})], false).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("source,name,kind"));
        assert!(text.contains("'=cmd()"));
        assert!(text.contains("\"a, b; c\""));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn timestamps_and_ids() {
        let now = timestamp();
        assert_eq!(now.len(), 25);
        assert!(now.starts_with("20"));
        // Key from the shipped extension manifest.
        let manifest: Value = serde_json::from_str(include_str!("../browser/manifest.json")).unwrap();
        assert_eq!(extension_id(manifest["key"].as_str().unwrap()).unwrap(), "igkcgpaneompppgaefdiflblleafgopc");
    }
}
