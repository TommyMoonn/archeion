use anyhow::{Context, Result, ensure};
use std::collections::HashMap;

use crate::{ReferenceProblem, container::resolve, package::named, parse_xml};

pub(crate) const PATH: &str = "META-INF/encryption.xml";
const OCF: &str = "urn:oasis:names:tc:opendocument:xmlns:container";
const XML_ENCRYPTION: &str = "http://www.w3.org/2001/04/xmlenc#";
const MAX_REFERENCES: usize = 32_768;

pub(crate) fn inventory(source: &str) -> Result<HashMap<String, ReferenceProblem>> {
    let xml = parse_xml(source)?;
    let root = xml.root_element();
    ensure!(
        named(root, OCF, "encryption"),
        "Missing EPUB encryption root"
    );
    let mut protected = HashMap::new();
    for item in root.children().filter(|node| node.is_element()) {
        if named(item, XML_ENCRYPTION, "EncryptedKey") {
            continue;
        }
        ensure!(
            named(item, XML_ENCRYPTION, "EncryptedData"),
            "Unsupported EPUB encryption declaration"
        );
        ensure!(
            protected.len() < MAX_REFERENCES,
            "EPUB encryption entry limit reached"
        );
        let algorithm = item
            .children()
            .find(|node| named(*node, XML_ENCRYPTION, "EncryptionMethod"))
            .and_then(|node| node.attribute("Algorithm"));
        let problem = match algorithm {
            Some("http://www.idpf.org/2008/embedding" | "http://ns.adobe.com/pdf/enc#RC") => {
                ReferenceProblem::ObfuscatedFont
            }
            _ => ReferenceProblem::Encrypted,
        };
        let mut data = item
            .children()
            .filter(|node| named(*node, XML_ENCRYPTION, "CipherData"));
        let cipher_data = data.next().context("Missing EPUB CipherData")?;
        ensure!(data.next().is_none(), "Duplicate EPUB CipherData");
        let mut references = cipher_data
            .children()
            .filter(|node| named(*node, XML_ENCRYPTION, "CipherReference"));
        let uri = references
            .next()
            .and_then(|node| node.attribute("URI"))
            .context("Missing EPUB CipherReference URI")?;
        ensure!(
            references.next().is_none(),
            "Multiple EPUB cipher references for one declaration"
        );
        ensure!(
            !uri.is_empty() && !uri.contains(['#', '?']),
            "Invalid EPUB cipher reference"
        );
        let path = resolve("mimetype", uri).context("Unsafe EPUB cipher reference")?;
        ensure!(
            path != PATH,
            "The EPUB encryption inventory cannot protect itself"
        );
        ensure!(
            protected.insert(path, problem).is_none(),
            "Duplicate EPUB cipher reference"
        );
    }
    Ok(protected)
}
