//! Version 1 logical EPUB addresses and their neutral encoding.
//!
//! Application identity, write authorization, durable records, and layout geometry
//! belong to the callers. The encoded value carries evidence for those callers.

mod projection;
mod resolution;

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use crate::{Publication, container::valid_entry_path, xml::MAX_XML_BYTES};

pub use projection::TextProjection;
pub use resolution::{Resolution, SourceTransition, VerifiedPoint};

const VERSION: u16 = 1;
/// Maximum UTF-8 JSON payload accepted by the v1 location codec.
pub const MAX_ENCODED_BYTES: usize = 64 * 1024 * 1024;
const MAX_CONTEXT_BYTES: usize = 4 * 1024;

/// SHA-256 of the exact opened EPUB file bytes, including non-text resources.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRevision([u8; 32]);

impl SourceRevision {
    pub const fn from_digest(digest: [u8; 32]) -> Self {
        Self(digest)
    }

    pub const fn digest(self) -> [u8; 32] {
        self.0
    }

    /// Hash the exact bytes of an already opened EPUB, using the local input limit.
    /// The caller holds the file open against writes and replacement.
    #[cfg(windows)]
    pub fn from_open_file(mut file: &std::fs::File) -> std::io::Result<Self> {
        use sha2::{Digest, Sha256};
        use std::io::{self, BufReader, Read, Seek};

        let limit = crate::MAX_LOCAL_EPUB_BYTES;
        let length = file.metadata()?.len();
        if length > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "This EPUB exceeds the 256 MiB local input limit",
            ));
        }
        file.rewind()?;
        let mut hash = Sha256::new();
        let capacity = (length.clamp(1, 64 * 1024)) as usize;
        let mut bounded = BufReader::with_capacity(capacity, file.take(limit + 1));
        let count = io::copy(&mut bounded, &mut hash)?;
        if count != length {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "EPUB changed while reading its source revision",
            ));
        }
        file.rewind()?;
        Ok(Self::from_digest(hash.finalize().into()))
    }
}

/// SHA-256 of a document's exact v1 projected UTF-8, including separators.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextRevision([u8; 32]);

impl TextRevision {
    pub const fn digest(self) -> [u8; 32] {
        self.0
    }
}

/// Inspection retained across the release of a source handle. The transaction
/// owner must independently verify that these observations belong to its book.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceInspection {
    pub(crate) revision: SourceRevision,
    pub(crate) reading_order_digest: [u8; 32],
}

impl SourceInspection {
    pub fn revision(self) -> SourceRevision {
        self.revision
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DocumentOrigin {
    Spine { idref: String },
    Supplementary { manifest_id: String },
}

/// Canonical, case-sensitive ZIP member keys and publisher document identities.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentIdentity {
    pub package_member: String,
    pub origin: DocumentOrigin,
    pub resource_id: String,
    pub member: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Boundary {
    /// Zero-based Unicode scalar boundary, valid only at a text grapheme edge.
    Text(u32),
    /// The explicit start of an addressable document without selectable text.
    DocumentStart,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    pub document: DocumentIdentity,
    pub text_revision: TextRevision,
    pub boundary: Boundary,
}

/// A highlight range in reading order. Start is inclusive and end is exclusive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Address {
    Point(Endpoint),
    Range {
        start: Endpoint,
        end: Endpoint,
        excerpt: String,
    },
}

/// Exact adjoining projected UTF-8, when available. Recovery decisions belong to
/// the caller, which retains authored data even when these addresses cannot resolve.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryContext {
    pub before: String,
    pub after: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    value: Box<EncodedLocation>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EncodedLocation {
    version: u16,
    publication: String,
    source_revision: SourceRevision,
    address: Address,
    context: RecoveryContext,
}

impl Location {
    /// Build from an opaque, independently authorized book identity, or a
    /// session-local identity for a temporary Reader. Publisher metadata is
    /// never a valid substitute for the caller's identity.
    pub fn new(
        publication: &str,
        source_revision: SourceRevision,
        address: Address,
        context: RecoveryContext,
    ) -> Result<Self> {
        Self::validate(EncodedLocation {
            version: VERSION,
            publication: publication.to_owned(),
            source_revision,
            address,
            context,
        })
    }

    /// Encode the neutral location payload as versioned UTF-8 JSON.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(&self.value)?;
        ensure!(
            bytes.len() <= MAX_ENCODED_BYTES,
            "Encoded EPUB location exceeds its limit"
        );
        Ok(bytes)
    }

    /// Decode structural evidence from storage. Resolve against a current
    /// publication before acting on any decoded address.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() <= MAX_ENCODED_BYTES,
            "Encoded EPUB location exceeds its limit"
        );
        Self::validate(serde_json::from_slice(bytes)?)
    }

    pub fn publication(&self) -> &str {
        &self.value.publication
    }

    pub fn source_revision(&self) -> SourceRevision {
        self.value.source_revision
    }

    pub fn address(&self) -> &Address {
        &self.value.address
    }

    pub fn context(&self) -> &RecoveryContext {
        &self.value.context
    }

    fn validate(value: EncodedLocation) -> Result<Self> {
        ensure!(
            value.version == VERSION,
            "Unsupported EPUB location version {}",
            value.version
        );
        ensure!(
            valid_id(&value.publication, 1024),
            "Invalid EPUB location publication identity"
        );
        ensure!(
            value.context.before.len() <= MAX_CONTEXT_BYTES
                && value.context.after.len() <= MAX_CONTEXT_BYTES,
            "EPUB location context exceeds its limit"
        );
        match &value.address {
            Address::Point(endpoint) => validate_identity(&endpoint.document)?,
            Address::Range {
                start,
                end,
                excerpt,
            } => {
                validate_identity(&start.document)?;
                validate_identity(&end.document)?;
                ensure!(
                    !excerpt.is_empty() && excerpt.len() <= projection::MAX_TEXT_BYTES,
                    "Invalid EPUB range excerpt length"
                );
                ensure!(
                    start.document.package_member == end.document.package_member,
                    "EPUB range endpoints belong to different packages"
                );
                if start.document == end.document {
                    ensure!(
                        matches!((start.boundary, end.boundary), (Boundary::Text(a), Boundary::Text(b)) if a < b)
                            && start.text_revision == end.text_revision,
                        "Invalid same-document EPUB range"
                    );
                } else {
                    ensure!(
                        matches!(start.document.origin, DocumentOrigin::Spine { .. })
                            && matches!(end.document.origin, DocumentOrigin::Spine { .. }),
                        "EPUB range endpoints have no shared reading order"
                    );
                }
            }
        }
        Ok(Self {
            value: Box::new(value),
        })
    }
}

fn validate_identity(document: &DocumentIdentity) -> Result<()> {
    let origin_id = match &document.origin {
        DocumentOrigin::Spine { idref } => idref,
        DocumentOrigin::Supplementary { manifest_id } => manifest_id,
    };
    ensure!(
        valid_id(origin_id, MAX_XML_BYTES as usize)
            && valid_id(&document.resource_id, MAX_XML_BYTES as usize),
        "Invalid EPUB location document identifier"
    );
    ensure!(
        [&document.package_member, &document.member]
            .iter()
            .all(|member| member.len() <= u16::MAX as usize && valid_entry_path(member)),
        "Invalid EPUB location member identity"
    );
    Ok(())
}

fn valid_id(id: &str, max_len: usize) -> bool {
    id.len() <= max_len && !id.trim().is_empty() && !id.chars().any(char::is_control)
}
