use anyhow::{Result, ensure};
use percent_encoding::percent_decode_str;
use roxmltree::Node;

use crate::{
    container::{resolve, valid_escapes},
    package::named,
    parse_xml,
};

const XHTML: &str = "http://www.w3.org/1999/xhtml";
const EPUB: &str = "http://www.idpf.org/2007/ops";
const NCX: &str = "http://www.daisy.org/z3986/2005/ncx/";
const MAX_NAV_ITEMS: usize = 16_384;
const MAX_RESOLVED_PATH_BYTES: usize = 16 * 1024 * 1024;
const MAX_LABEL_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferenceProblem {
    UnsafePath,
    UnsupportedScheme,
    Undeclared,
    Ambiguous,
    Missing,
    InvalidFragment,
    UnsupportedMediaType,
    UnsupportedCompression,
    Encrypted,
    ObfuscatedFont,
    ResourceTooLarge,
    WorkLimit,
    InvalidFallback,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavigationTarget {
    Group,
    Local {
        path: String,
        fragment: Option<String>,
    },
    Broken {
        href: String,
        problem: ReferenceProblem,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavigationEntry {
    pub label: String,
    pub depth: usize,
    pub target: NavigationTarget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavigationIssue {
    pub source: String,
    pub detail: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Navigation {
    pub contents: Vec<NavigationEntry>,
    pub landmarks: Vec<NavigationEntry>,
    pub pages: Vec<NavigationEntry>,
    /// Preferred document entries retained when its entire Contents list is unusable.
    pub broken_preferred_contents: Vec<NavigationEntry>,
    pub issues: Vec<NavigationIssue>,
}

pub(crate) fn has_local_target(entries: &[NavigationEntry]) -> bool {
    entries
        .iter()
        .any(|entry| matches!(entry.target, NavigationTarget::Local { .. }))
}

pub(crate) fn local_reference(base: &str, href: &str) -> Result<String, ReferenceProblem> {
    if href.starts_with("//") || has_scheme(href) {
        return Err(ReferenceProblem::UnsupportedScheme);
    }
    let path = resolve(base, href).ok_or(ReferenceProblem::UnsafePath)?;
    if path == "mimetype" || path.starts_with("META-INF/") {
        return Err(ReferenceProblem::UnsafePath);
    }
    Ok(path)
}

fn has_scheme(href: &str) -> bool {
    href.split_once(':').is_some_and(|(prefix, _)| {
        let mut chars = prefix.bytes();
        chars.next().is_some_and(|ch| ch.is_ascii_alphabetic())
            && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'+' | b'-' | b'.'))
    })
}

pub(crate) fn parse(
    source: &str,
    source_path: &str,
    ncx: bool,
    availability: impl FnMut(&str) -> Result<(), ReferenceProblem>,
) -> Result<Navigation> {
    let doc = parse_xml(source)?;
    let root = doc.root_element();
    let mut lists = Navigation::default();
    let mut targets = Targets {
        source_path,
        availability,
        items: 0,
        path_bytes: 0,
        label_bytes: 0,
    };
    if ncx {
        ensure!(named(root, NCX, "ncx"), "Missing EPUB NCX root");
        for list in root.children().filter(Node::is_element) {
            if named(list, NCX, "navMap") {
                ncx_list(list, "navPoint", 0, &mut lists.contents, &mut targets)?;
            } else if named(list, NCX, "pageList") {
                ncx_list(list, "pageTarget", 0, &mut lists.pages, &mut targets)?;
            }
        }
    } else {
        ensure!(
            named(root, XHTML, "html"),
            "Missing EPUB navigation HTML root"
        );
        for nav in root.descendants().filter(|node| named(*node, XHTML, "nav")) {
            let types = nav.attribute((EPUB, "type")).unwrap_or("");
            let role = nav.attribute("role").unwrap_or("");
            let list = if has_token(types, "toc") || has_token(role, "doc-toc") {
                &mut lists.contents
            } else if has_token(types, "landmarks") {
                &mut lists.landmarks
            } else if has_token(types, "page-list") || has_token(role, "doc-pagelist") {
                &mut lists.pages
            } else {
                continue;
            };
            for ol in nav.children().filter(|node| named(*node, XHTML, "ol")) {
                html_list(ol, 0, list, &mut targets)?;
            }
        }
    }
    ensure!(
        targets.items > 0,
        "No recognizable entries in EPUB navigation"
    );
    Ok(lists)
}

pub(crate) fn guide(
    source: Node<'_, '_>,
    source_path: &str,
    opf_namespace: &str,
    availability: impl Fn(&str) -> Result<(), ReferenceProblem>,
) -> Result<Vec<NavigationEntry>> {
    let mut targets = Targets {
        source_path,
        availability,
        items: 0,
        path_bytes: 0,
        label_bytes: 0,
    };
    let mut entries = Vec::new();
    for reference in source
        .children()
        .filter(|node| named(*node, opf_namespace, "reference"))
    {
        if let Some(label) = reference
            .attribute("title")
            .or_else(|| reference.attribute("type"))
        {
            targets.push_label(&mut entries, label, reference.attribute("href"), 0)?;
        }
    }
    Ok(entries)
}

fn has_token(value: &str, candidate: &str) -> bool {
    value.split_whitespace().any(|token| token == candidate)
}

fn html_list(
    list: Node<'_, '_>,
    depth: usize,
    entries: &mut Vec<NavigationEntry>,
    targets: &mut Targets<'_, impl FnMut(&str) -> Result<(), ReferenceProblem>>,
) -> Result<()> {
    for item in list.children().filter(|node| named(*node, XHTML, "li")) {
        let label = item
            .children()
            .find(|node| named(*node, XHTML, "a") || named(*node, XHTML, "span"));
        let mut child_depth = depth;
        if let Some(label) = label
            && targets.push(entries, label, label.attribute("href"), depth)?
        {
            child_depth += 1;
        }
        for nested in item.children().filter(|node| named(*node, XHTML, "ol")) {
            html_list(nested, child_depth, entries, targets)?;
        }
    }
    Ok(())
}

fn ncx_list(
    list: Node<'_, '_>,
    item_name: &str,
    depth: usize,
    entries: &mut Vec<NavigationEntry>,
    targets: &mut Targets<'_, impl FnMut(&str) -> Result<(), ReferenceProblem>>,
) -> Result<()> {
    for item in list.children().filter(|node| named(*node, NCX, item_name)) {
        let label = item
            .children()
            .find(|node| named(*node, NCX, "navLabel"))
            .and_then(|label| label.children().find(|node| named(*node, NCX, "text")));
        let href = item
            .children()
            .find(|node| named(*node, NCX, "content"))
            .and_then(|content| content.attribute("src"));
        let mut child_depth = depth;
        if let Some(label) = label
            && targets.push(entries, label, href, depth)?
        {
            child_depth += 1;
        }
        ncx_list(item, item_name, child_depth, entries, targets)?;
    }
    Ok(())
}

struct Targets<'a, F> {
    source_path: &'a str,
    availability: F,
    items: usize,
    path_bytes: usize,
    label_bytes: usize,
}

impl<F: FnMut(&str) -> Result<(), ReferenceProblem>> Targets<'_, F> {
    fn push(
        &mut self,
        entries: &mut Vec<NavigationEntry>,
        label: Node<'_, '_>,
        href: Option<&str>,
        depth: usize,
    ) -> Result<bool> {
        let mut text = String::new();
        self.collect_label(label, &mut text)?;
        self.push_label(entries, &text, href, depth)
    }

    fn collect_label(&self, node: Node<'_, '_>, text: &mut String) -> Result<bool> {
        let part = if node.is_text() {
            node.text()
        } else if node.is_element() {
            let mut has_text = false;
            for child in node.children() {
                has_text |= self.collect_label(child, text)?;
            }
            if has_text {
                return Ok(true);
            }
            node.attribute("alt")
                .filter(|alt| !alt.trim().is_empty())
                .or_else(|| node.attribute("title"))
        } else {
            None
        };
        if let Some(part) = part {
            ensure!(
                self.label_bytes + text.len() + part.len() <= MAX_LABEL_BYTES,
                "EPUB navigation label work limit reached"
            );
            text.push_str(part);
            return Ok(!part.trim().is_empty());
        }
        Ok(false)
    }

    fn push_label(
        &mut self,
        entries: &mut Vec<NavigationEntry>,
        label: &str,
        href: Option<&str>,
        depth: usize,
    ) -> Result<bool> {
        self.label_bytes += label.len();
        ensure!(
            self.label_bytes <= MAX_LABEL_BYTES,
            "EPUB navigation label work limit reached"
        );
        let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
        if label.is_empty() {
            return Ok(false);
        }
        ensure!(
            self.items < MAX_NAV_ITEMS,
            "EPUB navigation entry limit reached"
        );
        self.items += 1;
        let target = match href {
            None => NavigationTarget::Group,
            Some(href) => {
                self.path_bytes += self.source_path.len() + href.len();
                ensure!(
                    self.path_bytes <= MAX_RESOLVED_PATH_BYTES,
                    "EPUB navigation path work limit reached"
                );
                self.target(href)
                    .unwrap_or_else(|problem| NavigationTarget::Broken {
                        href: href.to_owned(),
                        problem,
                    })
            }
        };
        entries.push(NavigationEntry {
            label,
            depth,
            target,
        });
        Ok(true)
    }

    fn target(&mut self, href: &str) -> Result<NavigationTarget, ReferenceProblem> {
        let path = local_reference(self.source_path, href)?;
        let fragment = href
            .split_once('#')
            .map(|(_, fragment)| fragment)
            .filter(|fragment| !fragment.is_empty())
            .map(fragment)
            .transpose()?;
        (self.availability)(&path)?;
        Ok(NavigationTarget::Local { path, fragment })
    }
}

fn fragment(value: &str) -> Result<String, ReferenceProblem> {
    if !valid_escapes(value, false) {
        return Err(ReferenceProblem::InvalidFragment);
    }
    let decoded = percent_decode_str(value)
        .decode_utf8()
        .map_err(|_| ReferenceProblem::InvalidFragment)?;
    if decoded.chars().any(char::is_control) {
        return Err(ReferenceProblem::InvalidFragment);
    }
    Ok(decoded.into_owned())
}
