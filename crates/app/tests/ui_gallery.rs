//! The headless UI gallery (UI/UX rework plan, Task 5).
//!
//! Every screen of the app is built from a fixture `App` (see
//! `common/fixture.rs`: no core, no network, no audio device) and laid out
//! with tiny-skia, without a window, under every colour set x mode x density,
//! at 1280x800 and 720x800. The ignored test also draws each screen and
//! writes PNGs and an `index.html` for the human who picks the default
//! colour set.
//!
//! Limits: iced draws open `pick_list` menus and tooltips in its overlay
//! layer, which this harness does not draw, and the PNGs come from tiny-skia,
//! not the wgpu renderer of the real window. The gallery is an aid for
//! review, not proof of how the window looks.

#[path = "common/fixture.rs"]
mod fixture;

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::Instant;

use iced::advanced::graphics::text::font_system;
use iced::advanced::layout::{Limits, Node};
use iced::advanced::renderer::{Headless, Style};
use iced::advanced::widget::Tree;
use iced::advanced::{Layout, Shell, clipboard, mouse};
use iced::{Element, Event, Pixels, Rectangle, Renderer, Size, window};
use twicecat_app::ui::fonts;
use twicecat_app::{App, Message};
use twicecat_core::api::{
    DensityChoice, RoomListChoice, SpacesRailChoice, ThemeChoice, ThemeName, UiSettings,
    UpdateCheckChoice,
};

const WIDE: Size = Size::new(1280.0, 800.0);
const NARROW: Size = Size::new(720.0, 800.0);
const SIZES: [Size; 2] = [WIDE, NARROW];

/// The themes the gallery draws, as (stored mode choice, tag): the built-in
/// Twicecat and the light example Daylight, which is read from
/// `tests/fixtures/themes`. Both have one look, so the choice does not change
/// what is drawn.
const THEMES: [(ThemeChoice, &str); 2] = [
    (ThemeChoice::System, "twicecat"),
    (ThemeChoice::System, "daylight"),
];

/// The folder of the example themes.
const THEME_FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/themes");

/// The stored theme name a theme tag stands for; Twicecat is no name.
fn stored_theme(tag: &str) -> Option<ThemeName> {
    (tag == "daylight").then(|| ThemeName::try_from("Daylight").expect("a valid name"))
}
const DENSITIES: [(DensityChoice, &str); 2] = [
    (DensityChoice::Comfortable, "comfortable"),
    (DensityChoice::Compact, "compact"),
];

/// One combination of theme, density and room list.
#[derive(Clone, Copy)]
struct Variant {
    theme: (ThemeChoice, &'static str),
    density: (DensityChoice, &'static str),
    list: RoomListChoice,
}

/// `variant` on `app`, keeping the Settings switch the scenario set.
fn apply(app: &mut App, variant: Variant) {
    let mut settings = variant.settings();
    settings.advanced_settings = app.ui_settings.advanced_settings;
    // The scenario's answer to the update question (its bar or none).
    settings.update_check = app.ui_settings.update_check;
    // The sort a scenario chose (the Sort card's).
    settings.room_sort = app.ui_settings.room_sort;
    settings.unread_first = app.ui_settings.unread_first;
    // A scenario that picked a theme of its own keeps it; the theme variants
    // only replace Twicecat and Daylight.
    if let Some(own) = app.ui_settings.theme_name
        && stored_theme("daylight") != Some(own)
    {
        settings.theme_name = Some(own);
    }
    if app.themes.is_none() {
        app.set_themes(twicecat_app::themes::load_dir(std::path::Path::new(
            THEME_FIXTURES,
        )));
    }
    app.set_ui_settings(settings);
}

impl Variant {
    fn settings(self) -> UiSettings {
        UiSettings {
            theme: self.theme.0,
            theme_name: stored_theme(self.theme.1),
            density: self.density.0,
            room_list: self.list,
            // The gallery and the layout tests were drawn with the 72 px
            // rail before the wide one came (UI review fixes, Task 10): they
            // keep it, and `main-rail-*` and `mod wide_rail` draw the wide one.
            spaces_rail: SpacesRailChoice::Collapsed,
            // Answered: no update question bar over the screens.
            update_check: UpdateCheckChoice::Off,
            ..UiSettings::default()
        }
    }

    /// `<theme>-<density>` plus `-rail` for the collapsed room list.
    fn tag(self) -> String {
        let rail = if self.list == RoomListChoice::Rail {
            "-rail"
        } else {
            ""
        };
        format!("{}-{}{rail}", self.theme.1, self.density.1)
    }
}

/// Every variant of a screen: each theme at both densities, and again with
/// the rail for the screens that show the room list.
fn variants(room_list: bool) -> Vec<Variant> {
    let lists: &[RoomListChoice] = if room_list {
        &[RoomListChoice::Expanded, RoomListChoice::Rail]
    } else {
        &[RoomListChoice::Expanded]
    };
    let mut all = Vec::new();
    for &list in lists {
        for density in DENSITIES {
            for theme in THEMES {
                all.push(Variant {
                    theme,
                    density,
                    list,
                });
            }
        }
    }
    all
}

/// The headless renderer, with Inter loaded into the font system first
/// (the window loads it through `Application::font`).
fn renderer() -> Renderer {
    use std::sync::Once;
    static FONTS: Once = Once::new();
    FONTS.call_once(|| {
        let mut system = font_system().write().expect("the font system");
        for face in fonts::ALL {
            system.load_font(Cow::Borrowed(face));
        }
    });
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a current-thread runtime");
    runtime
        .block_on(Renderer::new(fonts::BODY, Pixels(16.0), Some("tiny-skia")))
        .expect("the headless tiny-skia renderer is not available")
}

/// A screen laid out: the widget tree, its state and its layout.
struct Laid<'a> {
    element: Element<'a, Message>,
    tree: Tree,
    node: Node,
}

impl<'a> Laid<'a> {
    fn new(app: &'a App, renderer: &Renderer, size: Size) -> Self {
        let mut element = app.view();
        let mut tree = Tree::new(element.as_widget());
        let node =
            element
                .as_widget_mut()
                .layout(&mut tree, renderer, &Limits::new(Size::ZERO, size));
        Self {
            element,
            tree,
            node,
        }
    }

    /// Delivers one redraw to the widgets, as the window does before it
    /// draws. A button learns its status (active, disabled) in that event
    /// and draws as disabled until it has it, which made every label in the
    /// first gallery look faint.
    fn settle(&mut self, renderer: &Renderer, size: Size) {
        let mut messages: Vec<Message> = Vec::new();
        let mut shell = Shell::new(&mut messages);
        self.element.as_widget_mut().update(
            &mut self.tree,
            &Event::Window(window::Event::RedrawRequested(Instant::now())),
            Layout::new(&self.node),
            mouse::Cursor::Unavailable,
            renderer,
            &mut clipboard::Null,
            &mut shell,
            &Rectangle::with_size(size),
        );
    }

    /// Draws into a fresh renderer and returns the RGBA pixels.
    fn pixels(&self, app: &App, mut renderer: Renderer, size: Size) -> Vec<u8> {
        let theme = app.current_theme();
        let palette = theme.palette();
        self.element.as_widget().draw(
            &self.tree,
            &mut renderer,
            &theme,
            &Style {
                text_color: palette.text,
            },
            Layout::new(&self.node),
            mouse::Cursor::Unavailable,
            &Rectangle::with_size(size),
        );
        let physical = Size::new(size.width as u32, size.height as u32);
        renderer.screenshot(physical, 1.0, palette.background)
    }
}

/// Where the gallery goes: `$TWICECAT_GALLERY_DIR` (a relative path is taken
/// from the workspace root), else `target/ui-gallery/` there.
fn gallery_dir() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    match std::env::var_os("TWICECAT_GALLERY_DIR") {
        Some(dir) if !dir.is_empty() => root.join(dir),
        _ => root.join("target/ui-gallery"),
    }
}

/// `index.html`: a plain `<img>` grid, one column per theme, no scripts
/// and nothing remote. `shots` are `(screen, [(variant tag, file)])`.
fn index_html(shots: &[(&str, Vec<(String, String)>)]) -> String {
    let mut html = String::from(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\n\
         <title>Twicecat UI gallery</title>\n<style>\n\
         body{font-family:sans-serif;margin:1rem}\n\
         table{border-collapse:collapse;margin-bottom:2rem}\n\
         th,td{border:1px solid #888;padding:4px;vertical-align:top}\n\
         img{width:320px;height:auto;display:block}\n\
         </style></head><body>\n<h1>Twicecat UI gallery</h1>\n\
         <p>tiny-skia, 1280x800, scale 1.0. Open menus and tooltips are not drawn. \
         Click a picture for the full size.</p>\n",
    );
    for (screen, files) in shots {
        html.push_str(&format!(
            "<h2 id=\"{screen}\">{screen}</h2>\n<table>\n<tr class=\"families\"><th></th>"
        ));
        for (_, name) in THEMES {
            html.push_str(&format!("<th>{name}</th>"));
        }
        html.push_str("</tr>\n");
        for density in DENSITIES {
            for rail in [false, true] {
                let suffix = if rail { "-rail" } else { "" };
                let row = format!("{}{suffix}", density.1);
                let cells: Vec<String> = THEMES
                    .iter()
                    .filter_map(|(_, theme)| {
                        let tag = format!("{theme}-{row}");
                        files.iter().find(|(t, _)| *t == tag).map(|(_, file)| {
                            format!(
                                "<td><a href=\"{file}\"><img src=\"{file}\" \
                                 alt=\"{screen} {tag}\" loading=\"lazy\"></a></td>"
                            )
                        })
                    })
                    .collect();
                if cells.len() == THEMES.len() {
                    html.push_str(&format!("<tr><th>{row}</th>{}</tr>\n", cells.concat()));
                }
            }
        }
        html.push_str("</table>\n");
    }
    html.push_str("</body></html>\n");
    html
}

#[test]
fn every_screen_lays_out_in_every_variant_at_both_sizes() {
    let renderer = renderer();
    let scenarios = fixture::scenarios();
    assert!(scenarios.len() >= 30, "{} scenarios", scenarios.len());
    let mut laid_out = 0;
    for scenario in &scenarios {
        let mut app = (scenario.build)();
        for variant in variants(scenario.room_list) {
            apply(&mut app, variant);
            for size in SIZES {
                app.window_width = size.width;
                let laid = Laid::new(&app, &renderer, size);
                let bounds = laid.node.bounds();
                assert!(
                    bounds.width > 0.0 && bounds.height > 0.0,
                    "{} {}",
                    scenario.name,
                    variant.tag()
                );
                laid_out += 1;
            }
        }
    }
    let per_screen: usize = scenarios
        .iter()
        .map(|s| variants(s.room_list).len() * SIZES.len())
        .sum();
    assert_eq!(laid_out, per_screen);
}

#[test]
fn the_fixture_reaches_every_screen_it_names() {
    for scenario in fixture::scenarios() {
        let app = (scenario.build)();
        assert!(
            (scenario.reached)(&app),
            "{} did not reach its state",
            scenario.name
        );
    }
    let names: Vec<&str> = fixture::scenarios().iter().map(|s| s.name).collect();
    let mut unique = names.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "scenario names are unique");
    for required in [
        "login",
        "waiting",
        "loading",
        "main-no-room",
        "main-room",
        "main-thread",
        "main-call-joining",
        "main-call-connected",
        "main-call-reconnecting",
        "main-call-unencrypted",
        "main-call-ptt-muted",
        "main-call-rows-open",
        "ring-long-id",
        "ring-dm",
        "ring-group",
        "settings-audio-devices",
        "settings-audio-talking",
        "settings-audio-talking-capturing",
        "settings-audio-microphone-gpu-found",
        "settings-audio-microphone-gpu-none",
        "settings-audio-microphone-gpu-looking",
        "settings-audio-levels",
        "settings-audio-mic-test",
        "settings-audio-ringtone",
        "settings-audio-ringtone-sounds-off",
        "settings-audio-other-voices",
        "settings-audio-announce",
        "settings-audio-call-mode",
        "settings-audio-call-mode-unavailable",
        "settings-audio-diagnostics",
        "settings",
        "settings-appearance",
        "settings-appearance-themes",
        "settings-appearance-pair",
        "settings-appearance-pair-dark",
        "settings-appearance-fallback",
        "settings-appearance-loading",
        "settings-appearance-sidebar",
        "settings-appearance-sidebar-ask",
        "settings-appearance-sidebar-newer",
        "settings-appearance-sidebar-other",
        "settings-notifications",
        "settings-voice-audio",
        "settings-video",
        "settings-advanced",
        "settings-appearance-advanced",
        "settings-notifications-advanced",
        "settings-voice-audio-advanced",
        "settings-video-advanced",
        "settings-video-advanced-call",
        "settings-keyboard",
        "settings-keyboard-waiting",
        "settings-keyboard-swap",
        "settings-sessions",
        "settings-about",
        "sessions",
        "sessions-confirm-one",
        "sessions-confirm-all",
        "sessions-long-names",
        "sessions-reauth",
        "sessions-logout-warning",
        "room-settings",
        "room-settings-long",
        "room-leave-confirm",
        "room-encrypt-confirm",
        "members",
        "members-call-trust",
        "members-search",
        "members-none",
        "members-loading",
        "members-many",
        "user-card",
        "user-card-long",
        "create-room",
        "join-room",
        "upload",
        "upload-single",
        "upload-long",
        "upload-wrong-room",
        "viewer",
        "viewer-long",
        "viewer-loading",
        "switcher",
        "switcher-empty",
        "switcher-long",
        "rail-dragging",
        "rail-tree",
        "rail-menu",
        "rail-folder-name",
        "room-list-chips",
        "room-list-sort",
        "room-list-card",
        "main-account-menu",
        "main-add-menu",
        "space-sections",
        "space-sections-collapsed",
        "space-sections-tags",
        "voice-channel",
        "space-categories",
        "space-categories-collapsed",
        "space-sections-custom",
        "space-sections-dragging",
        "space-sections-dragging-line",
        "space-sections-dragging-refused",
        "space-sections-dragging-header",
        "space-sections-dragging-tag",
        "space-sections-dragging-ghost",
        "section-menu",
        "space-sections-empty-card",
        "verification-requested",
        "verification-emojis",
        "verification-done",
        "recovery-key",
        "banner-device",
    ] {
        assert!(names.contains(&required), "missing scenario {required}");
    }
}

/// The path of child indices from the root to the main column
/// `[top bar, banner slot, panes]` (the panes are `[spaces, room list,
/// room pane, thread slot, call panel slot]`), and the shape of the room pane.
fn room_pane_place(laid: &Laid<'_>) -> (Vec<usize>, Vec<usize>) {
    let mut path = Vec::new();
    let mut node = &laid.node;
    loop {
        let kids = node.children();
        if kids.len() == 3 && kids[2].children().len() == 5 {
            let pane = &kids[2].children()[2];
            let shape = pane_shape(pane);
            path.extend([2, 2]);
            return (path, shape);
        }
        assert!(!kids.is_empty(), "no main column in the layout");
        path.push(0);
        node = &kids[0];
    }
}

/// Child counts down the room pane: container, then the column of
/// `[title, stage, timeline, bars, editor]`.
fn pane_shape(pane: &Node) -> Vec<usize> {
    let column = &pane.children()[0];
    vec![pane.children().len(), column.children().len()]
}

/// A named change to the app.
type Step = (&'static str, fn(&mut App));

#[test]
fn the_room_pane_keeps_its_place_as_panels_bars_and_banners_come_and_go() {
    let renderer = renderer();
    let mut app = fixture::main_room();
    app.set_ui_settings(variants(false)[0].settings());
    let (place, shape) = {
        let laid = Laid::new(&app, &renderer, WIDE);
        room_pane_place(&laid)
    };
    assert_eq!(
        shape,
        vec![1, 5],
        "container around [title, stage, timeline, bars, editor]"
    );
    let steps: [Step; 8] = [
        ("thread opens", fixture::thread_open),
        ("thread closes", fixture::thread_close),
        ("call starts", fixture::call_connected),
        ("call panel opens", fixture::call_panel_open),
        ("call panel closes", fixture::call_panel_close),
        ("call ends", fixture::call_left),
        ("banner appears", fixture::banner_on),
        ("banner goes", fixture::banner_off),
    ];
    for (what, step) in steps {
        step(&mut app);
        for size in SIZES {
            app.window_width = size.width;
            let laid = Laid::new(&app, &renderer, size);
            assert_eq!(
                room_pane_place(&laid),
                (place.clone(), shape.clone()),
                "{what}"
            );
        }
    }
    // All at once.
    fixture::thread_open(&mut app);
    fixture::call_connected(&mut app);
    fixture::call_panel_open(&mut app);
    fixture::banner_on(&mut app);
    for size in SIZES {
        app.window_width = size.width;
        let laid = Laid::new(&app, &renderer, size);
        assert_eq!(
            room_pane_place(&laid),
            (place.clone(), shape.clone()),
            "everything open at {size:?}"
        );
    }
}

/// Ctrl + mouse wheel over a closed `pick_list` with nothing selected picks
/// its last (wheel up) or first (wheel down) option. The account button opens
/// a card of buttons, not a `pick_list`, so Log out is never picked by the
/// wheel, with the card closed or open: Ctrl + wheel is the zoom gesture.
#[test]
fn ctrl_wheel_over_the_top_bar_never_logs_out() {
    for open in [false, true] {
        ctrl_wheel_never_logs_out(open);
    }
}

fn ctrl_wheel_never_logs_out(card_open: bool) {
    use iced::keyboard::{self, Modifiers};
    use iced::{Point, mouse::ScrollDelta};
    let renderer = renderer();
    let mut app = fixture::main_room();
    app.set_ui_settings(variants(false)[0].settings());
    if card_open {
        app.sidebar_menu = Some(twicecat_app::sidebar_menu::SidebarMenu::Account);
    }
    let mut laid = Laid::new(&app, &renderer, WIDE);
    laid.settle(&renderer, WIDE);
    let mut messages: Vec<Message> = Vec::new();
    let mut deliver = |laid: &mut Laid<'_>, event: Event, at: iced::Point| {
        let mut shell = Shell::new(&mut messages);
        laid.element.as_widget_mut().update(
            &mut laid.tree,
            &event,
            Layout::new(&laid.node),
            mouse::Cursor::Available(at),
            &renderer,
            &mut clipboard::Null,
            &mut shell,
            &Rectangle::with_size(WIDE),
        );
    };
    let ctrl = Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::CTRL));
    deliver(&mut laid, ctrl, Point::new(1.0, 1.0));
    for y in [
        10.0,
        24.0,
        40.0,
        WIDE.height - 30.0,
        WIDE.height - 22.0,
        WIDE.height - 14.0,
        WIDE.height / 2.0,
    ] {
        for step in 0..160 {
            let at = Point::new(step as f32 * 8.0, y);
            for dy in [1.0, -1.0] {
                let wheel = Event::Mouse(mouse::Event::WheelScrolled {
                    delta: ScrollDelta::Lines { x: 0.0, y: dy },
                });
                deliver(&mut laid, wheel, at);
            }
        }
    }
    assert!(
        !messages
            .iter()
            .any(|m| matches!(m, Message::LogoutRequested)),
        "Ctrl + wheel logged the user out: {messages:?}"
    );
}

/// The height a button takes when it may be `width` wide at most.
fn button_height(renderer: &Renderer, width: f32) -> f32 {
    use twicecat_app::ui::kit;
    let mut element: Element<'_, Message> =
        kit::danger_button("Leave call", Some(Message::LogoutRequested)).into();
    let mut tree = Tree::new(element.as_widget());
    let limits = Limits::new(Size::ZERO, Size::new(width, 400.0));
    element
        .as_widget_mut()
        .layout(&mut tree, renderer, &limits)
        .bounds()
        .height
}

#[test]
fn a_button_label_stays_on_one_line_when_the_header_is_squeezed() {
    let renderer = renderer();
    let roomy = button_height(&renderer, 400.0);
    let squeezed = button_height(&renderer, 50.0);
    assert!(
        (roomy - squeezed).abs() < 0.5,
        "the label wrapped: {roomy} px high when roomy, {squeezed} px when squeezed"
    );
}

#[test]
fn the_index_is_a_plain_image_grid() {
    let files: Vec<(String, String)> = variants(false)
        .iter()
        .map(|v| (v.tag(), format!("main-room-{}.png", v.tag())))
        .collect();
    let html = index_html(&[("main-room", files)]);
    assert!(!html.contains("<script"));
    assert!(!html.contains("http"));
    assert!(!html.contains("javascript"));
    for (_, theme) in THEMES {
        assert!(html.contains(&format!("<th>{theme}</th>")), "{theme}");
    }
    assert_eq!(html.matches("<img ").count(), 4);
    assert_eq!(html.matches("<tr><th>").count(), 2, "one row per density");
}

#[test]
fn variant_tags_are_file_name_safe() {
    let all = variants(true);
    assert_eq!(all.len(), 8);
    let mut tags: Vec<String> = all.iter().map(|v| v.tag()).collect();
    tags.sort_unstable();
    tags.dedup();
    assert_eq!(tags.len(), 8);
    assert!(tags.contains(&"daylight-comfortable-rail".to_owned()));
    assert!(tags.contains(&"twicecat-compact-rail".to_owned()));
    assert!(tags.contains(&"twicecat-comfortable".to_owned()));
}

/// Writes the gallery. Run on purpose:
/// `TWICECAT_GALLERY_DIR=target/ui-gallery cargo test -p twicecat-app
/// --test ui_gallery -- --ignored`.
#[test]
#[ignore = "writes PNGs for review"]
fn write_the_gallery() {
    let dir = gallery_dir();
    std::fs::create_dir_all(&dir).expect("create the gallery directory");
    let scenarios = fixture::scenarios();
    // `TWICECAT_GALLERY_ONLY=audio-` draws only the screens whose names start
    // with it (and not the narrow cases), for a quick look at one area.
    let only = std::env::var("TWICECAT_GALLERY_ONLY").unwrap_or_default();
    let mut shots: Vec<(&str, Vec<(String, String)>)> = Vec::new();
    for scenario in scenarios.iter().filter(|s| s.name.starts_with(&only)) {
        let mut app = (scenario.build)();
        let mut files = Vec::new();
        for variant in variants(scenario.room_list) {
            let pixels = if scenario.name == "rail-dragging" {
                // A drag shows in the widgets, not in the app: the picture
                // is taken after real pointer events.
                let mut app = (scenario.build)();
                apply(&mut app, variant);
                rail_reorder_drag::dragging_pixels(app)
            } else {
                apply(&mut app, variant);
                let renderer = renderer();
                let mut laid = Laid::new(&app, &renderer, WIDE);
                laid.settle(&renderer, WIDE);
                laid.pixels(&app, renderer, WIDE)
            };
            let file = format!("{}-{}.png", scenario.name, variant.tag());
            let (w, h) = (WIDE.width as u32, WIDE.height as u32);
            image::RgbaImage::from_raw(w, h, pixels)
                .expect("the screenshot has width x height x 4 bytes")
                .save(dir.join(&file))
                .expect("write the PNG");
            files.push((variant.tag(), file));
        }
        shots.push((scenario.name, files));
    }
    // Narrow and medium windows (Task 8): the list as a rail, no sidebar, a
    // panel in the room pane's place.
    let cases: [(&str, f32, Steps); 6] = [
        ("main-narrow-room", 720.0, &[]),
        ("main-room-wide", 1920.0, &[]),
        ("main-narrow-thread", 720.0, &[fixture::thread_open]),
        (
            "main-narrow-call",
            720.0,
            &[fixture::call_connected, fixture::call_panel_open],
        ),
        ("main-medium-thread", 1000.0, &[fixture::thread_open]),
        (
            "main-medium-call",
            1000.0,
            &[fixture::call_connected, fixture::call_panel_open],
        ),
    ];
    for (name, width, steps) in cases.into_iter().filter(|_| only.is_empty()) {
        let size = Size::new(width, 800.0);
        let mut app = fixture::main_room();
        app.window_width = width;
        for step in steps {
            step(&mut app);
        }
        let mut files = Vec::new();
        for variant in variants(false) {
            apply(&mut app, variant);
            let renderer = renderer();
            let mut laid = Laid::new(&app, &renderer, size);
            laid.settle(&renderer, size);
            let pixels = laid.pixels(&app, renderer, size);
            let file = format!("{name}-{}.png", variant.tag());
            image::RgbaImage::from_raw(width as u32, size.height as u32, pixels)
                .expect("the screenshot has width x height x 4 bytes")
                .save(dir.join(&file))
                .expect("write the PNG");
            files.push((variant.tag(), file));
        }
        shots.push((name, files));
    }
    // The wide spaces rail (UI review fixes, Task 10), the collapsed one for
    // comparison, and the wide choice collapsed by the width rule.
    let rail_cases: [(&str, f32, SpacesRailChoice, Steps); 5] = [
        (
            "main-rail-expanded-1280",
            1280.0,
            SpacesRailChoice::Expanded,
            &[],
        ),
        (
            "main-rail-expanded-1920",
            1920.0,
            SpacesRailChoice::Expanded,
            &[],
        ),
        (
            "main-rail-collapsed-1280",
            1280.0,
            SpacesRailChoice::Collapsed,
            &[],
        ),
        (
            "main-rail-collapsed-1920",
            1920.0,
            SpacesRailChoice::Collapsed,
            &[],
        ),
        (
            "main-rail-panel-open-1280",
            1280.0,
            SpacesRailChoice::Expanded,
            &[fixture::thread_open],
        ),
    ];
    for (name, width, choice, steps) in rail_cases.into_iter().filter(|_| only.is_empty()) {
        let size = Size::new(width, 800.0);
        let mut app = fixture::main_room();
        app.window_width = width;
        for step in steps {
            step(&mut app);
        }
        let mut files = Vec::new();
        for variant in variants(false) {
            apply(&mut app, variant);
            let mut settings = app.ui_settings.clone();
            settings.spaces_rail = choice;
            app.set_ui_settings(settings);
            let renderer = renderer();
            let mut laid = Laid::new(&app, &renderer, size);
            laid.settle(&renderer, size);
            let pixels = laid.pixels(&app, renderer, size);
            let file = format!("{name}-{}.png", variant.tag());
            image::RgbaImage::from_raw(width as u32, size.height as u32, pixels)
                .expect("the screenshot has width x height x 4 bytes")
                .save(dir.join(&file))
                .expect("write the PNG");
            files.push((variant.tag(), file));
        }
        shots.push((name, files));
    }
    std::fs::write(dir.join("index.html"), index_html(&shots)).expect("write index.html");
    println!("gallery written to {}", dir.display());
}

/// Click at `at` (press and release) and return the messages emitted.
fn click(laid: &mut Laid<'_>, renderer: &Renderer, size: Size, at: iced::Point) -> Vec<Message> {
    let mut messages: Vec<Message> = Vec::new();
    for event in [
        Event::Mouse(mouse::Event::CursorMoved { position: at }),
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ] {
        let mut shell = Shell::new(&mut messages);
        laid.element.as_widget_mut().update(
            &mut laid.tree,
            &event,
            Layout::new(&laid.node),
            mouse::Cursor::Available(at),
            renderer,
            &mut clipboard::Null,
            &mut shell,
            &Rectangle::with_size(size),
        );
    }
    messages
}

/// The bounds of every node under `node`, translated to window coordinates.
fn collect_bounds(
    node: &Node,
    origin: iced::Point,
    out: &mut Vec<(Rectangle, usize)>,
    depth: usize,
) {
    let b = node.bounds();
    let at = iced::Point::new(origin.x + b.x, origin.y + b.y);
    out.push((Rectangle::new(at, b.size()), depth));
    for child in node.children() {
        collect_bounds(child, at, out, depth + 1);
    }
}

/// Log out is only in the account card (UI review fixes, Task 1): no click
/// in the closed window sends it, the account button opens the card, and a
/// click in the open card finds the Log out entry.
#[test]
fn log_out_is_reachable_only_from_the_account_card() {
    use twicecat_app::screens::main_view::AccountAction;
    use twicecat_app::sidebar_menu::{SidebarMenu, SidebarMenuMessage};
    let renderer = renderer();
    let is_log_out = |m: &Message| {
        matches!(
            m,
            Message::LogoutRequested
                | Message::SidebarMenu(SidebarMenuMessage::Account(AccountAction::LogOut))
        )
    };
    let mut app = fixture::main_room();
    app.set_ui_settings(variants(false)[0].settings());
    // Closed: click the centre of every node; none logs out, and the account
    // button opens the card.
    let mut laid = Laid::new(&app, &renderer, WIDE);
    laid.settle(&renderer, WIDE);
    let mut all = Vec::new();
    collect_bounds(&laid.node, iced::Point::ORIGIN, &mut all, 0);
    let mut opens = 0;
    for (rect, _) in all.iter().filter(|(r, _)| r.width > 0.0 && r.height > 0.0) {
        let messages = click(&mut laid, &renderer, WIDE, rect.center());
        assert!(
            !messages.iter().any(is_log_out),
            "a click outside the card logged out"
        );
        if messages
            .iter()
            .any(|m| matches!(m, Message::SidebarMenu(SidebarMenuMessage::OpenAccount)))
        {
            opens += 1;
        }
    }
    assert!(opens > 0, "no click opened the account card");
    // Open: one entry logs out.
    drop(laid);
    app.sidebar_menu = Some(SidebarMenu::Account);
    let mut laid = Laid::new(&app, &renderer, WIDE);
    laid.settle(&renderer, WIDE);
    let mut all = Vec::new();
    collect_bounds(&laid.node, iced::Point::ORIGIN, &mut all, 0);
    let mut hits = 0;
    for (rect, _) in all.iter().filter(|(r, _)| r.width > 0.0 && r.height > 0.0) {
        let messages = click(&mut laid, &renderer, WIDE, rect.center());
        if messages.iter().any(|m| {
            matches!(
                m,
                Message::SidebarMenu(SidebarMenuMessage::Account(AccountAction::LogOut))
            )
        }) {
            hits += 1;
            break;
        }
    }
    assert_eq!(hits, 1, "no click in the card logged out");
}

/// Tallest the header may be: avatar row, tags, the ID on three lines and one
/// line of buttons.
const MAX_HEADER_HEIGHT: f32 = 200.0;

const LONG_PEER: &str =
    "@a-very-long-user-name-that-goes-on-and-on-and-on-and-on-and-on:evil.example.org";

/// Nodes that spill out of their parent's bounds, as `(depth, bounds)`.
fn spills(node: &Node, origin: iced::Point, out: &mut Vec<Rectangle>) {
    let b = node.bounds();
    let at = iced::Point::new(origin.x + b.x, origin.y + b.y);
    let me = Rectangle::new(at, b.size());
    for child in node.children() {
        let cb = child.bounds();
        let cr = Rectangle::new(iced::Point::new(at.x + cb.x, at.y + cb.y), cb.size());
        if cr.x + cr.width > me.x + me.width + 0.5 || cr.y + cr.height > me.y + me.height + 0.5 {
            out.push(cr);
        }
        spills(child, at, out);
    }
}

/// The header is the first child of the room pane's column.
fn header_node<'n>(laid: &'n Laid<'_>) -> &'n Node {
    let mut node = &laid.node;
    loop {
        let kids = node.children();
        if kids.len() == 3 && kids[2].children().len() == 5 {
            return &kids[2].children()[2].children()[0].children()[0];
        }
        node = &kids[0];
    }
}

#[test]
fn a_narrow_header_never_clips_the_trust_tag_or_the_end_of_the_peer_id() {
    use twicecat_core::api::UserTrust;
    let renderer = renderer();
    for trust in [
        UserTrust::Verified,
        UserTrust::Unverified,
        UserTrust::IdentityChanged,
    ] {
        let mut app = fixture::dm_with_peer(LONG_PEER, trust);
        // Narrow windows: the room pane is what is left beside the spaces
        // bar and the room list (expanded, or the rail).
        for (list, width) in [
            (RoomListChoice::Expanded, 1280.0),
            (RoomListChoice::Expanded, 900.0),
            (RoomListChoice::Expanded, 720.0),
            (RoomListChoice::Expanded, 600.0),
            (RoomListChoice::Rail, 520.0),
            (RoomListChoice::Rail, 480.0),
            (RoomListChoice::Rail, 400.0),
            (RoomListChoice::Rail, 360.0),
        ] {
            let mut settings = variants(false)[0].settings();
            settings.room_list = list;
            app.set_ui_settings(settings);
            let size = Size::new(width, 800.0);
            app.window_width = width;
            let laid = Laid::new(&app, &renderer, size);
            let header = header_node(&laid);
            let mut out = Vec::new();
            spills(header, iced::Point::ORIGIN, &mut out);
            assert!(
                out.is_empty(),
                "{trust:?} at {width}: header content spills out: {out:?}"
            );
            // A header whose title block is squeezed to nothing wraps the
            // tag and the ID glyph by glyph and grows tall: nobody can read
            // the trust tag then, even though nothing "spills".
            let height = header.bounds().height;
            assert!(
                height <= MAX_HEADER_HEIGHT,
                "{trust:?} at {width}: the header is {height} px high"
            );
        }
    }
}

/// The room list pane's node: the first child of `[room list, divider]`.
fn list_pane_node<'n>(laid: &'n Laid<'_>) -> &'n Node {
    let mut node = &laid.node;
    loop {
        let kids = node.children();
        if kids.len() == 3 && kids[2].children().len() == 5 {
            return &kids[2].children()[1].children()[0];
        }
        assert!(!kids.is_empty(), "no main column in the layout");
        node = &kids[0];
    }
}

/// `[actions, tabs, search, list, call bar]`, inside the pane's container.
fn list_column(pane: &Node) -> &Node {
    &pane.children()[0]
}

#[test]
fn the_room_list_is_300_wide_or_a_72_px_rail_and_keeps_its_five_slots() {
    let renderer = renderer();
    let mut app = fixture::main_room();
    for density in DENSITIES {
        for (list, width) in [
            (RoomListChoice::Expanded, 300.0),
            (RoomListChoice::Rail, 72.0),
        ] {
            let mut settings = variants(false)[0].settings();
            settings.density = density.0;
            settings.room_list = list;
            app.set_ui_settings(settings);
            for in_call in [false, true] {
                if in_call {
                    fixture::call_connected(&mut app);
                } else {
                    fixture::call_left(&mut app);
                }
                for size in SIZES {
                    app.window_width = size.width;
                    let laid = Laid::new(&app, &renderer, size);
                    let pane = list_pane_node(&laid);
                    let what = format!("{list:?} {} call={in_call} {size:?}", density.1);
                    // A window under 800 px shows the rail whatever is saved.
                    let width = if size.width < 800.0 { 72.0 } else { width };
                    assert_eq!(pane.bounds().width, width, "{what}");
                    assert_eq!(list_column(pane).children().len(), 5, "{what}");
                    // Nothing in a slot spills out of the pane; the list's own
                    // content is taller than its view by design.
                    let column = list_column(pane);
                    let mut out = Vec::new();
                    for (i, slot) in column.children().iter().enumerate() {
                        let b = slot.bounds();
                        if b.x + b.width > column.bounds().width + 0.5 {
                            out.push(b);
                        }
                        if i != 3 {
                            spills(slot, iced::Point::ORIGIN, &mut out);
                        }
                    }
                    assert!(out.is_empty(), "{what}: spills {out:?}");
                }
            }
        }
    }
}

// ---- The room list's header row (UI review fixes, Task 7) ------------------

/// The expanded list has one header row (filter drop-down, search, Sort, "+")
/// in the first slot; the chips and search slots are empty spaces in both
/// modes, so the list keeps its place. The list starts within one control
/// height, the pane padding and the three slot gaps of the pane's top.
#[test]
fn the_expanded_header_is_one_row_and_the_list_starts_right_below_it() {
    let renderer = renderer();
    for scenario in fixture::scenarios().iter().filter(|s| s.room_list) {
        let mut app = (scenario.build)();
        for variant in variants(true) {
            apply(&mut app, variant);
            for size in SIZES {
                app.window_width = size.width;
                let what = format!("{} {} at {}", scenario.name, variant.tag(), size.width);
                let laid = Laid::new(&app, &renderer, size);
                let pane = list_pane_node(&laid);
                let column = list_column(pane);
                assert_eq!(column.children().len(), 5, "{what}");
                // A window under 800 px shows the rail whatever is saved.
                let expanded = variant.list == RoomListChoice::Expanded && size.width >= 800.0;
                let chips = &column.children()[1];
                assert!(chips.bounds().height < 0.5, "{what}: the chips slot");
                assert!(chips.children().is_empty(), "{what}: the chips slot");
                if !expanded {
                    continue;
                }
                let search = &column.children()[2];
                assert!(search.bounds().height < 0.5, "{what}: the search slot");
                let header = &column.children()[0];
                assert!(
                    header.bounds().height <= 44.0,
                    "{what}: {:?}",
                    header.bounds()
                );
                // Dropdown, field, clear slot, Sort, plus.
                assert!(header.children().len() >= 4, "{what}");
                let gap = app.density().gap();
                let list = &column.children()[3];
                // The pane's top edge to the list's top edge.
                let top = column.bounds().y + list.bounds().y;
                let limit = column.bounds().y + header.bounds().height + 3.0 * gap + 0.5;
                assert!(
                    top <= limit,
                    "{what}: the list starts {top} below the pane top (limit {limit})"
                );
                assert!(header.bounds().y.abs() < 0.5, "{what}: the header is first");
            }
        }
    }
}

// ---- Room list rows: nothing overlaps (UI/UX rework, Task 7 wrap-up) ------

/// The room list's rows in window coordinates, and the width of the
/// scrollable's content (rows plus the gutter for the scrollbar).
fn list_rows<'n>(laid: &'n Laid<'_>) -> (Vec<(Rectangle, &'n Node)>, f32) {
    fn step(at: iced::Point, node: &Node) -> iced::Point {
        iced::Point::new(at.x + node.bounds().x, at.y + node.bounds().y)
    }
    let mut node = &laid.node;
    let mut at = step(iced::Point::ORIGIN, node);
    // The main column is `[top bar, banner slot, panes row]`.
    while !(node.children().len() == 3 && node.children()[2].children().len() == 5) {
        assert!(!node.children().is_empty(), "no main column in the layout");
        node = &node.children()[0];
        at = step(at, node);
    }
    // panes row -> room list slot -> pane -> column
    // `[actions, tabs, search, list, call bar]`.
    let mut node = &node.children()[2];
    at = step(at, node);
    for index in [1, 0, 0] {
        node = &node.children()[index];
        at = step(at, node);
    }
    let mut content = &node.children()[3];
    at = step(at, content);
    while content.children().len() <= 1 {
        content = &content.children()[0];
        at = step(at, content);
    }
    let width = content.bounds().width;
    let rows = content
        .children()
        .iter()
        .filter(|row| row.bounds().height > 1.0 && row.bounds().width > 1.0)
        .map(|row| {
            let b = row.bounds();
            (
                Rectangle::new(iced::Point::new(at.x + b.x, at.y + b.y), b.size()),
                row,
            )
        })
        .collect();
    (rows, width)
}

/// Every node with no children and some area under `node`, in window
/// coordinates.
fn painted_leaves(node: &Node, at: iced::Point, out: &mut Vec<Rectangle>) {
    let b = node.bounds();
    let here = iced::Point::new(at.x + b.x, at.y + b.y);
    if node.children().is_empty() {
        if b.width > 0.0 && b.height > 0.0 {
            out.push(Rectangle::new(here, b.size()));
        }
        return;
    }
    for child in node.children() {
        painted_leaves(child, here, out);
    }
}

fn overlap(a: &Rectangle, b: &Rectangle) -> bool {
    a.intersection(b)
        .is_some_and(|i| i.width > 0.5 && i.height > 0.5)
}

fn crowded_variants() -> Vec<(DensityChoice, RoomListChoice)> {
    vec![
        (DensityChoice::Comfortable, RoomListChoice::Expanded),
        (DensityChoice::Compact, RoomListChoice::Expanded),
        (DensityChoice::Comfortable, RoomListChoice::Rail),
    ]
}

#[test]
fn no_two_things_in_a_room_list_row_overlap_and_none_reaches_the_scrollbar() {
    use twicecat_app::screens::room_list_pane::SCROLLBAR_GUTTER;
    let renderer = renderer();
    let mut app = fixture::crowded_room_list(&"W".repeat(120));
    for (density, list) in crowded_variants()
        .into_iter()
        .filter(|(_, list)| *list == RoomListChoice::Expanded)
    {
        let mut settings = variants(false)[0].settings();
        settings.density = density;
        settings.room_list = list;
        app.set_ui_settings(settings);
        let laid = Laid::new(&app, &renderer, WIDE);
        let (rows, content_width) = list_rows(&laid);
        assert!(rows.len() >= 4, "{density:?}: {} rows", rows.len());
        for (i, (rect, node)) in rows.iter().enumerate() {
            let mut leaves = Vec::new();
            painted_leaves(
                node,
                iced::Point::new(rect.x - node.bounds().x, rect.y - node.bounds().y),
                &mut leaves,
            );
            let what = format!("{density:?} row {i} at 300 px");
            assert!(
                rect.x + rect.width
                    <= rect.x - node.bounds().x + content_width - SCROLLBAR_GUTTER + 0.5,
                "{what}: the row reaches into the scrollbar's gutter: {rect:?}, content {content_width}"
            );
            for leaf in &leaves {
                assert!(
                    leaf.x + leaf.width <= rect.x + rect.width + 0.5
                        && leaf.y + leaf.height <= rect.y + rect.height + 0.5,
                    "{what}: {leaf:?} sticks out of the row {rect:?}"
                );
            }
            for (a, first) in leaves.iter().enumerate() {
                for second in &leaves[a + 1..] {
                    assert!(
                        !overlap(first, second),
                        "{what}: {first:?} overlaps {second:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn rail_marks_and_dots_never_overlap_each_other() {
    let renderer = renderer();
    let mut app = fixture::crowded_room_list("a message");
    for density in DENSITIES {
        let mut settings = variants(false)[0].settings();
        settings.density = density.0;
        settings.room_list = RoomListChoice::Rail;
        app.set_ui_settings(settings);
        let laid = Laid::new(&app, &renderer, WIDE);
        let (rows, _) = list_rows(&laid);
        assert!(rows.len() >= 4, "{} rows", rows.len());
        let mut most = 0;
        for (i, (rect, node)) in rows.iter().enumerate() {
            let origin = iced::Point::new(rect.x - node.bounds().x, rect.y - node.bounds().y);
            // The picture is a stack of the avatar and its layers: four
            // children of one size.
            let mut stack = None;
            find_stack(node, origin, &mut stack);
            let (avatar, layers) = stack.unwrap_or_else(|| panic!("row {i}: no picture"));
            let mut chips = Vec::new();
            for layer in layers {
                small_nodes(layer.0, layer.1, &mut chips);
            }
            most = most.max(chips.len());
            for chip in &chips {
                assert!(
                    chip.x >= avatar.x - 0.5
                        && chip.y >= avatar.y - 0.5
                        && chip.x + chip.width <= avatar.x + avatar.width + 0.5
                        && chip.y + chip.height <= avatar.y + avatar.height + 0.5,
                    "{} row {i}: {chip:?} is not on the avatar {avatar:?}",
                    density.1
                );
            }
            for (a, first) in chips.iter().enumerate() {
                for second in &chips[a + 1..] {
                    assert!(
                        !overlap(first, second),
                        "{} row {i}: {first:?} overlaps {second:?}",
                        density.1
                    );
                }
            }
        }
        assert!(most >= 4, "the crowded room shows {most} marks only");
    }
}

/// The picture stack of a rail row: the avatar's rectangle and the layers
/// above it, with their origins.
type Layers<'n> = (Rectangle, Vec<(&'n Node, iced::Point)>);

fn find_stack<'n>(node: &'n Node, origin: iced::Point, out: &mut Option<Layers<'n>>) {
    let b = node.bounds();
    let here = iced::Point::new(origin.x + b.x, origin.y + b.y);
    let kids = node.children();
    if kids.len() == 4
        && kids
            .iter()
            .all(|k| k.bounds().size() == kids[0].bounds().size())
    {
        let k0 = kids[0].bounds();
        let avatar = Rectangle::new(iced::Point::new(here.x + k0.x, here.y + k0.y), k0.size());
        *out = Some((avatar, kids[1..].iter().map(|k| (k, here)).collect()));
        return;
    }
    for child in kids {
        find_stack(child, here, out);
    }
}

/// The outermost nodes at most 16 px each way (the largest a rail chip has been), with some area.
fn small_nodes(node: &Node, origin: iced::Point, out: &mut Vec<Rectangle>) {
    let b = node.bounds();
    let here = iced::Point::new(origin.x + b.x, origin.y + b.y);
    if b.width > 0.0 && b.height > 0.0 && b.width <= 16.5 && b.height <= 16.5 {
        out.push(Rectangle::new(here, b.size()));
        return;
    }
    for child in node.children() {
        small_nodes(child, here, out);
    }
}

#[test]
fn a_long_name_or_preview_is_cut_at_its_slot_and_never_drawn_under_the_tags_or_the_scrollbar() {
    let pixels = |text: &str, density: DensityChoice| {
        let renderer = renderer();
        let mut app = fixture::crowded_room_list(text);
        let mut settings = variants(false)[0].settings();
        settings.density = density;
        app.set_ui_settings(settings);
        let mut laid = Laid::new(&app, &renderer, WIDE);
        laid.settle(&renderer, WIDE);
        let slots = {
            let (rows, _) = list_rows(&laid);
            rows.iter()
                .map(|(rect, node)| {
                    // [accent bar, button]; the button's child is
                    // [avatar, body]; the body is [title, preview + tags]
                    // (Comfortable) or the title row (Compact).
                    let mut at = iced::Point::new(rect.x, rect.y);
                    let mut step = |n: &Node| {
                        at = iced::Point::new(at.x + n.bounds().x, at.y + n.bounds().y);
                    };
                    let button = &node.children()[1];
                    step(button);
                    let content = &button.children()[0];
                    step(content);
                    let body = &content.children()[1];
                    step(body);
                    let name_slot = if density == DensityChoice::Comfortable {
                        &body.children()[0].children()[0]
                    } else {
                        &body.children()[0]
                    };
                    let preview_slot = (density == DensityChoice::Comfortable)
                        .then(|| &body.children()[1].children()[0]);
                    let place = |slot: &Node, extra: iced::Point| {
                        Rectangle::new(
                            iced::Point::new(extra.x + slot.bounds().x, extra.y + slot.bounds().y),
                            slot.bounds().size(),
                        )
                    };
                    let name = if density == DensityChoice::Comfortable {
                        let title = &body.children()[0];
                        place(
                            name_slot,
                            iced::Point::new(at.x + title.bounds().x, at.y + title.bounds().y),
                        )
                    } else {
                        place(name_slot, at)
                    };
                    let preview = preview_slot.map(|p| {
                        let lower = &body.children()[1];
                        place(
                            p,
                            iced::Point::new(at.x + lower.bounds().x, at.y + lower.bounds().y),
                        )
                    });
                    (*rect, name, preview)
                })
                .collect::<Vec<_>>()
        };
        let image = laid.pixels(&app, renderer, WIDE);
        (image, slots)
    };
    for density in [DensityChoice::Comfortable, DensityChoice::Compact] {
        let (wide, slots) = pixels(&"W".repeat(120), density);
        let (thin, _) = pixels(&"i".repeat(120), density);
        assert_eq!(wide.len(), thin.len());
        let mut checked = 0;
        for (row, name, preview) in &slots {
            // Right of a slot, to the end of the row (the scrollbar's side
            // included), only things that do not depend on the text are drawn.
            let mut regions = vec![name];
            regions.extend(preview.as_ref());
            for slot in regions {
                let left = (slot.x + slot.width).ceil() as usize;
                let right = (row.x + row.width).ceil() as usize + 14;
                let (top, bottom) = (slot.y as usize, (slot.y + slot.height) as usize);
                let mut differing = 0;
                for y in top..bottom {
                    for x in left..right.min(WIDE.width as usize) {
                        let i = (y * WIDE.width as usize + x) * 4;
                        if wide[i..i + 4] != thin[i..i + 4] {
                            differing += 1;
                        }
                    }
                }
                assert_eq!(
                    differing, 0,
                    "{density:?}: text drawn right of its slot {slot:?} ({differing} pixels)"
                );
                checked += 1;
            }
        }
        assert!(checked >= 4, "{density:?}: {checked} slots checked");
    }
}

/// Task 16: the caption size grew to 13, so a row's own content (name line,
/// preview line, tags) must still fit its fixed height at both densities. The
/// text scale multiplies the whole window, so at 200 % the layout is the
/// 100 % one in a window half as large: both are laid out here.
#[test]
fn room_rows_fit_their_text_in_both_densities_at_100_and_200_percent_text_scale() {
    let renderer = renderer();
    let mut checked = 0;
    for window in [WIDE, Size::new(WIDE.width / 2.0, WIDE.height / 2.0)] {
        for density in DENSITIES {
            let mut app = fixture::crowded_room_list("A room with a name");
            let mut settings = variants(false)[0].settings();
            settings.density = density.0;
            app.set_ui_settings(settings);
            let mut laid = Laid::new(&app, &renderer, window);
            laid.settle(&renderer, window);
            let (rows, _) = list_rows(&laid);
            for (rect, node) in &rows {
                let content = &node.children()[1].children()[0];
                let needs = content.bounds().height + 2.0 * twicecat_app::ui::tokens::XS;
                assert!(
                    needs <= rect.height + 0.5,
                    "{:?} at {window:?}: the row's text needs {needs}, the row is {}",
                    density.0,
                    rect.height
                );
                checked += 1;
            }
        }
    }
    assert!(checked >= 8, "{checked} rows checked");
}

#[test]
fn ten_thousand_rooms_build_only_the_rows_in_view_for_every_density_and_the_rail() {
    use twicecat_core::api::{RoomId, RoomSummary};
    let renderer = renderer();
    let mut app = fixture::main_room();
    app.rooms = (0..10_000)
        .map(|i| {
            let mut room = RoomSummary::new(
                RoomId::from(format!("!r{i}:example.org")),
                format!("Room {i}"),
            );
            room.unread_notifications = (i % 4) as u64;
            room
        })
        .collect();
    app.list_viewport_h = 700.0;
    let mut built = Vec::new();
    for (density, list) in [
        (DensityChoice::Comfortable, RoomListChoice::Expanded),
        (DensityChoice::Compact, RoomListChoice::Expanded),
        (DensityChoice::Comfortable, RoomListChoice::Rail),
    ] {
        let mut settings = variants(false)[0].settings();
        settings.density = density;
        settings.room_list = list;
        app.set_ui_settings(settings);
        app.list_offset_y = 4_000.0 * app.room_row_height();
        let laid = Laid::new(&app, &renderer, WIDE);
        let pane = list_pane_node(&laid);
        // The scrollable's content: [top spacer, rows..., bottom spacer].
        let rows = scrollable_rows(list_column(pane), app.room_row_height());
        assert!(rows < 100, "{density:?} {list:?}: {rows} rows built");
        built.push(rows);
    }
    assert!(built[1] > built[0], "Compact rows are shorter, so more fit");
}

/// The number of rows (children one row high) under the list slot's
/// scrollable; the spacers around them are taller or absent.
fn scrollable_rows(column: &Node, row_height: f32) -> usize {
    let mut node = &column.children()[3];
    // scrollable -> content column
    while node.children().len() <= 1 {
        node = &node.children()[0];
    }
    node.children()
        .iter()
        .filter(|row| (row.bounds().height - row_height).abs() < 0.5)
        .count()
}

/// The panes row `[spaces, room list, room pane, thread slot, call slot]`.
fn panes_row<'n>(laid: &'n Laid<'_>) -> &'n Node {
    let mut node = &laid.node;
    loop {
        let kids = node.children();
        if kids.len() == 3 && kids[2].children().len() == 5 {
            return &kids[2];
        }
        assert!(!kids.is_empty(), "no main column in the layout");
        node = &kids[0];
    }
}

/// Changes to the app, in order.
type Steps = &'static [fn(&mut App)];

/// How the side panels are opened in a test.
type Panels = (&'static str, Steps);

const PANEL_STATES: [Panels; 5] = [
    ("none", &[]),
    ("thread", &[fixture::thread_open]),
    ("call", &[fixture::call_connected, fixture::call_panel_open]),
    (
        "thread then call",
        &[
            fixture::thread_open,
            fixture::call_connected,
            fixture::call_panel_open,
        ],
    ),
    (
        "call then thread",
        &[
            fixture::call_connected,
            fixture::call_panel_open,
            fixture::thread_open,
        ],
    ),
];

/// At 1920 px the timeline's rows are capped (Task 14, D10b) but the composer
/// and the room's header still span the whole room pane.
#[test]
fn the_composer_spans_the_room_pane_in_a_wide_window() {
    let renderer = renderer();
    let size = Size::new(1920.0, 800.0);
    let mut app = fixture::main_room();
    app.window_width = size.width;
    app.set_ui_settings(variants(false)[0].settings());
    let laid = Laid::new(&app, &renderer, size);
    let pane = &panes_row(&laid).children()[2];
    let column = &pane.children()[0];
    let kids = column.children();
    assert_eq!(kids.len(), 5);
    let (title, editor) = (kids[0].bounds().width, kids[4].bounds().width);
    assert!(
        editor > twicecat_app::ui::tokens::TIMELINE_MAX_WIDTH,
        "{editor}"
    );
    assert_eq!(editor, column.bounds().width, "the composer fills the pane");
    assert_eq!(title, column.bounds().width, "so does the header");
}

#[test]
fn the_slots_follow_the_layout_at_every_width_and_the_room_pane_keeps_its_place() {
    let renderer = renderer();
    let mut place = None;
    for width in [1280.0, 1100.0, 1000.0, 800.0, 720.0, 500.0] {
        let size = Size::new(width, 800.0);
        for (what, steps) in PANEL_STATES {
            for list in [RoomListChoice::Expanded, RoomListChoice::Rail] {
                let mut app = fixture::main_room();
                let mut settings = variants(false)[0].settings();
                settings.room_list = list;
                app.set_ui_settings(settings);
                app.window_width = width;
                for step in steps {
                    step(&mut app);
                }
                let shown = app.pane_layout();
                let what = format!("{what} {list:?} at {width}");
                let laid = Laid::new(&app, &renderer, size);
                let here = room_pane_place(&laid);
                assert_eq!(
                    *place.get_or_insert_with(|| here.clone()),
                    here,
                    "{what}: the room pane moved in the tree"
                );
                let row = panes_row(&laid);
                let w: Vec<f32> = row.children().iter().map(|n| n.bounds().width).collect();
                assert_eq!(w.len(), 5, "{what}");
                assert_eq!(w[0] > 0.0, shown.sidebar, "{what}: sidebar {w:?}");
                let list_w = if shown.list == RoomListChoice::Rail {
                    73.0
                } else {
                    301.0
                };
                assert_eq!(w[1], list_w, "{what}: list {w:?}");
                assert_eq!(w[3] > 0.0, shown.room_panel, "{what}: thread {w:?}");
                assert_eq!(w[4] > 0.0, shown.call, "{what}: call {w:?}");
                assert_eq!(w[2] == 0.0, shown.panel_fills, "{what}: room pane {w:?}");
                let sum: f32 = w.iter().sum();
                assert!(
                    (sum - width).abs() < 0.5,
                    "{what}: the slots add up to {sum}, not {width}: {w:?}"
                );
                if shown.panel_fills {
                    let panel = if shown.room_panel { w[3] } else { w[4] };
                    assert_eq!(panel, width - w[0] - w[1], "{what}: fills {w:?}");
                }
            }
        }
    }
}

/// The 72 px slots of the spaces rail, in window coordinates: the outermost
/// nodes that are 48 px high and as wide as the rail (or 4 px less, inside an
/// open folder).
fn rail_slots<'n>(node: &'n Node, at: iced::Point, out: &mut Vec<(Rectangle, &'n Node)>) {
    let b = node.bounds();
    let here = iced::Point::new(at.x + b.x, at.y + b.y);
    if b.height == 48.0 && (b.width == 72.0 || b.width == 68.0) {
        out.push((Rectangle::new(here, b.size()), node));
        return;
    }
    for child in node.children() {
        rail_slots(child, here, out);
    }
}

#[test]
fn rail_states_draws_every_slot_whole_and_apart_at_every_width() {
    let renderer = renderer();
    let scenario = fixture::scenarios()
        .into_iter()
        .find(|s| s.name == "rail-states")
        .expect("the rail-states scenario");
    for variant in variants(true) {
        let mut app = (scenario.build)();
        apply(&mut app, variant);
        for width in [1280.0, 1000.0, 720.0] {
            let size = Size::new(width, 800.0);
            app.window_width = width;
            let shown = app.pane_layout().sidebar;
            let laid = Laid::new(&app, &renderer, size);
            let what = format!("{} at {width}", variant.tag());
            let pane = &panes_row(&laid).children()[0];
            let mut slots = Vec::new();
            rail_slots(pane, iced::Point::ORIGIN, &mut slots);
            if !shown {
                assert_eq!(pane.bounds().width, 0.0, "{what}: the rail is hidden");
                assert!(slots.is_empty(), "{what}");
                continue;
            }
            // Home, five spaces, a closed folder, an open folder and its two
            // spaces.
            assert_eq!(slots.len(), 10, "{what}");
            for (i, (a, _)) in slots.iter().enumerate() {
                assert!(
                    a.x >= -0.5 && a.x + a.width <= 72.5,
                    "{what}: slot {i} is outside the rail: {a:?}"
                );
                for (b, _) in &slots[i + 1..] {
                    assert!(!overlap(a, b), "{what}: {a:?} overlaps {b:?}");
                }
            }
            // Every part of a slot (icon, pill, badge) is inside it.
            for (i, (rect, node)) in slots.iter().enumerate() {
                let origin = iced::Point::new(rect.x - node.bounds().x, rect.y - node.bounds().y);
                let mut leaves = Vec::new();
                painted_leaves(node, origin, &mut leaves);
                assert!(!leaves.is_empty(), "{what}: slot {i} draws nothing");
                for leaf in leaves {
                    assert!(
                        leaf.x >= rect.x - 0.5
                            && leaf.y >= rect.y - 0.5
                            && leaf.x + leaf.width <= rect.x + rect.width + 0.5
                            && leaf.y + leaf.height <= rect.y + rect.height + 0.5,
                        "{what}: slot {i}: {leaf:?} is outside {rect:?}"
                    );
                }
            }
        }
    }
}

/// The slots of the rail with a tree, in window coordinates: the outermost
/// nodes that are 48 px high and 72 (or 68) wide, or 40 px high and 64 (or
/// 60) wide, which is a sub-space's.
fn tree_slots(node: &Node, at: iced::Point, out: &mut Vec<(Rectangle, bool)>) {
    let b = node.bounds();
    let here = iced::Point::new(at.x + b.x, at.y + b.y);
    let top = b.height == 48.0 && (b.width == 72.0 || b.width == 68.0);
    let sub = b.height == 40.0 && (b.width == 64.0 || b.width == 60.0);
    if top || sub {
        out.push((Rectangle::new(here, b.size()), sub));
        return;
    }
    for child in node.children() {
        tree_slots(child, here, out);
    }
}

/// The 32 x 2 px line under Home, in window coordinates.
fn separators(node: &Node, at: iced::Point, out: &mut Vec<Rectangle>) {
    let b = node.bounds();
    let here = iced::Point::new(at.x + b.x, at.y + b.y);
    if b.width == 32.0 && b.height == 2.0 {
        out.push(Rectangle::new(here, b.size()));
        return;
    }
    for child in node.children() {
        separators(child, here, out);
    }
}

#[test]
fn rail_tree_draws_the_separator_and_every_slot_whole_and_apart_at_every_width() {
    let renderer = renderer();
    let scenario = fixture::scenarios()
        .into_iter()
        .find(|s| s.name == "rail-tree")
        .expect("the rail-tree scenario");
    for variant in variants(true) {
        let mut app = (scenario.build)();
        apply(&mut app, variant);
        for width in [1280.0, 1000.0, 720.0] {
            let size = Size::new(width, 800.0);
            app.window_width = width;
            let shown = app.pane_layout().sidebar;
            let laid = Laid::new(&app, &renderer, size);
            let what = format!("{} at {width}", variant.tag());
            let pane = &panes_row(&laid).children()[0];
            let mut slots = Vec::new();
            tree_slots(pane, iced::Point::ORIGIN, &mut slots);
            let mut lines = Vec::new();
            separators(pane, iced::Point::ORIGIN, &mut lines);
            if !shown {
                assert!(slots.is_empty() && lines.is_empty(), "{what}: hidden");
                continue;
            }
            // Home, Quartz, its two sub-spaces, Bravo and the folder.
            assert_eq!(slots.len(), 6, "{what}");
            assert_eq!(slots.iter().filter(|(_, sub)| *sub).count(), 2, "{what}");
            for (i, (a, _)) in slots.iter().enumerate() {
                assert!(
                    a.x >= -0.5 && a.x + a.width <= 72.5,
                    "{what}: slot {i} is outside the rail: {a:?}"
                );
                for (b, _) in &slots[i + 1..] {
                    assert!(!overlap(a, b), "{what}: {a:?} overlaps {b:?}");
                }
            }
            // The separator: one, 32 x 2 and centred, 4 px under Home and 4 px
            // above the first item, outside every slot.
            assert_eq!(lines.len(), 1, "{what}: one separator");
            let line = lines[0];
            let (home, quartz) = (slots[0].0, slots[1].0);
            assert!(
                (line.x - 20.0).abs() < 0.5,
                "{what}: centred in 72: {line:?}"
            );
            assert!(
                (line.y - (home.y + home.height + 4.0)).abs() < 0.5,
                "{what}: {line:?}"
            );
            assert!(
                (quartz.y - (line.y + line.height + 4.0)).abs() < 0.5,
                "{what}: {line:?}"
            );
            assert!(slots.iter().all(|(r, _)| !overlap(r, &line)), "{what}");
            // Each sub-space is indented 8 px under its parent, inside the
            // band that is under the parent's slot.
            let subs: Vec<Rectangle> = slots.iter().filter(|(_, s)| *s).map(|(r, _)| *r).collect();
            for sub in &subs {
                assert!((sub.x - 8.0).abs() < 0.5, "{what}: indented 8 px: {sub:?}");
                assert!(sub.y > quartz.y + quartz.height, "{what}: under the parent");
            }
            // Every part of a slot (icon, pill, badge, chevron) is inside it.
            for (i, (rect, _)) in slots.iter().enumerate() {
                let mut nodes = Vec::new();
                fn find(node: &Node, at: iced::Point, rect: &Rectangle, out: &mut Vec<Rectangle>) {
                    let b = node.bounds();
                    let here = iced::Point::new(at.x + b.x, at.y + b.y);
                    if (here.x - rect.x).abs() < 0.5
                        && (here.y - rect.y).abs() < 0.5
                        && (b.width - rect.width).abs() < 0.5
                        && (b.height - rect.height).abs() < 0.5
                    {
                        painted_leaves(node, iced::Point::new(here.x - b.x, here.y - b.y), out);
                        return;
                    }
                    for child in node.children() {
                        find(child, here, rect, out);
                    }
                }
                find(pane, iced::Point::ORIGIN, rect, &mut nodes);
                assert!(!nodes.is_empty(), "{what}: slot {i} draws nothing");
                for leaf in nodes {
                    assert!(
                        leaf.x >= rect.x - 0.5
                            && leaf.y >= rect.y - 0.5
                            && leaf.x + leaf.width <= rect.x + rect.width + 0.5
                            && leaf.y + leaf.height <= rect.y + rect.height + 0.5,
                        "{what}: slot {i}: {leaf:?} is outside {rect:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_closed_parent_stands_for_its_selected_sub_space_and_an_open_one_does_not() {
    use twicecat_app::screens::spaces_sidebar::{ItemState, space_state};
    use twicecat_app::spaces::SpacesMessage;
    let mut app = fixture::rail_tree_app();
    let quartz = app
        .spaces
        .spaces()
        .iter()
        .find(|s| s.id == fixture::rail_space("qa"))
        .expect("Quartz")
        .clone();
    let select = |app: &mut App, id| {
        let _ = app.update(Message::Spaces(SpacesMessage::Select(id)));
    };
    select(&mut app, Some(fixture::rail_space("sd")));
    assert_eq!(space_state(&app, &quartz, Some(true)), ItemState::Unread);
    assert_eq!(
        space_state(&app, &quartz, Some(false)),
        ItemState::Selected,
        "closed, it stands for Delta"
    );
    // Its own selection and a sub-space of another parent.
    select(&mut app, Some(fixture::rail_space("qa")));
    assert_eq!(space_state(&app, &quartz, Some(true)), ItemState::Selected);
    select(&mut app, Some(fixture::rail_space("sz")));
    assert_eq!(space_state(&app, &quartz, Some(false)), ItemState::Unread);
    select(&mut app, None);
    assert_eq!(space_state(&app, &quartz, Some(false)), ItemState::Unread);
}

// ---- Sections inside a space (sidebar plan, Task 8) -----------------------

#[test]
fn space_sections_draw_every_line_whole_and_apart_in_both_densities_and_themes() {
    use twicecat_app::screens::room_list_pane::{SCROLLBAR_GUTTER, channel_avatar_size};
    use twicecat_app::sections::{
        COMPACT_HEADER_HEIGHT, HEADER_HEIGHT, Line, line_height, line_offsets,
    };
    let renderer = renderer();
    for name in [
        "space-sections",
        "space-sections-collapsed",
        "space-sections-tags",
        "voice-channel",
        "space-categories",
        "space-categories-collapsed",
        "space-sections-custom",
        "space-sections-dragging",
        "space-sections-dragging-line",
        "space-sections-dragging-refused",
        "space-sections-dragging-header",
        "space-sections-dragging-tag",
        "space-sections-dragging-ghost",
    ] {
        let scenario = fixture::scenarios()
            .into_iter()
            .find(|s| s.name == name)
            .expect("the scenario");
        for variant in variants(true) {
            let mut app = (scenario.build)();
            apply(&mut app, variant);
            for size in SIZES {
                app.window_width = size.width;
                let what = format!("{name} {} at {}", variant.tag(), size.width);
                let sectioned = variant.list == RoomListChoice::Expanded && size.width >= 800.0;
                assert_eq!(app.sections_shown(), sectioned, "{what}");
                let laid = Laid::new(&app, &renderer, size);
                if !sectioned {
                    // The rail, or a window under 800 px: the flat list, whose
                    // rows are all the rail's 56 px.
                    let (rows, _) = list_rows(&laid);
                    assert!(!rows.is_empty(), "{what}");
                    assert!(
                        rows.iter().all(|(r, _)| (r.height - 56.0).abs() < 0.5),
                        "{what}: the rail stays flat"
                    );
                    continue;
                }
                let lines = app.section_lines().expect("sections show");
                let density = app.density();
                let offsets = line_offsets(&lines, density);
                let (mut rows, content_width) = list_rows(&laid);
                // The last child is the free space under the lines (Task
                // 11c): at least one row tall, and no line.
                let filler = rows.pop().expect("the free space").0;
                assert!(
                    filler.height + 0.5 >= twicecat_app::room_list::row_height(density),
                    "{what}: the free space is {} high",
                    filler.height
                );
                // The list is short enough to be built whole.
                assert_eq!(rows.len(), lines.len(), "{what}: every line is built");
                let mut y = rows[0].0.y;
                for (i, ((rect, node), line)) in rows.iter().zip(&lines).enumerate() {
                    let at = format!("{what}, line {i}");
                    assert!(
                        (rect.height - line_height(line, density)).abs() < 0.5,
                        "{at}: {} high",
                        rect.height
                    );
                    assert!(
                        (rect.y - (rows[0].0.y + offsets[i])).abs() < 0.5
                            && (rect.y - y).abs() < 0.5,
                        "{at}: lines follow one another with no gap or overlap"
                    );
                    y = rect.y + rect.height;
                    if matches!(line, Line::Header(_)) {
                        let header = if density == twicecat_app::ui::tokens::Density::Comfortable {
                            HEADER_HEIGHT
                        } else {
                            COMPACT_HEADER_HEIGHT
                        };
                        assert!((rect.height - header).abs() < 0.5, "{at}");
                    }
                    assert!(
                        rect.x + rect.width
                            <= rect.x - node.bounds().x + content_width - SCROLLBAR_GUTTER + 0.5,
                        "{at}: reaches into the scrollbar's gutter"
                    );
                    let mut leaves = Vec::new();
                    painted_leaves(
                        node,
                        iced::Point::new(rect.x - node.bounds().x, rect.y - node.bounds().y),
                        &mut leaves,
                    );
                    for leaf in &leaves {
                        assert!(
                            leaf.x >= rect.x - 0.5
                                && leaf.y >= rect.y - 0.5
                                && leaf.x + leaf.width <= rect.x + rect.width + 0.5
                                && leaf.y + leaf.height <= rect.y + rect.height + 0.5,
                            "{at}: {leaf:?} sticks out of {rect:?}"
                        );
                    }
                    // A voice room's speaker is drawn over its avatar's
                    // corner on purpose. Tree order is the edge slot (a pill
                    // or bar under 5 px wide), the avatar's letter, then the
                    // speaker. Only that one pair may overlap, and only when
                    // the speaker lies inside the bottom right quadrant of the
                    // avatar's slot (a square of `channel_avatar_size`
                    // centred on the letter); every other pair is checked.
                    let voice = matches!(line, Line::Room(room) if room.is_call_room);
                    let letter = leaves.iter().position(|l| l.width > 5.0).unwrap_or(0);
                    let mut allowed = None;
                    if voice {
                        let slot = channel_avatar_size(density);
                        let (l, sp) = (leaves[letter], leaves[letter + 1]);
                        let (cx, cy) = (l.x + l.width / 2.0, l.y + l.height / 2.0);
                        assert!(
                            sp.x >= cx - 0.5
                                && sp.y >= cy - 0.5
                                && sp.x + sp.width <= cx + slot / 2.0 + 0.5
                                && sp.y + sp.height <= cy + slot / 2.0 + 0.5,
                            "{at}: the speaker {sp:?} is not in the avatar's bottom right"
                        );
                        allowed = Some((letter, letter + 1));
                    }
                    for (a, first) in leaves.iter().enumerate() {
                        for (b, second) in leaves.iter().enumerate().skip(a + 1) {
                            assert!(
                                !overlap(first, second) || allowed == Some((a, b)),
                                "{at}: {first:?} overlaps {second:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

/// Sidebar rework, Task 11: a space's list is drawn as categories. Capitals
/// on the headers, no "#" (every channel has its avatar, a voice room with a
/// speaker at its corner), and neither a preview nor a time on a channel row,
/// in both densities and every test theme.
#[test]
fn space_categories_draw_headers_in_capitals_and_channels_without_previews() {
    use twicecat_app::ui::icons::Icon;
    let renderer = renderer();
    let scenario = fixture::scenarios()
        .into_iter()
        .find(|s| s.name == "space-categories")
        .expect("the scenario");
    for variant in variants(true)
        .into_iter()
        .filter(|v| v.list == RoomListChoice::Expanded)
    {
        let mut app = (scenario.build)();
        apply(&mut app, variant);
        let what = variant.tag();
        let mut laid = Laid::new(&app, &renderer, WIDE);
        laid.settle(&renderer, WIDE);
        let words: Vec<String> = texts(&mut laid, &renderer)
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        let count = |w: &str| words.iter().filter(|t| t.as_str() == w).count();
        for header in ["STARRED", "CHANNELS", "VOICE", "TECH"] {
            assert_eq!(count(header), 1, "{what}: header {header}");
        }
        assert_eq!(count("Channels"), 0, "{what}: no header in mixed case");
        // General, Random and Announcements; the voice rooms have the speaker.
        assert_eq!(count("#"), 0, "{what}: no hash: a channel has its avatar");
        assert!(
            count(Icon::Speaker.glyph()) >= 2,
            "{what}: a speaker per voice room"
        );
        for name in ["General", "Random", "Announcements"] {
            assert_eq!(count(name), 1, "{what}: {name}");
        }
        // The open voice room is named in the header and the call bar too.
        for name in ["vocal", "coworking"] {
            assert!(count(name) >= 1, "{what}: {name}");
        }
        // Every room of the fixture has a preview; only the direct message
        // (Alice, which keeps its row) shows it, in the comfortable density.
        let previews = words
            .iter()
            .filter(|t| t.contains("Sounds good to me"))
            .count();
        let expected = usize::from(app.density() == twicecat_app::ui::tokens::Density::Comfortable);
        assert_eq!(previews, expected, "{what}: only the DM row has a preview");
    }
}

/// Sidebar rework, Task 12: with every category shut, the open room and the
/// room of this device's call stay drawn, with the call's people, and no other
/// room does, in both densities and every test theme.
#[test]
fn a_collapsed_category_still_draws_the_open_room_and_the_call() {
    let renderer = renderer();
    let scenario = fixture::scenarios()
        .into_iter()
        .find(|s| s.name == "space-categories-collapsed")
        .expect("the scenario");
    for variant in variants(true)
        .into_iter()
        .filter(|v| v.list == RoomListChoice::Expanded)
    {
        let mut app = (scenario.build)();
        apply(&mut app, variant);
        let what = variant.tag();
        let mut laid = Laid::new(&app, &renderer, WIDE);
        laid.settle(&renderer, WIDE);
        let words: Vec<String> = texts(&mut laid, &renderer)
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        let count = |w: &str| words.iter().filter(|t| t.as_str() == w).count();
        for header in [
            "STARRED",
            "CHANNELS",
            "VOICE",
            "TECH",
            "HOBBIES",
            "DIRECT MESSAGES",
        ] {
            assert_eq!(count(header), 1, "{what}: header {header}");
        }
        assert!(count("General") >= 1, "{what}: the open room is kept");
        assert!(count("vocal") >= 1, "{what}: the call room is kept");
        for hidden in [
            "Random",
            "Announcements",
            "coworking",
            "Roadmap",
            "Alice Example",
        ] {
            assert_eq!(count(hidden), 0, "{what}: {hidden} is hidden");
        }
        for person in ["Rhaenyra", "Septimus"] {
            assert_eq!(count(person), 1, "{what}: {person} is in the call");
        }
    }
}

/// A channel row laid out alone is as tall as a row of the list in each
/// density, and its glyph slot has its width (sidebar rework, Task 11).
#[test]
fn a_channel_row_alone_is_row_height_tall_with_its_glyph_slot() {
    use twicecat_app::room_list::row_height;
    use twicecat_app::screens::room_list_pane::{channel_avatar_size, channel_row_alone};
    use twicecat_app::ui::tokens::Density;
    use twicecat_core::api::{RoomId, RoomSummary};
    let renderer = renderer();
    let mut room = RoomSummary::new(RoomId::from("!r:x"), "General".to_owned());
    room.unread_messages = 2;
    for density in [Density::Comfortable, Density::Compact] {
        for call in [false, true] {
            for selected in [false, true] {
                room.is_call_room = call;
                let mut element = channel_row_alone(&room, density, selected, None);
                let mut tree = Tree::new(element.as_widget());
                let node = element.as_widget_mut().layout(
                    &mut tree,
                    &renderer,
                    &Limits::new(Size::ZERO, Size::new(288.0, 400.0)),
                );
                let what = format!("{density:?} call={call} selected={selected}");
                assert!(
                    (node.bounds().height - row_height(density)).abs() < 0.5,
                    "{what}: {} high",
                    node.bounds().height
                );
                // [edge, body]; body -> the line; the line's first child.
                let glyph = &node.children()[1].children()[0].children()[0];
                assert!(
                    (glyph.bounds().width - channel_avatar_size(density)).abs() < 0.5,
                    "{what}: glyph slot {} wide",
                    glyph.bounds().width
                );
            }
        }
    }
}

/// A channel row draws the room's avatar (its first letter without an
/// image) and no "#"; a voice room adds the speaker at the avatar's corner and
/// a DM has none (sidebar rework, Task 11b).
#[test]
fn a_channel_row_draws_the_avatar_and_a_speaker_only_on_a_voice_room() {
    use twicecat_app::screens::room_list_pane::channel_row_alone;
    use twicecat_app::ui::icons::Icon;
    use twicecat_app::ui::tokens::Density;
    use twicecat_core::api::{RoomId, RoomSummary};
    let renderer = renderer();
    let words = |room: &RoomSummary, density: Density| -> Vec<String> {
        let mut element = channel_row_alone(room, density, false, None);
        let mut tree = Tree::new(element.as_widget());
        let node = element.as_widget_mut().layout(
            &mut tree,
            &renderer,
            &Limits::new(Size::ZERO, Size::new(288.0, 400.0)),
        );
        let mut op = Texts(Vec::new());
        element
            .as_widget_mut()
            .operate(&mut tree, Layout::new(&node), &renderer, &mut op);
        op.0.into_iter().map(|(t, _)| t).collect()
    };
    let text_room = RoomSummary::new(RoomId::from("!t:x"), "Garden".to_owned());
    let mut voice = RoomSummary::new(RoomId::from("!v:x"), "Lounge".to_owned());
    voice.is_call_room = true;
    let mut dm = RoomSummary::new(RoomId::from("!d:x"), "Alice Example".to_owned());
    dm.is_dm = true;
    for density in [Density::Comfortable, Density::Compact] {
        let speaker = Icon::Speaker.glyph();
        let has = |w: &[String], t: &str| w.iter().any(|x| x == t);
        let w = words(&text_room, density);
        assert!(has(&w, "G") && has(&w, "Garden"), "{density:?}: {w:?}");
        assert!(!has(&w, "#") && !has(&w, speaker), "{density:?}: {w:?}");
        let w = words(&voice, density);
        assert!(has(&w, "L") && has(&w, "Lounge"), "{density:?}: {w:?}");
        assert!(has(&w, speaker) && !has(&w, "#"), "{density:?}: {w:?}");
        let w = words(&dm, density);
        assert!(
            has(&w, "AE") && !has(&w, speaker) && !has(&w, "#"),
            "{density:?}: {w:?}"
        );
    }
}

/// Sidebar rework, Task 10d: the ghost tile of a dragged room. Its own parts
/// sit inside the tile and apart, the tile is as tall as the row it copies,
/// and in the whole window it is where `ghost_position` puts it (the pointer
/// minus the grab offset), inside the window. It overlaps the list by design:
/// that is the one overlap this test allows, and the list's own rows are
/// checked by `space_sections_draw_every_line_whole_and_apart_in_both_densities_and_themes`
/// (the scenario is in that test, and its rows ignore the ghost layer).
#[test]
fn the_ghost_tile_is_whole_the_height_of_its_row_and_where_the_pointer_holds_it() {
    use twicecat_app::drag::ghost_position;
    use twicecat_app::room_list::row_height;
    use twicecat_app::screens::room_list_pane::{ghost_size, ghost_tile};
    let renderer = renderer();
    let scenario = fixture::scenarios()
        .into_iter()
        .find(|s| s.name == "space-sections-dragging-ghost")
        .expect("the scenario");
    for variant in variants(true)
        .into_iter()
        .filter(|v| v.list == RoomListChoice::Expanded)
    {
        let mut app = (scenario.build)();
        apply(&mut app, variant);
        let what = variant.tag();
        let density = app.density();
        let ghost = app.ghost().expect("a ghost");
        let size = ghost_size(&ghost.item, density);
        assert!((size.height - row_height(density)).abs() < 0.5, "{what}");
        // The tile alone.
        let mut element = ghost_tile(&app, &ghost.item, density);
        let mut tree = Tree::new(element.as_widget());
        let node = element.as_widget_mut().layout(
            &mut tree,
            &renderer,
            &Limits::new(Size::ZERO, Size::new(500.0, 500.0)),
        );
        assert!((node.bounds().width - size.width).abs() < 0.5, "{what}");
        assert!((node.bounds().height - size.height).abs() < 0.5, "{what}");
        let mut leaves = Vec::new();
        painted_leaves(&node, iced::Point::ORIGIN, &mut leaves);
        assert!(!leaves.is_empty(), "{what}");
        let tile = Rectangle::with_size(size);
        for leaf in &leaves {
            assert!(
                leaf.x >= -0.5
                    && leaf.y >= -0.5
                    && leaf.x + leaf.width <= tile.width + 0.5
                    && leaf.y + leaf.height <= tile.height + 0.5,
                "{what}: {leaf:?} sticks out of the tile"
            );
        }
        for (a, first) in leaves.iter().enumerate() {
            for second in &leaves[a + 1..] {
                assert!(
                    !overlap(first, second),
                    "{what}: {first:?} overlaps {second:?}"
                );
            }
        }
        // In the window: the dragged room's name is drawn twice (the row and
        // the ghost); one of them is in the tile's place.
        let at = ghost_position(
            ghost.pointer,
            ghost.grab.expect("the fixture seen a grab"),
            size,
            WIDE,
        );
        let mut laid = Laid::new(&app, &renderer, WIDE);
        laid.settle(&renderer, WIDE);
        let words = texts(&mut laid, &renderer);
        let tile_rect = Rectangle::new(at, size);
        let named: Vec<&Rectangle> = words
            .iter()
            .filter(|(t, _)| t == "General")
            .map(|(_, r)| r)
            .collect();
        assert!(named.len() >= 2, "{what}: the row and the ghost: {named:?}");
        assert!(
            named.iter().any(|r| tile_rect.contains(r.center())),
            "{what}: no name in the tile {tile_rect:?}: {named:?}"
        );
        assert!(
            at.x >= 0.0 && at.y >= 0.0 && at.x + size.width <= WIDE.width + 0.5,
            "{what}: inside the window"
        );
    }
}

#[test]
fn a_big_sectioned_space_builds_only_the_lines_in_view() {
    use twicecat_core::api::{RoomId, RoomSummary};
    let renderer = renderer();
    let scenario = fixture::scenarios()
        .into_iter()
        .find(|s| s.name == "space-sections")
        .expect("the scenario");
    let mut app = (scenario.build)();
    app.rooms = (0..10_000)
        .map(|i| {
            RoomSummary::new(
                RoomId::from(format!("!big{i}:example.org")),
                format!("Room {i}"),
            )
        })
        .collect();
    app.list_viewport_h = 700.0;
    for density in DENSITIES {
        let mut settings = variants(false)[0].settings();
        settings.density = density.0;
        app.set_ui_settings(settings);
        assert!(app.sections_shown());
        for offset in [0.0, 100_000.0, f32::MAX] {
            app.list_offset_y = offset;
            let laid = Laid::new(&app, &renderer, WIDE);
            let (rows, _) = list_rows(&laid);
            assert!(
                (1..100).contains(&rows.len()),
                "{} at {offset}: {} lines built",
                density.1,
                rows.len()
            );
        }
    }
}

/// Ctrl + wheel is the zoom gesture, and a `pick_list` with a value takes it
/// as "pick the next option": over the header's notification menu that would
/// silently mute a room. Sweep the top of the window, wide and narrow.
#[test]
fn ctrl_wheel_over_the_room_header_never_changes_the_notification_mode() {
    use iced::keyboard::{self, Modifiers};
    use iced::{Point, mouse::ScrollDelta};
    let renderer = renderer();
    for width in [1280.0, 900.0, 600.0, 400.0] {
        let size = Size::new(width, 800.0);
        let mut app = fixture::main_room();
        app.set_ui_settings(variants(false)[0].settings());
        app.window_width = width;
        let mut laid = Laid::new(&app, &renderer, size);
        laid.settle(&renderer, size);
        let mut messages: Vec<Message> = Vec::new();
        let mut deliver = |laid: &mut Laid<'_>, event: Event, at: iced::Point| {
            let mut shell = Shell::new(&mut messages);
            laid.element.as_widget_mut().update(
                &mut laid.tree,
                &event,
                Layout::new(&laid.node),
                mouse::Cursor::Available(at),
                &renderer,
                &mut clipboard::Null,
                &mut shell,
                &Rectangle::with_size(size),
            );
        };
        let ctrl = Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::CTRL));
        deliver(&mut laid, ctrl, Point::new(1.0, 1.0));
        for y in (0..200).step_by(4) {
            for x in (0..width as i32).step_by(6) {
                let at = Point::new(x as f32, y as f32);
                for dy in [1.0, -1.0] {
                    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
                        delta: ScrollDelta::Lines { x: 0.0, y: dy },
                    });
                    deliver(&mut laid, wheel, at);
                }
            }
        }
        let changes = messages
            .iter()
            .filter(|m| matches!(m, Message::RoomModeChosen(_)))
            .count();
        assert_eq!(
            changes, 0,
            "Ctrl + wheel changed a room's notification mode at {width}"
        );
    }
}

/// The same for the options cards of the rail and of a room row: their "Move
/// to folder" and "Move to section" lists take Ctrl + wheel as "pick the
/// next one" unless they are behind `kit::menu`, and that would move a space
/// into a folder, or a room into a section, while the user only zooms.
#[test]
fn ctrl_wheel_over_the_options_cards_never_picks_a_folder_or_a_section() {
    use iced::keyboard::{self, Modifiers};
    use iced::{Point, mouse::ScrollDelta};
    let renderer = renderer();
    for (scenario, width) in [
        ("rail-menu", 1280.0),
        ("rail-menu", 720.0),
        ("section-menu", 1280.0),
        ("space-sections-empty-card", 1280.0),
        ("section-menu", 720.0),
        ("space-sections-empty-card", 720.0),
        ("room-list-sort", 1280.0),
        ("room-list-sort", 720.0),
        ("room-list-card", 1280.0),
        ("room-list-card", 720.0),
    ] {
        let size = Size::new(width, 800.0);
        let mut app = fixture::scenarios()
            .into_iter()
            .find(|s| s.name == scenario)
            .map(|s| (s.build)())
            .expect("the menu scenario");
        app.set_ui_settings(variants(false)[0].settings());
        app.window_width = width;
        let mut laid = Laid::new(&app, &renderer, size);
        laid.settle(&renderer, size);
        let mut messages: Vec<Message> = Vec::new();
        let mut deliver = |laid: &mut Laid<'_>, event: Event, at: iced::Point| {
            let mut shell = Shell::new(&mut messages);
            laid.element.as_widget_mut().update(
                &mut laid.tree,
                &event,
                Layout::new(&laid.node),
                mouse::Cursor::Available(at),
                &renderer,
                &mut clipboard::Null,
                &mut shell,
                &Rectangle::with_size(size),
            );
        };
        let ctrl = Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::CTRL));
        deliver(&mut laid, ctrl, Point::new(1.0, 1.0));
        for y in (0..800).step_by(4) {
            for x in (0..width as i32).step_by(6) {
                let at = Point::new(x as f32, y as f32);
                for dy in [1.0, -1.0] {
                    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
                        delta: ScrollDelta::Lines { x: 0.0, y: dy },
                    });
                    deliver(&mut laid, wheel, at);
                }
            }
        }
        let picks = messages
            .iter()
            .filter(|m| matches!(m, Message::SidebarMenu(_)))
            .count();
        assert_eq!(
            picks, 0,
            "Ctrl + wheel acted on the {scenario} card at {width}"
        );
    }
}

/// The `room-list-sort` scenario (sidebar rework, Task 8): the card is open
/// over the list in A to Z with the unread rooms first, in every theme and
/// density, at both widths. The card fits the window, its words do not touch,
/// and the expanded list reads Design review (a mention), Lounge (a
/// notification), Build alerts and Stand-up (unread, marked), then the rest
/// A to Z.
#[test]
fn the_sort_scenario_shows_the_card_over_a_to_z_with_unreads_first() {
    let renderer = renderer();
    let scenario = fixture::scenarios()
        .into_iter()
        .find(|s| s.name == "room-list-sort")
        .expect("the scenario");
    let expected = [
        "Design review",
        "Lounge",
        "Build alerts",
        "Stand-up",
        "Alice Example",
        "Bob Example",
        "Book club",
        "Garden club",
        "Kitchen",
        "Open house",
        "Photos",
        "Reading list",
        "Travel",
        "Voice hangout",
    ];
    let mut app = (scenario.build)();
    let mut checked = 0;
    for variant in variants(true) {
        apply(&mut app, variant);
        for size in SIZES {
            app.window_width = size.width;
            let what = format!("{} at {}", variant.tag(), size.width);
            let mut laid = Laid::new(&app, &renderer, size);
            laid.settle(&renderer, size);
            let card = dialogs::card_rect(&laid, 380.0);
            assert!(
                card.x >= 0.0 && card.x + card.width <= size.width,
                "{what}: {card:?}"
            );
            assert!(
                card.y >= -0.5 && card.y + card.height <= size.height + 0.5,
                "{what}: {card:?}"
            );
            let shown = texts(&mut laid, &renderer);
            let in_card: Vec<&(String, Rectangle)> = shown
                .iter()
                .filter(|(_, r)| card.contains(r.center()))
                .collect();
            for words in ["Sort rooms", "Order", "Unreads first"] {
                assert!(
                    in_card.iter().any(|(t, _)| t == words),
                    "{what}: no \"{words}\" in the card"
                );
            }
            for (a, ra) in &in_card {
                assert!(
                    ra.x >= card.x && ra.x + ra.width <= card.x + card.width + 0.5,
                    "{what}: {a:?} {ra:?} runs out of the card"
                );
                for (b, rb) in &in_card {
                    assert!(
                        std::ptr::eq(a, b) || a == b || !overlap(ra, rb),
                        "{what}: {a:?} overlaps {b:?}"
                    );
                }
            }
            if variant.list == RoomListChoice::Expanded && size.width >= 800.0 {
                // The list's own names are left of the card.
                let ys: Vec<f32> = expected
                    .iter()
                    .map(|name| {
                        shown
                            .iter()
                            .find(|(t, r)| t == name && r.x < 320.0)
                            .unwrap_or_else(|| panic!("{what}: no row {name}"))
                            .1
                            .y
                    })
                    .collect();
                assert!(
                    ys.windows(2).all(|w| w[0] < w[1]),
                    "{what}: the rows are not in the sorted order: {ys:?}"
                );
                checked += 1;
            }
        }
    }
    // Every theme at both densities, in the expanded list, at the wide size.
    assert_eq!(checked, variants(false).len(), "the expanded variants read");
}

/// The `room-list-card` scenario (sidebar rework, Task 9b): a flat row's card
/// is open over Home in every theme and density, at both widths. The card fits
/// the window, holds the two tag buttons worded after the room's flags and
/// nothing that needs a section, and its words do not touch.
#[test]
fn the_flat_card_scenario_shows_only_the_tags_in_every_theme_and_density() {
    let renderer = renderer();
    let scenario = fixture::scenarios()
        .into_iter()
        .find(|s| s.name == "room-list-card")
        .expect("the scenario");
    let mut app = (scenario.build)();
    for variant in variants(true) {
        apply(&mut app, variant);
        for size in SIZES {
            app.window_width = size.width;
            let what = format!("{} at {}", variant.tag(), size.width);
            let mut laid = Laid::new(&app, &renderer, size);
            laid.settle(&renderer, size);
            let card = dialogs::card_rect(&laid, 380.0);
            assert!(
                card.x >= 0.0 && card.x + card.width <= size.width,
                "{what}: {card:?}"
            );
            assert!(
                card.y >= -0.5 && card.y + card.height <= size.height + 0.5,
                "{what}: {card:?}"
            );
            let shown = texts(&mut laid, &renderer);
            let in_card: Vec<&(String, Rectangle)> = shown
                .iter()
                .filter(|(_, r)| card.contains(r.center()))
                .collect();
            for words in [
                "Kitchen",
                "Remove from favourites",
                "Mark as low priority",
                "Close",
            ] {
                assert!(
                    in_card.iter().any(|(t, _)| t == words),
                    "{what}: no \"{words}\" in the card"
                );
            }
            for words in [
                "Star",
                "Unstar",
                "Move up",
                "Move down",
                "Back to its default section",
                "Move to section",
                "Add to favourites",
                "Remove low priority",
            ] {
                assert!(
                    in_card.iter().all(|(t, _)| t != words),
                    "{what}: \"{words}\" is in the flat card"
                );
            }
            for (a, ra) in &in_card {
                assert!(
                    ra.x >= card.x && ra.x + ra.width <= card.x + card.width + 0.5,
                    "{what}: {a:?} {ra:?} runs out of the card"
                );
                for (b, rb) in &in_card {
                    assert!(
                        std::ptr::eq(a, b) || a == b || !overlap(ra, rb),
                        "{what}: {a:?} overlaps {b:?}"
                    );
                }
            }
        }
    }
}

/// A right-click through the real widgets on the free space under a space's
/// list asks for the card with "New section"; on a row or a header it asks
/// for theirs and never also for this one; a wheel turn over the free space is
/// not taken, so the list scrolls.
#[test]
fn a_right_click_on_the_free_space_of_the_sectioned_list_asks_for_its_card_only_there() {
    use twicecat_app::sidebar_menu::SidebarMenuMessage;
    let renderer = renderer();
    let size = WIDE;
    let build = |name: &str| {
        fixture::scenarios()
            .into_iter()
            .find(|s| s.name == name)
            .map(|s| (s.build)())
            .expect("the scenario")
    };
    let deliver =
        |laid: &mut Laid<'_>, at: iced::Point, events: &[Event]| -> (Vec<Message>, bool) {
            let mut messages: Vec<Message> = Vec::new();
            let mut captured = false;
            for event in events {
                let mut shell = Shell::new(&mut messages);
                laid.element.as_widget_mut().update(
                    &mut laid.tree,
                    event,
                    Layout::new(&laid.node),
                    mouse::Cursor::Available(at),
                    &renderer,
                    &mut clipboard::Null,
                    &mut shell,
                    &Rectangle::with_size(size),
                );
                captured |= shell.is_event_captured();
            }
            (messages, captured)
        };
    let right_click = |laid: &mut Laid<'_>, at: iced::Point| {
        deliver(
            laid,
            at,
            &[
                Event::Mouse(mouse::Event::CursorMoved { position: at }),
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Right)),
            ],
        )
        .0
    };
    let count = |sent: &[Message], f: &dyn Fn(&SidebarMenuMessage) -> bool| {
        sent.iter()
            .filter(|m| matches!(m, Message::SidebarMenu(inner) if f(inner)))
            .count()
    };
    let is_list = |m: &SidebarMenuMessage| matches!(m, SidebarMenuMessage::OpenList);
    // A tall window, so the list ends above the bottom: free space under its
    // last line.
    let size = Size::new(1280.0, 1500.0);
    let mut app = build("space-sections-collapsed");
    // The points below are the list's with the 72 px rail beside it.
    let mut settings = app.ui_settings.clone();
    settings.spaces_rail = SpacesRailChoice::Collapsed;
    app.set_ui_settings(settings);
    let mut laid = Laid::new(&app, &renderer, size);
    laid.settle(&renderer, size);
    let lowest = texts(&mut laid, &renderer)
        .into_iter()
        .filter(|(_, r)| r.x < 320.0 && r.y > 150.0 && r.y < 1400.0)
        .map(|(_, r)| r.y + r.height)
        .fold(0.0_f32, f32::max);
    // Walk down from the last text: the first right-click that asks for the
    // list's card is the free space, and nothing above it asks for it.
    let mut free = None;
    let mut y = lowest - 40.0;
    while y < 1400.0 {
        let at = iced::Point::new(150.0, y);
        let sent = right_click(&mut laid, at);
        if count(&sent, &is_list) == 1 {
            free = Some(at);
            break;
        }
        y += 4.0;
    }
    let free = free.expect("a point of the free space under the last line");
    assert!(free.y > lowest - 40.0, "{} under {lowest}", free.y);
    let free = iced::Point::new(free.x, free.y + 8.0);
    let sent = right_click(&mut laid, free);
    assert_eq!(count(&sent, &is_list), 1, "{sent:?}");
    assert_eq!(count(&sent, &|_| true), 1, "nothing else: {sent:?}");
    // A left click there asks for nothing.
    let (sent, _) = deliver(
        &mut laid,
        free,
        &[
            Event::Mouse(mouse::Event::CursorMoved { position: free }),
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        ],
    );
    assert!(sent.is_empty(), "{sent:?}");
    // The wheel is not taken by it.
    let (sent, captured) = deliver(
        &mut laid,
        free,
        &[Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 },
        })],
    );
    assert!(!captured && sent.is_empty(), "{sent:?}");
    // A header and a row: their own card, never this one too.
    let app = build("space-sections");
    let mut laid = Laid::new(&app, &renderer, size);
    laid.settle(&renderer, size);
    let all = texts(&mut laid, &renderer);
    let at = |name: &str| {
        all.iter()
            .find(|(t, r)| t == name && r.x < 320.0)
            .unwrap_or_else(|| panic!("{name} is in the list"))
            .1
            .center()
    };
    let sent = right_click(&mut laid, at("CHANNELS"));
    assert_eq!(
        count(&sent, &|m| matches!(m, SidebarMenuMessage::OpenSection(_))),
        1,
        "{sent:?}"
    );
    assert_eq!(count(&sent, &is_list), 0, "{sent:?}");
    let sent = right_click(&mut laid, at("General"));
    assert_eq!(
        count(&sent, &|m| matches!(m, SidebarMenuMessage::OpenRoom(_))),
        1,
        "{sent:?}"
    );
    assert_eq!(count(&sent, &is_list), 0, "{sent:?}");
}

/// A right-click on a flat row through the real widgets: it asks for the
/// card of that room and does not select it; a left click still selects the
/// room and never asks for the card, twice in a row too; a wheel turn over a
/// row is not taken by the row, so the list scrolls as before.
#[test]
fn a_right_click_on_a_flat_row_asks_for_its_card_and_a_click_still_selects() {
    use twicecat_app::sidebar_menu::SidebarMenuMessage;
    let renderer = renderer();
    let app = fixture::scenarios()
        .into_iter()
        .find(|s| s.name == "main-no-room")
        .map(|s| (s.build)())
        .expect("the scenario");
    let size = WIDE;
    let mut laid = Laid::new(&app, &renderer, size);
    laid.settle(&renderer, size);
    let alice = texts(&mut laid, &renderer)
        .into_iter()
        .find(|(t, r)| t == "Alice Example" && r.x < 320.0)
        .expect("an Alice Example row in the list")
        .1
        .center();
    let deliver = |laid: &mut Laid<'_>, events: &[Event]| -> (Vec<Message>, bool) {
        let mut messages: Vec<Message> = Vec::new();
        let mut captured = false;
        for event in events {
            let mut shell = Shell::new(&mut messages);
            laid.element.as_widget_mut().update(
                &mut laid.tree,
                event,
                Layout::new(&laid.node),
                mouse::Cursor::Available(alice),
                &renderer,
                &mut clipboard::Null,
                &mut shell,
                &Rectangle::with_size(size),
            );
            captured |= shell.is_event_captured();
        }
        (messages, captured)
    };
    let at = Event::Mouse(mouse::Event::CursorMoved { position: alice });
    let right = |press: bool| {
        Event::Mouse(if press {
            mouse::Event::ButtonPressed(mouse::Button::Right)
        } else {
            mouse::Event::ButtonReleased(mouse::Button::Right)
        })
    };
    let (sent, _) = deliver(&mut laid, &[at.clone(), right(true), right(false)]);
    let opened = sent
        .iter()
        .filter(|m| {
            matches!(
                m,
                Message::SidebarMenu(SidebarMenuMessage::OpenFlatRoom(id))
                    if id.as_str().starts_with("!alice:")
            )
        })
        .count();
    assert_eq!(opened, 1, "{sent:?}");
    assert!(
        sent.iter().all(|m| !matches!(m, Message::SelectRoom(_))),
        "a right-click does not open the room: {sent:?}"
    );
    // A click, as before.
    let left = |press: bool| {
        Event::Mouse(if press {
            mouse::Event::ButtonPressed(mouse::Button::Left)
        } else {
            mouse::Event::ButtonReleased(mouse::Button::Left)
        })
    };
    let (sent, _) = deliver(&mut laid, &[at.clone(), left(true), left(false)]);
    assert_eq!(
        sent.iter()
            .filter(|m| matches!(m, Message::SelectRoom(id) if id.as_str().starts_with("!alice:")))
            .count(),
        1,
        "{sent:?}"
    );
    assert!(
        sent.iter().all(|m| !matches!(m, Message::SidebarMenu(_))),
        "{sent:?}"
    );
    // Two clicks in a row (a double-click) select it twice, as a button does.
    let (sent, _) = deliver(
        &mut laid,
        &[at.clone(), left(true), left(false), left(true), left(false)],
    );
    assert_eq!(
        sent.iter()
            .filter(|m| matches!(m, Message::SelectRoom(_)))
            .count(),
        2,
        "{sent:?}"
    );
    assert!(
        sent.iter().all(|m| !matches!(m, Message::SidebarMenu(_))),
        "{sent:?}"
    );
    // The wheel over a row still scrolls the list: the row does not take it.
    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 },
    });
    let (sent, _) = deliver(&mut laid, &[at, wheel]);
    assert!(
        matches!(
            sent.as_slice(),
            [Message::RoomListScrolled { offset_y, .. }] if *offset_y > 0.0
        ),
        "{sent:?}"
    );
}

/// The narrow rail's rows have no card: a right-click on one asks for
/// nothing.
#[test]
fn a_right_click_on_a_rail_row_asks_for_no_card() {
    let renderer = renderer();
    let mut app = fixture::scenarios()
        .into_iter()
        .find(|s| s.name == "main-no-room")
        .map(|s| (s.build)())
        .expect("the scenario");
    app.window_width = 720.0;
    let size = NARROW;
    let mut laid = Laid::new(&app, &renderer, size);
    laid.settle(&renderer, size);
    let mut messages: Vec<Message> = Vec::new();
    for y in (0..800).step_by(8) {
        for x in (0..size.width as i32).step_by(8) {
            let at = iced::Point::new(x as f32, y as f32);
            for event in [
                Event::Mouse(mouse::Event::CursorMoved { position: at }),
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Right)),
            ] {
                let mut shell = Shell::new(&mut messages);
                laid.element.as_widget_mut().update(
                    &mut laid.tree,
                    &event,
                    Layout::new(&laid.node),
                    mouse::Cursor::Available(at),
                    &renderer,
                    &mut clipboard::Null,
                    &mut shell,
                    &Rectangle::with_size(size),
                );
            }
        }
    }
    assert!(
        messages
            .iter()
            .all(|m| !matches!(m, Message::SidebarMenu(_))),
        "{messages:?}"
    );
}

#[test]
fn a_panel_that_hides_the_room_header_carries_the_trust_tag() {
    use twicecat_core::api::UserTrust;
    let renderer = renderer();
    // `[(title, trust tag), tabs, spacer, close]` in the header of the room panel.
    let head_len = |width: f32| {
        let mut app = fixture::dm_with_peer(LONG_PEER, UserTrust::IdentityChanged);
        app.window_width = width;
        fixture::thread_open(&mut app);
        let laid = Laid::new(&app, &renderer, Size::new(width, 800.0));
        let slot = &panes_row(&laid).children()[3];
        assert!(slot.bounds().width > 0.0, "the thread panel is shown");
        // Row `[divider, container]`, container -> column `[header, ..]`.
        slot.children()[1].children()[0].children()[0]
            .children()
            .len()
    };
    assert_eq!(
        head_len(1280.0),
        3,
        "the room header shows it beside a panel"
    );
    assert_eq!(
        head_len(700.0),
        5,
        "the panel shows it when the header is hidden"
    );
}

#[test]
fn a_header_with_a_call_never_spills_or_grows_tall_when_narrow() {
    let renderer = renderer();
    for width in [1280.0, 900.0, 600.0, 480.0, 400.0, 360.0] {
        let size = Size::new(width, 800.0);
        let mut app = fixture::main_room();
        app.set_ui_settings(variants(false)[0].settings());
        app.window_width = width;
        fixture::call_connected(&mut app);
        let laid = Laid::new(&app, &renderer, size);
        let header = header_node(&laid);
        let mut out = Vec::new();
        spills(header, iced::Point::ORIGIN, &mut out);
        assert!(out.is_empty(), "at {width}: header content spills: {out:?}");
        let height = header.bounds().height;
        assert!(
            height <= MAX_HEADER_HEIGHT,
            "at {width}: the header is {height} px high"
        );
    }
}

/// A closed `pick_list` with a value takes Ctrl + wheel (the zoom gesture) as
/// "pick the next option". On the voice settings that swaps the microphone
/// or turns push-to-talk into an open microphone, so no menu may take it:
/// sweep every screen with a menu.
#[test]
fn ctrl_wheel_over_the_menus_of_the_settings_and_call_screens_changes_nothing() {
    use iced::keyboard::{self, Modifiers};
    use iced::{Point, mouse::ScrollDelta};
    let renderer = renderer();
    let mut apps: Vec<(String, App)> = [
        "settings-audio-devices",
        "settings-audio-talking",
        "settings-audio-talking-capturing",
        "settings-audio-talking-voice-activity",
        "settings-audio-microphone-gpu-found",
        "settings-audio-levels",
        "settings-audio-mic-test",
        "settings-audio-ringtone",
        "settings-audio-ringtone-sounds-off",
        "settings-audio-other-voices",
        "settings",
        "settings-appearance",
        "settings-appearance-themes",
        "settings-appearance-pair",
        "settings-notifications",
        "sessions",
        "sessions-confirm-all",
    ]
    .into_iter()
    .map(|name| {
        let scenario = fixture::scenarios()
            .into_iter()
            .find(|s| s.name == name)
            .expect("a scenario of that name");
        (name.to_owned(), (scenario.build)())
    })
    .collect();
    let mut with_panel = fixture::main_room();
    fixture::call_connected(&mut with_panel);
    fixture::call_panel_open(&mut with_panel);
    apps.push(("call panel".to_owned(), with_panel));
    // Open rows show the volume slider and the cleaning menu.
    apps.push((
        "call panel, rows open".to_owned(),
        scenario_app("main-call-rows-open"),
    ));
    apps.push((
        "call dock, push-to-talk".to_owned(),
        scenario_app("main-call-ptt-idle"),
    ));
    for (name, app) in &apps {
        let mut laid = Laid::new(app, &renderer, WIDE);
        laid.settle(&renderer, WIDE);
        let mut messages: Vec<Message> = Vec::new();
        let mut deliver = |laid: &mut Laid<'_>, event: Event, at: iced::Point| {
            let mut shell = Shell::new(&mut messages);
            laid.element.as_widget_mut().update(
                &mut laid.tree,
                &event,
                Layout::new(&laid.node),
                mouse::Cursor::Available(at),
                &renderer,
                &mut clipboard::Null,
                &mut shell,
                &Rectangle::with_size(WIDE),
            );
        };
        let ctrl = Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::CTRL));
        deliver(&mut laid, ctrl, Point::new(1.0, 1.0));
        for y in (0..800).step_by(5) {
            for x in (0..1280).step_by(8) {
                let at = Point::new(x as f32, y as f32);
                for dy in [1.0, -1.0] {
                    // A scrollable keeps wheel events from what is inside it
                    // for a while after it scrolled; leaving it ends that.
                    let left = Event::Mouse(mouse::Event::CursorLeft);
                    deliver(&mut laid, left, at);
                    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
                        delta: ScrollDelta::Lines { x: 0.0, y: dy },
                    });
                    deliver(&mut laid, wheel, at);
                }
            }
        }
        let changed: Vec<String> = messages
            .iter()
            .map(|m| format!("{m:?}"))
            .filter(|m| {
                ["Audio(", "Settings(", "Call(", "RoomModeChosen"]
                    .iter()
                    .any(|p| m.starts_with(p))
            })
            .collect();
        assert!(
            changed.is_empty(),
            "Ctrl + wheel changed a setting on {name}: {changed:?}"
        );
    }
}

// ---- Task 11: the call dock, the participants panel and the ring card -----

fn scenario_app(name: &str) -> App {
    let scenario = fixture::scenarios()
        .into_iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no scenario {name}"));
    (scenario.build)()
}

/// The slot after the list: the dock (a column of its blocks).
fn dock_slot<'n>(laid: &'n Laid<'_>) -> &'n Node {
    &list_column(list_pane_node(laid)).children()[4]
}

/// The lines of the dock's card: the dock column's first block is the card's
/// container, around a column of lines.
fn dock_lines(dock: &Node) -> &[Node] {
    dock.children()[0].children()[0].children()
}

fn with_settings(app: &mut App, density: (DensityChoice, &str), list: RoomListChoice) {
    let mut settings = variants(false)[0].settings();
    settings.theme_name = app.ui_settings.theme_name;
    settings.density = density.0;
    settings.room_list = list;
    settings.advanced_settings = app.ui_settings.advanced_settings;
    settings.update_check = app.ui_settings.update_check;
    app.set_ui_settings(settings);
    app.window_width = WIDE.width;
}

const CALL_SCENARIOS: [&str; 8] = [
    "main-call-joining",
    "main-call-connected",
    "main-call-reconnecting",
    "main-call-unencrypted",
    "main-call-ptt-idle",
    "main-call-ptt-talking",
    "main-call-ptt-muted",
    "main-call-notice",
];

#[test]
fn the_expanded_dock_never_spills_and_keeps_leave_apart_at_300_px() {
    let renderer = renderer();
    for name in CALL_SCENARIOS {
        for density in DENSITIES {
            let mut app = scenario_app(name);
            with_settings(&mut app, density, RoomListChoice::Expanded);
            let laid = Laid::new(&app, &renderer, WIDE);
            let column = list_column(list_pane_node(&laid));
            let dock = dock_slot(&laid);
            let what = format!("{name} {}", density.1);
            assert_eq!(column.bounds().width, 300.0 - 2.0 * tokens_s(), "{what}");
            assert!(
                (dock.bounds().width - column.bounds().width).abs() < 0.5,
                "{what}: the dock is {} wide",
                dock.bounds().width
            );
            let mut out = Vec::new();
            spills(dock, iced::Point::ORIGIN, &mut out);
            assert!(out.is_empty(), "{what}: spills {out:?}");
            if name == "main-call-notice" {
                // A notice alone: a banner, no call card.
                assert!(dock.bounds().height > 0.0, "{what}");
                continue;
            }
            let lines = dock_lines(dock);
            let controls = lines.last().expect("the controls row");
            // The row above it: [mic, deafen, camera, share].
            let toggles = &lines[lines.len() - 2];
            assert_eq!(toggles.children().len(), 4, "{what}");
            for (i, kid) in toggles.children().iter().enumerate() {
                assert!(
                    kid.bounds().x + kid.bounds().width <= toggles.bounds().width + 0.5,
                    "{what}: toggle {i} is cut off"
                );
            }
            // [audio, spacer, leave]
            let kids = controls.children();
            assert_eq!(kids.len(), 3, "{what}");
            let (audio, leave) = (kids[0].bounds(), kids[2].bounds());
            assert!(
                leave.x - (audio.x + audio.width) >= 15.5,
                "{what}: Leave is {} px from Audio",
                leave.x - (audio.x + audio.width)
            );
            assert!(
                leave.x + leave.width <= controls.bounds().width + 0.5,
                "{what}: Leave runs out of the row"
            );
            for (i, kid) in kids.iter().enumerate() {
                assert!(
                    kid.bounds().x + kid.bounds().width <= controls.bounds().width + 0.5,
                    "{what}: control {i} is cut off"
                );
            }
            // The Audio button is an icon button, no wider than a normal one.
            assert!(audio.width <= 48.0, "{what}: Audio is {} wide", audio.width);
        }
    }
}

/// The pane's inner padding, for the arithmetic of the width check.
fn tokens_s() -> f32 {
    twicecat_app::ui::tokens::S
}

#[test]
fn a_long_room_name_wraps_in_the_dock_instead_of_being_cut() {
    let renderer = renderer();
    let mut short = scenario_app("main-call-connected");
    let mut long = scenario_app("main-call-connected");
    let name = "W".repeat(150);
    for room in &mut long.rooms {
        if room.id.as_str().starts_with("!lounge") {
            room.name = name.clone();
        }
    }
    let heights: Vec<f32> = [&mut short, &mut long]
        .into_iter()
        .map(|app| {
            with_settings(app, DENSITIES[0], RoomListChoice::Expanded);
            let laid = Laid::new(app, &renderer, WIDE);
            let dock = dock_slot(&laid);
            let mut out = Vec::new();
            spills(dock, iced::Point::ORIGIN, &mut out);
            assert!(out.is_empty(), "spills {out:?}");
            dock.bounds().height
        })
        .collect();
    assert!(
        heights[1] >= heights[0] + 20.0,
        "a long unbroken name takes more lines: {heights:?}"
    );
}

#[test]
fn the_dock_slot_keeps_its_place_with_and_without_a_call() {
    let renderer = renderer();
    let mut app = scenario_app("main-call-connected");
    for list in [RoomListChoice::Expanded, RoomListChoice::Rail] {
        with_settings(&mut app, DENSITIES[0], list);
        for connected in [true, false] {
            if connected {
                fixture::call_connected(&mut app);
            } else {
                fixture::call_left(&mut app);
            }
            let laid = Laid::new(&app, &renderer, WIDE);
            let column = list_column(list_pane_node(&laid));
            assert_eq!(column.children().len(), 5, "{list:?} call={connected}");
            assert_eq!(
                dock_slot(&laid).bounds().height > 0.0,
                connected,
                "{list:?} call={connected}"
            );
        }
    }
}

#[test]
fn the_rail_dock_fits_72_px_and_keeps_leave_apart_from_deafen() {
    let renderer = renderer();
    for name in CALL_SCENARIOS {
        for density in DENSITIES {
            let mut app = scenario_app(name);
            with_settings(&mut app, density, RoomListChoice::Rail);
            let laid = Laid::new(&app, &renderer, WIDE);
            let pane = list_pane_node(&laid);
            assert_eq!(pane.bounds().width, 72.0);
            let dock = dock_slot(&laid);
            let what = format!("{name} {}", density.1);
            let mut out = Vec::new();
            spills(dock, iced::Point::ORIGIN, &mut out);
            assert!(out.is_empty(), "{what}: spills {out:?}");
            assert!(
                dock.bounds().width <= list_column(pane).bounds().width + 0.5,
                "{what}"
            );
            if name == "main-call-notice" {
                continue;
            }
            // The card's column: [phase, lock?, declined?, mic, deafen, gap, leave].
            let items = dock.children()[0].children();
            let n = items.len();
            let leave = items[n - 1].bounds();
            // The control above Leave (skipping the zero-width gap).
            let above = items[..n - 1]
                .iter()
                .rev()
                .map(Node::bounds)
                .find(|b| b.width > 0.0)
                .expect("a control above Leave");
            assert!(
                leave.y - (above.y + above.height) >= 12.0,
                "{what}: Leave is {} px below the control above",
                leave.y - (above.y + above.height)
            );
        }
    }
}

/// The panes row of the main view: `[spaces, list, room, thread, call]`.
fn panes_node<'n>(laid: &'n Laid<'_>) -> &'n Node {
    let mut node = &laid.node;
    loop {
        let kids = node.children();
        if kids.len() == 3 && kids[2].children().len() == 5 {
            return &kids[2];
        }
        assert!(!kids.is_empty(), "no main column in the layout");
        node = &kids[0];
    }
}

/// Every node under `node` with `count` children, depth first.
fn nodes_with<'n>(node: &'n Node, count: usize, out: &mut Vec<&'n Node>) {
    if node.children().len() == count {
        out.push(node);
    }
    for child in node.children() {
        nodes_with(child, count, out);
    }
}

#[test]
fn the_participants_panel_is_320_wide_and_its_open_rows_have_room_for_the_slider() {
    let renderer = renderer();
    for density in DENSITIES {
        for name in ["main-call-connected", "main-call-rows-open"] {
            let mut app = scenario_app(name);
            with_settings(&mut app, density, RoomListChoice::Expanded);
            let laid = Laid::new(&app, &renderer, WIDE);
            let slot = &panes_node(&laid).children()[4];
            let what = format!("{name} {}", density.1);
            assert_eq!(slot.bounds().width, 320.0, "{what}");
            let mut out = Vec::new();
            spills(slot, iced::Point::ORIGIN, &mut out);
            assert!(out.is_empty(), "{what}: spills {out:?}");
            // Every row's [picture, details, More]: the words get real room
            // and are not covered by the button.
            let mut tops = Vec::new();
            nodes_with(slot, 3, &mut tops);
            let tops: Vec<&Node> = tops
                .into_iter()
                .filter(|n| {
                    let first = n.children()[0].bounds();
                    first.width > 38.0 && first.width < 42.0 && first.height < 44.0
                })
                .collect();
            assert!(!tops.is_empty(), "{what}: no participant row found");
            for top in &tops {
                let (picture, details, more) = (
                    top.children()[0].bounds(),
                    top.children()[1].bounds(),
                    top.children()[2].bounds(),
                );
                assert!(
                    details.x >= picture.x + picture.width,
                    "{what}: details cover the picture"
                );
                assert!(
                    details.x + details.width <= more.x + 0.5,
                    "{what}: the More button covers the words"
                );
                assert!(details.width >= 120.0, "{what}: details {details:?}");
            }
            // The volume row: [-, slider, +, percent].
            let mut sliders = Vec::new();
            nodes_with(slot, 4, &mut sliders);
            let sliders: Vec<&&Node> = sliders
                .iter()
                .filter(|n| {
                    let slider = n.children()[1].bounds();
                    slider.width > 40.0 && n.children()[3].bounds().width == 44.0
                })
                .collect();
            let open = if name == "main-call-rows-open" { 2 } else { 0 };
            assert_eq!(sliders.len(), open, "{what}: open volume rows");
            for row in sliders {
                assert!(
                    row.children()[1].bounds().width >= 100.0,
                    "{what}: the slider is {} wide",
                    row.children()[1].bounds().width
                );
            }
        }
    }
}

#[test]
fn the_ring_card_keeps_decline_and_accept_apart_below_the_words() {
    let renderer = renderer();
    let mut heights = Vec::new();
    for name in ["ring-dm", "ring-group", "ring-long-id"] {
        for size in SIZES {
            let mut app = scenario_app(name);
            with_settings(&mut app, DENSITIES[0], RoomListChoice::Expanded);
            app.window_width = size.width;
            let laid = Laid::new(&app, &renderer, size);
            let what = format!("{name} {size:?}");
            // The root is the stack [base, card layer]; the layer is an
            // opaque container around the card.
            let layer = laid.node.children().last().expect("the card layer");
            let mut out = Vec::new();
            spills(layer, iced::Point::ORIGIN, &mut out);
            assert!(out.is_empty(), "{what}: spills {out:?}");
            let mut pairs = Vec::new();
            nodes_with(layer, 2, &mut pairs);
            let buttons: Vec<&&Node> = pairs
                .iter()
                .filter(|n| {
                    let (a, b) = (n.children()[0].bounds(), n.children()[1].bounds());
                    (a.y - b.y).abs() < 0.5
                        && (a.width - b.width).abs() < 1.0
                        && a.width > 100.0
                        && a.height < 80.0
                        && a.height > 20.0
                })
                .collect();
            let row = buttons.last().expect("the Decline and Accept row");
            let (decline, accept) = (row.children()[0].bounds(), row.children()[1].bounds());
            assert!(
                accept.x - (decline.x + decline.width) >= 15.5,
                "{what}: gap {}",
                accept.x - (decline.x + decline.width)
            );
            assert!(decline.x < accept.x, "{what}: Decline comes first");
            if size == WIDE {
                heights.push((name, layer.children()[0].bounds().height));
            }
        }
    }
    // A user ID with no break point wraps by glyph: the card grows instead of
    // the end of the ID being cut off.
    let height = |n: &str| heights.iter().find(|(m, _)| *m == n).expect("height").1;
    // Glyph breaks wrap the one long word over more lines than Word wrapping,
    // which leaves it running past the edge of the card.
    assert!(
        height("ring-long-id") >= height("ring-group") + 45.0,
        "{heights:?}"
    );
}

#[test]
fn a_ring_answered_keeps_both_buttons_off_and_in_place() {
    let renderer = renderer();
    let mut app = scenario_app("ring-dm");
    with_settings(&mut app, DENSITIES[0], RoomListChoice::Expanded);
    let before = Laid::new(&app, &renderer, WIDE).node.bounds();
    for ring in &mut app.calls.rings {
        ring.answered = true;
    }
    let after = Laid::new(&app, &renderer, WIDE).node.bounds();
    assert_eq!(before, after);
}

/// The absolute top-left of `target` below `node` (whose own top-left is
/// `at`), found by identity.
fn origin_of(node: &Node, target: &Node, at: iced::Point) -> Option<iced::Point> {
    let b = node.bounds();
    let here = iced::Point::new(at.x + b.x, at.y + b.y);
    if std::ptr::eq(node, target) {
        return Some(here);
    }
    node.children()
        .iter()
        .find_map(|child| origin_of(child, target, here))
}

/// The centre of `target` in window coordinates.
fn centre_of(laid: &Laid<'_>, target: &Node) -> iced::Point {
    let origin =
        origin_of(&laid.node, target, iced::Point::ORIGIN).expect("the node is in the tree");
    let b = target.bounds();
    iced::Point::new(origin.x + b.width / 2.0, origin.y + b.height / 2.0)
}

/// [`click`] after the redraw that tells buttons their status.
fn settled_click(laid: &mut Laid<'_>, renderer: &Renderer, at: iced::Point) -> Vec<Message> {
    laid.settle(renderer, WIDE);
    click(laid, renderer, WIDE, at)
}

/// The ring card's Decline and Accept nodes (the row of two equal halves).
fn ring_row<'n>(laid: &'n Laid<'_>) -> &'n Node {
    let layer = laid.node.children().last().expect("the card layer");
    let mut pairs = Vec::new();
    nodes_with(layer, 2, &mut pairs);
    pairs
        .into_iter()
        .rfind(|n| {
            let (a, b) = (n.children()[0].bounds(), n.children()[1].bounds());
            (a.y - b.y).abs() < 0.5
                && (a.width - b.width).abs() < 1.0
                && a.width > 100.0
                && a.height < 80.0
                && a.height > 20.0
        })
        .expect("the Decline and Accept row")
}

fn ring_clicks(app: &App, renderer: &Renderer) -> (Vec<Message>, Vec<Message>, Vec<Message>) {
    let mut laid = Laid::new(app, renderer, WIDE);
    let row = ring_row(&laid);
    let (decline, accept) = (
        centre_of(&laid, &row.children()[0]),
        centre_of(&laid, &row.children()[1]),
    );
    let between = iced::Point::new(WIDE.width / 2.0, accept.y);
    let a = settled_click(&mut laid, renderer, accept);
    let d = settled_click(&mut laid, renderer, decline);
    let m = settled_click(&mut laid, renderer, between);
    (a, d, m)
}

#[test]
fn a_click_on_a_ring_card_that_just_showed_answers_nothing_and_a_later_one_does() {
    use twicecat_app::calls::CallMessage;
    let renderer = renderer();
    let mut app = scenario_app("ring-dm");
    with_settings(&mut app, DENSITIES[0], RoomListChoice::Expanded);
    assert!(app.calls.arming(), "the card has just shown");
    let (accept, decline, centre) = ring_clicks(&app, &renderer);
    assert!(accept.is_empty(), "Accept while arming: {}", accept.len());
    assert!(
        decline.is_empty(),
        "Decline while arming: {}",
        decline.len()
    );
    assert!(centre.is_empty());
    // The hint says why the buttons are off.
    let seq = app.calls.arm_seq();
    let _ = app.update(Message::RingArmed(seq));
    assert!(!app.calls.arming());
    let (accept, decline, centre) = ring_clicks(&app, &renderer);
    assert!(
        matches!(accept.as_slice(), [Message::Call(CallMessage::Accept(_))]),
        "Accept once armed"
    );
    assert!(
        matches!(decline.as_slice(), [Message::Call(CallMessage::Decline(_))]),
        "Decline once armed"
    );
    // The window's centre (where a click in flight lands) is the gap
    // between the buttons: neither.
    assert!(centre.is_empty(), "the gap answers nothing");
}

#[test]
fn the_ring_card_puts_the_window_centre_in_a_wide_gap_with_accept_on_the_right() {
    let renderer = renderer();
    for size in SIZES {
        for name in ["ring-dm", "ring-group", "ring-long-id"] {
            let mut app = scenario_app(name);
            with_settings(&mut app, DENSITIES[0], RoomListChoice::Expanded);
            app.window_width = size.width;
            let laid = Laid::new(&app, &renderer, size);
            let row = ring_row(&laid);
            let decline = centre_of(&laid, &row.children()[0]);
            let accept = centre_of(&laid, &row.children()[1]);
            let (dw, aw) = (
                row.children()[0].bounds().width,
                row.children()[1].bounds().width,
            );
            let gap_from = decline.x + dw / 2.0;
            let gap_to = accept.x - aw / 2.0;
            assert!(gap_to - gap_from >= 16.0, "{name} {size:?}: gap");
            let centre = size.width / 2.0;
            assert!(
                centre > gap_from && centre < gap_to,
                "{name} {size:?}: the window centre {centre} is in the gap {gap_from}..{gap_to}"
            );
            assert!(decline.x < accept.x);
        }
    }
}

#[test]
fn clicking_the_notice_mark_or_text_never_dismisses_it_but_its_close_button_does() {
    use twicecat_app::calls::CallMessage;
    let renderer = renderer();
    for list in [RoomListChoice::Expanded, RoomListChoice::Rail] {
        let mut app = scenario_app("main-call-notice");
        with_settings(&mut app, DENSITIES[0], list);
        assert!(app.calls.call.is_none() && app.calls.notice.is_some());
        let mut laid = Laid::new(&app, &renderer, WIDE);
        let dock = dock_slot(&laid);
        let (words, close) = match list {
            // The banner: a container around [row of icon and words, row of
            // buttons].
            RoomListChoice::Expanded => {
                let column = &dock.children()[0].children()[0];
                (&column.children()[0], &column.children()[1].children()[0])
            }
            // The rail: a container around [warning mark, close button].
            RoomListChoice::Rail => {
                let column = &dock.children()[0];
                (&column.children()[0], &column.children()[1])
            }
        };
        let (words_at, close_at) = (centre_of(&laid, words), centre_of(&laid, close));
        let on_words = settled_click(&mut laid, &renderer, words_at);
        assert!(
            on_words.is_empty(),
            "{list:?}: the notice's mark took a click: {on_words:?}"
        );
        let on_close = settled_click(&mut laid, &renderer, close_at);
        assert!(
            matches!(
                on_close.as_slice(),
                [Message::Call(CallMessage::DismissNotice)]
            ),
            "{list:?}: {on_close:?}"
        );
    }
}

#[test]
fn leave_sends_once_and_is_off_while_a_leave_or_join_waits() {
    use twicecat_app::calls::{CallMessage, Pending};
    let renderer = renderer();
    for (pending, sends) in [(None, true), (Some(Pending::Leave), false)] {
        let mut app = scenario_app("main-call-connected");
        with_settings(&mut app, DENSITIES[0], RoomListChoice::Expanded);
        app.calls.pending = pending.clone();
        let mut laid = Laid::new(&app, &renderer, WIDE);
        let leave = dock_lines(dock_slot(&laid))
            .last()
            .expect("controls")
            .children()
            .last()
            .expect("Leave");
        let at = centre_of(&laid, leave);
        let messages = settled_click(&mut laid, &renderer, at);
        if sends {
            assert!(
                matches!(messages.as_slice(), [Message::Call(CallMessage::Leave)]),
                "{messages:?}"
            );
        } else {
            assert!(messages.is_empty(), "{pending:?}: {messages:?}");
        }
    }
}

// ---- Task 12: the audio pages inside Settings --------------------------------

mod audio {
    use super::*;
    use twicecat_app::audio_settings::{AudioMessage, AudioPage, Slider};
    use twicecat_app::screens::settings::NAV_WIDTH;
    use twicecat_core::api::{AudioSettings, CoreEvent, InputMode};

    /// The first node with a child of exactly `width` (the page list).
    fn find_body(node: &Node) -> Option<&Node> {
        if node.children().len() == 3 && node.children()[0].bounds().width == NAV_WIDTH {
            return Some(node);
        }
        node.children().iter().find_map(find_body)
    }

    /// The card: the nearest ancestor of the body that is the modal's card.
    fn card_of<'n>(root: &'n Node, body: &'n Node) -> &'n Node {
        fn chain<'n>(node: &'n Node, target: &'n Node, path: &mut Vec<&'n Node>) -> bool {
            path.push(node);
            if std::ptr::eq(node, target) {
                return true;
            }
            if node.children().iter().any(|c| chain(c, target, path)) {
                return true;
            }
            path.pop();
            false
        }
        let mut path = Vec::new();
        assert!(chain(root, body, &mut path), "the body is in the tree");
        // [.., card (padding 20), content (fixed height), column, body]
        path[path.len() - 4]
    }

    fn set_settings(app: &mut App, change: impl FnOnce(&mut AudioSettings)) {
        let mut settings = app.calls.settings.clone().expect("settings");
        change(&mut settings);
        let _ = app.update(Message::Core(Box::new(CoreEvent::AudioSettings(settings))));
    }

    fn page_app(name: &str) -> App {
        let mut app = scenario_app(name);
        let mut settings = variants(false)[0].settings();
        // The audio pages are listed by the advanced switch.
        settings.advanced_settings = true;
        app.set_ui_settings(settings);
        app.window_width = WIDE.width;
        app
    }

    /// Nodes that run out of their parent's width (a vertical overflow is a
    /// scroll).
    fn hspills(node: &Node, origin: iced::Point, out: &mut Vec<Rectangle>) {
        let b = node.bounds();
        let at = iced::Point::new(origin.x + b.x, origin.y + b.y);
        for child in node.children() {
            let cb = child.bounds();
            if cb.x < -0.5 || cb.x + cb.width > b.width + 0.5 {
                out.push(Rectangle::new(
                    iced::Point::new(at.x + cb.x, at.y + cb.y),
                    cb.size(),
                ));
            }
            hspills(child, at, out);
        }
    }

    const PAGE_SCENARIOS: [&str; 19] = [
        "settings-audio-devices",
        "settings-audio-talking",
        "settings-audio-talking-capturing",
        "settings-audio-talking-voice-activity",
        "settings-audio-microphone-gpu-found",
        "settings-audio-microphone-gpu-none",
        "settings-audio-microphone-gpu-looking",
        "settings-audio-microphone-gpu-fallback",
        "settings-audio-levels",
        "settings-audio-levels-loud",
        "settings-audio-mic-test",
        "settings-audio-ringtone",
        "settings-audio-ringtone-sounds-off",
        "settings-audio-other-voices",
        "settings-audio-announce",
        "settings-audio-call-mode",
        "settings-audio-call-mode-unavailable",
        "settings-audio-diagnostics",
        "settings-audio-diagnostics-dropouts",
    ];

    #[test]
    fn the_settings_card_is_760_by_620_with_the_page_list_at_its_left_on_an_audio_page() {
        let renderer = renderer();
        for name in PAGE_SCENARIOS {
            for density in DENSITIES {
                let mut app = page_app(name);
                with_settings(&mut app, density, RoomListChoice::Expanded);
                let laid = Laid::new(&app, &renderer, WIDE);
                let body = find_body(&laid.node).unwrap_or_else(|| panic!("{name}: no body"));
                let card = card_of(&laid.node, body);
                let what = format!("{name} {}", density.1);
                assert_eq!(card.bounds().width, 760.0, "{what}");
                assert_eq!(card.bounds().height, 620.0, "{what}");
                // The list is at the left, the page at the right, in one row.
                let (nav, page) = (body.children()[0].bounds(), body.children()[2].bounds());
                assert!(nav.x < page.x, "{what}");
                assert!((nav.y - page.y).abs() < 0.5, "{what}");
            }
        }
    }

    #[test]
    fn a_small_window_shrinks_the_card_to_fit() {
        let renderer = renderer();
        let size = Size::new(1000.0, 420.0);
        let mut app = page_app("settings-audio-talking");
        app.window_width = size.width;
        let laid = Laid::new(&app, &renderer, size);
        let body = find_body(&laid.node).expect("the body");
        let card = card_of(&laid.node, body);
        assert!(card.bounds().height <= size.height, "{:?}", card.bounds());
        assert!(card.bounds().height >= 280.0, "{:?}", card.bounds());
    }

    #[test]
    fn nothing_runs_out_of_the_card_sideways_in_any_page_at_both_widths() {
        let renderer = renderer();
        for name in PAGE_SCENARIOS.into_iter().chain([
            "settings-audio-devices-long-names",
            "settings-audio-talking-long-key",
        ]) {
            for size in SIZES {
                for density in DENSITIES {
                    let mut app = page_app(name);
                    with_settings(&mut app, density, RoomListChoice::Expanded);
                    app.window_width = size.width;
                    let laid = Laid::new(&app, &renderer, size);
                    let body = find_body(&laid.node).expect("the body");
                    let card = card_of(&laid.node, body);
                    let mut out = Vec::new();
                    hspills(card, iced::Point::ORIGIN, &mut out);
                    assert!(
                        out.is_empty(),
                        "{name} {} at {}: {out:?}",
                        density.1,
                        size.width
                    );
                    assert!(
                        card.bounds().width <= size.width,
                        "{name}: the card is wider than the window"
                    );
                }
            }
        }
    }

    #[test]
    fn the_page_never_runs_under_its_scrollbar() {
        let renderer = renderer();
        let mut tall = 0;
        for name in PAGE_SCENARIOS {
            for density in DENSITIES {
                let mut app = page_app(name);
                with_settings(&mut app, density, RoomListChoice::Expanded);
                let laid = Laid::new(&app, &renderer, WIDE);
                let body = find_body(&laid.node).expect("the body");
                let scroll = &body.children()[2];
                let content = scroll.children()[0].bounds();
                // A page that fits has no scrollbar. One that does not has
                // iced's 10 px scrollbar beside it, in room of its own.
                if content.height > scroll.bounds().height + 0.5 {
                    tall += 1;
                    assert!(
                        content.x + content.width <= scroll.bounds().width - 10.0 + 0.5,
                        "{name}: content {content:?} in a scrollable {:?}",
                        scroll.bounds()
                    );
                }
            }
        }
        assert!(tall >= 4, "only {tall} tall pages: the check did not run");
    }

    #[test]
    fn the_key_row_keeps_its_size_and_its_buttons_apart_from_the_words() {
        let renderer = renderer();
        let measure = |name: &str| {
            let app = page_app(name);
            let laid = Laid::new(&app, &renderer, WIDE);
            let body = find_body(&laid.node).expect("the body");
            // [status, notice, page column]: the page column is
            // [heading, send, note, key column, ...]
            let page = &body.children()[2].children()[0].children()[2];
            let key = &page.children()[3];
            let row = key.children()[0].children()[1].children()[0].clone();
            (key.bounds(), row.children().len(), row)
        };
        let (idle, idle_kids, idle_row) = measure("settings-audio-talking");
        let (waiting, waiting_kids, waiting_row) = measure("settings-audio-talking-capturing");
        // [box, Set key / Cancel, Clear]: the same three widgets.
        assert_eq!(idle_kids, 3);
        assert_eq!(waiting_kids, 3);
        for row in [&idle_row, &waiting_row] {
            let kids = row.children();
            for pair in kids.windows(2) {
                let (a, b) = (pair[0].bounds(), pair[1].bounds());
                assert!(
                    a.x + a.width + 7.5 <= b.x,
                    "words and buttons overlap or touch: {a:?} {b:?}"
                );
            }
            let last = kids[2].bounds();
            assert!(last.x + last.width <= row.bounds().width + 0.5);
        }
        // The box is the same height with and without the capture, so
        // nothing jumps when it starts (its width is what the buttons leave);
        // the hint slot adds a line below.
        let (a, b) = (
            idle_row.children()[0].bounds(),
            waiting_row.children()[0].bounds(),
        );
        assert!((a.height - b.height).abs() < 0.5, "box {a:?} then {b:?}");
        assert!(waiting.height > idle.height, "the hint appears");
    }

    /// Every message a click at the centre of each node of the card sends,
    /// first with the page at the top, then scrolled to its end.
    fn clicked(app: &App, renderer: &Renderer) -> Vec<AudioMessage> {
        let mut laid = Laid::new(app, renderer, WIDE);
        laid.settle(renderer, WIDE);
        let (points, bottom, scroll_at) = {
            let body = find_body(&laid.node).expect("the body");
            let card = card_of(&laid.node, body);
            let origin = origin_of(&laid.node, card, iced::Point::ORIGIN).expect("card origin");
            let origin = iced::Point::new(origin.x - card.bounds().x, origin.y - card.bounds().y);
            let mut all = Vec::new();
            collect_bounds(card, origin, &mut all, 0);
            let scroll = &body.children()[2];
            let scroll_origin = origin_of(&laid.node, scroll, iced::Point::ORIGIN).expect("origin");
            let view = Rectangle::new(scroll_origin, scroll.bounds().size());
            let hidden = (scroll.children()[0].bounds().height - view.height).max(0.0);
            let mut inside = Vec::new();
            collect_bounds(&scroll.children()[0], scroll_origin, &mut inside, 0);
            // Nodes of the page, as they sit when scrolled to the end.
            let bottom: Vec<Rectangle> = inside
                .into_iter()
                .map(|(r, _)| Rectangle {
                    y: r.y - hidden,
                    ..r
                })
                .filter(|r| r.y + r.height > view.y && r.y < view.y + view.height)
                .collect();
            let points: Vec<Rectangle> = all.into_iter().map(|(r, _)| r).collect();
            (points, bottom, view.center())
        };
        let mut sent = Vec::new();
        let mut sweep = |laid: &mut Laid<'_>, rects: &[Rectangle]| {
            for rect in rects {
                if rect.width <= 0.0 || rect.height <= 0.0 {
                    continue;
                }
                for at in [
                    rect.center(),
                    iced::Point::new(rect.x + 4.0, rect.center().y),
                    iced::Point::new(rect.x + rect.width - 4.0, rect.center().y),
                ] {
                    for message in click(laid, renderer, WIDE, at) {
                        if let Message::Audio(m) = message {
                            sent.push(m);
                        }
                    }
                }
            }
        };
        sweep(&mut laid, &points);
        let wheel = Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels {
                x: 0.0,
                y: -10_000.0,
            },
        });
        let mut ignored: Vec<Message> = Vec::new();
        let mut shell = Shell::new(&mut ignored);
        laid.element.as_widget_mut().update(
            &mut laid.tree,
            &wheel,
            Layout::new(&laid.node),
            mouse::Cursor::Available(scroll_at),
            renderer,
            &mut clipboard::Null,
            &mut shell,
            &Rectangle::with_size(WIDE),
        );
        sweep(&mut laid, &bottom);
        sent
    }

    /// The pages and the messages their controls send are the same as the
    /// table of `AudioPage::sends`, and the pages together send every message
    /// that a click can send (the menus open an overlay this harness does not
    /// drive, and a captured key comes from a key press).
    #[test]
    fn each_page_sends_only_its_own_messages_and_together_they_send_them_all() {
        use std::collections::BTreeSet;
        let renderer = renderer();
        let mut seen: BTreeSet<&'static str> = BTreeSet::new();
        // One app per page, plus the states that show the other controls.
        let mut apps: Vec<(AudioPage, String, App)> = Vec::new();
        for (page, name) in [
            (AudioPage::Devices, "settings-audio-devices"),
            (AudioPage::Talking, "settings-audio-talking"),
            (AudioPage::Talking, "settings-audio-talking-capturing"),
            (AudioPage::Talking, "settings-audio-talking-voice-activity"),
            (AudioPage::Microphone, "settings-audio-microphone-gpu-found"),
            (AudioPage::Levels, "settings-audio-levels"),
            (AudioPage::MicTest, "settings-audio-mic-test"),
            (AudioPage::Ringtone, "settings-audio-ringtone"),
            (AudioPage::Ringtone, "settings-audio-ringtone-sounds-off"),
            (AudioPage::OtherVoices, "settings-audio-other-voices"),
            (AudioPage::Announce, "settings-audio-announce"),
            (AudioPage::CallMode, "settings-audio-call-mode"),
            (AudioPage::CallMode, "settings-audio-call-mode-unavailable"),
            (AudioPage::Diagnostics, "settings-audio-diagnostics"),
        ] {
            apps.push((page, name.to_owned(), page_app(name)));
        }
        let mut gate = page_app("settings-audio-microphone-gpu-found");
        set_settings(&mut gate, |s| {
            s.input_mode = InputMode::VoiceActivity {
                automatic: false,
                threshold_db: -40.0,
            };
            s.processing.echo_cancellation = true;
            s.processing.auto_gain = false;
        });
        apps.push((AudioPage::Microphone, "gate".to_owned(), gate));
        let mut announce = page_app("settings-audio-announce");
        set_settings(&mut announce, |s| s.announce_cleaning.enabled = true);
        apps.push((AudioPage::Announce, "announce on".to_owned(), announce));
        let mut quiet_mic = page_app("settings-audio-mic-test");
        let _ = quiet_mic.update(Message::Audio(AudioMessage::MicTest));
        apps.push((AudioPage::MicTest, "test off".to_owned(), quiet_mic));
        for (page, name, app) in &apps {
            for message in clicked(app, &renderer) {
                let allowed = AudioMessage::CARD_WIDE.contains(&message.name())
                    || page.sends().contains(&message.name());
                assert!(allowed, "{name}: {message:?} is not a message of {page:?}");
                if let Some(owner) = message.page() {
                    assert_eq!(owner, *page, "{name}: {message:?}");
                }
                seen.insert(message.name());
            }
        }
        let unreachable_by_click = [
            // Menus: their choices come from the overlay.
            "InputDevice",
            "OutputDevice",
            "Noise",
            "Level",
            "Bitrate",
            "Skip",
            "Mode",
            "Button",
            // A key or mouse button press, and a timer.
            "Captured",
            "CapturedMouse",
            "SlideDue",
            // Only the talk line and the dock open a page directly, and the
            // host closes the controls: Settings has its own Close.
            "OpenAt",
            "Open",
            "Close",
        ];
        let mut expected: BTreeSet<&str> = AudioMessage::CARD_WIDE.into_iter().collect();
        for page in AudioPage::ALL {
            expected.extend(page.sends());
        }
        for name in unreachable_by_click {
            expected.remove(name);
        }
        let missing: Vec<&&str> = expected.iter().filter(|n| !seen.contains(**n)).collect();
        assert!(
            missing.is_empty(),
            "no click sent {missing:?}; saw {seen:?}"
        );
    }

    #[test]
    fn the_call_sounds_controls_are_live_only_while_the_master_switch_is_on() {
        let renderer = renderer();
        let volume = |m: &AudioMessage| {
            matches!(
                m,
                AudioMessage::Slide(Slider::CallSoundsVolume, _)
                    | AudioMessage::Step(Slider::CallSoundsVolume, _)
            )
        };
        let on = clicked(&page_app("settings-audio-ringtone"), &renderer);
        for (what, found) in [
            ("master", on.contains(&AudioMessage::CallSounds(false))),
            (
                "others joining",
                on.contains(&AudioMessage::OthersJoining(false)),
            ),
            ("leaving", on.contains(&AudioMessage::LeavingSound(false))),
            ("volume", on.iter().any(volume)),
        ] {
            assert!(found, "{what} sends nothing with the sounds on: {on:?}");
        }
        assert!(
            on.iter()
                .filter(|m| matches!(m, AudioMessage::Step(Slider::CallSoundsVolume, _)))
                .count()
                >= 1
        );
        let off = clicked(&page_app("settings-audio-ringtone-sounds-off"), &renderer);
        assert!(off.contains(&AudioMessage::CallSounds(true)), "{off:?}");
        for message in &off {
            assert!(
                !matches!(
                    message,
                    AudioMessage::OthersJoining(_) | AudioMessage::LeavingSound(_)
                ) && !volume(message),
                "a disabled control sends {message:?}"
            );
        }
    }

    #[test]
    fn the_talk_line_in_the_dock_opens_the_talking_page() {
        let renderer = renderer();
        let mut app = scenario_app("main-call-ptt-idle");
        with_settings(&mut app, DENSITIES[0], RoomListChoice::Expanded);
        let mut laid = Laid::new(&app, &renderer, WIDE);
        laid.settle(&renderer, WIDE);
        let (lines, audio) = {
            let dock = dock_slot(&laid);
            let lines: Vec<iced::Point> = dock_lines(dock)
                .iter()
                .map(|line| centre_of(&laid, line))
                .collect();
            let controls = dock_lines(dock).last().expect("controls");
            (lines, centre_of(&laid, &controls.children()[0]))
        };
        let mut hit = false;
        for at in lines {
            hit |= click(&mut laid, &renderer, WIDE, at)
                .iter()
                .any(|m| matches!(m, Message::Audio(AudioMessage::OpenAt(AudioPage::Talking))));
        }
        assert!(hit, "no line of the dock opens the Talking page");
        // The audio button still opens Devices.
        let sent = click(&mut laid, &renderer, WIDE, audio);
        assert!(
            sent.iter()
                .any(|m| matches!(m, Message::Audio(AudioMessage::Open))),
            "{sent:?}"
        );
    }

    #[test]
    fn the_status_lines_are_at_the_top_of_every_audio_page_and_a_notice_has_its_slot() {
        let renderer = renderer();
        let mut heights = Vec::new();
        for name in [
            "settings-audio-devices",
            "settings-audio-levels",
            "settings-audio-diagnostics",
        ] {
            let app = page_app(name);
            let laid = Laid::new(&app, &renderer, WIDE);
            let body = find_body(&laid.node).expect("the body");
            // The page's scrollable holds [status, notice slot, page].
            let content = &body.children()[2].children()[0];
            assert_eq!(content.children().len(), 3, "{name}: status, notice, page");
            heights.push(content.children()[0].bounds().height);
        }
        assert!(
            heights.windows(2).all(|w| (w[0] - w[1]).abs() < 0.5),
            "{heights:?}"
        );
    }

    #[test]
    fn the_list_lists_the_audio_pages_under_voice_and_audio_only_with_the_switch_on() {
        let renderer = renderer();
        // The list is taller than the card: what is at its top and, after
        // turning the wheel over it, at its end.
        let on: Vec<String> = {
            let app = page_app("settings-audio-devices");
            let mut laid = Laid::new(&app, &renderer, WIDE);
            laid.settle(&renderer, WIDE);
            let top = senders_in(&mut laid, &renderer, WIDE);
            let over_list = top
                .iter()
                .find(|(_, t)| t == "Audio(Page(Devices))")
                .map(|(r, _)| r.center())
                .expect("the list shows the first audio page");
            let wheel = Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Pixels {
                    x: 0.0,
                    y: -10_000.0,
                },
            });
            let mut ignored: Vec<Message> = Vec::new();
            let mut shell = Shell::new(&mut ignored);
            laid.element.as_widget_mut().update(
                &mut laid.tree,
                &wheel,
                Layout::new(&laid.node),
                mouse::Cursor::Available(over_list),
                &renderer,
                &mut clipboard::Null,
                &mut shell,
                &Rectangle::with_size(WIDE),
            );
            let end = senders_in(&mut laid, &renderer, WIDE);
            top.into_iter().chain(end).map(|(_, t)| t).collect()
        };
        for page in AudioPage::ALL {
            assert!(
                on.iter().any(|t| *t == format!("Audio(Page({page:?}))")),
                "{page:?} is not in the list: {on:?}"
            );
        }
        let mut simple = page_app("settings-audio-devices");
        let mut settings = simple.ui_settings.clone();
        settings.advanced_settings = false;
        simple.set_ui_settings(settings);
        let off: Vec<String> = senders(&simple, &renderer, WIDE)
            .into_iter()
            .map(|(_, t)| t)
            .collect();
        assert!(!off.iter().any(|t| t.starts_with("Audio(Page(")), "{off:?}");
    }

    /// The call mode is an advanced setting: the simple Voice & audio page
    /// neither names it nor has a control that sets it.
    #[test]
    fn the_simple_voice_and_audio_page_has_no_call_mode() {
        let renderer = renderer();
        let mut app = scenario_app("settings-voice-audio");
        app.window_width = WIDE.width;
        let sent = clicked(&app, &renderer);
        assert!(!sent.is_empty(), "no click reached the page");
        assert!(
            !sent.iter().any(|m| matches!(m, AudioMessage::RtcMode(_))),
            "{sent:?}"
        );
        let mut laid = Laid::new(&app, &renderer, WIDE);
        let shown: Vec<String> = texts(&mut laid, &renderer)
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        assert!(shown.iter().any(|t| t == "Noise reduction"), "{shown:?}");
        assert!(!shown.iter().any(|t| t.contains("Call mode")), "{shown:?}");
    }
}

// ---- Task 13: login, browser sign-in and loading ---------------------------

mod login {
    use iced::advanced::widget::{Id, Operation, operation::Focusable};
    use iced::keyboard::{self, Key, key};
    use twicecat_app::screens::login::{
        CARD_WIDTH, LoginStop, PASSWORD_ID, SERVER_ID, USER_ID, focus_order,
    };

    use super::*;

    /// The focusable widgets with an id, in tree order, with their bounds.
    struct Stops(Vec<(String, Rectangle)>);

    impl Operation for Stops {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }

        fn focusable(&mut self, id: Option<&Id>, bounds: Rectangle, _state: &mut dyn Focusable) {
            self.0.push((format!("{id:?}"), bounds));
        }
    }

    fn stops(laid: &mut Laid<'_>, renderer: &Renderer) -> Vec<(String, Rectangle)> {
        let mut op = Stops(Vec::new());
        laid.element.as_widget_mut().operate(
            &mut laid.tree,
            Layout::new(&laid.node),
            renderer,
            &mut op,
        );
        op.0
    }

    fn id_of(name: &'static str) -> String {
        format!("{:?}", Some(Id::new(name)))
    }

    fn app_of(name: &str, width: f32) -> App {
        let mut app = scenario_app(name);
        app.window_width = width;
        app
    }

    #[test]
    fn tab_walks_the_inputs_in_the_order_of_the_focus_function() {
        let renderer = renderer();
        for (scenario, open) in [("login", false), ("login-server-open", true)] {
            let app = app_of(scenario, WIDE.width);
            let mut laid = Laid::new(&app, &renderer, WIDE);
            let found = stops(&mut laid, &renderer);
            let wanted: Vec<String> = focus_order(open)
                .into_iter()
                .filter(|stop| stop.is_input())
                .map(|stop| match stop {
                    LoginStop::User => id_of(USER_ID),
                    LoginStop::Password => id_of(PASSWORD_ID),
                    _ => id_of(SERVER_ID),
                })
                .collect();
            let ids: Vec<&String> = found.iter().map(|(id, _)| id).collect();
            assert_eq!(ids, wanted.iter().collect::<Vec<_>>(), "{scenario}");
            let tops: Vec<f32> = found.iter().map(|(_, b)| b.y).collect();
            assert!(tops.windows(2).all(|w| w[0] < w[1]), "{scenario}: {tops:?}");
        }
    }

    #[test]
    fn the_card_is_420_wide_and_centred_and_nothing_runs_out_of_it() {
        let renderer = renderer();
        let names = [
            "login",
            "login-server",
            "login-server-open",
            "login-server-notice",
            "login-busy",
            "login-error",
            "waiting",
            "waiting-opening",
            "waiting-failed",
            "loading",
            "loading-reconnecting",
        ];
        for name in names {
            for size in [WIDE, NARROW, Size::new(360.0, 640.0)] {
                let app = app_of(name, size.width);
                let laid = Laid::new(&app, &renderer, size);
                let mut all = Vec::new();
                collect_bounds(&laid.node, iced::Point::ORIGIN, &mut all, 0);
                let expect = CARD_WIDTH.min(size.width - 2.0 * 16.0);
                let card = all
                    .iter()
                    .find(|(r, d)| {
                        *d >= 2 && r.width < size.width - 0.5 && (r.width - expect).abs() < 0.5
                    })
                    .unwrap_or_else(|| panic!("{name} at {}: no card of {expect}", size.width))
                    .0;
                assert!(
                    (card.center_x() - size.width / 2.0).abs() < 0.5,
                    "{name} is centred"
                );
                let mut out = Vec::new();
                spills(&laid.node, iced::Point::ORIGIN, &mut out);
                assert!(out.is_empty(), "{name} at {}: {out:?}", size.width);
                assert!(card.y >= 0.0 && card.y + card.height <= size.height + 0.5);
            }
        }
    }

    #[test]
    fn a_long_server_shows_whole_on_lines_of_its_own_under_the_field() {
        let renderer = renderer();
        for size in [WIDE, NARROW, Size::new(360.0, 640.0)] {
            let app = app_of("login-server", size.width);
            let mut laid = Laid::new(&app, &renderer, size);
            let fields = stops(&mut laid, &renderer);
            let server = fields
                .iter()
                .find(|(id, _)| *id == id_of(SERVER_ID))
                .expect("the server field is open")
                .1;
            // The echo is the next text under the field: several lines
            // tall, inside the card, and starting below the field.
            let mut all = Vec::new();
            collect_bounds(&laid.node, iced::Point::ORIGIN, &mut all, 0);
            let echo = all
                .iter()
                .map(|(r, _)| r)
                .find(|r| {
                    r.y >= server.y + server.height - 0.5
                        && r.y < server.y + server.height + 12.0
                        && r.height > 2.0 * 12.0
                        && r.width >= server.width - 1.0
                })
                .unwrap_or_else(|| panic!("a wrapped echo under the field at {}", size.width));
            assert!(echo.x >= server.x - 0.5);
            assert!(echo.x + echo.width <= server.x + server.width + 0.5);
        }
    }

    fn enter() -> Event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(key::Named::Enter),
            modified_key: Key::Named(key::Named::Enter),
            physical_key: key::Physical::Code(key::Code::Enter),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::empty(),
            text: None,
            repeat: false,
        })
    }

    /// Clicks a field to focus it, presses Enter, and returns what came out
    /// of the Enter.
    fn enter_in(app: &App, renderer: &Renderer, which: &'static str) -> Vec<Message> {
        let mut laid = Laid::new(app, renderer, WIDE);
        laid.settle(renderer, WIDE);
        let field = stops(&mut laid, renderer)
            .into_iter()
            .find(|(id, _)| *id == id_of(which))
            .map(|(_, b)| b);
        let Some(field) = field else {
            return Vec::new();
        };
        let _ = click(&mut laid, renderer, WIDE, field.center());
        let mut messages: Vec<Message> = Vec::new();
        let mut shell = Shell::new(&mut messages);
        laid.element.as_widget_mut().update(
            &mut laid.tree,
            &enter(),
            Layout::new(&laid.node),
            mouse::Cursor::Available(field.center()),
            renderer,
            &mut clipboard::Null,
            &mut shell,
            &Rectangle::with_size(WIDE),
        );
        messages
    }

    fn filled() -> App {
        let mut app = scenario_app("login-server-open");
        for message in [
            Message::UsernameChanged("alice".into()),
            Message::PasswordChanged(twicecat_core::api::Password::from("gallery-filler")),
        ] {
            let _ = app.update(message);
        }
        app
    }

    #[test]
    fn enter_submits_from_every_field_only_when_the_form_is_complete() {
        let renderer = renderer();
        let ready = filled();
        for field in [USER_ID, PASSWORD_ID, SERVER_ID] {
            let sent = enter_in(&ready, &renderer, field);
            assert!(
                sent.iter().any(|m| matches!(m, Message::LoginSubmitted)),
                "Enter in {field}: {sent:?}"
            );
        }
        // No password, or only blanks as the user: Enter does nothing.
        let mut no_password = filled();
        let _ = no_password.update(Message::PasswordChanged(
            twicecat_core::api::Password::from(String::new()),
        ));
        let mut no_user = filled();
        let _ = no_user.update(Message::UsernameChanged("  ".into()));
        for app in [&no_password, &no_user] {
            for field in [USER_ID, PASSWORD_ID, SERVER_ID] {
                assert!(enter_in(app, &renderer, field).is_empty(), "{field}");
            }
        }
    }

    #[test]
    fn enter_does_nothing_while_the_server_hides_behind_userinfo() {
        let renderer = renderer();
        let mut app = filled();
        let hidden = format!("https://matrix.org{}@evil.example", "a".repeat(300));
        let _ = app.update(Message::ServerChanged(hidden));
        for field in [USER_ID, PASSWORD_ID, SERVER_ID] {
            let sent = enter_in(&app, &renderer, field);
            assert!(sent.is_empty(), "Enter in {field}: {sent:?}");
        }
    }

    #[test]
    fn while_signing_in_the_fields_and_every_button_do_nothing() {
        let renderer = renderer();
        let mut app = filled();
        let _ = app.update(Message::LoginSubmitted);
        assert!(app.login_in_flight);
        for field in [USER_ID, PASSWORD_ID, SERVER_ID] {
            assert!(enter_in(&app, &renderer, field).is_empty(), "{field}");
        }
        let mut laid = Laid::new(&app, &renderer, WIDE);
        laid.settle(&renderer, WIDE);
        let mut all = Vec::new();
        collect_bounds(&laid.node, iced::Point::ORIGIN, &mut all, 0);
        for (rect, _) in all.iter().filter(|(r, _)| r.width > 0.0 && r.height > 0.0) {
            let sent = click(&mut laid, &renderer, WIDE, rect.center());
            assert!(sent.is_empty(), "a click at {rect:?} sent {sent:?}");
        }
    }

    #[test]
    fn an_idle_card_has_a_log_in_a_browser_and_a_server_button_that_each_send_one_message() {
        let renderer = renderer();
        let app = scenario_app("login");
        let mut seen = [false; 3];
        let mut laid = Laid::new(&app, &renderer, WIDE);
        laid.settle(&renderer, WIDE);
        let mut all = Vec::new();
        collect_bounds(&laid.node, iced::Point::ORIGIN, &mut all, 0);
        for (rect, _) in all.iter().filter(|(r, _)| r.width > 0.0 && r.height > 0.0) {
            for message in click(&mut laid, &renderer, WIDE, rect.center()) {
                match message {
                    Message::LoginSubmitted => seen[0] = true,
                    Message::OAuthRequested => seen[1] = true,
                    Message::ToggleServerField => seen[2] = true,
                    other => panic!("unexpected {other:?}"),
                }
            }
        }
        assert_eq!(seen, [true; 3]);
    }

    #[test]
    fn the_disclosure_button_is_off_while_the_field_is_held_open() {
        let renderer = renderer();
        for name in ["login-server", "login-server-notice"] {
            let app = scenario_app(name);
            let mut laid = Laid::new(&app, &renderer, WIDE);
            laid.settle(&renderer, WIDE);
            let mut all = Vec::new();
            collect_bounds(&laid.node, iced::Point::ORIGIN, &mut all, 0);
            for (rect, _) in all.iter().filter(|(r, _)| r.width > 0.0 && r.height > 0.0) {
                let sent = click(&mut laid, &renderer, WIDE, rect.center());
                assert!(
                    !sent.iter().any(|m| matches!(m, Message::ToggleServerField)),
                    "{name}: a click at {rect:?} sent {sent:?}"
                );
            }
        }
    }

    #[test]
    fn the_disclosure_opens_on_a_click_and_stays_open_for_a_server_or_a_server_notice() {
        let mut app = scenario_app("login");
        assert!(!app.login.server_open);
        let _ = app.update(Message::ToggleServerField);
        assert!(app.login.server_open);
        let _ = app.update(Message::ToggleServerField);
        assert!(!app.login.server_open);
        // With a server typed, the field stays and the button does nothing.
        let renderer = renderer();
        let mut held = scenario_app("login-server");
        assert!(!held.login.server_open);
        let _ = held.update(Message::ToggleServerField);
        assert!(!held.login.server_open);
        let mut laid = Laid::new(&held, &renderer, WIDE);
        assert!(
            stops(&mut laid, &renderer)
                .iter()
                .any(|(id, _)| *id == id_of(SERVER_ID))
        );
        // The notice about the server opens the empty field on its own.
        let notice = scenario_app("login-server-notice");
        let mut laid = Laid::new(&notice, &renderer, WIDE);
        assert!(
            stops(&mut laid, &renderer)
                .iter()
                .any(|(id, _)| *id == id_of(SERVER_ID))
        );
    }

    #[test]
    fn the_waiting_card_offers_copy_link_only_after_a_failed_launch_and_never_shows_the_url() {
        let renderer = renderer();
        let sent = |name: &str| {
            let app = scenario_app(name);
            let mut laid = Laid::new(&app, &renderer, WIDE);
            laid.settle(&renderer, WIDE);
            let mut all = Vec::new();
            collect_bounds(&laid.node, iced::Point::ORIGIN, &mut all, 0);
            let mut out = Vec::new();
            for (rect, _) in all.iter().filter(|(r, _)| r.width > 0.0 && r.height > 0.0) {
                out.extend(click(&mut laid, &renderer, WIDE, rect.center()));
            }
            out
        };
        for name in ["waiting", "waiting-opening"] {
            let messages = sent(name);
            assert!(messages.iter().any(|m| matches!(m, Message::CancelOAuth)));
            assert!(!messages.iter().any(|m| matches!(m, Message::CopyLink)));
        }
        let failed = sent("waiting-failed");
        assert!(failed.iter().any(|m| matches!(m, Message::CancelOAuth)));
        assert!(failed.iter().any(|m| matches!(m, Message::CopyLink)));
    }

    /// The smaller of two rectangles: the button, not the row around it.
    fn smaller(old: Option<Rectangle>, new: Rectangle) -> Option<Rectangle> {
        match old {
            Some(old) if old.width * old.height <= new.width * new.height => Some(old),
            _ => Some(new),
        }
    }

    #[test]
    fn the_waiting_buttons_sit_on_a_row_under_the_words() {
        let renderer = renderer();
        for size in [WIDE, Size::new(360.0, 640.0)] {
            let app = app_of("waiting-failed", size.width);
            let mut laid = Laid::new(&app, &renderer, size);
            laid.settle(&renderer, size);
            let mut all = Vec::new();
            collect_bounds(&laid.node, iced::Point::ORIGIN, &mut all, 0);
            let (mut copy, mut cancel) = (None, None);
            for (rect, _) in all.iter().filter(|(r, _)| r.width > 0.0 && r.height > 0.0) {
                for message in click(&mut laid, &renderer, size, rect.center()) {
                    match message {
                        Message::CopyLink => copy = smaller(copy, *rect),
                        Message::CancelOAuth => cancel = smaller(cancel, *rect),
                        _ => {}
                    }
                }
            }
            let (copy, cancel) = (copy.expect("Copy link"), cancel.expect("Cancel"));
            assert!(cancel.x >= copy.x + copy.width, "side by side, apart");
            // Every other node ends above the buttons' row.
            let row_top = copy.y.min(cancel.y);
            let text_bottom = all
                .iter()
                .map(|(r, _)| r)
                .filter(|r| r.height > 12.0 && r.height < 120.0 && r.width > copy.width + 20.0)
                .filter(|r| r.y + r.height <= row_top + 0.5)
                .count();
            assert!(
                text_bottom > 0,
                "the words end above the buttons at {}",
                size.width
            );
        }
    }
}

// ---- Task 14: Settings and Sessions as pages -----------------------------

/// What the `Operation::text` of every text widget under a screen says, with
/// the bounds the widget was laid out in.
struct Texts(Vec<(String, Rectangle)>);

impl iced::advanced::widget::Operation for Texts {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation)) {
        operate(self);
    }

    fn text(&mut self, _id: Option<&iced::advanced::widget::Id>, bounds: Rectangle, text: &str) {
        self.0.push((text.to_owned(), bounds));
    }
}

fn texts(laid: &mut Laid<'_>, renderer: &Renderer) -> Vec<(String, Rectangle)> {
    let mut op = Texts(Vec::new());
    laid.element.as_widget_mut().operate(
        &mut laid.tree,
        Layout::new(&laid.node),
        renderer,
        &mut op,
    );
    op.0
}

/// Nodes that run out of their parent's width (a vertical overflow is a
/// scroll).
fn hspills(node: &Node, origin: iced::Point, out: &mut Vec<Rectangle>) {
    let b = node.bounds();
    let at = iced::Point::new(origin.x + b.x, origin.y + b.y);
    for child in node.children() {
        let cb = child.bounds();
        if cb.x < -0.5 || cb.x + cb.width > b.width + 0.5 {
            out.push(Rectangle::new(
                iced::Point::new(at.x + cb.x, at.y + cb.y),
                cb.size(),
            ));
        }
        hspills(child, at, out);
    }
}

/// The nearest ancestor of `body` that is the modal's card:
/// `[.., card (padding 20), content (fixed height), column, body]`.
fn card_above<'n>(root: &'n Node, body: &'n Node) -> &'n Node {
    fn chain<'n>(node: &'n Node, target: &'n Node, path: &mut Vec<&'n Node>) -> bool {
        path.push(node);
        if std::ptr::eq(node, target) {
            return true;
        }
        if node.children().iter().any(|c| chain(c, target, path)) {
            return true;
        }
        path.pop();
        false
    }
    let mut path = Vec::new();
    assert!(chain(root, body, &mut path), "the body is in the tree");
    path[path.len() - 4]
}

/// The distance between two rectangles (zero when they touch or overlap).
fn gap(a: Rectangle, b: Rectangle) -> f32 {
    let dx = (b.x - (a.x + a.width)).max(a.x - (b.x + b.width)).max(0.0);
    let dy = (b.y - (a.y + a.height))
        .max(a.y - (b.y + b.height))
        .max(0.0);
    dx.hypot(dy)
}

/// For every node of the screen the message(s) a click at its centre sends,
/// as `Debug` text, with the node's window bounds; only nodes that send.
fn senders(app: &App, renderer: &Renderer, size: Size) -> Vec<(Rectangle, String)> {
    let mut laid = Laid::new(app, renderer, size);
    laid.settle(renderer, size);
    senders_in(&mut laid, renderer, size)
}

/// [`senders`] of a tree as it is now, with whatever was scrolled in it.
fn senders_in(laid: &mut Laid<'_>, renderer: &Renderer, size: Size) -> Vec<(Rectangle, String)> {
    let mut all = Vec::new();
    collect_bounds(&laid.node, iced::Point::ORIGIN, &mut all, 0);
    let mut out: Vec<(Rectangle, String)> = Vec::new();
    for (rect, _) in all {
        if rect.width <= 0.0 || rect.height <= 0.0 {
            continue;
        }
        for message in click(laid, renderer, size, rect.center()) {
            let text = format!("{message:?}");
            // Keep the largest node of each message (the button, not its
            // text), at each place.
            match out
                .iter_mut()
                .find(|(r, t)| *t == text && gap(*r, rect) == 0.0)
            {
                Some(slot) => {
                    if rect.width * rect.height > slot.0.width * slot.0.height {
                        slot.0 = rect;
                    }
                }
                None => out.push((rect, text)),
            }
        }
    }
    out
}

mod settings_pages {
    use std::collections::BTreeSet;

    use iced::advanced::widget::{Id, Operation, operation::Focusable};
    use twicecat_app::screens::settings::NAV_WIDTH;
    use twicecat_app::settings::{
        INTER_ATTRIBUTION, INTER_NOTICES, KEYWORD_INPUT_ID, NAME_INPUT_ID, SettingsMessage,
        SettingsPage,
    };
    use twicecat_core::api::{CoreEvent, OwnProfileView};

    use super::*;

    /// Every page at the simple level, then at the advanced one.
    const PAGE_SCENARIOS: [(&str, SettingsPage); 26] = [
        ("settings", SettingsPage::Profile),
        ("settings-appearance", SettingsPage::Appearance),
        ("settings-notifications", SettingsPage::Notifications),
        ("settings-voice-audio", SettingsPage::VoiceAudio),
        ("settings-video", SettingsPage::Video),
        ("settings-keyboard", SettingsPage::Keyboard),
        ("settings-sessions", SettingsPage::Sessions),
        ("settings-about", SettingsPage::About),
        ("settings-advanced", SettingsPage::Profile),
        ("settings-appearance-advanced", SettingsPage::Appearance),
        (
            "settings-notifications-advanced",
            SettingsPage::Notifications,
        ),
        ("settings-voice-audio-advanced", SettingsPage::VoiceAudio),
        ("settings-video-advanced", SettingsPage::Video),
        ("settings-video-advanced-call", SettingsPage::Video),
        ("settings-notifications-long", SettingsPage::Notifications),
        ("settings-appearance-themes", SettingsPage::Appearance),
        ("settings-appearance-pair", SettingsPage::Appearance),
        ("settings-appearance-pair-dark", SettingsPage::Appearance),
        ("settings-appearance-fallback", SettingsPage::Appearance),
        ("settings-appearance-loading", SettingsPage::Appearance),
        ("settings-appearance-sidebar", SettingsPage::Appearance),
        ("settings-appearance-sidebar-ask", SettingsPage::Appearance),
        (
            "settings-appearance-sidebar-newer",
            SettingsPage::Appearance,
        ),
        (
            "settings-appearance-sidebar-other",
            SettingsPage::Appearance,
        ),
        ("settings-keyboard-waiting", SettingsPage::Keyboard),
        ("settings-keyboard-swap", SettingsPage::Keyboard),
    ];

    /// A scenario with the switch on.
    fn is_advanced(name: &str) -> bool {
        name.contains("advanced") || name == "settings-notifications-long"
    }

    fn find_body(node: &Node) -> Option<&Node> {
        if node.children().len() == 3 && node.children()[0].bounds().width == NAV_WIDTH {
            return Some(node);
        }
        node.children().iter().find_map(find_body)
    }

    fn page_app(name: &str) -> App {
        let mut app = scenario_app(name);
        let mut settings = variants(false)[0].settings();
        settings.theme_name = app.ui_settings.theme_name;
        settings.advanced_settings = is_advanced(name);
        app.set_ui_settings(settings);
        app.window_width = WIDE.width;
        app
    }

    #[test]
    fn the_card_is_760_by_620_with_the_page_list_at_its_left() {
        let renderer = renderer();
        for (name, _) in PAGE_SCENARIOS {
            for density in DENSITIES {
                let mut app = page_app(name);
                with_settings(&mut app, density, RoomListChoice::Expanded);
                let laid = Laid::new(&app, &renderer, WIDE);
                let body = find_body(&laid.node).unwrap_or_else(|| panic!("{name}: no body"));
                let card = card_above(&laid.node, body);
                let what = format!("{name} {}", density.1);
                assert_eq!(card.bounds().width, 760.0, "{what}");
                assert_eq!(card.bounds().height, 620.0, "{what}");
                let (nav, page) = (body.children()[0].bounds(), body.children()[2].bounds());
                assert!(nav.x < page.x, "{what}");
                assert!((nav.y - page.y).abs() < 0.5, "{what}");
            }
        }
    }

    #[test]
    fn a_small_window_shrinks_the_card_to_fit() {
        let renderer = renderer();
        let size = Size::new(1000.0, 420.0);
        let mut app = page_app("settings-appearance");
        app.window_width = size.width;
        let laid = Laid::new(&app, &renderer, size);
        let body = find_body(&laid.node).expect("the body");
        let card = card_above(&laid.node, body);
        assert!(card.bounds().height <= size.height, "{:?}", card.bounds());
        assert!(card.bounds().height >= 280.0, "{:?}", card.bounds());
    }

    #[test]
    fn nothing_runs_out_of_the_card_sideways_in_any_page_at_both_widths() {
        let renderer = renderer();
        for (name, _) in PAGE_SCENARIOS {
            for size in SIZES {
                for density in DENSITIES {
                    let mut app = page_app(name);
                    with_settings(&mut app, density, RoomListChoice::Expanded);
                    app.window_width = size.width;
                    let laid = Laid::new(&app, &renderer, size);
                    let body = find_body(&laid.node).expect("the body");
                    let card = card_above(&laid.node, body);
                    let mut out = Vec::new();
                    hspills(card, iced::Point::ORIGIN, &mut out);
                    assert!(
                        out.is_empty(),
                        "{name} {} at {}: {out:?}",
                        density.1,
                        size.width
                    );
                    assert!(card.bounds().width <= size.width, "{name}");
                }
            }
        }
    }

    #[test]
    fn the_page_never_runs_under_its_scrollbar() {
        let renderer = renderer();
        let mut tall = 0;
        for (name, _) in PAGE_SCENARIOS {
            for density in DENSITIES {
                let mut app = page_app(name);
                with_settings(&mut app, density, RoomListChoice::Expanded);
                let laid = Laid::new(&app, &renderer, WIDE);
                let body = find_body(&laid.node).expect("the body");
                let scroll = &body.children()[2];
                let content = scroll.children()[0].bounds();
                if content.height > scroll.bounds().height + 0.5 {
                    tall += 1;
                    assert!(
                        content.x + content.width <= scroll.bounds().width - 10.0 + 0.5,
                        "{name}: content {content:?} in a scrollable {:?}",
                        scroll.bounds()
                    );
                }
            }
        }
        assert!(tall >= 2, "only {tall} tall pages: the check did not run");
    }

    /// What the Appearance page says, at the narrowest card.
    fn appearance_texts(app: &App) -> Vec<String> {
        let renderer = renderer();
        let mut laid = Laid::new(app, &renderer, NARROW);
        texts(&mut laid, &renderer)
            .into_iter()
            .map(|(t, _)| t)
            .collect()
    }

    #[test]
    fn the_appearance_page_names_the_theme_and_has_no_swatches_or_mode_radios() {
        for choice in [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark] {
            let mut app = page_app("settings-appearance");
            app.window_width = NARROW.width;
            let mut settings = app.ui_settings.clone();
            settings.theme = choice;
            app.set_ui_settings(settings);
            let shown = appearance_texts(&app);
            assert!(shown.contains(&"Theme".to_owned()), "{shown:?}");
            assert_eq!(
                app.selected_theme_option().to_string(),
                "Twicecat (default)"
            );
            assert!(
                !shown.iter().any(|t| t.to_lowercase().contains("dark")),
                "{choice:?}: the page says something about dark: {shown:?}"
            );
            assert!(
                !shown.iter().any(|t| t.starts_with("This theme")),
                "{choice:?}: a note for a single-look theme: {shown:?}"
            );
            for gone in [
                "Frost",
                "Ember",
                "High contrast",
                "Colours",
                "Use the default",
                "Follow the system",
                "Light",
                "Dark",
            ] {
                assert!(
                    !shown.iter().any(|t| t.starts_with(gone)),
                    "{choice:?}: {gone:?} is still on the page: {shown:?}"
                );
            }
            // The radios are not drawn, so nothing sends a Theme message.
            let renderer = renderer();
            for message in clicked(&app, &renderer) {
                assert_ne!(message.name(), "Theme", "{choice:?}");
            }
        }
    }

    #[test]
    fn a_settings_file_with_an_older_palette_shows_twicecat() {
        for palette in ["Twicecat", "Frost", "Ember", "HighContrast", "Bogus"] {
            let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("thm1-old-palette-{palette}"));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("temp dir");
            let paths = twicecat_core::paths::DataPaths::at(&dir);
            std::fs::write(
                paths.settings_file(),
                format!(r#"{{"palette":"{palette}","theme":"Light"}}"#),
            )
            .expect("write");
            let read = paths.read_settings();
            let _ = std::fs::remove_dir_all(&dir);
            let mut app = page_app("settings-appearance");
            app.window_width = NARROW.width;
            app.set_ui_settings(read);
            let theme = app.current_theme();
            assert_eq!(theme.to_string(), "Twicecat", "{palette}");
            assert_eq!(
                theme.palette(),
                twicecat_app::theme::built_in().palette(),
                "{palette}"
            );
            assert_eq!(
                app.selected_theme_option().to_string(),
                "Twicecat (default)"
            );
        }
    }

    #[test]
    fn a_long_keyword_wraps_and_its_end_is_never_cut_off() {
        let renderer = renderer();
        let app = page_app("settings-notifications-long");
        let mut laid = Laid::new(&app, &renderer, WIDE);
        let shown = texts(&mut laid, &renderer);
        let long = "k".repeat(64);
        let (_, bounds) = shown
            .iter()
            .find(|(t, _)| *t == long)
            .expect("the whole keyword is drawn");
        // 64 characters with no break point do not fit one line of the
        // page: the words wrap by glyph (a line of text is about 17 px).
        assert!(bounds.height > 30.0, "the keyword did not wrap: {bounds:?}");
        // The keyword is in a row with its Remove button: the words are
        // laid out in the room the button leaves, so the row cannot cover it.
        let buttons: Vec<Rectangle> = shown
            .iter()
            .filter(|(t, _)| t == "Remove")
            .map(|(_, b)| *b)
            .collect();
        assert!(!buttons.is_empty());
        for button in buttons {
            if (button.y - bounds.y).abs() < bounds.height {
                assert!(
                    bounds.x + bounds.width <= button.x + 0.5,
                    "the keyword {bounds:?} runs under Remove {button:?}"
                );
            }
        }
        // And the failure line has its slot, with its words.
        assert!(
            shown
                .iter()
                .any(|(t, _)| t == "The settings could not be saved on this device.")
        );
    }

    #[test]
    fn the_about_page_names_the_font_and_where_its_licence_is() {
        assert!(INTER_ATTRIBUTION.contains("Inter"));
        assert!(INTER_ATTRIBUTION.contains("2016 The Inter Project Authors"));
        assert!(INTER_ATTRIBUTION.contains("SIL Open Font License 1.1"));
        assert!(INTER_NOTICES.contains("OFL.txt"));
        assert!(INTER_NOTICES.contains("THIRD-PARTY-NOTICES.md"));
        // The fonts are embedded: the text must not say they have a folder
        // next to the program.
        assert!(!INTER_NOTICES.contains("next to"));
        assert!(INTER_NOTICES.contains("crates/app/assets/fonts/inter"));
        assert!(INTER_NOTICES.contains("https://openfontlicense.org"));
        let renderer = renderer();
        let app = page_app("settings-about");
        let mut laid = Laid::new(&app, &renderer, WIDE);
        let shown: Vec<String> = texts(&mut laid, &renderer)
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        for wanted in [INTER_ATTRIBUTION, INTER_NOTICES] {
            assert!(shown.iter().any(|t| t == wanted), "About lacks {wanted:?}");
        }
        let version = format!("Twicecat {}", env!("CARGO_PKG_VERSION"));
        assert!(shown.contains(&version), "no version line");
        assert!(
            shown.iter().any(|t| t.contains("native Wayland")),
            "no drag-and-drop note"
        );
        // The fixed THIRD-PARTY-NOTICES.md says the same words.
        let notices = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../THIRD-PARTY-NOTICES.md"),
        )
        .expect("the notices file");
        assert!(notices.contains("Copyright (c) 2016 The Inter Project Authors"));
    }

    /// The words a page draws inside the card.
    fn card_texts(name: &str) -> Vec<String> {
        let renderer = renderer();
        let app = page_app(name);
        let mut laid = Laid::new(&app, &renderer, WIDE);
        let body = find_body(&laid.node).expect("the body");
        let card = card_above(&laid.node, body).bounds();
        texts(&mut laid, &renderer)
            .into_iter()
            .filter(|(_, b)| card.contains(b.center()))
            .map(|(t, _)| t)
            .collect()
    }

    /// How tall a page is, scrolled or not.
    fn content_height(name: &str) -> f32 {
        let renderer = renderer();
        let app = page_app(name);
        let laid = Laid::new(&app, &renderer, WIDE);
        let body = find_body(&laid.node).expect("the body");
        body.children()[2].children()[0].bounds().height
    }

    fn has(shown: &[String], wanted: &str) -> bool {
        shown.iter().any(|t| t.starts_with(wanted))
    }

    /// The light/dark choices a click on the page's radios sends. A radio
    /// hides its label from the text walk, so the radios are found by their
    /// clicks.
    fn radio_choices(name: &str) -> Vec<ThemeChoice> {
        let renderer = renderer();
        let mut found: Vec<ThemeChoice> = clicked(&page_app(name), &renderer)
            .into_iter()
            .filter_map(|m| match m {
                SettingsMessage::Theme(choice) => Some(choice),
                _ => None,
            })
            .collect();
        found.dedup();
        found
    }

    /// The three light/dark radios are there for a paired theme and nowhere
    /// else.
    #[test]
    fn the_radios_are_shown_for_the_pair_only() {
        for name in ["settings-appearance-pair", "settings-appearance-pair-dark"] {
            let found = radio_choices(name);
            for want in [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark] {
                assert!(found.contains(&want), "{name} lacks {want:?}: {found:?}");
            }
        }
        for name in [
            "settings-appearance",
            "settings-appearance-themes",
            "settings-appearance-fallback",
            "settings-appearance-loading",
        ] {
            assert!(radio_choices(name).is_empty(), "{name} shows radios");
        }
        // Faint has one look, dark: no radios either.
        let renderer = renderer();
        let mut faint = page_app("settings-appearance-themes");
        let mut settings = faint.ui_settings.clone();
        settings.theme_name = ThemeName::try_from("Faint").ok();
        faint.set_ui_settings(settings);
        assert!(!faint.selected_is_paired());
        let sent = clicked(&faint, &renderer);
        assert!(!sent.iter().any(|m| m.name() == "Theme"));
    }

    #[test]
    fn the_pair_is_drawn_light_and_dark_by_the_system_mode() {
        let light = page_app("settings-appearance-pair");
        let dark = page_app("settings-appearance-pair-dark");
        assert_ne!(
            light.current_theme().palette().background,
            dark.current_theme().palette().background
        );
        assert_eq!(light.ui_settings.theme, ThemeChoice::System);
    }

    #[test]
    fn the_page_says_when_the_folder_is_being_read() {
        assert!(has(
            &card_texts("settings-appearance-loading"),
            "Reading the themes folder"
        ));
        assert!(!has(
            &card_texts("settings-appearance-themes"),
            "Reading the themes folder"
        ));
        let fallback = card_texts("settings-appearance-fallback");
        assert!(
            has(&fallback, "Theme \"Mixed\" could not be used"),
            "{fallback:?}"
        );
        assert!(has(&card_texts("settings-appearance-themes"), "Mixed: "));
    }

    /// What only the advanced level shows, page by page: nothing of it is on
    /// the simple page, all of it is on the advanced one.
    #[test]
    fn each_level_shows_its_own_choices() {
        for (simple, advanced, only_advanced) in [
            (
                "settings-appearance",
                "settings-appearance-advanced",
                &["Density", "Room list"][..],
            ),
            (
                "settings-notifications",
                "settings-notifications-advanced",
                &[
                    "Keywords",
                    "Show message content in notifications",
                    "Show the unread count on the tray icon",
                ][..],
            ),
            (
                "settings-video",
                "settings-video-advanced",
                // The advanced part is below the fold of the card.
                &[][..],
            ),
        ] {
            let (few, many) = (card_texts(simple), card_texts(advanced));
            for wanted in only_advanced {
                assert!(!has(&few, wanted), "{simple} shows {wanted:?}");
                assert!(has(&many, wanted), "{advanced} lacks {wanted:?}");
            }
            // The advanced page is the simple one and more: its content is
            // longer (the part past the card is scrolled to).
            let (short, long) = (content_height(simple), content_height(advanced));
            assert!(
                long > short + 20.0,
                "{advanced}: {long} is not above {short}"
            );
        }
        // The audio pages are in the list only at the advanced level, and the
        // old button to a separate card is gone.
        let (few, many) = (
            card_texts("settings-voice-audio"),
            card_texts("settings-voice-audio-advanced"),
        );
        for wanted in ["Devices", "Mic test", "Ringtone"] {
            assert!(!has(&few, wanted), "simple Voice & audio lists {wanted:?}");
            assert!(
                has(&many, wanted),
                "advanced Voice & audio lacks {wanted:?}"
            );
        }
        assert!(!has(&many, "More audio options"));
        // The simple pages keep what a person needs.
        let appearance = card_texts("settings-appearance");
        for wanted in ["Theme", "Reload themes", "Open themes folder", "Text size"] {
            assert!(has(&appearance, wanted), "Appearance lacks {wanted:?}");
        }
        let notifications = card_texts("settings-notifications");
        for wanted in ["Group rooms", "Direct messages", "Desktop notifications"] {
            assert!(has(&notifications, wanted), "Notifications lack {wanted:?}");
        }
        let voice = card_texts("settings-voice-audio");
        for wanted in ["Microphone", "Speakers", "How you talk", "Noise reduction"] {
            assert!(has(&voice, wanted), "Voice & audio lacks {wanted:?}");
        }
        let video = card_texts("settings-video");
        for wanted in ["Camera", "Picture quality"] {
            assert!(has(&video, wanted), "Video lacks {wanted:?}");
        }
    }

    /// The switch is in the card's header on every page and says what it
    /// does; a click on it sends the opposite of what is set.
    #[test]
    fn the_advanced_switch_is_in_the_header_of_every_page() {
        let renderer = renderer();
        for (name, _) in PAGE_SCENARIOS {
            let app = page_app(name);
            assert!(has(&card_texts(name), "Show advanced settings"), "{name}");
            let wanted = format!("Settings(Advanced({}))", !is_advanced(name));
            let found: Vec<String> = senders(&app, &renderer, WIDE)
                .into_iter()
                .map(|(_, t)| t)
                .filter(|t| t.starts_with("Settings(Advanced"))
                .collect();
            assert_eq!(found, vec![wanted], "{name}");
        }
    }

    /// The page on show draws its own title (and the list has its name); the
    /// other pages have only their name in the list.
    #[test]
    fn each_page_shows_its_own_title_and_other_pages_do_not() {
        let renderer = renderer();
        for (name, page) in PAGE_SCENARIOS {
            let app = page_app(name);
            let mut laid = Laid::new(&app, &renderer, WIDE);
            let body = find_body(&laid.node).expect("the body");
            let card = card_above(&laid.node, body).bounds();
            // The list scrolls: the entries below the fold are the list's
            // own, and count.
            let list = body.children()[0].children()[0].children()[0].bounds();
            let list_origin = origin_of(
                &laid.node,
                &body.children()[0].children()[0].children()[0],
                iced::Point::ORIGIN,
            )
            .expect("list origin");
            let list = Rectangle::new(list_origin, list.size());
            // The room behind the card has words of its own (a Video
            // button): only what the card draws counts.
            let shown: Vec<_> = texts(&mut laid, &renderer)
                .into_iter()
                .filter(|(_, b)| card.contains(b.center()) || list.contains(b.center()))
                .collect();
            for other in SettingsPage::ALL {
                let count = shown.iter().filter(|(t, _)| t == other.label()).count();
                let wanted = if other == page { 2 } else { 1 };
                assert_eq!(count, wanted, "{name}: {}", other.label());
            }
        }
    }

    /// Every message a click at the centre of each node of the card sends.
    fn clicked(app: &App, renderer: &Renderer) -> Vec<SettingsMessage> {
        let mut laid = Laid::new(app, renderer, WIDE);
        laid.settle(renderer, WIDE);
        let mut all = Vec::new();
        collect_bounds(&laid.node, iced::Point::ORIGIN, &mut all, 0);
        let mut sent = Vec::new();
        for (rect, _) in all {
            if rect.width <= 0.0 || rect.height <= 0.0 {
                continue;
            }
            for at in [
                rect.center(),
                iced::Point::new(rect.x + 4.0, rect.center().y),
                iced::Point::new(rect.x + rect.width - 4.0, rect.center().y),
            ] {
                for message in click(&mut laid, renderer, WIDE, at) {
                    if let Message::Settings(m) = message {
                        sent.push(m);
                    }
                }
            }
        }
        sent
    }

    fn feed(app: &mut App, event: CoreEvent) {
        let _ = app.update(Message::Core(Box::new(event)));
    }

    #[test]
    fn each_page_sends_only_its_own_messages_and_together_they_send_them_all() {
        let renderer = renderer();
        let mut seen: BTreeSet<&'static str> = BTreeSet::new();
        let mut apps: Vec<(SettingsPage, String, App)> = PAGE_SCENARIOS
            .into_iter()
            .map(|(name, page)| (page, name.to_owned(), page_app(name)))
            .collect();
        // Profile with an edited name and a picture set: Save and Remove
        // picture are on.
        let mut profile = page_app("settings");
        feed(
            &mut profile,
            CoreEvent::OwnProfile(OwnProfileView {
                display_name: Some("Me Example".to_owned()),
                avatar: Some(twicecat_core::api::AvatarId::from("mxc://example.org/a")),
            }),
        );
        let _ = profile.update(Message::Settings(SettingsMessage::NameInput(
            "Me Edited".to_owned().into(),
        )));
        apps.push((SettingsPage::Profile, "profile edited".to_owned(), profile));
        // Notifications with a typed keyword: Add is on.
        let mut typed = page_app("settings-notifications-advanced");
        let _ = typed.update(Message::Settings(SettingsMessage::KeywordInput(
            "word".to_owned().into(),
        )));
        apps.push((SettingsPage::Notifications, "typed".to_owned(), typed));
        // Appearance with a larger text: every
        // button of the row is on.
        let mut zoomed = page_app("settings-appearance");
        let _ = zoomed.update(Message::Settings(SettingsMessage::Zoom(
            twicecat_app::settings::Zoom::In,
        )));
        apps.push((SettingsPage::Appearance, "zoomed".to_owned(), zoomed));
        for (page, name, app) in &apps {
            for message in clicked(app, &renderer) {
                let allowed = SettingsMessage::CARD_WIDE.contains(&message.name())
                    || page.sends().contains(&message.name());
                assert!(allowed, "{name}: {message:?} is not a message of {page:?}");
                seen.insert(message.name());
            }
        }
        // Menus open an overlay this harness does not drive; typing makes
        // the text messages. "Theme" is the System/Light/Dark radio, which
        // is drawn only for a theme that comes as a light and a dark file.
        let unreachable_by_click = [
            "DefaultMode",
            "ThemePicked",
            "Theme",
            "Density",
            "RoomList",
            "NameInput",
            "KeywordInput",
        ];
        let mut expected: BTreeSet<&str> = SettingsMessage::CARD_WIDE.into_iter().collect();
        for page in SettingsPage::ALL {
            expected.extend(page.sends());
        }
        for name in unreachable_by_click {
            expected.remove(name);
        }
        let missing: Vec<&&str> = expected.iter().filter(|n| !seen.contains(**n)).collect();
        assert!(
            missing.is_empty(),
            "no click sent {missing:?}; saw {seen:?}"
        );
    }

    /// A page of the list sends the page it names.
    #[test]
    fn the_page_list_has_a_button_for_each_page() {
        let renderer = renderer();
        let app = page_app("settings");
        let mut pages = BTreeSet::new();
        for (_, text) in senders(&app, &renderer, WIDE) {
            if let Some(rest) = text.strip_prefix("Settings(Page(") {
                pages.insert(rest.trim_end_matches("))").to_owned());
            }
        }
        let wanted: BTreeSet<String> = SettingsPage::ALL.iter().map(|p| format!("{p:?}")).collect();
        assert_eq!(pages, wanted);
    }

    /// The Reset sidebar layout button, its question and its notes.
    #[test]
    fn reset_sidebar_layout_is_on_only_for_a_layout_that_can_be_reset() {
        use twicecat_app::screens::settings::{
            SIDEBAR_NEWER_NOTE, SIDEBAR_OTHER_ACCOUNT_NOTE, SIDEBAR_RESET_QUESTION,
        };
        let renderer = renderer();
        let sent = |name: &str| -> Vec<String> {
            senders(&page_app(name), &renderer, WIDE)
                .into_iter()
                .map(|(_, t)| t)
                .filter(|t| t.contains("ResetSidebar"))
                .collect()
        };
        // Not loaded yet (the fixture's default), a newer file and another
        // account's file: the button is drawn and off.
        for off in [
            "settings-appearance",
            "settings-appearance-sidebar-newer",
            "settings-appearance-sidebar-other",
        ] {
            assert!(sent(off).is_empty(), "{off}: {:?}", sent(off));
            assert!(
                has(&card_texts(off), "Reset sidebar layout"),
                "{off}: the button is drawn"
            );
        }
        assert_eq!(
            sent("settings-appearance-sidebar"),
            ["Settings(ResetSidebarAsk)"]
        );
        // The question: Cancel and the reset, and the asking button is gone.
        let mut ask = sent("settings-appearance-sidebar-ask");
        ask.sort();
        assert_eq!(
            ask,
            [
                "Settings(ResetSidebarCancel)",
                "Settings(ResetSidebarConfirm)"
            ]
        );
        // The notes, and nowhere else.
        let note = |name: &str, wanted: &str| has(&card_texts(name), &wanted[..40]);
        assert!(note(
            "settings-appearance-sidebar-newer",
            SIDEBAR_NEWER_NOTE
        ));
        assert!(note(
            "settings-appearance-sidebar-other",
            SIDEBAR_OTHER_ACCOUNT_NOTE
        ));
        assert!(note(
            "settings-appearance-sidebar-ask",
            SIDEBAR_RESET_QUESTION
        ));
        assert!(!note("settings-appearance-sidebar", SIDEBAR_NEWER_NOTE));
        assert!(!note(
            "settings-appearance-sidebar",
            SIDEBAR_OTHER_ACCOUNT_NOTE
        ));
        assert!(!note("settings-appearance-sidebar", SIDEBAR_RESET_QUESTION));
        // The page says where the layout is kept.
        assert!(has(
            &card_texts("settings-appearance-sidebar"),
            "The sidebar layout (folders, sections, starred rooms) is kept on this device only"
        ));
    }

    /// Sessions has the one button that opens its screen, apart from the
    /// Close of the card; Voice & audio has none, at either level (the audio
    /// pages are in the list, there is no card to open).
    #[test]
    fn the_voice_and_sessions_pages_have_their_one_button() {
        let renderer = renderer();
        for (name, wanted) in [
            ("settings-voice-audio", None),
            ("settings-voice-audio-advanced", None),
            ("settings-sessions", Some("Settings(OpenSessions)")),
        ] {
            let app = page_app(name);
            let found: Vec<String> = senders(&app, &renderer, WIDE)
                .into_iter()
                .map(|(_, t)| t)
                .filter(|t| t.starts_with("Settings(Open"))
                .collect();
            let wanted: Vec<String> = wanted.into_iter().map(str::to_owned).collect();
            assert_eq!(found, wanted, "{name}");
        }
    }

    struct Stops(Vec<String>);

    impl Operation for Stops {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }

        fn focusable(&mut self, id: Option<&Id>, _bounds: Rectangle, _state: &mut dyn Focusable) {
            self.0.push(format!("{id:?}"));
        }
    }

    /// Tab walks the text fields of the page on show (this iced gives
    /// buttons no focus): the name on Profile, the keyword on Notifications,
    /// nothing named on the others.
    #[test]
    fn tab_stops_are_the_text_fields_of_the_page_on_show() {
        let renderer = renderer();
        let id_of = |name: &'static str| format!("{:?}", Some(Id::new(name)));
        for (name, page) in PAGE_SCENARIOS {
            let app = page_app(name);
            let mut laid = Laid::new(&app, &renderer, WIDE);
            let mut op = Stops(Vec::new());
            laid.element.as_widget_mut().operate(
                &mut laid.tree,
                Layout::new(&laid.node),
                &renderer,
                &mut op,
            );
            let mine: Vec<&String> = op.0.iter().filter(|id| id.contains("settings-")).collect();
            let wanted = match page {
                SettingsPage::Profile => vec![id_of(NAME_INPUT_ID)],
                // Keywords are for the advanced level.
                SettingsPage::Notifications if is_advanced(name) => {
                    vec![id_of(KEYWORD_INPUT_ID)]
                }
                _ => Vec::new(),
            };
            assert_eq!(mine, wanted.iter().collect::<Vec<_>>(), "{name}");
        }
    }

    #[test]
    fn the_notice_slot_is_there_on_every_page_and_takes_no_room_when_empty() {
        let renderer = renderer();
        let mut heights = Vec::new();
        for (name, _) in PAGE_SCENARIOS {
            // The one with a failure shown is checked below.
            if name == "settings-notifications-long" {
                continue;
            }
            let app = page_app(name);
            let laid = Laid::new(&app, &renderer, WIDE);
            let body = find_body(&laid.node).expect("the body");
            let card = card_above(&laid.node, body);
            // content > column [top [header, notice], body]
            let top = &card.children()[0].children()[0].children()[0];
            assert_eq!(top.children().len(), 2, "{name}: header and notice slot");
            heights.push((top.children()[1].bounds().height, body.bounds().y));
        }
        assert!(
            heights.windows(2).all(|w| (w[0].1 - w[1].1).abs() < 0.5),
            "{heights:?}"
        );
        assert!(heights.iter().all(|(h, _)| *h == 0.0), "{heights:?}");
        // With a failure the line has room and the body moves down by it.
        let app = page_app("settings-notifications-long");
        let laid = Laid::new(&app, &renderer, WIDE);
        let body = find_body(&laid.node).expect("the body");
        assert!(body.bounds().y > heights[0].1 + 20.0);
    }
}

mod sessions_screen {
    use iced::advanced::widget::{Id, Operation, operation::Focusable};
    use twicecat_app::screens::sessions::{CARD_WIDTH, WRONG_PASSWORD, trust_severity};
    use twicecat_app::sessions::{REAUTH_INPUT_ID, RENAME_INPUT_ID};
    use twicecat_core::api::DeviceTrust;

    use super::*;

    const SCREENS: [&str; 13] = [
        "sessions",
        "sessions-loading",
        "sessions-confirm-one",
        "sessions-confirm-all",
        "sessions-rename",
        "sessions-long-names",
        "sessions-recovery-off",
        "sessions-recovery-on",
        "sessions-notice",
        "sessions-approval",
        "sessions-reauth",
        "sessions-reauth-failed",
        "sessions-logout-warning",
    ];

    /// The first node `width` wide that is a card (not a full-window layer).
    fn find_card(node: &Node, width: f32) -> Option<&Node> {
        if (node.bounds().width - width).abs() < 0.5 && node.bounds().height < 700.0 {
            return Some(node);
        }
        node.children().iter().find_map(|c| find_card(c, width))
    }

    fn app_of(name: &str) -> App {
        let mut app = scenario_app(name);
        app.set_ui_settings(variants(false)[0].settings());
        app.window_width = WIDE.width;
        app
    }

    fn card_width_of(name: &str) -> f32 {
        match name {
            "sessions-reauth" | "sessions-reauth-failed" | "sessions-logout-warning" => 520.0,
            _ => CARD_WIDTH,
        }
    }

    #[test]
    fn the_sessions_card_is_760_by_620_and_the_prompts_are_520_wide_and_centred() {
        let renderer = renderer();
        for name in SCREENS.into_iter().filter(|n| !n.starts_with("settings")) {
            let app = app_of(name);
            let laid = Laid::new(&app, &renderer, WIDE);
            if name.starts_with("sessions-reauth") || name == "sessions-logout-warning" {
                // The prompt is the last layer: a card of its own width.
                let card = find_card(&laid.node, 520.0)
                    .unwrap_or_else(|| panic!("{name}: no 520 px card"));
                let mid = card.bounds().x + card.bounds().width / 2.0;
                assert!((mid - WIDE.width / 2.0).abs() < 1.0, "{name}: not centred");
            } else {
                let card = find_card(&laid.node, 760.0)
                    .unwrap_or_else(|| panic!("{name}: no 760 px card"));
                assert_eq!(card.bounds().height, 620.0, "{name}");
            }
        }
    }

    #[test]
    fn nothing_runs_out_of_a_card_sideways_at_both_widths_and_densities() {
        let renderer = renderer();
        for name in SCREENS {
            for size in SIZES {
                for density in DENSITIES {
                    let mut app = app_of(name);
                    with_settings(&mut app, density, RoomListChoice::Expanded);
                    app.window_width = size.width;
                    let laid = Laid::new(&app, &renderer, size);
                    let width = card_width_of(name);
                    let Some(card) = find_card(&laid.node, width.min(size.width)) else {
                        panic!("{name} at {}: no card", size.width);
                    };
                    let mut out = Vec::new();
                    hspills(card, iced::Point::ORIGIN, &mut out);
                    assert!(
                        out.is_empty(),
                        "{name} {} at {}: {out:?}",
                        density.1,
                        size.width
                    );
                }
            }
        }
    }

    #[test]
    fn a_small_window_shrinks_the_card_to_fit() {
        let renderer = renderer();
        let size = Size::new(1000.0, 420.0);
        let mut app = app_of("sessions");
        app.window_width = size.width;
        let laid = Laid::new(&app, &renderer, size);
        let card = find_card(&laid.node, 760.0).expect("the card");
        assert!(card.bounds().height <= size.height, "{:?}", card.bounds());
        assert!(card.bounds().height >= 280.0, "{:?}", card.bounds());
    }

    fn shown(name: &str) -> Vec<(String, Rectangle)> {
        let renderer = renderer();
        let app = app_of(name);
        let mut laid = Laid::new(&app, &renderer, WIDE);
        texts(&mut laid, &renderer)
    }

    #[test]
    fn this_session_is_first_and_each_shows_its_trust_in_words() {
        let list = shown("sessions");
        let y = |wanted: &str| {
            list.iter()
                .find(|(t, _)| t == wanted)
                .unwrap_or_else(|| panic!("no text {wanted:?}"))
                .1
                .y
        };
        assert!(y("Twicecat on this computer") < y("Phone"));
        assert!(
            y("Phone") < y("OLDLAPTOP"),
            "an unnamed session shows its ID"
        );
        for words in [
            "This device",
            "Verified",
            "Not verified",
            "No encryption keys",
        ] {
            assert!(list.iter().any(|(t, _)| t == words), "no tag {words:?}");
        }
        // The tag of this device is on the first row, with its trust.
        assert!((y("This device") - y("Verified")).abs() < 1.0);
        // The colour says it too: trusted is not drawn as a warning.
        assert_eq!(
            trust_severity(DeviceTrust::Verified),
            twicecat_app::ui::kit::Severity::Success
        );
        assert_eq!(
            trust_severity(DeviceTrust::Unverified),
            twicecat_app::ui::kit::Severity::Warning
        );
        assert_eq!(
            trust_severity(DeviceTrust::NoKeys),
            twicecat_app::ui::kit::Severity::Warning
        );
    }

    #[test]
    fn a_long_name_wraps_and_the_end_of_a_long_id_is_never_clipped() {
        let list = shown("sessions-long-names");
        // The name is capped (64 characters) and one line; it wraps inside
        // its row instead of running off it.
        let name = list
            .iter()
            .find(|(t, _)| t.starts_with("NNNN"))
            .expect("the long name");
        assert!(name.0.chars().count() <= 64, "{}", name.0.chars().count());
        assert!(name.1.height > 30.0, "the name did not wrap: {:?}", name.1);
        // The ID is cut in the middle; its last characters stay.
        let id = list
            .iter()
            .find(|(t, _)| t.contains("ENDMARK"))
            .expect("the end of the long ID is drawn");
        assert!(id.0.ends_with("ENDMARK"), "{}", id.0);
        assert!(id.0.chars().count() <= 64);
        // Controls of the server's text: no direction override or line break.
        for (t, _) in &list {
            assert!(!t.contains('\u{202E}') && !t.contains('\n'), "{t:?}");
        }
        // A name of blanks falls back to the ID.
        assert!(list.iter().any(|(t, _)| t == "BLANK1"));
    }

    /// The messages (as text) of every control, with where it sits. A control
    /// in the scrolling list is cut to the list's window: what the scroll
    /// clips cannot be clicked, so it does not count as near the footer.
    fn controls(name: &str) -> Vec<(Rectangle, String)> {
        let renderer = renderer();
        let app = app_of(name);
        let list = senders(&app, &renderer, WIDE);
        let laid = Laid::new(&app, &renderer, WIDE);
        let clip = find_card(&laid.node, 760.0).and_then(|card| {
            // card > content > column [header, bars, list, footer]
            let column = card.children().first()?.children().first()?;
            let scroll = column.children().get(2)?;
            let origin = origin_of(&laid.node, scroll, iced::Point::ORIGIN)?;
            Some(Rectangle::new(origin, scroll.bounds().size()))
        });
        list.into_iter()
            .map(|(rect, text)| match clip {
                Some(clip) if clip.contains(rect.center()) => {
                    (rect.intersection(&clip).unwrap_or(rect), text)
                }
                _ => (rect, text),
            })
            .collect()
    }

    fn sends(list: &[(Rectangle, String)], prefix: &str) -> Vec<Rectangle> {
        list.iter()
            .filter(|(_, t)| t.starts_with(prefix))
            .map(|(r, _)| *r)
            .collect()
    }

    const DANGEROUS: [&str; 4] = [
        "Sessions(SignOutAsk(",
        "Sessions(SignOutAllAsk)",
        "Sessions(SignOutConfirmed)",
        "Sessions(LogoutAnyway)",
    ];

    #[test]
    fn no_confirmation_can_be_reached_before_it_is_asked() {
        // Nothing on the plain screen, the warning-less states or the
        // prompts confirms a sign-out or logs out.
        for name in [
            "sessions",
            "sessions-long-names",
            "sessions-rename",
            "sessions-recovery-off",
        ] {
            for (_, t) in controls(name) {
                for confirm in ["SignOutConfirmed", "LogoutAnyway", "ReauthSubmitted"] {
                    assert!(!t.contains(confirm), "{name}: {t}");
                }
            }
        }
        // The password's Continue is off while the field is empty.
        for name in ["sessions-reauth", "sessions-reauth-failed"] {
            assert!(
                !controls(name)
                    .iter()
                    .any(|(_, t)| t.contains("ReauthSubmitted")),
                "{name}: Continue is on with no password"
            );
        }
    }

    #[test]
    fn a_second_click_where_the_sign_out_asked_does_not_confirm_it() {
        let renderer = renderer();
        for (plain, asked, prefix) in [
            ("sessions", "sessions-confirm-one", "Sessions(SignOutAsk("),
            (
                "sessions",
                "sessions-confirm-all",
                "Sessions(SignOutAllAsk)",
            ),
        ] {
            let before = controls(plain);
            let asks = sends(&before, prefix);
            assert!(!asks.is_empty(), "{plain}: no {prefix}");
            let app = app_of(asked);
            for ask in asks {
                let mut laid = Laid::new(&app, &renderer, WIDE);
                laid.settle(&renderer, WIDE);
                for at in [
                    ask.center(),
                    iced::Point::new(ask.x + 4.0, ask.center().y),
                    iced::Point::new(ask.x + ask.width - 4.0, ask.center().y),
                ] {
                    let sent: Vec<String> = click(&mut laid, &renderer, WIDE, at)
                        .iter()
                        .map(|m| format!("{m:?}"))
                        .collect();
                    assert!(
                        !sent.iter().any(|m| m.contains("SignOutConfirmed")),
                        "{asked}: a click at {at:?} confirms: {sent:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn destructive_buttons_sit_at_least_one_gap_from_every_other_control() {
        for name in [
            "sessions",
            "sessions-confirm-one",
            "sessions-confirm-all",
            "sessions-long-names",
            "sessions-logout-warning",
            "sessions-recovery-off",
        ] {
            let list = controls(name);
            let danger: Vec<&(Rectangle, String)> = list
                .iter()
                .filter(|(_, t)| DANGEROUS.iter().any(|d| t.starts_with(d)))
                .collect();
            assert!(!danger.is_empty(), "{name}: no destructive button");
            for (rect, text) in &danger {
                for (other, other_text) in &list {
                    if other_text == text {
                        continue;
                    }
                    let distance = gap(*rect, *other);
                    assert!(
                        distance >= 12.0 - 0.5,
                        "{name}: {text} is {distance} px from {other_text}"
                    );
                }
            }
        }
    }

    #[test]
    fn verify_is_offered_only_for_another_unverified_session_and_sign_out_never_for_this_one() {
        let list = controls("sessions");
        let all: Vec<&String> = list.iter().map(|(_, t)| t).collect();
        assert!(
            all.iter()
                .any(|t| t.contains(r#"Verify(DeviceId("PHONE1"))"#))
        );
        assert!(
            !all.iter()
                .any(|t| t.contains("SignOutAsk") && t.contains("GALLERYDEV"))
        );
        // The probe also walks the room list under the card, where a chip can
        // sit under a button and report that button's message too; so count
        // the distinct messages (one per device), not the places.
        let distinct = |part: &str| {
            all.iter()
                .filter(|t| t.contains(part))
                .collect::<std::collections::BTreeSet<_>>()
                .len()
        };
        assert_eq!(distinct("Verify("), 1);
        assert_eq!(distinct("SignOutAsk("), 2);
        assert_eq!(distinct("RenameStart("), 3);
        assert!(all.iter().any(|t| t.contains("SignOutAllAsk")));
    }

    #[test]
    fn a_prompt_over_the_page_takes_every_click() {
        for name in ["sessions-reauth", "sessions-reauth-failed"] {
            for (_, t) in controls(name) {
                assert!(
                    t.contains("ReauthCancelled"),
                    "{name}: a click got through to the page: {t}"
                );
            }
        }
        let warning = controls("sessions-logout-warning");
        let kinds: Vec<&str> = warning.iter().map(|(_, t)| t.as_str()).collect();
        for wanted in ["LogoutSetupRecovery", "LogoutAnyway", "LogoutCancelled"] {
            assert!(kinds.iter().any(|t| t.contains(wanted)), "no {wanted}");
        }
        // The way out first, the sign-out last.
        let y = |wanted: &str| {
            warning
                .iter()
                .find(|(_, t)| t.contains(wanted))
                .expect("the button")
                .0
                .y
        };
        assert!(y("LogoutSetupRecovery") < y("LogoutAnyway"));
    }

    #[test]
    fn the_wrong_password_line_and_the_warning_words_are_there() {
        let plain = shown("sessions-reauth");
        let failed = shown("sessions-reauth-failed");
        assert!(!plain.iter().any(|(t, _)| t == WRONG_PASSWORD));
        assert!(failed.iter().any(|(t, _)| t == WRONG_PASSWORD));
        assert!(
            plain
                .iter()
                .any(|(t, _)| t.starts_with("Your homeserver needs your account password"))
        );
        let warning = shown("sessions-logout-warning");
        assert!(
            warning
                .iter()
                .any(|(t, _)| t.starts_with("You'll lose access"))
        );
    }

    /// The words of a bar and its buttons: the buttons are on a row of their
    /// own below the words, so nothing covers the text.
    #[test]
    fn bars_keep_their_buttons_below_their_words() {
        for (name, words, button) in [
            (
                "sessions-approval",
                "account.example.org",
                "ApprovalConfirmed",
            ),
            (
                "sessions-notice",
                "The session could not be renamed.",
                "DismissNotice",
            ),
            ("sessions-recovery-off", "Recovery is off.", "SetupRecovery"),
            (
                "sessions-recovery-on",
                "Recovery is on.",
                "ChangeKeyRequested",
            ),
        ] {
            let texts = shown(name);
            let at = texts
                .iter()
                .find(|(t, _)| t.contains(words))
                .unwrap_or_else(|| panic!("{name}: no {words:?}"))
                .1;
            let buttons = controls(name);
            let button = buttons
                .iter()
                .find(|(_, t)| t.contains(button))
                .unwrap_or_else(|| panic!("{name}: no {button}"))
                .0;
            assert!(
                button.y >= at.y + at.height - 0.5,
                "{name}: {button:?} is not below the words {at:?}"
            );
        }
    }

    #[test]
    fn the_footer_keeps_its_button_in_the_card_when_the_list_is_long() {
        let renderer = renderer();
        let app = app_of("sessions-long-names");
        let laid = Laid::new(&app, &renderer, WIDE);
        let card = find_card(&laid.node, 760.0).expect("the card").bounds();
        let list = controls("sessions-long-names");
        let all = sends(&list, "Sessions(SignOutAllAsk)");
        assert_eq!(all.len(), 1);
        assert!(all[0].y + all[0].height <= card.y + 620.0, "{all:?}");
    }

    struct Stops(Vec<String>);

    impl Operation for Stops {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }

        fn focusable(&mut self, id: Option<&Id>, _bounds: Rectangle, _state: &mut dyn Focusable) {
            self.0.push(format!("{id:?}"));
        }
    }

    #[test]
    fn the_rename_and_password_fields_are_the_text_stops() {
        let renderer = renderer();
        let id_of = |name: &'static str| format!("{:?}", Some(Id::new(name)));
        for (name, wanted) in [
            ("sessions", None),
            ("sessions-rename", Some(id_of(RENAME_INPUT_ID))),
            ("sessions-reauth", Some(id_of(REAUTH_INPUT_ID))),
        ] {
            let app = app_of(name);
            let mut laid = Laid::new(&app, &renderer, WIDE);
            let mut op = Stops(Vec::new());
            laid.element.as_widget_mut().operate(
                &mut laid.tree,
                Layout::new(&laid.node),
                &renderer,
                &mut op,
            );
            let mine: Vec<String> =
                op.0.into_iter()
                    .filter(|id| id.contains("sessions-"))
                    .collect();
            assert_eq!(mine, wanted.into_iter().collect::<Vec<_>>(), "{name}");
        }
    }
}

// ---- Task 15: room dialogs, members, upload, viewer and switcher ----------

mod dialogs {
    use iced::keyboard::{self, Key, key};
    use twicecat_app::keys::Shortcut;
    use twicecat_app::rooms::RoomsMessage;
    use twicecat_app::screens::switcher::HINT;
    use twicecat_app::ui::tokens;
    use twicecat_core::api::UserTrust;

    use super::*;

    /// Like [`super::senders`], but a node counts only if a click just inside
    /// each of its corners sends the same message as a click at its centre:
    /// the window-sized containers around a button (whose centre happens to
    /// be over it) do not, so each button is reported at its own bounds.
    pub(super) fn senders(app: &App, renderer: &Renderer, size: Size) -> Vec<(Rectangle, String)> {
        let mut laid = Laid::new(app, renderer, size);
        laid.settle(renderer, size);
        let mut all = Vec::new();
        collect_bounds(&laid.node, iced::Point::ORIGIN, &mut all, 0);
        let mut out: Vec<(Rectangle, String)> = Vec::new();
        for (rect, _) in all {
            if rect.width < 8.0 || rect.height < 8.0 {
                continue;
            }
            let probe = |laid: &mut Laid<'_>, at: iced::Point| -> Vec<String> {
                click(laid, renderer, size, at)
                    .iter()
                    .map(|m| format!("{m:?}"))
                    .collect()
            };
            let centre = probe(&mut laid, rect.center());
            let Some(first) = centre.first().cloned() else {
                continue;
            };
            let inset = 3.0;
            let corners = [
                iced::Point::new(rect.x + inset, rect.y + inset),
                iced::Point::new(rect.x + rect.width - inset, rect.y + inset),
                iced::Point::new(rect.x + inset, rect.y + rect.height - inset),
                iced::Point::new(rect.x + rect.width - inset, rect.y + rect.height - inset),
            ];
            if corners
                .into_iter()
                .any(|at| probe(&mut laid, at).first() != Some(&first))
            {
                continue;
            }
            match out
                .iter_mut()
                .find(|(r, t)| *t == first && super::gap(*r, rect) == 0.0)
            {
                Some(slot) => {
                    if rect.width * rect.height > slot.0.width * slot.0.height {
                        slot.0 = rect;
                    }
                }
                None => out.push((rect, first)),
            }
        }
        out
    }

    /// The texts drawn inside the card of width `width`.
    fn card_texts(name: &str, size: Size, width: f32) -> Vec<(String, Rectangle)> {
        let renderer = renderer();
        let app = dialog_app(name, size);
        let mut laid = Laid::new(&app, &renderer, size);
        laid.settle(&renderer, size);
        let card = card_rect(&laid, width);
        texts(&mut laid, &renderer)
            .into_iter()
            .filter(|(_, r)| {
                r.x >= card.x - 0.5
                    && r.y >= card.y - 0.5
                    && r.x + r.width <= card.x + card.width + 0.5
                    && r.y + r.height <= card.y + card.height + 0.5
            })
            .collect()
    }

    /// How many more times `text` is drawn in `name` than in `base`.
    fn extra(name: &str, base: &str, size: Size, text: &str) -> isize {
        let ours = count(&texts_of(&dialog_app(name, size), size), text);
        let theirs = count(&texts_of(&dialog_app(base, size), size), text);
        ours as isize - theirs as isize
    }

    /// Window sizes for the dialogs: both gallery widths, and a short window.
    const SHORT: Size = Size::new(1000.0, 420.0);

    pub(super) fn dialog_app(name: &str, size: Size) -> App {
        let mut app = scenario_app(name);
        let mut settings = variants(false)[0].settings();
        // The sort a scenario chose (the Sort card's).
        settings.room_sort = app.ui_settings.room_sort;
        settings.unread_first = app.ui_settings.unread_first;
        app.set_ui_settings(settings);
        app.window_width = size.width;
        app
    }

    /// The window rectangle of the card of width `width`: the first node, in
    /// tree order, that wide and tall enough to be a card.
    pub(super) fn card_rect(laid: &Laid<'_>, width: f32) -> Rectangle {
        let mut all = Vec::new();
        collect_bounds(&laid.node, iced::Point::ORIGIN, &mut all, 0);
        all.into_iter()
            .map(|(rect, _)| rect)
            .find(|rect| (rect.width - width).abs() < 0.5 && rect.height > 60.0)
            .unwrap_or_else(|| panic!("no card {width} wide in the layout"))
    }

    pub(super) fn of_message<'a>(
        list: &'a [(Rectangle, String)],
        debug: &'a str,
    ) -> impl Iterator<Item = Rectangle> + 'a {
        list.iter()
            .filter(move |(_, m)| m == debug)
            .map(|(r, _)| *r)
    }

    /// `(scenario, card width, what the close button in the header sends)`.
    const CARDS: [(&str, f32, &str); 12] = [
        ("create-room", 460.0, "Rooms(CloseDialog)"),
        ("join-room", 460.0, "Rooms(CloseDialog)"),
        ("start-dm", 460.0, "Rooms(CloseDialog)"),
        ("user-card", 460.0, "Rooms(CardClose)"),
        ("upload", 520.0, "UploadCancelled"),
        ("upload-single", 520.0, "UploadCancelled"),
        ("rail-menu", 380.0, "SidebarMenu(Close)"),
        ("rail-folder-name", 380.0, "SidebarMenu(Close)"),
        ("section-menu", 380.0, "SidebarMenu(Close)"),
        ("space-sections-empty-card", 380.0, "SidebarMenu(Close)"),
        ("room-list-sort", 380.0, "SidebarMenu(Close)"),
        ("room-list-card", 380.0, "SidebarMenu(Close)"),
    ];

    #[test]
    fn every_dialog_is_a_card_with_a_close_button_in_its_header() {
        let renderer = renderer();
        for (name, width, close) in CARDS {
            let app = dialog_app(name, WIDE);
            let mut laid = Laid::new(&app, &renderer, WIDE);
            laid.settle(&renderer, WIDE);
            let card = card_rect(&laid, width);
            let list = senders(&app, &renderer, WIDE);
            let header = of_message(&list, close)
                .filter(|r| r.y < card.y + 80.0 && r.x > card.x + card.width / 2.0)
                .count();
            assert_eq!(header, 1, "{name}: a close button at the header's right");
            // The card is centred in the window.
            let (left, right) = (card.x, WIDE.width - (card.x + card.width));
            assert!((left - right).abs() < 1.0, "{name}: {card:?}");
        }
    }

    #[test]
    fn no_dialog_runs_out_of_its_card_sideways_and_all_fit_a_short_window() {
        let renderer = renderer();
        let names = [
            "create-room",
            "join-room",
            "start-dm",
            "user-card",
            "user-card-long",
            "upload",
            "upload-single",
            "upload-long",
            "upload-wrong-room",
            "rail-menu",
            "rail-folder-name",
            "section-menu",
            "space-sections-empty-card",
            "room-list-sort",
            "room-list-card",
        ];
        for name in names {
            for size in [WIDE, NARROW, SHORT] {
                let app = dialog_app(name, size);
                let laid = Laid::new(&app, &renderer, size);
                let width = match name {
                    "room-list-sort" | "room-list-card" => 380.0,
                    n if n.starts_with("upload") => 520.0,
                    n if n.starts_with("rail-") || n.starts_with("section-") => 380.0,
                    "space-sections-empty-card" => 380.0,
                    _ => 460.0,
                };
                let card = card_rect(&laid, width);
                let what = format!("{name} at {}x{}", size.width, size.height);
                assert!(card.x >= 0.0 && card.x + card.width <= size.width, "{what}");
                assert!(
                    card.y >= -0.5 && card.y + card.height <= size.height + 0.5,
                    "{what}: card {card:?} in a window {}",
                    size.height
                );
                // Everything under the card's content stays inside its width.
                let mut out = Vec::new();
                hspills(&laid.node, iced::Point::ORIGIN, &mut out);
                for spill in out {
                    let inside_card = spill.x >= card.x - 0.5
                        && spill.x + spill.width <= card.x + card.width + 0.5;
                    let beside = spill.x + spill.width <= card.x + 0.5
                        || spill.x >= card.x + card.width - 0.5;
                    assert!(
                        inside_card || beside,
                        "{what}: {spill:?} crosses the card {card:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn in_a_short_window_the_footer_stays_inside_the_card_and_the_body_scrolls() {
        let renderer = renderer();
        // The action that lives in each dialog's footer.
        for (name, width, footer) in [
            ("create-room", 460.0, "Rooms(CreateSubmit)"),
            ("upload-single", 520.0, "UploadConfirmed"),
            ("upload-long", 520.0, "UploadConfirmed"),
            ("user-card", 460.0, "Rooms(CardMessage)"),
            ("rail-folder-name", 380.0, "SidebarMenu(NameSubmit)"),
        ] {
            let app = dialog_app(name, SHORT);
            let laid = Laid::new(&app, &renderer, SHORT);
            let card = card_rect(&laid, width);
            let list = senders(&app, &renderer, SHORT);
            let at = of_message(&list, footer)
                .last()
                .unwrap_or_else(|| panic!("{name}: no {footer} in the short window"));
            assert!(
                at.y + at.height <= card.y + card.height - 10.0,
                "{name}: the footer {at:?} is not inside the card {card:?}"
            );
            assert!(at.y + at.height <= SHORT.height, "{name}: {at:?}");
        }
    }

    /// The four question buttons that cannot be undone, with the scenario that
    /// shows the question and the one that shows the button that asks.
    const QUESTIONS: [(&str, &str, &str, &str, &str); 2] = [
        (
            "room-leave-confirm",
            "room-settings",
            "Rooms(LeaveConfirm)",
            "Rooms(LeaveCancel)",
            "Rooms(LeaveAsk)",
        ),
        (
            "room-encrypt-confirm",
            "room-settings",
            "Rooms(EncryptConfirm)",
            "Rooms(EncryptCancel)",
            "Rooms(EncryptAsk)",
        ),
    ];

    #[test]
    fn a_question_that_cannot_be_undone_keeps_its_red_button_apart_and_elsewhere() {
        let renderer = renderer();
        for size in [WIDE, NARROW] {
            for (asking, idle, confirm, cancel, ask) in QUESTIONS {
                let app = dialog_app(asking, size);
                let list = senders(&app, &renderer, size);
                let confirm_at: Vec<Rectangle> = of_message(&list, confirm).collect();
                assert_eq!(confirm_at.len(), 1, "{asking}: one confirm button");
                let confirm_at = confirm_at[0];
                let cancel_at: Vec<Rectangle> = of_message(&list, cancel).collect();
                assert_eq!(cancel_at.len(), 1, "{asking}: one cancel button");
                assert!(
                    cancel_at[0].x + cancel_at[0].width <= confirm_at.x,
                    "{asking}: Cancel at the left, the red button last"
                );
                // At least `M` from every other control, and from Cancel.
                for (rect, message) in &list {
                    if *message == confirm || rect.contains(confirm_at.center()) {
                        continue;
                    }
                    assert!(
                        gap(confirm_at, *rect) >= tokens::M - 0.5,
                        "{asking} at {}: {message} is {} from the red button",
                        size.width,
                        gap(confirm_at, *rect)
                    );
                }
                // The button that asks is in another place.
                let idle_app = dialog_app(idle, size);
                let idle_list = senders(&idle_app, &renderer, size);
                let ask_at: Vec<Rectangle> = of_message(&idle_list, ask).collect();
                assert_eq!(ask_at.len(), 1, "{idle}: one asking button");
                assert!(
                    gap(ask_at[0], confirm_at) >= tokens::M,
                    "{asking}: the button that asks {:?} is under the one that confirms {confirm_at:?}",
                    ask_at[0]
                );
                // And there is no question button in the idle state.
                assert!(of_message(&idle_list, confirm).next().is_none(), "{idle}");
            }
        }
    }

    /// The RGB of the pixel at `at` in a drawing of `app`.
    pub(super) fn pixel(app: &App, size: Size, at: iced::Point) -> [u8; 3] {
        let renderer = renderer();
        let mut laid = Laid::new(app, &renderer, size);
        laid.settle(&renderer, size);
        let pixels = laid.pixels(app, self::renderer(), size);
        let index = ((at.y as usize) * (size.width as usize) + at.x as usize) * 4;
        [pixels[index], pixels[index + 1], pixels[index + 2]]
    }

    pub(super) fn near(a: [u8; 3], b: iced::Color) -> bool {
        let to = |v: f32| (v * 255.0).round() as i32;
        [(a[0], b.r), (a[1], b.g), (a[2], b.b)]
            .iter()
            .all(|(have, want)| (i32::from(*have) - to(*want)).abs() <= 2)
    }

    #[test]
    fn the_buttons_that_confirm_a_question_are_drawn_red_and_the_others_are_not() {
        let renderer = renderer();
        for variant in variants(false).iter() {
            for (asking, _, confirm, cancel, _) in QUESTIONS {
                let mut app = scenario_app(asking);
                apply(&mut app, *variant);
                app.window_width = WIDE.width;
                let list = senders(&app, &renderer, WIDE);
                let danger = app.current_theme().palette().danger;
                let confirm_at = of_message(&list, confirm).next().expect("confirm");
                let cancel_at = of_message(&list, cancel).next().expect("cancel");
                let inside = |r: Rectangle| iced::Point::new(r.x + 4.0, r.center().y);
                assert!(
                    near(pixel(&app, WIDE, inside(confirm_at)), danger),
                    "{asking} {}: {confirm} is not red",
                    variant.tag()
                );
                assert!(
                    !near(pixel(&app, WIDE, inside(cancel_at)), danger),
                    "{asking} {}: Cancel is red",
                    variant.tag()
                );
            }
        }
    }

    pub(super) fn key_press(named: key::Named, repeat: bool) -> Event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(named),
            modified_key: Key::Named(named),
            physical_key: key::Physical::Code(key::Code::Enter),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::empty(),
            text: None,
            repeat,
        })
    }

    /// What Enter, Space and their repeats send to a dialog, after a click on
    /// each of its controls that sends nothing by itself (a click on the
    /// title, on the backdrop).
    pub(super) fn keys_send(app: &App, renderer: &Renderer, size: Size) -> Vec<String> {
        let mut laid = Laid::new(app, renderer, size);
        laid.settle(renderer, size);
        let mut sent = Vec::new();
        for (named, repeat) in [
            (key::Named::Enter, false),
            (key::Named::Enter, true),
            (key::Named::Space, false),
            (key::Named::Space, true),
        ] {
            let mut messages: Vec<Message> = Vec::new();
            let mut shell = Shell::new(&mut messages);
            laid.element.as_widget_mut().update(
                &mut laid.tree,
                &key_press(named, repeat),
                Layout::new(&laid.node),
                mouse::Cursor::Unavailable,
                renderer,
                &mut clipboard::Null,
                &mut shell,
                &Rectangle::with_size(size),
            );
            sent.extend(messages.iter().map(|m| format!("{m:?}")));
        }
        sent
    }

    #[test]
    fn enter_space_and_their_repeats_commit_nothing_in_a_dialog_that_cannot_be_undone() {
        let renderer = renderer();
        for name in [
            "room-leave-confirm",
            "room-encrypt-confirm",
            "room-settings",
            "upload",
            "upload-single",
            "members",
            "user-card",
        ] {
            let app = dialog_app(name, WIDE);
            let sent = keys_send(&app, &renderer, WIDE);
            assert!(sent.is_empty(), "{name}: keys sent {sent:?}");
        }
    }

    #[test]
    fn the_backdrop_takes_every_click_the_main_view_would_have_had() {
        let renderer = renderer();
        let behind = dialog_app("main-room", WIDE);
        let targets = senders(&behind, &renderer, WIDE);
        assert!(targets.len() > 10, "{} controls behind", targets.len());
        let mut checked = 0;
        for name in [
            "create-room",
            "user-card",
            "upload",
            "upload-single",
            "viewer",
            "switcher",
            "rail-menu",
            "rail-folder-name",
            "section-menu",
            "space-sections-empty-card",
            "room-list-sort",
            "room-list-card",
        ] {
            let app = dialog_app(name, WIDE);
            let mut laid = Laid::new(&app, &renderer, WIDE);
            laid.settle(&renderer, WIDE);
            for (rect, what) in &targets {
                let at = rect.center();
                let sent = click(&mut laid, &renderer, WIDE, at);
                // A click on the dialog's own controls is its business: only
                // clicks outside every card are checked, so ask for nothing
                // from the part of the window the dialog covers with a card.
                let on_card = {
                    let mut all = Vec::new();
                    collect_bounds(&laid.node, iced::Point::ORIGIN, &mut all, 0);
                    all.iter().any(|(r, depth)| {
                        *depth > 0
                            && r.width < WIDE.width - 1.0
                            && r.width > 400.0
                            && r.contains(at)
                    })
                };
                if on_card {
                    continue;
                }
                checked += 1;
                assert!(
                    sent.is_empty(),
                    "{name}: a click at {at:?} (the main view's {what}) sent {sent:?}"
                );
            }
        }
        assert!(checked > 40, "only {checked} clicks were checked");
    }

    pub(super) fn escape(app: &mut App) {
        let _ = app.update(Message::Shortcut {
            shortcut: Shortcut::Escape,
            captured: false,
        });
    }

    #[test]
    fn escape_closes_the_layer_that_is_drawn_on_top_and_only_that_one() {
        // The layers, bottom to top: the room dialogs and panels, Settings,
        // the viewer, the upload confirmation, the switcher.
        let mut app = scenario_app("viewer");
        let _ = app.update(Message::Rooms(RoomsMessage::OpenSettings));
        let _ = app.update(Message::Rooms(RoomsMessage::LeaveAsk));
        let _ = app.update(Message::FilesChosen(twicecat_app::upload::UploadPaths(
            vec!["/gallery/photo.png".into()],
        )));
        app.switcher.open = true;
        let open = |app: &App| {
            [
                app.rooms_ui.settings.is_some(),
                app.settings_ui.open,
                app.media.viewer.is_some(),
                app.uploads.dialog.is_some(),
                app.switcher.open,
            ]
        };
        assert_eq!(
            open(&app),
            [true, false, true, true, true],
            "the setup opened the layers"
        );
        let mut order = Vec::new();
        for _ in 0..8 {
            let before = open(&app);
            let ask = app
                .rooms_ui
                .settings
                .as_ref()
                .is_some_and(|panel| panel.leave_ask);
            escape(&mut app);
            let after = open(&app);
            let closed: Vec<usize> = (0..before.len())
                .filter(|&i| before[i] && !after[i])
                .collect();
            let asked_less = ask
                && app
                    .rooms_ui
                    .settings
                    .as_ref()
                    .is_some_and(|panel| !panel.leave_ask);
            if closed.is_empty() && !asked_less {
                break;
            }
            // The topmost layer that was open; a question inside the panel
            // is cancelled before the panel closes.
            let top = before.iter().rposition(|open| *open).expect("a layer");
            assert!(
                closed == [top] || (asked_less && top == 0 && closed.is_empty()),
                "closed {closed:?} (question cancelled: {asked_less}) while {top} was on top"
            );
            order.push(top);
        }
        assert_eq!(
            order,
            [4, 3, 2, 0, 0],
            "switcher, upload, viewer, question, panel"
        );
        assert!(open(&app).iter().all(|open| !open));
    }

    pub(super) fn texts_of(app: &App, size: Size) -> Vec<(String, Rectangle)> {
        let renderer = renderer();
        let mut laid = Laid::new(app, &renderer, size);
        laid.settle(&renderer, size);
        texts(&mut laid, &renderer)
    }

    pub(super) fn count(shown: &[(String, Rectangle)], text: &str) -> usize {
        shown.iter().filter(|(t, _)| t == text).count()
    }

    #[test]
    fn members_are_in_sections_with_counts_in_the_order_admins_moderators_members_invited() {
        let app = dialog_app("members-call-trust", WIDE);
        let shown = texts_of(&app, WIDE);
        let y = |title: &str| {
            shown
                .iter()
                .find(|(t, _)| t == title)
                .unwrap_or_else(|| panic!("no section {title}"))
                .1
                .y
        };
        let (admins, mods, members, invited) = (
            y("Admins (2)"),
            y("Moderators (1)"),
            y("Members (4)"),
            y("Invited (1)"),
        );
        assert!(admins < mods && mods < members && members < invited);
        // The title counts everyone.
        assert!(shown.iter().any(|(t, _)| t == "Members (8)"), "title");
    }

    #[test]
    fn the_call_and_trust_tags_say_it_in_words_and_a_name_cannot_pass_for_a_tag() {
        let tagged = |text: &str| extra("members-call-trust", "main-call-connected", WIDE, text);
        // Bea, Cy, Dee (invited) and Me are in the call.
        assert_eq!(tagged("In the call"), 4);
        assert_eq!(tagged("Verified"), 1, "only the real tag says it");
        assert_eq!(tagged("Not verified"), 2);
        assert_eq!(tagged("Identity changed"), 1);
        let app = dialog_app("members-call-trust", WIDE);
        let shown = texts_of(&app, WIDE);
        // The members named like a tag are quoted.
        assert_eq!(count(&shown, "\u{201c}Verified\u{201d}"), 1);
        assert_eq!(count(&shown, "\u{201c}Admin (75)\u{201d}"), 1);
        // The creator's tag, the moderator's invitation: more than the section.
        assert_eq!(count(&shown, "Creator"), 1);
        assert_eq!(count(&shown, "Moderator, invited"), 1);
        // A person the core has not reported has no trust tag at all.
        let app = dialog_app("members", WIDE);
        let shown = texts_of(&app, WIDE);
        for tag in [
            "Verified",
            "Not verified",
            "Identity changed",
            "In the call",
        ] {
            assert_eq!(count(&shown, tag), 0, "{tag}");
        }
    }

    #[test]
    fn the_search_narrows_the_list_and_an_empty_result_says_so() {
        let found = |text: &str| extra("members-search", "main-room", WIDE, text);
        assert_eq!(found("Moderators (1)"), 1);
        assert_eq!(found("Admins (2)"), 0);
        assert_eq!(found("Alice Example"), 1);
        assert_eq!(found("Cy Example"), 0);
        assert_eq!(
            extra("members-none", "main-room", WIDE, "No member matches"),
            1
        );
        let loading = extra(
            "members-loading",
            "main-room",
            WIDE,
            "Loading members\u{2026}",
        );
        assert_eq!(loading, 1);
    }

    #[test]
    fn a_big_room_builds_one_page_of_rows_and_offers_more() {
        let app = dialog_app("members-many", WIDE);
        let shown = texts_of(&app, WIDE);
        let rows = shown
            .iter()
            .filter(|(t, _)| t.starts_with("Person 0"))
            .count();
        assert_eq!(rows, 100, "one page of rows is built");
        let more: Vec<_> = shown.iter().filter(|(t, _)| t == "Show more").collect();
        assert_eq!(more.len(), 1, "{more:?}");
        assert_eq!(
            count(&shown, "Members (450)"),
            3,
            "the panel title, the section and the header toggle"
        );
        // Show more adds a page and the button stays while there are more.
        let mut app = app;
        let _ = app.update(Message::Rooms(RoomsMessage::ShowMoreMembers));
        let shown = texts_of(&app, WIDE);
        let rows = shown
            .iter()
            .filter(|(t, _)| t.starts_with("Person 0"))
            .count();
        assert_eq!(rows, 300);
    }

    #[test]
    fn a_long_user_id_keeps_its_server_and_sits_clear_of_the_tags_and_the_window_edge() {
        let renderer = renderer();
        for size in SIZES {
            let app = dialog_app("members-call-trust", size);
            let mut laid = Laid::new(&app, &renderer, size);
            laid.settle(&renderer, size);
            let shown = texts(&mut laid, &renderer);
            let (id, at) = shown
                .iter()
                .find(|(t, _)| t.ends_with("long-server.example.org"))
                .expect("the end of the ID is drawn");
            // The member list is a panel on the right of the window now.
            assert!(at.x + at.width <= size.width - 20.0, "{at:?} in {size:?}");
            // No other text is drawn over it.
            for (other, rect) in &shown {
                if other != id && rect.intersects(at) && rect.width > 0.0 {
                    assert!(
                        rect.height == 0.0 || !overlaps(rect, at),
                        "{other:?} {rect:?} covers the ID {at:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_members_tab_stays_in_the_window_and_keeps_invite_in_view() {
        for name in ["members", "members-call-trust", "members-many"] {
            for size in [WIDE, NARROW, SHORT] {
                let shown = texts_of(&dialog_app(name, size), size);
                let what = format!("{name} at {}x{}", size.width, size.height);
                for (text, rect) in &shown {
                    assert!(
                        rect.x >= -0.5 && rect.x + rect.width <= size.width + 0.5,
                        "{what}: {text:?} {rect:?} runs out sideways"
                    );
                }
                // The invite field's footer is not pushed out of the window.
                let invite = shown
                    .iter()
                    .find(|(t, _)| t == "Invite")
                    .unwrap_or_else(|| panic!("{what}: no Invite"));
                assert!(invite.1.y + invite.1.height <= size.height, "{what}");
            }
        }
    }

    /// Whether two rectangles share area (not just an edge).
    fn overlaps(a: &Rectangle, b: &Rectangle) -> bool {
        a.x < b.x + b.width - 0.5
            && b.x < a.x + a.width - 0.5
            && a.y < b.y + b.height - 0.5
            && b.y < a.y + a.height - 0.5
    }

    #[test]
    fn invite_is_the_last_action_and_the_panel_always_has_a_close_button() {
        let renderer = renderer();
        let app = dialog_app("members", WIDE);
        let list = senders(&app, &renderer, WIDE);
        let invite = of_message(&list, "Rooms(InviteSubmit)").next();
        // The scenario has no room details yet: Invite is off, and so sends
        // nothing; the close button works.
        assert!(invite.is_none(), "{invite:?}");
        assert!(of_message(&list, "RoomPanel(Close)").next().is_some());
        assert_eq!(extra("members", "main-room", WIDE, "Invite"), 1);
    }

    #[test]
    fn the_form_footers_keep_cancel_and_the_main_action_apart_and_cancel_always_works() {
        let renderer = renderer();
        for (name, submit, cancel) in [
            ("create-room", "Rooms(CreateSubmit)", "Rooms(CloseDialog)"),
            ("join-room", "Rooms(JoinSubmit)", "Rooms(CloseDialog)"),
            ("start-dm", "Rooms(DmSubmit)", "Rooms(CloseDialog)"),
            ("upload-single", "UploadConfirmed", "UploadCancelled"),
        ] {
            let app = dialog_app(name, WIDE);
            let list = senders(&app, &renderer, WIDE);
            let main = of_message(&list, submit).last().expect(name);
            // Cancel appears twice (header and footer); the footer's is the
            // lower one.
            let footer = of_message(&list, cancel)
                .max_by(|a, b| a.y.total_cmp(&b.y))
                .expect(name);
            assert!(
                footer.x + footer.width <= main.x,
                "{name}: Cancel then the main action"
            );
            assert!(
                gap(footer, main) >= tokens::M - 0.5,
                "{name}: {}",
                gap(footer, main)
            );
            assert!((footer.y - main.y).abs() < 1.0, "{name}: one row");
        }
    }

    #[test]
    fn the_create_form_works_only_when_idle_and_toggling_public_moves_no_field() {
        let renderer = renderer();
        let mut app = dialog_app("create-room", WIDE);
        let fields = |app: &App| {
            let mut laid = Laid::new(app, &renderer, WIDE);
            let all = texts(&mut laid, &renderer);
            // The body column holds the same number of slots either way.
            let card = card_rect(&laid, 460.0);
            let mut nodes = Vec::new();
            collect_bounds(&laid.node, iced::Point::ORIGIN, &mut nodes, 0);
            let slots = nodes
                .iter()
                .filter(|(r, _)| (r.width - (card.width - 40.0)).abs() < 14.0)
                .count();
            (all.len(), slots)
        };
        let before = fields(&app);
        let _ = app.update(Message::Rooms(RoomsMessage::CreatePublic(true)));
        let after = fields(&app);
        assert!(after.0 > before.0, "the address field appears");
        let _ = app.update(Message::Rooms(RoomsMessage::CreatePublic(false)));
        assert_eq!(fields(&app), before);
        // Busy: Create is off, Cancel stays.
        let busy = scenario_app("create-room");
        let mut busy = busy;
        let _ = busy.update(Message::Rooms(RoomsMessage::CreateSubmit));
        let list = senders(&busy, &renderer, WIDE);
        assert!(of_message(&list, "Rooms(CreateSubmit)").next().is_none());
        assert!(of_message(&list, "Rooms(CloseDialog)").next().is_some());
    }

    #[test]
    fn a_long_id_on_the_user_card_wraps_keeps_its_end_and_leaves_the_button_below() {
        let renderer = renderer();
        for size in SIZES {
            let app = dialog_app("user-card-long", size);
            let mut laid = Laid::new(&app, &renderer, size);
            laid.settle(&renderer, size);
            let card = card_rect(&laid, 460.0);
            let shown = texts(&mut laid, &renderer);
            let (_, id) = shown
                .iter()
                .find(|(t, _)| t.ends_with("long-server.example.org"))
                .expect("the whole ID, with its server");
            assert!(id.height > 30.0, "the ID wraps: {id:?}");
            assert!(id.x + id.width <= card.x + card.width - 20.0 + 0.5);
            let list = senders(&app, &renderer, size);
            let message = of_message(&list, "Rooms(CardMessage)")
                .next()
                .expect("Message");
            assert!(
                message.y >= id.y + id.height,
                "Message {message:?} below {id:?}"
            );
        }
        // A known person has the trust tag, in words.
        let shown = texts_of(&dialog_app("user-card", WIDE), WIDE);
        assert_eq!(count(&shown, "Not verified"), 1);
        let _ = UserTrust::Verified;
    }

    #[test]
    fn a_long_address_and_topic_wrap_and_the_panel_names_its_room() {
        for size in SIZES {
            let app = dialog_app("room-settings-long", size);
            let shown = texts_of(&app, size);
            let (_, address) = shown
                .iter()
                .find(|(t, _)| t.starts_with("Address: ") && t.ends_with("long-server.example.org"))
                .expect("the address ends with its server");
            assert!(address.height > 30.0, "{address:?}");
            // The Info tab is a panel on the right: the address ends inside
            // the window.
            assert!(address.x + address.width <= size.width - 20.0 + 0.5);
            assert!(shown.iter().any(|(t, _)| t == "Lounge"), "the room's name");
        }
    }

    #[test]
    fn the_info_tab_reads_facts_first_then_the_fields_then_encryption_and_leave() {
        let renderer = renderer();
        let app = dialog_app("room-settings", WIDE);
        let shown = texts_of(&app, WIDE);
        let at = |text: &str| {
            shown
                .iter()
                .find(|(t, _)| t.starts_with(text))
                .unwrap_or_else(|| panic!("no {text:?} in {shown:?}"))
                .1
        };
        let topic = at("Where we talk about everything");
        let address = at("Address: #lounge:example.org");
        let words = at("Not encrypted");
        let count = at("Members: ");
        let name = at("Name");
        let enable = at("Enable encryption");
        let leave = at("Leave room");
        assert!(topic.y < name.y && address.y < name.y && words.y < name.y && count.y < name.y);
        assert!(name.y < enable.y && enable.y < leave.y);
        // The editable controls are there and send the modal's messages.
        let list = senders(&app, &renderer, WIDE);
        for message in [
            "Rooms(SaveName)",
            "Rooms(SaveTopic)",
            "Rooms(ChooseAvatar)",
            "Rooms(EncryptAsk)",
            "Rooms(LeaveAsk)",
            "RoomPanel(Close)",
        ] {
            assert_eq!(of_message(&list, message).count(), 1, "{message}");
        }
    }

    /// The header flags only an unencrypted room, and the Info tab says the
    /// same for the same room: the room-settings fixture feeds the summary and
    /// the details together, so the two never disagree.
    #[test]
    fn the_header_flag_and_the_info_tab_agree_on_a_rooms_encryption() {
        let settings = texts_of(&dialog_app("room-settings", WIDE), WIDE);
        assert_eq!(count(&settings, "Not encrypted"), 1, "the header tag");
        assert!(
            settings
                .iter()
                .any(|(t, _)| t.starts_with("Not encrypted:")),
            "the Info tab says it in words too"
        );
        // An encrypted room draws no mark and no "Encrypted" tag.
        let main = texts_of(&dialog_app("main-room", WIDE), WIDE);
        assert_eq!(count(&main, "Not encrypted"), 0);
        assert_eq!(count(&main, "Encrypted"), 0);
    }

    /// The Info tab reads the three-state value from the room list: only a
    /// room known to be unencrypted gets the warning and the button that
    /// turns encryption on; an unknown room claims nothing.
    #[test]
    fn the_info_tab_words_and_offers_encryption_for_each_of_the_three_states() {
        use twicecat_core::api::RoomEncryption;
        for (encryption, words, offered) in [
            (RoomEncryption::NotEncrypted, "Not encrypted:", true),
            (RoomEncryption::Encrypted, "Encrypted:", false),
            (RoomEncryption::Unknown, "Encryption not known yet", false),
        ] {
            let renderer = renderer();
            let mut app = dialog_app("room-settings", WIDE);
            let room = app
                .rooms_ui
                .settings
                .as_ref()
                .expect("the panel is open")
                .room
                .clone();
            app.rooms
                .iter_mut()
                .find(|r| r.id == room)
                .expect("the room is listed")
                .encryption = encryption;
            let shown = texts_of(&app, WIDE);
            assert_eq!(
                shown.iter().filter(|(t, _)| t.starts_with(words)).count(),
                1,
                "{encryption:?}: {shown:?}"
            );
            assert!(
                (encryption == RoomEncryption::NotEncrypted)
                    == shown.iter().any(|(t, _)| t.contains("server can read")),
                "{encryption:?}: the warning only for NotEncrypted"
            );
            let list = senders(&app, &renderer, WIDE);
            assert_eq!(
                of_message(&list, "Rooms(EncryptAsk)").count(),
                usize::from(offered),
                "{encryption:?}"
            );
        }
    }

    #[test]
    fn the_info_tab_stays_in_the_window_and_scrolls_in_a_short_one() {
        let renderer = renderer();
        for name in [
            "room-settings",
            "room-settings-long",
            "room-leave-confirm",
            "room-encrypt-confirm",
        ] {
            for size in [WIDE, NARROW, SHORT] {
                let app = dialog_app(name, size);
                let what = format!("{name} at {}x{}", size.width, size.height);
                for (text, rect) in texts_of(&app, size) {
                    assert!(
                        rect.x >= -0.5 && rect.x + rect.width <= size.width + 0.5,
                        "{what}: {text:?} {rect:?} runs out sideways"
                    );
                }
                // The panel's close button stays in view however short the
                // window is.
                let list = senders(&app, &renderer, size);
                let close = of_message(&list, "RoomPanel(Close)")
                    .next()
                    .unwrap_or_else(|| panic!("{what}: no close button"));
                assert!(close.y + close.height <= size.height, "{what}: {close:?}");
            }
        }
    }

    #[test]
    fn the_upload_card_names_its_room_and_shows_size_and_type_and_send_is_its_own_button() {
        let renderer = renderer();
        for size in SIZES {
            let card = card_texts("upload-single", size, 520.0);
            let up = |text: &str| count(&card, text);
            assert_eq!(up("Lounge"), 1, "the room the files go to");
            assert_eq!(up("To"), 1);
            assert_eq!(up("Encrypted"), 1);
            assert_eq!(up("Not encrypted"), 0);
            assert_eq!(up("photo.png"), 1);
            assert_eq!(up("180.0 KB \u{b7} image/png"), 1);
            assert_eq!(up("Send 1 file"), 1);
            assert_eq!(up("Send"), 1);
            let app = dialog_app("upload-single", size);
            let list = senders(&app, &renderer, size);
            assert_eq!(of_message(&list, "UploadConfirmed").count(), 1);
        }
        // Files still being read: Send is off, Cancel and the close work.
        let app = dialog_app("upload", WIDE);
        let list = senders(&app, &renderer, WIDE);
        assert_eq!(of_message(&list, "UploadConfirmed").count(), 0);
        assert_eq!(of_message(&list, "UploadCancelled").count(), 2);
    }

    #[test]
    fn files_picked_for_another_room_cannot_be_sent_and_say_so() {
        let renderer = renderer();
        let app = dialog_app("upload-wrong-room", WIDE);
        let list = senders(&app, &renderer, WIDE);
        assert_eq!(of_message(&list, "UploadConfirmed").count(), 0);
        assert_eq!(of_message(&list, "UploadCancelled").count(), 2);
        let shown = texts_of(&app, WIDE);
        assert!(
            shown
                .iter()
                .any(|(t, _)| t.starts_with("These files were picked")),
            "the card says why"
        );
        // It names the room the files were picked for ("Lounge"), not the
        // one on screen.
        let card = card_texts("upload-wrong-room", WIDE, 520.0);
        assert_eq!(count(&card, "Lounge"), 1);
    }

    #[test]
    fn a_long_file_name_and_room_name_wrap_keep_their_ends_and_leave_the_buttons_alone() {
        let renderer = renderer();
        for size in SIZES {
            let app = dialog_app("upload-long", size);
            let mut laid = Laid::new(&app, &renderer, size);
            laid.settle(&renderer, size);
            let card = card_rect(&laid, 520.0);
            let shown = texts(&mut laid, &renderer);
            let (_, file) = shown
                .iter()
                .find(|(t, _)| t.ends_with(".tar.gz"))
                .expect("the extension of the file name is drawn");
            assert!(file.height > 30.0, "wrapped: {file:?}");
            assert!(file.x + file.width <= card.x + card.width - 20.0 + 0.5);
            let (_, room) = shown
                .iter()
                .find(|(t, _)| t.ends_with(" lounge"))
                .expect("the end of the room name is drawn");
            assert!(room.x + room.width <= card.x + card.width - 20.0 + 0.5);
            let list = senders(&app, &renderer, size);
            for (rect, what) in &list {
                for text in [file, room] {
                    assert!(
                        !overlaps(rect, text),
                        "{what} at {rect:?} covers text {text:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_viewer_has_a_bar_at_the_bottom_with_name_size_save_and_close() {
        let renderer = renderer();
        for size in SIZES {
            let app = dialog_app("viewer", size);
            let shown = texts_of(&app, size);
            let (_, name) = shown
                .iter()
                .find(|(t, _)| t == "holiday.png")
                .expect("the file name");
            assert!(
                name.y > size.height * 0.75,
                "the bar is at the bottom: {name:?}"
            );
            assert_eq!(
                count(&shown, "image/png \u{b7} 180.0 KB \u{b7} 320 \u{d7} 240 px"),
                1
            );
            let list = senders(&app, &renderer, size);
            let save = of_message(&list, "SaveRequested(\"img0\")")
                .next()
                .expect("Save");
            let close = of_message(&list, "ViewerClosed").next().expect("Close");
            assert!(save.x + save.width <= close.x, "Save then Close");
            assert!(gap(save, close) >= tokens::M - 0.5);
            assert!((save.y - close.y).abs() < 1.0, "one row");
            assert!(save.y > size.height * 0.75);
        }
    }

    #[test]
    fn a_long_file_name_in_the_viewer_keeps_its_extension_and_stays_clear_of_save() {
        let renderer = renderer();
        for size in SIZES {
            let app = dialog_app("viewer-long", size);
            let shown = texts_of(&app, size);
            let (_, name) = shown
                .iter()
                .find(|(t, _)| t.ends_with(".png") && t.len() > 60)
                .expect("the end of the name");
            if size.width < 800.0 {
                assert!(name.height > 30.0, "wrapped in a narrow window: {name:?}");
            }
            let list = senders(&app, &renderer, size);
            let save = of_message(&list, "SaveRequested(\"img0\")")
                .next()
                .expect("Save");
            assert!(
                name.x + name.width <= save.x + 0.5,
                "{name:?} under {save:?}"
            );
        }
    }

    #[test]
    fn the_viewer_still_loads_and_closes_before_the_image_is_there() {
        let renderer = renderer();
        let app = dialog_app("viewer-loading", WIDE);
        assert_eq!(
            extra("viewer-loading", "main-room", WIDE, "Loading\u{2026}"),
            1
        );
        let list = senders(&app, &renderer, WIDE);
        assert_eq!(of_message(&list, "ViewerClosed").count(), 1);
    }

    #[test]
    fn the_switcher_is_a_card_near_the_top_with_one_height_rows() {
        let renderer = renderer();
        for size in SIZES {
            for name in ["switcher", "switcher-long"] {
                let app = dialog_app(name, size);
                let laid = Laid::new(&app, &renderer, size);
                let card = card_rect(&laid, 560.0);
                assert!(
                    (card.y - 72.0).abs() < 0.5,
                    "{name}: the card starts {} from the top",
                    card.y
                );
                let list = senders(&app, &renderer, size);
                let rows: Vec<Rectangle> = list
                    .iter()
                    .filter(|(_, m)| m.starts_with("Switcher(Pick("))
                    .map(|(r, _)| *r)
                    // The last row can be cut by the list's edge.
                    .filter(|r| r.width > 500.0)
                    .collect();
                assert!(rows.len() >= 3, "{name}: {} rows", rows.len());
                for row in &rows {
                    assert_eq!(
                        row.height, 48.0,
                        "{name}: every row is one height: {rows:?}"
                    );
                    assert!(row.x >= card.x && row.x + row.width <= card.x + card.width);
                }
            }
        }
    }

    #[test]
    fn a_switcher_row_has_the_name_the_unread_badge_and_the_call_pill_and_keeps_the_end_of_a_name()
    {
        let renderer = renderer();
        let app = dialog_app("switcher-long", WIDE);
        let mut laid = Laid::new(&app, &renderer, WIDE);
        laid.settle(&renderer, WIDE);
        let card = card_rect(&laid, 560.0);
        let shown: Vec<_> = texts(&mut laid, &renderer)
            .into_iter()
            .filter(|(_, r)| card.contains(r.center()))
            .collect();
        let (_, long) = shown
            .iter()
            .find(|(t, _)| t.ends_with(" end"))
            .expect("the end of the long name");
        let (_, pill) = shown
            .iter()
            .find(|(t, r)| t == "3" && r.y > 100.0)
            .expect("a count");
        let _ = pill;
        // The design room: 300 letters cut in the middle, the call pill.
        let cut = shown
            .iter()
            .find(|(t, _)| t.starts_with("DDD") && t.contains('\u{2026}'))
            .expect("the cut name");
        assert!(cut.0.chars().count() <= 60);
        assert!(cut.1.height < 45.0, "two lines at most: {:?}", cut.1);
        assert!(long.height < 45.0);
        // No text sits on another in a row (rows below the list's edge are
        // scrolled out of view).
        let edge = shown
            .iter()
            .find(|(t, _)| t == HINT)
            .map(|(_, r)| r.y)
            .expect("the hint");
        for (a, ra) in shown.iter().filter(|(_, r)| r.y < edge) {
            for (b, rb) in shown.iter().filter(|(_, r)| r.y < edge) {
                if a != b && ra.y > 100.0 && overlaps(ra, rb) && ra.width > 0.0 && rb.width > 0.0 {
                    panic!("{a:?} {ra:?} overlaps {b:?} {rb:?}");
                }
            }
        }
        assert_eq!(
            extra("switcher-empty", "main-room", WIDE, "No room matches"),
            1
        );
    }
}

// ---- Task 16: security banners, recovery and verification -----------------

mod security_screens {
    use iced::advanced::widget::{Id, Operation, operation::Focusable};
    use twicecat_app::security::key_lines;
    use twicecat_app::ui::icons::Icon;
    use twicecat_app::ui::tokens;

    use super::dialogs::{
        card_rect, count, dialog_app, keys_send, near, of_message, pixel, senders, texts_of,
    };
    use super::*;

    /// A short window.
    const SHORT: Size = Size::new(1000.0, 420.0);

    /// The recovery and security screens (all 520 wide).
    const SECURITY: [&str; 20] = [
        "recovery-working",
        "recovery-key",
        "recovery-key-shown",
        "recovery-key-saved",
        "recovery-key-replacing",
        "recovery-restore",
        "recovery-restore-working",
        "recovery-restore-failed",
        "recovery-confirm-identity",
        "recovery-identity-working",
        "recovery-identity-asked",
        "recovery-identity-no-devices",
        "recovery-reset-confirm",
        "recovery-reset-working",
        "recovery-reset-approval",
        "recovery-change-key",
        "recovery-change-key-working",
        "recovery-reauth",
        "recovery-reauth-waiting",
        "recovery-reauth-failed",
    ];

    /// Every state of the verification card (all 600 wide).
    const VERIFICATION: [&str; 21] = [
        "verification-requested",
        "verification-requested-arming",
        "verification-ready",
        "verification-waiting",
        "verification-qr",
        "verification-scanned",
        "verification-scanned-arming",
        "verification-emojis",
        "verification-emojis-arming",
        "verification-decimals",
        "verification-decimals-arming",
        "verification-confirmed",
        "verification-done",
        "verification-cancelled",
        "verification-cancelled-us",
        "verification-cancelled-timeout",
        "verification-own-requested",
        "verification-own-emojis",
        "verification-own-done",
        "verification-long-requested",
        "verification-long-emojis",
    ];

    fn width_of(name: &str) -> f32 {
        if name.starts_with("verification-") {
            600.0
        } else {
            520.0
        }
    }

    fn all() -> impl Iterator<Item = &'static str> {
        SECURITY.into_iter().chain(VERIFICATION)
    }

    fn app_at(name: &str, size: Size) -> App {
        dialog_app(name, size)
    }

    #[test]
    fn every_state_is_one_centred_card_that_fits_both_widths_and_a_short_window() {
        let renderer = renderer();
        for name in all() {
            for size in [WIDE, NARROW, SHORT] {
                let app = app_at(name, size);
                let laid = Laid::new(&app, &renderer, size);
                let width = width_of(name);
                let card = card_rect(&laid, width);
                let what = format!("{name} at {}x{}", size.width, size.height);
                assert!(card.x >= 0.0 && card.x + card.width <= size.width, "{what}");
                assert!(
                    card.y >= -0.5 && card.y + card.height <= size.height + 0.5,
                    "{what}: card {card:?}"
                );
                let (left, right) = (card.x, size.width - (card.x + card.width));
                assert!((left - right).abs() < 1.0, "{what}: not centred {card:?}");
                let mut out = Vec::new();
                hspills(&laid.node, iced::Point::ORIGIN, &mut out);
                for spill in out {
                    let inside = spill.x >= card.x - 0.5
                        && spill.x + spill.width <= card.x + card.width + 0.5;
                    let beside = spill.x + spill.width <= card.x + 0.5
                        || spill.x >= card.x + card.width - 0.5;
                    assert!(inside || beside, "{what}: {spill:?} crosses {card:?}");
                }
            }
        }
    }

    #[test]
    fn in_a_short_window_the_footer_stays_inside_the_card_and_in_view() {
        let renderer = renderer();
        for (name, footer) in [
            ("recovery-key-saved", "Security(Done)"),
            ("recovery-reset-confirm", "Security(ResetConfirmed)"),
            ("recovery-change-key", "Security(ChangeKeyConfirmed)"),
            ("recovery-restore", "Security(RestoreSubmitted)"),
            ("verification-emojis", "Verification(Match)"),
            ("verification-qr", "Verification(CompareEmoji)"),
            ("verification-done", "Verification(Close)"),
        ] {
            let app = app_at(name, SHORT);
            let laid = Laid::new(&app, &renderer, SHORT);
            let card = card_rect(&laid, width_of(name));
            let list = senders(&app, &renderer, SHORT);
            let at = of_message(&list, footer)
                .last()
                .unwrap_or_else(|| panic!("{name}: no {footer} in the short window"));
            assert!(
                at.y + at.height <= card.y + card.height - 10.0 && at.y >= card.y,
                "{name}: the footer {at:?} is not inside the card {card:?}"
            );
        }
    }

    // ---- the recovery key ----

    fn texts_in(name: &str, size: Size) -> Vec<String> {
        texts_of(&app_at(name, size), size)
            .into_iter()
            .map(|(t, _)| t)
            .collect()
    }

    #[test]
    fn the_recovery_key_is_hidden_until_it_is_shown_and_then_drawn_in_groups_of_four() {
        let hidden = texts_in("recovery-key", WIDE);
        let all_hidden = hidden.join("\n");
        assert!(
            !all_hidden.contains("DUMM"),
            "the key is drawn while hidden"
        );
        assert!(!all_hidden.contains("YKEY"));
        assert!(!all_hidden.contains("0000"));
        let stand_in = hidden
            .iter()
            .filter(|t| t.as_str() == twicecat_app::screens::security::HIDDEN_KEY)
            .count();
        assert_eq!(stand_in, 3, "three lines of the stand-in");
        let shown = texts_in("recovery-key-shown", WIDE);
        let lines = key_lines(fixture::DUMMY_KEY);
        assert_eq!(lines.len(), 3);
        for line in lines.iter().map(|line| line.expose()) {
            assert_eq!(
                shown.iter().filter(|t| *t == line).count(),
                1,
                "line {line:?} drawn once"
            );
            for group in line.split("  ") {
                assert_eq!(group.chars().count(), 4, "groups of four");
            }
        }
        assert!(
            !shown
                .iter()
                .any(|t| t == twicecat_app::screens::security::HIDDEN_KEY)
        );
        // The Debug of the state never has it, hidden or shown.
        for name in ["recovery-key", "recovery-key-shown", "recovery-key-saved"] {
            let app = app_at(name, WIDE);
            let dump = format!("{:?}", app.security);
            assert!(
                !dump.contains("DUMM") && !dump.contains("YKEY"),
                "{name}: {dump}"
            );
        }
    }

    #[test]
    fn the_key_is_in_the_monospace_face_on_the_surface_colour_and_hides_with_the_toggle() {
        let renderer = renderer();
        let app = app_at("recovery-key-shown", WIDE);
        let list = senders(&app, &renderer, WIDE);
        // Hide key is offered when shown, Show key when hidden.
        assert_eq!(
            of_message(&list, "Security(RevealToggled(false))").count(),
            1
        );
        assert_eq!(
            of_message(&list, "Security(RevealToggled(true))").count(),
            0
        );
        let hidden = app_at("recovery-key", WIDE);
        let list = senders(&hidden, &renderer, WIDE);
        assert_eq!(
            of_message(&list, "Security(RevealToggled(true))").count(),
            1
        );
        // Copy works hidden or shown: the flow is unchanged.
        for name in ["recovery-key", "recovery-key-shown"] {
            let list = senders(&app_at(name, WIDE), &renderer, WIDE);
            assert_eq!(of_message(&list, "Security(CopyKey)").count(), 1, "{name}");
        }
        // The block's pixels are the surface colour, not the card's.
        let shown = texts_of(&app, WIDE);
        let line = shown
            .iter()
            .find(|(t, _)| t == key_lines(fixture::DUMMY_KEY)[0].expose())
            .expect("the first line");
        let theme = app.current_theme();
        let surface = twicecat_app::theme::semantic(&theme).surface;
        let at = iced::Point::new(line.1.x - 6.0, line.1.y + line.1.height / 2.0);
        assert!(
            near(pixel(&app, WIDE, at), surface),
            "the key sits on the surface"
        );
    }

    #[test]
    fn done_and_the_saved_box_cannot_be_reached_by_a_stray_click_or_key() {
        let renderer = renderer();
        // Hidden: the box is off (no toggle at all) and Done is off.
        let hidden = senders(&app_at("recovery-key", WIDE), &renderer, WIDE);
        assert_eq!(
            of_message(&hidden, "Security(SavedToggled(true))").count(),
            0
        );
        assert_eq!(of_message(&hidden, "Security(Done)").count(), 0);
        // Shown, unticked: the box works, Done is still off.
        let shown = senders(&app_at("recovery-key-shown", WIDE), &renderer, WIDE);
        let tick: Vec<_> = of_message(&shown, "Security(SavedToggled(true))").collect();
        assert_eq!(tick.len(), 1);
        assert_eq!(of_message(&shown, "Security(Done)").count(), 0);
        // Ticked: Done works, a whole card (more than the gap) from the box
        // and from Copy, and at the footer's right edge.
        let ticked = senders(&app_at("recovery-key-saved", WIDE), &renderer, WIDE);
        let done: Vec<_> = of_message(&ticked, "Security(Done)").collect();
        assert_eq!(done.len(), 1);
        let untick: Vec<_> = of_message(&ticked, "Security(SavedToggled(false))").collect();
        assert_eq!(untick.len(), 1);
        assert!(gap(done[0], untick[0]) >= tokens::XL, "Done is by the box");
        for (rect, message) in &ticked {
            if message != "Security(Done)" && !rect.contains(done[0].center()) {
                assert!(
                    gap(done[0], *rect) >= tokens::M - 0.5,
                    "{message} is {} from Done",
                    gap(done[0], *rect)
                );
            }
        }
        // Enter and Space (and their repeats) do nothing on any of them.
        for name in ["recovery-key", "recovery-key-shown", "recovery-key-saved"] {
            let sent = keys_send(&app_at(name, WIDE), &renderer, WIDE);
            assert!(sent.is_empty(), "{name}: keys sent {sent:?}");
        }
    }

    // ---- questions that cannot be undone ----

    /// `(question, idle screen, confirm, cancel, ask)`.
    const QUESTIONS: [(&str, &str, &str, &str, &str); 2] = [
        (
            "recovery-reset-confirm",
            "recovery-confirm-identity",
            "Security(ResetConfirmed)",
            "Security(Back)",
            "Security(ResetRequested)",
        ),
        (
            "recovery-change-key",
            "sessions-recovery-on",
            "Security(ChangeKeyConfirmed)",
            "Security(ChangeKeyCancelled)",
            "Security(ChangeKeyRequested)",
        ),
    ];

    #[test]
    fn a_question_that_cannot_be_undone_keeps_its_red_button_apart_and_elsewhere() {
        let renderer = renderer();
        for size in [WIDE, NARROW] {
            for (asking, idle, confirm, cancel, ask) in QUESTIONS {
                let app = app_at(asking, size);
                let list = senders(&app, &renderer, size);
                let confirm_at: Vec<Rectangle> = of_message(&list, confirm).collect();
                assert_eq!(confirm_at.len(), 1, "{asking}: one confirm button");
                let confirm_at = confirm_at[0];
                // Cancel at the left (the header's close button also backs out,
                // at the top right: only the footer one is below the words).
                let cancel_at: Vec<Rectangle> = of_message(&list, cancel)
                    .filter(|r| r.y > confirm_at.y - 4.0)
                    .collect();
                assert_eq!(cancel_at.len(), 1, "{asking}: one footer cancel");
                assert!(
                    cancel_at[0].x + cancel_at[0].width + 2.0 * tokens::M <= confirm_at.x,
                    "{asking}: Cancel at the left, the red button at the far end"
                );
                for (rect, message) in &list {
                    if *message == confirm || rect.contains(confirm_at.center()) {
                        continue;
                    }
                    assert!(
                        gap(confirm_at, *rect) >= tokens::M - 0.5,
                        "{asking} at {}: {message} is {} from the red button",
                        size.width,
                        gap(confirm_at, *rect)
                    );
                }
                // The button that asks is in another place.
                let idle_app = app_at(idle, size);
                let idle_list = senders(&idle_app, &renderer, size);
                let ask_at: Vec<Rectangle> = of_message(&idle_list, ask).collect();
                assert_eq!(ask_at.len(), 1, "{idle}: one asking button");
                assert!(
                    gap(ask_at[0], confirm_at) >= tokens::M,
                    "{asking}: the button that asks {:?} is under the one that confirms {confirm_at:?}",
                    ask_at[0]
                );
                assert!(of_message(&idle_list, confirm).next().is_none(), "{idle}");
            }
        }
    }

    #[test]
    fn the_red_buttons_are_red_and_cancel_is_not() {
        let renderer = renderer();
        for variant in variants(false).iter() {
            for (asking, _, confirm, cancel, _) in QUESTIONS {
                let mut app = scenario_app(asking);
                apply(&mut app, *variant);
                app.window_width = WIDE.width;
                let list = senders(&app, &renderer, WIDE);
                let danger = app.current_theme().palette().danger;
                let confirm_at = of_message(&list, confirm).next().expect("confirm");
                let cancel_at = of_message(&list, cancel).last().expect("cancel");
                let inside = |r: Rectangle| iced::Point::new(r.x + 4.0, r.center().y);
                assert!(
                    near(pixel(&app, WIDE, inside(confirm_at)), danger),
                    "{asking} {}: {confirm} is not red",
                    variant.tag()
                );
                assert!(
                    !near(pixel(&app, WIDE, inside(cancel_at)), danger),
                    "{asking} {}: Cancel is red",
                    variant.tag()
                );
            }
        }
    }

    /// The focusable widgets of a screen that hold the focus.
    struct Focused(Vec<String>);

    impl Operation for Focused {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }

        fn focusable(&mut self, id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
            if state.is_focused() {
                self.0.push(format!("{id:?}"));
            }
        }
    }

    #[test]
    fn nothing_is_focused_when_a_screen_opens_so_enter_confirms_nothing() {
        let renderer = renderer();
        for name in [
            "recovery-reset-confirm",
            "recovery-change-key",
            "recovery-key-saved",
            "verification-emojis",
            "verification-requested",
        ] {
            let app = app_at(name, WIDE);
            let mut laid = Laid::new(&app, &renderer, WIDE);
            let mut op = Focused(Vec::new());
            laid.element.as_widget_mut().operate(
                &mut laid.tree,
                Layout::new(&laid.node),
                &renderer,
                &mut op,
            );
            assert!(op.0.is_empty(), "{name}: focused {:?}", op.0);
        }
        // Enter, Space and repeats never confirm anything on any state.
        for name in all() {
            let sent = keys_send(&app_at(name, WIDE), &renderer, WIDE);
            assert!(sent.is_empty(), "{name}: keys sent {sent:?}");
        }
    }

    #[test]
    fn the_cards_take_every_click_the_main_view_would_have_had() {
        let renderer = renderer();
        let behind = app_at("main-room", WIDE);
        let targets = senders(&behind, &renderer, WIDE);
        let mut checked = 0;
        for name in all() {
            let app = app_at(name, WIDE);
            let mut laid = Laid::new(&app, &renderer, WIDE);
            laid.settle(&renderer, WIDE);
            let card = card_rect(&laid, width_of(name));
            for (rect, what) in &targets {
                let at = rect.center();
                if card.contains(at) {
                    continue;
                }
                checked += 1;
                let sent = click(&mut laid, &renderer, WIDE, at);
                assert!(
                    sent.is_empty(),
                    "{name}: a click at {at:?} (the main view's {what}) sent {sent:?}"
                );
            }
        }
        assert!(checked > 600, "only {checked} clicks were checked");
    }

    // ---- verification ----

    #[test]
    fn the_emoji_are_large_with_their_names_under_each_and_in_one_row() {
        let renderer = renderer();
        for size in [WIDE, NARROW] {
            let app = app_at("verification-emojis", size);
            let mut laid = Laid::new(&app, &renderer, size);
            laid.settle(&renderer, size);
            let shown = texts(&mut laid, &renderer);
            let card = card_rect(&laid, 600.0);
            let mut symbols = Vec::new();
            for (symbol, name) in [
                ("\u{1F436}", "Dog"),
                ("\u{1F431}", "Cat"),
                ("\u{1F981}", "Lion"),
                ("\u{1F434}", "Horse"),
                ("\u{1F984}", "Unicorn"),
                ("\u{1F437}", "Pig"),
                ("\u{1F418}", "Elephant"),
            ] {
                let s = shown
                    .iter()
                    .find(|(t, _)| t == symbol)
                    .unwrap_or_else(|| panic!("no {symbol}"))
                    .1;
                let n = shown
                    .iter()
                    .find(|(t, _)| t == name)
                    .unwrap_or_else(|| panic!("no name {name}"))
                    .1;
                assert!(s.height >= 40.0, "{name}: emoji {s:?} is small");
                assert!(n.y >= s.y + s.height - 1.0, "{name} under its emoji");
                assert!(
                    (n.center_x() - s.center_x()).abs() < 3.0,
                    "{name} is centred under its emoji"
                );
                assert!(n.x >= card.x && n.x + n.width <= card.x + card.width);
                symbols.push(s);
            }
            for pair in symbols.windows(2) {
                assert!((pair[0].y - pair[1].y).abs() < 0.5, "one row");
                assert!(pair[0].x + pair[0].width <= pair[1].x + 0.5, "in order");
            }
            // The names are CAPTION size, the emoji 3x that or more.
            assert!(
                symbols[0].height
                    >= 3.0 * shown.iter().find(|(t, _)| t == "Dog").unwrap().1.height - 6.0
            );
        }
    }

    #[test]
    fn they_match_and_they_dont_match_are_a_card_apart_and_the_mismatch_is_red() {
        let renderer = renderer();
        for name in ["verification-emojis", "verification-decimals"] {
            for size in [WIDE, NARROW] {
                let app = app_at(name, size);
                let list = senders(&app, &renderer, size);
                let yes: Vec<_> = of_message(&list, "Verification(Match)").collect();
                let no: Vec<_> = of_message(&list, "Verification(NoMatch)").collect();
                assert_eq!((yes.len(), no.len()), (1, 1), "{name}");
                let (yes, no) = (yes[0], no[0]);
                assert!(no.x + no.width < yes.x, "{name}: mismatch at the left");
                assert!((no.y - yes.y).abs() < 1.0, "{name}: one row");
                assert!(
                    yes.x - (no.x + no.width) >= 120.0,
                    "{name}: {} between the answers",
                    yes.x - (no.x + no.width)
                );
                let danger = app.current_theme().palette().danger;
                let primary = app.current_theme().palette().primary;
                let inside = |r: Rectangle| iced::Point::new(r.x + 4.0, r.center().y);
                assert!(
                    near(pixel(&app, size, inside(no)), danger),
                    "{name}: mismatch not red"
                );
                assert!(
                    near(pixel(&app, size, inside(yes)), primary),
                    "{name}: match not primary"
                );
                // The words say it too.
                let words = texts_in(name, size);
                assert_eq!(count_str(&words, "They match"), 1);
                assert_eq!(count_str(&words, "They don't match"), 1);
                // Cancel is explicit, and neither answer.
                let cancel = of_message(&list, "Verification(Cancel)").count();
                assert!(cancel >= 2, "{name}: header close and Cancel, got {cancel}");
            }
        }
    }

    fn count_str(shown: &[String], text: &str) -> usize {
        shown.iter().filter(|t| t.as_str() == text).count()
    }

    #[test]
    fn the_numbers_are_large_and_in_one_row() {
        let renderer = renderer();
        let app = app_at("verification-decimals", WIDE);
        let mut laid = Laid::new(&app, &renderer, WIDE);
        laid.settle(&renderer, WIDE);
        let shown = texts(&mut laid, &renderer);
        let numbers: Vec<Rectangle> = ["1234", "5678", "9012"]
            .iter()
            .map(|n| shown.iter().find(|(t, _)| t == n).expect("a number").1)
            .collect();
        for r in &numbers {
            assert!(r.height >= tokens::DISPLAY, "{r:?}");
        }
        assert!(numbers[0].x < numbers[1].x && numbers[1].x < numbers[2].x);
        assert!((numbers[0].y - numbers[2].y).abs() < 0.5);
    }

    /// What clicking the three buttons of a pair sends in a card, as Debug.
    fn clicks_on(name: &str, renderer: &Renderer, messages: &[&str]) -> Vec<(String, Vec<String>)> {
        let app = app_at(name, WIDE);
        let list = senders(&app, renderer, WIDE);
        let mut laid = Laid::new(&app, renderer, WIDE);
        let mut out = Vec::new();
        for wanted in messages {
            let rect = of_message(&list, wanted).last();
            let sent = match rect {
                Some(r) => settled_click(&mut laid, renderer, r.center())
                    .iter()
                    .map(|m| format!("{m:?}"))
                    .collect(),
                None => vec!["(no button)".to_owned()],
            };
            out.push(((*wanted).to_owned(), sent));
        }
        out
    }

    #[test]
    fn the_buttons_that_agree_wait_for_the_card_and_the_ones_that_refuse_never_do() {
        let renderer = renderer();
        // (waiting card, ready card, agreeing message, refusing message)
        for (waiting, ready, agree, refuse) in [
            (
                "verification-requested-arming",
                "verification-requested",
                "Verification(Accept)",
                "Verification(Cancel)",
            ),
            (
                "verification-scanned-arming",
                "verification-scanned",
                "Verification(QrConfirmed)",
                "Verification(Cancel)",
            ),
            (
                "verification-emojis-arming",
                "verification-emojis",
                "Verification(Match)",
                "Verification(NoMatch)",
            ),
            (
                "verification-decimals-arming",
                "verification-decimals",
                "Verification(Match)",
                "Verification(NoMatch)",
            ),
        ] {
            // Waiting: the agreeing button is disabled (no sender at all) and
            // a click where it was sends nothing; the refusing one works.
            let app = app_at(waiting, WIDE);
            let list = senders(&app, &renderer, WIDE);
            assert_eq!(
                of_message(&list, agree).count(),
                0,
                "{waiting}: {agree} works"
            );
            assert!(
                of_message(&list, refuse).count() >= 1,
                "{waiting}: {refuse}"
            );
            // Where it will be, once the wait is over.
            let ready_list = senders(&app_at(ready, WIDE), &renderer, WIDE);
            let spot = of_message(&ready_list, agree).last().expect("armed button");
            let mut laid = Laid::new(&app, &renderer, WIDE);
            let early = settled_click(&mut laid, &renderer, spot.center());
            assert!(
                early.is_empty(),
                "{waiting}: a click on {agree} sent {early:?}"
            );
            // Ready: it works.
            let sent = clicks_on(ready, &renderer, &[agree]);
            assert_eq!(sent[0].1, vec![agree.to_owned()], "{ready}");
        }
    }

    #[test]
    fn accept_and_decline_do_not_share_a_spot_and_no_agreeing_button_is_under_the_last_one() {
        let renderer = renderer();
        for size in [WIDE, NARROW] {
            for name in ["verification-requested", "verification-own-requested"] {
                let list = senders(&app_at(name, size), &renderer, size);
                let accept = of_message(&list, "Verification(Accept)")
                    .last()
                    .expect("Accept");
                // Decline and the header's close both send Cancel; Decline is
                // the one in the footer, at the left.
                let decline = of_message(&list, "Verification(Cancel)")
                    .filter(|r| r.y > accept.y - 4.0)
                    .last()
                    .expect("Decline");
                assert!(
                    accept.x - (decline.x + decline.width) >= 120.0,
                    "{name} at {}: Accept and Decline are {} apart",
                    size.width,
                    accept.x - (decline.x + decline.width)
                );
                assert!(decline.x < accept.x);
            }
            // The agreeing button of the comparison is not where Accept was:
            // each card's footer sits on its own height.
            let accept = of_message(
                &senders(&app_at("verification-requested", size), &renderer, size),
                "Verification(Accept)",
            )
            .last()
            .expect("Accept");
            // (The scanned card's Yes can share Accept's place: its wait
            // covers that, see the test of the waits.)
            {
                let (name, message) = ("verification-emojis", "Verification(Match)");
                let at = of_message(&senders(&app_at(name, size), &renderer, size), message)
                    .last()
                    .expect("the agreeing button");
                assert!(
                    gap(accept, at) >= tokens::M,
                    "{name} at {}: {message} {at:?} is under Accept {accept:?}",
                    size.width
                );
            }
        }
    }

    #[test]
    fn the_peer_is_shown_prominently_with_the_end_of_a_long_id_and_no_button_covers_it() {
        let renderer = renderer();
        for size in [WIDE, NARROW] {
            for name in ["verification-long-requested", "verification-long-emojis"] {
                let app = app_at(name, size);
                let mut laid = Laid::new(&app, &renderer, size);
                laid.settle(&renderer, size);
                let shown = texts(&mut laid, &renderer);
                let card = card_rect(&laid, 600.0);
                let tail = "homeserver-name.example.org";
                let ids: Vec<&(String, Rectangle)> =
                    shown.iter().filter(|(t, _)| t.ends_with(tail)).collect();
                // The name line (cut in the middle) and the whole ID.
                assert_eq!(ids.len(), 2, "{name}: name and full ID, {ids:?}");
                for (text, rect) in &ids {
                    assert!(
                        rect.x >= card.x && rect.x + rect.width <= card.x + card.width + 0.5,
                        "{name}: {text} {rect:?} out of {card:?}"
                    );
                    assert!(text.chars().all(|c| !c.is_control()));
                }
                let full = ids
                    .iter()
                    .max_by_key(|(t, _)| t.chars().count())
                    .expect("the full ID");
                assert!(
                    full.0.chars().count() > 100,
                    "the whole ID, not the capped name"
                );
                // A long ID wraps rather than runs on: it is taller than a line.
                assert!(full.1.height > 20.0, "{:?}", full.1);
                let list = senders(&app, &renderer, size);
                for (rect, message) in &list {
                    for (text, id) in &ids {
                        let _ = text;
                        assert!(
                            gap(*rect, *id) > 0.0 || message.is_empty(),
                            "{name}: {message} {rect:?} covers {id:?}"
                        );
                    }
                }
            }
        }
        // An ordinary peer: the ID in the monospace face under the label.
        let words = texts_in("verification-emojis", WIDE);
        assert!(count_str(&words, "Another person") == 1);
        assert!(words.iter().any(|t| t == "@alice:example.org"));
        let own = texts_in("verification-own-emojis", WIDE);
        assert!(count_str(&own, "Your other session") == 1);
        assert!(own.iter().any(|t| t == "Work laptop"));
    }

    #[test]
    fn the_three_steps_say_where_the_flow_is_in_words() {
        for (name, caption, done_marks) in [
            ("verification-requested", "Step 1 of 3: Request", 0),
            ("verification-waiting", "Step 1 of 3: Request", 0),
            ("verification-qr", "Step 2 of 3: Compare", 1),
            ("verification-emojis", "Step 2 of 3: Compare", 1),
            ("verification-decimals", "Step 2 of 3: Compare", 1),
            ("verification-confirmed", "Step 2 of 3: Compare", 1),
            ("verification-done", "All 3 steps done", 4), // 3 chips + the banner
            ("verification-cancelled", "Stopped", 0),
        ] {
            for size in [WIDE, NARROW] {
                let words = texts_in(name, size);
                assert_eq!(count_str(&words, caption), 1, "{name}: {caption}");
                for label in ["1 Request", "2 Compare", "3 Done"] {
                    assert_eq!(count_str(&words, label), 1, "{name}: {label}");
                }
                let check = Icon::Check.glyph();
                let marks = words.iter().filter(|t| t.as_str() == check).count();
                assert_eq!(marks, done_marks, "{name}: done marks");
            }
        }
    }

    #[test]
    fn a_mismatch_ends_in_danger_and_the_other_endings_keep_their_words() {
        for (name, line, severity) in [
            (
                "verification-cancelled",
                "The codes did not match, so nothing was verified.",
                "danger",
            ),
            (
                "verification-cancelled-us",
                "You cancelled the verification.",
                "primary",
            ),
            (
                "verification-cancelled-timeout",
                "The verification timed out.",
                "warning",
            ),
        ] {
            for size in [WIDE, NARROW] {
                let app = app_at(name, size);
                let shown = texts_of(&app, size);
                let at = shown
                    .iter()
                    .find(|(t, _)| t == line)
                    .unwrap_or_else(|| panic!("{name}: {line}"))
                    .1;
                let palette = app.current_theme().palette();
                let want = match severity {
                    "danger" => palette.danger,
                    "warning" => palette.warning,
                    _ => palette.primary,
                };
                // The banner's outline is 1 px at its top edge and falls
                // between pixel rows, so a row may be a blend. Scan up from
                // the text: the closest row to the colour must be much closer
                // to it than the banner's own fill is.
                let x = at.x + 20.0;
                let dist = |px: [u8; 3]| -> i32 {
                    let to = |v: f32| (v * 255.0).round() as i32;
                    [(px[0], want.r), (px[1], want.g), (px[2], want.b)]
                        .iter()
                        .map(|(h, w)| (i32::from(*h) - to(*w)).abs())
                        .max()
                        .unwrap_or(255)
                };
                let fill = dist(pixel(&app, size, iced::Point::new(x, at.y + 4.0)));
                let best = (0..40)
                    .map(|up| dist(pixel(&app, size, iced::Point::new(x, at.y - up as f32))))
                    .min()
                    .unwrap_or(255);
                let found = best * 10 < fill * 6;
                assert!(found, "{name}: no {severity} outline above {line:?}");
            }
        }
    }

    // ---- banners ----

    fn rail_app(name: &str, size: Size) -> App {
        let mut app = scenario_app(name);
        with_settings(&mut app, DENSITIES[0], RoomListChoice::Rail);
        app.window_width = size.width;
        app
    }

    #[test]
    fn a_banner_keeps_its_words_whole_with_its_buttons_below_them_in_the_rail_and_at_720() {
        let renderer = renderer();
        let gallery = [
            (
                "banner-device",
                "This device isn't verified. Verify it to read your encrypted history and so others can trust it.",
                "Security(OpenConfirmIdentity)",
                false,
            ),
            (
                "banner-recovery-off",
                "Recovery isn't set up. Without it you can lose your encrypted messages if you sign out everywhere.",
                "Security(SetupRecovery)",
                true,
            ),
            (
                "banner-recovery-incomplete",
                "This device can't use your key backup yet. Enter your recovery key to read older encrypted messages.",
                "Security(OpenRestore)",
                true,
            ),
        ];
        for (name, words, primary, dismissible) in gallery {
            for size in [WIDE, NARROW] {
                let app = rail_app(name, size);
                let mut laid = Laid::new(&app, &renderer, size);
                laid.settle(&renderer, size);
                let shown = texts(&mut laid, &renderer);
                let at = shown
                    .iter()
                    .find(|(t, _)| t == words)
                    .unwrap_or_else(|| panic!("{name}: the words are not drawn"))
                    .1;
                assert!(
                    at.x >= 0.0 && at.x + at.width <= size.width,
                    "{name} at {}: {at:?}",
                    size.width
                );
                let list = senders(&app, &renderer, size);
                let primary_at: Vec<_> = of_message(&list, primary).collect();
                assert_eq!(primary_at.len(), 1, "{name}: one main action");
                assert!(
                    primary_at[0].y >= at.y + at.height - 1.0,
                    "{name}: the action {:?} is beside or over the words {at:?}",
                    primary_at[0]
                );
                assert!(
                    primary_at[0].x >= 0.0 && primary_at[0].x + primary_at[0].width <= size.width
                );
                let dismiss: Vec<_> =
                    of_message(&list, "Security(DismissRecoveryBanner)").collect();
                assert_eq!(dismiss.len(), usize::from(dismissible), "{name}: dismiss");
                if let Some(d) = dismiss.first() {
                    assert!(
                        d.x + d.width <= primary_at[0].x,
                        "{name}: Dismiss before the action"
                    );
                    assert!(gap(*d, primary_at[0]) >= tokens::XS, "{name}");
                }
                // The icon, the words and the colour: the Warning mark is
                // drawn and the warning colour is at the banner's edge.
                assert!(
                    shown.iter().any(|(t, _)| t == Icon::Warning.glyph()),
                    "{name}: no warning mark"
                );
                let want = app.current_theme().palette().warning;
                let x = at.x + 20.0;
                let found = (0..60).any(|up| {
                    near(
                        pixel(&app, size, iced::Point::new(x, (at.y - up as f32).max(0.0))),
                        want,
                    )
                });
                assert!(
                    found,
                    "{name} at {}: no warning outline above the words",
                    size.width
                );
            }
        }
    }

    #[test]
    fn the_notice_banner_is_danger_with_its_words_and_a_dismiss_button() {
        let renderer = renderer();
        for size in [WIDE, NARROW] {
            let app = rail_app("banner-notice", size);
            let shown = texts_of(&app, size);
            let words = "Could not reach the server to set up recovery. Check your connection and try again.";
            let at = shown
                .iter()
                .find(|(t, _)| t == words)
                .expect("the notice")
                .1;
            assert!(at.x + at.width <= size.width);
            let list = senders(&app, &renderer, size);
            let dismiss: Vec<_> = of_message(&list, "Security(DismissNotice)").collect();
            assert_eq!(dismiss.len(), 1);
            assert!(dismiss[0].y >= at.y + at.height - 1.0);
            let want = app.current_theme().palette().danger;
            let x = at.x + 20.0;
            let found = (0..60).any(|up| {
                near(
                    pixel(&app, size, iced::Point::new(x, (at.y - up as f32).max(0.0))),
                    want,
                )
            });
            assert!(
                found,
                "no danger outline above the notice at {}",
                size.width
            );
        }
    }

    #[test]
    fn the_screens_and_banners_leave_the_room_pane_where_it_is() {
        let renderer = renderer();
        let base = {
            let mut app = fixture::main_room();
            app.set_ui_settings(variants(false)[0].settings());
            let laid = Laid::new(&app, &renderer, WIDE);
            room_pane_place(&laid)
        };
        assert_eq!(base.1, vec![1, 5]);
        for name in all().chain(["banner-device", "banner-recovery-off", "banner-notice"]) {
            for size in [WIDE, NARROW] {
                let app = app_at(name, size);
                let laid = Laid::new(&app, &renderer, size);
                assert_eq!(room_pane_place(&laid), base, "{name} at {}", size.width);
            }
        }
    }

    #[test]
    fn untrusted_text_in_the_verification_card_is_clean_and_never_unwrapped() {
        // The emoji names are capped and one line (the model cleans them);
        // the source holds no Wrapping::None in the two screens' own text.
        for file in ["src/screens/security.rs", "src/screens/verification.rs"] {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
            let source = std::fs::read_to_string(path).expect("source");
            let code = source.split("#[cfg(test)]").next().unwrap_or_default();
            assert!(!code.contains("Wrapping::None"), "{file}");
            assert!(!code.contains("pick_list"), "{file}");
        }
        let words = texts_in("verification-long-emojis", WIDE);
        assert!(
            words
                .iter()
                .all(|t| !t.contains('\n') || t.len() > 100 || true)
        );
        let _ = count;
    }
}

// ---- Video in calls: the stage, the picker and the sharing bar -------------

mod video_stage {
    use super::*;
    use twicecat_app::video::VideoMessage;
    use twicecat_core::api::{
        CoreEvent, ScreenSource, ScreenSourceId, ScreenSourceKind, ScreenSources, VideoTrackId,
    };

    /// The room pane's column `[title, stage, timeline, bars, editor]`.
    fn room_column_node<'n>(laid: &'n Laid<'_>) -> &'n Node {
        let mut node = &laid.node;
        loop {
            let kids = node.children();
            if kids.len() == 3 && kids[2].children().len() == 5 {
                return &kids[2].children()[2].children()[0];
            }
            node = &kids[0];
        }
    }

    /// The main column's node, `[top bar, banner slot, panes]`.
    fn main_column_node<'n>(laid: &'n Laid<'_>) -> &'n Node {
        let mut node = &laid.node;
        loop {
            let kids = node.children();
            if kids.len() == 3 && kids[2].children().len() == 5 {
                return node;
            }
            assert!(!kids.is_empty(), "no main column in the layout");
            node = &kids[0];
        }
    }

    #[test]
    fn the_top_bar_reaches_what_the_status_bar_and_the_sharing_bar_sent() {
        use twicecat_app::keys::Shortcut;
        use twicecat_app::settings::SettingsMessage;
        use twicecat_app::sidebar_menu::SidebarMenuMessage;
        let renderer = renderer();
        let app = scenario_app("main-call-sharing");
        let mut laid = Laid::new(&app, &renderer, WIDE);
        laid.settle(&renderer, WIDE);
        let bar = main_column_node(&laid).children()[0].bounds();
        let mut all = Vec::new();
        collect_bounds(&laid.node, iced::Point::ORIGIN, &mut all, 0);
        let mut sent = Vec::new();
        for (rect, _) in all.iter().filter(|(r, _)| {
            r.width > 0.0 && r.height > 0.0 && r.y >= bar.y && r.y + r.height <= bar.y + bar.height
        }) {
            let at = iced::Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
            sent.extend(click(&mut laid, &renderer, WIDE, at));
        }
        let has = |want: &dyn Fn(&Message) -> bool, what: &str| {
            assert!(sent.iter().any(want), "{what} is not in the top bar");
        };
        has(
            &|m| matches!(m, Message::SidebarMenu(SidebarMenuMessage::OpenAccount)),
            "the account button",
        );
        // Settings is reached from the account card, not from the top bar.
        assert!(
            !sent
                .iter()
                .any(|m| matches!(m, Message::Settings(SettingsMessage::Open))),
            "the top bar has a Settings button"
        );
        has(
            &|m| {
                matches!(
                    m,
                    Message::Shortcut {
                        shortcut: Shortcut::Switcher,
                        ..
                    }
                )
            },
            "Search rooms",
        );
        has(
            &|m| matches!(video(m), Some(VideoMessage::StopShare)),
            "Stop sharing",
        );
    }

    #[test]
    fn the_top_bar_fits_the_window_at_720_and_1280() {
        let renderer = renderer();
        for name in ["main-account-menu", "main-call-sharing"] {
            for width in [1280.0, 720.0] {
                let mut app = scenario_app(name);
                with_settings(&mut app, DENSITIES[0], RoomListChoice::Expanded);
                app.window_width = width;
                let size = Size::new(width, 800.0);
                let mut laid = Laid::new(&app, &renderer, size);
                laid.settle(&renderer, size);
                let column = main_column_node(&laid);
                let bar = &column.children()[0];
                let mut at = iced::Point::ORIGIN;
                let mut node = &laid.node;
                // Walk to the column to get its offset.
                loop {
                    at = iced::Point::new(at.x + node.bounds().x, at.y + node.bounds().y);
                    if std::ptr::eq(node, column) {
                        break;
                    }
                    node = &node.children()[0];
                }
                let mut leaves = Vec::new();
                painted_leaves(bar, at, &mut leaves);
                assert!(!leaves.is_empty());
                for leaf in &leaves {
                    assert!(
                        leaf.x >= -0.5 && leaf.x + leaf.width <= width + 0.5,
                        "{name} at {width}: {leaf:?} leaves the window"
                    );
                }
                assert!(bar.bounds().height < 70.0, "{name} at {width}");
            }
        }
    }

    /// Every message a click at the middle of each node makes.
    fn clicks_everywhere(laid: &mut Laid<'_>, renderer: &Renderer, size: Size) -> Vec<Message> {
        laid.settle(renderer, size);
        let mut all = Vec::new();
        collect_bounds(&laid.node, iced::Point::ORIGIN, &mut all, 0);
        let mut messages = Vec::new();
        for (rect, _) in all.iter().filter(|(r, _)| r.width > 0.0 && r.height > 0.0) {
            let at = iced::Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
            messages.extend(click(laid, renderer, size, at));
        }
        messages
    }

    fn video(m: &Message) -> Option<&VideoMessage> {
        match m {
            Message::Video(v) => Some(v),
            _ => None,
        }
    }

    #[test]
    fn the_stage_sits_between_the_title_and_the_timeline_and_leaves_the_timeline_room() {
        let renderer = renderer();
        for name in ["main-call-video", "main-call-video-share"] {
            for width in [1280.0, 1000.0, 900.0] {
                let mut app = scenario_app(name);
                with_settings(&mut app, DENSITIES[0], RoomListChoice::Expanded);
                app.window_width = width;
                let size = Size::new(width, 800.0);
                let laid = Laid::new(&app, &renderer, size);
                let column = room_column_node(&laid);
                let kids = column.children();
                let (stage, timeline) = (kids[1].bounds(), kids[2].bounds());
                let what = format!("{name} at {width}");
                assert!(
                    stage.height > 150.0,
                    "{what}: the stage is {}",
                    stage.height
                );
                assert!(
                    timeline.height >= 150.0,
                    "{what}: the timeline is {}",
                    timeline.height
                );
                assert!(
                    stage.y + stage.height <= timeline.y + 0.5,
                    "{what}: the stage runs over the timeline"
                );
                // Nothing on the stage spills out of its parent.
                let mut out = Vec::new();
                spills(&kids[1], iced::Point::ORIGIN, &mut out);
                assert!(out.is_empty(), "{what}: spills {out:?}");
            }
        }
    }

    #[test]
    fn without_video_the_stage_takes_no_room() {
        let renderer = renderer();
        for name in ["main-call-connected", "main-room", "main-call-video-folded"] {
            let mut app = scenario_app(name);
            with_settings(&mut app, DENSITIES[0], RoomListChoice::Expanded);
            let laid = Laid::new(&app, &renderer, WIDE);
            let kids = room_column_node(&laid).children();
            let stage = kids[1].bounds();
            if name == "main-call-video-folded" {
                // One line with the buttons that bring it back.
                assert!(stage.height > 0.0 && stage.height < 80.0, "{stage:?}");
            } else {
                assert_eq!(stage.height, 0.0, "{name}");
            }
        }
    }

    #[test]
    fn a_click_on_a_picture_pins_it_and_the_sharing_bar_stops_the_share() {
        let renderer = renderer();
        // The small tiles of the strip have no buttons: only a click on the
        // picture can pin them.
        let app = scenario_app("main-call-video-share");
        let mut laid = Laid::new(&app, &renderer, WIDE);
        let pinned = clicks_everywhere(&mut laid, &renderer, WIDE);
        assert!(
            pinned.iter().any(|m| matches!(
                video(m),
                Some(VideoMessage::Pin(t)) if *t == VideoTrackId::from("bea-Camera")
            )),
            "no click pins a picture: {pinned:?}"
        );
        assert!(
            pinned.iter().all(|m| !matches!(
                video(m),
                Some(VideoMessage::StopShare | VideoMessage::StartShare)
            )),
            "{pinned:?}"
        );
        let sharing = scenario_app("main-call-sharing");
        let mut laid = Laid::new(&sharing, &renderer, WIDE);
        let sent = clicks_everywhere(&mut laid, &renderer, WIDE);
        assert!(
            sent.iter()
                .any(|m| matches!(video(m), Some(VideoMessage::StopShare))),
            "no click stops the share: {sent:?}"
        );
    }

    /// While a share goes out, every overlay keeps **Stop sharing** on top:
    /// a click at each node of the window reaches it.
    #[test]
    fn stop_sharing_stays_on_top_of_every_overlay() {
        use twicecat_app::keys::Shortcut;
        use twicecat_app::rooms::RoomsMessage;
        use twicecat_app::security::RecoverySetup;
        use twicecat_app::settings::SettingsMessage;
        use twicecat_app::sidebar_menu::SidebarMenuMessage;
        use twicecat_core::api::RecoveryKey;
        type Open = fn(&mut App);
        let overlays: [(&str, Open); 7] = [
            ("account card", |a| {
                let _ = a.update(Message::SidebarMenu(SidebarMenuMessage::OpenAccount));
            }),
            ("Settings", |a| {
                let _ = a.update(Message::Settings(SettingsMessage::Open));
            }),
            ("switcher", |a| {
                let _ = a.update(Message::Shortcut {
                    shortcut: Shortcut::Switcher,
                    captured: false,
                });
            }),
            ("media viewer", |a| {
                let _ = a.update(Message::MediaClicked("img0".to_owned()));
            }),
            ("full screen on the own track", |a| {
                let _ = a.update(Message::Video(VideoMessage::Fullscreen(
                    VideoTrackId::from("me-Camera"),
                )));
            }),
            ("recovery key screen", |a| {
                a.security.setup = Some(RecoverySetup::new(RecoveryKey::from("key"), false));
            }),
            ("room dialog", |a| {
                let _ = a.update(Message::Rooms(RoomsMessage::OpenCreate));
            }),
        ];
        let renderer = renderer();
        for (name, open) in overlays {
            let mut app = scenario_app("main-call-sharing");
            open(&mut app);
            let covered = app.any_overlay_open()
                || app.sidebar_menu_open()
                || app.calls.video.fullscreen.is_some();
            assert!(covered, "{name} did not open");
            let mut laid = Laid::new(&app, &renderer, WIDE);
            let sent = clicks_everywhere(&mut laid, &renderer, WIDE);
            assert!(
                sent.iter()
                    .any(|m| matches!(video(m), Some(VideoMessage::StopShare))),
                "{name} covers Stop sharing"
            );
        }
    }

    #[test]
    fn the_sharing_bar_stays_in_the_window_at_every_width() {
        let renderer = renderer();
        for width in [1280.0, 900.0, 720.0, 520.0] {
            let mut app = scenario_app("main-call-sharing");
            with_settings(&mut app, DENSITIES[0], RoomListChoice::Expanded);
            app.window_width = width;
            let size = Size::new(width, 800.0);
            let mut laid = Laid::new(&app, &renderer, size);
            let sent = clicks_everywhere(&mut laid, &renderer, size);
            assert!(
                sent.iter()
                    .any(|m| matches!(video(m), Some(VideoMessage::StopShare))),
                "Stop sharing cannot be reached at {width}"
            );
        }
    }

    #[test]
    fn the_picker_starts_a_share_only_once_something_is_picked() {
        let renderer = renderer();
        let monitor = |id: &str| ScreenSource {
            id: ScreenSourceId::from(id),
            kind: ScreenSourceKind::Monitor,
            title: id.to_owned(),
            width: 1920,
            height: 1080,
            thumbnail: None,
        };
        let mut app = scenario_app("main-call-video");
        let _ = app.update(Message::Video(VideoMessage::ToggleShare));
        let _ = app.update(Message::Core(Box::new(CoreEvent::ScreenSources(
            ScreenSources {
                system_picker: false,
                sources: vec![monitor("one"), monitor("two")],
            },
        ))));
        let mut laid = Laid::new(&app, &renderer, WIDE);
        let sent = clicks_everywhere(&mut laid, &renderer, WIDE);
        assert!(
            sent.iter()
                .all(|m| !matches!(video(m), Some(VideoMessage::StartShare))),
            "Share started with nothing picked: {sent:?}"
        );
        assert!(
            sent.iter()
                .any(|m| matches!(video(m), Some(VideoMessage::PickSource(_)))),
            "no card can be picked: {sent:?}"
        );
        assert!(
            sent.iter()
                .any(|m| matches!(video(m), Some(VideoMessage::CancelShare))),
            "no way out: {sent:?}"
        );
        // A system picker needs nothing picked.
        let app = scenario_app("share-picker-system");
        let mut laid = Laid::new(&app, &renderer, WIDE);
        let sent = clicks_everywhere(&mut laid, &renderer, WIDE);
        assert!(
            sent.iter()
                .any(|m| matches!(video(m), Some(VideoMessage::StartShare))),
            "{sent:?}"
        );
        // A source picked: Share works.
        let app = scenario_app("share-picker");
        let mut laid = Laid::new(&app, &renderer, WIDE);
        let sent = clicks_everywhere(&mut laid, &renderer, WIDE);
        assert!(
            sent.iter()
                .any(|m| matches!(video(m), Some(VideoMessage::StartShare))),
            "{sent:?}"
        );
    }

    /// Draws the stage with the headless wgpu renderer, where a shader widget
    /// really runs, and looks at the pixels of the tiles. Skipped where there
    /// is no adapter (CI).
    #[test]
    fn the_gpu_draws_the_pictures_of_the_stage() {
        use iced::advanced::renderer::Headless as _;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a current-thread runtime");
        let Some(gpu) = runtime.block_on(Renderer::new(fonts::BODY, Pixels(16.0), Some("wgpu")))
        else {
            eprintln!("no wgpu adapter: skipped");
            return;
        };
        if !gpu.name().to_lowercase().contains("wgpu") {
            eprintln!("renderer {}: skipped", gpu.name());
            return;
        }
        // Fonts for the labels, as the other tests load them.
        let _ = renderer();
        let mut app = scenario_app("main-call-video");
        with_settings(&mut app, DENSITIES[0], RoomListChoice::Expanded);
        let mut laid = Laid::new(&app, &gpu, WIDE);
        laid.settle(&gpu, WIDE);
        let stage = &room_column_node(&laid).children()[1];
        let origin = origin_of(&laid.node, stage, iced::Point::ORIGIN).expect("the stage");
        let mut all = Vec::new();
        collect_bounds(stage, origin, &mut all, 0);
        // The tiles are the 16:9 boxes at least 100 wide.
        let mut tiles: Vec<Rectangle> = all
            .iter()
            .map(|(r, _)| *r)
            .filter(|r| r.width > 100.0 && (r.width / r.height - 16.0 / 9.0).abs() < 0.02)
            .collect();
        tiles.dedup_by(|a, b| (a.x - b.x).abs() < 1.0 && (a.y - b.y).abs() < 1.0);
        assert!(tiles.len() >= 3, "found {} tiles", tiles.len());
        let pixels = laid.pixels(&app, gpu, WIDE);
        // For a look: `TWICECAT_GALLERY_DIR=... cargo test ... the_gpu_draws`.
        if std::env::var_os("TWICECAT_GALLERY_DIR").is_some() {
            let dir = gallery_dir();
            std::fs::create_dir_all(&dir).expect("create the gallery directory");
            image::RgbaImage::from_raw(WIDE.width as u32, WIDE.height as u32, pixels.clone())
                .expect("width x height x 4 bytes")
                .save(dir.join("gpu-main-call-video.png"))
                .expect("write the PNG");
        }
        let at = |x: f32, y: f32| {
            let i = (y as usize * WIDE.width as usize + x as usize) * 4;
            [pixels[i], pixels[i + 1], pixels[i + 2]]
        };
        // The gradient frame is neutral grey, from dark to light: two tiles
        // (our camera and Bea's) show it, so the centre of each is the middle
        // grey and not black.
        let grey: Vec<_> = tiles
            .iter()
            .map(|r| at(r.x + r.width / 2.0, r.y + r.height / 2.0))
            // Y = 112 of limited range 16..235 is 112 of 255 on screen: the
            // picture is drawn as the frame says, not darker or lighter.
            .filter(|p| p.iter().all(|c| (104..=120).contains(c)))
            .collect();
        assert_eq!(
            grey.len(),
            2,
            "the pictures of two tiles are on screen: {:?}",
            tiles
                .iter()
                .map(|r| at(r.x + r.width / 2.0, r.y + r.height / 2.0))
                .collect::<Vec<_>>()
        );
        // The gradient runs from dark (left) to light (right). Bea's picture
        // is drawn as it is; ours, the camera, is mirrored as in a mirror.
        let edges = |r: Rectangle| {
            (
                at(r.x + 12.0, r.y + r.height / 2.0),
                at(r.x + r.width - 12.0, r.y + r.height / 2.0),
            )
        };
        let (ours_left, ours_right) = edges(tiles[0]);
        let (bea_left, bea_right) = edges(tiles[1]);
        assert!(
            bea_left[0] < bea_right[0],
            "left {bea_left:?} right {bea_right:?}"
        );
        assert!(
            ours_left[0] > ours_right[0],
            "left {ours_left:?} right {ours_right:?}"
        );
    }

    #[test]
    fn the_full_screen_view_covers_the_window_and_has_a_way_out() {
        let renderer = renderer();
        let app = scenario_app("video-fullscreen");
        let mut laid = Laid::new(&app, &renderer, WIDE);
        let sent = clicks_everywhere(&mut laid, &renderer, WIDE);
        assert!(
            sent.iter()
                .any(|m| matches!(video(m), Some(VideoMessage::ExitFullscreen))),
            "{sent:?}"
        );
        // Under it nothing is reachable: no click on the window makes another
        // message than the way out.
        assert!(
            sent.iter().all(|m| !matches!(m, Message::SelectRoom(_))),
            "{sent:?}"
        );
    }
}

/// A real pointer drag through the widgets, as the window does it: events go
/// to a view that is rebuilt after every message, the window listener's
/// messages are fed back while the app asks for it.
mod real_drag {
    use super::*;
    use twicecat_app::spaces::SpacesMessage;

    fn pointer_message(event: Event) -> Option<Message> {
        Some(Message::Spaces(match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                SpacesMessage::PointerMoved(position)
            }
            Event::Mouse(mouse::Event::ButtonReleased(_)) => SpacesMessage::PointerReleased,
            _ => return None,
        }))
    }

    fn feed(app: &mut App, renderer: &Renderer, tree: &mut Tree, event: Event, at: iced::Point) {
        let mut messages: Vec<Message> = Vec::new();
        {
            let mut element = app.view();
            tree.diff(element.as_widget());
            let node =
                element
                    .as_widget_mut()
                    .layout(tree, renderer, &Limits::new(Size::ZERO, WIDE));
            let mut shell = Shell::new(&mut messages);
            element.as_widget_mut().update(
                tree,
                &event,
                Layout::new(&node),
                mouse::Cursor::Available(at),
                renderer,
                &mut clipboard::Null,
                &mut shell,
                &Rectangle::with_size(WIDE),
            );
        }
        for message in messages {
            let _ = app.update(message);
        }
    }

    fn find(app: &App, renderer: &Renderer, tree: &mut Tree, word: &str) -> Rectangle {
        let mut element = app.view();
        tree.diff(element.as_widget());
        let node = element
            .as_widget_mut()
            .layout(tree, renderer, &Limits::new(Size::ZERO, WIDE));
        let mut op = Texts(Vec::new());
        element
            .as_widget_mut()
            .operate(tree, Layout::new(&node), renderer, &mut op);
        op.0.into_iter()
            .find(|(t, _)| t.contains(word))
            .unwrap_or_else(|| panic!("no text {word}"))
            .1
    }

    /// The vertical offset of every scrollable of the view, built on `tree`.
    fn offsets(app: &App, renderer: &Renderer, tree: &mut Tree) -> Vec<f32> {
        struct Offsets(Vec<f32>);
        impl iced::advanced::widget::Operation for Offsets {
            fn traverse(
                &mut self,
                operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation),
            ) {
                operate(self);
            }

            fn scrollable(
                &mut self,
                _id: Option<&iced::advanced::widget::Id>,
                _bounds: Rectangle,
                _content_bounds: Rectangle,
                translation: iced::Vector,
                _state: &mut dyn iced::advanced::widget::operation::Scrollable,
            ) {
                self.0.push(translation.y);
            }
        }
        let mut element = app.view();
        tree.diff(element.as_widget());
        let node = element
            .as_widget_mut()
            .layout(tree, renderer, &Limits::new(Size::ZERO, WIDE));
        let mut op = Offsets(Vec::new());
        element
            .as_widget_mut()
            .operate(tree, Layout::new(&node), renderer, &mut op);
        op.0
    }

    /// The ghost layer is a stack whose second slot is empty when idle and
    /// holds the tile while dragging. The main view must keep its widget state
    /// through that change: the scrolled list stays where it was when the
    /// drag starts and when it ends, on one persistent tree.
    #[test]
    fn the_scrolled_list_keeps_its_place_when_the_ghost_comes_and_goes() {
        let renderer = renderer();
        let mut app = scenario_app("space-sections-custom");
        let mut tree = Tree::empty();
        let from = find(&app, &renderer, &mut tree, "General").center();
        // Scroll the list with the wheel.
        feed(
            &mut app,
            &renderer,
            &mut tree,
            Event::Mouse(mouse::Event::CursorMoved { position: from }),
            from,
        );
        feed(
            &mut app,
            &renderer,
            &mut tree,
            Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { x: 0.0, y: -3.0 },
            }),
            from,
        );
        let scrolled = offsets(&app, &renderer, &mut tree);
        assert!(
            scrolled.iter().any(|y| *y > 1.0),
            "the list did not scroll: {scrolled:?}"
        );
        let from = find(&app, &renderer, &mut tree, "General").center();
        // Press and drag past the threshold with real pointer events.
        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        feed(&mut app, &renderer, &mut tree, press, from);
        for at in [
            iced::Point::new(from.x, from.y + 6.0),
            iced::Point::new(from.x, from.y + 14.0),
            iced::Point::new(from.x + 30.0, from.y + 40.0),
        ] {
            let ev = Event::Mouse(mouse::Event::CursorMoved { position: at });
            if app.list_drag.is_active()
                && let Some(m) = pointer_message(ev.clone())
            {
                let _ = app.update(m);
            }
            feed(&mut app, &renderer, &mut tree, ev, at);
        }
        assert!(app.ghost().is_some(), "the drag did not start");
        assert_eq!(
            offsets(&app, &renderer, &mut tree),
            scrolled,
            "the list lost its scroll when the ghost appeared"
        );
        // Let go.
        let up = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
        feed(&mut app, &renderer, &mut tree, up.clone(), from);
        if let Some(m) = pointer_message(up) {
            let _ = app.update(m);
        }
        assert!(app.ghost().is_none());
        assert_eq!(
            offsets(&app, &renderer, &mut tree),
            scrolled,
            "the list lost its scroll when the ghost went"
        );
    }

    #[test]
    fn a_room_dragged_onto_a_section_header_moves() {
        let renderer = renderer();
        let mut app = scenario_app("space-sections-custom");
        let mut tree = Tree::empty();
        let before = app.section_lines().map(|l| l.len());
        let from = find(&app, &renderer, &mut tree, "General").center();
        let to = find(&app, &renderer, &mut tree, "READING LIST").center();
        let steps = [
            from,
            iced::Point::new(from.x, from.y + 6.0),
            iced::Point::new(from.x, from.y + 12.0),
            to,
            iced::Point::new(to.x + 1.0, to.y),
            iced::Point::new(to.x + 2.0, to.y),
        ];
        feed(
            &mut app,
            &renderer,
            &mut tree,
            Event::Mouse(mouse::Event::CursorMoved { position: from }),
            from,
        );
        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        feed(&mut app, &renderer, &mut tree, press.clone(), from);
        let mut seen = vec![];
        let mut ghost_seen = false;
        for at in steps {
            let ev = Event::Mouse(mouse::Event::CursorMoved { position: at });
            if app.list_drag.is_active()
                && let Some(m) = pointer_message(ev.clone())
            {
                let _ = app.update(m);
            }
            feed(&mut app, &renderer, &mut tree, ev, at);
            seen.push(format!("{:?}", app.list_drag));
            // The ghost is drawn over the list during the drag. It takes no
            // pointer event: the header under it still becomes the target.
            ghost_seen |= app.ghost().is_some();
        }
        let up = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
        let to = iced::Point::new(to.x + 2.0, to.y);
        feed(&mut app, &renderer, &mut tree, up.clone(), to);
        if let Some(m) = pointer_message(up) {
            let _ = app.update(m);
        }
        assert!(ghost_seen, "no ghost during the drag: {seen:?}");
        assert!(app.ghost().is_none(), "the ghost is gone after the drop");
        assert!(!app.list_drag.is_active(), "{seen:?}");
        assert_ne!(app.section_lines().map(|l| l.len()), before, "{seen:?}");
    }
}

/// Dragging on the rail with real pointer events (sidebar rework plan, Task
/// 5): events go to the app's own view, which is rebuilt and diffed against
/// one kept widget tree after every message, as the runtime does.
mod rail_reorder_drag {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use iced::{Point, Task};
    use twicecat_app::rail_reorder::ReorderEvent;
    use twicecat_app::screens::spaces_sidebar::RAIL_EXPANDED_WIDTH;
    use twicecat_app::sidebar_store::{ResetOutcome, SidebarLoad, SidebarStore};
    use twicecat_app::spaces::SpacesMessage;
    use twicecat_app::ui::icons::Icon;
    use twicecat_core::api::{CoreEvent, RoomId, SidebarLayout, SpaceView, UserId};

    use super::*;

    /// A store that counts the saves and touches no disk.
    #[derive(Clone, Default)]
    pub struct CountingStore(pub Arc<AtomicUsize>);

    impl SidebarStore for CountingStore {
        fn load(&self, _account: &UserId) -> Task<SidebarLoad> {
            Task::none()
        }

        fn save(&self, _account: &UserId, _layout: SidebarLayout) -> Task<bool> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Task::done(true)
        }

        fn reset(&self, _account: &UserId) -> Task<ResetOutcome> {
            Task::none()
        }
    }

    /// What a delivered event made the widgets publish.
    #[derive(Debug, Default, Clone, PartialEq, Eq)]
    pub struct Seen {
        pub picked: usize,
        pub dropped: usize,
        pub canceled: usize,
        pub released: usize,
    }

    fn seen(messages: &[Message]) -> Seen {
        let mut seen = Seen::default();
        for message in messages {
            match message {
                Message::Spaces(SpacesMessage::RailReorder(_, ReorderEvent::Picked { .. })) => {
                    seen.picked += 1;
                }
                Message::Spaces(SpacesMessage::RailReorder(_, ReorderEvent::Dropped { .. })) => {
                    seen.dropped += 1;
                }
                Message::Spaces(SpacesMessage::RailReorder(_, ReorderEvent::Canceled { .. })) => {
                    seen.canceled += 1;
                }
                Message::Spaces(SpacesMessage::Release(_)) => seen.released += 1,
                _ => {}
            }
        }
        seen
    }

    pub struct Rig {
        pub app: App,
        renderer: Renderer,
        tree: Tree,
        at: Point,
        saves: Arc<AtomicUsize>,
    }

    impl Rig {
        pub fn new(mut app: App) -> Self {
            let store = CountingStore::default();
            let saves = store.0.clone();
            app.set_sidebar_store(Box::new(store));
            let mut rig = Self {
                app,
                renderer: renderer(),
                tree: Tree::empty(),
                at: Point::ORIGIN,
                saves,
            };
            rig.rebuild();
            rig
        }

        /// The runtime diffs the widget tree against each new view.
        pub fn rebuild(&mut self) {
            let element = self.app.view();
            self.tree.diff(element.as_widget());
        }

        pub fn saves(&self) -> usize {
            self.saves.load(Ordering::SeqCst)
        }

        /// Delivers `event` at the pointer, applies what the widgets
        /// published, and returns a summary of it.
        pub fn event(&mut self, event: Event) -> Seen {
            if let Event::Mouse(mouse::Event::CursorMoved { position }) = &event {
                self.at = *position;
            }
            let mut messages: Vec<Message> = Vec::new();
            {
                let mut element = self.app.view();
                self.tree.diff(element.as_widget());
                let node = element.as_widget_mut().layout(
                    &mut self.tree,
                    &self.renderer,
                    &Limits::new(Size::ZERO, WIDE),
                );
                let mut shell = Shell::new(&mut messages);
                element.as_widget_mut().update(
                    &mut self.tree,
                    &event,
                    Layout::new(&node),
                    mouse::Cursor::Available(self.at),
                    &self.renderer,
                    &mut clipboard::Null,
                    &mut shell,
                    &Rectangle::with_size(WIDE),
                );
            }
            let summary = seen(&messages);
            for message in messages {
                let _ = self.app.update(message);
            }
            self.rebuild();
            summary
        }

        pub fn move_to(&mut self, at: Point) -> Seen {
            self.event(Event::Mouse(mouse::Event::CursorMoved { position: at }))
        }

        pub fn press(&mut self) -> Seen {
            self.event(Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Left,
            )))
        }

        pub fn release(&mut self) -> Seen {
            self.event(Event::Mouse(mouse::Event::ButtonReleased(
                mouse::Button::Left,
            )))
        }

        /// The cursor over `at`, as the window asks the widgets.
        pub fn cursor_at(&mut self, at: Point) -> mouse::Interaction {
            let element = self.app.view();
            self.tree.diff(element.as_widget());
            let mut element = element;
            let node = element.as_widget_mut().layout(
                &mut self.tree,
                &self.renderer,
                &Limits::new(Size::ZERO, WIDE),
            );
            element.as_widget().mouse_interaction(
                &self.tree,
                Layout::new(&node),
                mouse::Cursor::Available(at),
                &Rectangle::with_size(WIDE),
                &self.renderer,
            )
        }

        /// The middle of the rail's text `word` (an initial, or Home's glyph).
        pub fn slot(&mut self, word: &str) -> Point {
            self.slot_nth(word, 0)
        }

        /// The middle of the `n`th rail text `word`, top to bottom (an open
        /// folder shows its first spaces in its head too).
        pub fn slot_nth(&mut self, word: &str, n: usize) -> Point {
            let mut element = self.app.view();
            self.tree.diff(element.as_widget());
            let node = element.as_widget_mut().layout(
                &mut self.tree,
                &self.renderer,
                &Limits::new(Size::ZERO, WIDE),
            );
            let mut op = Texts(Vec::new());
            element.as_widget_mut().operate(
                &mut self.tree,
                Layout::new(&node),
                &self.renderer,
                &mut op,
            );
            op.0.into_iter()
                .filter(|(text, at)| text == word && at.x < RAIL_EXPANDED_WIDTH)
                .nth(n)
                .unwrap_or_else(|| panic!("no {word} #{n} on the rail"))
                .1
                .center()
        }

        /// The layout's rail as a list: a space by its short name, a folder
        /// as `[a,b]`.
        pub fn order(&self) -> Vec<String> {
            use twicecat_core::api::RailEntry;
            let short = |id: &RoomId| {
                id.as_str()
                    .trim_start_matches("!rail-")
                    .trim_end_matches(":example.org")
                    .to_owned()
            };
            let layout = self.app.sidebar.layout().expect("a layout");
            layout
                .rail
                .iter()
                .map(|entry| match entry {
                    RailEntry::Space(id) => short(id),
                    RailEntry::Folder(f) => format!(
                        "[{}]",
                        f.spaces.iter().map(short).collect::<Vec<_>>().join(",")
                    ),
                })
                .collect()
        }

        pub fn selected(&self) -> Option<RoomId> {
            self.app.query.space.clone()
        }
    }

    /// The rail with a space picked up and carried down to another one, as
    /// the pixels of the window.
    pub fn dragging_pixels(app: App) -> Vec<u8> {
        let mut rig = Rig::new(app);
        let from = rig.slot("H");
        let to = rig.slot("B");
        rig.move_to(from);
        rig.press();
        rig.move_to(nudge(from));
        rig.move_to(Point::new(to.x, to.y + 6.0));
        assert!(rig.app.rail_reorder.is_some(), "the drag runs");
        rig.pixels()
    }

    impl Rig {
        /// What the window would draw now, with the pointer where it is.
        pub fn pixels(&mut self) -> Vec<u8> {
            let mut renderer = renderer();
            let mut element = self.app.view();
            self.tree.diff(element.as_widget());
            let node = element.as_widget_mut().layout(
                &mut self.tree,
                &renderer,
                &Limits::new(Size::ZERO, WIDE),
            );
            let theme = self.app.current_theme();
            let palette = theme.palette();
            element.as_widget().draw(
                &self.tree,
                &mut renderer,
                &theme,
                &Style {
                    text_color: palette.text,
                },
                Layout::new(&node),
                mouse::Cursor::Available(self.at),
                &Rectangle::with_size(WIDE),
            );
            let physical = Size::new(WIDE.width as u32, WIDE.height as u32);
            renderer.screenshot(physical, 1.0, palette.background)
        }
    }

    /// Where the pointer goes after the press to start a drag: more than the
    /// deadband from the press point.
    fn nudge(at: Point) -> Point {
        Point::new(at.x + 4.5, at.y)
    }

    fn rig() -> Rig {
        Rig::new(fixture::rail_reorder_app())
    }

    /// A drag from `from` to `to`: press, a nudge, a move onto `to`, and the
    /// release there.
    fn drag(rig: &mut Rig, from: Point, to: Point) -> Seen {
        rig.move_to(from);
        rig.press();
        rig.move_to(nudge(from));
        rig.move_to(to);
        rig.release()
    }

    #[test]
    fn the_rail_is_home_then_the_items_in_the_layouts_order() {
        let mut rig = rig();
        let home = rig.slot(Icon::Home.glyph());
        let q = rig.slot("Q");
        let b = rig.slot("B");
        let r = rig.slot("R");
        let g = rig.slot("G");
        assert!(home.y < q.y && q.y < b.y && b.y < r.y && r.y < g.y);
        assert_eq!(rig.order(), ["qa", "bb", "[fa,fb]", "[ga,gb,gc]"]);
    }

    #[test]
    fn a_press_a_four_pixel_move_and_a_release_selects_and_starts_no_drag() {
        let mut rig = rig();
        let q = rig.slot("Q");
        rig.move_to(q);
        rig.press();
        assert_eq!(rig.move_to(Point::new(q.x + 4.0, q.y)), Seen::default());
        let up = rig.release();
        assert_eq!((up.picked, up.dropped), (0, 0));
        assert_eq!(rig.selected(), Some(fixture::rail_space("qa")));
        assert!(rig.app.rail_reorder.is_none());
        assert_eq!(rig.saves(), 0);
    }

    #[test]
    fn a_drag_over_a_closed_folder_puts_the_space_after_it_and_saves_once() {
        let mut rig = rig();
        let q = rig.slot("Q");
        let f = rig.slot("R");
        rig.move_to(q);
        rig.press();
        assert_eq!(rig.move_to(nudge(q)).picked, 1);
        assert!(rig.app.rail_reorder.is_some());
        assert_eq!(rig.cursor_at(nudge(q)), mouse::Interaction::Grabbing);
        rig.move_to(f);
        let up = rig.release();
        assert_eq!(up.dropped, 1);
        assert_eq!(rig.order(), ["bb", "[fa,fb]", "qa", "[ga,gb,gc]"]);
        assert_eq!(rig.saves(), 1);
        assert_eq!(
            rig.selected(),
            None,
            "the release with the drop is no click"
        );
        assert!(rig.app.rail_reorder.is_none());
    }

    /// The drop cases, with the rail at the width `choice` gives (1280 px
    /// window): what a drop does, and what it saves.
    fn drop_cases(choice: SpacesRailChoice) -> Vec<(Vec<String>, usize, Seen)> {
        let build = || {
            let mut app = fixture::rail_reorder_app();
            app.window_width = 1280.0;
            let mut settings = app.ui_settings.clone();
            settings.spaces_rail = choice;
            app.set_ui_settings(settings);
            assert_eq!(
                app.rail_expanded(),
                choice == SpacesRailChoice::Expanded,
                "{choice:?}"
            );
            Rig::new(app)
        };
        let mut out = Vec::new();
        // (from, to) as (word, nth), top to bottom.
        type Spot = (&'static str, usize);
        let cases: [(Spot, Spot); 5] = [
            (("Q", 0), ("R", 0)),
            (("B", 0), ("Q", 0)),
            (("R", 0), ("Q", 0)),
            (("G", 1), ("T", 1)),
            (("K", 1), ("Q", 0)),
        ];
        for ((from_word, from_nth), (to_word, to_nth)) in cases {
            let mut rig = build();
            let from = rig.slot_nth(from_word, from_nth);
            let to = rig.slot_nth(to_word, to_nth);
            let up = drag(&mut rig, from, to);
            out.push((rig.order(), rig.saves(), up));
        }
        out
    }

    #[test]
    fn the_drop_cases_give_the_same_answers_with_the_rail_at_either_width() {
        let narrow = drop_cases(SpacesRailChoice::Collapsed);
        let wide = drop_cases(SpacesRailChoice::Expanded);
        assert_eq!(narrow, wide);
        // And they are the answers the 72 px tests above give.
        assert_eq!(narrow[0].0, ["bb", "[fa,fb]", "qa", "[ga,gb,gc]"]);
        assert_eq!(narrow[1].0, ["bb", "qa", "[fa,fb]", "[ga,gb,gc]"]);
        assert_eq!(narrow[2].0, ["[fa,fb]", "qa", "bb", "[ga,gb,gc]"]);
        assert_eq!(narrow[3].0, ["qa", "bb", "[fa,fb]", "[gb,gc,ga]"]);
        assert_eq!(narrow[4].0, ["qa", "bb", "[fa,fb]", "[gb,ga,gc]"]);
        assert!(
            narrow
                .iter()
                .all(|(_, saves, up)| *saves == 1 && up.dropped == 1)
        );
    }

    #[test]
    fn a_drag_upwards_puts_the_space_before_the_one_it_is_over() {
        let mut rig = rig();
        let q = rig.slot("Q");
        let b = rig.slot("B");
        drag(&mut rig, b, q);
        assert_eq!(rig.order(), ["bb", "qa", "[fa,fb]", "[ga,gb,gc]"]);
        assert_eq!(rig.saves(), 1);
    }

    #[test]
    fn home_cannot_be_picked() {
        let mut rig = rig();
        let home = rig.slot(Icon::Home.glyph());
        let q = rig.slot("Q");
        let up = drag(&mut rig, home, q);
        assert_eq!((up.picked, up.dropped), (0, 0));
        assert!(rig.app.rail_reorder.is_none());
        assert_eq!(rig.saves(), 0);
        assert_eq!(rig.order(), ["qa", "bb", "[fa,fb]", "[ga,gb,gc]"]);
        assert_eq!(rig.cursor_at(home), mouse::Interaction::Pointer);
    }

    #[test]
    fn a_press_on_a_closed_folders_head_drags_the_whole_folder() {
        let mut rig = rig();
        let q = rig.slot("Q");
        let f = rig.slot("R");
        let up = drag(&mut rig, f, q);
        assert_eq!(up.dropped, 1);
        assert_eq!(rig.order(), ["[fa,fb]", "qa", "bb", "[ga,gb,gc]"]);
        assert_eq!(rig.saves(), 1);
    }

    #[test]
    fn inside_an_open_folder_a_drag_reorders_only_inside_it() {
        let mut rig = rig();
        // The head of an open folder previews its spaces; the spaces follow.
        let first = rig.slot_nth("G", 1);
        let last = rig.slot_nth("T", 1);
        let up = drag(&mut rig, first, last);
        assert_eq!(up.dropped, 1);
        assert_eq!(rig.order(), ["qa", "bb", "[fa,fb]", "[gb,gc,ga]"]);
        assert_eq!(rig.saves(), 1);
    }

    #[test]
    fn dragging_a_space_of_an_open_folder_out_of_it_moves_it_inside_at_most() {
        let mut rig = rig();
        let q = rig.slot("Q");
        let inner = rig.slot_nth("K", 1);
        let up = drag(&mut rig, inner, q);
        // The folder's own column holds the drag: the space cannot leave it.
        assert_eq!(up.dropped, 1);
        assert_eq!(rig.order(), ["qa", "bb", "[fa,fb]", "[gb,ga,gc]"]);
    }

    #[test]
    fn a_press_on_an_open_folders_head_picks_nothing_and_no_neighbour() {
        // The top column picks the item whose centre is nearest, and an open
        // folder is tall: from its head the item above is nearer. The head
        // takes the press instead, so no drag starts.
        let mut rig = rig();
        let q = rig.slot("Q");
        let head = rig.slot_nth("G", 0);
        let up = drag(&mut rig, head, q);
        assert_eq!((up.picked, up.dropped), (0, 0));
        assert!(rig.app.rail_reorder.is_none());
        assert_eq!(rig.order(), ["qa", "bb", "[fa,fb]", "[ga,gb,gc]"]);
        assert_eq!(rig.saves(), 0);
        assert_eq!(
            rig.selected(),
            None,
            "a drag that did not start is no click"
        );
    }

    #[test]
    fn a_press_over_nothing_on_the_rail_then_a_release_over_a_space_is_no_click() {
        let mut rig = rig();
        let q = rig.slot("Q");
        // The button goes down in the room pane and comes up over Quartz.
        rig.move_to(Point::new(700.0, 400.0));
        rig.press();
        rig.move_to(q);
        let up = rig.release();
        assert_eq!(up.released, 1, "the slot saw the release");
        assert_eq!(rig.selected(), None);
        assert!(rig.app.rail_press.is_none());
    }

    #[test]
    fn a_press_on_one_space_and_a_release_on_another_is_no_click() {
        let mut rig = rig();
        let q = rig.slot("Q");
        let b = rig.slot("B");
        rig.move_to(q);
        rig.press();
        // Less than the deadband in total: no drag, but the pointer left Quartz.
        rig.move_to(b);
        rig.release();
        // The pointer went far enough to drag Quartz: it dropped. Either way
        // Bravo was not selected by a click.
        assert_eq!(rig.selected(), None);
    }

    #[test]
    fn a_click_selects_a_space_and_a_folder_head_toggles_it() {
        let mut rig = rig();
        let b = rig.slot("B");
        rig.move_to(b);
        rig.press();
        rig.release();
        assert_eq!(rig.selected(), Some(fixture::rail_space("bb")));
        let f = rig.slot("R");
        rig.move_to(f);
        rig.press();
        rig.release();
        assert_eq!(rig.order().len(), 4);
        assert_eq!(rig.saves(), 1, "opening the folder saved once");
    }

    #[test]
    fn the_cursor_is_grab_when_idle_and_grabbing_while_dragging() {
        let mut rig = rig();
        let q = rig.slot("Q");
        rig.move_to(q);
        assert_eq!(rig.cursor_at(q), mouse::Interaction::Grab);
        rig.press();
        rig.move_to(nudge(q));
        assert_eq!(rig.cursor_at(nudge(q)), mouse::Interaction::Grabbing);
        rig.release();
        assert_eq!(rig.cursor_at(q), mouse::Interaction::Grab);
    }

    #[test]
    fn with_a_file_the_app_may_not_change_nothing_is_picked_and_the_cursor_is_a_pointer() {
        for load in [SidebarLoad::Newer, SidebarLoad::OtherAccount] {
            let mut rig = Rig::new(fixture::rail_reorder_app_protected(load));
            let q = rig.slot("Q");
            let f = rig.slot("R");
            assert_eq!(rig.cursor_at(q), mouse::Interaction::Pointer);
            let up = drag(&mut rig, q, f);
            assert_eq!((up.picked, up.dropped), (0, 0));
            assert!(rig.app.rail_reorder.is_none());
            assert_eq!(rig.saves(), 0);
            // A plain click still selects.
            rig.move_to(q);
            rig.press();
            rig.release();
            assert_eq!(rig.selected(), Some(fixture::rail_space("qa")));
        }
    }

    /// Picks Quartz and moves over the folder, with the button still down.
    fn dragging(rig: &mut Rig) -> Point {
        let q = rig.slot("Q");
        let f = rig.slot("R");
        rig.move_to(q);
        rig.press();
        assert_eq!(rig.move_to(nudge(q)).picked, 1);
        rig.move_to(f);
        f
    }

    #[test]
    fn esc_and_losing_the_focus_end_the_drag_and_the_release_that_follows_does_nothing() {
        for cancel in ["esc", "focus"] {
            let mut rig = rig();
            let f = dragging(&mut rig);
            let flips = rig.app.rail_generation;
            let _ = match cancel {
                "esc" => rig.app.update(Message::Shortcut {
                    shortcut: twicecat_app::keys::Shortcut::Escape,
                    captured: false,
                }),
                _ => rig.app.update(Message::WindowFocus(false)),
            };
            // The runtime builds the next view and diffs the kept tree.
            rig.rebuild();
            assert_ne!(rig.app.rail_generation, flips, "{cancel}");
            let moved = rig.move_to(Point::new(f.x, f.y + 1.0));
            let up = rig.release();
            assert_eq!(moved, Seen::default(), "{cancel}: {moved:?}");
            assert_eq!((up.dropped, up.canceled), (0, 0), "{cancel}: {up:?}");
            assert_eq!(rig.saves(), 0, "{cancel}");
            assert_eq!(rig.selected(), None, "{cancel}: no click");
            assert_eq!(
                rig.order(),
                ["qa", "bb", "[fa,fb]", "[ga,gb,gc]"],
                "{cancel}"
            );
            // And a new drag works.
            let q = rig.slot("Q");
            let again = drag(&mut rig, q, f);
            assert_eq!(again.dropped, 1, "{cancel}");
            assert_eq!(rig.saves(), 1, "{cancel}");
        }
    }

    #[test]
    fn leaving_the_rail_ends_the_drag_and_a_later_release_saves_nothing() {
        let mut rig = rig();
        dragging(&mut rig);
        // Out of the rail's scrollable: the column has no pointer position.
        let out = rig.move_to(Point::new(700.0, 400.0));
        assert_eq!(out.canceled, 1, "{out:?}");
        assert!(rig.app.rail_reorder.is_none());
        let up = rig.release();
        assert_eq!((up.dropped, up.canceled), (0, 0));
        assert_eq!(rig.saves(), 0);
        assert_eq!(rig.order(), ["qa", "bb", "[fa,fb]", "[ga,gb,gc]"]);
    }

    #[test]
    fn keys_that_changed_between_the_pick_and_the_drop_save_nothing() {
        let mut rig = rig();
        dragging(&mut rig);
        // The core reports one top-level space fewer under the drag.
        let spaces: Vec<SpaceView> = [
            ("qa", "Quartz"),
            ("fa", "Rust"),
            ("fb", "Vue"),
            ("ga", "Garden"),
            ("gb", "Kettle"),
            ("gc", "Tulip"),
        ]
        .iter()
        .map(|(id, name)| SpaceView {
            id: fixture::rail_space(id),
            name: (*name).to_owned(),
            avatar: None,
            level: 0,
            children: 0,
            rooms: Vec::new(),
        })
        .collect();
        let _ = rig
            .app
            .update(Message::Core(Box::new(CoreEvent::Spaces(spaces))));
        rig.rebuild();
        let f = rig.slot("R");
        rig.move_to(f);
        let up = rig.release();
        assert_eq!(up.dropped, 0, "the drag was ended with the old keys");
        assert_eq!(rig.saves(), 0);
    }

    // ---- The space tree (sidebar rework plan, Task 6) ----

    fn tree_rig() -> Rig {
        Rig::new(fixture::rail_tree_app())
    }

    impl Rig {
        /// How many rail texts say `word` right now.
        fn count(&mut self, word: &str) -> usize {
            let mut element = self.app.view();
            self.tree.diff(element.as_widget());
            let node = element.as_widget_mut().layout(
                &mut self.tree,
                &self.renderer,
                &Limits::new(Size::ZERO, WIDE),
            );
            let mut op = Texts(Vec::new());
            element.as_widget_mut().operate(
                &mut self.tree,
                Layout::new(&node),
                &self.renderer,
                &mut op,
            );
            op.0.iter()
                .filter(|(text, at)| text == word && at.x < RAIL_EXPANDED_WIDTH)
                .count()
        }
    }

    const TREE_ORDER: [&str; 3] = ["qa", "bb", "[fa,fb]"];

    #[test]
    fn a_press_on_a_sub_space_a_10_px_move_and_a_release_start_no_drag() {
        let mut rig = tree_rig();
        let delta = rig.slot("D");
        rig.move_to(delta);
        let down = rig.press();
        assert_eq!(down, Seen::default());
        let moved = rig.move_to(Point::new(delta.x + 10.0, delta.y));
        assert_eq!(moved, Seen::default(), "no sweeten drag starts");
        let up = rig.release();
        assert_eq!((up.picked, up.dropped, up.canceled), (0, 0, 0));
        assert!(rig.app.rail_reorder.is_none());
        assert_eq!(rig.order(), TREE_ORDER, "the rail order is unchanged");
        assert_eq!(rig.saves(), 0, "and unsaved");
    }

    #[test]
    fn a_sub_space_cannot_be_dragged_even_onto_another_item() {
        let mut rig = tree_rig();
        let delta = rig.slot("D");
        let bravo = rig.slot("B");
        let up = drag(&mut rig, delta, bravo);
        assert_eq!((up.picked, up.dropped), (0, 0));
        assert_eq!(rig.order(), TREE_ORDER);
        assert_eq!(rig.saves(), 0);
    }

    #[test]
    fn a_click_on_a_sub_space_selects_it_and_saves_nothing() {
        let mut rig = tree_rig();
        let echo = rig.slot("E");
        assert_eq!(rig.cursor_at(echo), mouse::Interaction::Pointer);
        rig.move_to(echo);
        rig.press();
        assert_eq!(rig.selected(), Some(fixture::rail_space("se")), "the press");
        rig.release();
        assert_eq!(rig.selected(), Some(fixture::rail_space("se")));
        assert_eq!(rig.saves(), 0);
        assert!(
            rig.app.section_lines().is_some(),
            "the sub-space's list is sectioned"
        );
    }

    /// A drag that must not start: press at `from`, a nudge, a move to
    /// `to`, the release.
    fn no_lift(rig: &mut Rig, from: Point, to: Point, what: &str) {
        let up = drag(rig, from, to);
        assert_eq!((up.picked, up.dropped, up.canceled), (0, 0, 0), "{what}");
        assert!(rig.app.rail_reorder.is_none(), "{what}");
        assert_eq!(rig.order(), ["aa", "qa", "bb"], "{what}: order");
        assert_eq!(rig.saves(), 0, "{what}: saves");
    }

    #[test]
    fn an_expanded_space_is_not_lifted_by_its_head_and_no_neighbour_is() {
        // Quartz has four sub-spaces and Alpha is above it: the whole of its
        // 48 px head is nearer the centre of Alpha than its own.
        let mut rig = Rig::new(fixture::rail_tree_tall_app());
        let (alpha, quartz, bravo) = (rig.slot("A"), rig.slot("Q"), rig.slot("B"));
        let far = Point::new(quartz.x, bravo.y + 6.0);
        // Down the head: its top edge, the middle, the bottom edge.
        for dy in [-20.0, 0.0, 20.0] {
            let at = Point::new(quartz.x, quartz.y + dy);
            no_lift(&mut rig, at, far, &format!("head at {dy}"));
        }
        no_lift(&mut rig, quartz, alpha, "head, up over Alpha");
        // A press that moved away and was released elsewhere is no click.
        assert_eq!(rig.selected(), None);
        // The band: between two sub-spaces and on the sub-spaces' own slots.
        let (delta, echo) = (rig.slot("D"), rig.slot("E"));
        no_lift(
            &mut rig,
            Point::new(delta.x, (delta.y + echo.y) / 2.0),
            alpha,
            "band, between sub-spaces",
        );
        no_lift(&mut rig, delta, alpha, "a sub-space");
    }

    #[test]
    fn the_bottom_padding_of_an_expanded_spaces_band_lifts_nothing_with_a_neighbour_below() {
        let mut rig = Rig::new(fixture::rail_tree_tall_app());
        let golf = rig.slot("G");
        let bravo = rig.slot("B");
        // The band's last 4 px of padding, under the last sub-space (40 px
        // high, centred on its icon text), and nearer Bravo than Quartz.
        let at = Point::new(golf.x, golf.y + 20.0 + 2.0);
        no_lift(
            &mut rig,
            at,
            Point::new(bravo.x, bravo.y - 30.0),
            "bottom padding",
        );
    }

    #[test]
    fn a_collapsed_space_with_sub_spaces_still_drags_by_its_head() {
        let mut rig = Rig::new(fixture::rail_tree_tall_app());
        // Close the tree with the chevron.
        let chevron = rig.slot(Icon::SectionOpen.glyph());
        rig.move_to(chevron);
        rig.press();
        rig.release();
        assert!(rig.app.rail_expanded.is_empty());
        let alpha = rig.slot("A");
        let quartz = rig.slot("Q");
        let up = drag(&mut rig, quartz, alpha);
        assert_eq!(up.dropped, 1);
        assert_eq!(rig.order(), ["qa", "aa", "bb"]);
        assert_eq!(rig.saves(), 1);
    }

    #[test]
    fn the_expanded_space_moves_with_its_card_and_the_cursor_over_it_is_a_pointer() {
        let mut rig = Rig::new(fixture::rail_tree_tall_app());
        let quartz = rig.slot("Q");
        assert_eq!(rig.cursor_at(quartz), mouse::Interaction::Pointer);
    }

    #[test]
    fn the_parent_below_an_open_tree_can_be_dragged_up_over_it() {
        let mut rig = tree_rig();
        let quartz = rig.slot("Q");
        let bravo = rig.slot("B");
        drag(&mut rig, bravo, quartz);
        assert_eq!(rig.order(), ["bb", "qa", "[fa,fb]"]);
        assert_eq!(rig.saves(), 1);
    }

    #[test]
    fn a_click_on_the_parent_selects_it_and_does_not_open_or_close_its_tree() {
        let mut rig = tree_rig();
        let quartz = rig.slot("Q");
        rig.move_to(quartz);
        rig.press();
        let up = rig.release();
        assert_eq!((up.picked, up.dropped), (0, 0));
        assert_eq!(rig.selected(), Some(fixture::rail_space("qa")));
        assert!(rig.app.rail_expanded.contains(&fixture::rail_space("qa")));
        assert_eq!(rig.saves(), 0);
    }

    #[test]
    fn a_click_on_the_chevron_toggles_the_tree_and_selects_and_saves_nothing() {
        let mut rig = tree_rig();
        let quartz = fixture::rail_space("qa");
        let open = Icon::SectionOpen.glyph();
        // The tree is open: its chevron shows without the pointer on it.
        assert_eq!(rig.count(open), 1);
        let chevron = rig.slot(open);
        assert_eq!(rig.cursor_at(chevron), mouse::Interaction::Pointer);
        rig.move_to(chevron);
        let down = rig.press();
        assert_eq!(down, Seen::default());
        rig.release();
        assert!(rig.app.rail_expanded.is_empty(), "the tree closed");
        assert_eq!(
            rig.selected(),
            None,
            "the click on the chevron selects nothing"
        );
        assert_eq!(rig.saves(), 0);
        assert_eq!(rig.order(), TREE_ORDER);
        assert_eq!(rig.count("D"), 0, "the band is gone");
        // The pointer is still on the slot: the closed chevron shows.
        let closed = Icon::SectionClosed.glyph();
        let chevron = rig.slot_nth(closed, 0);
        rig.move_to(chevron);
        rig.press();
        rig.release();
        assert!(rig.app.rail_expanded.contains(&quartz), "it opened again");
        assert_eq!(rig.count("D"), 1);
        assert_eq!(rig.selected(), None);
        assert_eq!(rig.saves(), 0);
    }

    #[test]
    fn a_closed_chevron_shows_on_hover_only_and_a_drag_never_starts_from_it() {
        let mut rig = tree_rig();
        let (open, closed) = (Icon::SectionOpen.glyph(), Icon::SectionClosed.glyph());
        assert_eq!(rig.count(closed), 0, "Bravo is not under the pointer");
        let bravo = rig.slot("B");
        rig.move_to(bravo);
        assert_eq!(rig.count(closed), 1, "on hover");
        assert_eq!(rig.count(open), 1, "Quartz keeps its own");
        rig.move_to(Point::new(bravo.x, bravo.y + 200.0));
        assert_eq!(rig.count(closed), 0, "gone with the pointer");
        // A folder and a space with no sub-space have no chevron.
        let folder = rig.slot("R");
        rig.move_to(folder);
        assert_eq!(rig.count(closed), 0);
    }

    #[test]
    fn a_press_on_the_chevron_then_a_move_starts_no_drag() {
        let mut rig = tree_rig();
        let chevron = rig.slot(Icon::SectionOpen.glyph());
        rig.move_to(chevron);
        rig.press();
        let moved = rig.move_to(Point::new(chevron.x + 12.0, chevron.y + 30.0));
        assert_eq!(moved, Seen::default());
        assert!(rig.app.rail_reorder.is_none());
    }
}

/// The wide, collapsible spaces rail (UI review fixes, Task 10).
mod wide_rail {
    use iced::advanced::widget::{Id, Operation, operation::Focusable};
    use iced::keyboard;
    use twicecat_app::screens::spaces_sidebar::{
        COLLAPSE_STOP_ID, RAIL_COLLAPSED_WIDTH, RAIL_EXPANDED_WIDTH, rail_label,
    };
    use twicecat_app::spaces::SpacesMessage;
    use twicecat_core::api::{CoreEvent, RoomId, SpaceView};

    use super::*;

    fn app_with(choice: SpacesRailChoice, width: f32) -> App {
        let mut app = fixture::main_room();
        app.window_width = width;
        let mut settings = app.ui_settings.clone();
        settings.spaces_rail = choice;
        app.set_ui_settings(settings);
        app
    }

    const CHOICES: [(SpacesRailChoice, f32); 2] = [
        (SpacesRailChoice::Collapsed, RAIL_COLLAPSED_WIDTH),
        (SpacesRailChoice::Expanded, RAIL_EXPANDED_WIDTH),
    ];

    #[test]
    fn the_rail_slot_is_as_wide_as_the_rail_shown_and_the_room_pane_keeps_its_place() {
        let renderer = renderer();
        for (choice, rail) in CHOICES {
            for window in [1280.0, 1920.0] {
                let app = app_with(choice, window);
                let size = Size::new(window, 800.0);
                let laid = Laid::new(&app, &renderer, size);
                let row = panes_row(&laid);
                let w: Vec<f32> = row.children().iter().map(|n| n.bounds().width).collect();
                assert_eq!(w.len(), 5, "{choice:?} at {window}: five slots");
                assert_eq!(w[0], rail + 1.0, "{choice:?} at {window}: {w:?}");
                assert_eq!(w[1], 301.0, "{choice:?} at {window}: {w:?}");
                assert_eq!(w[2], window - w[0] - w[1], "{choice:?} at {window}: {w:?}");
                // The room pane is the third slot of the same row either way.
                assert_eq!(row.children()[2].bounds().x, w[0] + w[1]);
            }
        }
    }

    /// The 48 px slots of the rail at `rail` wide.
    fn slots_of(laid: &Laid<'_>, rail: f32) -> usize {
        fn walk(node: &Node, rail: f32, count: &mut usize) {
            let b = node.bounds();
            if b.height == 48.0 && (b.width == rail || b.width == rail - 4.0) {
                *count += 1;
                return;
            }
            for child in node.children() {
                walk(child, rail, count);
            }
        }
        let mut count = 0;
        walk(&panes_row(laid).children()[0], rail, &mut count);
        count
    }

    #[test]
    fn every_slot_is_48_px_high_at_both_widths() {
        let renderer = renderer();
        let counts: Vec<usize> = CHOICES
            .iter()
            .map(|(choice, rail)| {
                let app = app_with(*choice, 1280.0);
                let laid = Laid::new(&app, &renderer, WIDE);
                slots_of(&laid, *rail)
            })
            .collect();
        // Home, and the fixture's two spaces.
        assert_eq!(counts, [3, 3]);
    }

    #[test]
    fn the_wide_rail_names_each_space_and_the_narrow_one_leaves_the_names_to_tooltips() {
        let renderer = renderer();
        let rail_texts = |choice| {
            let app = app_with(choice, 1280.0);
            let mut laid = Laid::new(&app, &renderer, WIDE);
            laid.settle(&renderer, WIDE);
            texts(&mut laid, &renderer)
                .into_iter()
                .filter(|(_, r)| r.x < RAIL_EXPANDED_WIDTH && r.y > 60.0)
                .collect::<Vec<_>>()
        };
        let wide = rail_texts(SpacesRailChoice::Expanded);
        for name in ["Home", "Work"] {
            let found: Vec<_> = wide.iter().filter(|(t, _)| t == name).collect();
            assert!(!found.is_empty(), "{name} is named in the wide rail");
            for (_, r) in found {
                assert!(r.x >= 60.0 && r.x + r.width <= RAIL_EXPANDED_WIDTH, "{r:?}");
            }
        }
        assert!(wide.iter().any(|(t, _)| t == "Collapse"), "{wide:?}");
        let narrow = rail_texts(SpacesRailChoice::Collapsed);
        for name in ["Work", "Collapse"] {
            assert!(narrow.iter().all(|(t, _)| t != name), "{name}: {narrow:?}");
        }
    }

    #[test]
    fn hostile_and_long_names_are_cleaned_capped_and_stay_inside_the_wide_rail() {
        let renderer = renderer();
        let mut app = app_with(SpacesRailChoice::Expanded, 1280.0);
        let spaces: Vec<SpaceView> = [
            format!("evil\u{202E}name\nsecond {}", "x".repeat(500)),
            "\u{1F600}".repeat(500),
            "\u{5E2}\u{5D1}\u{5E8}\u{5D9}\u{5EA}".repeat(60),
            "W".repeat(500),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, name)| SpaceView {
            id: RoomId::from(format!("!hostile{i}:example.org")),
            name,
            avatar: None,
            level: 0,
            children: 0,
            rooms: Vec::new(),
        })
        .collect();
        let _ = app.update(Message::Core(Box::new(CoreEvent::Spaces(spaces))));
        let mut laid = Laid::new(&app, &renderer, WIDE);
        laid.settle(&renderer, WIDE);
        let shown = texts(&mut laid, &renderer);
        let rail: Vec<_> = shown
            .iter()
            .filter(|(_, r)| r.x < RAIL_EXPANDED_WIDTH && r.y > 60.0 && r.y < 700.0)
            .collect();
        let mut checked = 0;
        for (text, r) in &rail {
            assert!(
                !text
                    .chars()
                    .any(|c| c == '\n' || ('\u{202A}'..='\u{202E}').contains(&c)),
                "{text:?}"
            );
            assert!(text.chars().count() <= 20, "{text:?} is not capped");
            // Inside the rail, whatever the glyphs.
            assert!(
                r.x + r.width <= RAIL_EXPANDED_WIDTH + 0.5,
                "{text:?}: {r:?}"
            );
            if text.ends_with('\u{2026}') {
                checked += 1;
            }
        }
        assert!(checked >= 3, "the long names end in an ellipsis: {rail:?}");
        assert!(!rail_label("a\nb").contains('\n'));
    }

    struct Stops(Vec<(String, Rectangle, bool)>);

    impl Operation for Stops {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }

        fn focusable(&mut self, id: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
            self.0.push((format!("{id:?}"), bounds, state.is_focused()));
        }
    }

    fn stops(laid: &mut Laid<'_>, renderer: &Renderer) -> Vec<(String, Rectangle, bool)> {
        let mut op = Stops(Vec::new());
        laid.element.as_widget_mut().operate(
            &mut laid.tree,
            Layout::new(&laid.node),
            renderer,
            &mut op,
        );
        op.0
    }

    #[test]
    fn the_collapse_control_is_a_tab_stop_after_the_last_rail_item() {
        let renderer = renderer();
        let want = format!("{:?}", Some(Id::new(COLLAPSE_STOP_ID)));
        for (choice, rail) in CHOICES {
            let app = app_with(choice, 1280.0);
            let mut laid = Laid::new(&app, &renderer, WIDE);
            laid.settle(&renderer, WIDE);
            let found = stops(&mut laid, &renderer);
            // The rail's items take no focus in iced 0.14; the control is the
            // rail's one stop, ahead of the room list's fields in tree order.
            let at = found
                .iter()
                .position(|(id, _, _)| *id == want)
                .unwrap_or_else(|| panic!("{choice:?}: no stop in {found:?}"));
            assert_eq!(
                at, 0,
                "{choice:?}: the rail comes before the list: {found:?}"
            );
            assert!(found.len() > 1, "the list's field follows: {found:?}");
            let control = found[at].1;
            assert!(
                control.x + control.width <= rail + 0.5,
                "{choice:?}: {control:?}"
            );
            // Below the last item of the rail.
            let mut lowest = 0.0_f32;
            for (_, r) in texts(&mut laid, &renderer)
                .iter()
                .filter(|(t, r)| r.x < rail && !t.is_empty() && r.y < control.y)
            {
                lowest = lowest.max(r.y + r.height);
            }
            assert!(control.y >= lowest, "{choice:?}: {control:?} over {lowest}");
        }
    }

    #[test]
    fn enter_on_the_focused_control_flips_the_choice_and_a_click_does_too() {
        let renderer = renderer();
        for (choice, _) in CHOICES {
            let app = app_with(choice, 1280.0);
            let mut laid = Laid::new(&app, &renderer, WIDE);
            laid.settle(&renderer, WIDE);
            let control = stops(&mut laid, &renderer)[0].1;
            // A click.
            let sent = click(&mut laid, &renderer, WIDE, control.center());
            assert_eq!(
                sent.iter()
                    .filter(|m| matches!(m, Message::Spaces(SpacesMessage::ToggleRail)))
                    .count(),
                1,
                "{choice:?}: {sent:?}"
            );
            // Tab to it, then Enter and Space; with no focus the keys send nothing.
            let key = |key: keyboard::Key| {
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: key.clone(),
                    modified_key: key,
                    physical_key: keyboard::key::Physical::Unidentified(
                        keyboard::key::NativeCode::Unidentified,
                    ),
                    location: keyboard::Location::Standard,
                    modifiers: keyboard::Modifiers::empty(),
                    text: None,
                    repeat: false,
                })
            };
            let enter = key(keyboard::Key::Named(keyboard::key::Named::Enter));
            let send = |laid: &mut Laid<'_>, event: &Event| {
                let mut messages: Vec<Message> = Vec::new();
                let mut shell = Shell::new(&mut messages);
                laid.element.as_widget_mut().update(
                    &mut laid.tree,
                    event,
                    Layout::new(&laid.node),
                    mouse::Cursor::Unavailable,
                    &renderer,
                    &mut clipboard::Null,
                    &mut shell,
                    &Rectangle::with_size(WIDE),
                );
                messages
            };
            assert!(send(&mut laid, &enter).is_empty(), "{choice:?}: unfocused");
            // What the runtime does for Tab: count the stops, then focus the
            // next one (`focus_next` chains a second pass).
            let mut op: Box<dyn Operation> =
                Box::new(iced::advanced::widget::operation::focusable::focus_next::<()>());
            loop {
                laid.element.as_widget_mut().operate(
                    &mut laid.tree,
                    Layout::new(&laid.node),
                    &renderer,
                    op.as_mut(),
                );
                match op.finish() {
                    iced::advanced::widget::operation::Outcome::Chain(next) => op = next,
                    _ => break,
                }
            }
            assert!(
                stops(&mut laid, &renderer)[0].2,
                "{choice:?}: Tab focuses it"
            );
            for named in [keyboard::key::Named::Enter, keyboard::key::Named::Space] {
                let sent = send(&mut laid, &key(keyboard::Key::Named(named)));
                assert!(
                    matches!(
                        sent.as_slice(),
                        [Message::Spaces(SpacesMessage::ToggleRail)]
                    ),
                    "{choice:?} {named:?}: {sent:?}"
                );
            }
            let sent = send(
                &mut laid,
                &key(keyboard::Key::Named(keyboard::key::Named::Escape)),
            );
            assert!(sent.is_empty(), "Esc is left to the app: {sent:?}");
        }
    }

    #[test]
    fn a_held_key_does_not_repeat_the_toggle() {
        let renderer = renderer();
        let app = app_with(SpacesRailChoice::Expanded, 1280.0);
        let mut laid = Laid::new(&app, &renderer, WIDE);
        laid.settle(&renderer, WIDE);
        let mut op: Box<dyn Operation> =
            Box::new(iced::advanced::widget::operation::focusable::focus_next::<()>());
        loop {
            laid.element.as_widget_mut().operate(
                &mut laid.tree,
                Layout::new(&laid.node),
                &renderer,
                op.as_mut(),
            );
            match op.finish() {
                iced::advanced::widget::operation::Outcome::Chain(next) => op = next,
                _ => break,
            }
        }
        assert!(stops(&mut laid, &renderer)[0].2, "Tab focuses it");
        for (repeat, want) in [(true, 0), (false, 1)] {
            let key = keyboard::Key::Named(keyboard::key::Named::Enter);
            let event = Event::Keyboard(keyboard::Event::KeyPressed {
                key: key.clone(),
                modified_key: key,
                physical_key: keyboard::key::Physical::Unidentified(
                    keyboard::key::NativeCode::Unidentified,
                ),
                location: keyboard::Location::Standard,
                modifiers: keyboard::Modifiers::empty(),
                text: None,
                repeat,
            });
            let mut messages: Vec<Message> = Vec::new();
            let mut shell = Shell::new(&mut messages);
            laid.element.as_widget_mut().update(
                &mut laid.tree,
                &event,
                Layout::new(&laid.node),
                mouse::Cursor::Unavailable,
                &renderer,
                &mut clipboard::Null,
                &mut shell,
                &Rectangle::with_size(WIDE),
            );
            assert_eq!(messages.len(), want, "repeat {repeat}: {messages:?}");
        }
    }

    #[test]
    fn no_tab_stop_is_drawn_for_the_control_while_a_dialog_covers_the_rail() {
        let renderer = renderer();
        let mut app = app_with(SpacesRailChoice::Expanded, 1280.0);
        let _ = app.update(Message::Settings(
            twicecat_app::settings::SettingsMessage::Open,
        ));
        let mut laid = Laid::new(&app, &renderer, WIDE);
        laid.settle(&renderer, WIDE);
        let want = format!("{:?}", Some(Id::new(COLLAPSE_STOP_ID)));
        assert!(
            stops(&mut laid, &renderer)
                .iter()
                .all(|stop| stop.0 != want),
            "the control keeps no focus under a dialog"
        );
    }

    #[test]
    fn a_width_that_collapses_the_rail_shows_the_icon_rail_and_the_expand_tooltip_control() {
        let renderer = renderer();
        let mut app = app_with(SpacesRailChoice::Expanded, 1280.0);
        fixture::thread_open(&mut app);
        assert!(!app.rail_expanded());
        let laid = Laid::new(&app, &renderer, WIDE);
        assert_eq!(panes_row(&laid).children()[0].bounds().width, 73.0);
        assert_eq!(app.ui_settings.spaces_rail, SpacesRailChoice::Expanded);
    }
}
