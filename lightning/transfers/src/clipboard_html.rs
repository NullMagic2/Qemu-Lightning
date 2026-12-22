//! Windows HTML Format uses byte offsets into a UTF-8 envelope.
use super::wire;

pub(super) fn fragment(bytes: &[u8]) -> Option<&str> {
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

pub(super) fn envelope(fragment: &str) -> Vec<u8> {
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
pub(super) fn plain(fragment: &str) -> Option<String> {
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
        assert_eq!(fragment(b"Version:0.9\nStartFragment:-1\nEndFragment:-1\n<!--StartFragment -->x<!--EndFragment -->"),Some("x"));
    }
}
