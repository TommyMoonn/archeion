//! Application appearance coordination across windows (STR-008, ST-004,
//! CLR-016, THM-007).
//!
//! One owner keeps the committed theme selection, the current system inputs
//! and at most one temporary preview, and publishes one resolved appearance to
//! every window at once. A preview is never persisted: keeping it saves its
//! selection through the preferences store, and cancelling it, closing its
//! window or failing to save never leaves a second saved theme.

use std::{io, sync::Arc};

use async_channel::Receiver;
use domain::{
    durable_commit::StaleRevision,
    preferences::{
        Density, IconFamily, PreferenceChange, Preferences, PreferencesStore, ThemeSelection,
    },
    theme::{
        BuiltinTheme, Color, DerivedRole, EffectiveAppearance, ResolvedTheme, Role, SystemTheme,
        ThemeCandidate, resolve_appearance,
    },
};
use gpui::{App, AppContext, Global, Window, WindowId};

use crate::{
    fonts::{self, AppFonts},
    native_window,
    system_appearance::SystemAppearance,
};

/// Identifies one preview. A stale identifier never affects a later preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewId(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewError {
    /// The current preview is being saved.
    Saving,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeepError {
    /// The preview ended or was replaced, or the committed selection changed
    /// after it started.
    Stale,
    Saving,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeepOutcome {
    Kept,
    /// The committed selection changed first. The preview remains active.
    Stale,
    /// The save failed. The preview remains active so it can be kept again or
    /// reverted.
    Failed,
    /// The save failed after the preview was cancelled; the committed
    /// appearance is shown again.
    Reverted,
}

struct Preview {
    id: PreviewId,
    candidate: ThemeCandidate,
    /// The committed selection the preview replaced.
    base: ThemeSelection,
    window: Option<WindowId>,
    saving: bool,
    cancelled: bool,
}

/// The GPUI-free appearance state.
pub struct AppearanceOwner {
    committed: ThemeSelection,
    system: SystemTheme,
    preview: Option<Preview>,
    previews: u64,
}

impl AppearanceOwner {
    pub fn new(committed: ThemeSelection, system: SystemTheme) -> Self {
        Self {
            committed,
            system,
            preview: None,
            previews: 0,
        }
    }

    pub fn committed(&self) -> &ThemeSelection {
        &self.committed
    }

    pub fn previewing(&self) -> Option<PreviewId> {
        self.preview.as_ref().map(|preview| preview.id)
    }

    pub fn effective(&self) -> EffectiveAppearance {
        let preview = self.preview.as_ref().map(|preview| &preview.candidate);
        // No custom package is installed natively until the theme repository
        // (E.3) supplies them, so a saved custom selection uses the fallback.
        resolve_appearance(&self.committed, preview, self.system, |_| None)
    }

    pub fn set_system(&mut self, system: SystemTheme) {
        self.system = system;
    }

    /// Adopt a selection that is already saved.
    pub fn adopt(&mut self, selection: ThemeSelection) {
        self.committed = selection;
    }

    /// Show `candidate` in place of any current preview.
    pub fn preview(
        &mut self,
        candidate: ThemeCandidate,
        window: Option<WindowId>,
    ) -> Result<PreviewId, PreviewError> {
        if self.preview.as_ref().is_some_and(|preview| preview.saving) {
            return Err(PreviewError::Saving);
        }
        self.previews += 1;
        let id = PreviewId(self.previews);
        self.preview = Some(Preview {
            id,
            candidate,
            base: self.committed.clone(),
            window,
            saving: false,
            cancelled: false,
        });
        Ok(id)
    }

    /// Revert to the committed appearance. A preview that is being saved
    /// reverts only if the save fails. Returns whether the preview ended.
    pub fn cancel(&mut self, id: PreviewId) -> bool {
        match &mut self.preview {
            Some(preview) if preview.id == id && preview.saving => {
                preview.cancelled = true;
                false
            }
            Some(preview) if preview.id == id => {
                self.preview = None;
                true
            }
            _ => false,
        }
    }

    pub fn window_closed(&mut self, window: WindowId) -> bool {
        match &self.preview {
            Some(preview) if preview.window == Some(window) => self.cancel(preview.id),
            _ => false,
        }
    }

    /// Start saving the preview. Returns the selection the store must still
    /// hold and the selection to save.
    pub fn begin_keep(
        &mut self,
        id: PreviewId,
    ) -> Result<(ThemeSelection, ThemeSelection), KeepError> {
        let preview = match &mut self.preview {
            Some(preview) if preview.id == id && !preview.cancelled => preview,
            _ => return Err(KeepError::Stale),
        };
        if preview.saving {
            return Err(KeepError::Saving);
        }
        if preview.base != self.committed {
            return Err(KeepError::Stale);
        }
        preview.saving = true;
        Ok((preview.base.clone(), preview.candidate.selection()))
    }

    pub fn finish_keep(&mut self, id: PreviewId, result: Result<(), KeepFailure>) -> KeepOutcome {
        let Some(preview) = self.preview.as_mut().filter(|preview| preview.id == id) else {
            return KeepOutcome::Stale;
        };
        preview.saving = false;
        match result {
            Ok(()) => {
                self.committed = preview.candidate.selection();
                self.preview = None;
                KeepOutcome::Kept
            }
            Err(failure) => {
                let outcome = match failure {
                    KeepFailure::Stale(current) => {
                        self.committed = current;
                        KeepOutcome::Stale
                    }
                    KeepFailure::Failed => KeepOutcome::Failed,
                };
                if self
                    .preview
                    .as_ref()
                    .is_some_and(|preview| preview.cancelled)
                {
                    self.preview = None;
                    KeepOutcome::Reverted
                } else {
                    outcome
                }
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum KeepFailure {
    /// The store held another selection, which is now committed.
    Stale(ThemeSelection),
    Failed,
}

/// The application-wide appearance owner.
pub struct Appearance {
    owner: AppearanceOwner,
    store: Option<Arc<PreferencesStore>>,
    shown: EffectiveAppearance,
    presentation: Presentation,
    /// Windows asks for reduced motion (A11Y-026).
    reduced_motion: bool,
}

/// The saved presentation preferences shown with every theme.
struct Presentation {
    icons: ui::IconFamily,
    density: ui::Density,
    fonts: AppFonts,
    animations: bool,
}

impl Presentation {
    fn resolve(saved: &Preferences) -> Self {
        Self {
            icons: shown_icons(saved),
            density: match saved.density {
                Density::Comfortable => ui::Density::Comfortable,
                Density::Compact => ui::Density::Compact,
            },
            fonts: AppFonts::resolve(saved, fonts::installed),
            animations: saved.animations,
        }
    }
}

impl Global for Appearance {}

impl Appearance {
    /// Install before the first window opens so no window shows a default
    /// theme in place of a known saved one (CLR-003). `store` is absent when
    /// preferences could not load; the default selection is then shown and
    /// cannot be saved.
    pub fn install(
        saved: &Preferences,
        store: Option<Arc<PreferencesStore>>,
        system: SystemAppearance,
        cx: &mut App,
    ) {
        let owner = AppearanceOwner::new(saved.theme.clone(), system.theme());
        let shown = owner.effective();
        let appearance = Self {
            owner,
            store,
            shown,
            presentation: Presentation::resolve(saved),
            reduced_motion: system.reduced_motion,
        };
        cx.set_global(appearance.ui_theme());
        cx.set_global(appearance);
        cx.observe_global::<SystemAppearance>(|cx| {
            let system = *cx.global::<SystemAppearance>();
            let appearance = cx.global_mut::<Self>();
            appearance.owner.set_system(system.theme());
            appearance.reduced_motion = system.reduced_motion;
            publish(cx);
            present(cx);
        })
        .detach();
    }

    /// Call after every native settings notification, changed or not. GPUI
    /// resets a window's frame to the system appearance when that window
    /// handles the notification, and Windows notifies windows one by one.
    pub fn system_notified(cx: &mut App) {
        cx.defer(apply_frames);
    }

    pub fn effective(&self) -> &EffectiveAppearance {
        &self.shown
    }

    /// The shown application fonts, including whether a saved installed
    /// family is unavailable (THM-003).
    pub fn fonts(&self) -> &AppFonts {
        &self.presentation.fonts
    }

    /// Show the icon family, density, application fonts and Animations
    /// preference that are already saved in every window (THM-002, THM-004,
    /// THM-010, LAY-009).
    pub fn adopt_preferences(saved: &Preferences, cx: &mut App) {
        cx.global_mut::<Self>().presentation = Presentation::resolve(saved);
        present(cx);
    }

    fn ui_theme(&self) -> ui::Theme {
        ui_theme(&self.shown, &self.presentation, self.reduced_motion)
    }

    pub fn previewing(&self) -> Option<PreviewId> {
        self.owner.previewing()
    }

    /// Match a newly opened window's native frame to the shown appearance.
    pub fn attach(window: &Window, cx: &App) {
        apply_frame(window, cx.global::<Self>().shown.theme.base());
    }

    /// Preview `candidate` in every window. A preview owned by `window` ends
    /// when that window closes.
    pub fn preview(
        candidate: ThemeCandidate,
        window: Option<WindowId>,
        cx: &mut App,
    ) -> Result<PreviewId, PreviewError> {
        let id = cx.global_mut::<Self>().owner.preview(candidate, window)?;
        publish(cx);
        Ok(id)
    }

    pub fn cancel(id: PreviewId, cx: &mut App) -> bool {
        let ended = cx.global_mut::<Self>().owner.cancel(id);
        publish(cx);
        ended
    }

    pub fn window_closed(window: WindowId, cx: &mut App) {
        if cx.global_mut::<Self>().owner.window_closed(window) {
            publish(cx);
        }
    }

    /// Save the preview's selection. Only a save against the selection the
    /// preview replaced succeeds, so a concurrent change is never overwritten.
    /// The save completes even if the caller stops waiting for its outcome.
    pub fn keep(id: PreviewId, cx: &mut App) -> Result<Receiver<KeepOutcome>, KeepError> {
        let appearance = cx.global_mut::<Self>();
        let (expected, selection) = appearance.owner.begin_keep(id)?;
        let store = appearance.store.clone();
        let write = cx.background_spawn(async move {
            let store = store.ok_or_else(unavailable)?;
            let current = store.snapshot()?;
            if current.values().theme != expected {
                return Ok(Err(current.values().theme.clone()));
            }
            match current.update(PreferenceChange::Theme(selection)) {
                Ok(_) => Ok(Ok(())),
                // Another save of the theme landed after the snapshot.
                Err(error)
                    if error
                        .get_ref()
                        .is_some_and(|inner| inner.is::<StaleRevision>()) =>
                {
                    Ok(Err(store.read()?.theme))
                }
                Err(error) => Err(error),
            }
        });
        let (report, outcome) = async_channel::bounded(1);
        cx.spawn(async move |cx| {
            let result: io::Result<Result<(), ThemeSelection>> = write.await;
            let result = match result {
                Ok(Ok(())) => Ok(()),
                Ok(Err(current)) => Err(KeepFailure::Stale(current)),
                Err(error) => {
                    eprintln!("Could not save the theme: {error}");
                    Err(KeepFailure::Failed)
                }
            };
            let outcome = cx.update(|cx| {
                let outcome = cx.global_mut::<Self>().owner.finish_keep(id, result);
                publish(cx);
                outcome
            });
            report.try_send(outcome).ok();
        })
        .detach();
        Ok(outcome)
    }

    /// Save `selection` directly, as Settings does (SET-002). An active
    /// preview stays shown and can no longer be kept. The save completes even
    /// if the caller stops waiting for its result.
    pub fn select(selection: ThemeSelection, cx: &mut App) -> Receiver<io::Result<()>> {
        let store = cx.global::<Self>().store.clone();
        let saved = selection.clone();
        let write = cx.background_spawn(async move {
            store
                .ok_or_else(unavailable)?
                .update(PreferenceChange::Theme(saved))
                .map(drop)
        });
        let (report, result) = async_channel::bounded(1);
        cx.spawn(async move |cx| {
            let saved = write.await;
            if saved.is_ok() {
                cx.update(|cx| {
                    cx.global_mut::<Self>().owner.adopt(selection);
                    publish(cx);
                });
            }
            report.try_send(saved).ok();
        })
        .detach();
        result
    }
}

fn unavailable() -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, "preferences are unavailable")
}

/// Publish the resolved appearance to every window in the same frame.
fn publish(cx: &mut App) {
    let effective = cx.global::<Appearance>().owner.effective();
    if effective == cx.global::<Appearance>().shown {
        return;
    }
    cx.global_mut::<Appearance>().shown = effective;
    let theme = cx.global::<Appearance>().ui_theme();
    cx.set_global(theme);
    // GPUI leases a window while it is being updated, so a frame pass from a
    // window's own handler would skip that window. Run it once none is leased.
    cx.defer(apply_frames);
    cx.refresh_windows();
}

/// Show the current presentation and motion with the shown theme in every
/// window.
fn present(cx: &mut App) {
    let theme = cx.global::<Appearance>().ui_theme();
    if *cx.global::<ui::Theme>() != theme {
        cx.set_global(theme);
        cx.refresh_windows();
    }
}

fn apply_frames(cx: &mut App) {
    let base = cx.global::<Appearance>().shown.theme.base();
    for handle in cx.windows() {
        handle
            .update(cx, |_, window, _| apply_frame(window, base))
            .ok();
    }
}

fn apply_frame(window: &Window, base: BuiltinTheme) {
    if let Err(error) = native_window::set_dark_frame(window, base == BuiltinTheme::Dark) {
        eprintln!("Could not match the window frame to the appearance: {error}");
    }
}

/// The family this build bundles for a saved choice. Reicon's glyphs have
/// unresolved third-party rights (DEP-016), so it is not bundled.
fn bundled(family: IconFamily) -> Option<ui::IconFamily> {
    match family {
        IconFamily::Lucide => Some(ui::IconFamily::Lucide),
        IconFamily::Tabler => Some(ui::IconFamily::Tabler),
        IconFamily::Phosphor => Some(ui::IconFamily::Phosphor),
        IconFamily::Iconoir => Some(ui::IconFamily::Iconoir),
        IconFamily::Reicon => None,
    }
}

/// The shown family. An unavailable saved choice keeps its value and shows
/// the Lucide default, which the preferences resolve to (THM-010).
fn shown_icons(saved: &Preferences) -> ui::IconFamily {
    bundled(saved.effective_icon_family(|family| bundled(family).is_some())).unwrap_or_default()
}

fn ui_theme(
    effective: &EffectiveAppearance,
    presentation: &Presentation,
    reduced_motion: bool,
) -> ui::Theme {
    let fonts = &presentation.fonts;
    ui::Theme {
        dark: effective.theme.base() == BuiltinTheme::Dark,
        colors: palette(&effective.theme),
        // Windows reduced motion applies even when Animations is on.
        animate: presentation.animations && !reduced_motion,
        icons: presentation.icons,
        density: presentation.density,
        interface: fonts.interface.family.clone(),
        display: fonts.display.family.clone(),
        monospace: fonts.monospace.clone(),
    }
}

fn hsla(color: Color) -> gpui::Hsla {
    gpui::rgba(u32::from_be_bytes([
        color.red,
        color.green,
        color.blue,
        color.alpha,
    ]))
    .into()
}

/// The control roles of a resolved theme, after the reference tokens
/// (`tokens.css`, `built-in-palettes.css`, `forced-colors.css`).
pub fn palette(theme: &ResolvedTheme) -> ui::Palette {
    let role = |role: Role| theme.role(role);
    let derived = |role: DerivedRole| theme.derived(role);
    // A pressed fill is its hover fill moved slightly toward another role.
    let pressed = |fill: Color, toward: Color| fill.mix(toward, 0.12);
    let deep = role(Role::CanvasDeep);
    let tone = |text: Color, fill: DerivedRole, line: DerivedRole| ui::ToneColors {
        text: hsla(text),
        fill: hsla(derived(fill)),
        line: hsla(derived(line)),
    };
    // Keep unchecked controls quieter in dark palettes without losing their
    // identifying edge. Custom palettes that cannot support the softer edge
    // keep their original role, as do Windows contrast themes.
    let box_line = role(Role::MutedSoft);
    let box_line = if theme.base() == BuiltinTheme::Dark && theme.system_contrast_colors().is_none()
    {
        let softer = box_line.mix(role(Role::LineStrong), 0.30);
        let canvas = role(Role::Canvas);
        if [Role::Canvas, Role::Surface, Role::SurfaceRaised]
            .into_iter()
            .all(|surface| {
                let surface = role(surface).over(canvas);
                softer.over(surface).contrast_ratio(surface) >= 3.0
            })
        {
            softer
        } else {
            box_line
        }
    } else {
        box_line
    };
    let colors = ui::Palette {
        canvas: hsla(role(Role::Canvas)),
        sidebar: hsla(role(Role::Sidebar)),
        // A clean plain plane: white in light, a shade below the canvas in
        // dark, set apart by its divider rather than a grey fill.
        panel: hsla(if theme.base() == BuiltinTheme::Dark {
            role(Role::CanvasDeep)
        } else {
            role(Role::Surface)
        }),
        chrome: hsla(role(Role::Frame)),
        utility_chrome: hsla(deep),
        quiet_divider: hsla(derived(DerivedRole::LineSubtle)),
        chrome_hover: hsla(derived(DerivedRole::ShellHover)),
        text: hsla(role(Role::Text)),
        text_strong: hsla(role(Role::TextStrong)),
        muted: hsla(role(Role::Muted)),
        focus: hsla(role(Role::Focus)),
        line: hsla(role(Role::LineStrong)),
        quiet_line: gpui::transparent_black(),
        hover: hsla(role(Role::SurfaceHover)),
        pressed: hsla(pressed(role(Role::SurfaceHover), role(Role::Text))),
        selected: hsla(derived(DerivedRole::Selected)),
        selected_text: hsla(role(Role::Text)),
        accent: hsla(role(Role::Accent)),
        accent_strong: hsla(role(Role::AccentStrong)),
        accent_pressed: hsla(pressed(role(Role::AccentStrong), deep)),
        accent_soft: hsla(derived(DerivedRole::AccentSoft)),
        accent_border: hsla(derived(DerivedRole::AccentBorder)),
        // The reference paints canvasDeep here, under 4.5:1 on the Light
        // accent; the surface role passes in both built-in palettes (CLR-019).
        on_accent: hsla(role(Role::Surface)),
        danger: hsla(derived(DerivedRole::Danger)),
        danger_strong: hsla(derived(DerivedRole::DangerStrong)),
        danger_pressed: hsla(pressed(derived(DerivedRole::DangerStrong), deep)),
        on_danger: hsla(role(Role::Surface)),
        field: hsla(role(Role::Surface)),
        error: hsla(derived(DerivedRole::ErrorStrong)),
        track: hsla(deep),
        raised: hsla(role(Role::SurfaceRaised)),
        raised_text: hsla(role(Role::TextStrong)),
        divider: hsla(role(Role::Line)),
        popup: hsla(role(Role::SurfaceRaised)),
        dialog: hsla(role(Role::Surface)),
        box_line: hsla(box_line),
        box_fill: hsla(if theme.base() == BuiltinTheme::Dark {
            role(Role::LineStrong)
        } else {
            role(Role::Surface)
        }),
        disabled: hsla(derived(DerivedRole::DisabledText)),
        // Status tones: the text of each moves toward the strong text, as
        // error text does, to stay legible on its fill while keeping the
        // hue of its fill and boundary.
        info: tone(
            role(Role::Info).mix(role(Role::TextStrong), 0.2),
            DerivedRole::InfoSoft,
            DerivedRole::InfoBorder,
        ),
        success: tone(
            role(Role::Success).mix(role(Role::TextStrong), 0.2),
            DerivedRole::SuccessSoft,
            DerivedRole::SuccessBorder,
        ),
        warning: tone(
            role(Role::Warning).mix(role(Role::TextStrong), 0.2),
            DerivedRole::WarningSoft,
            DerivedRole::WarningBorder,
        ),
        failure: tone(
            derived(DerivedRole::ErrorStrong),
            DerivedRole::ErrorSoft,
            DerivedRole::ErrorBorder,
        ),
        contrast: false,
    };
    let Some(system) = theme.system_contrast_colors() else {
        return colors;
    };
    // The contrast treatment already maps the roles to system colors; these
    // states need the highlight pair or a boundary instead of a tint.
    let window = hsla(system.window);
    // Every tone is the system text on the window, told apart by its glyph
    // and wording.
    let tone = ui::ToneColors {
        text: hsla(system.window_text),
        fill: window,
        line: hsla(system.window_text),
    };
    ui::Palette {
        quiet_line: hsla(system.window_text),
        pressed: window,
        accent_pressed: hsla(system.highlight),
        danger_pressed: hsla(system.window_text),
        selected: hsla(system.highlight),
        selected_text: hsla(system.highlight_text),
        raised: hsla(system.highlight),
        raised_text: hsla(system.highlight_text),
        on_accent: hsla(system.highlight_text),
        box_fill: window,
        panel: window,
        // A plain plane told apart by its boundary; a caption button under
        // the pointer takes the highlight pair, as the reference does.
        chrome: window,
        utility_chrome: window,
        quiet_divider: hsla(system.window_text),
        chrome_hover: hsla(system.highlight),
        info: tone,
        success: tone,
        warning: tone,
        failure: tone,
        contrast: true,
        ..colors
    }
}

#[cfg(test)]
mod tests;
