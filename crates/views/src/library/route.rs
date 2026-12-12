//! Library navigation: the destination shown and where each destination of
//! each archive was left (ST-005, LIB-003, INT-008).
//!
//! The view keeps the current destination's place in its own fields while
//! it is shown. The route keeps every other place: the other destinations of
//! the presented archive, and the archives presented earlier in this window.
//! Places are kept per folder and apply only to the archive identity that
//! left them, so one archive's search or position never applies to another
//! (ST-002). Selection is not part of a
//! place: a destination or archive change clears it (LIB-018).

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use super::Collection;
use domain::{archive_registry::ArchiveId, book_catalog::BookId};
use gpui::Pixels;

/// Where a collection was scrolled: the first book in view with the share
/// of its height already scrolled past, or a page offset when no book was at
/// the top, such as in the header or Continue Reading.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Position {
    pub offset: Pixels,
    pub first: Option<(BookId, f32)>,
    pub folder: Option<(PathBuf, f32)>,
    pub series: Option<(String, f32)>,
}

/// The places of the destinations not shown.
#[derive(Debug, Default)]
struct Places {
    library: Position,
    favorites: Position,
    folders: Position,
    series: Position,
    series_detail: Position,
}

impl Places {
    fn take(&mut self, destination: Collection) -> Position {
        std::mem::take(match destination {
            Collection::Library => &mut self.library,
            Collection::Favorites => &mut self.favorites,
            Collection::Folders => &mut self.folders,
            Collection::Series => &mut self.series,
            Collection::SeriesDetail => &mut self.series_detail,
        })
    }

    fn put(&mut self, destination: Collection, place: Position) {
        *match destination {
            Collection::Library => &mut self.library,
            Collection::Favorites => &mut self.favorites,
            Collection::Folders => &mut self.folders,
            Collection::Series => &mut self.series,
            Collection::SeriesDetail => &mut self.series_detail,
        } = place;
    }
}

/// How an archive's Library was left.
#[derive(Debug, Default)]
struct Origin {
    destination: Collection,
    search: String,
    folder_search: String,
    series_search: String,
    series_detail_search: String,
    series_selected: Option<(String, String)>,
    folders: super::tree::Navigation,
    places: Places,
}

/// The presented archive as it is left, or as it is entered: its
/// destination, the Books search that Library and Favorites share (LIB-006)
/// and the destination's position.
#[derive(Debug, Default)]
pub(super) struct Visit {
    pub destination: Collection,
    pub search: String,
    pub folder_search: String,
    pub series_search: String,
    pub series_detail_search: String,
    pub series_selected: Option<(String, String)>,
    pub folders: super::tree::Navigation,
    pub position: Position,
}

#[derive(Default)]
pub(super) struct Route {
    /// The presented archive's places for the destinations not shown.
    places: Places,
    /// Archives presented earlier in this window, by the folder they were
    /// presented at, with their identity. One small entry, holding no
    /// snapshot or result, per folder and identity the window has shown: an
    /// archive forgotten and registered again at its folder has a new
    /// identity and replaces its old entry, and an archive entered at
    /// another folder drops the one it left.
    departed: HashMap<PathBuf, (ArchiveId, Origin)>,
}

impl Route {
    /// Leaves `from` at `place` and returns where `to` was left.
    pub fn navigate(&mut self, from: Collection, place: Position, to: Collection) -> Position {
        self.places.put(from, place);
        self.places.take(to)
    }

    /// Leaves the presented archive, if any, and enters `next` where it was
    /// last left at the same folder. An archive found at another folder is
    /// another collection and starts afresh at Library.
    pub fn switch(
        &mut self,
        departing: Option<(ArchiveId, PathBuf, Visit)>,
        next: Option<(ArchiveId, &Path)>,
    ) -> Visit {
        let mut places = std::mem::take(&mut self.places);
        if let Some((id, root, visit)) = departing {
            places.put(visit.destination, visit.position);
            let origin = Origin {
                destination: visit.destination,
                search: visit.search,
                folder_search: visit.folder_search,
                series_search: visit.series_search,
                series_detail_search: visit.series_detail_search,
                series_selected: visit.series_selected,
                folders: visit.folders,
                places,
            };
            self.departed.insert(root, (id, origin));
        }
        let Origin {
            destination,
            search,
            folder_search,
            series_search,
            series_detail_search,
            series_selected,
            folders,
            mut places,
        } = next
            .and_then(|(id, root)| {
                let origin = self.departed.remove(root).filter(|(left, _)| *left == id);
                // The archive's origin at another folder is another
                // collection's and never applies again.
                self.departed.retain(|_, (left, _)| *left != id);
                origin
            })
            .map(|(_, origin)| origin)
            .unwrap_or_default();
        let position = places.take(destination);
        self.places = places;
        Visit {
            destination,
            search,
            folder_search,
            series_search,
            series_detail_search,
            series_selected,
            folders,
            position,
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use domain::{archive_registry::ArchiveRegistry, preferences::Installation};
    use gpui::px;

    use super::*;

    fn id(value: &str) -> BookId {
        BookId::try_from(format!("book-{value:0>32}")).unwrap()
    }

    /// Registers `N` disposable archives and returns their identities.
    fn archives<const N: usize>(root: &Path) -> [ArchiveId; N] {
        let registry = ArchiveRegistry::open(root, Installation::Development).unwrap();
        std::array::from_fn(|at| {
            let folder = root.join(format!("archive-{at}"));
            std::fs::create_dir_all(&folder).unwrap();
            registry.register(&folder).unwrap().id
        })
    }

    fn visit(destination: Collection, search: impl Into<String>, position: Position) -> Visit {
        Visit {
            destination,
            search: search.into(),
            folder_search: String::new(),
            series_search: String::new(),
            series_detail_search: String::new(),
            series_selected: None,
            folders: Default::default(),
            position,
        }
    }

    fn place(first: &str, offset: f32) -> Position {
        Position {
            offset: px(offset),
            first: Some((id(first), 0.25)),
            folder: None,
            series: None,
        }
    }

    /// Each destination returns to where it was left, and a destination
    /// never visited starts at its top (ST-005).
    #[test]
    fn destinations_keep_their_own_places() {
        let mut route = Route::default();
        let favorites =
            route.navigate(Collection::Library, place("a", 300.), Collection::Favorites);
        assert_eq!(favorites, Position::default());
        let library = route.navigate(Collection::Favorites, place("b", 90.), Collection::Library);
        assert_eq!(library, place("a", 300.));
        let favorites = route.navigate(Collection::Library, library, Collection::Favorites);
        assert_eq!(favorites, place("b", 90.));
    }

    /// An archive returns to its destination, search and places only at the
    /// folder it was left at; another archive never receives them (ST-002).
    #[test]
    fn archives_keep_their_own_origins_at_their_folder() {
        let root = tempfile::tempdir().unwrap();
        let [alpha, beta] = archives(root.path());
        let (here, there, moved) = (
            PathBuf::from("C:/Alpha"),
            PathBuf::from("C:/Beta"),
            PathBuf::from("C:/Moved"),
        );
        let mut route = Route::default();
        let first = route.switch(None, Some((alpha, &here)));
        assert_eq!(first.destination, Collection::Library);
        // Leave Library's place behind, then leave Alpha from Favorites.
        let _ = route.navigate(Collection::Library, place("a", 300.), Collection::Favorites);
        let leaving = visit(Collection::Favorites, "dune", place("b", 90.));
        let other = route.switch(Some((alpha, here.clone(), leaving)), Some((beta, &there)));
        assert_eq!(other.destination, Collection::Library);
        assert_eq!(other.search, "");
        assert_eq!(other.position, Position::default());
        // Beta never received Alpha's other destination either.
        let beta_favorites =
            route.navigate(Collection::Library, other.position, Collection::Favorites);
        assert_eq!(beta_favorites, Position::default());

        let leaving = visit(Collection::Favorites, "", beta_favorites);
        let back = route.switch(Some((beta, there.clone(), leaving)), Some((alpha, &here)));
        assert_eq!(back.destination, Collection::Favorites);
        assert_eq!(back.search, "dune");
        assert_eq!(back.position, place("b", 90.));
        let library = route.navigate(Collection::Favorites, back.position, Collection::Library);
        assert_eq!(library, place("a", 300.));

        // The same archive at another folder starts afresh, and the origin
        // it was left with at its former folder does not survive the move.
        let leaving = visit(Collection::Library, "dune", library);
        let relocated = route.switch(Some((alpha, here.clone(), leaving)), Some((alpha, &moved)));
        assert_eq!(relocated.destination, Collection::Library);
        assert_eq!(relocated.search, "");
        assert_eq!(relocated.position, Position::default());
        let leaving = visit(Collection::Library, "", relocated.position);
        let returned = route.switch(Some((alpha, moved, leaving)), Some((alpha, &here)));
        assert_eq!(returned.search, "");
        assert_eq!(returned.position, Position::default());
    }

    /// An archive forgotten and registered again at its folder is another
    /// identity: it starts afresh, and its old origin is replaced rather
    /// than kept beside the new one.
    #[test]
    fn a_folder_registered_again_replaces_its_origin() {
        let root = tempfile::tempdir().unwrap();
        let registry = ArchiveRegistry::open(root.path(), Installation::Development).unwrap();
        let folder = root.path().join("archive");
        std::fs::create_dir_all(&folder).unwrap();
        let mut route = Route::default();
        let mut previous = None;
        for cycle in 0..3 {
            let id = registry.register(&folder).unwrap().id;
            assert_ne!(Some(id), previous);
            let entered = route.switch(None, Some((id, &folder)));
            assert_eq!(entered.search, "", "cycle {cycle}");
            let leaving = visit(Collection::Favorites, "dune", place("b", 90.));
            let _ = route.switch(Some((id, folder.clone(), leaving)), None);
            assert_eq!(route.departed.len(), 1);
            registry.forget(id).unwrap();
            previous = Some(id);
        }
    }

    /// Closing the archive keeps its origin for when it is presented again.
    #[test]
    fn no_archive_keeps_the_departed_origin() {
        let root = tempfile::tempdir().unwrap();
        let [alpha] = archives(root.path());
        let here = PathBuf::from("C:/Alpha");
        let mut route = Route::default();
        let _ = route.switch(None, Some((alpha, &here)));
        let leaving = visit(Collection::Favorites, "dune", place("b", 90.));
        let none = route.switch(Some((alpha, here.clone(), leaving)), None);
        assert_eq!(none.destination, Collection::Library);
        let back = route.switch(None, Some((alpha, &here)));
        assert_eq!(back.destination, Collection::Favorites);
        assert_eq!(back.search, "dune");
    }
}
