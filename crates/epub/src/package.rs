use anyhow::{Context, Result, ensure};
use roxmltree::Node;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::Path};

use crate::{
    Container, Navigation, NavigationEntry, ReferenceProblem, ResourceReadError, SourceMetadata,
    container::{MAX_RESOURCE_BYTES, valid_entry_path},
    location::{DocumentIdentity, DocumentOrigin, SourceInspection, SourceRevision},
    navigation::{self, NavigationIssue},
    parse_xml,
    xml::MAX_XML_BYTES,
};

const OCF: &str = "urn:oasis:names:tc:opendocument:xmlns:container";
pub(crate) const OPF: &str = "http://www.idpf.org/2007/opf";
const NCX_TYPE: &str = "application/x-dtbncx+xml";
const MAX_MANIFEST_ITEMS: usize = 32_768;
const MAX_SPINE_ITEMS: usize = 1_024;
const MAX_FALLBACKS: usize = 64;
const MAX_MANIFEST_PATH_BYTES: usize = 16 * 1024 * 1024;
const MAX_READING_REFERENCE_BYTES: usize = 16 * 1024 * 1024;
/// The largest declared cover image that is read.
pub const MAX_COVER_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct ManifestItem {
    pub id: String,
    pub href: String,
    pub media_type: String,
    pub properties: Vec<String>,
    pub fallback: Option<String>,
    local_path: Result<String, ReferenceProblem>,
}

impl ManifestItem {
    /// Archive member identity, including a safe declared member that is absent.
    pub fn local_path(&self) -> Result<&str, ReferenceProblem> {
        self.local_path.as_deref().map_err(|problem| *problem)
    }

    fn is_reading_document(&self) -> bool {
        ["application/xhtml+xml", "text/html", "image/svg+xml"]
            .iter()
            .any(|media_type| self.media_type.eq_ignore_ascii_case(media_type))
    }

    fn byte_limit(&self) -> u64 {
        if self.is_reading_document() || self.media_type.eq_ignore_ascii_case(NCX_TYPE) {
            MAX_XML_BYTES
        } else {
            MAX_RESOURCE_BYTES
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct SpineItem {
    pub idref: String,
    pub linear: bool,
    /// ID of the readable representation, which may be an authored fallback.
    pub reading_resource: Result<String, ReferenceProblem>,
}

/// A single publication model for Reader and Library inspection.
pub struct Publication {
    container: Container,
    package_path: String,
    source_metadata: SourceMetadata,
    manifest: Vec<ManifestItem>,
    by_id: HashMap<String, usize>,
    by_path: HashMap<String, usize>,
    spine: Vec<SpineItem>,
    ncx_id: Option<String>,
    guide: Result<Vec<NavigationEntry>, NavigationIssue>,
}

impl Publication {
    pub fn open(path: &Path) -> Result<Self> {
        with_package(path, Self::from_package)
    }

    /// Parse an EPUB from the caller's already authorized, read-pinned handle.
    /// The caller owns filesystem authorization for this entry point.
    #[cfg(windows)]
    pub fn open_authorized(file: std::fs::File) -> Result<Self> {
        inspect_package(Container::from_file(file)?, Self::from_package)
    }

    fn from_package(
        container: Container,
        package_path: String,
        root: Node<'_, '_>,
    ) -> Result<Self> {
        let manifest = required_child(root, OPF, "manifest")?;
        let spine = required_child(root, OPF, "spine")?;

        let mut publication = Self {
            container,
            package_path,
            source_metadata: SourceMetadata::extract(root),
            manifest: Vec::new(),
            by_id: HashMap::new(),
            by_path: HashMap::new(),
            spine: Vec::new(),
            ncx_id: spine.attribute("toc").map(str::to_owned),
            guide: Ok(Vec::new()),
        };
        publication.load_manifest(manifest)?;
        publication.load_spine(spine)?;
        if let Some(guide) = root.children().find(|node| named(*node, OPF, "guide")) {
            publication.guide =
                navigation::guide(guide, &publication.package_path, OPF, |target| {
                    publication.guide_availability(target)
                })
                .map_err(|error| NavigationIssue {
                    source: publication.package_path.clone(),
                    detail: format!("{error:#}"),
                });
        }
        Ok(publication)
    }

    pub fn package_path(&self) -> &str {
        &self.package_path
    }

    pub fn source_metadata(&self) -> &SourceMetadata {
        &self.source_metadata
    }

    pub fn manifest(&self) -> &[ManifestItem] {
        &self.manifest
    }

    pub fn resource(&self, id: &str) -> Option<&ManifestItem> {
        self.by_id.get(id).map(|&index| &self.manifest[index])
    }

    pub fn resource_at(&self, path: &str) -> Option<&ManifestItem> {
        self.by_path.get(path).map(|&index| &self.manifest[index])
    }

    /// Resolve an href from a declared local member, using canonical member paths.
    /// A declared target may still be unavailable when read.
    pub fn resolve_resource(
        &self,
        source_path: &str,
        href: &str,
    ) -> Result<&ManifestItem, ReferenceProblem> {
        if !valid_entry_path(source_path) {
            return Err(ReferenceProblem::UnsafePath);
        }
        self.resource_at(source_path)
            .ok_or(ReferenceProblem::Undeclared)?;
        let path = navigation::local_reference(source_path, href)?;
        self.resource_at(&path).ok_or(ReferenceProblem::Undeclared)
    }

    /// Get the declared member's original bytes, without following manifest fallbacks.
    /// The bytes are untrusted content and remain subject to consumer decoding and rendering policy.
    pub fn read_resource(&mut self, id: &str) -> Result<Vec<u8>, ResourceReadError> {
        let index = *self
            .by_id
            .get(id)
            .ok_or(ResourceReadError::Unavailable(ReferenceProblem::Undeclared))?;
        let resource = &self.manifest[index];
        let path = resource
            .local_path()
            .map_err(ResourceReadError::Unavailable)?;
        self.container.read(path, resource.byte_limit())
    }

    /// All declared occurrences in publisher order. Filter by linear for primary reading.
    pub fn spine(&self) -> &[SpineItem] {
        &self.spine
    }

    /// Exact bytes of this open snapshot. Callers must still authorize the
    /// publication independently and re-open the current source to check freshness.
    pub fn source_revision(&mut self) -> Result<SourceRevision> {
        self.container.source_revision()
    }

    /// Inspect a declared occurrence and the representation selected by its fallback chain.
    /// Use the index for traversal only; repeated identities cannot be resolved by index.
    pub fn spine_document(&self, index: usize) -> Result<DocumentIdentity, ReferenceProblem> {
        let item = self.spine.get(index).ok_or(ReferenceProblem::Undeclared)?;
        self.document_identity(
            DocumentOrigin::Spine {
                idref: item.idref.clone(),
            },
            item.reading_resource
                .as_deref()
                .map_err(|problem| *problem)?,
        )
    }

    /// Inspect a readable manifest document with no spine occurrence of its own.
    pub fn supplementary_document(
        &self,
        manifest_id: &str,
    ) -> Result<DocumentIdentity, ReferenceProblem> {
        if self.spine.iter().any(|item| {
            item.idref == manifest_id || item.reading_resource.as_deref().ok() == Some(manifest_id)
        }) {
            return Err(ReferenceProblem::Ambiguous);
        }
        let original = self
            .resource(manifest_id)
            .ok_or(ReferenceProblem::Undeclared)?;
        let mut remaining_bytes = MAX_READING_REFERENCE_BYTES;
        let rendition = self.reading_resource(original, &mut remaining_bytes)?;
        self.document_identity(
            DocumentOrigin::Supplementary {
                manifest_id: manifest_id.to_owned(),
            },
            rendition,
        )
    }

    fn document_identity(
        &self,
        origin: DocumentOrigin,
        resource_id: &str,
    ) -> Result<DocumentIdentity, ReferenceProblem> {
        let resource = self
            .resource(resource_id)
            .ok_or(ReferenceProblem::Undeclared)?;
        Ok(DocumentIdentity {
            package_member: self.package_path.clone(),
            origin,
            resource_id: resource_id.to_owned(),
            member: resource.local_path()?.to_owned(),
        })
    }

    /// Inspect reading order and exact source bytes before releasing this handle.
    /// Keep the returned evidence to compare with a newly opened writeback result.
    pub fn inspect_source(&mut self) -> Result<SourceInspection> {
        let revision = self.source_revision()?;
        let mut order = Sha256::new();
        let field = |hash: &mut Sha256, text: &str| {
            hash.update((text.len() as u64).to_le_bytes());
            hash.update(text);
        };
        field(&mut order, &self.package_path);
        for item in &self.spine {
            field(&mut order, &item.idref);
            order.update([u8::from(item.linear)]);
            if let Ok(id) = &item.reading_resource {
                let resource = self
                    .resource(id)
                    .context("Missing resolved reading resource")?;
                let member = resource
                    .local_path()
                    .map_err(|why| anyhow::anyhow!("{why:?}"))?;
                order.update([1]);
                field(&mut order, id);
                field(&mut order, member);
                field(&mut order, &resource.media_type);
            } else {
                order.update([0]);
            }
        }
        Ok(SourceInspection {
            revision,
            reading_order_digest: order.finalize().into(),
        })
    }

    /// Load optional publisher lists independently of opening the reading order.
    pub fn navigation(&mut self) -> Navigation {
        let nav = self
            .manifest
            .iter()
            .find(|item| item.properties.iter().any(|property| property == "nav"));
        let ncx = if let Some(id) = &self.ncx_id {
            self.resource(id)
                .filter(|entry| entry.media_type.eq_ignore_ascii_case(NCX_TYPE))
        } else {
            self.manifest
                .iter()
                .find(|item| item.media_type.eq_ignore_ascii_case(NCX_TYPE))
        };
        let nav = nav.map(|item| (item.href.clone(), item.local_path.clone()));
        let ncx = ncx.map(|item| (item.href.clone(), item.local_path.clone()));

        let mut result = Navigation::default();
        if let Some((href, path)) = nav {
            self.load_navigation(&mut result, href, path, false);
        }
        if !navigation::has_local_target(&result.contents) {
            if let Some((href, path)) = ncx {
                self.load_navigation(&mut result, href, path, true);
            } else if let Some(id) = &self.ncx_id {
                result.issues.push(NavigationIssue {
                    source: id.clone(),
                    detail: "The spine's declared NCX ID does not identify an NCX manifest item"
                        .into(),
                });
            }
        }
        if result.landmarks.is_empty() {
            match &self.guide {
                Ok(guide) => result.landmarks.clone_from(guide),
                Err(issue) => result.issues.push(issue.clone()),
            }
        }
        result
    }

    fn load_manifest(&mut self, manifest: Node<'_, '_>) -> Result<()> {
        let mut path_bytes = 0;
        for item in manifest.children().filter(|node| named(*node, OPF, "item")) {
            ensure!(
                self.manifest.len() < MAX_MANIFEST_ITEMS,
                "Too many EPUB manifest items"
            );
            let id = required_attr(item, "id")?;
            let href = required_attr(item, "href")?;
            let media_type = required_attr(item, "media-type")?;
            path_bytes += self.package_path.len() + href.len();
            ensure!(
                path_bytes <= MAX_MANIFEST_PATH_BYTES,
                "EPUB manifest path work limit reached"
            );
            let local_path = navigation::local_reference(&self.package_path, href);
            let index = self.manifest.len();
            ensure!(
                self.by_id.insert(id.to_owned(), index).is_none(),
                "Duplicate EPUB manifest ID: {id}"
            );
            if let Ok(path) = &local_path {
                ensure!(
                    self.by_path.insert(path.clone(), index).is_none(),
                    "Ambiguous EPUB manifest resource: {path}"
                );
            }
            self.manifest.push(ManifestItem {
                id: id.to_owned(),
                href: href.to_owned(),
                media_type: media_type.to_owned(),
                properties: item
                    .attribute("properties")
                    .unwrap_or("")
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect(),
                fallback: item.attribute("fallback").map(str::to_owned),
                local_path,
            });
        }
        Ok(())
    }

    fn load_spine(&mut self, spine: Node<'_, '_>) -> Result<()> {
        let mut remaining_bytes = MAX_READING_REFERENCE_BYTES;
        for item in spine.children().filter(|node| named(*node, OPF, "itemref")) {
            ensure!(
                self.spine.len() < MAX_SPINE_ITEMS,
                "Too many EPUB spine items"
            );
            let idref = required_attr(item, "idref")?;
            let resource = self
                .resource(idref)
                .with_context(|| format!("Unknown EPUB spine ID: {idref}"))?;
            let linear = match item.attribute("linear") {
                Some("no") => false,
                Some("yes") | None => true,
                Some(_) => anyhow::bail!("Invalid linear attribute on EPUB spine item: {idref}"),
            };
            let reading_resource = self
                .reading_resource(resource, &mut remaining_bytes)
                .and_then(|id| {
                    charge_reading_work(&mut remaining_bytes, id.len())?;
                    Ok(id.to_owned())
                });
            if reading_resource == Err(ReferenceProblem::WorkLimit) {
                anyhow::bail!("EPUB spine reference work limit reached");
            }
            let entry = SpineItem {
                idref: idref.to_owned(),
                linear,
                reading_resource,
            };
            self.spine.push(entry);
        }
        ensure!(
            self.spine
                .iter()
                .any(|item| item.linear && item.reading_resource.is_ok()),
            "EPUB has no usable primary reading item"
        );
        Ok(())
    }

    fn reading_resource<'a>(
        &'a self,
        mut resource: &'a ManifestItem,
        remaining_bytes: &mut usize,
    ) -> Result<&'a str, ReferenceProblem> {
        for _ in 0..MAX_FALLBACKS {
            if resource.is_reading_document() {
                let path = resource.local_path()?;
                charge_reading_work(remaining_bytes, path.len())?;
                self.container.member_availability(path, MAX_XML_BYTES)?;
                return Ok(&resource.id);
            }
            let Some(fallback) = &resource.fallback else {
                return Err(ReferenceProblem::UnsupportedMediaType);
            };
            charge_reading_work(remaining_bytes, fallback.len())?;
            resource = self
                .resource(fallback)
                .ok_or(ReferenceProblem::InvalidFallback)?;
        }
        Err(ReferenceProblem::InvalidFallback)
    }

    fn load_navigation(
        &mut self,
        result: &mut Navigation,
        href: String,
        path: Result<String, ReferenceProblem>,
        ncx: bool,
    ) {
        let attempt = (|| -> Result<Navigation> {
            let path = path
                .map_err(|problem| anyhow::anyhow!("Invalid navigation resource: {problem:?}"))?;
            let source = self.container.read_xml(&path)?;
            let mut remaining_bytes = MAX_READING_REFERENCE_BYTES;
            let availability = |target: &str| {
                let resource = self
                    .resource_at(target)
                    .ok_or(ReferenceProblem::Undeclared)?;
                self.reading_resource(resource, &mut remaining_bytes)
                    .map(|_| ())
            };
            navigation::parse(&source, &path, ncx, availability)
        })();
        match attempt {
            Ok(list) => {
                if result.contents.is_empty() {
                    result.contents = list.contents;
                } else if ncx && navigation::has_local_target(&list.contents) {
                    result.broken_preferred_contents =
                        std::mem::replace(&mut result.contents, list.contents);
                }
                if result.landmarks.is_empty() {
                    result.landmarks = list.landmarks;
                }
                if result.pages.is_empty() {
                    result.pages = list.pages;
                }
            }
            Err(error) => result.issues.push(NavigationIssue {
                source: href,
                detail: format!("{error:#}"),
            }),
        }
    }
    fn guide_availability(&self, target: &str) -> Result<(), ReferenceProblem> {
        let resource = self
            .resource_at(target)
            .ok_or(ReferenceProblem::Undeclared)?;
        self.container
            .member_availability(target, resource.byte_limit())
    }
}

/// Inspect source facts even when the publication has an unusable reading order.
pub fn inspect_metadata(path: &Path) -> Result<SourceMetadata> {
    with_package(path, |_, _, root| Ok(SourceMetadata::extract(root)))
}

/// Inspect a staged EPUB through its already authorized handle.
pub fn inspect_open_metadata(file: std::fs::File) -> Result<SourceMetadata> {
    inspect_package(Container::from_file(file)?, |_, _, root| {
        Ok(SourceMetadata::extract(root))
    })
}

/// Read the package's declared cover image through an already authorized
/// handle. `None` when the package declares no cover image. The bytes are
/// untrusted and have not been decoded.
pub fn read_open_cover(file: std::fs::File) -> Result<Option<Vec<u8>>> {
    inspect_package(
        Container::from_file(file)?,
        |mut container, package_path, root| {
            let Some(path) = cover_member(&package_path, root)? else {
                return Ok(None);
            };
            match container.read(&path, MAX_COVER_BYTES) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(ResourceReadError::Read(error)) => Err(error),
                Err(unavailable) => anyhow::bail!("{unavailable}: {path}"),
            }
        },
    )
}

/// The member declared as the cover image: an EPUB 3 `cover-image` item,
/// otherwise the item named by an EPUB 2 `cover` meta element.
fn cover_member(package_path: &str, package: Node<'_, '_>) -> Result<Option<String>> {
    let Some(manifest) = package
        .children()
        .find(|node| named(*node, OPF, "manifest"))
    else {
        return Ok(None);
    };
    let items = || manifest.children().filter(|node| named(*node, OPF, "item"));
    let cover_image = items().find(|item| {
        item.attribute("properties")
            .is_some_and(|properties| properties.split_whitespace().any(|p| p == "cover-image"))
    });
    let declared = cover_image.or_else(|| {
        let id = package
            .children()
            .filter(|node| named(*node, OPF, "metadata"))
            .flat_map(|metadata| metadata.children())
            .find(|meta| named(*meta, OPF, "meta") && meta.attribute("name") == Some("cover"))?
            .attribute("content")?
            .trim();
        items().find(|item| item.attribute("id") == Some(id))
    });
    let Some(item) = declared else {
        return Ok(None);
    };
    ensure!(
        item.attribute("media-type")
            .is_some_and(|media_type| media_type
                .trim()
                .get(..6)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("image/"))),
        "The declared EPUB cover is not an image"
    );
    let href = required_attr(item, "href")?;
    navigation::local_reference(package_path, href)
        .map(Some)
        .map_err(|problem| anyhow::anyhow!("Invalid EPUB cover reference: {problem:?}"))
}

fn with_package<T>(
    path: &Path,
    inspect: impl FnOnce(Container, String, Node<'_, '_>) -> Result<T>,
) -> Result<T> {
    inspect_package(Container::open(path)?, inspect)
}

fn inspect_package<T>(
    mut container: Container,
    inspect: impl FnOnce(Container, String, Node<'_, '_>) -> Result<T>,
) -> Result<T> {
    let package_path = package_path(&container.container_xml()?)?;
    let source = container.read_xml(&package_path)?;
    let document = parse_xml(&source).context("Malformed EPUB package XML")?;
    let root = document.root_element();
    ensure!(named(root, OPF, "package"), "Missing EPUB package element");
    inspect(container, package_path, root)
}

fn charge_reading_work(remaining_bytes: &mut usize, bytes: usize) -> Result<(), ReferenceProblem> {
    *remaining_bytes = remaining_bytes
        .checked_sub(bytes)
        .ok_or(ReferenceProblem::WorkLimit)?;
    Ok(())
}

fn package_path(source: &str) -> Result<String> {
    let document = parse_xml(source).context("Malformed EPUB container XML")?;
    let root = document.root_element();
    ensure!(
        named(root, OCF, "container"),
        "Missing EPUB container element"
    );
    let rootfiles = required_child(root, OCF, "rootfiles")?;
    let rootfile = rootfiles
        .children()
        .find(|node| {
            named(*node, OCF, "rootfile")
                && node.attribute("media-type").is_none_or(|media_type| {
                    media_type.eq_ignore_ascii_case("application/oebps-package+xml")
                })
        })
        .context("Missing EPUB package rootfile")?;
    let path = required_attr(rootfile, "full-path")?;
    ensure!(valid_entry_path(path), "Unsafe EPUB package path: {path}");
    Ok(path.to_owned())
}

pub(crate) fn named(node: Node<'_, '_>, namespace: &str, name: &str) -> bool {
    node.is_element()
        && node.tag_name().name() == name
        && node
            .tag_name()
            .namespace()
            .is_none_or(|uri| uri == namespace)
}

fn required_child<'a, 'input>(
    parent: Node<'a, 'input>,
    namespace: &str,
    name: &str,
) -> Result<Node<'a, 'input>> {
    let mut matching = parent
        .children()
        .filter(|node| named(*node, namespace, name));
    let child = matching
        .next()
        .with_context(|| format!("Missing EPUB {name} element"))?;
    ensure!(matching.next().is_none(), "Duplicate EPUB {name} element");
    Ok(child)
}

fn required_attr<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Result<&'a str> {
    node.attribute(name)
        .filter(|value| !value.trim().is_empty())
        .with_context(|| {
            format!(
                "Missing EPUB {name} attribute on {}",
                node.tag_name().name()
            )
        })
}
