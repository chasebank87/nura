//! A small XML reader for feeds. It never reads a DTD and never resolves an entity other than the five XML
//! defines and character references, so an external entity is dropped, not fetched or expanded (spec §8.2).

use quick_xml::{Reader, events::Event};

/// One element's text, by its path of local names from the root, such as `rss/channel/item/title`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub path: String,
    pub text: String,
}

/// What a reference stands for: a character reference, or one of the five XML entities. Anything else,
/// such as a name a DTD declared, stands for nothing.
fn resolve(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let value = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(value).filter(|c| *c != '\0');
    }
    match name {
        "lt" => Some('<'),
        "gt" => Some('>'),
        "amp" => Some('&'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => None,
    }
}

/// Calls `item` with the texts of each element named `item` in the document, in order. `None` when the
/// document isn't well-formed.
pub fn items(xml: &str, item: &str) -> Option<Vec<Vec<Text>>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut path: Vec<String> = vec![];
    let mut texts: Vec<String> = vec![];
    let mut out = vec![];
    let mut current: Option<Vec<Text>> = None;
    loop {
        match reader.read_event().ok()? {
            Event::Start(start) => {
                let name: String = start.local_name().as_ref().to_owned();
                if name == item {
                    current = Some(vec![]);
                }
                path.push(name);
                texts.push(String::new());
            }
            Event::End(_) => {
                let name = path.join("/");
                let text = texts.pop()?;
                let last = path.pop()?;
                if last == item {
                    out.extend(current.take());
                } else if let Some(found) = current.as_mut() {
                    found.push(Text { path: name, text });
                }
            }
            Event::Text(text) => {
                if let Some(open) = texts.last_mut() {
                    open.push_str(&text.xml10_content());
                }
            }
            Event::CData(data) => {
                if let Some(open) = texts.last_mut() {
                    open.push_str(&data.into_inner());
                }
            }
            Event::GeneralRef(reference) => {
                if let (Some(open), Some(c)) = (texts.last_mut(), resolve(&reference)) {
                    open.push(c);
                }
            }
            Event::Eof => break,
            // A DTD, comments, declarations and processing instructions are skipped unread.
            _ => {}
        }
    }
    path.is_empty().then_some(out)
}

/// Text with HTML tags taken out and its whitespace collapsed. Feeds put HTML in titles and summaries.
pub fn plain(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut inside = false;
    for c in html.chars() {
        match c {
            '<' => inside = true,
            '>' if inside => {
                inside = false;
                out.push(' ');
            }
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&#039;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn character_references_and_the_five_entities_resolve_and_nothing_else_does() {
        let xml = "<r><item><t>a &amp; b &#233; &#x41; &lt;x&gt; &nope; c</t></item></r>";
        let found = items(xml, "item").unwrap();
        assert_eq!(found[0][0].text, "a & b é A <x>  c");
        assert_eq!(found[0][0].path, "r/item/t");
    }

    #[test]
    fn a_broken_document_is_refused() {
        assert_eq!(items("<r><item><t>x</item></r>", "item"), None);
        assert_eq!(items("<r><item>", "item"), None);
    }

    #[test]
    fn plain_takes_out_tags_and_collapses_space() {
        assert_eq!(plain("<p>CMS  <b>announces</b>\n new&nbsp;rules</p>"), "CMS announces new rules");
    }
}
