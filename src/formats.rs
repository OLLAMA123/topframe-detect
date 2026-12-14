//! Bounded local document import. Archives are read in memory without extraction.
use std::io::{Cursor, Read};
use std::sync::LazyLock;

use quick_xml::Reader;
use quick_xml::events::Event;
use regex::Regex;

pub const TEXT_SUFFIXES: [&str; 10] = ["txt", "md", "log", "srt", "vtt", "html", "htm", "docx", "epub", "pdf"];
pub const IMAGE_SUFFIXES: [&str; 9] = ["jpg", "jpeg", "png", "webp", "tif", "tiff", "bmp", "avif", "gif"];
pub const MAX_DOCUMENT: usize = 12 * 1024 * 1024;
pub const MAX_EXTRACTED: usize = 24_000;
const BLOCK_TAGS: [&str; 13] = ["a", "article", "br", "div", "h1", "h2", "h3", "h4", "li", "p", "section", "td", "tr"];
const EXCLUDED: [&str; 6] = ["script", "style", "noscript", "svg", "head", "template"];

/// A user-actionable document problem; the message is shown as is.
#[derive(Debug)]
pub struct DocumentError(pub String);

fn fail<T>(message: &str) -> Result<T, DocumentError> {
    Err(DocumentError(message.into()))
}

pub fn decode_text(data: &[u8]) -> Result<String, DocumentError> {
    let unicode = || DocumentError("Text file must use UTF-8 or BOM-marked UTF-16.".into());
    let utf16 = |bytes: &[u8], little: bool| {
        let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|p| if little { u16::from_le_bytes([p[0], p[1]]) } else { u16::from_be_bytes([p[0], p[1]]) }).collect();
        String::from_utf16(&units).map_err(|_| unicode())
    };
    match data {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8(rest.to_vec()).map_err(|_| unicode()),
        _ => String::from_utf8(data.to_vec()).map_err(|_| unicode()),
    }
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&', "lt" => '<', "gt" => '>', "quot" => '"', "apos" => '\'', "nbsp" => '\u{a0}',
        "mdash" => '—', "ndash" => '–', "hellip" => '…', "rsquo" => '’', "lsquo" => '‘', "rdquo" => '”', "ldquo" => '“',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)?
        }
    })
}

/// Visible prose from HTML: drops scripts and styles, breaks lines at blocks.
pub fn html_text(source: &str) -> String {
    let mut out = String::new();
    let mut hidden: Vec<String> = Vec::new();
    let lower = source.to_ascii_lowercase(); // Same byte offsets as `source`.
    let mut rest = source;
    while !rest.is_empty() && out.len() < MAX_EXTRACTED * 2 {
        let Some(open) = rest.find('<') else {
            push_text(&mut out, rest, &hidden);
            break;
        };
        push_text(&mut out, &rest[..open], &hidden);
        rest = &rest[open..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let Some(close) = rest.find('>') else { break };
        let tag = &rest[1..close];
        rest = &rest[close + 1..];
        let closing = tag.starts_with('/');
        let name: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        if name == "body" && !closing {
            hidden.retain(|h| h != "head"); // HTML lets `</head>` be omitted.
        }
        if EXCLUDED.contains(&name.as_str()) {
            if closing {
                if hidden.last() == Some(&name) {
                    hidden.pop();
                }
            } else if !tag.ends_with('/') {
                // Raw-text elements: skip straight to their end tag.
                if matches!(name.as_str(), "script" | "style") {
                    let end = format!("</{name}");
                    let at = source.len() - rest.len();
                    rest = lower[at..].find(&end).map_or("", |i| &rest[i..]);
                    continue;
                }
                hidden.push(name.clone());
            }
        }
        if BLOCK_TAGS.contains(&name.as_str()) && hidden.is_empty() {
            out.push('\n');
        }
    }
    out
}

fn push_text(out: &mut String, text: &str, hidden: &[String]) {
    if !hidden.is_empty() || text.is_empty() {
        return;
    }
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        match rest[1..].find(';').filter(|i| *i <= 10).and_then(|i| entity(&rest[1..=i]).map(|c| (c, i))) {
            Some((c, i)) => {
                out.push(c);
                rest = &rest[i + 2..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
}

fn zip_read<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, name: &str) -> Result<Vec<u8>, DocumentError> {
    let file = zip.by_name(name).map_err(|_| DocumentError("Could not extract text from this document.".into()))?;
    if file.size() > 2_000_000 {
        return fail("A document member exceeds the extraction limit.");
    }
    let mut data = Vec::with_capacity(file.size() as usize);
    file.take(2_000_001).read_to_end(&mut data).map_err(|_| DocumentError("Could not extract text from this document.".into()))?;
    Ok(data)
}

fn xml_error<E>(_: E) -> DocumentError {
    DocumentError("Could not extract text from this document.".into())
}

fn docx_text(xml: &[u8]) -> Result<String, DocumentError> {
    let mut reader = Reader::from_reader(xml);
    let (mut out, mut buffer, mut inside) = (String::new(), Vec::new(), false);
    let mut paragraphs = 0;
    loop {
        match reader.read_event_into(&mut buffer).map_err(xml_error)? {
            Event::Start(e) if e.local_name().as_ref() == b"t" => inside = true,
            Event::End(e) if e.local_name().as_ref() == b"t" => inside = false,
            Event::End(e) if e.local_name().as_ref() == b"p" => {
                out.push('\n');
                paragraphs += 1;
            }
            Event::Text(t) if inside => out.push_str(&t.unescape().map_err(xml_error)?),
            Event::Eof => break,
            _ => {}
        }
        buffer.clear();
    }
    if paragraphs > 0 {
        out.pop();
    }
    Ok(out)
}

/// Attribute values of `element` tags, in document order.
fn xml_attributes(xml: &[u8], element: &[u8], names: &[&[u8]]) -> Result<Vec<Vec<String>>, DocumentError> {
    let mut reader = Reader::from_reader(xml);
    let (mut found, mut buffer) = (Vec::new(), Vec::new());
    loop {
        match reader.read_event_into(&mut buffer).map_err(xml_error)? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == element => {
                let mut values = vec![String::new(); names.len()];
                for attribute in e.attributes().flatten() {
                    if let Some(i) = names.iter().position(|n| *n == attribute.key.local_name().as_ref()) {
                        values[i] = attribute.unescape_value().map_err(xml_error)?.into_owned();
                    }
                }
                found.push(values);
            }
            Event::Eof => break,
            _ => {}
        }
        buffer.clear();
    }
    Ok(found)
}

fn epub_text<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>) -> Result<String, DocumentError> {
    let container = zip_read(zip, "META-INF/container.xml")?;
    let base = xml_attributes(&container, b"rootfile", &[b"full-path"])?
        .into_iter().map(|mut v| v.remove(0)).find(|p| !p.is_empty())
        .ok_or_else(|| DocumentError("EPUB reading order is unavailable.".into()))?;
    let package = zip_read(zip, &base)?;
    let items: Vec<(String, String)> = xml_attributes(&package, b"item", &[b"id", b"href"])?
        .into_iter().map(|v| (v[0].clone(), v[1].split('#').next().unwrap_or_default().to_string())).collect();
    let folder = base.rsplit_once('/').map_or("", |(dir, _)| dir);
    let (mut parts, mut length) = (Vec::new(), 0);
    for itemref in xml_attributes(&package, b"itemref", &[b"idref"])?.into_iter().take(24) {
        let Some((_, href)) = items.iter().find(|(id, href)| *id == itemref[0] && !href.is_empty()) else { continue };
        let path = if folder.is_empty() { href.clone() } else { format!("{folder}/{href}") };
        let chapter = html_text(&decode_text(&zip_read(zip, &path)?)?);
        length += chapter.len();
        parts.push(chapter);
        if length >= MAX_EXTRACTED {
            break;
        }
    }
    Ok(parts.join("\n"))
}

fn pdf_text(data: &[u8]) -> Result<(String, bool), DocumentError> {
    let unreadable = || DocumentError("This PDF could not be read.".into());
    // Malformed PDFs can panic inside the parser; contain that to one result.
    let parsed = std::panic::catch_unwind(|| -> Result<(String, bool), DocumentError> {
        let doc = lopdf::Document::load_mem(data).map_err(|_| unreadable())?;
        if doc.is_encrypted() {
            return fail("Encrypted PDFs require an unlocked copy.");
        }
        let pages = doc.get_pages().len();
        let mut text = String::new();
        for page in 1..=pages.min(16) as u32 {
            let mut output = pdf_extract::PlainTextOutput::new(&mut text);
            if pdf_extract::output_doc_page(&doc, &mut output, page).is_err() {
                break;
            }
            if text.len() > MAX_EXTRACTED * 4 {
                break;
            }
        }
        Ok((text, pages > 16))
    });
    let (text, more) = parsed.map_err(|_| unreadable())??;
    if text.trim().is_empty() {
        return fail("This PDF has no extractable text. Use a text-layer PDF.");
    }
    let truncated = more || text.chars().count() > MAX_EXTRACTED;
    Ok((text.chars().take(MAX_EXTRACTED).collect(), truncated))
}

static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)`{3,}[^\n]*\n.*?\n`{3,}").unwrap());
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!?(\[([^\]\n]+)\])\([^)\n]+\)").unwrap());
static CUE_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</?(?:c|v|b|i|u|lang)(?:[ .][^>]*)?>").unwrap());

/// Extracted text and whether the bounded document sample was truncated.
pub fn extract(data: &[u8], suffix: &str) -> Result<(String, bool), DocumentError> {
    let text = match suffix {
        "docx" | "epub" => {
            let mut zip = zip::ZipArchive::new(Cursor::new(data)).map_err(|_| DocumentError("Could not extract text from this document.".into()))?;
            if suffix == "docx" { docx_text(&zip_read(&mut zip, "word/document.xml")?)? } else { epub_text(&mut zip)? }
        }
        "pdf" => return pdf_text(data),
        "html" | "htm" => html_text(&decode_text(data)?),
        _ => {
            let text = decode_text(data)?;
            match suffix {
                "vtt" | "srt" => {
                    let lines: Vec<&str> = text.lines().filter(|line| {
                        !line.contains("-->") && !(line.trim().chars().all(|c| c.is_ascii_digit()) && !line.trim().is_empty())
                            && !["WEBVTT", "NOTE ", "STYLE", "REGION"].iter().any(|p| line.starts_with(p))
                    }).collect();
                    CUE_TAG.replace_all(&lines.join("\n"), "").into_owned()
                }
                "md" => {
                    let text = FENCE.replace_all(&text, "\n");
                    LINK.replace_all(&text, "$2").into_owned()
                }
                _ => text,
            }
        }
    };
    let truncated = text.chars().count() > MAX_EXTRACTED;
    Ok((if truncated { text.chars().take(MAX_EXTRACTED).collect() } else { text }, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn html_and_captions() {
        let html = "<html><head><title>x</title></head><body><script>var a = '<p>';</script><p>Hello &amp; welcome</p><div>Next&#33;</div></body></html>";
        assert_eq!(html_text(html).trim(), "Hello & welcome\n\nNext!");
        assert_eq!(html_text("<head><title>t</title><body><p>Kept</p>").trim(), "Kept");
        assert_eq!(html_text("<SCRIPT>x</Script><p>A</p><script>y</script>B").trim(), "A\nB");
        let (srt, _) = extract(b"1\n00:00:01,000 --> 00:00:02,000\n<i>Hi</i> there\n", "srt").unwrap();
        assert_eq!(srt, "Hi there");
        let (md, _) = extract(b"See [the docs](http://x) and\n```\ncode\n```\nend", "md").unwrap();
        assert_eq!(md, "See the docs and\n\n\nend");
        assert!(extract(b"\xff\xfeh\0i\0", "txt").unwrap().0 == "hi");
        assert!(extract(b"\xc3\x28", "txt").is_err());
    }

    #[test]
    fn docx_and_epub() {
        let mut buffer = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buffer);
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("word/document.xml", opts).unwrap();
            zip.write_all(br#"<w:document xmlns:w="w"><w:body><w:p><w:r><w:t>One</w:t></w:r><w:r><w:t xml:space="preserve"> two</w:t></w:r></w:p><w:p><w:r><w:t>Three &amp; four</w:t></w:r></w:p></w:body></w:document>"#).unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(extract(buffer.get_ref(), "docx").unwrap().0, "One two\nThree & four");

        let mut buffer = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buffer);
            let opts = zip::write::SimpleFileOptions::default();
            for (name, body) in [
                ("META-INF/container.xml", r#"<container><rootfiles><rootfile full-path="OPS/book.opf"/></rootfiles></container>"#),
                ("OPS/book.opf", r#"<package><manifest><item id="b" href="b.xhtml"/><item id="a" href="a.xhtml#x"/></manifest><spine><itemref idref="a"/><itemref idref="b"/></spine></package>"#),
                ("OPS/a.xhtml", "<p>First</p>"),
                ("OPS/b.xhtml", "<p>Second</p>"),
            ] {
                zip.start_file(name, opts).unwrap();
                zip.write_all(body.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        let (text, _) = extract(buffer.get_ref(), "epub").unwrap();
        assert!(text.find("First").unwrap() < text.find("Second").unwrap());
    }
}
