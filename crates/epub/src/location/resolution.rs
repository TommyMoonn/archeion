use anyhow::{Context, Result, bail, ensure};

use super::{
    Address, DocumentIdentity, DocumentOrigin, Endpoint, Location, Publication, SourceInspection,
    SourceRevision, TextProjection,
    projection::{BLOCK_SEPARATOR, MAX_TEXT_BYTES},
};

#[derive(Debug)]
pub enum Resolution {
    /// A verified location, reissued at the current revision when applicable.
    Valid(Location),
    Unresolved,
    Invalid,
    Failed(anyhow::Error),
}

/// A logical point resolved against an exact publication and its semantic
/// projection. Application authorization and successful display remain caller-owned.
#[derive(Debug)]
pub struct VerifiedPoint(Location);

impl VerifiedPoint {
    pub fn verify(
        point: Location,
        publication: &mut Publication,
        project: impl FnMut(
            &mut Publication,
            &DocumentIdentity,
            Option<usize>,
        ) -> Result<TextProjection>,
    ) -> Result<Self> {
        ensure!(
            matches!(point.address(), Address::Point(_)),
            "Expected a point"
        );
        match point.verify(publication, None, project) {
            Ok(_) => Ok(Self(point)),
            Err(Rejection::Invalid) => bail!("Point is invalid in the publication"),
            Err(Rejection::Unresolved) => bail!("Point is unresolved in the publication"),
            Err(Rejection::Failed(error)) => Err(error),
        }
    }

    pub fn location(&self) -> &Location {
        &self.0
    }
}

/// Evidence supplied by the owner of an independently authorized source
/// transition, bound to its exact before and after snapshots.
pub struct SourceTransition {
    publication: String,
    before: SourceRevision,
    after: SourceRevision,
    compatible_order: bool,
}

impl SourceTransition {
    /// Call only after independently verifying the before/after snapshots are
    /// from the intended transaction for this book. The snapshots themselves
    /// cannot establish application identity or authorization.
    pub fn from_authorized_writeback(
        publication: &str,
        before: SourceInspection,
        after: SourceInspection,
    ) -> Self {
        Self {
            publication: publication.to_owned(),
            before: before.revision(),
            after: after.revision(),
            compatible_order: before.reading_order_digest == after.reading_order_digest,
        }
    }
}

#[derive(Debug)]
enum Rejection {
    Unresolved,
    Invalid,
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for Rejection {
    fn from(error: anyhow::Error) -> Self {
        Self::Failed(error)
    }
}

impl Location {
    /// Verify this address against a currently authorized publication.
    /// An absent authorization yields Unresolved; a different identity yields
    /// Invalid. Supply semantic projection from the given snapshot and identity
    /// (including the spine index when present), or return a projection failure.
    pub fn resolve(
        &self,
        publication: &mut Publication,
        authorized_identity: Option<&str>,
        transition: Option<&SourceTransition>,
        project: impl FnMut(
            &mut Publication,
            &DocumentIdentity,
            Option<usize>,
        ) -> Result<TextProjection>,
    ) -> Resolution {
        let Some(identity) = authorized_identity else {
            return Resolution::Unresolved;
        };
        if identity != self.publication() {
            return Resolution::Invalid;
        }
        match self.verify(publication, transition, project) {
            Ok(revision) => {
                let mut current = self.clone();
                current.value.source_revision = revision;
                Resolution::Valid(current)
            }
            Err(Rejection::Invalid) => Resolution::Invalid,
            Err(Rejection::Unresolved) => Resolution::Unresolved,
            Err(Rejection::Failed(error)) => Resolution::Failed(error),
        }
    }

    fn verify(
        &self,
        publication: &mut Publication,
        transition: Option<&SourceTransition>,
        mut project: impl FnMut(
            &mut Publication,
            &DocumentIdentity,
            Option<usize>,
        ) -> Result<TextProjection>,
    ) -> Result<SourceRevision, Rejection> {
        let revision = publication.source_revision()?;
        let same_revision = revision == self.source_revision();
        if !same_revision
            && !transition.is_some_and(|proof| {
                proof.publication == self.publication()
                    && proof.before == self.source_revision()
                    && proof.after == revision
                    && proof.compatible_order
            })
        {
            return Err(Rejection::Unresolved);
        }
        let (start, range) = match self.address() {
            Address::Point(start) => (start, None),
            Address::Range {
                start,
                end,
                excerpt,
            } => (start, Some((end, excerpt.as_str()))),
        };
        let index = locate_document(publication, &start.document, same_revision)?;
        if let Some((end, excerpt)) = range.filter(|(end, _)| start.document != end.document) {
            let end_index = locate_document(publication, &end.document, same_revision)?;
            let (Some(first), Some(last)) = (index, end_index) else {
                return Err(Rejection::Invalid);
            };
            verify_span(
                publication,
                (first, start),
                (last, end),
                excerpt,
                same_revision,
                project,
            )?;
        } else {
            let projection = project(publication, &start.document, index)?;
            let from = endpoint_byte(
                start,
                &projection,
                same_revision,
                range.map(|(_, text)| text),
            )?;
            if let Some((end, excerpt)) = range {
                let to = endpoint_byte(end, &projection, same_revision, Some(excerpt))?;
                if projection.text().get(from..to) != Some(excerpt) {
                    return Err(Rejection::Invalid);
                }
            }
        }
        Ok(revision)
    }
}

/// An occurrence index is returned only after unique stable identity matches.
fn locate_document(
    publication: &Publication,
    document: &DocumentIdentity,
    same_revision: bool,
) -> Result<Option<usize>, Rejection> {
    let missing = || {
        if same_revision {
            Rejection::Invalid
        } else {
            Rejection::Unresolved
        }
    };
    if document.package_member != publication.package_path() {
        return Err(missing());
    }
    match &document.origin {
        DocumentOrigin::Spine { idref } => {
            let mut matches = publication
                .spine()
                .iter()
                .enumerate()
                .filter(|(_, entry)| &entry.idref == idref);
            let (index, _) = matches.next().ok_or_else(missing)?;
            if matches.next().is_some() {
                return Err(Rejection::Unresolved);
            }
            if publication.spine_document(index).as_ref() != Ok(document) {
                return Err(missing());
            }
            Ok(Some(index))
        }
        DocumentOrigin::Supplementary { manifest_id } => {
            if publication.supplementary_document(manifest_id).as_ref() != Ok(document) {
                return Err(missing());
            }
            Ok(None)
        }
    }
}

fn endpoint_byte(
    endpoint: &Endpoint,
    projection: &TextProjection,
    same_revision: bool,
    single_document_excerpt: Option<&str>,
) -> Result<usize, Rejection> {
    if endpoint.text_revision != projection.revision() {
        return Err(
            if same_revision
                || single_document_excerpt.is_some_and(|quote| !projection.text().contains(quote))
            {
                Rejection::Invalid
            } else {
                Rejection::Unresolved
            },
        );
    }
    projection
        .byte_at(endpoint.boundary)
        .ok_or(Rejection::Invalid)
}

fn verify_span(
    publication: &mut Publication,
    (first, start): (usize, &Endpoint),
    (last, end): (usize, &Endpoint),
    excerpt: &str,
    same_revision: bool,
    mut project: impl FnMut(
        &mut Publication,
        &DocumentIdentity,
        Option<usize>,
    ) -> Result<TextProjection>,
) -> Result<(), Rejection> {
    if first >= last || !publication.spine()[first].linear || !publication.spine()[last].linear {
        return Err(Rejection::Invalid);
    }
    let mut remaining = Some(excerpt);
    let mut current_text = (!same_revision).then(String::new);
    let mut has_selection = false;
    for index in first..=last {
        if !publication.spine()[index].linear {
            continue;
        }
        let document = publication
            .spine_document(index)
            .ok()
            .context("Spanned document is unavailable")?;
        locate_document(publication, &document, same_revision)?;
        let projection = project(publication, &document, Some(index))?;
        let piece = if index == first {
            span_endpoint(start, &projection, same_revision)?.map(|byte| &projection.text()[byte..])
        } else if index == last {
            span_endpoint(end, &projection, same_revision)?.map(|byte| &projection.text()[..byte])
        } else {
            Some(projection.text())
        };
        remaining = match piece {
            Some("") => remaining,
            Some(piece) => {
                let separator = if has_selection { BLOCK_SEPARATOR } else { "" };
                has_selection = true;
                remaining.and_then(|rest| rest.strip_prefix(separator)?.strip_prefix(piece))
            }
            None => None,
        };
        if same_revision && remaining.is_none() {
            return Err(Rejection::Invalid);
        }
        if let Some(accumulated) = &mut current_text
            && !append_search_text(accumulated, projection.text())
        {
            current_text = None;
        }
    }
    if remaining == Some("") {
        Ok(())
    } else if same_revision || current_text.is_some_and(|text| !text.contains(excerpt)) {
        Err(Rejection::Invalid)
    } else {
        Err(Rejection::Unresolved)
    }
}

fn span_endpoint(
    endpoint: &Endpoint,
    projection: &TextProjection,
    same_revision: bool,
) -> Result<Option<usize>, Rejection> {
    match endpoint_byte(endpoint, projection, same_revision, None) {
        Ok(byte) => Ok(Some(byte)),
        Err(Rejection::Unresolved) => Ok(None),
        Err(other) => Err(other),
    }
}

fn append_search_text(accumulated: &mut String, text: &str) -> bool {
    if text.is_empty() {
        return true;
    }
    let separator = if accumulated.is_empty() {
        ""
    } else {
        BLOCK_SEPARATOR
    };
    // Once the bounded recovery window is incomplete, absence is inconclusive.
    if accumulated.len() + separator.len() + text.len() > MAX_TEXT_BYTES {
        return false;
    }
    accumulated.push_str(separator);
    accumulated.push_str(text);
    true
}
