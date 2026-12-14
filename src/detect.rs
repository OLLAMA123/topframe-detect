//! Local text and image inference shared by the menu bar, Workbench, CLI and browser.
use std::collections::VecDeque;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Instant;

use base64::Engine;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use ort::session::Session;
use ort::value::Tensor;
use regex::Regex;
use serde_json::{Map, Value, json};
use tokenizers::Tokenizer;

use crate::formats::{self, DocumentError, IMAGE_SUFFIXES, MAX_DOCUMENT, TEXT_SUFFIXES};
use crate::normalize::{normalize_text, words};
use crate::options::Options;

pub const MAX_TEXT: usize = 24_000;
pub const MAX_IMAGE: usize = 12 * 1024 * 1024;
pub const MAX_MESSAGE: usize = 17 * 1024 * 1024;
/// Page paragraphs sent in one browser request.
pub const MAX_BATCH: usize = 32;
const MAX_BATCH_ITEM: usize = 8_000;
const ENGLISH: &[&str] = &["a", "an", "and", "are", "as", "at", "be", "been", "but", "by", "can", "did", "do", "does", "for", "from", "had", "has", "have", "he", "her", "how", "i", "if", "in", "is", "it", "its", "my", "of", "on", "or", "our", "she", "so", "than", "that", "the", "their", "them", "there", "they", "this", "to", "was", "we", "were", "what", "when", "which", "who", "will", "with", "would", "you", "your"];
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://\S+").unwrap());
static SECTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\s*\n").unwrap());

#[derive(Debug)]
pub enum Failure {
    /// Shown to the user as is.
    Invalid(String),
    Io,
    Inference,
}

impl From<DocumentError> for Failure {
    fn from(error: DocumentError) -> Self {
        Failure::Invalid(error.0)
    }
}

impl From<ort::Error> for Failure {
    fn from(_: ort::Error) -> Self {
        Failure::Inference
    }
}

fn invalid<T>(message: &str) -> Result<T, Failure> {
    Err(Failure::Invalid(message.into()))
}

pub fn score_from_logit(logit: f32) -> Result<f64, Failure> {
    if !logit.is_finite() {
        return Err(Failure::Inference);
    }
    Ok(1.0 / (1.0 + (-(logit as f64).clamp(-30.0, 30.0)).exp()))
}

fn result(kind: &str, verdict: &str, evidence: Vec<String>, score: Option<f64>) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("kind".into(), kind.into());
    map.insert("verdict".into(), verdict.into());
    map.insert("score".into(), score.map_or(Value::Null, Value::from));
    map.insert("evidence".into(), evidence.into());
    map
}

fn round5(value: f64) -> f64 {
    (value * 1e5).round() / 1e5
}

/// Python-compatible `round` for evenly spaced sample indices.
fn spread<T: Clone>(items: &[T], count: usize) -> Vec<T> {
    if items.len() <= count {
        return items.to_vec();
    }
    (0..count).map(|i| items[((i * (items.len() - 1)) as f64 / (count.max(2) - 1) as f64).round_ties_even() as usize].clone()).collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Text,
    Image,
}

pub struct Detector {
    directory: PathBuf,
    /// One model at a time keeps peak memory near a single network.
    session: Option<(Kind, u32, Session)>,
    tokenizer: Option<Tokenizer>,
    environment: Option<ort::environment::Environment>,
    pub options: Options,
    cache: VecDeque<(String, Map<String, Value>)>,
}

impl Detector {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory, session: None, tokenizer: None, environment: None, options: Options::default(), cache: VecDeque::new() }
    }

    #[cfg(test)]
    pub fn active_kind(&self) -> Option<Kind> {
        self.session.as_ref().map(|s| s.0)
    }

    #[cfg(test)]
    pub fn has_tokenizer(&self) -> bool {
        self.tokenizer.is_some()
    }

    /// Drop loaded networks; the next scan reloads them.
    pub fn unload(&mut self) {
        self.session = None;
        self.tokenizer = None;
    }

    fn cached(&mut self, category: &str, data: &[u8], scan: impl FnOnce(&mut Self) -> Result<Map<String, Value>, Failure>) -> Result<Map<String, Value>, Failure> {
        let limit = self.options.cache_entries as usize;
        if limit == 0 {
            self.cache.clear();
            return scan(self);
        }
        let key = format!("{category}:{}:{}", blake3::hash(data).to_hex(), self.options.key());
        if let Some(index) = self.cache.iter().position(|(k, _)| *k == key) {
            let entry = self.cache.remove(index).unwrap();
            let mut hit = entry.1.clone();
            hit.insert("cached".into(), true.into());
            self.cache.push_back(entry);
            return Ok(hit);
        }
        let answer = scan(self)?;
        self.cache.push_back((key, answer.clone()));
        while self.cache.len() > limit {
            self.cache.pop_front();
        }
        Ok(answer)
    }

    fn model(&mut self, kind: Kind) -> Result<&mut Session, Failure> {
        let threads = self.options.threads;
        if !matches!(&self.session, Some((k, t, _)) if *k == kind && *t == threads) {
            self.session = None;
            if kind == Kind::Image {
                self.tokenizer = None;
            }
            let path = self.directory.join(if kind == Kind::Text { "text.onnx" } else { "image.onnx" });
            if !path.is_file() {
                return invalid("Model missing. Reinstall Top Frame Detect or run scripts/fetch_models.py.");
            }
            if self.environment.is_none() {
                let runtime = crate::workspace::runtime_library(&self.directory);
                let builder = ort::init_from(&runtime).map_err(|_| Failure::Invalid("ONNX Runtime library missing. Reinstall Top Frame Detect.".into()))?;
                self.environment = Some(builder.with_name("topframe-detect").build()?);
            }
            self.session = Some((kind, threads, load_session(self.environment.as_ref().unwrap(), &path, threads)?));
        }
        Ok(&mut self.session.as_mut().unwrap().2)
    }

    pub fn text(&mut self, value: &str) -> Result<Map<String, Value>, Failure> {
        if value.chars().count() > MAX_TEXT {
            return invalid("Text limit is 24,000 characters.");
        }
        let opts = self.options.clone();
        if opts.profile == "provenance" {
            return Ok(result("text", "uncertain", vec!["Provenance-only mode applies to images.".into()], None));
        }
        let mut value = normalize_text(value);
        if opts.strip_urls {
            value = URL.replace_all(&value, " ").into_owned();
        }
        if opts.strip_repeated_lines {
            let mut seen = std::collections::HashSet::new();
            value = value.lines().filter(|line| seen.insert(*line)).collect::<Vec<_>>().join("\n");
        }
        let all_words = words(&value);
        let count = all_words.len();
        let with_count = |mut map: Map<String, Value>| {
            map.insert("word_count".into(), count.into());
            map
        };
        if count < opts.min_words as usize {
            return Ok(with_count(result("text", "uncertain", vec![format!("At least {} words needed.", opts.min_words)], None)));
        }
        let english = all_words.iter().filter(|w| ENGLISH.contains(&w.to_lowercase().as_str())).count();
        if opts.english_only && english < 4.max(count / 12) {
            return Ok(with_count(result("text", "uncertain", vec!["Text appears outside the model’s English prose coverage.".into()], None)));
        }

        if self.tokenizer.is_none() {
            let file = self.directory.join("tokenizer.json");
            if !file.is_file() {
                return invalid("Tokenizer missing. Reinstall Top Frame Detect.");
            }
            let mut tokenizer = Tokenizer::from_file(&file).map_err(|_| Failure::Inference)?;
            tokenizer
                .with_truncation(Some(tokenizers::TruncationParams { max_length: 512, stride: 48, ..Default::default() }))
                .map_err(|_| Failure::Inference)?;
            self.tokenizer = Some(tokenizer);
        }
        let max = opts.max_passages as usize;
        let mut sections = Vec::new();
        if opts.profile == "detailed" {
            let mut seen = std::collections::HashSet::new();
            sections = SECTION.split(&value).map(str::trim).filter(|s| seen.insert(*s) && words(s).len() >= 75).map(String::from).collect();
        }
        let samples = if sections.len() >= 2 {
            spread(&sections, max)
        } else if opts.profile == "quick" {
            vec![value.chars().take(3_500).collect()]
        } else {
            vec![value.clone()]
        };
        let tokenizer = self.tokenizer.as_ref().unwrap();
        let mut encodings = Vec::new();
        for sample in &samples {
            let first = tokenizer.encode(sample.as_str(), true).map_err(|_| Failure::Inference)?;
            let overflow = first.get_overflowing().iter().map(|e| e.get_ids().to_vec()).collect::<Vec<_>>();
            encodings.push(first.get_ids().to_vec());
            encodings.extend(overflow);
        }
        let mut eligible: Vec<Vec<u32>> = encodings.iter().filter(|ids| ids.len() >= 45).cloned().collect();
        if eligible.is_empty() {
            eligible = encodings.into_iter().take(1).collect();
        }
        let sampled = eligible.len() > max || (opts.profile == "quick" && value.chars().count() > 3_500);
        if eligible.len() > max {
            eligible = if max == 1 { eligible[..1].to_vec() } else { spread(&eligible, max) };
        }
        let session = self.model(Kind::Text)?;
        let mut scores = Vec::with_capacity(eligible.len());
        for ids in eligible {
            let n = ids.len();
            let input = Tensor::from_array(([1usize, n], ids.into_iter().map(i64::from).collect::<Vec<_>>()))?;
            let mask = Tensor::from_array(([1usize, n], vec![1i64; n]))?;
            let outputs = session.run(ort::inputs!["input_ids" => input, "attention_mask" => mask])?;
            let (_, logits) = outputs[0].try_extract_tensor::<f32>()?;
            if logits.len() < 2 {
                return Err(Failure::Inference);
            }
            scores.push(score_from_logit(logits[1] - logits[0])?);
        }
        let score = scores.iter().sum::<f64>() / scores.len() as f64;
        let (low, high) = scores.iter().fold((f64::MAX, f64::MIN), |(a, b), s| (a.min(*s), b.max(*s)));
        let mut evidence = vec![format!("Ettin-150M INT8 · {} passage{} scored", scores.len(), if scores.len() == 1 { "" } else { "s" })];
        if sampled {
            evidence.push("Part of the document was sampled.".into());
        }
        let mut label = if low >= opts.text_threshold { "likely_ai" } else if high <= opts.low_threshold { "low_signal" } else { "uncertain" };
        if low <= opts.low_threshold && high >= opts.text_threshold {
            label = "mixed";
            evidence.push("Passages contain both high and low AI signals.".into());
        } else if high - low >= opts.disagreement {
            label = "uncertain";
            evidence.push("Passage scores disagree.".into());
        }
        if count < opts.min_words.max(opts.verdict_words) as usize {
            label = "uncertain";
            evidence.push("Short passage. Scan more text for a stronger signal.".into());
        }
        let mut answer = with_count(result("text", label, evidence, Some(score)));
        answer.insert("sampled".into(), sampled.into());
        if opts.report_passages {
            answer.insert("passages".into(), scores.iter().map(|s| round5(*s)).collect::<Vec<_>>().into());
        }
        Ok(answer)
    }

    pub fn image(&mut self, data: &[u8]) -> Result<Map<String, Value>, Failure> {
        if data.is_empty() || data.len() > MAX_IMAGE {
            return invalid("Image limit is 12 MiB.");
        }
        let opts = self.options.clone();
        let unreadable = || Failure::Invalid("Unreadable or unsupported image.".into());
        let format = image::guess_format(data).map_err(|_| unreadable())?;
        if !matches!(format, ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP | ImageFormat::Tiff | ImageFormat::Bmp | ImageFormat::Avif | ImageFormat::Gif) {
            return invalid("Use JPEG, PNG, WebP, TIFF, BMP, AVIF, or GIF.");
        }
        let (width, height) = ImageReader::with_format(Cursor::new(data), format).into_dimensions().map_err(|_| unreadable())?;
        let (mut evidence, trusted) = if opts.metadata || opts.profile == "provenance" { provenance(data, format, &self.directory) } else { (Vec::new(), false) };
        if trusted {
            return Ok(result("image", "declared_ai", evidence, None));
        }
        if opts.profile == "provenance" {
            if evidence.is_empty() {
                evidence.push("No embedded generative provenance found.".into());
            }
            return Ok(result("image", "uncertain", evidence, None));
        }
        if width as u64 * height as u64 > 30_000_000 || width.max(height) > 12_000 {
            return invalid("Image exceeds the 30-megapixel decode limit.");
        }
        if format == ImageFormat::Avif {
            // shortcut: AVIF pixels need a native AV1 decoder; metadata checks still ran. Add one if AVIF use grows.
            evidence.push("AVIF pixel scans are unavailable. Convert to PNG or JPEG for a pixel scan.".into());
            return Ok(result("image", "uncertain", evidence, None));
        }
        let animated = is_animated(data, format);
        if animated && !opts.allow_animated {
            return invalid("Enable first-frame scanning to analyze an animated image.");
        }
        let (short, long) = (width.min(height), width.max(height));
        if short < 64 || long > short * 8 {
            evidence.push("Image is too small or too narrow for a reliable pixel scan.".into());
            return Ok(result("image", "uncertain", evidence, None));
        }
        if animated {
            evidence.push("First animation frame only.".into());
        }
        let mut decoder = ImageReader::with_format(Cursor::new(data), format).into_decoder().map_err(|_| unreadable())?;
        let orientation = decoder.orientation().map_err(|_| unreadable())?;
        let mut picture = DynamicImage::from_decoder(decoder).map_err(|_| unreadable())?;
        picture.apply_orientation(orientation);
        let rgb = if picture.color().has_alpha() {
            let rgba = picture.into_rgba8();
            let (w, h) = rgba.dimensions();
            let alpha: Vec<u8> = rgba.pixels().map(|p| p[3]).collect();
            let preview = resize(&alpha, w, h, 1, false, (0.0, 0.0, w as f64, h as f64), 80, 80);
            if preview.iter().filter(|a| **a == 0).count() > 1280 {
                evidence.push("Large transparent regions reduce detector reliability.".into());
                return Ok(result("image", "uncertain", evidence, None));
            }
            let mut out = Vec::with_capacity((w * h * 3) as usize);
            for p in rgba.pixels() {
                let a = p[3] as u32;
                for c in &p.0[..3] {
                    out.push(((*c as u32 * a + 255 * (255 - a) + 127) / 255) as u8);
                }
            }
            image::RgbImage::from_raw(w, h, out).ok_or_else(unreadable)?
        } else {
            picture.into_rgb8()
        };
        let (w, h) = rgb.dimensions();
        let buffer = rgb.into_raw();
        let small = resize(&buffer, w, h, 3, true, (0.0, 0.0, w as f64, h as f64), 96, 96);
        let luma: Vec<f64> = small.as_chunks::<3>().0.iter().map(|p| pillow_luma(p) as f64).collect();
        let mean = luma.iter().sum::<f64>() / luma.len() as f64;
        if (luma.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / luma.len() as f64).sqrt() < 2.0 {
            evidence.push("Image has too little variation for a pixel scan.".into());
            return Ok(result("image", "uncertain", evidence, None));
        }
        let degraded = quality_limit(&buffer, w, h);
        let short = w.min(h);
        let first_view = center_view(&buffer, w, h, 440);
        let first = image_logit(self.model(Kind::Image)?, &first_view)?;
        let mut score = score_from_logit(first + 0.2)?;
        let mut views = vec![score];
        evidence.push("Sieve · Community Forensics ViT-S".into());
        let mut label = "uncertain";
        let adaptive = opts.image_views == "adaptive" && (0.25..=0.85).contains(&score);
        if short >= opts.thumbnail_side && (opts.image_views == "double" || adaptive) {
            let second_view = center_view(&buffer, w, h, short.max(384));
            let second = image_logit(self.model(Kind::Image)?, &second_view)?;
            views.push(score_from_logit(second + 0.2)?);
            score = score_from_logit((first + second) / 2.0 + 0.2)?;
            evidence.push("Two image views checked.".into());
        }
        let (low, high) = views.iter().fold((f64::MAX, f64::MIN), |(a, b), s| (a.min(*s), b.max(*s)));
        if short < opts.thumbnail_side {
            evidence.push("Small thumbnail. Scan the original for a stronger signal.".into());
        } else if let Some(reason) = degraded {
            evidence.push(reason.into());
        } else if high - low >= opts.disagreement {
            evidence.push("The image views disagree.".into());
        } else if score >= opts.image_threshold {
            label = "likely_ai";
        } else if score <= opts.low_threshold {
            label = "low_signal";
        }
        let mut answer = result("image", label, evidence, Some(score));
        answer.insert("width".into(), width.into());
        answer.insert("height".into(), height.into());
        answer.insert("views".into(), views.iter().map(|v| round5(*v)).collect::<Vec<_>>().into());
        Ok(answer)
    }

    pub fn file(&mut self, path: &str) -> Result<Map<String, Value>, Failure> {
        let path = Path::new(path);
        let suffix = path.extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
        let text = TEXT_SUFFIXES.contains(&suffix.as_str());
        if !text && !IMAGE_SUFFIXES.contains(&suffix.as_str()) {
            return invalid("Use a supported image, document or text file.");
        }
        let limit = if text { MAX_DOCUMENT } else { MAX_IMAGE };
        let data = read_regular(path, limit)?;
        if text {
            return self.cached(&suffix, &data, |me| {
                let (body, truncated) = formats::extract(&data, &suffix)?;
                let mut answer = me.text(&body)?;
                answer.insert("format".into(), suffix.clone().into());
                if truncated
                    && let Some(Value::Array(list)) = answer.get_mut("evidence") {
                        list.push("Only the first part of this document was extracted.".into());
                    }
                Ok(answer)
            });
        }
        self.cached("image", &data, |me| me.image(&data))
    }

    pub fn handle(&mut self, request: &Value, browser: bool) -> Result<Map<String, Value>, Failure> {
        let started = Instant::now();
        let Some(request) = request.as_object() else { return invalid("Invalid scan request.") };
        self.options = Options::parse(request.get("options"));
        let data = request.get("data");
        let mut response = match (request.get("kind").and_then(Value::as_str), data) {
            (Some("text"), Some(Value::String(text))) => {
                if text.chars().count() > MAX_TEXT {
                    return invalid("Text limit is 24,000 characters.");
                }
                self.cached("text", text.as_bytes(), |me| me.text(text))?
            }
            (Some("texts"), Some(Value::Array(items))) => {
                if items.is_empty() || items.len() > MAX_BATCH {
                    return invalid("Send between 1 and 32 passages.");
                }
                let mut results = Vec::with_capacity(items.len());
                for item in items {
                    let answer = match item.as_str() {
                        Some(text) if text.chars().count() <= MAX_BATCH_ITEM => self.cached("text", text.as_bytes(), |me| me.text(text)),
                        _ => invalid("Each passage must be text of at most 8,000 characters."),
                    };
                    results.push(Value::Object(answer.unwrap_or_else(|failure| error_map(&failure))));
                }
                let mut map = Map::new();
                map.insert("kind".into(), "texts".into());
                map.insert("results".into(), results.into());
                map
            }
            (Some("image"), Some(Value::String(encoded))) => {
                if encoded.len() > MAX_IMAGE.div_ceil(3) * 4 + 4 {
                    return invalid("Image limit is 12 MiB.");
                }
                let pixels = base64::engine::general_purpose::STANDARD.decode(encoded).map_err(|_| Failure::Io)?;
                self.cached("image", &pixels, |me| me.image(&pixels))?
            }
            (Some("file"), Some(Value::String(path))) if !browser => self.file(path)?,
            _ => return invalid("Unsupported scan type."),
        };
        response.insert("profile".into(), self.options.profile.clone().into());
        response.insert("milliseconds".into(), (started.elapsed().as_millis() as u64).into());
        Ok(response)
    }
}

pub fn error_map(failure: &Failure) -> Map<String, Value> {
    let message = match failure {
        Failure::Invalid(message) => message.as_str(),
        Failure::Io => "Unable to read this input. Check its location or format.",
        Failure::Inference => "Local inference failed. Check the model installation or try another input.",
    };
    let mut map = Map::new();
    map.insert("error".into(), message.into());
    map
}

/// Scan one request and turn every failure into a user-facing error object.
pub fn reply(detector: &mut Detector, request: &Value, browser: bool) -> Value {
    let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| detector.handle(request, browser)));
    Value::Object(match answer {
        Ok(Ok(map)) => map,
        Ok(Err(failure)) => error_map(&failure),
        Err(_) => {
            detector.unload();
            error_map(&Failure::Inference)
        }
    })
}

fn load_session(environment: &ort::environment::Environment, path: &Path, threads: u32) -> ort::Result<Session> {
    use ort::session::builder::GraphOptimizationLevel;
    Session::builder(environment)?
        .with_optimization_level(GraphOptimizationLevel::All)?
        .with_intra_threads(threads as usize)?
        .with_inter_threads(1)?
        .with_parallel_execution(false)?
        // Idle worker threads sleep instead of spinning: near-zero CPU between scans.
        .with_intra_op_spinning(false)?
        .with_memory_pattern(false)?
        .with_execution_providers([ort::ep::CPU::default().with_arena_allocator(false).build()])?
        .commit_from_file(path)
}

fn read_regular(path: &Path, limit: usize) -> Result<Vec<u8>, Failure> {
    let meta = std::fs::symlink_metadata(path).map_err(|_| Failure::Io)?;
    if meta.file_type().is_symlink() {
        return Err(Failure::Io);
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc_flags());
    }
    let file = options.open(path).map_err(|_| Failure::Io)?;
    let info = file.metadata().map_err(|_| Failure::Io)?;
    if !info.is_file() || info.len() > limit as u64 {
        return invalid("File is too large or is not a regular file.");
    }
    let mut data = Vec::with_capacity(info.len() as usize);
    file.take(limit as u64 + 1).read_to_end(&mut data).map_err(|_| Failure::Io)?;
    if data.len() > limit {
        return invalid("File exceeds the extraction size limit.");
    }
    Ok(data)
}

#[cfg(unix)]
fn libc_flags() -> i32 {
    // O_NOFOLLOW | O_NONBLOCK: refuse links swapped in after the check, never block on FIFOs.
    #[cfg(target_os = "linux")]
    return 0o400000 | 0o4000;
    #[cfg(not(target_os = "linux"))]
    return 0x0100 | 0x0004;
}

fn is_animated(data: &[u8], format: ImageFormat) -> bool {
    match format {
        ImageFormat::Gif => image::codecs::gif::GifDecoder::new(Cursor::new(data))
            .map(|d| image::AnimationDecoder::into_frames(d).take(2).count() > 1)
            .unwrap_or(false),
        ImageFormat::WebP => image::codecs::webp::WebPDecoder::new(Cursor::new(data)).is_ok_and(|d| d.has_animation()),
        ImageFormat::Png => image::codecs::png::PngDecoder::new(Cursor::new(data)).is_ok_and(|d| d.is_apng().unwrap_or(false)),
        _ => false,
    }
}

/// Pillow's `convert("L")`.
fn pillow_luma(p: &[u8]) -> u8 {
    ((p[0] as u32 * 19595 + p[1] as u32 * 38470 + p[2] as u32 * 7471 + 0x8000) >> 16) as u8
}

const PRECISION_BITS: u32 = 32 - 8 - 2;

/// Pillow's `precompute_coeffs` + `normalize_coeffs_8bpc`: per output pixel, the first
/// source index, tap count and fixed-point weights.
fn coefficients(in_size: u32, in0: f32, in1: f32, out_size: u32, bilinear: bool) -> (usize, Vec<(usize, usize)>, Vec<i64>) {
    // Pillow keeps the box in single precision.
    let scale = (in1 - in0) as f64 / out_size as f64;
    let in0 = in0 as f64;
    let filterscale = scale.max(1.0);
    let support = if bilinear { 1.0 } else { 0.5 } * filterscale;
    let ksize = support.ceil() as usize * 2 + 1;
    let filter = |x: f64| if bilinear { (1.0 - x.abs()).max(0.0) } else if x > -0.5 && x <= 0.5 { 1.0 } else { 0.0 };
    let (mut bounds, mut kk) = (Vec::with_capacity(out_size as usize), vec![0i64; out_size as usize * ksize]);
    let mut weights = vec![0f64; ksize];
    for xx in 0..out_size as usize {
        let center = in0 + (xx as f64 + 0.5) * scale;
        let xmin = ((center - support + 0.5) as i64).max(0);
        let xmax = ((center + support + 0.5) as i64).min(in_size as i64) - xmin;
        let xmax = xmax.max(0) as usize;
        let mut total = 0.0;
        for (x, weight) in weights.iter_mut().enumerate().take(xmax) {
            *weight = filter((x as f64 + xmin as f64 - center + 0.5) * (1.0 / filterscale));
            total += *weight;
        }
        for x in 0..xmax {
            let w = if total != 0.0 { weights[x] / total } else { weights[x] };
            let fixed = w * (1u64 << PRECISION_BITS) as f64;
            kk[xx * ksize + x] = if w < 0.0 { (-0.5 + fixed) as i64 } else { (0.5 + fixed) as i64 };
        }
        bounds.push((xmin as usize, xmax));
    }
    (ksize, bounds, kk)
}

fn clip8(value: i64) -> u8 {
    (value >> PRECISION_BITS).clamp(0, 255) as u8
}

/// Bit-exact port of Pillow's two-pass `Image.resize(size, BILINEAR|BOX, box)` for 8-bit
/// pixels, so scores match the Python pipeline the detector was evaluated with.
#[allow(clippy::too_many_arguments)]
fn resize(src: &[u8], w: u32, h: u32, channels: usize, bilinear: bool, region: (f64, f64, f64, f64), ow: u32, oh: u32) -> Vec<u8> {
    let (x0, y0, x1, y1) = (region.0 as f32, region.1 as f32, region.2 as f32, region.3 as f32);
    let need_horizontal = ow != w || x0 != 0.0 || x1 != ow as f32;
    let need_vertical = oh != h || y0 != 0.0 || y1 != oh as f32;
    let (kh, bounds_h, kk_h) = coefficients(w, x0, x1, ow, bilinear);
    let (kv, mut bounds_v, kk_v) = coefficients(h, y0, y1, oh, bilinear);
    let first = bounds_v[0].0;
    let last = bounds_v[oh as usize - 1].0 + bounds_v[oh as usize - 1].1;
    let half = 1i64 << (PRECISION_BITS - 1);
    let (mut image, mut iw, mut ih) = (src.to_vec(), w as usize, h as usize);
    if need_horizontal {
        for bound in &mut bounds_v {
            bound.0 -= first;
        }
        let rows = last - first;
        let mut out = vec![0u8; ow as usize * rows * channels];
        for y in 0..rows {
            let row = &src[(y + first) * w as usize * channels..];
            for (xx, (xmin, xmax)) in bounds_h.iter().enumerate() {
                let k = &kk_h[xx * kh..];
                for c in 0..channels {
                    let mut sum = half;
                    for x in 0..*xmax {
                        sum += row[(x + xmin) * channels + c] as i64 * k[x];
                    }
                    out[(y * ow as usize + xx) * channels + c] = clip8(sum);
                }
            }
        }
        (image, iw, ih) = (out, ow as usize, rows);
    }
    if need_vertical {
        let mut out = vec![0u8; iw * oh as usize * channels];
        for (yy, (ymin, ymax)) in bounds_v.iter().enumerate() {
            let k = &kk_v[yy * kv..];
            for x in 0..iw * channels {
                let mut sum = half;
                for y in 0..*ymax {
                    sum += image[(y + ymin) * iw * channels + x] as i64 * k[y];
                }
                out[yy * iw * channels + x] = clip8(sum);
            }
        }
        (image, ih) = (out, oh as usize);
    }
    debug_assert_eq!(image.len(), iw * ih * channels);
    image
}

/// The 384 px centre of the image after scaling its short side to `side`.
fn center_view(rgb: &[u8], w: u32, h: u32, side: u32) -> Vec<u8> {
    let short = w.min(h);
    let scale = side as f64 / short as f64;
    let (tw, th) = ((w as f64 * scale).round_ties_even() as i64, (h as f64 * scale).round_ties_even() as i64);
    let (left, top) = ((tw - 384).div_euclid(2), (th - 384).div_euclid(2));
    if side == short {
        let mut out = Vec::with_capacity(384 * 384 * 3);
        for y in top..top + 384 {
            let row = (y as usize * w as usize + left as usize) * 3;
            out.extend_from_slice(&rgb[row..row + 384 * 3]);
        }
        return out;
    }
    // Sample only the source rectangle behind the central output grid.
    let (dx, dy) = (w as f64 / tw as f64, h as f64 / th as f64);
    let (left, top) = (left as f64, top as f64);
    resize(rgb, w, h, 3, true, (left * dx, top * dy, (left + 384.0) * dx, (top + 384.0) * dy), 384, 384)
}

fn image_logit(session: &mut Session, view: &[u8]) -> Result<f32, Failure> {
    let plane = 384 * 384;
    let mut tensor = vec![0f32; 3 * plane];
    for (i, p) in view.as_chunks::<3>().0.iter().enumerate() {
        for c in 0..3 {
            tensor[c * plane + i] = (p[c] as f32 / 255.0 - MEAN[c]) / STD[c];
        }
    }
    let input = Tensor::from_array(([1usize, 3, 384, 384], tensor))?;
    let outputs = session.run(ort::inputs!["input" => input])?;
    let (_, values) = outputs[0].try_extract_tensor::<f32>()?;
    values.first().copied().ok_or(Failure::Inference)
}

/// Native luma steps from a bounded, JPEG-grid-aligned centre patch.
fn quality_limit(rgb: &[u8], w: u32, h: u32) -> Option<&'static str> {
    let (w, h) = (w as i64, h as i64);
    let left = 0.max((w - 480).div_euclid(16) * 8);
    let top = 0.max((h - 480).div_euclid(16) * 8);
    let (pw, ph) = ((w.min(left + 480) - left) as usize, (h.min(top + 480) - top) as usize);
    let mut v = vec![0f32; pw * ph];
    for y in 0..ph {
        for x in 0..pw {
            let i = (((top as usize + y) * w as usize) + left as usize + x) * 3;
            v[y * pw + x] = pillow_luma(&rgb[i..i + 3]) as f32;
        }
    }
    let at = |x: usize, y: usize| v[y * pw + x];
    let (mut dx_sum, mut dx_grid, mut dx_grid_n, mut dy_sum, mut dy_grid, mut dy_grid_n, mut diag) = (0f64, 0f64, 0usize, 0f64, 0f64, 0usize, 0f64);
    for y in 0..ph {
        for x in 0..pw - 1 {
            let d = (at(x + 1, y) - at(x, y)).abs() as f64;
            dx_sum += d;
            if x % 8 == 7 {
                dx_grid += d;
                dx_grid_n += 1;
            }
        }
        for x in 0..pw - 2 {
            diag += (at(x + 2, y) - at(x, y)).abs() as f64;
        }
    }
    for y in 0..ph - 1 {
        for x in 0..pw {
            let d = (at(x, y + 1) - at(x, y)).abs() as f64;
            dy_sum += d;
            if y % 8 == 7 {
                dy_grid += d;
                dy_grid_n += 1;
            }
        }
    }
    let dx_mean = dx_sum / (ph * (pw - 1)) as f64;
    let dy_mean = dy_sum / ((ph - 1) * pw) as f64;
    let diagonal = diag / (ph * (pw - 2)) as f64;
    let blockiness = (dx_grid / dx_grid_n.max(1) as f64 / (dx_mean + 1e-6) + dy_grid / dy_grid_n.max(1) as f64 / (dy_mean + 1e-6)) / 2.0;
    (blockiness >= 1.8 || (diagonal > 2.0 && dx_mean / diagonal < 0.528))
        .then_some("Heavy recompression or upscaling detected. Scan the original for a stronger signal.")
}

/// Unsigned generator hints and embedded Content Credentials. Only trusted
/// C2PA with a generative source type is treated as a declaration.
pub fn provenance(data: &[u8], format: ImageFormat, models: &Path) -> (Vec<String>, bool) {
    let mut evidence = Vec::new();
    if format == ImageFormat::Png && png_text_keys(data).iter().any(|k| ["parameters", "workflow", "sd-metadata", "novelai"].contains(&k.as_str())) {
        evidence.push("Unsigned generator metadata in PNG.".into());
    } else if xmp(data).is_some_and(|x| memchr::memmem::find(x, b"trainedAlgorithmicMedia").is_some()) {
        evidence.push("Unsigned generative source label in XMP.".into());
    }
    if memchr::memmem::find(data, b"c2pa").is_none() && memchr::memmem::find(data, b"jumb").is_none() {
        return (evidence, false);
    }
    c2pa_check(data, format, models, evidence)
}

#[cfg(feature = "c2pa")]
fn c2pa_check(data: &[u8], format: ImageFormat, models: &Path, mut evidence: Vec<String>) -> (Vec<String>, bool) {
    let mut settings = json!({
        "core": {"allowed_network_hosts": []},
        "verify": {"remote_manifest_fetch": false, "ocsp_fetch": false},
    });
    if let Ok(pem) = std::fs::read_to_string(models.join("c2pa-trust.pem")) {
        settings["trust"] = json!({"trust_anchors": pem});
    }
    let read = || -> Option<(bool, Option<bool>)> {
        let context = c2pa::Context::new().with_settings(settings).ok()?;
        let reader = c2pa::Reader::from_context(context).with_stream(format.to_mime_type(), Cursor::new(data)).ok()?;
        let trusted = reader.validation_state() == c2pa::ValidationState::Trusted;
        let declared = reader.active_manifest().map(|manifest| {
            manifest.assertions().iter().filter(|a| a.label().starts_with("c2pa.actions")).filter_map(|a| a.value().ok()).any(|value| {
                value.get("actions").and_then(Value::as_array).is_some_and(|actions| {
                    actions.iter().any(|action| {
                        action.get("digitalSourceType").and_then(Value::as_str).is_some_and(|t| {
                            t == "http://cv.iptc.org/newscodes/digitalsourcetype/trainedAlgorithmicMedia"
                                || t == "http://cv.iptc.org/newscodes/digitalsourcetype/compositeWithTrainedAlgorithmicMedia"
                        })
                    })
                })
            })
        });
        Some((trusted, declared))
    };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).ok().flatten() {
        Some((true, Some(true))) => {
            evidence.push("Trusted embedded Content Credentials declare generative AI use.".into());
            return (evidence, true);
        }
        Some((_, Some(true))) => evidence.push("Content Credentials contain a generative claim with unverified trust.".into()),
        Some((_, Some(false))) => evidence.push("Embedded Content Credentials found.".into()),
        _ => {}
    }
    (evidence, false)
}

#[cfg(not(feature = "c2pa"))]
fn c2pa_check(_: &[u8], _: ImageFormat, _: &Path, evidence: Vec<String>) -> (Vec<String>, bool) {
    (evidence, false)
}

fn png_text_keys(data: &[u8]) -> Vec<String> {
    let mut keys = Vec::new();
    let mut at = 8;
    while at + 8 <= data.len() {
        let length = u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize;
        let kind = &data[at + 4..at + 8];
        let body = at + 8;
        if body + length > data.len() || kind == b"IDAT" || kind == b"IEND" {
            break;
        }
        if matches!(kind, b"tEXt" | b"zTXt" | b"iTXt") {
            let chunk = &data[body..body + length];
            let end = chunk.iter().position(|b| *b == 0).unwrap_or(chunk.len()).min(79);
            keys.push(String::from_utf8_lossy(&chunk[..end]).into_owned());
        }
        at = body + length + 4;
    }
    keys
}

fn xmp(data: &[u8]) -> Option<&[u8]> {
    let start = memchr::memmem::find(data, b"<x:xmpmeta")?;
    let end = memchr::memmem::find(&data[start..], b"</x:xmpmeta>")?;
    Some(&data[start..start + end])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32, text: Option<(&str, &str)>) -> Vec<u8> {
        let mut pixels = image::RgbImage::new(width, height);
        for (x, y, p) in pixels.enumerate_pixels_mut() {
            *p = image::Rgb([(x * 7 % 251) as u8, (y * 13 % 241) as u8, ((x + y) * 3 % 239) as u8]);
        }
        let mut bytes = Vec::new();
        pixels.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png).unwrap();
        if let Some((key, value)) = text {
            let mut chunk = key.as_bytes().to_vec();
            chunk.push(0);
            chunk.extend_from_slice(value.as_bytes());
            let mut inserted = (chunk.len() as u32).to_be_bytes().to_vec();
            inserted.extend_from_slice(b"tEXt");
            inserted.extend_from_slice(&chunk);
            inserted.extend_from_slice(&[0, 0, 0, 0]);
            bytes.splice(33..33, inserted);
        }
        bytes
    }

    #[test]
    fn validation_abstains_before_loading_models() {
        let mut detector = Detector::new(PathBuf::from("/nonexistent"));
        assert_eq!(detector.text("a very short sample").unwrap()["verdict"], "uncertain");
        assert!(detector.active_kind().is_none());
        assert!(reply(&mut detector, &json!({"kind": "image", "data": "invalid!!"}), false).get("error").is_some());
        assert!(reply(&mut detector, &json!({"kind": "file", "data": "/etc/hosts"}), true).get("error").is_some());
        let batch = reply(&mut detector, &json!({"kind": "texts", "data": ["too short", 5]}), true);
        assert_eq!(batch["results"][0]["verdict"], "uncertain");
        assert!(batch["results"][1].get("error").is_some());
    }

    #[test]
    fn metadata_hints_are_never_proof() {
        let data = png(140, 140, Some(("parameters", "generator hint")));
        let (hints, trusted) = provenance(&data, ImageFormat::Png, Path::new("/nonexistent"));
        assert!(hints[0].starts_with("Unsigned"));
        assert!(!trusted);
        let mut detector = Detector::new(PathBuf::from("/nonexistent"));
        detector.options.profile = "provenance".into();
        assert_eq!(detector.image(&data).unwrap()["verdict"], "uncertain");
    }

    #[test]
    fn symlinks_and_oversize_files_rejected() {
        let dir = std::env::temp_dir().join(format!("topframe-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let big = dir.join("big.txt");
        std::fs::File::create(&big).unwrap().set_len(MAX_DOCUMENT as u64 + 1).unwrap();
        let mut detector = Detector::new(PathBuf::from("/nonexistent"));
        assert!(matches!(detector.file(big.to_str().unwrap()), Err(Failure::Invalid(_))));
        #[cfg(unix)]
        {
            let link = dir.join("link.txt");
            std::os::unix::fs::symlink(&big, &link).unwrap();
            assert!(matches!(detector.file(link.to_str().unwrap()), Err(Failure::Io)));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn quality_and_views() {
        let data = png(500, 420, None);
        let rgb = image::load_from_memory(&data).unwrap().into_rgb8();
        let (w, h) = rgb.dimensions();
        let raw = rgb.into_raw();
        assert_eq!(center_view(&raw, w, h, 440).len(), 384 * 384 * 3);
        assert_eq!(center_view(&raw, w, h, 420).len(), 384 * 384 * 3);
        let _ = quality_limit(&raw, w, h);
        assert_eq!(spread(&[0, 1, 2, 3, 4], 3), vec![0, 2, 4]);
        assert_eq!(spread(&[0, 1, 2, 3], 2), vec![0, 3]);
    }

    /// Run with TOPFRAME_MODELS=models cargo test -- --ignored
    #[test]
    #[ignore]
    fn real_models_single_session() {
        let mut detector = Detector::new(PathBuf::from(std::env::var("TOPFRAME_MODELS").unwrap_or("models".into())));
        let text = "I stepped outside after breakfast and found the back gate swinging in the wind. The little brass latch had finally given up after years of getting stuck in the rain. I took it off with a screwdriver that was too small and walked to the hardware shop on the corner. The person at the counter found a matching one in a dusty cardboard box under the till. When I got home the neighbor's dog was waiting for me on the front step, as if he had been elected to supervise.";
        assert!(detector.text(text).unwrap()["score"].is_number());
        assert_eq!(detector.active_kind(), Some(Kind::Text));
        assert!(detector.image(&png(420, 390, None)).unwrap()["score"].is_number());
        assert_eq!(detector.active_kind(), Some(Kind::Image));
        assert!(!detector.has_tokenizer());
    }
}
