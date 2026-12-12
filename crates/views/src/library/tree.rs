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
    breadcrumbs: HashMap<PathBuf, TreeItem>,
    tab_path: Option<PathBuf>,
}

impl Tree {
    pub(super) fn has_focus(&self, window: &Window) -> bool {
        self.items
            .values()
            .any(|item| item.focus.is_focused(window))
    }
}

/// One visual subtree. Only its outer height changes; the rows inside keep
/// their full geometry, clipped top-to-bottom during disclosure.
struct TreeSection {
    content: gpui::Div,
    height: f32,
    progress: f32,
}

impl TreeSection {
    fn new(progress: f32) -> Self {
        Self {
            content: div().flex().flex_col().flex_none(),
            height: 0.,
            progress,
        }
    }

    fn finish(sections: &mut Vec<Self>) {
        let child = sections.pop().expect("child tree section");
        let parent = sections.last_mut().expect("parent tree section");
        let height = child.height * child.progress;
        parent.height += height;
        parent.content = std::mem::replace(&mut parent.content, div()).child(
            div()
                .flex_none()
                .min_w_0()
                .when(child.progress < 1., |clip| {
                    clip.h(rems(height)).overflow_hidden()
                })
                .child(child.content),
        );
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
    pub(super) fn folder_index(&self) -> Option<Arc<FolderIndex>> {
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
            if let Some(path) = &next {
                self.folder_navigation.reveal(path);
                cx.notify();
            }
            return;
        }
        let from_card = self
            .folder_items
            .values()
            .any(|item| item.focus.is_focused(window));
        let from_back = self.focus.folder_back.is_focused(window)
            || self
                .folder_tree
                .breadcrumbs
                .values()
                .any(|item| item.focus.is_focused(window));
        self.folder_books = Scoped::default();
        let selected = std::mem::take(&mut self.selected);
        let place = self.leave();
        self.selected = selected;
        self.folder_navigation.save(place);
        self.folder_navigation.current = next;
        self.update_search_prompt(cx);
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

    /// Row activation opens the folder and reveals its immediate children.
    /// A second activation of the current branch toggles without requerying.
    fn activate_tree_folder(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let has_children = self.folder_index().is_some_and(|index| {
            !index
                .children(path, self.presentation.folder_sort)
                .is_empty()
        });
        if self.destination == Collection::Folders
            && self.folder_navigation.current.as_deref() == Some(path)
        {
            if has_children {
                self.toggle_folder(path, window, cx);
            }
            return;
        }
        if has_children {
            self.folder_navigation.expanded.insert(path.to_path_buf());
        }
        self.open_folder(Some(path.to_path_buf()), window, cx);
    }

    pub(super) fn open_parent_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.destination == Collection::Folders
            && let Some(path) = self.folder_navigation.current.as_deref()
        {
            self.open_folder(parent(path), window, cx);
            if self.folder_overview() {
                window.focus(&self.focus.folders, cx);
            } else {
                window.focus(&self.focus.folder_back, cx);
            }
        }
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
                let from_detail = self.focus.folder_back.is_focused(window)
                    || self
                        .folder_tree
                        .breadcrumbs
                        .values()
                        .any(|item| item.focus.is_focused(window))
                    || self
                        .folder_items
                        .values()
                        .any(|item| item.focus.is_focused(window))
                    || self
                        .items
                        .values()
                        .any(|item| item.focus.is_focused(window));
                self.selected.clear();
                self.enter(self.folder_navigation.place());
                if from_detail {
                    if self.folder_overview() {
                        window.focus(&self.focus.folders, cx);
                    } else {
                        window.focus(&self.focus.folder_back, cx);
                    }
                }
            }
        }
        if removed_focus {
            window.focus(&self.focus.folders, cx);
        }
    }

    pub(super) fn render_folder_breadcrumb(
        &mut self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(path) = self.folder_navigation.current.clone() else {
            return div().into_any_element();
        };
        let next = parent(&path);
        let view = cx.weak_entity();
        let back = ui::icon_button(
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
            IconRole::Back,
            theme,
            &self.modality,
            window,
            move |window, cx| {
                let _ = view.update(cx, |view, cx| view.open_folder(next.clone(), window, cx));
            },
        )
        .debug_selector(|| "folder-back".into());
        let mut ancestors: Vec<_> = path.ancestors().skip(1).map(Path::to_path_buf).collect();
        ancestors.reverse();
        self.folder_tree
            .breadcrumbs
            .retain(|path, _| ancestors.contains(path));
        let mut row = div()
            .id("folder-breadcrumb")
            .role(Role::Group)
            .aria_label("Folder path")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .min_w_0()
            .child(back);
        for ancestor in ancestors {
            let is_root = ancestor.as_os_str().is_empty();
            let name: SharedString = ancestor.file_name().map_or_else(
                || "Folders".into(),
                |name| name.to_string_lossy().into_owned().into(),
            );
            let item = self
                .folder_tree
                .breadcrumbs
                .entry(ancestor.clone())
                .or_insert_with(|| TreeItem {
                    focus: cx.focus_handle(),
                    name: Extent::default(),
                });
            let target = (!is_root).then(|| ancestor.clone());
            let view = cx.weak_entity();
            let label = if is_root {
                "Folders".to_owned()
            } else {
                display(&ancestor)
            };
            row = row.child(
                div()
                    .id(SharedString::from(format!("breadcrumb:{label}")))
                    .max_w_full()
                    .min_w_0()
                    .child(
                        ui::compact_icon_label_button(
                            Control {
                                id: "folder-ancestor",
                                label: name.clone(),
                                description: None,
                                focus: &item.focus,
                                availability: Availability::Available,
                            },
                            (name, &item.name),
                            IconRole::Next,
                            theme,
                            &self.modality,
                            window,
                            move |window, cx| {
                                let _ = view.update(cx, |view, cx| {
                                    view.open_folder(target.clone(), window, cx)
                                });
                            },
                        )
                        .aria_description(label.clone())
                        .debug_selector(move || format!("breadcrumb:{label}"))
                        .max_w(rems(180. / 16.)),
                    ),
            );
        }
        row.into_any_element()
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
            "left" if !children.is_empty() && self.folder_navigation.expanded.contains(path) => {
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
        let sort = self.presentation.folder_sort;
        // Include closing branches only while their shared disclosure tween
        // is running. Logical visibility is independent of their exit paint.
        let mut pending: Vec<_> = index
            .children(Path::new(""), sort)
            .iter()
            .rev()
            .map(|&at| (at, 0, true))
            .collect();
        let mut rows = Vec::new();
        while let Some((at, depth, active)) = pending.pop() {
            let folder = &index.entries()[at];
            let expanded = self.folder_navigation.expanded.contains(&folder.path);
            let progress = ui::tween(
                SharedString::from(format!("folder-tree-chevron:{}", folder.display_path)),
                if expanded { 1. } else { 0. },
                ui::STANDARD,
                theme.animate,
                window,
                cx,
            );
            rows.push((at, depth, active, expanded, progress));
            if expanded || progress > 0. {
                pending.extend(
                    index
                        .children(&folder.path, sort)
                        .iter()
                        .rev()
                        .map(|&child| (child, depth + 1, active && expanded)),
                );
            }
        }
        if rows.is_empty() {
            self.folder_tree.items.clear();
            self.folder_tree.tab_path = None;
            return div().into_any_element();
        }
        let visible: HashSet<_> = rows
            .iter()
            .filter(|(_, _, active, _, _)| *active)
            .map(|(at, _, _, _, _)| &index.entries()[*at].path)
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
        let view = cx.weak_entity();
        let row_height = ui::ControlSize::Standard.height();
        let gap = 2. / 16.;
        // Stack of clipped subtrees rather than per-row fades. Each branch
        // reveals its children as one surface; siblings move with its height.
        let mut sections = vec![TreeSection::new(1.)];
        let mut rows = rows.into_iter().peekable();
        let mut first = true;
        while let Some((at, depth, active, expanded, progress)) = rows.next() {
            while sections.len() > depth + 1 {
                TreeSection::finish(&mut sections);
            }
            let folder = &index.entries()[at];
            let path = folder.path.clone();
            let current = self.destination == Collection::Folders
                && self.folder_navigation.current.as_ref() == Some(&path);
            let has_children = !index.children(&path, sort).is_empty();
            let icon = if current {
                IconRole::FolderOpen
            } else {
                IconRole::Folder
            };
            let indentation = depth.min(5) as f32 * 11.;
            let disclosure = div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(rems(28. / 16.))
                .self_stretch()
                .child(
                    ui::icon(IconRole::Next, theme)
                        .size(rems(12. / 16.))
                        .text_color(c.muted)
                        .with_transformation(gpui::Transformation::rotate(gpui::radians(
                            progress * std::f32::consts::FRAC_PI_2,
                        ))),
                );
            let row = if active {
                let item = self
                    .folder_tree
                    .items
                    .entry(folder.path.clone())
                    .or_insert_with(|| TreeItem {
                        focus: cx.focus_handle(),
                        name: Extent::default(),
                    })
                    .clone();
                let open = view.clone();
                let open_path = path.clone();
                let keyboard = view.clone();
                let key_path = path.clone();
                let toggle = view.clone();
                let target = path.clone();
                let focus = item.focus.clone();
                let hover = c.pressed;
                let disclosure = disclosure
                    .id("folder-tree-chevron")
                    .debug_selector({
                        let path = folder.display_path.clone();
                        move || format!("tree-disclosure:{path}")
                    })
                    .rounded(ui::layout::radius::CONTROL)
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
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
                    .into_any_element();
                let mut row = ui::nav_item_with_extent(
                    Control {
                        id: "folder-tree-select",
                        label: folder.name.clone().into(),
                        description: None,
                        focus: &item.focus,
                        availability: Availability::Available,
                    },
                    icon,
                    current,
                    &item.name,
                    disclosure,
                    path == tab_path,
                    theme,
                    &self.modality,
                    window,
                    move |window, cx| {
                        let _ = open.update(cx, |view, cx| {
                            view.activate_tree_folder(&open_path, window, cx)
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
                .on_key_down(move |event, window, cx| {
                    let key = event.keystroke.key.as_str();
                    let modifiers = event.keystroke.modifiers;
                    if !modifiers.alt
                        && !modifiers.control
                        && !modifiers.platform
                        && !modifiers.shift
                        && matches!(key, "up" | "down" | "left" | "right" | "home" | "end")
                    {
                        cx.stop_propagation();
                        let _ = keyboard.update(cx, |view, cx| {
                            view.folder_tree_key(&key_path, key, window, cx)
                        });
                    }
                });
                if has_children {
                    let accessible = view.clone();
                    let accessible_path = path.clone();
                    let action = if expanded {
                        gpui::AccessibleAction::Collapse
                    } else {
                        gpui::AccessibleAction::Expand
                    };
                    row = row.on_a11y_action(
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
                    );
                }
                row
            } else {
                ui::nav_item_leaving(
                    folder.name.clone().into(),
                    icon,
                    current,
                    disclosure.into_any_element(),
                    theme,
                )
            };
            let row = row
                .min_w_0()
                .h(row_height)
                .flex_none()
                .pl(rems(indentation / 16.))
                .pr(rems(8. / 16.))
                .gap(rems(4. / 16.));
            let top = if first { 0. } else { gap };
            first = false;
            let section = sections.last_mut().expect("root tree section");
            section.height += row_height.0 + top;
            section.content = std::mem::replace(&mut section.content, div()).child(
                div()
                    .id(SharedString::from(format!(
                        "folder-tree:{}",
                        folder.display_path
                    )))
                    .flex_none()
                    .pt(rems(top))
                    .child(row),
            );
            if rows
                .peek()
                .is_some_and(|(_, next_depth, ..)| *next_depth > depth)
            {
                sections.push(TreeSection::new(progress));
            }
        }
        while sections.len() > 1 {
            TreeSection::finish(&mut sections);
        }
        let tree = sections
            .pop()
            .expect("root tree section")
            .content
            .px(rems(6. / 16.))
            .pb_2();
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
