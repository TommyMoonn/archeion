use anyhow::{Context, Result, ensure};
use quick_xml::{Reader, events::Event};
use roxmltree::{Document, ParsingOptions};

pub(crate) const MAX_XML_BYTES: u64 = 8 * 1024 * 1024;
const MAX_XML_NODES: u32 = 250_000;
const MAX_ATTRIBUTES_PER_ELEMENT: usize = 128;
const MAX_XML_ATTRIBUTES: usize = 250_000;
const MAX_NAMESPACE_DECLARATIONS: usize = 512;
const MAX_ACTIVE_NAMESPACE_DECLARATIONS: usize = 32;
const MAX_XML_DEPTH: usize = 256;
const MAX_ENTITIES: usize = 64;
const MAX_ENTITY_BYTES: usize = 256;
const MAX_ENTITY_REFERENCES: usize = 65_536;

pub fn parse_xml(source: &str) -> Result<Document<'_>> {
    ensure!(
        source.len() as u64 <= MAX_XML_BYTES,
        "EPUB XML exceeds its byte limit"
    );
    check_xml_work(source)?;
    Ok(Document::parse_with_options(
        source,
        ParsingOptions {
            allow_dtd: true,
            nodes_limit: MAX_XML_NODES,
            entity_resolver: None,
        },
    )?)
}

fn check_xml_work(source: &str) -> Result<()> {
    // roxmltree counts element nodes, while its attribute and namespace scans run before
    // a node is added. Bound those inputs using borrowed tokens before constructing the tree.
    let mut reader = Reader::from_str(source);
    let mut attribute_count = 0;
    let mut namespace_count = 0;
    let mut namespace_depth = vec![0];
    let mut entity_max = None;
    loop {
        let event = reader.read_event()?;
        let start = matches!(event, Event::Start(_));
        match event {
            Event::Start(element) | Event::Empty(element) => {
                ensure!(
                    namespace_depth.len() <= MAX_XML_DEPTH,
                    "EPUB XML nesting limit reached"
                );
                let previous_namespaces = namespace_depth.last().copied().unwrap_or(0);
                let mut element_namespaces = 0;
                for (index, attribute) in element.attributes().with_checks(false).enumerate() {
                    ensure!(
                        index < MAX_ATTRIBUTES_PER_ELEMENT,
                        "EPUB XML element attribute limit reached"
                    );
                    attribute_count += 1;
                    ensure!(
                        attribute_count <= MAX_XML_ATTRIBUTES,
                        "EPUB XML attribute work limit reached"
                    );
                    let name = attribute?.key.0;
                    if name == "xmlns" || name.starts_with("xmlns:") {
                        element_namespaces += 1;
                    }
                }
                namespace_count += element_namespaces;
                let active_namespaces = previous_namespaces + element_namespaces;
                ensure!(
                    namespace_count <= MAX_NAMESPACE_DECLARATIONS
                        && active_namespaces <= MAX_ACTIVE_NAMESPACE_DECLARATIONS,
                    "EPUB XML namespace work limit reached"
                );
                if start {
                    namespace_depth.push(active_namespaces);
                }
            }
            Event::End(_) => {
                namespace_depth.pop();
            }
            Event::DocType(doctype) => {
                ensure!(entity_max.is_none(), "Multiple EPUB XML doctypes");
                entity_max = Some(check_doctype(&doctype)?);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if let Some(entity_max) = entity_max.filter(|&length| length > 0) {
        let references = source.bytes().filter(|&byte| byte == b'&').count();
        ensure!(
            references <= MAX_ENTITY_REFERENCES
                && references * entity_max <= MAX_XML_BYTES as usize,
            "EPUB XML entity expansion limit reached"
        );
    }
    Ok(())
}

fn check_doctype(declaration: &str) -> Result<usize> {
    // External XHTML doctypes are inert. Permit local text entities without nested
    // references, markup, parameter entities or external entity declarations.
    let mut quote = None;
    let subset_start = declaration.char_indices().find_map(|(index, ch)| {
        match (quote, ch) {
            (Some(open), close) if open == close => quote = None,
            (None, '\'' | '"') => quote = Some(ch),
            (None, '[') => return Some(index + 1),
            _ => {}
        }
        None
    });
    let Some(subset_start) = subset_start else {
        return Ok(0);
    };
    let mut subset = declaration[subset_start..]
        .trim_end()
        .strip_suffix(']')
        .context("Malformed EPUB XML DTD subset")?
        .trim_start();
    let mut count = 0;
    let mut max_bytes = 0;
    while !subset.is_empty() {
        if let Some(comment) = subset.strip_prefix("<!--") {
            subset = comment
                .split_once("-->")
                .context("Malformed EPUB XML DTD comment")?
                .1
                .trim_start();
            continue;
        }
        let entity = subset
            .strip_prefix("<!ENTITY")
            .context("Unsupported declaration in EPUB XML DTD subset")?;
        let entity = entity.trim_start();
        let (_, value) = entity
            .split_once(char::is_whitespace)
            .context("Malformed EPUB XML entity")?;
        let value = value.trim_start();
        let literal_quote = value
            .chars()
            .next()
            .filter(|ch| matches!(ch, '\'' | '"'))
            .context("Only literal text entities are supported in EPUB XML")?;
        let (literal, remainder) = value[1..]
            .split_once(literal_quote)
            .context("Unterminated EPUB XML entity")?;
        count += 1;
        ensure!(
            count <= MAX_ENTITIES
                && literal.len() <= MAX_ENTITY_BYTES
                && !literal.contains(['<', '&', '%']),
            "Unsupported or excessive EPUB XML entity"
        );
        max_bytes = max_bytes.max(literal.len()).max(1);
        subset = remainder
            .trim_start()
            .strip_prefix('>')
            .context("Malformed EPUB XML entity")?
            .trim_start();
    }
    Ok(max_bytes)
}

pub(crate) fn decode(bytes: Vec<u8>) -> Result<String> {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let little_endian = bytes[0] == 0xff;
        let (pairs, tail) = bytes[2..].as_chunks::<2>();
        ensure!(tail.is_empty(), "Truncated UTF-16");
        let units: Vec<_> = pairs
            .iter()
            .map(|pair| {
                if little_endian {
                    u16::from_le_bytes(*pair)
                } else {
                    u16::from_be_bytes(*pair)
                }
            })
            .collect();
        let source = String::from_utf16(&units)?;
        ensure!(
            source.len() as u64 <= MAX_XML_BYTES,
            "Decoded EPUB XML exceeds its byte limit"
        );
        return Ok(source);
    }
    let mut source = String::from_utf8(bytes)?;
    if source.starts_with('\u{feff}') {
        source.drain(..'\u{feff}'.len_utf8());
    }
    Ok(source)
}
