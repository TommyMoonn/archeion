//! Navigation over the accepted folder topology. No filesystem operations
//! or identity guesses take place here.
use super::*;
use domain::book_query::FolderIndex;

#[derive(Debug, Default)]
pub(super) struct Navigation {
    pub(super) current: Option<PathBuf>,
    overview: route::Position,
    places: HashMap<PathBuf, route::Position>,
    expanded: HashSet<PathBuf>,
}

impl Navigation {
    fn save(&mut self, place: route::Position) {
        if let Some(path) = &self.current {
            self.places.insert(path.clone(), place);
        } else {
            self.overview = place;
        }
    }

    fn place(&self) -> route::Position {
        self.current.as_ref().map_or_else(
            || self.overview.clone(),
            |path| self.places.get(path).cloned().unwrap_or_default(),
        )
    }

    fn reveal(&mut self, path: &Path) {
        self.expanded.extend(
            path.ancestors()
                .skip(1)
                .filter(|ancestor| !ancestor.as_os_str().is_empty())
                .map(Path::to_path_buf),
        );
    }
}

#[derive(Clone)]
struct TreeItem {
    focus: FocusHandle,
    name: Extent,
}

#[derive(Default)]
pub(super) struct Tree {
    scroll: Scroll,
    items: HashMap<PathBuf, TreeItem>,
    breadcrumb: Extent,
    tab_path: Option<PathBuf>,
}

impl Tree {
    pub(super) fn has_focus(&self, window: &Window) -> bool {
        self.items
            .values()
            .any(|item| item.focus.is_focused(window))
    }
}

fn parent(path: &Path) -> Option<PathBuf> {
    path.parent()
        .filter(|path| !path.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

fn display(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

impl LibraryView {
    fn folder_index(&self) -> Option<Arc<FolderIndex>> {
        self.presented.as_ref()?.index.folders.get().cloned()
    }

    /// Switch between the overview and folder details using the same
    /// destination lifecycle. The overview and each visited folder keep
    /// their own collection anchor.
    pub(super) fn open_folder(
        &mut self,
        next: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if next.as_ref().is_some_and(|path| {
            !self.presented.as_ref().is_some_and(|presented| {
                matches!(&presented.library, Library::Ready(snapshot) if snapshot.scan.folders.contains(path))
            })
        }) {
            return;
        }
        if self.destination != Collection::Folders {
            self.navigate(Collection::Folders, cx);
        }
        if self.folder_navigation.current == next {
            return;
        }
        let from_card = self
            .folder_items
            .values()
            .any(|item| item.focus.is_focused(window));
        let from_back = self.focus.folder_back.is_focused(window);
        self.folder_books = Scoped::default();
        let selected = std::mem::take(&mut self.selected);
        let place = self.leave();
        self.selected = selected;
        self.folder_navigation.save(place);
        self.folder_navigation.current = next;
        if let Some(path) = self.folder_navigation.current.clone() {
            self.folder_navigation.reveal(&path);
            self.folder_tree.tab_path = Some(path);
        }
        self.enter(self.folder_navigation.place());
        // A disappearing card/back button cannot keep focus. Tree rows
        // retain their focus, since they remain the same navigation target.
        if from_card || from_back {
            if self.folder_overview() {
                window.focus(&self.focus.folders, cx);
            } else {
                window.focus(&self.focus.folder_back, cx);
            }
        }
        self.request_books(cx);
        cx.notify();
    }

    /// A complete scan may establish that a path no longer exists. A
    /// partial scan does not. Retain an unchecked route until evidence
    /// establishes its absence; otherwise go to the closest known parent.
    pub(super) fn reconcile_folder_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(presented) = &self.presented else {
            return;
        };
        let Library::Ready(snapshot) = &presented.library else {
            return;
        };
        let known: HashSet<_> = snapshot.scan.folders.iter().map(PathBuf::as_path).collect();
        let valid = |path: &Path| known.contains(path) || !snapshot.scan.examined(path);
        self.folder_navigation.expanded.retain(|path| valid(path));
        self.folder_navigation.places.retain(|path, _| valid(path));
        let removed_focus = self
            .folder_tree
            .items
            .iter()
            .any(|(path, item)| !valid(path) && item.focus.is_focused(window));
        self.folder_tree.items.retain(|path, _| valid(path));
        let next = self.folder_navigation.current.as_ref().and_then(|current| {
            current
                .ancestors()
                .filter(|path| !path.as_os_str().is_empty())
                .find(|path| valid(path))
                .map(Path::to_path_buf)
        });
        if self.folder_navigation.current != next {
            self.folder_books = Scoped::default();
            self.folder_navigation.current = next;
            if self.destination == Collection::Folders {
                self.selected.clear();
                self.enter(self.folder_navigation.place());
                if self.folder_overview() && self.focus.folder_back.is_focused(window) {
                    window.focus(&self.focus.folders, cx);
                }
            }
        }
        if removed_focus {
            window.focus(&self.focus.folders, cx);
        }
    }

    pub(super) fn render_folder_breadcrumb(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let path = self
            .folder_navigation
            .current
            .as_ref()
            .expect("folder detail");
        let next = parent(path);
        let label = display(path);
        let view = cx.weak_entity();
        ui::compact_icon_label_button(
            Control {
                id: "folder-back",
                label: next.as_ref().map_or_else(
                    || "Back to Folders".into(),
                    |path| format!("Back to {}", display(path)).into(),
                ),
                description: None,
                focus: &self.focus.folder_back,
                availability: Availability::Available,
            },
            (
                format!("Folders / {label}").into(),
                &self.folder_tree.breadcrumb,
            ),
            IconRole::Back,
            theme,
            &self.modality,
            window,
            move |window, cx| {
                let _ = view.update(cx, |view, cx| view.open_folder(next.clone(), window, cx));
            },
        )
        .aria_description(format!("Current folder: {label}"))
        .debug_selector(|| "folder-back".into())
        .max_w_full()
        .into_any_element()
    }

    /// Flatten only expanded branches, using the index's already-sorted
    /// child lists. Never recurse through closed descendants.
    fn visible_folders(&self, index: &FolderIndex) -> Vec<(usize, usize)> {
        let sort = self.presentation.folder_sort;
        let mut rows = Vec::new();
        let mut pending: Vec<_> = index
            .children(Path::new(""), sort)
            .iter()
            .rev()
            .map(|&at| (at, 0))
            .collect();
        while let Some((at, depth)) = pending.pop() {
            rows.push((at, depth));
            let path = &index.entries()[at].path;
            if self.folder_navigation.expanded.contains(path) {
                pending.extend(
                    index
                        .children(path, sort)
                        .iter()
                        .rev()
                        .map(|&at| (at, depth + 1)),
                );
            }
        }
        rows
    }

    fn toggle_folder(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.folder_navigation.expanded.remove(path) {
            // A focused descendant is about to leave the rendered tree.
            let hidden_focus = self.folder_tree.items.iter().any(|(other, item)| {
                other != path && other.starts_with(path) && item.focus.is_focused(window)
            });
            if hidden_focus && let Some(item) = self.folder_tree.items.get(path) {
                window.focus(&item.focus, cx);
            }
        } else {
            self.folder_navigation.expanded.insert(path.to_path_buf());
        }
        cx.notify();
    }

    fn folder_tree_key(
        &mut self,
        path: &Path,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.folder_index() else {
            return;
        };
        let children = index.children(path, self.presentation.folder_sort);
        let target = match key {
            "right" if !children.is_empty() => {
                if !self.folder_navigation.expanded.contains(path) {
                    self.toggle_folder(path, window, cx);
                    return;
                }
                Some(index.entries()[children[0]].path.clone())
            }
            "left" if self.folder_navigation.expanded.contains(path) => {
                self.toggle_folder(path, window, cx);
                return;
            }
            "left" => parent(path),
            "up" | "down" | "home" | "end" => {
                let rows = self.visible_folders(&index);
                let at = rows
                    .iter()
                    .position(|(at, _)| index.entries()[*at].path == path);
                let next = match key {
                    "home" => rows.first(),
                    "end" => rows.last(),
                    "up" => at
                        .and_then(|at| at.checked_sub(1))
                        .and_then(|at| rows.get(at)),
                    _ => at.and_then(|at| rows.get(at + 1)),
                };
                next.map(|(at, _)| index.entries()[*at].path.clone())
            }
            _ => None,
        };
        if let Some(target) = target.and_then(|path| self.folder_tree.items.get(&path)) {
            self.modality.keyboard_input(window);
            window.focus(&target.focus, cx);
            cx.notify();
        }
    }

    pub(super) fn render_folder_tree(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(index) = self.folder_index() else {
            return div().into_any_element();
        };
        let rows = self.visible_folders(&index);
        if rows.is_empty() {
            self.folder_tree.items.clear();
            self.folder_tree.tab_path = None;
            return div().into_any_element();
        }
        let visible: HashSet<_> = rows
            .iter()
            .map(|(at, _)| &index.entries()[*at].path)
            .collect();
        self.folder_tree
            .items
            .retain(|path, _| visible.contains(path));
        // One Tab stop for the composite tree; arrows move within it.
        let tab_path = self
            .folder_tree
            .items
            .iter()
            .find(|(_, item)| item.focus.is_focused(window))
            .map(|(path, _)| path.clone())
            .or_else(|| {
                self.folder_tree
                    .tab_path
                    .as_ref()
                    .filter(|path| visible.contains(path))
                    .cloned()
            })
            .unwrap_or_else(|| index.entries()[rows[0].0].path.clone());
        self.folder_tree.tab_path = Some(tab_path.clone());
        let c = &theme.colors;
        let sort = self.presentation.folder_sort;
        let view = cx.weak_entity();
        let mut tree = div().flex().flex_col().gap_0p5().px(rems(6. / 16.)).pb_2();
        for (at, depth) in rows {
            let folder = &index.entries()[at];
            let item = self
                .folder_tree
                .items
                .entry(folder.path.clone())
                .or_insert_with(|| TreeItem {
                    focus: cx.focus_handle(),
                    name: Extent::default(),
                })
                .clone();
            let path = folder.path.clone();
            let current = self.destination == Collection::Folders
                && self.folder_navigation.current.as_ref() == Some(&path);
            let expanded = self.folder_navigation.expanded.contains(&path);
            let has_children = !index.children(&path, sort).is_empty();
            let open = view.clone();
            let open_path = path.clone();
            let keyboard = view.clone();
            let key_path = path.clone();
            let indentation = depth.min(5) as f32 * 11.;
            let mut row = ui::nav_item_with_extent(
                Control {
                    id: "folder-tree-select",
                    label: folder.name.clone().into(),
                    description: None,
                    focus: &item.focus,
                    availability: Availability::Available,
                },
                if current {
                    IconRole::FolderOpen
                } else {
                    IconRole::Folder
                },
                current,
                &item.name,
                path == tab_path,
                theme,
                &self.modality,
                window,
                move |window, cx| {
                    let _ = open.update(cx, |view, cx| {
                        view.open_folder(Some(open_path.clone()), window, cx)
                    });
                },
            )
            .role(Role::TreeItem)
            .aria_level(depth + 1)
            .aria_selected(current)
            .aria_description(folder.display_path.clone())
            .when(has_children, |row| row.aria_expanded(expanded))
            .debug_selector({
                let name = folder.display_path.clone();
                move || format!("tree:{name}")
            })
            .min_w_0()
            .pl(rems((11. + indentation) / 16.))
            .on_key_down(move |event, window, cx| {
                let key = event.keystroke.key.as_str();
                if matches!(key, "up" | "down" | "left" | "right" | "home" | "end") {
                    cx.stop_propagation();
                    let _ = keyboard.update(cx, |view, cx| {
                        view.folder_tree_key(&key_path, key, window, cx)
                    });
                }
            });
            if has_children {
                let angle = ui::tween(
                    SharedString::from(format!("folder-tree-chevron:{}", folder.display_path)),
                    if expanded {
                        std::f32::consts::FRAC_PI_2
                    } else {
                        0.
                    },
                    ui::STANDARD,
                    theme.animate,
                    window,
                    cx,
                );
                let toggle = view.clone();
                let target = path.clone();
                let focus = item.focus.clone();
                let accessible = view.clone();
                let accessible_path = path.clone();
                let action = if expanded {
                    gpui::AccessibleAction::Collapse
                } else {
                    gpui::AccessibleAction::Expand
                };
                // A pointer-only subregion of the row, not a second button.
                // It shares the row's hover, selection, focus and accessible node.
                row = row
                    .on_a11y_action(
                        action,
                        self.modality.guard(&item.focus, move |_, window, cx| {
                            let _ = accessible.update(cx, |view, cx| {
                                if view.folder_navigation.expanded.contains(&accessible_path)
                                    == expanded
                                {
                                    view.toggle_folder(&accessible_path, window, cx);
                                }
                            });
                        }),
                    )
                    .child(
                        div()
                            .id("folder-tree-chevron")
                            .debug_selector({
                                let path = folder.display_path.clone();
                                move || format!("tree-disclosure:{path}")
                            })
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .w(rems(24. / 16.))
                            .self_stretch()
                            .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                window.focus(&focus, cx);
                                window.prevent_default();
                            })
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                let _ = toggle.update(cx, |view, cx| {
                                    view.toggle_folder(&target, window, cx);
                                });
                            })
                            .child(
                                ui::icon(IconRole::Next, theme)
                                    .size(rems(12. / 16.))
                                    .text_color(c.muted)
                                    .with_transformation(gpui::Transformation::rotate(
                                        gpui::radians(angle),
                                    )),
                            ),
                    );
            }
            tree = tree.child(
                div()
                    .id(SharedString::from(format!(
                        "folder-tree:{}",
                        folder.display_path
                    )))
                    .child(row),
            );
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .child(
                div()
                    .flex_none()
                    .px(rems(17. / 16.))
                    .mt(rems(14. / 16.))
                    .min_h(ui::ControlSize::Compact.height())
                    .flex()
                    .items_center()
                    .typography(TypeRole::Meta.style(), theme)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(c.muted)
                    .child("FOLDERS"),
            )
            .child(ui::scroll_area(
                div()
                    .id("folder-tree-scroll")
                    .role(Role::Tree)
                    .aria_label("Library folders")
                    .flex_1()
                    .min_h_0(),
                &self.folder_tree.scroll,
                theme,
                &self.modality,
                tree,
            ))
            .into_any_element()
    }
}
