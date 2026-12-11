use std::collections::{HashMap, HashSet};

use roxmltree::Node;
use serde::{Deserialize, Serialize};

use crate::package::{OPF, named};

const DC: &str = "http://purl.org/dc/elements/1.1/";
const MARC: &str = "http://id.loc.gov/vocabulary/";

/// The version of what package inspection extracts: these facts and the
/// choice of cover image. Change it whenever either changes, so that results
/// cached from an earlier version are extracted again.
pub const INSPECTION_VERSION: u32 = 1;

/// Facts extracted from the package. Missing fields remain absent.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SourceMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The first designated author, or the first creator with no declared role.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// The package's preferred identifier, or the first supplied identifier if no preference is declared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identifier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subjects: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl SourceMetadata {
    pub(crate) fn extract(package: Node<'_, '_>) -> Self {
        let mut facts = Self::default();
        let mut sections = package
            .children()
            .filter(|node| named(*node, OPF, "metadata"));
        let Some(metadata) = sections.next() else {
            return facts;
        };
        if sections.next().is_some() {
            return facts;
        }

        let preferred_id = package.attribute("unique-identifier");
        if let Some(id) = preferred_id {
            let mut matches = package
                .descendants()
                .filter(|node| node.attribute("id") == Some(id));
            if let Some(target) = matches.next()
                && matches.next().is_none()
                && target.parent() == Some(metadata)
                && target.has_tag_name((DC, "identifier"))
            {
                facts.identifier = text(target);
            }
        }
        let prefixes = package_prefixes(package);
        let refinements = refinements(metadata, &prefixes);
        let mut subjects = HashSet::new();
        let mut unqualified_creator = None;
        for field in metadata
            .children()
            .filter(|node| node.tag_name().namespace() == Some(DC) && node.is_element())
        {
            let slot = match field.tag_name().name() {
                "title" => &mut facts.title,
                "creator" => {
                    let author_role = field
                        .attribute("id")
                        .and_then(|id| refinements.by_id.get(id))
                        .and_then(|values| values.author_role)
                        .or_else(|| {
                            field
                                .attribute((OPF, "role"))
                                .map(|role| role.trim() == "aut")
                        });
                    match author_role {
                        Some(true) => &mut facts.author,
                        None => &mut unqualified_creator,
                        Some(false) => continue,
                    }
                }
                "identifier" if preferred_id.is_none() => &mut facts.identifier,
                "language" => &mut facts.language,
                "publisher" => &mut facts.publisher,
                "date" => &mut facts.date,
                "description" => &mut facts.description,
                "subject" => {
                    if let Some(subject) = text(field)
                        && subjects.insert(subject.clone())
                    {
                        facts.subjects.push(subject);
                    }
                    continue;
                }
                _ => continue,
            };
            if slot.is_none() {
                *slot = text(field);
            }
        }
        facts.author = facts.author.or(unqualified_creator);
        if let Some((name, volume)) = series(metadata, &refinements.by_id) {
            facts.series = Some(name);
            facts.volume = volume;
        } else {
            facts.series = refinements.calibre_series;
            facts.volume = refinements.calibre_volume;
        }
        facts
    }
}

#[derive(Default)]
struct Refinements {
    author_role: Option<bool>,
    collection_type: Option<String>,
    position: Option<String>,
}

#[derive(Default)]
struct MetadataRefinements<'a> {
    by_id: HashMap<&'a str, Refinements>,
    calibre_series: Option<String>,
    calibre_volume: Option<String>,
}

fn package_prefixes<'a>(package: Node<'a, '_>) -> HashMap<&'a str, &'a str> {
    let mut prefixes = HashMap::new();
    let mut tokens = package
        .attribute("prefix")
        .unwrap_or("")
        .split_ascii_whitespace();
    while let (Some(label), Some(iri)) = (tokens.next(), tokens.next()) {
        if let Some(prefix) = label.strip_suffix(':') {
            prefixes.insert(prefix, iri);
        }
    }
    prefixes
}

fn is_marc_relators(scheme: Option<&str>, prefixes: &HashMap<&str, &str>) -> bool {
    let Some(scheme) = scheme else {
        return true;
    };
    let Some((prefix, "relators")) = scheme.split_once(':') else {
        return false;
    };
    prefixes
        .get(prefix)
        .map_or(prefix == "marc", |iri| *iri == MARC)
}

fn refinements<'a>(
    metadata: Node<'a, '_>,
    prefixes: &HashMap<&str, &str>,
) -> MetadataRefinements<'a> {
    let mut refinements = MetadataRefinements::default();
    for entry in metadata.children().filter(|node| named(*node, OPF, "meta")) {
        if let Some(id) = entry
            .attribute("refines")
            .and_then(|target| target.strip_prefix('#'))
        {
            let slot = match entry.attribute("property") {
                Some("role") => {
                    let role = &mut refinements.by_id.entry(id).or_default().author_role;
                    let is_author = is_marc_relators(entry.attribute("scheme"), prefixes)
                        && text(entry).as_deref() == Some("aut");
                    *role = Some(is_author || role.unwrap_or(false));
                    continue;
                }
                Some("collection-type") if entry.attribute("scheme").is_none() => {
                    &mut refinements.by_id.entry(id).or_default().collection_type
                }
                Some("group-position") => &mut refinements.by_id.entry(id).or_default().position,
                _ => continue,
            };
            if slot.is_none() {
                *slot = text(entry);
            }
        } else if entry.attribute("refines").is_none() {
            let slot = match entry.attribute("name") {
                Some("calibre:series") => &mut refinements.calibre_series,
                Some("calibre:series_index") => &mut refinements.calibre_volume,
                _ => continue,
            };
            if slot.is_none() {
                *slot = entry.attribute("content").and_then(normalize);
            }
        }
    }
    refinements
}

fn series(
    metadata: Node<'_, '_>,
    refinements: &HashMap<&str, Refinements>,
) -> Option<(String, Option<String>)> {
    for entry in metadata.children().filter(|entry| {
        named(*entry, OPF, "meta")
            && entry.attribute("property") == Some("belongs-to-collection")
            && entry.attribute("refines").is_none()
    }) {
        if let Some(related) = entry.attribute("id").and_then(|id| refinements.get(id))
            && related.collection_type.as_deref() == Some("series")
            && let Some(name) = text(entry)
        {
            return Some((name, related.position.clone()));
        }
    }
    None
}

fn text(node: Node<'_, '_>) -> Option<String> {
    let text: String = node
        .descendants()
        .filter(Node::is_text)
        .filter_map(|part| part.text())
        .collect();
    normalize(&text)
}

fn normalize(value: &str) -> Option<String> {
    let mut words = value.split_whitespace();
    let mut normalized = words.next()?.to_owned();
    for word in words {
        normalized.push(' ');
        normalized.push_str(word);
    }
    Some(normalized)
}
