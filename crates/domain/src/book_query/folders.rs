//! Folder overview derived solely from the accepted archive snapshot.
use std::{
    cmp::Reverse,
    collections::HashMap,
    path::{Path, PathBuf},
};

use crate::{book_catalog::Reconciliation, preferences::FolderSort};

use super::text::{Folded, sort_key};

#[derive(Debug)]
pub struct FolderEntry {
    pub path: PathBuf,
    pub name: String,
    pub display_path: String,
    pub book_count: usize,
    pub complete: bool,
    search: Folded,
    name_key: Box<[u8]>,
    path_key: Box<[u8]>,
}

#[derive(Debug)]
pub struct FolderIndex {
    entries: Vec<FolderEntry>,
    by_name: Vec<usize>,
    by_path: Vec<usize>,
    by_count: Vec<usize>,
    children: HashMap<PathBuf, [Vec<usize>; 3]>,
}

impl FolderIndex {
    pub fn of_snapshot(snapshot: &Reconciliation) -> Self {
        let mut counts = HashMap::new();
        // Count direct members, as in the legacy folder overview. Missing
        // records remain members when their containing folder still exists.
        for path in snapshot
            .scan
            .books
            .iter()
            .map(|book| &book.path)
            .chain(snapshot.absent.iter().map(|book| &book.path))
        {
            if let Some(parent) = path.parent() {
                *counts.entry(parent).or_insert(0usize) += 1;
            }
        }
        let entries: Vec<_> = snapshot
            .scan
            .folders
            .iter()
            .map(|path| {
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                let display_path = path.to_string_lossy().replace('\\', "/");
                FolderEntry {
                    search: Folded::new(&display_path),
                    name_key: sort_key(&name),
                    path_key: sort_key(&display_path),
                    book_count: counts.get(path.as_path()).copied().unwrap_or_default(),
                    complete: snapshot.scan.examined(path),
                    path: path.clone(),
                    name,
                    display_path,
                }
            })
            .collect();
        let mut by_name: Vec<_> = (0..entries.len()).collect();
        let mut by_path = by_name.clone();
        let mut by_count = by_name.clone();
        let stable = |left: usize, right: usize| {
            entries[left]
                .path_key
                .cmp(&entries[right].path_key)
                .then_with(|| entries[left].path.cmp(&entries[right].path))
        };
        by_name.sort_by(|&left, &right| {
            entries[left]
                .name_key
                .cmp(&entries[right].name_key)
                .then_with(|| stable(left, right))
        });
        by_path.sort_by(|&left, &right| stable(left, right));
        by_count.sort_by(|&left, &right| {
            Reverse(entries[left].book_count)
                .cmp(&Reverse(entries[right].book_count))
                .then_with(|| stable(left, right))
        });
        let mut children: HashMap<PathBuf, [Vec<usize>; 3]> = HashMap::new();
        for (sort, order) in [&by_name, &by_path, &by_count].into_iter().enumerate() {
            for &at in order {
                if let Some(parent) = entries[at].path.parent() {
                    children.entry(parent.to_path_buf()).or_default()[sort].push(at);
                }
            }
        }
        Self {
            entries,
            by_name,
            by_path,
            by_count,
            children,
        }
    }

    pub fn entries(&self) -> &[FolderEntry] {
        &self.entries
    }

    /// Direct children in the same persisted order as the overview.
    pub fn children(&self, parent: &Path, sort: FolderSort) -> &[usize] {
        let order = match sort {
            FolderSort::Name => 0,
            FolderSort::Path => 1,
            FolderSort::MostBooks => 2,
        };
        self.children
            .get(parent)
            .map_or(&[], |children| children[order].as_slice())
    }

    pub fn query(&self, text: &str, sort: FolderSort) -> Vec<usize> {
        let order = match sort {
            FolderSort::Name => &self.by_name,
            FolderSort::Path => &self.by_path,
            FolderSort::MostBooks => &self.by_count,
        };
        self.matching(order, text)
    }

    /// Search only the immediate children, never descendants or other folders.
    pub fn query_children(&self, parent: &Path, text: &str, sort: FolderSort) -> Vec<usize> {
        self.matching(self.children(parent, sort), text)
    }

    fn matching(&self, order: &[usize], text: &str) -> Vec<usize> {
        let query = Folded::new(text);
        order
            .iter()
            .copied()
            .filter(|&at| {
                let field = &self.entries[at].search;
                query.is_empty()
                    || field.compact.contains(&query.compact)
                    || query.tokens().all(|token| field.compact.contains(token))
            })
            .collect()
    }
}
