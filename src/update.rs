//! Self-update from the project's GitHub releases. Uses the system's curl and
//! archive tools so the binary carries no HTTP or TLS stack of its own.
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const REPO: &str = "OLLAMA123/topframe-detect";
const ASSET: &str = if cfg!(target_os = "macos") {
    "Top-Frame-Detect-macOS-arm64.zip"
} else if cfg!(windows) {
    "Top-Frame-Detect-Windows-x64.zip"
} else {
    "Top-Frame-Detect-Linux-x64.tar.gz"
};
pub const UPDATED: i32 = 10;

fn newer(tag: &str, current: &str) -> bool {
    let parse = |v: &str| v.trim_start_matches('v').split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parse(tag) > parse(current)
}

fn tool(program: &str) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut command = Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // CREATE_NO_WINDOW
    command
}

fn run(command: &mut Command) -> Result<Vec<u8>, String> {
    let output = command.output().map_err(|e| format!("Could not start {:?}: {e}", command.get_program()))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

fn curl(url: &str, file: Option<&Path>) -> Result<Vec<u8>, String> {
    let mut command = tool("curl");
    command.args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "--max-time", "900"]);
    if url.starts_with("https://api.github.com/") {
        command.args(["-H", "Accept: application/vnd.github+json"]);
    }
    if let Some(file) = file {
        command.arg("-o").arg(file);
    }
    run(command.arg(url))
}

/// The installed package: the .app bundle on macOS, the folder holding the binary elsewhere.
/// Development builds (no packaged models beside them) are never touched.
fn install_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if cfg!(target_os = "macos") {
        let exe = exe.canonicalize().ok()?;
        let root = exe.ancestors().nth(4)?;
        (root.extension().is_some_and(|e| e == "app") && root.join("Contents/Resources/models/text.onnx").is_file()).then(|| root.to_path_buf())
    } else {
        let root = exe.parent()?;
        root.join("models").join("text.onnx").is_file().then(|| root.to_path_buf())
    }
}

/// Returns the new tag when an update was installed, `None` when already current.
pub fn update() -> Result<Option<String>, String> {
    let root = install_root().ok_or("Updates apply to installed packages only.")?;
    let release: serde_json::Value = serde_json::from_slice(&curl(&format!("https://api.github.com/repos/{REPO}/releases/latest"), None)?)
        .map_err(|_| "GitHub returned unexpected release data.")?;
    let tag = release["tag_name"].as_str().filter(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'));
    let tag = tag.ok_or("GitHub returned unexpected release data.")?;
    if !newer(tag, env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    let parent = root.parent().ok_or("Install folder has no parent.")?;
    // Work beside the install so the final swap is a same-volume rename.
    let work = parent.join(format!(".topframe-update-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(work.join("new")).map_err(|e| format!("Cannot write beside {}: {e}", root.display()))?;
    let result = install(&root, &work, tag);
    let _ = fs::remove_dir_all(&work);
    result.map(|()| Some(tag.to_string()))
}

fn install(root: &Path, work: &Path, tag: &str) -> Result<(), String> {
    let base = format!("https://github.com/{REPO}/releases/download/{tag}/{ASSET}");
    let archive = work.join(ASSET);
    curl(&base, Some(&archive))?;
    let listed = String::from_utf8_lossy(&curl(&format!("{base}.sha256"), None)?).split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
    let mut hasher = Sha256::new();
    std::io::copy(&mut fs::File::open(&archive).map_err(|e| e.to_string())?, &mut hasher).map_err(|e| e.to_string())?;
    if format!("{:x}", hasher.finalize()) != listed {
        return Err("Downloaded update failed its checksum.".into());
    }
    let unpacked = work.join("new");
    if cfg!(target_os = "macos") {
        run(tool("ditto").args(["-x", "-k"]).arg(&archive).arg(&unpacked))?;
    } else {
        run(tool("tar").arg("-xf").arg(&archive).arg("-C").arg(&unpacked))?;
    }
    let fresh = fs::read_dir(&unpacked).map_err(|e| e.to_string())?.flatten().map(|e| e.path())
        .find(|p| p.is_dir() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(['.', '_'])))
        .ok_or("Update archive is empty.")?;
    let marker = if cfg!(target_os = "macos") { "Contents/Resources/models/text.onnx" } else { "models/text.onnx" };
    if !fresh.join(marker).is_file() {
        return Err("Update archive has an unexpected layout.".into());
    }
    swap(root, &fresh, work)
}

#[cfg(not(windows))]
fn swap(root: &Path, fresh: &Path, work: &Path) -> Result<(), String> {
    // Running programs keep their open files, so the whole folder can move at once.
    let old = work.join("old");
    fs::rename(root, &old).map_err(|e| format!("Cannot replace {}: {e}", root.display()))?;
    fs::rename(fresh, root).map_err(|e| {
        let _ = fs::rename(&old, root);
        format!("Cannot install update: {e}")
    })
}

#[cfg(windows)]
fn swap(root: &Path, fresh: &Path, _work: &Path) -> Result<(), String> {
    // Windows locks running files against replacement but allows renaming them, so each file
    // moves aside into .old-update (removed on the next start) before the new one takes its place.
    let aside = root.join(".old-update");
    let mut stack = vec![fresh.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let relative = path.strip_prefix(fresh).map_err(|e| e.to_string())?;
            let target = root.join(relative);
            if target.exists() {
                let moved = aside.join(relative);
                fs::create_dir_all(moved.parent().unwrap()).map_err(|e| e.to_string())?;
                let _ = fs::remove_file(&moved);
                fs::rename(&target, &moved).map_err(|e| format!("Cannot replace {}: {e}", target.display()))?;
            }
            fs::create_dir_all(target.parent().unwrap()).map_err(|e| e.to_string())?;
            fs::rename(&path, &target).map_err(|e| format!("Cannot install {}: {e}", target.display()))?;
        }
    }
    Ok(())
}

/// Removes files a previous Windows update moved aside.
pub fn clean_up() {
    if cfg!(windows)
        && let Some(root) = install_root() {
            let _ = fs::remove_dir_all(root.join(".old-update"));
        }
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_order() {
        assert!(super::newer("v0.3.1", "0.3.0"));
        assert!(super::newer("v0.10.0", "0.9.9"));
        assert!(!super::newer("v0.3.0", "0.3.0"));
        assert!(!super::newer("v0.2.9", "0.3.0"));
    }
}
