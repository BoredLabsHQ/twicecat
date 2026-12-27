//! The component kit the screens are built from. Every style is a pure function
//! of the theme, so the tests can check its contrast in both palettes.

use iced::widget::button::{Button, Status};
use iced::widget::text::{IntoFragment, Wrapping};
use iced::widget::tooltip::Position;
use iced::widget::{
    Column, Row, button, column, container, image, opaque, progress_bar, row, rule, scrollable,
    space, text, tooltip,
};
use iced::widget::{checkbox, pick_list, text_input};
use iced::{Background, Border, Color, Element, Fill, Theme, border};
use twicecat_core::api::{AvatarId, RoomId, UserId};

use crate::avatars::{AvatarState, Avatars, NEUTRAL_INITIALS, initials, placeholder_color};
use crate::theme;
use crate::ui::icons::{self, Icon};
use crate::ui::tokens;

pub const PERSON_SLOT: f32 = 36.0;
pub const SPEAKING_RING: f32 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Severity {
    Info,
    Success,
    Warning,
    Danger,
}

impl Severity {
    pub const fn icon(self) -> Icon {
        match self {
            Self::Info => Icon::Dot,
            Self::Success => Icon::Check,
            Self::Warning => Icon::Warning,
            Self::Danger => Icon::Close,
        }
    }

    pub fn color(self, theme: &Theme) -> Color {
        let palette = theme.palette();
        match self {
            Self::Info => palette.primary,
            Self::Success => palette.success,
            Self::Warning => palette.warning,
            Self::Danger => palette.danger,
        }
    }
}

/// At least 4.5:1 for any opaque colour.
fn on_color(background: Color) -> Color {
    if theme::contrast(Color::BLACK, background) >= theme::contrast(Color::WHITE, background) {
        Color::BLACK
    } else {
        Color::WHITE
    }
}

fn shape() -> Border {
    border::rounded(tokens::MEDIUM)
}

fn filled(background: Color, text_color: Color, border: Border) -> button::Style {
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border,
        ..button::Style::default()
    }
}

/// The hover and press states mix toward the text colour.
fn solid(base: Color, status: Status, disabled: (Color, Color)) -> button::Style {
    let background = match status {
        Status::Active => base,
        Status::Hovered => theme::mix(base, on_color(base), 0.12),
        Status::Pressed => theme::mix(base, on_color(base), 0.22),
        Status::Disabled => return filled(disabled.0, disabled.1, shape()),
    };
    filled(background, on_color(background), shape())
}

pub fn primary_style(theme: &Theme, status: Status) -> button::Style {
    let sem = theme::semantic(theme);
    solid(
        theme.palette().primary,
        status,
        (sem.surface_raised, sem.muted),
    )
}

pub fn secondary_style(theme: &Theme, status: Status) -> button::Style {
    let sem = theme::semantic(theme);
    let text_color = theme.palette().text;
    let outline = Border {
        color: sem.border,
        width: 1.0,
        ..shape()
    };
    match status {
        Status::Active => filled(sem.surface_raised, text_color, outline),
        Status::Hovered => filled(sem.selection, text_color, outline),
        Status::Pressed => filled(
            theme::mix(sem.selection, text_color, 0.08),
            text_color,
            outline,
        ),
        Status::Disabled => filled(sem.surface, sem.muted, outline),
    }
}

pub fn ghost_style(theme: &Theme, status: Status) -> button::Style {
    let sem = theme::semantic(theme);
    let text_color = theme.palette().text;
    match status {
        Status::Active => button::Style {
            text_color,
            border: shape(),
            ..button::Style::default()
        },
        Status::Hovered => filled(sem.message_hover, text_color, shape()),
        Status::Pressed => filled(sem.selection, text_color, shape()),
        Status::Disabled => button::Style {
            text_color: sem.muted,
            border: shape(),
            ..button::Style::default()
        },
    }
}

/// An action that cannot be undone.
pub fn danger_style(theme: &Theme, status: Status) -> button::Style {
    let sem = theme::semantic(theme);
    solid(
        theme.palette().danger,
        status,
        (sem.surface_raised, sem.muted),
    )
}

pub fn icon_style(theme: &Theme, status: Status) -> button::Style {
    ghost_style(theme, status)
}

/// The glyph is nudged until it reads at 7:1 on what is behind it.
pub fn danger_icon_style(theme: &Theme, status: Status) -> button::Style {
    let mut style = ghost_style(theme, status);
    if status != Status::Disabled {
        let behind = match style.background {
            Some(Background::Color(c)) => c,
            _ => theme::semantic(theme).surface_raised,
        };
        style.text_color = theme::readable_at(theme.palette().danger, behind, 7.0);
    }
    style
}

/// A toggle that is on.
pub fn active_icon_style(theme: &Theme, status: Status) -> button::Style {
    let sem = theme::semantic(theme);
    let text_color = theme.palette().text;
    let outline = Border {
        color: sem.focus,
        width: 1.0,
        ..shape()
    };
    match status {
        Status::Active => filled(sem.selection, text_color, outline),
        Status::Hovered => filled(
            theme::mix(sem.selection, text_color, 0.06),
            text_color,
            outline,
        ),
        Status::Pressed => filled(
            theme::mix(sem.selection, text_color, 0.12),
            text_color,
            outline,
        ),
        Status::Disabled => filled(sem.surface, sem.muted, outline),
    }
}

/// The active chip differs by fill and outline, not by a text colour alone.
pub fn filter_chip_style(active: bool) -> impl Fn(&Theme, Status) -> button::Style {
    move |theme, status| {
        let sem = theme::semantic(theme);
        let text_color = theme.palette().text;
        let (fill, outline) = if active {
            (sem.selection, sem.focus)
        } else {
            (sem.surface_raised, sem.border)
        };
        let background = match status {
            Status::Hovered => theme::mix(fill, text_color, 0.08),
            Status::Pressed => theme::mix(fill, text_color, 0.16),
            Status::Active | Status::Disabled => fill,
        };
        filled(
            background,
            text_color,
            Border {
                color: outline,
                width: 1.0,
                radius: border::rounded(tokens::ROUND).radius,
            },
        )
    }
}

/// A toggle that is live, such as an open microphone.
pub fn open_icon_style(theme: &Theme, status: Status) -> button::Style {
    let sem = theme::semantic(theme);
    let text_color = theme.palette().text;
    let outline = Border {
        color: Severity::Success.color(theme),
        width: 2.0,
        ..shape()
    };
    match status {
        Status::Active => button::Style {
            text_color,
            border: outline,
            ..button::Style::default()
        },
        Status::Hovered => filled(sem.message_hover, text_color, outline),
        Status::Pressed => filled(sem.selection, text_color, outline),
        Status::Disabled => button::Style {
            text_color: sem.muted,
            border: Border {
                color: sem.border,
                ..outline
            },
            ..button::Style::default()
        },
    }
}

/// Disabled when `on_press` is `None`. The words stay on one line: a squeezed
/// header clips them instead of wrapping, which would cut the second line off.
fn labelled<'a, M: Clone + 'a>(
    label: impl IntoFragment<'a>,
    on_press: Option<M>,
    style: fn(&Theme, Status) -> button::Style,
) -> Button<'a, M> {
    button(text(label).wrapping(Wrapping::None))
        .padding([tokens::S, tokens::M])
        .on_press_maybe(on_press)
        .style(style)
}

pub fn primary_button<'a, M: Clone + 'a>(
    label: impl IntoFragment<'a>,
    on_press: Option<M>,
) -> Button<'a, M> {
    labelled(label, on_press, primary_style)
}

pub fn secondary_button<'a, M: Clone + 'a>(
    label: impl IntoFragment<'a>,
    on_press: Option<M>,
) -> Button<'a, M> {
    labelled(label, on_press, secondary_style)
}

pub fn ghost_button<'a, M: Clone + 'a>(
    label: impl IntoFragment<'a>,
    on_press: Option<M>,
) -> Button<'a, M> {
    labelled(label, on_press, ghost_style)
}

pub fn danger_button<'a, M: Clone + 'a>(
    label: impl IntoFragment<'a>,
    on_press: Option<M>,
) -> Button<'a, M> {
    labelled(label, on_press, danger_style)
}

pub fn tip<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    label: impl IntoFragment<'a>,
) -> Element<'a, M> {
    tooltip(content, text(label).size(tokens::CAPTION), Position::Bottom)
        .gap(tokens::XS)
        .padding(tokens::S)
        .style(card_style)
        .into()
}

/// [`icon_button`] in a 4 px frame, for a bar that floats over a line of text
/// and must not be taller than it.
pub fn compact_icon_button<'a, M: Clone + 'a>(icon: Icon, on_press: M) -> Element<'a, M> {
    compact(icon, on_press, icon_style)
}

pub fn compact_danger_icon_button<'a, M: Clone + 'a>(icon: Icon, on_press: M) -> Element<'a, M> {
    compact(icon, on_press, danger_icon_style)
}

fn compact<'a, M: Clone + 'a>(
    icon: Icon,
    on_press: M,
    style: fn(&Theme, Status) -> button::Style,
) -> Element<'a, M> {
    let button = button(text(icon.glyph()).size(icons::ICON_SIZE))
        .padding(tokens::XS)
        .on_press(on_press)
        .style(style);
    tip(button, icon.label())
}

/// Always with a tooltip, so no action is a bare symbol.
pub fn icon_button<'a, M: Clone + 'a>(icon: Icon, on_press: M) -> Element<'a, M> {
    icon_button_maybe(icon, Some(on_press))
}

/// Disabled when `on_press` is `None`; the widget tree is the same either way.
pub fn icon_button_maybe<'a, M: Clone + 'a>(icon: Icon, on_press: Option<M>) -> Element<'a, M> {
    let button = button(icons::icon(icon))
        .padding(tokens::S)
        .on_press_maybe(on_press)
        .style(icon_style);
    tip(button, icon.label())
}

pub fn send_icon_button<'a, M: Clone + 'a>(on_press: Option<M>) -> Element<'a, M> {
    let button = button(icons::icon(Icon::Send))
        .padding(tokens::S)
        .on_press_maybe(on_press)
        .style(primary_style);
    tip(button, Icon::Send.label())
}

/// On shows by colour and by glyph (a check after the icon), so it does not
/// rely on colour alone.
pub fn toggle_icon_button<'a, M: Clone + 'a>(
    icon: Icon,
    active: bool,
    on_press: M,
) -> Element<'a, M> {
    toggle_icon_button_labelled(icon, active, icon.label(), on_press)
}

/// A toggle with an icon and a word. Without `words_shown` (a narrow window)
/// the words move to the tooltip.
pub fn toggle_labelled_button<'a, M: Clone + 'a>(
    icon: Icon,
    words: impl Into<String>,
    words_shown: bool,
    active: bool,
    on_press: M,
) -> Element<'a, M> {
    let words: String = words.into();
    let mut content = Row::new().spacing(tokens::XS).align_y(iced::Center);
    content = content.push(icons::icon(icon));
    if words_shown {
        content = content.push(text(words.clone()).wrapping(Wrapping::None));
    }
    let button = button(content)
        .padding([tokens::S, tokens::M])
        .on_press(on_press)
        .style(if active {
            active_icon_style
        } else {
            icon_style
        });
    tip(button, words)
}

/// [`toggle_icon_button`] whose action reads differently from its icon
/// ("Unmute" on a muted microphone).
pub fn toggle_icon_button_labelled<'a, M: Clone + 'a>(
    icon: Icon,
    active: bool,
    words: impl IntoFragment<'a>,
    on_press: M,
) -> Element<'a, M> {
    // Always there, and clear while off, so the widget tree and the button's
    // width do not change with the state.
    let mark = container(icons::icon(Icon::Check)).style(move |_: &Theme| container::Style {
        text_color: (!active).then_some(Color::TRANSPARENT),
        ..container::Style::default()
    });
    let content: Element<'a, M> = row![icons::icon(icon), mark].spacing(tokens::XS).into();
    let button = button(content)
        .padding(tokens::S)
        .on_press(on_press)
        .style(if active {
            active_icon_style
        } else {
            icon_style
        });
    tip(button, words)
}

/// Every `pick_list` in the app goes through this (a test scans for it): Ctrl +
/// wheel, the zoom gesture, would change a closed one. See
/// [`crate::ui::guard`].
pub fn menu<'a, M: 'a>(list: impl Into<Element<'a, M>>) -> Element<'a, M> {
    crate::ui::guard::no_wheel(list)
}

/// A drop-down as wide as its place.
pub fn dropdown<'a, T, M>(
    options: impl std::borrow::Borrow<[T]> + 'a,
    selected: Option<T>,
    on_pick: impl Fn(T) -> M + 'a,
) -> Element<'a, M>
where
    T: ToString + PartialEq + Clone + 'a,
    M: Clone + 'a,
{
    crate::ui::guard::no_wheel(
        pick_list(options, selected, on_pick)
            .style(menu_style)
            .width(Fill),
    )
}

pub fn menu_style(theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let sem = theme::semantic(theme);
    let text_color = theme.palette().text;
    let hovered = matches!(
        status,
        pick_list::Status::Hovered | pick_list::Status::Opened { .. }
    );
    pick_list::Style {
        text_color,
        placeholder_color: text_color,
        handle_color: text_color,
        background: Background::Color(if hovered {
            sem.selection
        } else {
            sem.surface_raised
        }),
        border: Border {
            color: sem.border,
            width: 1.0,
            ..shape()
        },
    }
}

const OUTLINE: f32 = 1.5;

/// iced's own unchecked outline is about 1.3:1, and its disabled checked box
/// looks unchecked. Here the outline is 3:1 or more on the cards, and a
/// disabled checked box keeps a fill and a mark.
pub fn checkbox_style(theme: &Theme, status: checkbox::Status) -> checkbox::Style {
    let palette = theme.palette();
    let sem = theme::semantic(theme);
    // Away from the background, so a hovered fill keeps its distance from the
    // card on a light theme and on a dark one.
    let away = if theme.extended_palette().is_dark {
        Color::WHITE
    } else {
        Color::BLACK
    };
    let (checked, hovered, disabled) = match status {
        checkbox::Status::Active { is_checked } => (is_checked, false, false),
        checkbox::Status::Hovered { is_checked } => (is_checked, true, false),
        checkbox::Status::Disabled { is_checked } => (is_checked, false, true),
    };
    let outline = |color| Border {
        color,
        width: OUTLINE,
        radius: border::radius(tokens::SMALL),
    };
    if checked {
        let fill = if disabled {
            sem.badge
        } else if hovered {
            theme::mix(sem.highlight, away, 0.2)
        } else {
            sem.highlight
        };
        checkbox::Style {
            background: Background::Color(fill),
            icon_color: if disabled {
                sem.badge_text
            } else {
                sem.highlight_text
            },
            // Differs from an enabled box even in a theme whose two accents are
            // one colour.
            border: outline(if disabled { sem.border } else { fill }),
            text_color: disabled.then_some(sem.muted),
        }
    } else {
        checkbox::Style {
            background: Background::Color(if disabled {
                theme::mix(sem.surface_raised, sem.border, theme::DISABLED_BOX_MIX)
            } else if hovered {
                sem.message_hover
            } else {
                Color::TRANSPARENT
            }),
            icon_color: palette.text,
            border: outline(if hovered { palette.primary } else { sem.border }),
            text_color: disabled.then_some(sem.muted),
        }
    }
}

/// An outline of 3:1 or more on the cards (iced's own is about 1.3:1) and a
/// placeholder of 4.5:1 or more.
pub fn text_input_style(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let palette = theme.palette();
    let sem = theme::semantic(theme);
    let (color, width) = match status {
        text_input::Status::Active | text_input::Status::Disabled => (sem.border, 1.0),
        text_input::Status::Hovered => (palette.text, 1.0),
        text_input::Status::Focused { .. } => (sem.focus, 2.0),
    };
    let disabled = matches!(status, text_input::Status::Disabled);
    text_input::Style {
        background: Background::Color(if disabled {
            sem.surface
        } else {
            palette.background
        }),
        border: Border {
            color,
            width,
            radius: border::radius(tokens::SMALL),
        },
        icon: sem.muted,
        placeholder: sem.muted,
        value: if disabled { sem.muted } else { palette.text },
        selection: theme.extended_palette().primary.weak.color,
    }
}

pub fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme::semantic(theme).muted),
    }
}

pub fn card_style(theme: &Theme) -> container::Style {
    let sem = theme::semantic(theme);
    container::Style {
        background: Some(Background::Color(sem.surface_raised)),
        border: Border {
            color: sem.border,
            width: 1.0,
            ..border::rounded(tokens::LARGE)
        },
        ..container::Style::default()
    }
}

pub fn panel_style(theme: &Theme) -> container::Style {
    let sem = theme::semantic(theme);
    container::Style {
        background: Some(Background::Color(sem.surface)),
        border: Border {
            color: sem.border,
            width: 1.0,
            ..border::rounded(tokens::MEDIUM)
        },
        ..container::Style::default()
    }
}

pub fn sidebar_style(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(theme::semantic(theme).sidebar)),
        ..container::Style::default()
    }
}

pub fn surface_style(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(theme::semantic(theme).surface)),
        ..container::Style::default()
    }
}

fn backdrop_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.6))),
        ..container::Style::default()
    }
}

fn tag_style(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(theme::semantic(theme).selection)),
        text_color: Some(theme.palette().text),
        border: border::rounded(tokens::SMALL),
        ..container::Style::default()
    }
}

/// The text is nudged toward black or white where the palette's colour is under
/// 4.5:1.
pub fn severity_tag_style(severity: Severity) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let sem = theme::semantic(theme);
        let background = match severity {
            Severity::Danger => sem.danger_soft,
            _ => sem.surface_raised,
        };
        let color = severity.color(theme);
        container::Style {
            background: Some(Background::Color(background)),
            text_color: Some(theme::readable_on(color, background)),
            border: Border {
                color,
                width: 1.0,
                radius: border::rounded(tokens::SMALL).radius,
            },
            ..container::Style::default()
        }
    }
}

fn badge_style(theme: &Theme) -> container::Style {
    let sem = theme::semantic(theme);
    container::Style {
        background: Some(Background::Color(sem.badge)),
        text_color: Some(sem.badge_text),
        border: border::rounded(tokens::ROUND),
        ..container::Style::default()
    }
}

pub const QUOTE_BAR_WIDTH: f32 = 3.0;

pub fn quote_bar_style(theme: &Theme) -> rule::Style {
    rule::Style {
        color: theme.palette().primary,
        radius: border::rounded(tokens::SMALL).radius,
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

pub fn quote_bar<'a, M: 'a>() -> Element<'a, M> {
    rule::vertical(QUOTE_BAR_WIDTH)
        .style(quote_bar_style)
        .into()
}

pub fn quote_surface_style(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(theme::semantic(theme).surface)),
        border: border::rounded(tokens::SMALL),
        ..container::Style::default()
    }
}

/// `own`: the count includes your reaction.
pub fn chip_style(own: bool) -> impl Fn(&Theme, Status) -> button::Style {
    move |theme, status| {
        let sem = theme::semantic(theme);
        let text_color = theme.palette().text;
        let (fill, outline) = if own {
            (sem.selection, theme.palette().primary)
        } else {
            (sem.surface_raised, sem.border)
        };
        let background = match status {
            Status::Hovered => theme::mix(fill, text_color, 0.08),
            Status::Pressed => theme::mix(fill, text_color, 0.16),
            Status::Active | Status::Disabled => fill,
        };
        filled(
            background,
            text_color,
            Border {
                color: outline,
                width: 1.0,
                radius: border::rounded(tokens::ROUND).radius,
            },
        )
    }
}

pub fn banner_style(severity: Severity) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let sem = theme::semantic(theme);
        let background = match severity {
            Severity::Danger => sem.danger_soft,
            _ => sem.surface_raised,
        };
        container::Style {
            background: Some(Background::Color(background)),
            text_color: Some(theme.palette().text),
            border: Border {
                color: severity.color(theme),
                width: 1.0,
                ..shape()
            },
            ..container::Style::default()
        }
    }
}

pub fn card<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    container(content)
        .padding(tokens::L)
        .style(panel_style)
        .into()
}

const MODAL_PADDING: f32 = 20.0;

/// In the middle of a dimmed window; it takes every click.
pub fn modal<'a, M: 'a>(content: impl Into<Element<'a, M>>, width: f32) -> Element<'a, M> {
    opaque(
        container(
            container(content)
                .padding(MODAL_PADDING)
                .max_width(width)
                .style(card_style),
        )
        .center(Fill)
        .style(backdrop_style),
    )
}

/// A [`modal`] that takes the height the window has, up to 620 pixels with its
/// padding, so it does not jump between pages of different lengths.
pub fn tall_modal<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    width: f32,
    window_height: f32,
) -> Element<'a, M> {
    const HEIGHT: f32 = 620.0;
    const MIN_HEIGHT: f32 = 240.0;
    let height = (window_height - 2.0 * MODAL_PADDING - 2.0 * tokens::L)
        .clamp(MIN_HEIGHT, HEIGHT - 2.0 * MODAL_PADDING);
    modal(container(content).height(height), width)
}

/// What a dialog's header, footer, spacing and padding take from the window's
/// height.
pub const DIALOG_CHROME: f32 = 260.0;
/// The least height of a dialog's body, in a very small window.
const DIALOG_MIN_BODY: f32 = 120.0;

/// Breaks inside a word when there is no other break, so a long name or ID is
/// never drawn past its box.
pub fn words<'a>(label: impl IntoFragment<'a>) -> text::Text<'a> {
    text(label).wrapping(BANNER_WRAPPING)
}

pub fn page_heading<'a, M: 'a>(label: impl IntoFragment<'a>) -> Element<'a, M> {
    words(label).size(tokens::TITLE).into()
}

/// A muted sentence at body size.
pub fn note<'a, M: 'a>(label: impl IntoFragment<'a>) -> Element<'a, M> {
    words(label).size(tokens::BODY).style(muted).into()
}

/// A muted sentence in small print.
pub fn caption<'a, M: 'a>(label: impl IntoFragment<'a>) -> Element<'a, M> {
    words(label).size(tokens::CAPTION).style(muted).into()
}

/// A setting: its name in a column of `label_width`, then its control.
pub fn setting_row<'a, M: 'a>(
    label_width: f32,
    label: impl IntoFragment<'a>,
    control: impl Into<Element<'a, M>>,
) -> Element<'a, M> {
    row![
        words(label).width(label_width),
        container(control).width(Fill)
    ]
    .spacing(tokens::S)
    .align_y(iced::Center)
    .into()
}

/// The title wraps rather than runs under the button.
pub fn dialog_header<'a, M: Clone + 'a>(
    title: impl IntoFragment<'a>,
    on_close: M,
) -> Element<'a, M> {
    row![
        words(title).size(tokens::HEADLINE).width(Fill),
        icon_button(Icon::Close, on_close)
    ]
    .spacing(tokens::M)
    .align_y(iced::Center)
    .into()
}

/// `actions` at the right, the main one last, far enough apart that a slip does
/// not press a destructive one.
pub fn dialog_footer<'a, M: 'a>(actions: Vec<Element<'a, M>>) -> Element<'a, M> {
    row![space().width(Fill)]
        .extend(actions)
        .spacing(tokens::M)
        .align_y(iced::Center)
        .into()
}

/// The way back at the left, the main action at the right, so a second click on
/// what opened a question cannot answer it. A slot with nothing is an empty
/// space, so the other keeps its place.
pub fn split_footer<'a, M: 'a>(
    left: Option<Element<'a, M>>,
    right: Option<Element<'a, M>>,
) -> Element<'a, M> {
    row![
        left.unwrap_or_else(|| space().into()),
        space().width(Fill),
        right.unwrap_or_else(|| space().into()),
    ]
    .spacing(tokens::M)
    .align_y(iced::Center)
    .into()
}

/// The `body` scrolls when the window is too short, with a scrollbar beside it
/// and never over a button. The `footer` stays in view, and its slot is always
/// there so the widgets keep their places. `window_height` is what the window
/// leaves for the card.
pub fn dialog<'a, M: 'a>(
    header: Element<'a, M>,
    body: Element<'a, M>,
    footer: Option<Element<'a, M>>,
    width: f32,
    window_height: f32,
) -> Element<'a, M> {
    let room = (window_height - DIALOG_CHROME).max(DIALOG_MIN_BODY);
    let body = container(scrollable(body).spacing(tokens::S).width(Fill)).max_height(room);
    let footer = footer.unwrap_or_else(|| space().into());
    modal(column![header, body, footer].spacing(tokens::L), width)
}

/// Near the top of the window, such as the room switcher; it takes every click.
pub fn palette<'a, M: 'a>(content: impl Into<Element<'a, M>>, width: f32) -> Element<'a, M> {
    opaque(
        container(
            container(content)
                .padding(tokens::L)
                .max_width(width)
                .style(card_style),
        )
        .center_x(Fill)
        .height(Fill)
        .padding(iced::Padding {
            top: PALETTE_TOP,
            ..iced::Padding::ZERO
        })
        .style(backdrop_style),
    )
}

/// From the top of the window.
pub const PALETTE_TOP: f32 = 72.0;

pub fn section<'a, M: 'a>(title: &'a str, body: impl Into<Element<'a, M>>) -> Element<'a, M> {
    column![text(title).size(tokens::TITLE), body.into()]
        .spacing(tokens::S)
        .into()
}

pub fn tag<'a, M: 'a>(label: impl IntoFragment<'a>) -> Element<'a, M> {
    container(text(label).size(tokens::CAPTION))
        .padding([1.0, tokens::S])
        .style(tag_style)
        .into()
}

pub fn icon_tag_style(highlight: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        if highlight {
            let sem = theme::semantic(theme);
            container::Style {
                background: Some(Background::Color(sem.highlight)),
                text_color: Some(sem.highlight_text),
                border: border::rounded(tokens::SMALL),
                ..container::Style::default()
            }
        } else {
            tag_style(theme)
        }
    }
}

fn outline_tag_style(theme: &Theme) -> container::Style {
    container::Style {
        border: Border {
            color: theme::semantic(theme).border,
            width: 1.0,
            ..border::rounded(tokens::SMALL)
        },
        ..container::Style::default()
    }
}

/// For what is there but not in use, such as the other graphics backends.
pub fn outline_tag<'a, M: 'a>(label: impl IntoFragment<'a>) -> Element<'a, M> {
    container(
        text(label)
            .size(tokens::CAPTION)
            .style(muted)
            .wrapping(BANNER_WRAPPING),
    )
    .padding([1.0, tokens::S])
    .style(outline_tag_style)
    .into()
}

pub fn focus_surface_style(theme: &Theme) -> container::Style {
    let sem = theme::semantic(theme);
    container::Style {
        background: Some(Background::Color(sem.selection)),
        text_color: Some(theme.palette().text),
        border: Border {
            color: sem.focus,
            width: 2.0,
            ..shape()
        },
        ..container::Style::default()
    }
}

/// The size of a waiting [`focus_surface`], so the box does not move when it
/// starts waiting.
fn idle_surface_style(_theme: &Theme) -> container::Style {
    container::Style {
        border: Border {
            color: Color::TRANSPARENT,
            width: 2.0,
            ..shape()
        },
        ..container::Style::default()
    }
}

/// A box that says "this is waiting for you", such as the key capture.
pub fn focus_surface<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    waiting: bool,
) -> Element<'a, M> {
    container(content)
        .padding(tokens::M)
        .width(Fill)
        .style(if waiting {
            focus_surface_style
        } else {
            idle_surface_style
        })
        .into()
}

pub fn meter_bar_style(zone: Severity) -> impl Fn(&Theme) -> progress_bar::Style {
    move |theme| {
        let sem = theme::semantic(theme);
        progress_bar::Style {
            background: Background::Color(sem.surface),
            bar: Background::Color(zone.color(theme)),
            border: Border {
                color: sem.border,
                width: 1.0,
                ..border::rounded(tokens::SMALL)
            },
        }
    }
}

/// `fill` is from 0 to 1.
pub fn meter_bar<'a, M: 'a>(fill: f32, zone: Severity) -> Element<'a, M> {
    progress_bar(0.0..=1.0, fill.clamp(0.0, 1.0))
        .girth(tokens::M)
        .style(meter_bar_style(zone))
        .into()
}

/// Stands where a control, such as a slider, is switched off. `fill` is from 0
/// to 1.
pub fn disabled_bar<'a, M: 'a>(fill: f32) -> Element<'a, M> {
    progress_bar(0.0..=1.0, fill.clamp(0.0, 1.0))
        .girth(tokens::M)
        .style(|theme: &Theme| {
            let sem = theme::semantic(theme);
            progress_bar::Style {
                background: Background::Color(sem.surface),
                bar: Background::Color(sem.border),
                border: Border {
                    color: sem.border,
                    width: 1.0,
                    ..border::rounded(tokens::SMALL)
                },
            }
        })
        .into()
}

pub fn icon_tag<'a, M: 'a>(icon: Icon, label: String, highlight: bool) -> Element<'a, M> {
    container(
        row![
            text(icon.glyph()).size(icons::ICON_SIZE),
            text(label).size(tokens::CAPTION)
        ]
        .spacing(tokens::XS)
        .align_y(iced::Center),
    )
    .padding([1.0, tokens::S])
    .style(icon_tag_style(highlight))
    .into()
}

/// The words say the same, so the colour is never the only sign.
pub fn severity_tag<'a, M: 'a>(severity: Severity, label: &'a str) -> Element<'a, M> {
    container(text(label).size(tokens::CAPTION))
        .padding([1.0, tokens::S])
        .style(severity_tag_style(severity))
        .into()
}

pub fn badge_text(count: u64) -> String {
    if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    }
}

pub fn count_badge<'a, M: 'a>(count: u64) -> Element<'a, M> {
    container(text(badge_text(count)).size(tokens::CAPTION))
        .padding([1.0, 6.0])
        .style(badge_style)
        .into()
}

/// A glyph break when a word (a long host) has no other, so nothing is drawn
/// past the bar. The layout tests measure with it.
pub(crate) const BANNER_WRAPPING: Wrapping = Wrapping::WordOrGlyph;

pub fn banner<'a, M: 'a>(severity: Severity, message: impl IntoFragment<'a>) -> Element<'a, M> {
    container(
        row![
            icons::icon(severity.icon()),
            text(message).width(Fill).wrapping(BANNER_WRAPPING)
        ]
        .spacing(tokens::S)
        .align_y(iced::Center),
    )
    .padding(tokens::M)
    .width(Fill)
    .style(banner_style(severity))
    .into()
}

/// A [`banner`] with buttons on a row below the words: beside them the buttons
/// would take their width first, and the end of a long host would be hidden.
pub fn banner_with<'a, M: 'a>(
    severity: Severity,
    message: impl IntoFragment<'a>,
    actions: Vec<Element<'a, M>>,
) -> Element<'a, M> {
    let words = row![
        icons::icon(severity.icon()),
        text(message).width(Fill).wrapping(BANNER_WRAPPING)
    ]
    .spacing(tokens::S)
    .align_y(iced::Center);
    let buttons = row(actions).spacing(tokens::S);
    container(
        column![words, buttons]
            .spacing(tokens::S)
            .align_x(iced::Right),
    )
    .padding(tokens::M)
    .width(Fill)
    .style(banner_style(severity))
    .into()
}

pub fn empty_state<'a, M: 'a>(title: &'a str, hint: &'a str) -> Element<'a, M> {
    container(
        column![
            text(title).size(tokens::BODY_LARGE),
            text(hint).size(tokens::CAPTION).style(muted)
        ]
        .spacing(tokens::XS)
        .align_x(iced::Center),
    )
    .padding(tokens::XL)
    .center_x(Fill)
    .into()
}

pub fn field<'a, M: 'a>(label: &'a str, input: impl Into<Element<'a, M>>) -> Element<'a, M> {
    column![text(label).size(tokens::CAPTION).style(muted), input.into()]
        .spacing(tokens::XS)
        .into()
}

pub fn divider<'a, M: 'a>() -> Element<'a, M> {
    rule::horizontal(1)
        .style(|theme: &Theme| rule::Style {
            color: theme::semantic(theme).border,
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
        .into()
}

pub fn vertical_divider<'a, M: 'a>() -> Element<'a, M> {
    rule::vertical(1)
        .style(|theme: &Theme| rule::Style {
            color: theme::semantic(theme).border,
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
        .into()
}

pub fn avatar<'a, M: 'a>(
    user: &UserId,
    name: &str,
    avatar: Option<&AvatarId>,
    avatars: &Avatars,
) -> Element<'a, M> {
    avatar_sized(user, name, avatar, avatars, PERSON_SLOT)
}

pub fn avatar_sized<'a, M: 'a>(
    user: &UserId,
    name: &str,
    avatar: Option<&AvatarId>,
    avatars: &Avatars,
    size: f32,
) -> Element<'a, M> {
    let look = AvatarLook {
        size,
        radius: size / 2.0,
        font: 14.0 * size / PERSON_SLOT,
        alpha: 1.0,
    };
    let id = RoomId::from(user.as_str());
    ready_avatar(avatar, avatars, look).unwrap_or_else(|| initials_avatar(name, &id, look))
}

#[derive(Clone, Copy)]
pub(crate) struct AvatarLook {
    pub size: f32,
    pub radius: f32,
    /// The size of the initials.
    pub font: f32,
    /// The opacity.
    pub alpha: f32,
}

/// The decoded image, once it arrived.
pub(crate) fn ready_avatar<'a, M: 'a>(
    avatar: Option<&AvatarId>,
    avatars: &Avatars,
    look: AvatarLook,
) -> Option<Element<'a, M>> {
    match avatars.state(avatar?)? {
        AvatarState::Ready(handle) => Some(
            image(handle.clone())
                .width(look.size)
                .height(look.size)
                .border_radius(look.radius)
                .opacity(look.alpha)
                .into(),
        ),
        AvatarState::Unavailable => None,
    }
}

/// The initials of `name`, which must be sanitised already, on the colour of
/// `id`.
pub(crate) fn initials_avatar<'a, M: 'a>(
    name: &str,
    id: &RoomId,
    look: AvatarLook,
) -> Element<'a, M> {
    let label = initials(name);
    let fill = (label != NEUTRAL_INITIALS).then(|| placeholder_color(id));
    initials_box(label, fill, look)
}

/// `label` on `fill`, or on the muted colour without one.
pub(crate) fn initials_box<'a, M: 'a>(
    label: String,
    fill: Option<Color>,
    look: AvatarLook,
) -> Element<'a, M> {
    let AvatarLook {
        size,
        radius,
        font,
        alpha,
    } = look;
    container(text(label).size(font).color(Color {
        a: alpha,
        ..Color::WHITE
    }))
    .width(size)
    .height(size)
    .center_x(size)
    .center_y(size)
    .style(move |t| container::Style {
        background: Some(Background::Color(Color {
            a: alpha,
            ..fill.unwrap_or_else(|| theme::semantic(t).muted)
        })),
        border: border::rounded(radius),
        ..container::Style::default()
    })
    .into()
}

/// Transparent while they do not talk, so the layout never moves.
pub fn speaking_ring<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    speaking: bool,
) -> Element<'a, M> {
    speaking_ring_sized(content, PERSON_SLOT, speaking)
}

pub fn speaking_ring_sized<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    size: f32,
    speaking: bool,
) -> Element<'a, M> {
    container(content)
        .padding(SPEAKING_RING)
        .style(move |theme: &Theme| container::Style {
            border: border::rounded(size / 2.0 + SPEAKING_RING)
                .width(SPEAKING_RING)
                .color(if speaking {
                    theme::semantic(theme).speaking
                } else {
                    Color::TRANSPARENT
                }),
            ..container::Style::default()
        })
        .into()
}

pub fn page_nav<'a, M: Clone + 'a>(
    pages: &[&'a str],
    current: usize,
    on_select: impl Fn(usize) -> M,
) -> Element<'a, M> {
    let entries: Vec<(&'a str, bool)> = pages.iter().map(|page| (*page, false)).collect();
    page_nav_levels(&entries, current, on_select)
}

/// An entry flagged `true` is indented under the one above it.
pub fn page_nav_levels<'a, M: Clone + 'a>(
    pages: &[(&'a str, bool)],
    current: usize,
    on_select: impl Fn(usize) -> M,
) -> Element<'a, M> {
    let mut list = Column::new().spacing(tokens::XS);
    for (index, (page, nested)) in pages.iter().enumerate() {
        let style = if index == current {
            secondary_style
        } else {
            ghost_style
        };
        let indent = if *nested { tokens::L } else { 0.0 };
        list = list.push(
            button(text(*page))
                .width(Fill)
                .padding(iced::Padding::from([tokens::S, tokens::M]).left(tokens::M + indent))
                .on_press(on_select(index))
                .style(style),
        );
    }
    list.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::contrast;
    use iced::widget::button::Status;
    use iced::{Background, Color, Theme};

    const STATUSES: [Status; 4] = [
        Status::Active,
        Status::Hovered,
        Status::Pressed,
        Status::Disabled,
    ];

    const SEVERITIES: [Severity; 4] = [
        Severity::Info,
        Severity::Success,
        Severity::Warning,
        Severity::Danger,
    ];

    /// Twicecat and every fixture theme (`theme::test_themes()`).
    fn themes() -> Vec<(String, Theme)> {
        theme::test_themes()
            .into_iter()
            .map(|t| (t.to_string(), t))
            .collect()
    }

    /// The colour a style's text sits on: its own background, or the window's.
    fn behind(style: &button::Style, theme: &Theme) -> Color {
        match style.background {
            Some(Background::Color(c)) => c,
            _ => theme.palette().background,
        }
    }

    #[test]
    fn the_danger_icon_glyph_is_readable_in_every_status() {
        for (theme_name, theme) in themes() {
            let _ = &theme_name;
            let card = theme::semantic(&theme).surface_raised;
            for status in STATUSES {
                let s = danger_icon_style(&theme, status);
                let back = if status == Status::Active {
                    card
                } else {
                    behind(&s, &theme)
                };
                let need = if status == Status::Disabled { 3.0 } else { 4.5 };
                let ratio = contrast(s.text_color, back);
                assert!(ratio >= need, "{status:?}: {ratio} < {need}");
            }
        }
    }

    #[test]
    fn every_button_style_is_readable_in_every_status() {
        type StyleFn = fn(&Theme, Status) -> button::Style;
        let styles: [(&str, StyleFn); 6] = [
            ("primary", primary_style),
            ("secondary", secondary_style),
            ("ghost", ghost_style),
            ("danger", danger_style),
            ("icon", icon_style),
            ("active icon", active_icon_style),
        ];
        for (theme_name, theme) in themes() {
            for (name, style) in styles {
                for status in STATUSES {
                    let s = style(&theme, status);
                    let ratio = contrast(s.text_color, behind(&s, &theme));
                    let need = if status == Status::Disabled { 3.0 } else { 4.5 };
                    assert!(
                        ratio >= need,
                        "{theme_name} {name} {status:?}: {ratio} < {need}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_focus_surface_and_the_outline_tag_are_readable() {
        for (theme_name, theme) in themes() {
            let _ = &theme_name;
            let sem = theme::semantic(&theme);
            let style = focus_surface_style(&theme);
            let Some(Background::Color(back)) = style.background else {
                panic!("a fill");
            };
            let text = style.text_color.expect("a text colour");
            assert!(contrast(text, back) >= 4.5, "text on the focus surface");
            // The outline is a non-text mark (WCAG 1.4.11).
            assert!(
                contrast(style.border.color, back) >= 3.0
                    && contrast(style.border.color, sem.surface_raised) >= 3.0,
                "the focus outline"
            );
            assert!(
                contrast(sem.muted, sem.surface_raised) >= 4.5,
                "muted words on the card"
            );
        }
    }

    #[test]
    fn the_meter_zones_are_visible_on_the_card() {
        for (theme_name, theme) in themes() {
            let _ = &theme_name;
            let sem = theme::semantic(&theme);
            for zone in [Severity::Success, Severity::Warning, Severity::Danger] {
                let style = meter_bar_style(zone)(&theme);
                let Background::Color(bar) = style.bar else {
                    panic!("a colour");
                };
                let Background::Color(track) = style.background else {
                    panic!("a colour");
                };
                // A non-text mark: the bar against its track (WCAG 1.4.11).
                assert!(
                    contrast(bar, track) >= 3.0,
                    "{zone:?}: bar on track {}",
                    contrast(bar, track)
                );
                assert!(
                    contrast(style.border.color, sem.surface_raised) >= 1.2,
                    "the track has an outline"
                );
            }
        }
    }

    #[test]
    fn the_modal_card_is_raised_and_round() {
        for (name, theme) in themes() {
            let sem = crate::theme::semantic(&theme);
            let style = card_style(&theme);
            assert_eq!(
                style.background,
                Some(Background::Color(sem.surface_raised)),
                "{name}"
            );
            assert_eq!(
                style.border.radius,
                iced::border::Radius::from(tokens::LARGE),
                "{name}"
            );
        }
    }

    /// The test themes and 40 random accepted ones (fewer than the registry holds): the form controls read
    /// the outline and accent colours directly, so they are checked over
    /// everything `resolve` lets through.
    fn form_themes() -> Vec<(String, Theme)> {
        let random = theme::random_accepted_themes(0xf0f0_0001, 40);
        themes()
            .into_iter()
            .chain(random.into_iter().map(|t| (t.to_string(), t)))
            .collect()
    }

    fn all_themes() -> Vec<(String, Theme)> {
        themes()
    }

    #[test]
    fn an_icon_tag_is_readable_and_highlights_with_the_highlight() {
        for (name, theme) in all_themes() {
            for highlight in [false, true] {
                let style = icon_tag_style(highlight)(&theme);
                let Some(Background::Color(bg)) = style.background else {
                    panic!("{name}: no background");
                };
                let text = style.text_color.expect("the tag sets its text colour");
                assert!(contrast(text, bg) >= 4.5, "{name} highlight={highlight}");
                let sem = crate::theme::semantic(&theme);
                assert_eq!(bg == sem.highlight, highlight, "{name}");
            }
        }
        let _: Element<'_, ()> = icon_tag(Icon::Speaker, "2".to_owned(), true);
    }

    #[test]
    fn a_severity_tag_is_readable_and_in_its_severity_colour() {
        for (name, theme) in all_themes() {
            for severity in SEVERITIES {
                let style = severity_tag_style(severity)(&theme);
                let Some(Background::Color(bg)) = style.background else {
                    panic!("{name} {severity:?}: no background");
                };
                let text = style.text_color.expect("the tag sets its text colour");
                assert!(
                    contrast(text, bg) >= 4.5,
                    "{name} {severity:?}: text {} < 4.5",
                    contrast(text, bg)
                );
                assert_eq!(style.border.width, 1.0, "{name} {severity:?}");
                assert!(
                    contrast(style.border.color, bg) >= 3.0,
                    "{name} {severity:?}: border"
                );
            }
            let danger = severity_tag_style(Severity::Danger)(&theme);
            assert_eq!(
                danger.text_color,
                Some(crate::theme::readable_on(
                    theme.palette().danger,
                    crate::theme::semantic(&theme).danger_soft
                )),
                "{name}"
            );
            assert_eq!(danger.border.color, theme.palette().danger, "{name}");
        }
    }

    #[test]
    fn the_severity_colours_are_far_apart_so_trust_states_do_not_look_alike() {
        for (name, theme) in all_themes() {
            let colours: Vec<_> = SEVERITIES
                .into_iter()
                .map(|s| (s, severity_tag_style(s)(&theme).border.color))
                .collect();
            for (i, (a, ac)) in colours.iter().enumerate() {
                for (b, bc) in &colours[i + 1..] {
                    let d = theme::delta_e76(*ac, *bc);
                    assert!(d >= 20.0, "{name}: {a:?} and {b:?} only dE {d} apart");
                }
            }
        }
    }

    #[test]
    fn severities_have_distinct_marks_and_the_banner_text_is_readable() {
        let marks: std::collections::HashSet<_> =
            SEVERITIES.into_iter().map(|s| s.icon()).collect();
        assert_eq!(marks.len(), 4);
        for (name, theme) in themes() {
            for severity in SEVERITIES {
                let style = banner_style(severity)(&theme);
                let Some(Background::Color(bg)) = style.background else {
                    panic!("{name} {severity:?}: no background");
                };
                assert!(
                    contrast(theme.palette().text, bg) >= 4.5,
                    "{name} {severity:?}"
                );
            }
        }
    }

    #[test]
    fn badges_read_as_numbers() {
        assert_eq!(badge_text(0), "0");
        assert_eq!(badge_text(7), "7");
        assert_eq!(badge_text(99), "99");
        assert_eq!(badge_text(100), "99+");
    }

    #[test]
    fn the_widgets_build() {
        #[derive(Clone)]
        struct Msg;
        let built: Vec<Element<'_, Msg>> = vec![
            primary_button("Save", Some(Msg)).into(),
            secondary_button("Cancel", None).into(),
            ghost_button("More", Some(Msg)).into(),
            danger_button("Delete", Some(Msg)).into(),
            icon_button(Icon::Close, Msg),
            toggle_icon_button(Icon::Mic, true, Msg),
            toggle_icon_button(Icon::Mic, false, Msg),
            card("body"),
            modal("body", 400.0),
            section("Title", "body"),
            tag("Voice"),
            count_badge(120),
            banner(Severity::Warning, "Careful"),
            empty_state("Nothing here", "Try again"),
            field("Name", "input"),
            divider(),
            speaking_ring(iced::widget::text("a"), true),
            page_nav(&["One", "Two"], 1, |_| Msg),
            vertical_divider(),
            tag("Voice"),
            primary_button(String::from("Join call (3)"), Some(Msg)).into(),
        ];
        assert_eq!(built.len(), 21);
    }

    #[test]
    fn the_menu_box_is_readable_in_every_state() {
        for (name, theme) in themes() {
            for status in [
                pick_list::Status::Active,
                pick_list::Status::Hovered,
                pick_list::Status::Opened { is_hovered: false },
            ] {
                let style = menu_style(&theme, status);
                let Background::Color(bg) = style.background else {
                    panic!("{name}: no background");
                };
                assert!(contrast(style.text_color, bg) >= 4.5, "{name} {status:?}");
                assert!(
                    contrast(style.placeholder_color, bg) >= 4.5,
                    "{name} {status:?}"
                );
            }
        }
    }

    #[test]
    fn the_pane_backgrounds_are_the_sidebar_and_surface_colours() {
        for (name, theme) in themes() {
            let sem = crate::theme::semantic(&theme);
            assert_eq!(
                sidebar_style(&theme).background,
                Some(Background::Color(sem.sidebar)),
                "{name}"
            );
            assert_eq!(
                surface_style(&theme).background,
                Some(Background::Color(sem.surface)),
                "{name}"
            );
            for style in [sidebar_style(&theme), surface_style(&theme)] {
                let Some(Background::Color(bg)) = style.background else {
                    panic!("{name}: no background");
                };
                assert!(contrast(theme.palette().text, bg) >= 4.5, "{name}");
                assert!(contrast(sem.muted, bg) >= 4.5, "{name} muted");
            }
        }
    }

    #[test]
    fn the_person_slot_is_the_old_one() {
        assert_eq!(PERSON_SLOT, 36.0);
    }

    #[test]
    fn a_reaction_chip_is_outlined_in_the_accent_only_when_it_is_yours() {
        for (name, theme) in themes() {
            for status in STATUSES {
                let own = chip_style(true)(&theme, status);
                let other = chip_style(false)(&theme, status);
                assert_eq!(own.border.color, theme.palette().primary, "{name}");
                assert!(own.border.width >= 1.0, "{name}: an outline");
                assert_ne!(other.border.color, theme.palette().primary, "{name}");
                assert_eq!(own.border.radius, border::rounded(tokens::ROUND).radius);
                for style in [own, other] {
                    let ratio = contrast(style.text_color, behind(&style, &theme));
                    assert!(ratio >= 4.5, "{name} {status:?}: {ratio:.2}");
                }
            }
        }
    }

    #[test]
    fn quotes_sit_on_the_surface_behind_a_three_pixel_accent_bar() {
        for (name, theme) in themes() {
            let sem = theme::semantic(&theme);
            let style = quote_surface_style(&theme);
            assert_eq!(
                style.background,
                Some(Background::Color(sem.surface)),
                "{name}"
            );
            // Text on it is the palette's, which every theme keeps readable
            // on the surface.
            assert!(contrast(theme.palette().text, sem.surface) >= 4.5, "{name}");
            assert!(
                contrast(sem.muted, sem.surface) >= 4.5,
                "{name}: muted text"
            );
            assert_eq!(quote_bar_style(&theme).color, theme.palette().primary);
        }
        assert_eq!(QUOTE_BAR_WIDTH, 3.0);
    }

    /// What a control's box looks like on `card`: its fill if opaque, else
    /// the card showing through.
    fn shown(background: Background, card: Color) -> Color {
        match background {
            Background::Color(c) if c.a >= 1.0 => c,
            _ => card,
        }
    }

    fn cards(theme: &Theme) -> [(&'static str, Color); 3] {
        let sem = theme::semantic(theme);
        [
            ("background", theme.palette().background),
            ("surface", sem.surface),
            ("surface-raised", sem.surface_raised),
        ]
    }

    #[test]
    fn a_checkbox_shows_whether_it_is_checked_in_every_status() {
        for (theme_name, theme) in form_themes() {
            let _ = &theme_name;
            for (card_name, card) in cards(&theme) {
                for checked in [false, true] {
                    for status in [
                        checkbox::Status::Active {
                            is_checked: checked,
                        },
                        checkbox::Status::Hovered {
                            is_checked: checked,
                        },
                        checkbox::Status::Disabled {
                            is_checked: checked,
                        },
                    ] {
                        let style = checkbox_style(&theme, status);
                        let what = format!("{card_name} {status:?}");
                        // Its outline is seen (WCAG 1.4.11).
                        assert!(
                            contrast(style.border.color, card) >= 3.0,
                            "{what}: border {:.2}",
                            contrast(style.border.color, card)
                        );
                        if checked {
                            // A filled box that stands out from the card, with a
                            // glyph that stands out from the fill.
                            let fill = shown(style.background, card);
                            assert!(
                                contrast(fill, card) >= 3.0,
                                "{what}: fill {:.2}",
                                contrast(fill, card)
                            );
                            assert!(
                                contrast(style.icon_color, fill) >= 3.0,
                                "{what}: check mark {:.2}",
                                contrast(style.icon_color, fill)
                            );
                            // Not the look of the same status unchecked.
                            let off = checkbox_style(
                                &theme,
                                match status {
                                    checkbox::Status::Active { .. } => {
                                        checkbox::Status::Active { is_checked: false }
                                    }
                                    checkbox::Status::Hovered { .. } => {
                                        checkbox::Status::Hovered { is_checked: false }
                                    }
                                    checkbox::Status::Disabled { .. } => {
                                        checkbox::Status::Disabled { is_checked: false }
                                    }
                                },
                            );
                            let unchecked = shown(off.background, card);
                            assert!(
                                contrast(fill, unchecked) >= 3.0,
                                "{what}: checked vs unchecked {:.2}",
                                contrast(fill, unchecked)
                            );
                        }
                    }
                }
                // A disabled box does not look like an enabled one.
                for checked in [false, true] {
                    let on = checkbox_style(
                        &theme,
                        checkbox::Status::Active {
                            is_checked: checked,
                        },
                    );
                    let off = checkbox_style(
                        &theme,
                        checkbox::Status::Disabled {
                            is_checked: checked,
                        },
                    );
                    assert!(
                        on.background != off.background || on.border.color != off.border.color,
                        "{card_name}: disabled looks enabled (checked: {checked})"
                    );
                }
            }
        }
    }

    #[test]
    fn a_text_field_has_a_visible_outline_and_a_focus_ring_in_every_status() {
        for (theme_name, theme) in form_themes() {
            let _ = &theme_name;
            let sem = theme::semantic(&theme);
            let statuses = [
                text_input::Status::Active,
                text_input::Status::Hovered,
                text_input::Status::Focused { is_hovered: false },
                text_input::Status::Focused { is_hovered: true },
                text_input::Status::Disabled,
            ];
            for (card_name, card) in cards(&theme) {
                for status in statuses {
                    let style = text_input_style(&theme, status);
                    let what = format!("{card_name} {status:?}");
                    assert!(
                        contrast(style.border.color, card) >= 3.0,
                        "{what}: border {:.2}",
                        contrast(style.border.color, card)
                    );
                    let Background::Color(fill) = style.background else {
                        panic!("{what}: no fill");
                    };
                    assert!(contrast(style.value, fill) >= 4.5, "{what}: value");
                    assert!(
                        contrast(style.placeholder, fill) >= 4.5,
                        "{what}: placeholder {:.2}",
                        contrast(style.placeholder, fill)
                    );
                }
            }
            for status in [
                text_input::Status::Focused { is_hovered: false },
                text_input::Status::Focused { is_hovered: true },
            ] {
                assert_eq!(text_input_style(&theme, status).border.color, sem.focus);
            }
            let idle = text_input_style(&theme, text_input::Status::Active);
            assert_eq!(idle.border.color, sem.border);
            assert_ne!(
                idle.border.color,
                text_input_style(&theme, text_input::Status::Focused { is_hovered: false })
                    .border
                    .color
            );
        }
    }

    /// The lines of `code` that build a form control without the kit style.
    fn unstyled_controls(code: &str) -> Vec<String> {
        use crate::source_scan::{calls, renamed_imports};
        let mut bad = Vec::new();
        for (line, name) in renamed_imports(
            code,
            &[
                "checkbox",
                "Checkbox",
                "text_input",
                "TextInput",
                "text_editor",
            ],
        ) {
            bad.push(format!("line {line}: {name} renamed with `as`"));
        }
        for (name, style) in [
            ("checkbox", "checkbox_style"),
            ("Checkbox::new", "checkbox_style"),
            ("text_input", "text_input_style"),
            ("TextInput::new", "text_input_style"),
            ("text_editor", ""),
        ] {
            for call in calls(code, name) {
                // The LAST `.style(..)` of the chain is the one that counts.
                let styled = call
                    .methods
                    .iter()
                    .rev()
                    .find(|(method, _)| method == "style")
                    .is_some_and(|(_, args)| args.contains(style));
                if !styled {
                    bad.push(format!("line {}: {name}(..) without {style}", call.line));
                }
            }
        }
        bad
    }

    #[test]
    fn the_control_scan_flags_a_bare_control_and_passes_a_styled_one() {
        let bare = "let a = checkbox(on)\n    .label(\"x (y)\")\n    .on_toggle(f);\n";
        assert_eq!(unstyled_controls(bare).len(), 1);
        let wrong = "let a = text_input(\"p\", v).style(button::primary);\n";
        assert_eq!(unstyled_controls(wrong).len(), 1);
        let styled = "let a = checkbox(on).label(\"x\")\n    .style(kit::checkbox_style);\n\
                      let b = text_input(\"p\", v)\n    .on_input(f)\n    .style(kit::text_input_style);\n\
                      let c = a_checkbox(on);\n";
        assert!(
            unstyled_controls(styled).is_empty(),
            "{:?}",
            unstyled_controls(styled)
        );
        let editor = "let e = text_editor(c).placeholder(p);\n";
        assert_eq!(unstyled_controls(editor).len(), 1);
    }

    #[test]
    fn the_control_scan_has_no_holes() {
        // A later `.style(..)` replaces the kit one.
        let restyled =
            "let a = checkbox(on)\n    .style(kit::checkbox_style)\n    .style(button::primary);\n";
        assert_eq!(unstyled_controls(restyled).len(), 1, "later style wins");
        // The kit style on a nested widget is not the control's own.
        let nested = "let a = checkbox(on).label(text(\"x\").style(kit::checkbox_style));\n";
        assert_eq!(unstyled_controls(nested).len(), 1, "nested style");
        // The kit style last is fine, even after other styles.
        let ok = "let a = checkbox(on).style(muted).style(kit::checkbox_style);\n";
        assert!(unstyled_controls(ok).is_empty());
        // Renamed imports hide the call from the scan: flag the rename.
        for rename in [
            "use iced::widget::checkbox as cb;\n",
            "use iced::widget::{text_input as ti, button};\n",
            "use iced::widget::text_editor as te;\n",
        ] {
            assert_eq!(unstyled_controls(rename).len(), 1, "{rename}");
        }
        // A `//` in a string does not hide the control that follows it.
        let url = "let a = [\"https://x\", checkbox(on)];\n";
        assert_eq!(unstyled_controls(url).len(), 1, "comment in string");
        // A raw string with a paren does not end the call early.
        let raw = "let a = checkbox(on).label(r#\")\"#).style(button::primary);\n";
        assert_eq!(unstyled_controls(raw).len(), 1, "raw string");
        // The production cut does not hide what follows an out-of-line
        // test module.
        let after = crate::source_scan::production_part(
            "#[cfg(test)]\nmod helpers;\nfn f() { let a = checkbox(on); }\n",
        );
        assert_eq!(unstyled_controls(&after).len(), 1, "code after mod x;");
    }

    #[test]
    fn every_checkbox_and_text_field_in_the_app_takes_the_kit_style() {
        let mut bad = Vec::new();
        let mut scanned = 0;
        let mut controls = 0;
        for (path, text) in crate::source_scan::sources() {
            let code = crate::source_scan::production_part(&text);
            scanned += 1;
            controls += ["checkbox", "text_input"]
                .iter()
                .map(|n| crate::source_scan::calls(&code, n).len())
                .sum::<usize>();
            for what in unstyled_controls(&code) {
                bad.push(format!("{}: {what}", path.display()));
            }
        }
        // The scan did look at the screens.
        assert!(scanned >= 40, "only {scanned} files scanned");
        assert!(controls >= 25, "only {controls} controls found");
        assert!(bad.is_empty(), "controls without the kit style: {bad:#?}");
    }

    #[test]
    fn a_filter_chip_reads_at_4_5_to_1_in_every_status_and_theme_and_one_step_worse_fails() {
        for (name, theme) in themes() {
            for status in STATUSES {
                for active in [false, true] {
                    let style = filter_chip_style(active)(&theme, status);
                    let back = behind(&style, &theme);
                    let ratio = contrast(style.text_color, back);
                    assert!(
                        ratio >= 4.5,
                        "{name} {status:?} active={active}: {ratio:.2}"
                    );
                    assert!(style.border.width >= 1.0, "{name}: an outline");
                    // One step worse: the same text, pulled most of the way to its
                    // background, must fail the same check (the check bites).
                    let worse = theme::mix(style.text_color, back, 0.85);
                    assert!(
                        contrast(worse, back) < 4.5,
                        "{name} {status:?} active={active}: the check would not catch a fainter text"
                    );
                }
            }
            let on = filter_chip_style(true)(&theme, Status::Active);
            let off = filter_chip_style(false)(&theme, Status::Active);
            assert_ne!(
                on.background, off.background,
                "{name}: the active chip is filled differently"
            );
            assert_ne!(on.border.color, off.border.color, "{name}");
        }
    }
}
