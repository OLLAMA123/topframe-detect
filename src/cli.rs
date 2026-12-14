//! Command line scans: files, folders and standard input.
use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;

use serde_json::{Map, Value, json};

use crate::detect::{Detector, MAX_TEXT, reply};
use crate::options::{Options, PROFILES};
use crate::workspace::{Preferences, activity_record, export, folder_files, group_files, read_json, verify_models};

const USAGE: &str = "usage: topframe-detect [FILES...] [--stdin] [--folder DIR] [--recursive]
                      [--profile balanced|quick|detailed|cautious|provenance]
                      [--options FILE.json] [--output FILE.csv|FILE.json]
                      [--ndjson] [--summary] [--fail-on-ai] [--verify-models]
       topframe-detect --gui [--minimized]     open the Workbench
       topframe-detect --desktop               framed stdio worker

Exit codes: 0 ok, 2 an item could not be scanned, 3 --fail-on-ai flagged an item.";

fn fail(message: &str) -> i32 {
    eprintln!("topframe-detect: {message}\n{USAGE}");
    2
}

pub fn main(args: &[String], models: PathBuf) -> i32 {
    let (mut files, mut stdin, mut folder, mut recursive, mut profile) = (Vec::new(), false, None, false, "balanced".to_string());
    let (mut options_file, mut output, mut ndjson, mut summary, mut fail_on_ai, mut verify) = (None, None, false, false, false, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().cloned().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--stdin" => stdin = true,
            "--recursive" => recursive = true,
            "--ndjson" => ndjson = true,
            "--summary" => summary = true,
            "--fail-on-ai" => fail_on_ai = true,
            "--verify-models" => verify = true,
            "--folder" => match value("--folder") { Ok(v) => folder = Some(PathBuf::from(v)), Err(e) => return fail(&e) },
            "--options" => match value("--options") { Ok(v) => options_file = Some(PathBuf::from(v)), Err(e) => return fail(&e) },
            "--output" => match value("--output") { Ok(v) => output = Some(PathBuf::from(v)), Err(e) => return fail(&e) },
            "--profile" => match value("--profile") {
                Ok(v) if PROFILES.contains(&v.as_str()) => profile = v,
                _ => return fail("--profile must be balanced, quick, detailed, cautious or provenance"),
            },
            "--version" => {
                println!("Top Frame Detect {}", env!("CARGO_PKG_VERSION"));
                return 0;
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return 0;
            }
            flag if flag.starts_with("--") => return fail(&format!("unknown option {flag}")),
            file => files.push(PathBuf::from(file)),
        }
    }
    if verify {
        return match verify_models(&models) {
            Ok(result) => {
                let ok = result.values().all(|v| v["ok"] == true);
                println!("{}", Value::Object(result));
                if ok { 0 } else { 2 }
            }
            Err(error) => fail(&error),
        };
    }
    let mut scan = Map::new();
    scan.insert("profile".into(), profile.into());
    if let Some(path) = options_file {
        match read_json(&path) {
            Some(Value::Object(source)) => scan.extend(source),
            _ => return fail("--options must name a JSON object file under 2 MB"),
        }
    }
    let scan = Options::parse(Some(&Value::Object(scan))).as_value();
    let mut requests: Vec<(String, String)> = Vec::new();
    if stdin {
        let mut text = String::new();
        if std::io::stdin().take(MAX_TEXT as u64 * 4 + 1).read_to_string(&mut text).is_err() {
            return fail("standard input must be UTF-8 text");
        }
        requests.push(("text".into(), text));
    }
    if let Some(folder) = folder {
        files.extend(folder_files(&folder, &Preferences::load(), recursive));
    }
    requests.extend(group_files(files).into_iter().map(|f| ("file".into(), f.to_string_lossy().into_owned())));
    if requests.is_empty() {
        return fail("choose files, --folder or --stdin");
    }
    let mut detector = Detector::new(models);
    let mut rows = Vec::new();
    for (kind, data) in requests {
        let response = reply(&mut detector, &json!({"kind": kind, "data": data, "options": scan}), false);
        rows.push(activity_record(&response, "CLI", (kind == "file").then_some(data.as_str())));
        if ndjson {
            println!("{}", rows.last().unwrap());
        }
    }
    if let Some(path) = output
        && let Err(error) = export(&path, &rows, true) {
            return fail(&format!("could not write {}: {error}", path.display()));
        }
    if summary {
        let mut counts = BTreeMap::new();
        for row in &rows {
            *counts.entry(row.get("verdict").and_then(Value::as_str).unwrap_or("error").to_string()).or_insert(0) += 1;
        }
        let line = serde_json::to_string(&counts).unwrap_or_default();
        if ndjson { eprintln!("{line}") } else { println!("{line}") }
    } else if !ndjson {
        if rows.len() == 1 {
            let mut row = rows[0].as_object().cloned().unwrap_or_default();
            for key in ["source", "at", "name"] {
                row.remove(key);
            }
            println!("{}", Value::Object(row));
        } else {
            println!("{}", Value::Array(rows.clone()));
        }
    }
    if rows.iter().any(|r| r.get("error").is_some()) {
        return 2;
    }
    if fail_on_ai && rows.iter().any(|r| matches!(r.get("verdict").and_then(Value::as_str), Some("likely_ai" | "declared_ai"))) {
        return 3;
    }
    0
}
