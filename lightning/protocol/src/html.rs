//! Module: lightning.protocol.html
//! Purpose: Pure-Rust Windows CF_HTML envelope parsing, generation, and plain-text fallback.
//! Created: 2026-12-24
//! Architecture: Windows HTML Format uses byte offsets into a UTF-8 envelope.
use crate::wire;

/// Decode raw host `text/html` clipboard bytes (UTF-16LE BOM, UTF-16BE BOM, or UTF-8
/// with optional trailing NUL bytes) into bounded UTF-8 HTML markup.
pub fn decode_clipboard_html(raw: &[u8]) -> Option<String> {
    if raw.is_empty() || raw.len() > wire::MAX_CLIPBOARD_HTML_BYTES * 2 {
        return None;
    }
    let decoded = if raw.starts_with(&[0xff, 0xfe]) {
        decode_utf16_bytes(&raw[2..], true)?
    } else if raw.starts_with(&[0xfe, 0xff]) {
        decode_utf16_bytes(&raw[2..], false)?
    } else {
        let mut end = raw.len();
        while end > 0 && raw[end - 1] == 0 {
            end -= 1;
        }
        let text = std::str::from_utf8(&raw[..end]).ok()?;
        if text.as_bytes().contains(&0) {
            return None;
        }
        text.to_owned()
    };
    (decoded.len() <= wire::MAX_CLIPBOARD_HTML_BYTES).then_some(decoded)
}

fn decode_utf16_bytes(bytes: &[u8], little_endian: bool) -> Option<String> {
    if bytes.len() % 2 != 0 {
        return None;
    }
    let mut units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        })
        .collect();
    while units.last() == Some(&0) {
        units.pop();
    }
    if units.contains(&0) {
        return None;
    }
    String::from_utf16(&units).ok()
}

pub fn fragment(bytes: &[u8]) -> Option<&str> {
    let bytes = bytes.split(|b| *b == 0).next()?;
    let mut start = None;
    let mut end = None;
    // Parse header lines only. Offset-like text inside the body is content.
    for line in bytes
        .split(|b| matches!(b, b'\r' | b'\n'))
        .filter(|l| !l.is_empty())
        .take(32)
    {
        if line.starts_with(b"<") {
            break;
        }
        let Some((name, value)) = std::str::from_utf8(line).ok()?.split_once(':') else {
            break;
        };
        match name {
            "StartFragment" => start = value.trim().parse::<usize>().ok(),
            "EndFragment" => {
                end = value.trim().parse::<usize>().ok();
                if start.is_some() {
                    break;
                }
            }
            _ => (),
        }
    }
    let content = match (start, end) {
        (Some(start), Some(end)) => std::str::from_utf8(bytes.get(start..end)?).ok()?,
        // Older producers use -1 and leave the documented marker comments.
        _ => {
            let html = std::str::from_utf8(bytes).ok()?;
            let pos = html.find("<!--StartFragment")?;
            let inner = &html[pos..];
            let content = &inner[inner.find("-->")? + 3..];
            &content[..content.find("<!--EndFragment")?]
        }
    };
    (content.len() <= wire::MAX_CLIPBOARD_HTML_BYTES).then_some(content)
}

pub fn envelope(fragment: &str) -> Vec<u8> {
    const PREFIX: &str = "<html><body><!--StartFragment-->";
    const SUFFIX: &str = "<!--EndFragment--></body></html>";
    fn header(html: usize, end: usize, fragment: usize, last: usize) -> String {
        format!("Version:1.0\r\nStartHTML:{html:010}\r\nEndHTML:{end:010}\r\nStartFragment:{fragment:010}\r\nEndFragment:{last:010}\r\n")
    }
    let html = header(0, 0, 0, 0).len();
    let start = html + PREFIX.len();
    let last = start + fragment.len();
    let mut result = header(html, last + SUFFIX.len(), start, last).into_bytes();
    result.extend_from_slice(PREFIX.as_bytes());
    result.extend_from_slice(fragment.as_bytes());
    result.extend_from_slice(SUFFIX.as_bytes());
    result.push(0);
    result
}

// Prefer CF_UNICODETEXT from the source. For HTML-only selections, emit a
// simple text alternative without rendering markup or resolving external URLs.
pub fn plain(fragment: &str) -> Option<String> {
    let mut text = String::new();
    let mut html = fragment;
    while !html.is_empty() {
        if html.starts_with("<!--") {
            html = html.find("-->").map_or("", |n| &html[n + 3..]);
        } else if html.starts_with('<') {
            let mut quote = None;
            let end = html.char_indices().skip(1).find_map(|(i, c)| {
                if let Some(q) = quote {
                    if c == q {
                        quote = None;
                    }
                } else if matches!(c, '\'' | '"') {
                    quote = Some(c);
                } else if c == '>' {
                    return Some(i);
                }
                None
            });
            let Some(end) = end else {
                text.push_str(html);
                break;
            };
            let tag = html[1..end]
                .trim_start()
                .split(|c: char| c.is_whitespace() || c == '>')
                .next()
                .unwrap_or("")
                .trim_end_matches('/')
                .to_ascii_lowercase();
            html = &html[end + 1..];
            if matches!(tag.as_str(), "script" | "style" | "head") {
                let closing = format!("</{tag}>");
                html = html
                    .as_bytes()
                    .windows(closing.len())
                    .position(|s| s.eq_ignore_ascii_case(closing.as_bytes()))
                    .map_or("", |pos| &html[pos + closing.len()..]);
            } else if tag == "br"
                || matches!(tag.as_str(), "/p" | "/div" | "/li" | "/tr") && !text.ends_with('\n')
            {
                text.push('\n');
            }
        } else if html.starts_with('&') {
            let entity = html.as_bytes()[1..]
                .iter()
                .take(17)
                .position(|b| *b == b';')
                .map(|n| (&html[1..n + 1], &html[n + 2..]));
            let value = entity.and_then(|(entity, _)| match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                _ => {
                    let number = entity
                        .strip_prefix("#x")
                        .or_else(|| entity.strip_prefix("#X"))
                        .and_then(|n| u32::from_str_radix(n, 16).ok())
                        .or_else(|| entity.strip_prefix('#').and_then(|n| n.parse().ok()));
                    number.and_then(char::from_u32).filter(|c| *c != '\0')
                }
            });
            if let (Some(c), Some((_, tail))) = (value, entity) {
                text.push(c);
                html = tail;
            } else {
                text.push('&');
                html = &html[1..];
            }
        } else {
            let end = html.find(['<', '&']).unwrap_or(html.len());
            text.push_str(&html[..end]);
            html = &html[end..];
        }
        if text.len() > wire::MAX_CLIPBOARD_BYTES {
            return None;
        }
    }
    wire::valid_clipboard_text(&text).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cf_html_uses_byte_offsets_for_unicode_fragments() {
        let rich = "<p>déjà <b>🌈 第二行</b> &amp; more</p>";
        let data = envelope(rich);
        assert_eq!(fragment(&data), Some(rich));
        assert_eq!(plain(rich).as_deref(), Some("déjà 🌈 第二行 & more\n"));
        assert_eq!(
            fragment(b"Version:0.9\r\nStartFragment:9999\r\nEndFragment:9998\r\n<p>text</p>"),
            None
        );
        assert_eq!(
            fragment(b"Version:0.9\nStartFragment:-1\nEndFragment:-1\n<!--StartFragment -->x<!--EndFragment -->"),
            Some("x")
        );
    }

    #[test]
    fn decodes_utf16_bom_and_utf8_clipboard_html_and_rejects_malformed() {
        assert_eq!(
            decode_clipboard_html(b"<b>hi</b>\0\0").as_deref(),
            Some("<b>hi</b>")
        );
        let mut utf16le = vec![0xff, 0xfe];
        for u in "<i>café 🌈</i>\0".encode_utf16() {
            utf16le.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(
            decode_clipboard_html(&utf16le).as_deref(),
            Some("<i>café 🌈</i>")
        );
        let mut utf16be = vec![0xfe, 0xff];
        for u in "<p>ok</p>".encode_utf16() {
            utf16be.extend_from_slice(&u.to_be_bytes());
        }
        assert_eq!(decode_clipboard_html(&utf16be).as_deref(), Some("<p>ok</p>"));
        // Reject odd UTF-16 length, unpaired surrogates, embedded NUL, invalid UTF-8, empty.
        assert_eq!(decode_clipboard_html(b""), None);
        assert_eq!(decode_clipboard_html(&[0xff, 0xfe, 0x41]), None);
        assert_eq!(decode_clipboard_html(&[0xff, 0xfe, 0x00, 0xd8]), None);
        assert_eq!(decode_clipboard_html(b"a\0b"), None);
        assert_eq!(decode_clipboard_html(&[0xff, 0x80, 0x80]), None);
    }
}
