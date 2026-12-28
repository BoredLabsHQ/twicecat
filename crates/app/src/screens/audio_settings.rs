//! The audio pages of Settings. What the microphone sends, and whether it is
//! open, is always written out at the top: a closed drop-down is never the only
//! place that says it.

use iced::widget::{Column, Row, button, checkbox, column, row, slider, space};
use iced::{Element, Fill, Length};
use twicecat_core::api::{AudioSettings, InputMode, NoiseSuppression};
use twicecat_ptt::{KeyboardBackend, Source};

use crate::audio_settings::{
    AudioMessage, AudioPage, AudioUi, ButtonChoice, GpuView, LevelChoice, ModeChoice, NO_GPU_FOUND,
    NoiseChoice, SimpleNoise, SkipChoice, Slider, backend_label, binding_words, bitrate_menu,
    device_menu, diagnostic_rows, diagnostics, dropout_words, gpu_name, gpu_status, gpu_used,
    gpu_view, is_silent, meter, meter_zone, mic_status, unloaded_mic_words, zone_words,
};
use crate::ptt::{BadBinding, SourceState};
use crate::state::{App, Message};
use crate::text_safety::one_line_capped;
use crate::ui::fonts;
use crate::ui::icons::{Icon, icon};
use crate::ui::kit::{self, Severity, banner, caption, muted, note, page_heading, words};
use crate::ui::tokens;

const LABEL_WIDTH: f32 = 150.0;
const VALUE_WIDTH: f32 = 72.0;
const DIAGNOSTIC_LABEL_WIDTH: f32 = 220.0;
const MAX_IDENTIFIER_CHARS: usize = 120;
const MAX_NOTICE_CHARS: usize = 300;
fn msg(message: AudioMessage) -> Message {
    Message::Audio(message)
}

/// An audio page of Settings. It repeats the call bar's notice, since Settings
/// covers the call bar.
pub fn detail(app: &App) -> Element<'_, Message> {
    let status = status_banner(app);
    let notice: Element<'_, Message> = match &app.calls.notice {
        Some(notice) => banner(Severity::Danger, one_line_capped(notice, MAX_NOTICE_CHARS)),
        None => space().into(),
    };
    column![status, notice, page_view(app)]
        .spacing(tokens::S)
        .into()
}

fn page_view(app: &App) -> Element<'_, Message> {
    let Some(settings) = &app.calls.settings else {
        return column![
            page_heading(app.audio_ui.page.label()),
            note("Loading the audio settings\u{2026}")
        ]
        .spacing(tokens::S)
        .into();
    };
    match app.audio_ui.page {
        AudioPage::Devices => devices_page(app, settings),
        AudioPage::Talking => talking_page(app, settings),
        AudioPage::Microphone => microphone_page(app, settings),
        AudioPage::Levels => levels_page(app, settings),
        AudioPage::MicTest => mic_test_page(app),
        AudioPage::Ringtone => ringtone_page(app, settings),
        AudioPage::OtherVoices => others_page(app, settings),
        AudioPage::Announce => announce_page(settings),
        AudioPage::Diagnostics => diagnostics_page(app),
    }
}

fn a_checkbox<'a>(
    label: &'a str,
    on: bool,
    toggle: Option<fn(bool) -> Message>,
) -> Element<'a, Message> {
    checkbox(on)
        .style(kit::checkbox_style)
        .label(label)
        .text_wrapping(kit::BANNER_WRAPPING)
        .on_toggle_maybe(toggle)
        .into()
}

fn devices_page<'a>(app: &'a App, settings: &'a AudioSettings) -> Element<'a, Message> {
    let mut page = column![
        page_heading(AudioPage::Devices.label()),
        device_rows(app, settings)
    ]
    .spacing(tokens::S);
    if app.calls.call.is_some() {
        page = page.push(note("A new device is used from the next call."));
    }
    page.into()
}

/// The microphone and speakers menus. A closed menu cuts a long name short, so
/// the device in use is written out under each.
fn device_rows<'a>(app: &'a App, settings: &'a AudioSettings) -> Element<'a, Message> {
    let empty = Vec::new();
    let (inputs, outputs) = app
        .calls
        .devices
        .as_ref()
        .map_or((&empty, &empty), |d| (&d.inputs, &d.outputs));
    let (input_menu, input) =
        device_menu(inputs, settings.input_device.as_ref(), &app.audio_ui.names);
    let (output_menu, output) = device_menu(
        outputs,
        settings.output_device.as_ref(),
        &app.audio_ui.names,
    );
    let in_use = |label: &str| caption(format!("In use: {}", one_line_capped(label, 200)));
    column![
        kit::setting_row(
            LABEL_WIDTH,
            "Microphone",
            kit::dropdown(input_menu, Some(input.clone()), |c| msg(
                AudioMessage::InputDevice(c)
            ))
        ),
        in_use(&input.label),
        kit::setting_row(
            LABEL_WIDTH,
            "Speakers",
            kit::dropdown(output_menu, Some(output.clone()), |c| msg(
                AudioMessage::OutputDevice(c)
            ))
        ),
        in_use(&output.label),
    ]
    .spacing(tokens::S)
    .into()
}

/// The Voice & audio page of Settings: the basics only, the rest is on the
/// audio pages of the advanced settings.
pub fn basics(app: &App) -> Element<'_, Message> {
    let Some(settings) = &app.calls.settings else {
        return column![
            page_heading("Voice & audio"),
            note("Loading the audio settings\u{2026}")
        ]
        .spacing(tokens::S)
        .into();
    };
    let status = status_banner(app);
    let ui = &app.audio_ui;
    let gpu = app.calls.gpu.as_ref();
    let noise = SimpleNoise::of(&settings.processing.noise_suppression);
    let mut talking = column![
        mode_menu(settings, "How you talk"),
        note(mode_note(&settings.input_mode)),
    ]
    .spacing(tokens::S);
    if matches!(settings.input_mode, InputMode::PushToTalk { .. }) {
        talking = talking
            .push(key_row(app, settings))
            .push(note(keyboard_note(app.ptt.keyboard())));
    }
    let in_call = app.calls.call.is_some();
    let mut test = column![mic_test_controls(app), level_meter(app),].spacing(tokens::S);
    if in_call {
        test = test.push(note("The test is not available during a call."));
    }
    column![
        page_heading("Voice & audio"),
        status,
        device_rows(app, settings),
        a_slider(ui, settings, Slider::MasterVolume, "Volume"),
        talking,
        kit::setting_row(
            LABEL_WIDTH,
            "Noise reduction",
            kit::dropdown(SimpleNoise::ALL, Some(noise), move |c: SimpleNoise| {
                msg(AudioMessage::Noise(
                    c.choice(&settings.processing.noise_suppression, gpu),
                ))
            })
        ),
        note(noise.words()),
        test,
    ]
    .spacing(tokens::M)
    .into()
}

fn status_banner(app: &App) -> Element<'_, Message> {
    match mic_status(app) {
        Some(status) => banner(status.severity, status.words),
        None => banner(Severity::Info, unloaded_mic_words(app)),
    }
}

fn mode_menu<'a>(settings: &AudioSettings, label: &'static str) -> Element<'a, Message> {
    kit::setting_row(
        LABEL_WIDTH,
        label,
        kit::dropdown(
            ModeChoice::ALL,
            Some(ModeChoice::of(&settings.input_mode)),
            |c| msg(AudioMessage::Mode(c)),
        ),
    )
}

/// The microphone cannot be tested during a call, which holds it.
fn mic_test_controls(app: &App) -> Element<'_, Message> {
    let start = if app.audio_ui.mic_test.is_some() {
        kit::primary_button("Stop the test", Some(msg(AudioMessage::MicTest)))
    } else {
        kit::secondary_button(
            "Test the microphone",
            app.calls
                .call
                .is_none()
                .then_some(msg(AudioMessage::MicTest)),
        )
    };
    row![
        start,
        a_checkbox(
            "Hear myself (use headphones)",
            app.audio_ui.loopback,
            Some(|on| msg(AudioMessage::Loopback(on))),
        ),
    ]
    .spacing(tokens::M)
    .align_y(iced::Center)
    .into()
}

fn value_text(slider: Slider, value: f32) -> String {
    match slider {
        Slider::InputGain => format!("{value:+.1} dB"),
        Slider::MasterVolume | Slider::CallSoundsVolume => format!("{value:.0}\u{a0}%"),
        Slider::MicCleaningLimit | Slider::OthersCleaningLimit | Slider::AutoGainMax => {
            format!("{value:.0} dB")
        }
        Slider::Threshold => format!("{value:.0} dB"),
        Slider::ReleaseDelay => format!("{value:.0} ms"),
    }
}

pub fn source_name(source: Source) -> &'static str {
    match source {
        Source::Hotkey => "Global shortcut",
        Source::Portal => "Desktop shortcut",
        Source::Mouse => "Mouse button",
        Source::Gamepad => "Gamepad",
        Source::Window | Source::WindowMouse => "Twicecat's window",
    }
}

pub fn source_line(source: Source, state: &SourceState) -> String {
    match state {
        SourceState::Ready(trigger) if trigger.is_empty() => {
            format!("{}: ready.", source_name(source))
        }
        SourceState::Ready(trigger) if source == Source::Mouse => format!(
            "{}: ready, press {}.",
            source_name(source),
            crate::audio_settings::mouse_words(trigger)
        ),
        SourceState::Ready(trigger) if source == Source::Hotkey => format!(
            "{}: ready, press {}.",
            source_name(source),
            crate::audio_settings::key_label(trigger)
        ),
        SourceState::Ready(trigger) => format!(
            "{}: ready, press {}.",
            source_name(source),
            crate::text_safety::one_line_capped(trigger, 80)
        ),
        SourceState::Unavailable(reason) => format!(
            "{}: not available ({}).",
            source_name(source),
            crate::text_safety::one_line_capped(reason, 200)
        ),
    }
}

pub fn keyboard_note(keyboard: KeyboardBackend) -> &'static str {
    match keyboard {
        #[cfg(not(target_os = "macos"))]
        KeyboardBackend::Hotkey => {
            "During a call, the mic test, or while this card is open, the key works in every \
             app, and they still receive it: a letter still types while you talk. It also \
             works in Twicecat's window."
        }
        #[cfg(target_os = "macos")]
        KeyboardBackend::Hotkey => {
            "During a call, the mic test, or while this card is open, the key works in every \
             app, and other apps do not receive it. It also works in Twicecat's window."
        }
        KeyboardBackend::Portal => {
            "On Wayland the desktop asks once to confirm the shortcut, and may give it another \
             key: the key it chose is shown below. It also works in Twicecat's window."
        }
        KeyboardBackend::WindowOnly => {
            "There is no global shortcut here (game mode, or no desktop shortcut service): the \
             key works while Twicecat's window has focus. A gamepad button works everywhere."
        }
    }
}

/// `keyboard` also says whether the mouse is seen outside the window.
pub fn mouse_note(keyboard: KeyboardBackend) -> &'static str {
    match keyboard {
        KeyboardBackend::Hotkey => {
            "The mouse button works in every app too, and they still receive its clicks: \
             pick one no app you talk in needs."
        }
        KeyboardBackend::Portal => {
            "On Wayland the mouse button works only while Twicecat's window has focus."
        }
        KeyboardBackend::WindowOnly => "The mouse button works while Twicecat's window has focus.",
    }
}

fn mode_note(mode: &InputMode) -> &'static str {
    match mode {
        InputMode::VoiceActivity { .. } => {
            "Your voice is sent whenever the microphone hears you above the level set under \
             Microphone. The microphone is open for the whole call."
        }
        InputMode::PushToTalk { toggle: false, .. } => {
            "Nothing is sent until you hold the key, the mouse button or the gamepad button, \
             and for a moment after you let go."
        }
        InputMode::PushToTalk { toggle: true, .. } => {
            "Nothing is sent until you press the key, the mouse button or the gamepad button; \
             it keeps sending until you press it again."
        }
    }
}

fn talking_page<'a>(app: &'a App, settings: &'a AudioSettings) -> Element<'a, Message> {
    let mut page = column![
        page_heading(AudioPage::Talking.label()),
        mode_menu(settings, "Send"),
        note(mode_note(&settings.input_mode)),
    ]
    .spacing(tokens::S);
    match settings.input_mode {
        InputMode::VoiceActivity { .. } => {
            page = page
                .push(note(
                    "The level at which your voice is sent is set under Microphone, in the \
                     voice activity gate. The mic test's level line says when your voice \
                     would be sent.",
                ))
                .push(
                    kit::secondary_button(
                        "Open the gate settings",
                        Some(msg(AudioMessage::Page(AudioPage::Microphone))),
                    )
                    .width(Length::Shrink),
                );
        }
        InputMode::PushToTalk { .. } => {
            page = page
                .push(key_row(app, settings))
                .push(kit::setting_row(
                    LABEL_WIDTH,
                    "Gamepad button",
                    button_menu(settings),
                ))
                .push(a_slider(
                    &app.audio_ui,
                    settings,
                    Slider::ReleaseDelay,
                    "Release delay",
                ))
                .push(note(
                    "Keeps sending this long after you let go, so word endings are not cut.",
                ))
                .push(note(keyboard_note(app.ptt.keyboard())));
            if let Some(setup) = app.ptt.setup() {
                for bad in &setup.bad {
                    page = page.push(banner(Severity::Danger, bad_binding_words(bad)));
                }
            }
            for (source, state) in &app.ptt.sources {
                let line = source_line(*source, state);
                page = page.push(match state {
                    SourceState::Ready(_) => Row::new()
                        .push(icon(Icon::Check))
                        .push(words(line).size(tokens::BODY).style(muted).width(Fill))
                        .spacing(tokens::S)
                        .into(),
                    SourceState::Unavailable(_) => banner(Severity::Warning, line),
                });
            }
        }
    }
    page.into()
}

fn bad_binding_words(bad: &BadBinding) -> &'static str {
    match bad {
        BadBinding::Key => "The saved key cannot be used: set it again.",
        BadBinding::Mouse => "The saved mouse button cannot be used: pick it again.",
        BadBinding::Button => "The saved gamepad button cannot be used: pick it again.",
    }
}

pub const CAPTURING_WORDS: &str = "Press a key\u{2026}";

/// Shown under the key row while it waits for a key.
pub const CAPTURING_HINT: &str = "Press the key together with the modifiers you want (Ctrl, \
     Shift, Alt), or a mouse button other than left and right. Esc cancels.";

/// The key row. It keeps the same widgets whether it waits or not, so the focus
/// stays where it is when the capture starts or ends.
fn key_row<'a>(app: &'a App, settings: &'a AudioSettings) -> Element<'a, Message> {
    let ui = &app.audio_ui;
    let bindings = &settings.push_to_talk;
    let bound = bindings.key.as_deref().or(bindings.mouse_button.as_deref());
    let shown = if ui.capturing {
        words(CAPTURING_WORDS).size(tokens::BODY_LARGE)
    } else {
        words(one_line_capped(
            &binding_words(bindings.key.as_deref(), bindings.mouse_button.as_deref()),
            MAX_IDENTIFIER_CHARS,
        ))
        .font(fonts::MONO)
    };
    let action = if ui.capturing {
        kit::secondary_button("Cancel", Some(msg(AudioMessage::CancelCapture)))
    } else {
        kit::secondary_button("Set key\u{2026}", Some(msg(AudioMessage::CaptureKey)))
    };
    let clear = kit::secondary_button(
        "Clear",
        (bound.is_some() && !ui.capturing).then_some(msg(AudioMessage::ClearKey)),
    );
    let control = row![kit::focus_surface(shown, ui.capturing), action, clear]
        .spacing(tokens::S)
        .align_y(iced::Center);
    let hint: Element<'a, Message> = if ui.capturing {
        caption(CAPTURING_HINT)
    } else if let Some(why) = ui.capture_note {
        banner(Severity::Warning, why)
    } else {
        space().into()
    };
    let mut rows = column![
        kit::setting_row(LABEL_WIDTH, "Push-to-talk key", control),
        hint
    ]
    .spacing(tokens::XS);
    if bindings.mouse_button.is_some() {
        rows = rows.push(note(mouse_note(app.ptt.keyboard())));
    }
    rows.into()
}

fn button_menu(settings: &AudioSettings) -> Element<'_, Message> {
    let (menu, chosen) = ButtonChoice::menu(settings.push_to_talk.gamepad_button.as_deref());
    kit::dropdown(menu, Some(chosen), |c| msg(AudioMessage::Button(c)))
}

fn a_slider<'a>(
    ui: &AudioUi,
    settings: &AudioSettings,
    which: Slider,
    label: &'a str,
) -> Element<'a, Message> {
    a_slider_when(ui, settings, which, label, true)
}

/// [`a_slider`] that can be switched off. iced's slider takes no keyboard
/// focus, so − and + do; it would also take Ctrl + wheel (the zoom) as a step,
/// hence `no_wheel`.
fn a_slider_when<'a>(
    ui: &AudioUi,
    settings: &AudioSettings,
    which: Slider,
    label: &'a str,
    live: bool,
) -> Element<'a, Message> {
    let (lo, hi) = which.range();
    let value = ui.shown(which, settings);
    let nudge = |glyph: Icon, up: bool| {
        button(icon(glyph))
            .padding([tokens::XS, tokens::M])
            .style(kit::secondary_style)
            .on_press_maybe(live.then(|| msg(AudioMessage::Step(which, up))))
    };
    let control: Element<'a, Message> = if live {
        crate::ui::guard::no_wheel(
            slider(lo..=hi, value, move |v| msg(AudioMessage::Slide(which, v)))
                .step(which.drag_step())
                .on_release(msg(AudioMessage::SlideReleased))
                .width(Fill),
        )
    } else {
        kit::disabled_bar((value - lo) / (hi - lo))
    };
    let shown = words(value_text(which, value)).width(Length::Fixed(VALUE_WIDTH));
    kit::setting_row(
        LABEL_WIDTH,
        label,
        row![
            nudge(Icon::Minus, false),
            control,
            nudge(Icon::Plus, true),
            if live { shown } else { shown.style(muted) },
        ]
        .spacing(tokens::S)
        .align_y(iced::Center),
    )
}

fn limit_slider<'a>(
    ui: &AudioUi,
    settings: &AudioSettings,
    which: Slider,
    label: &'a str,
) -> Element<'a, Message> {
    a_slider(ui, settings, which, label)
}

fn gpu_block(app: &App) -> Element<'_, Message> {
    let gpu = app.calls.gpu.as_ref();
    let title = row![
        icon(Icon::Gpu),
        words("Graphics card").size(tokens::BODY_LARGE)
    ]
    .spacing(tokens::S)
    .align_y(iced::Center);
    let mut block = column![title].spacing(tokens::S);
    match gpu_view(gpu) {
        GpuView::Looking => {
            block = block.push(banner(Severity::Info, gpu_status(gpu)));
        }
        GpuView::NotInBuild => {
            block = block.push(banner(Severity::Info, gpu_status(gpu)));
        }
        GpuView::NoneFound => {
            block = block
                .push(banner(
                    Severity::Warning,
                    "No GPU is used: noise cleaning runs on the CPU.",
                ))
                .push(kit::empty_state("No usable GPU found", NO_GPU_FOUND));
        }
        GpuView::Found {
            in_use,
            running,
            others,
            fallback,
        } => {
            let mut tags = Row::new().spacing(tokens::S).align_y(iced::Center);
            tags = tags.push(if running {
                kit::severity_tag(Severity::Success, gpu_name(in_use))
            } else {
                kit::tag(gpu_name(in_use))
            });
            for backend in others {
                tags = tags.push(kit::outline_tag(gpu_name(backend)));
            }
            block = block
                .push(note(gpu_status(gpu)))
                .push(tags.wrap().vertical_spacing(tokens::XS));
            if let Some(fallback) = fallback {
                block = block.push(banner(Severity::Warning, fallback));
            }
        }
    }
    kit::card(block)
}

fn microphone_page<'a>(app: &'a App, settings: &'a AudioSettings) -> Element<'a, Message> {
    let p = &settings.processing;
    let mut page = noise_block(app, settings);
    page = page
        .push(gpu_block(app))
        .push(a_checkbox(
            "Echo cancellation",
            p.echo_cancellation,
            Some(|on| msg(AudioMessage::EchoCancellation(on))),
        ))
        .push(a_checkbox(
            "Also remove other apps' sound (a game, a video)",
            p.cancel_system_audio,
            p.echo_cancellation
                .then_some(|on| msg(AudioMessage::CancelSystemAudio(on))),
        ))
        .push(a_checkbox(
            "Automatic gain",
            p.auto_gain,
            Some(|on| msg(AudioMessage::AutoGain(on))),
        ));
    page = if p.auto_gain {
        page.push(a_slider(
            &app.audio_ui,
            settings,
            Slider::AutoGainMax,
            "Most boost",
        ))
    } else {
        page.push(note("Set the level with Microphone gain, under Levels."))
    };
    page = page
        .push(a_checkbox(
            "Remove low rumble",
            p.high_pass,
            Some(|on| msg(AudioMessage::HighPass(on))),
        ))
        .push(note(
            "These run together in this order: low rumble, echo, noise, gain. One noise \
             suppressor runs at a time. Removing other apps' sound needs echo cancellation \
             (Linux with PipeWire, Windows). Processing outside Twicecat (NVIDIA Broadcast, \
             Krisp) is not detected: turn ours off if you use it.",
        ))
        .push(gate_block(app, settings));
    page.into()
}

fn noise_block<'a>(app: &'a App, settings: &'a AudioSettings) -> Column<'a, Message> {
    let p = &settings.processing;
    let gpu = app.calls.gpu.as_ref();
    let chosen = NoiseChoice::of(&p.noise_suppression, gpu);
    let mut page = column![
        page_heading(AudioPage::Microphone.label()),
        kit::setting_row(
            LABEL_WIDTH,
            "Noise suppression",
            kit::dropdown(
                NoiseChoice::menu(gpu, &p.noise_suppression),
                Some(chosen),
                |c| msg(AudioMessage::Noise(c))
            )
        ),
        // A closed menu cuts a long choice short: it is written out here.
        caption(format!("In use: {chosen}")),
    ]
    .spacing(tokens::S);
    match p.noise_suppression {
        NoiseSuppression::WebRtc { level } => {
            page = page.push(kit::setting_row(
                LABEL_WIDTH,
                "Strength",
                kit::dropdown(LevelChoice::ALL, Some(LevelChoice(level)), |c| {
                    msg(AudioMessage::Level(c))
                }),
            ));
        }
        NoiseSuppression::DeepFilter { .. } => {
            page = page.push(limit_slider(
                &app.audio_ui,
                settings,
                Slider::MicCleaningLimit,
                "Most removed",
            ));
            // Once it runs, its model is there; a missing one is reported when
            // a call or mic test starts.
            match app.calls.gpu.as_ref().and_then(|g| g.running) {
                Some(running) => page = page.push(note(backend_label(running))),
                None => {
                    page = page.push(note(
                        "Without its model, RNNoise runs instead (scripts/fetch-models.sh).",
                    ));
                }
            }
        }
        NoiseSuppression::Off | NoiseSuppression::RnNoise => {}
    }
    page
}

fn gate_block<'a>(app: &'a App, settings: &'a AudioSettings) -> Element<'a, Message> {
    let mut block =
        column![words("Voice activity gate").size(tokens::BODY_LARGE)].spacing(tokens::S);
    match settings.input_mode {
        InputMode::VoiceActivity { automatic, .. } => {
            block = block.push(a_checkbox(
                "Set the level automatically",
                automatic,
                Some(|on| msg(AudioMessage::AutoThreshold(on))),
            ));
            if !automatic {
                block = block.push(a_slider(
                    &app.audio_ui,
                    settings,
                    Slider::Threshold,
                    "Send above",
                ));
            }
            block = block.push(note(
                "The mic test's level line says when your voice would be sent.",
            ));
        }
        InputMode::PushToTalk { .. } => {
            block = block.push(note(
                "The gate is used in voice activity mode. You send with push-to-talk now: the \
                 key decides. Change it under Talking.",
            ));
        }
    }
    block.into()
}

/// The input meter and its words. Always the same two lines, so nothing jumps.
fn level_meter(app: &App) -> Element<'_, Message> {
    let in_use = app.audio_ui.mic_test.is_some() || app.calls.call.is_some();
    let (fill, zone, label, zone_label) = match app.calls.level.filter(|_| in_use) {
        Some(level) => {
            let (fill, label) = meter(level);
            let zone = meter_zone(level.rms_db);
            let words = if is_silent(level) {
                "No sound."
            } else {
                zone_words(zone)
            };
            (fill, zone, label, words)
        }
        None => (
            0.0,
            Severity::Success,
            if in_use {
                "Waiting for the microphone\u{2026}".to_owned()
            } else {
                "No level: the microphone is closed.".to_owned()
            },
            "",
        ),
    };
    column![
        kit::meter_bar(fill, zone),
        row![
            words(label).size(tokens::BODY).width(Fill),
            words(zone_label).size(tokens::BODY),
        ]
        .spacing(tokens::S)
    ]
    .spacing(tokens::XS)
    .into()
}

fn levels_page<'a>(app: &'a App, settings: &'a AudioSettings) -> Element<'a, Message> {
    let ui = &app.audio_ui;
    column![
        page_heading(AudioPage::Levels.label()),
        level_meter(app),
        a_slider(ui, settings, Slider::InputGain, "Microphone gain"),
        a_slider(ui, settings, Slider::MasterVolume, "Volume"),
        kit::setting_row(
            LABEL_WIDTH,
            "Voice quality",
            kit::dropdown(
                bitrate_menu(settings.voice_bitrate_kbps),
                Some(crate::audio_settings::Bitrate(settings.voice_bitrate_kbps)),
                |b| msg(AudioMessage::Bitrate(b))
            )
        ),
        note("Higher sounds better and uses more data; 64 kb/s is near transparent for voice."),
    ]
    .spacing(tokens::S)
    .into()
}

fn mic_test_page(app: &App) -> Element<'_, Message> {
    let mut page = column![
        page_heading(AudioPage::MicTest.label()),
        mic_test_controls(app),
    ]
    .spacing(tokens::S);
    if app.calls.call.is_some() {
        page = page.push(note("The mic test is not available during a call."));
    }
    page.push(level_meter(app)).into()
}

/// The extras are switched off with the master instead of hidden, so the page keeps its shape.
fn ringtone_page<'a>(app: &'a App, settings: &'a AudioSettings) -> Element<'a, Message> {
    let sounds = &settings.call_sounds;
    let extra = |label: &'a str, on: bool, toggle: fn(bool) -> Message| {
        a_checkbox(label, on, sounds.enabled.then_some(toggle))
    };
    column![
        page_heading(AudioPage::Ringtone.label()),
        a_checkbox(
            "Play a ringtone when someone calls you directly",
            settings.ringtone,
            Some(|on| msg(AudioMessage::Ringtone(on))),
        ),
        note("It plays on the speakers above, at the volume above, and never during a call."),
        words("Call sounds").size(tokens::BODY_LARGE),
        a_checkbox(
            "Play a sound when you join a call",
            sounds.enabled,
            Some(|on| msg(AudioMessage::CallSounds(on))),
        ),
        extra(
            "Also when someone else joins the call",
            sounds.others_joining,
            |on| msg(AudioMessage::OthersJoining(on)),
        ),
        extra("Also when you leave the call", sounds.leaving, |on| msg(
            AudioMessage::LeavingSound(on)
        )),
        a_slider_when(
            &app.audio_ui,
            settings,
            Slider::CallSoundsVolume,
            "Sounds volume",
            sounds.enabled,
        ),
        note(
            "Short, quiet sounds in the call, heard even when you are muted or deafened. They \
             follow the volume under Levels."
        ),
    ]
    .spacing(tokens::S)
    .into()
}

fn others_page<'a>(app: &'a App, settings: &'a AudioSettings) -> Element<'a, Message> {
    let cleaning = &settings.remote_cleaning;
    let mut page = column![
        page_heading("Other people's voices"),
        a_checkbox(
            "Clean other people's voices (DeepFilterNet3)",
            cleaning.enabled,
            Some(|on| msg(AudioMessage::CleanOthers(on))),
        ),
        note(
            "Removes noise from the voices you hear. Costs CPU for each voice and adds about \
             30 ms to the voices it cleans."
        ),
    ]
    .spacing(tokens::S);
    if cleaning.enabled {
        page = page
            .push(limit_slider(
                &app.audio_ui,
                settings,
                Slider::OthersCleaningLimit,
                "Most removed",
            ))
            .push(kit::setting_row(
                LABEL_WIDTH,
                "Already cleaned",
                kit::dropdown(
                    SkipChoice::ALL,
                    Some(SkipChoice(cleaning.skip_cleaned)),
                    |c| msg(AudioMessage::Skip(c)),
                ),
            ));
        if let Some(backend) = gpu_used(app.calls.gpu.as_ref()) {
            page = page.push(
                checkbox(cleaning.gpu)
                    .style(kit::checkbox_style)
                    .label(format!("Clean on the GPU ({})", gpu_name(backend)))
                    .text_wrapping(kit::BANNER_WRAPPING)
                    .on_toggle(|on| msg(AudioMessage::CleanOthersGpu(on))),
            );
        }
        if let Some(running) = app.calls.stats.and_then(|s| s.remote_cleaning) {
            page = page.push(note(backend_label(running)));
        }
        page = page.push(note(
            "Each person can also be set to always or never in the call's participants panel.",
        ));
    }
    page.into()
}

fn announce_page(settings: &AudioSettings) -> Element<'_, Message> {
    let announce = &settings.announce_cleaning;
    column![
        page_heading("Your microphone's cleaning"),
        a_checkbox(
            "Tell others my microphone is cleaned",
            announce.enabled,
            Some(|on| msg(AudioMessage::Announce(on))),
        ),
        note(
            "So their Twicecat does not clean your voice a second time. Everyone in the call, \
             and the operator of the call server, can see which suppressor you use."
        ),
        a_checkbox(
            "My microphone is cleaned outside Twicecat (NVIDIA Broadcast, Krisp, a headset)",
            announce.cleaned_outside,
            announce
                .enabled
                .then_some(|on| msg(AudioMessage::CleanedOutside(on))),
        ),
    ]
    .spacing(tokens::S)
    .into()
}

fn diagnostics_page(app: &App) -> Element<'_, Message> {
    let open = app.audio_ui.diagnostics;
    let mut page = column![
        page_heading(AudioPage::Diagnostics.label()),
        kit::secondary_button(
            if open {
                "Hide diagnostics"
            } else {
                "Show diagnostics"
            },
            Some(msg(AudioMessage::Diagnostics)),
        ),
    ]
    .spacing(tokens::S);
    if open {
        match &app.calls.stats {
            Some(stats) => {
                if let Some(dropped) = dropout_words(stats) {
                    page = page.push(banner(Severity::Danger, dropped));
                }
                let lines = diagnostics(stats);
                let mut table = Column::new().spacing(tokens::XS);
                for (label, value) in diagnostic_rows(&lines) {
                    table = table.push(
                        row![
                            words(label.to_owned())
                                .size(tokens::BODY)
                                .style(muted)
                                .width(Length::Fixed(DIAGNOSTIC_LABEL_WIDTH)),
                            words(value.to_owned())
                                .size(tokens::BODY)
                                .font(fonts::MONO)
                                .width(Fill),
                        ]
                        .spacing(tokens::S),
                    );
                }
                page = page.push(table);
            }
            None => {
                page = page.push(note(
                    "Numbers appear while the microphone is open (a call or the mic test).",
                ));
            }
        }
    }
    page.into()
}
