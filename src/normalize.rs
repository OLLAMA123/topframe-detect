//! Strips invisible format characters and maps Cyrillic/Greek lookalikes to
//! Latin in mostly-Latin text, so homoglyph tricks do not hide AI prose.

const HOMOGLYPHS: &[(char, char)] = &[
    ('а', 'a'), ('е', 'e'), ('о', 'o'), ('р', 'p'), ('с', 'c'), ('у', 'y'), ('х', 'x'), ('і', 'i'), ('ј', 'j'), ('ѕ', 's'), ('һ', 'h'), ('ԁ', 'd'), ('ԛ', 'q'), ('ԝ', 'w'), ('ӏ', 'l'),
    ('А', 'A'), ('В', 'B'), ('Е', 'E'), ('К', 'K'), ('М', 'M'), ('Н', 'H'), ('О', 'O'), ('Р', 'P'), ('С', 'C'), ('Т', 'T'), ('Х', 'X'), ('І', 'I'), ('Ј', 'J'), ('Ѕ', 'S'), ('Ү', 'Y'), ('Ԁ', 'D'), ('Ԛ', 'Q'), ('Ԝ', 'W'),
    ('Α', 'A'), ('Β', 'B'), ('Ε', 'E'), ('Ζ', 'Z'), ('Η', 'H'), ('Ι', 'I'), ('Κ', 'K'), ('Μ', 'M'), ('Ν', 'N'), ('Ο', 'O'), ('Ρ', 'P'), ('Τ', 'T'), ('Υ', 'Y'), ('Χ', 'X'),
    ('ο', 'o'), ('ν', 'v'), ('ι', 'i'), ('κ', 'k'), ('ρ', 'p'), ('τ', 't'), ('υ', 'u'), ('χ', 'x'), ('α', 'a'),
];

fn lookalike(c: char) -> Option<char> {
    HOMOGLYPHS.iter().find(|(from, _)| *from == c).map(|(_, to)| *to)
}

fn greek_cyrillic(c: char) -> bool {
    matches!(c, '\u{0370}'..='\u{03FF}' | '\u{0400}'..='\u{052F}')
}

/// Unicode general category Cf plus variation selectors.
fn invisible(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{0600}'..='\u{0605}' | '\u{061C}' | '\u{06DD}' | '\u{070F}' | '\u{0890}'..='\u{0891}' | '\u{08E2}'
        | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}'
        | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}' | '\u{110BD}' | '\u{110CD}' | '\u{13430}'..='\u{1343F}'
        | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}' | '\u{E0001}' | '\u{E0020}'..='\u{E007F}')
}

pub fn normalize_text(text: &str) -> String {
    let t: String = text.chars().filter(|c| !invisible(*c)).collect();
    let look = t.chars().filter(|c| lookalike(*c).is_some()).count();
    if look == 0 {
        return t;
    }
    let foreign = t.chars().filter(|c| greek_cyrillic(*c)).count() - look;
    if t.chars().filter(char::is_ascii_alphabetic).count() <= foreign {
        return t;
    }
    // Map each letter run unless it would still contain Greek or Cyrillic.
    let mut out = String::with_capacity(t.len());
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        let mapped: String = run.chars().map(|c| lookalike(c).unwrap_or(c)).collect();
        out.push_str(if mapped.chars().any(greek_cyrillic) { run } else { &mapped });
        run.clear();
    };
    for c in t.chars() {
        if c.is_alphabetic() {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// Words as letter runs with an optional apostrophe continuation.
pub fn words(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        if !c.is_alphabetic() {
            continue;
        }
        let mut end = start + c.len_utf8();
        let mut joined = false;
        while let Some(&(i, c)) = chars.peek() {
            if c.is_alphabetic() {
                end = i + c.len_utf8();
                chars.next();
            } else if !joined && (c == '\'' || c == '’') && text[i + c.len_utf8()..].chars().next().is_some_and(char::is_alphabetic) {
                joined = true;
                end = i + c.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        found.push(&text[start..end]);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_and_maps() {
        assert_eq!(normalize_text("h\u{200b}ello"), "hello");
        assert_eq!(normalize_text("Тhe quick brоwn fox"), "The quick brown fox");
        assert_eq!(normalize_text("Привет мир"), "Привет мир");
        assert_eq!(words("it's a dog's-life 42 café"), vec!["it's", "a", "dog's", "life", "café"]);
    }
}
