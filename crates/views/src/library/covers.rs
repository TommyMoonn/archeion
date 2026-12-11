//! The covers the Books collection shows (LIB-004, STATE-028, QLT-013).
//!
//! Covers are supplementary: a book shows a static placeholder in its
//! reserved bounds until its cover arrives, and the artwork fallback when it
//! has none. Only the books the collection draws ask for a cover, and one
//! worker reads them off the UI thread in the order they were drawn, so a
//! fast scroll leaves no queue of covers nobody sees. A bounded number of covers
//! stays decoded; the rest are released from the window's atlas and read
//! again from the archive's cover cache when they return.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use domain::{
    book_catalog::{BookCatalog, BookId},
    book_covers::Cover,
    book_query::{IndexedBook, Presence, SourceFile},
};
use gpui::RenderImage;

/// Covers kept decoded whatever the collection draws, so a short scroll back
/// finds them.
const MIN_RESIDENT: usize = 96;

/// One revision of one book's file, which a cover belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct CoverKey {
    book: BookId,
    path: PathBuf,
    source: SourceFile,
}

impl CoverKey {
    /// The cover a book can show: only a readable book that is present.
    pub(super) fn of(book: &IndexedBook) -> Option<Self> {
        (book.presence == Presence::Available).then_some(())?;
        Some(Self {
            book: book.id.clone(),
            path: book.path.clone(),
            source: book.source?,
        })
    }
}

/// What a book shows in its cover bounds.
#[derive(Clone)]
pub(super) enum Shown {
    /// The cover has not arrived: a static placeholder.
    Pending,
    Image(Arc<RenderImage>),
    /// The book has no usable cover: the artwork fallback.
    Fallback,
}

enum Entry {
    Loading,
    Image(Arc<RenderImage>),
    Fallback,
}

struct Slot {
    entry: Entry,
    /// The last frame that drew the cover.
    used: u64,
}

/// The covers of the presented archive's books.
#[derive(Default)]
pub(super) struct Covers {
    /// The archive folder the covers come from.
    root: Option<PathBuf>,
    /// Changes with the archive, so a cover read for another one is dropped.
    generation: u64,
    slots: HashMap<CoverKey, Slot>,
    /// Covers the last frame drew without a result, in drawn order.
    wanted: Vec<CoverKey>,
    /// Whether the worker is reading covers.
    reading: bool,
    frame: u64,
    drawn: usize,
}

/// A cover request the worker reads.
pub(super) struct Request {
    generation: u64,
    root: PathBuf,
    key: CoverKey,
}

pub(super) struct Loaded {
    generation: u64,
    key: CoverKey,
    image: Option<Arc<RenderImage>>,
}

impl Covers {
    /// Starts a frame of the archive at `root`: the covers it draws are
    /// recorded as they are shown. Returns the covers of another archive,
    /// which the caller releases from the window.
    pub(super) fn begin_frame(&mut self, root: Option<&Path>) -> Vec<Arc<RenderImage>> {
        let mut released = Vec::new();
        if self.root.as_deref() != root {
            released.extend(self.slots.drain().filter_map(|(_, slot)| match slot.entry {
                Entry::Image(image) => Some(image),
                Entry::Loading | Entry::Fallback => None,
            }));
            self.root = root.map(Path::to_path_buf);
            self.generation += 1;
        }
        self.frame += 1;
        self.drawn = 0;
        self.wanted.clear();
        released
    }

    /// What `book` shows in its cover bounds this frame.
    pub(super) fn show(&mut self, book: &IndexedBook) -> Shown {
        let Some(key) = CoverKey::of(book) else {
            return Shown::Fallback;
        };
        self.drawn += 1;
        match self.slots.get_mut(&key) {
            Some(slot) => {
                slot.used = self.frame;
                match &slot.entry {
                    Entry::Loading => Shown::Pending,
                    Entry::Image(image) => Shown::Image(Arc::clone(image)),
                    Entry::Fallback => Shown::Fallback,
                }
            }
            None => {
                self.wanted.push(key);
                Shown::Pending
            }
        }
    }

    /// Ends a frame: forgets the covers furthest from use beyond twice what
    /// the frame drew, returning those to release from the window.
    pub(super) fn end_frame(&mut self) -> Vec<Arc<RenderImage>> {
        let mut released = Vec::new();
        let keep = MIN_RESIDENT.max(self.drawn * 2);
        if self.slots.len() > keep {
            let mut idle: Vec<_> = self
                .slots
                .iter()
                .filter(|(_, slot)| slot.used < self.frame && !matches!(slot.entry, Entry::Loading))
                .map(|(key, slot)| (slot.used, key.clone()))
                .collect();
            idle.sort_unstable_by_key(|(used, _)| *used);
            let excess = self.slots.len() - keep;
            for (_, key) in idle.into_iter().take(excess) {
                if let Some(Slot {
                    entry: Entry::Image(image),
                    ..
                }) = self.slots.remove(&key)
                {
                    released.push(image);
                }
            }
        }
        released
    }

    /// Whether the last frame wants covers and no worker is reading.
    pub(super) fn idle_with_work(&self) -> bool {
        !self.reading && !self.wanted.is_empty() && self.root.is_some()
    }

    /// The next cover to read, in drawn order, or `None` when the
    /// last frame wants no more and the worker stops.
    pub(super) fn next(&mut self) -> Option<Request> {
        let Some(root) = self.root.clone() else {
            self.wanted.clear();
            self.reading = false;
            return None;
        };
        while !self.wanted.is_empty() {
            let key = self.wanted.remove(0);
            if self.slots.contains_key(&key) {
                continue;
            }
            self.slots.insert(
                key.clone(),
                Slot {
                    entry: Entry::Loading,
                    used: self.frame,
                },
            );
            self.reading = true;
            return Some(Request {
                generation: self.generation,
                root: root.clone(),
                key,
            });
        }
        self.reading = false;
        None
    }

    /// Records a cover the worker read, unless its archive was retired.
    pub(super) fn finish(&mut self, loaded: Loaded) {
        if loaded.generation != self.generation {
            return;
        }
        if let Some(slot) = self.slots.get_mut(&loaded.key) {
            slot.entry = loaded.image.map_or(Entry::Fallback, Entry::Image);
        }
    }

    /// The number of covers held decoded, for measurement.
    #[cfg(all(test, windows))]
    pub(super) fn resident(&self) -> usize {
        self.slots
            .values()
            .filter(|slot| matches!(slot.entry, Entry::Image(_)))
            .count()
    }
}

/// An open catalog and the archive folder it belongs to.
pub(super) type OpenCatalog = Option<(PathBuf, BookCatalog)>;

/// Reads and decodes the cover `request` names, reusing `catalog` when it
/// belongs to the same archive. Run it off the UI thread. A cover that
/// cannot be read shows the fallback.
pub(super) fn read(request: Request, catalog: OpenCatalog) -> (OpenCatalog, Loaded) {
    let Request {
        generation,
        root,
        key,
    } = request;
    let reused = catalog
        .filter(|(open, _)| *open == root)
        .map(|(_, catalog)| catalog);
    let catalog = match reused.map_or_else(|| BookCatalog::open(&root), Ok) {
        Ok(catalog) => catalog,
        Err(error) => {
            eprintln!("Could not open the archive's covers: {error}");
            let loaded = Loaded {
                generation,
                key,
                image: None,
            };
            return (None, loaded);
        }
    };
    let image = match catalog.cover(&key.book, &key.path) {
        Ok(result) => {
            if let Some(warning) = result.cache_warning {
                eprintln!("Could not cache a cover: {warning}");
            }
            match result.cover {
                Cover::Image(png) => ui::png_image(&png).map(Arc::new),
                Cover::None | Cover::Unusable => None,
            }
        }
        Err(error) => {
            eprintln!(
                "Could not read the cover of {}: {error}",
                key.path.display()
            );
            None
        }
    };
    let loaded = Loaded {
        generation,
        key,
        image,
    };
    (Some((root, catalog)), loaded)
}

#[cfg(all(test, windows))]
mod tests;
