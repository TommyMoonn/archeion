//! Shared terminal, notice and progress presentation (CMP-030–CMP-034,
//! COPY-012–COPY-016, FE-020, STATE-032–STATE-044, STATE-047, STATE-048).
//!
//! These compositions show an outcome the owner already knows; none of them
//! decides one. The owning region derives which to show from its accepted
//! result ([`Readiness`](crate::Readiness)) and supplies the wording, so:
//!
//! - [`empty_state`] only after a successful result confirms that the current
//!   scope is empty, and [`failure_state`] only for a failed required result
//!   without usable content. Each replaces the routine indicator in the same
//!   owning region, centered in that region's bounds (STATE-035, STATE-036).
//! - [`notice`] beside retained content after a failed refresh, and for
//!   partial or successful outcomes near the task they belong to (CMP-031,
//!   STATE-037). A failure is shown once, by its owner (STATE-039).
//! - [`operation`] for one long-running operation from its first stage to
//!   its settled outcome, in one region (STATE-041–STATE-043).
//!
//! Badges (CMP-033) wait for their first consumer.
//!
//! Every tone pairs its color with a glyph and the text itself, so none is
//! told by color alone (CLR-009).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::OnceLock,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, App, Bounds, Div, FocusHandle, InteractiveElement, MouseButton, ParentElement,
    Pixels, Role, SharedString, Stateful, StatefulInteractiveElement, Styled, Task, Window,
    accesskit::Live, canvas, div, fill, point, prelude::FluentBuilder, size,
};

use crate::{
    ControlSize, FocusModality, IconRole, Palette, Scroll, Theme, ToneColors, TypeRole, Typography,
    icon,
    layout::{BORDER, radius, reference},
    scroll::GUTTER,
    scroll_area,
};

/// The meaning of a notice or outcome (CMP-031).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Info,
    Success,
    /// A caution or a partial outcome.
    Warning,
    Error,
}

impl Tone {
    fn colors(self, c: &Palette) -> ToneColors {
        match self {
            Self::Info => c.info,
            Self::Success => c.success,
            Self::Warning => c.warning,
            Self::Error => c.failure,
        }
    }

    /// The glyph that states the tone without color.
    fn glyph(self) -> IconRole {
        match self {
            Self::Info => IconRole::Info,
            Self::Success => IconRole::Success,
            Self::Warning => IconRole::Warning,
            Self::Error => IconRole::Error,
        }
    }

    /// Errors interrupt; every other tone waits for a pause (A11Y live
    /// regions).
    fn live(self) -> Live {
        match self {
            Self::Error => Live::Assertive,
            _ => Live::Polite,
        }
    }
}

/// The glyph a full-region state may show, at its reference size.
const STATE_GLYPH: f32 = 32.;
/// The widest a full-region state's text runs.
const STATE_WIDTH: f32 = 410.;
/// The space around a full-region state, reduced by narrow regions only
/// through its own wrapping (STATE-048).
const STATE_INSET: f32 = 32.;
/// The thickness of a progress track (LAY-010: a capsule).
const TRACK: f32 = 6.;
/// One pass of the indeterminate segment (reference
/// `animate-progress-indeterminate`).
const SWEEP: Duration = Duration::from_millis(1500);
static EPOCH: OnceLock<Instant> = OnceLock::new();

/// A confirmed empty result for the current scope (CMP-030, STATE-032–
/// STATE-035): a concise heading, optional guidance and any useful actions,
/// centered in the region it fills. `glyph` may identify an empty
/// destination; a search or filter without matches uses text only.
///
/// The region scrolls with `scroll` when its text and actions do not fit, so
/// a narrow window never clips an action (STATE-048).
#[allow(clippy::too_many_arguments)]
pub fn empty_state(
    id: &'static str,
    heading: impl Into<SharedString>,
    guidance: Option<SharedString>,
    glyph: Option<IconRole>,
    actions: Vec<AnyElement>,
    scroll: &Scroll,
    theme: &Theme,
    modality: &FocusModality,
) -> Stateful<Div> {
    let mark = glyph.map(|glyph| icon(glyph, theme).text_color(theme.colors.muted));
    centered(
        div().id(id).role(Role::Group),
        heading.into(),
        guidance,
        mark,
        actions,
        Scale::Region,
        Some((scroll, modality)),
        theme,
    )
}

/// A failed required result without usable content (STATE-036, STATE-038,
/// COPY-014): what failed, for which target, and the recovery actions, such
/// as Retry, in the region whose indicator it replaces. It is announced
/// once, when it appears.
pub fn failure_state(
    id: &'static str,
    heading: impl Into<SharedString>,
    guidance: Option<SharedString>,
    actions: Vec<AnyElement>,
    scroll: &Scroll,
    theme: &Theme,
    modality: &FocusModality,
) -> Stateful<Div> {
    failure(
        id,
        heading.into(),
        guidance,
        actions,
        Scale::Region,
        Some((scroll, modality)),
        theme,
    )
}

/// A confirmed empty state within a page that already owns scrolling.
/// Unlike `empty_state`, this content grows to fit its actions without
/// introducing another scroll region.
pub fn page_empty_state(
    id: &'static str,
    heading: impl Into<SharedString>,
    guidance: Option<SharedString>,
    glyph: Option<IconRole>,
    actions: Vec<AnyElement>,
    theme: &Theme,
) -> Stateful<Div> {
    let mark = glyph.map(|glyph| icon(glyph, theme).text_color(theme.colors.muted));
    centered(
        div().id(id).role(Role::Group),
        heading.into(),
        guidance,
        mark,
        actions,
        Scale::Region,
        None,
        theme,
    )
}

/// A failed result in a page that already owns scrolling.
pub fn page_failure_state(
    id: &'static str,
    heading: impl Into<SharedString>,
    guidance: Option<SharedString>,
    actions: Vec<AnyElement>,
    theme: &Theme,
) -> Stateful<Div> {
    failure(
        id,
        heading.into(),
        guidance,
        actions,
        Scale::Region,
        None,
        theme,
    )
}

/// [`empty_state`] sized for a narrow panel nested in a window region, such
/// as a catalog beside a task: the same composition in smaller text, under
/// a heading one level below the region's.
pub fn panel_empty_state(
    id: &'static str,
    heading: impl Into<SharedString>,
    guidance: Option<SharedString>,
    scroll: &Scroll,
    theme: &Theme,
    modality: &FocusModality,
) -> Stateful<Div> {
    centered(
        div().id(id).role(Role::Group),
        heading.into(),
        guidance,
        None,
        Vec::new(),
        Scale::Panel,
        Some((scroll, modality)),
        theme,
    )
}

/// [`failure_state`] sized for a narrow panel nested in a window region,
/// such as a catalog beside a task: the same announcement and recovery
/// actions in a smaller glyph and text, under a heading one level below the
/// region's.
pub fn panel_failure_state(
    id: &'static str,
    heading: impl Into<SharedString>,
    guidance: Option<SharedString>,
    actions: Vec<AnyElement>,
    scroll: &Scroll,
    theme: &Theme,
    modality: &FocusModality,
) -> Stateful<Div> {
    failure(
        id,
        heading.into(),
        guidance,
        actions,
        Scale::Panel,
        Some((scroll, modality)),
        theme,
    )
}

/// How much room a centered state takes.
#[derive(Clone, Copy, PartialEq)]
enum Scale {
    Region,
    Panel,
}

fn failure(
    id: &'static str,
    heading: SharedString,
    guidance: Option<SharedString>,
    actions: Vec<AnyElement>,
    scale: Scale,
    scroll: Option<(&Scroll, &FocusModality)>,
    theme: &Theme,
) -> Stateful<Div> {
    let mark = icon(Tone::Error.glyph(), theme).text_color(theme.colors.failure.text);
    let element = div()
        .id(id)
        .role(Role::Alert)
        .a11y_synthetic_children(|tree| tree.parent_node().set_live(Live::Assertive));
    centered(
        element,
        heading,
        guidance,
        Some(mark),
        actions,
        scale,
        scroll,
        theme,
    )
}

#[allow(clippy::too_many_arguments)]
fn centered(
    element: Stateful<Div>,
    heading: SharedString,
    guidance: Option<SharedString>,
    glyph: Option<gpui::Svg>,
    actions: Vec<AnyElement>,
    scale: Scale,
    scroll: Option<(&Scroll, &FocusModality)>,
    theme: &Theme,
) -> Stateful<Div> {
    let c = &theme.colors;
    // The state is named by its heading and described by its guidance, so
    // an announcement carries both.
    let element = element
        .aria_label(heading.clone())
        .when_some(guidance.clone(), |element, guidance| {
            element.aria_description(guidance)
        });
    let panel = scale == Scale::Panel;
    let heading_role = if glyph.is_some() && !panel {
        TypeRole::SectionTitle
    } else {
        TypeRole::SmallTitle
    };
    let guidance_role = if panel {
        TypeRole::Body
    } else {
        TypeRole::BodyLarge
    };
    // The region reserves its scrollbar gutter at the right; the same space
    // at the left keeps the state centered in the whole region.
    let content = div()
        .flex()
        .when(scroll.is_some(), |content| content.min_h_full().pl(GUTTER))
        .when(scroll.is_none(), |content| content.flex_1().w_full())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .p(reference(if panel { 16. } else { STATE_INSET }))
                .child(
                    div()
                        .w_full()
                        .max_w(reference(STATE_WIDTH))
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(reference(if glyph.is_some() && !panel { 16. } else { 12. }))
                        .text_center()
                        .children(glyph.map(|glyph| {
                            glyph.size(reference(if panel { 20. } else { STATE_GLYPH }))
                        }))
                        .child(
                            div()
                                .id("heading")
                                .role(Role::Heading)
                                .aria_level(if panel { 3 } else { 2 })
                                .aria_label(heading.clone())
                                .w_full()
                                .typography(heading_role.style(), theme)
                                .text_color(c.text_strong)
                                .child(heading.clone()),
                        )
                        .children(guidance.map(|guidance| {
                            div()
                                .w_full()
                                .typography(guidance_role.style(), theme)
                                .text_color(c.muted)
                                .child(guidance)
                        }))
                        .when(!actions.is_empty(), |state| {
                            // A narrow panel stacks its actions at one width.
                            state.child(
                                div()
                                    .flex()
                                    .when(panel, |row| row.flex_col().w_full())
                                    .when(!panel, |row| row.flex_wrap().justify_center())
                                    .gap(theme.density.control_gap())
                                    .children(actions),
                            )
                        }),
                ),
        );
    match scroll {
        Some((scroll, modality)) => {
            scroll_area(element.size_full(), scroll, theme, modality, content)
        }
        None => element.flex().flex_1().w_full().child(content),
    }
}

/// An inline notice near the task it reports on (CMP-031, COPY-014,
/// COPY-015): a tone glyph, a title in the tone's color, optional detail and
/// actions such as Retry or Undo, which the caller composes from the shared
/// controls. An error is announced assertively, any other tone politely.
///
/// With `expiry` it dismisses itself (CMP-034), except an error, which stays
/// until its owner dismisses it.
pub fn notice(
    id: &'static str,
    tone: Tone,
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
    actions: Vec<AnyElement>,
    expiry: Option<&Expiry>,
    theme: &Theme,
) -> Stateful<Div> {
    let title = title.into();
    let colors = tone.colors(&theme.colors);
    let live = tone.live();
    let notice = div()
        .id(id)
        .role(if tone == Tone::Error {
            Role::Alert
        } else {
            Role::Status
        })
        .aria_label(title.clone())
        .when_some(detail.clone(), |notice, detail| {
            notice.aria_description(detail)
        })
        .a11y_synthetic_children(move |tree| tree.parent_node().set_live(live))
        .flex()
        .flex_wrap()
        .items_start()
        .gap(theme.density.control_gap())
        .p_3()
        .rounded(radius::CONTROL)
        .border(BORDER)
        .border_color(colors.line)
        .bg(colors.fill)
        .child(
            div()
                .flex_1()
                .min_w(reference(160.))
                .flex()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .flex_none()
                        .h(gpui::rems(
                            TypeRole::Body.style().size.0 * TypeRole::Body.style().line_height,
                        ))
                        .flex()
                        .items_center()
                        .child(icon(tone.glyph(), theme).text_color(colors.text)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .typography(TypeRole::Body.style(), theme)
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(colors.text)
                                .child(title),
                        )
                        .children(detail.map(|detail| {
                            div()
                                .typography(TypeRole::Meta.style(), theme)
                                .text_color(theme.colors.muted)
                                .child(detail)
                        })),
                ),
        )
        .when(!actions.is_empty(), |notice| {
            notice.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme.density.control_gap())
                    .children(actions),
            )
        });
    match expiry {
        Some(expiry) if tone != Tone::Error => expiry.apply(notice),
        _ => notice,
    }
}

/// A compact line for an ordinary operation outcome beside its task
/// (CMP-031, COPY-014, COPY-015): the tone's glyph and one message in the
/// tone's text color, without the fill and boundary of a [`notice`], which
/// stays for what needs sustained attention. It reserves one line of
/// supporting text whether or not a message shows, so an outcome never
/// moves the controls above it. An error is announced assertively, any
/// other tone politely.
pub fn status_line(
    id: &'static str,
    status: Option<(Tone, SharedString)>,
    theme: &Theme,
) -> Stateful<Div> {
    let style = TypeRole::SupportingBody.style();
    let line = gpui::rems(style.size.0 * style.line_height);
    let live = status
        .as_ref()
        .map_or(Live::Polite, |(tone, _)| tone.live());
    div()
        .id(id)
        .role(match status {
            Some((Tone::Error, _)) => Role::Alert,
            _ => Role::Status,
        })
        .a11y_synthetic_children(move |tree| tree.parent_node().set_live(live))
        .flex()
        .items_start()
        .gap_1p5()
        .min_h(line)
        .typography(style, theme)
        .when_some(status, |row, (tone, message)| {
            let color = tone.colors(&theme.colors).text;
            row.aria_label(message.clone())
                .text_color(color)
                .child(
                    // The glyph centers on the first line of the message.
                    div().flex().flex_none().items_center().h(line).child(
                        icon(tone.glyph(), theme)
                            .size(ControlSize::Compact.glyph())
                            .text_color(color),
                    ),
                )
                .child(div().flex_1().min_w_0().child(message))
        })
}

/// How much time a transient notice has left. Pausing keeps what is left;
/// resuming continues from there. It takes no clock, so tests drive it.
#[derive(Debug)]
struct Countdown {
    left: Duration,
    /// When it last resumed, while it runs.
    since: Option<Instant>,
}

impl Countdown {
    fn run(&mut self, running: bool, now: Instant) {
        match (running, self.since) {
            (true, None) => self.since = Some(now),
            (false, Some(since)) => {
                self.left = self
                    .left
                    .saturating_sub(now.saturating_duration_since(since));
                self.since = None;
            }
            _ => {}
        }
    }

    /// When it ends, while it runs.
    fn deadline(&self) -> Option<Instant> {
        self.since.map(|since| since + self.left)
    }
}

/// The automatic dismissal of one transient notice (CMP-034). It pauses
/// while the pointer is over the notice or focus is inside it, so an
/// actionable notice stays while it is used, and resumes with the time that
/// was left. The owner keeps it exactly while the notice is shown and drops
/// it with the notice, which cancels the dismissal: time runs while the
/// window is hidden, and a notice hidden and shown again needs a new expiry.
pub struct Expiry(Rc<ExpiryState>);

type Callback = dyn Fn(&mut Window, &mut App);

struct ExpiryState {
    focus: FocusHandle,
    hovered: Cell<bool>,
    countdown: RefCell<Countdown>,
    timer: RefCell<Option<Task<()>>>,
    dismiss: Box<Callback>,
}

impl Expiry {
    /// Dismisses the notice with `dismiss` after `duration` of unpaused
    /// display. Give an actionable notice enough time to be used.
    pub fn new(
        duration: Duration,
        dismiss: impl Fn(&mut Window, &mut App) + 'static,
        cx: &mut App,
    ) -> Self {
        Self(Rc::new(ExpiryState {
            focus: cx.focus_handle(),
            hovered: Cell::new(false),
            countdown: RefCell::new(Countdown {
                left: duration,
                since: None,
            }),
            timer: RefCell::new(None),
            dismiss: Box::new(dismiss),
        }))
    }

    fn apply(&self, notice: Stateful<Div>) -> Stateful<Div> {
        let hover = Rc::clone(&self.0);
        let state = Rc::clone(&self.0);
        // Tracking focus lets the expiry see focus inside the notice, such as
        // on one of its actions; a press on the notice itself never takes
        // focus from where it is (INT-017), while its actions take it first.
        notice
            .track_focus(&self.0.focus)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_hover(move |hovered, window, _| {
                hover.hovered.set(*hovered);
                window.refresh();
            })
            .child(
                canvas(
                    move |_, window, cx| {
                        let paused =
                            state.hovered.get() || state.focus.contains_focused(window, cx);
                        let mut countdown = state.countdown.borrow_mut();
                        countdown.run(!paused, Instant::now());
                        let mut timer = state.timer.borrow_mut();
                        match countdown.deadline() {
                            None => *timer = None,
                            Some(deadline) if timer.is_none() => {
                                let state = Rc::downgrade(&state);
                                *timer = Some(window.spawn(cx, async move |cx| {
                                    cx.background_executor()
                                        .timer(deadline.saturating_duration_since(Instant::now()))
                                        .await;
                                    // The owner drops its expiry, and this task with
                                    // it, once the notice is dismissed.
                                    let Some(state) = state.upgrade() else {
                                        return;
                                    };
                                    cx.update(|window, cx| {
                                        // A pause that arrived since the last frame
                                        // wins over the deadline.
                                        if state.hovered.get()
                                            || state.focus.contains_focused(window, cx)
                                        {
                                            state.timer.borrow_mut().take();
                                            window.refresh();
                                        } else {
                                            (state.dismiss)(window, cx);
                                        }
                                    })
                                    .ok();
                                }));
                            }
                            Some(_) => {}
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_0(),
            )
    }
}

/// How far a long-running operation has come (STATE-041, CMP-032).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Neither the completed amount nor a credible total is known: no value
    /// is shown.
    Unknown,
    /// A measured completed amount of a known or credibly estimated total,
    /// with the value as text, such as "2 of 5 books" or "12 of about
    /// 40 MB": the text says when the total is an estimate.
    Measured {
        done: u64,
        total: u64,
        text: SharedString,
    },
}

impl Progress {
    fn fraction(&self) -> Option<f32> {
        match *self {
            Self::Unknown => None,
            Self::Measured { total: 0, .. } => Some(1.),
            Self::Measured { done, total, .. } => Some((done.min(total) as f32) / (total as f32)),
        }
    }

    fn text(&self) -> Option<SharedString> {
        match self {
            Self::Unknown => None,
            Self::Measured { text, .. } => Some(text.clone()),
        }
    }
}

/// Where a long-running operation stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// Running, at a factual stage such as "Copying 3 books".
    Running(SharedString),
    /// Settled with an outcome: success, a partial or cancelled outcome that
    /// states its effects, or a failure (COPY-013, COPY-015, STATE-044).
    Settled(Tone, SharedString),
}

/// One long-running operation, such as an archive import or a dictionary
/// download.
pub struct Operation {
    pub id: &'static str,
    /// The operation's name, such as "Importing archive".
    pub name: SharedString,
    pub progress: Progress,
    pub stage: Stage,
}

/// The one region that presents a long-running operation through its stages
/// and its outcome (STATE-042, STATE-043). It reserves its value line, its
/// stage line and a row for its actions, such as Cancel or Retry, so its
/// geometry stays the same from start to outcome (CMP-032). A settled
/// operation keeps its last measured progress, so a cancelled or partial
/// outcome still shows what was done.
pub fn operation(operation: Operation, actions: Vec<AnyElement>, theme: &Theme) -> Stateful<Div> {
    let c = &theme.colors;
    let running = matches!(operation.stage, Stage::Running(_));
    let line = |role: TypeRole| {
        let style = role.style();
        gpui::rems(style.size.0 * style.line_height)
    };
    let (stage, tone) = match operation.stage {
        Stage::Running(stage) => (stage, None),
        Stage::Settled(tone, outcome) => (outcome, Some(tone)),
    };
    let live = tone.map_or(Live::Polite, Tone::live);
    let stage_text = tone.map_or(c.muted, |tone| tone.colors(c).text);
    div()
        .id(operation.id)
        .role(Role::Group)
        .aria_label(operation.name.clone())
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_between()
                .gap_x_3()
                .child(
                    div()
                        .min_w_0()
                        .typography(TypeRole::Body.style(), theme)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(c.text_strong)
                        .child(operation.name.clone()),
                )
                .child(
                    div()
                        .min_h(line(TypeRole::Meta))
                        .typography(TypeRole::Meta.style(), theme)
                        .text_color(c.muted)
                        // Digits keep their width as the value changes.
                        .tabular_figures()
                        .children(operation.progress.text()),
                ),
        )
        .child(track(operation.name, operation.progress, running, theme))
        .child(
            div()
                .id("stage")
                .role(Role::Status)
                .aria_label(stage.clone())
                .a11y_synthetic_children(move |tree| tree.parent_node().set_live(live))
                .min_h(line(TypeRole::Meta))
                .flex()
                .items_start()
                .gap_1p5()
                .typography(TypeRole::Meta.style(), theme)
                .text_color(stage_text)
                .children(tone.map(|tone| {
                    icon(tone.glyph(), theme)
                        .size(ControlSize::Compact.glyph())
                        .mt_0p5()
                        .text_color(tone.colors(c).text)
                }))
                .child(div().min_w_0().child(stage)),
        )
        .child(
            div()
                .min_h(ControlSize::Standard.height())
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme.density.control_gap())
                .children(actions),
        )
}

/// The progress track: the measured share, or a sweeping segment while the
/// amount is unknown. The segment moves only when motion is allowed and the
/// operation runs; otherwise it stands at the start (STATE-046).
fn track(name: SharedString, progress: Progress, running: bool, theme: &Theme) -> Stateful<Div> {
    let c = &theme.colors;
    let rail = c.line;
    let indicator = c.accent;
    let contrast = c.contrast;
    let animate = theme.animate && running;
    let fraction = progress.fraction();
    let unknown = fraction.is_none() && running;
    div()
        .id("progress")
        .role(Role::ProgressIndicator)
        .aria_label(name)
        .when_some(
            match &progress {
                Progress::Measured { done, total, .. } => Some(((*done).min(*total), *total)),
                Progress::Unknown => None,
            },
            |track, (done, total)| {
                track
                    .aria_numeric_value(done as f64)
                    .aria_min_numeric_value(0.)
                    .aria_max_numeric_value(total as f64)
            },
        )
        .when_some(progress.text(), |track, value| track.aria_value(value))
        .when(running, |track| {
            track.a11y_synthetic_children(|tree| tree.parent_node().set_busy())
        })
        .w_full()
        .h(reference(TRACK))
        .rounded_full()
        .bg(rail)
        .when(contrast, |track| track.border(BORDER).border_color(c.text))
        .overflow_hidden()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds: Bounds<Pixels>, _, window, _| {
                    let width = bounds.size.width;
                    let (start, length) = match fraction {
                        Some(fraction) => (Pixels::ZERO, width * fraction),
                        None if !unknown => return,
                        None => {
                            let segment = width / 3.;
                            let offset = if animate {
                                window.request_animation_frame();
                                // Every frame renders the track anew, so the phase
                                // follows one clock shared by all tracks.
                                let phase =
                                    (EPOCH.get_or_init(Instant::now).elapsed().as_secs_f32()
                                        % SWEEP.as_secs_f32())
                                        / SWEEP.as_secs_f32();
                                // From just before the start to just past the end.
                                segment * (phase * 4. - 1.)
                            } else {
                                Pixels::ZERO
                            };
                            (offset, segment)
                        }
                    };
                    let left = (bounds.left() + start).max(bounds.left());
                    let right = (bounds.left() + start + length).min(bounds.right());
                    if right <= left {
                        return;
                    }
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(left, bounds.top()),
                                size(right - left, bounds.size.height),
                            ),
                            indicator,
                        )
                        .corner_radii(bounds.size.height / 2.),
                    );
                },
            )
            .size_full(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paused_countdown_keeps_what_is_left_and_resumes_from_there() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut countdown = Countdown {
            left: Duration::from_millis(1000),
            since: None,
        };
        assert_eq!(countdown.deadline(), None);
        countdown.run(true, at(0));
        assert_eq!(countdown.deadline(), Some(at(1000)));
        // Running again changes nothing.
        countdown.run(true, at(300));
        assert_eq!(countdown.deadline(), Some(at(1000)));
        // Paused at 400: 600 remain, however long the pause lasts.
        countdown.run(false, at(400));
        assert_eq!(countdown.deadline(), None);
        countdown.run(false, at(5000));
        countdown.run(true, at(9000));
        assert_eq!(countdown.deadline(), Some(at(9600)));
        // A pause after the deadline leaves nothing, so resuming ends at once.
        countdown.run(false, at(9700));
        countdown.run(true, at(9800));
        assert_eq!(countdown.deadline(), Some(at(9800)));
    }

    #[test]
    fn progress_shows_only_a_measured_share() {
        assert_eq!(Progress::Unknown.fraction(), None);
        assert_eq!(
            Progress::Measured {
                done: 2,
                total: 5,
                text: "".into()
            }
            .fraction(),
            Some(0.4)
        );
        // More reported than the total never overfills; an empty total is
        // complete.
        assert_eq!(
            Progress::Measured {
                done: 7,
                total: 5,
                text: "".into()
            }
            .fraction(),
            Some(1.)
        );
        assert_eq!(
            Progress::Measured {
                done: 0,
                total: 0,
                text: "".into()
            }
            .fraction(),
            Some(1.)
        );
    }
}
