//! Finds the cover image inside an EPUB.

use std::io::{Cursor, Read};

use roxmltree::{Document, Node, ParsingOptions};
use zip::ZipArchive;

const MAX_ENTRY: u64 = 64 * 1024 * 1024;

type Zip<'a> = ZipArchive<Cursor<&'a [u8]>>;

struct Item {
    id: String,
    path: String,
    media: String,
    props: String,
}

impl Item {
    fn is_image(&self) -> bool {
        self.media.starts_with("image/") && self.media != "image/svg+xml"
    }
}

pub fn cover(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let container = text(&mut zip, "META-INF/container.xml")?;
    let opf_path = {
        let doc = parse(&container)?;
        let root = named(&doc, "rootfile").next()?;
        root.attribute("full-path")?.to_string()
    };
    let opf = text(&mut zip, &opf_path)?;
    let doc = parse(&opf)?;
    let items: Vec<Item> = named(&doc, "item")
        .filter_map(|n| {
            Some(Item {
                id: n.attribute("id")?.to_string(),
                path: resolve(&opf_path, n.attribute("href")?),
                media: n.attribute("media-type").unwrap_or("").to_ascii_lowercase(),
                props: n.attribute("properties").unwrap_or("").to_string(),
            })
        })
        .collect();
    let by_id = |id: &str| items.iter().find(|i| i.id == id);

    // Best evidence first: EPUB 3 property, EPUB 2 meta, guide page, a file
    // called "cover", then whatever picture opens the book.
    let mut candidates: Vec<String> = Vec::new();
    candidates.extend(
        items
            .iter()
            .filter(|i| i.props.split_whitespace().any(|p| p == "cover-image"))
            .map(|i| i.path.clone()),
    );
    candidates.extend(
        named(&doc, "meta")
            .filter(|n| n.attribute("name") == Some("cover"))
            .filter_map(|n| by_id(n.attribute("content")?))
            .map(|i| i.path.clone()),
    );
    candidates.extend(
        named(&doc, "reference")
            .filter(|n| {
                n.attribute("type")
                    .is_some_and(|t| t.eq_ignore_ascii_case("cover"))
            })
            .filter_map(|n| Some(resolve(&opf_path, n.attribute("href")?))),
    );
    candidates.extend(
        items
            .iter()
            .filter(|i| i.is_image())
            .filter(|i| {
                let file = i.path.rsplit('/').next().unwrap_or("");
                i.id.to_ascii_lowercase().contains("cover")
                    || file.to_ascii_lowercase().contains("cover")
            })
            .map(|i| i.path.clone()),
    );
    candidates.extend(
        named(&doc, "itemref")
            .next()
            .and_then(|n| by_id(n.attribute("idref")?))
            .map(|i| i.path.clone()),
    );

    candidates.iter().find_map(|path| image_at(&mut zip, path))
}

/// The image at `path`, or the first image on the page at `path`.
fn image_at(zip: &mut Zip, path: &str) -> Option<Vec<u8>> {
    let data = read(zip, path)?;
    if is_bitmap(&data) {
        return Some(data);
    }
    let page = String::from_utf8_lossy(&data).into_owned();
    let data = read(zip, &resolve(path, &first_image(&page)?))?;
    is_bitmap(&data).then_some(data)
}

fn is_bitmap(d: &[u8]) -> bool {
    d.starts_with(&[0xFF, 0xD8, 0xFF])
        || d.starts_with(b"\x89PNG")
        || d.starts_with(b"GIF8")
        || d.starts_with(b"BM")
        || (d.starts_with(b"RIFF") && d.get(8..12) == Some(b"WEBP"))
}

/// Plain scan, not XML: real chapters often use undeclared entities.
fn first_image(page: &str) -> Option<String> {
    let lower = page.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find("<im").map(|i| i + from) {
        let end = lower[at..].find('>').map_or(lower.len(), |i| i + at);
        let tag = &lower[at..end];
        if tag.starts_with("<img") || tag.starts_with("<image") {
            for name in ["src=", "href="] {
                let Some(i) = tag.find(name) else { continue };
                let value = &page[at + i + name.len()..end];
                let Some(quote @ ('"' | '\'')) = value.chars().next() else {
                    continue;
                };
                if let Some(v) = value[1..].split(quote).next() {
                    return Some(v.to_string());
                }
            }
        }
        from = at + 3;
    }
    None
}

fn parse(xml: &str) -> Option<Document<'_>> {
    let opts = ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    Document::parse_with_options(xml.trim_start_matches('\u{feff}'), opts).ok()
}

fn named<'a, 'i: 'a>(
    doc: &'a Document<'i>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'i>> {
    doc.descendants()
        .filter(move |n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case(name))
}

fn text(zip: &mut Zip, path: &str) -> Option<String> {
    Some(String::from_utf8_lossy(&read(zip, path)?).into_owned())
}

fn read(zip: &mut Zip, path: &str) -> Option<Vec<u8>> {
    let index = zip.index_for_name(path).or_else(|| {
        let hit = zip.file_names().find(|n| n.eq_ignore_ascii_case(path))?;
        zip.index_for_name(hit)
    })?;
    let entry = zip.by_index(index).ok()?;
    let mut out = Vec::new();
    entry.take(MAX_ENTRY + 1).read_to_end(&mut out).ok()?;
    (out.len() as u64 <= MAX_ENTRY).then_some(out)
}

/// `href` relative to the file `base`, percent-decoded, without a fragment.
fn resolve(base: &str, href: &str) -> String {
    let href = decode_percent(href.split(['#', '?']).next().unwrap_or(""));
    let mut parts: Vec<&str> = match href.starts_with('/') {
        true => Vec::new(),
        false => base.split('/').collect(),
    };
    parts.pop();
    for part in href.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

fn decode_percent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(hi), Some(lo)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(hi << 4 | lo);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_relative_and_encoded_paths() {
        assert_eq!(resolve("OEBPS/c.opf", "img/a%20b.jpg"), "OEBPS/img/a b.jpg");
        assert_eq!(resolve("OEBPS/text/c.xhtml", "../i/x.png#f"), "OEBPS/i/x.png");
        assert_eq!(resolve("c.opf", "x.png"), "x.png");
        assert_eq!(decode_percent("100%"), "100%");
        assert_eq!(decode_percent("%é1"), "%é1");
    }

    #[test]
    fn finds_first_image_tag() {
        assert_eq!(first_image("<p>&nbsp;</p><img alt='' src='a.jpg'/>").as_deref(), Some("a.jpg"));
        assert_eq!(
            first_image(r#"<svg><image xlink:href="b.png"/></svg>"#).as_deref(),
            Some("b.png")
        );
        assert_eq!(first_image("<p>none</p>"), None);
    }
}
