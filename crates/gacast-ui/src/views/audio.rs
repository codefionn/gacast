//! An audio clip in a message: a play or pause button, a seek bar with the time played and
//! the length, and the file's name. A voice message with a waveform shows the waveform over
//! its seek bar. A clip that does not play falls back to the file card with the reason.

use gacast_core::{ActiveClip, AudioAttachment, ClipPhase, TimelineItem};
use schnellui::widgets::{
    Align, AnyView, Attribute, Column, Flex, Justify, LoadingSpinner, Panel, ReactiveAttr, Row,
    Slider, Stack, Text, Theme, View, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::boxed;
use super::message::{caption, note, save_button, save_note};
use crate::format::clip_time;
use crate::theme::{GROW, SHRINK, size, space, text};
use crate::ui::Ui;
use crate::ui::audio::{SEEK_END, SEEK_START, bar_played, wave_bars};

/// Names the tests click.
pub mod names {
    pub const PLAY: &str = "Play";
    pub const PAUSE: &str = "Pause";
    pub const SEEK: &str = "Playback position";
    pub const LOADING: &str = "Loading audio…";
}

/// The length of a clip whose length is not known yet.
const UNKNOWN_LENGTH: &str = "--:--";

/// The row of an audio clip.
pub(super) fn audio(ui: &Ui, t: &Theme, item: &TimelineItem, audio: &AudioAttachment) -> AnyView {
    let Some(media) = &audio.file.media else {
        // Still on its way to the server: the file card says so.
        return super::message::file(ui, t, item, &audio.file);
    };
    if let Some(why) = ui.audio_failed(media) {
        // As a video that does not play: one short line with the way on, saving it for
        // another player, and why it did not play behind Details.
        let shown = schnellui::signal::create_signal(false);
        let (reason, ink) = (ui.why(&why), t.text_muted);
        let words = move || {
            if shown.get() {
                reason.clone()
            } else {
                String::new()
            }
        };
        // Details on the first line of the note's words: centred, it stood between its two
        // wrapped lines and read as on neither.
        let line = Row::new()
            .gap(space::s())
            .align(Align::Start)
            .child(note(
                MdIcon::outlined("error", outlined::ICON_ERROR),
                ui.t("message.audio_failed_save"),
                t.attention,
            ))
            .child(
                super::common::inline_button(ui.t("timeline.details"))
                    .appearance(schnellui::widgets::ButtonAppearance::Link)
                    .text_size(text::caption())
                    // One caption line tall, so its word stands on the note's first line.
                    .height(crate::theme::note_link())
                    .on_click(move || shown.set(!shown.peek(|s| *s))),
            );
        return boxed(
            Column::new()
                .gap(space::xs())
                .align(Align::Stretch)
                .child(super::message::file(ui, t, item, &audio.file))
                // No wider than the card it is about, as a video's has it.
                .child(
                    Row::new().child(
                        Flex::new()
                            .shrink(crate::theme::SHRINK)
                            .min_width(space::none())
                            .max_width(crate::theme::file_card())
                            .child(line),
                    ),
                )
                .child(super::create::collapsing(
                    boxed(
                        Text::dynamic(words)
                            .size(text::caption())
                            .wrap(WrapMode::Word)
                            .reactive_attr(Attribute::Color, move || ink),
                    ),
                    move || !shown.get(),
                )),
        );
    }
    let clip = ui.audio_clip(&item.id);
    let muted = t.text_muted;
    let (share, times) = timing(ui, clip.as_ref(), audio.duration_ms);
    let title = if audio.voice {
        ui.t("message.audio_voice")
    } else {
        audio.file.name.clone()
    };
    let words = Column::new()
        .gap(space::xs())
        .align(Align::Stretch)
        .child(Text::new(title).size(text::body()).wrap(WrapMode::Anywhere))
        .child(seek_bar(ui, t, item, &audio.waveform, share))
        .child(
            Text::dynamic(times)
                .size(text::caption())
                .reactive_attr(Attribute::Color, move || muted),
        );
    let row = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .child(play_button(ui, t, item, clip.as_ref()))
        .child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(words),
        )
        .child(save_button(ui, t, item, &audio.file));
    let mut column = Column::new().gap(space::xs()).align(Align::Stretch).child(
        Row::new().child(
            Flex::new()
                .shrink(SHRINK)
                .basis(size::FILE_CARD)
                .min_width(space::none())
                .child(
                    Panel::new()
                        .padding(space::s())
                        .radius(size::ROW_RADIUS)
                        .outline(t.separator)
                        .surface(t.surface_muted)
                        .child(row),
                ),
        ),
    );
    if let Some(line) = save_note(ui, t, item) {
        column = column.child(line);
    }
    if let Some(words) = caption(&audio.file) {
        column = column.child(words);
    }
    boxed(column)
}

/// The share of the clip played, for the seek bar, and the time played with the length, for
/// the line under it. The active clip follows the position signal; another stands at the
/// start. `fallback_ms` is the length the event gave, until the player knows better.
pub(super) fn timing(
    ui: &Ui,
    clip: Option<&ActiveClip>,
    fallback_ms: Option<u64>,
) -> (
    impl Fn() -> f32 + Clone + 'static,
    impl Fn() -> String + 'static,
) {
    let duration = clip.and_then(|c| c.duration_ms).or(fallback_ms);
    let built_at = clip.map_or(0, |c| c.position_ms);
    let live = clip.is_some_and(|c| matches!(c.phase, ClipPhase::Playing | ClipPhase::Paused));
    let signal = ui.inner.sig.clip_position;
    let position = move || if live { signal.get() } else { built_at };
    let share = move || match duration {
        Some(d) if d > 0 => (position() as f32 / d as f32).clamp(SEEK_START, SEEK_END),
        _ => SEEK_START,
    };
    let time_ui = ui.clone();
    let times = move || match duration {
        Some(d) => time_ui.f(
            "message.audio_time",
            &[
                ("position", &clip_time(position())),
                ("duration", &clip_time(d)),
            ],
        ),
        // A length nobody knows yet is no "0:00": the place of the digits says it is unknown.
        None => time_ui.f(
            "message.audio_time",
            &[
                ("position", &clip_time(position())),
                ("duration", &UNKNOWN_LENGTH),
            ],
        ),
    };
    (share, times)
}

/// Play, or Pause while the clip plays. A clip that loads shows a spinner in the button's
/// place.
pub(super) fn play_button(
    ui: &Ui,
    t: &Theme,
    item: &TimelineItem,
    clip: Option<&ActiveClip>,
) -> AnyView {
    match clip.map(|c| c.phase) {
        Some(ClipPhase::Loading) => {
            let words = ui.t("message.audio_loading");
            let edge = crate::theme::PLAY_ROUND;
            boxed(
                Stack::new().size(edge, edge).child(
                    Row::new()
                        .fill()
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .child(LoadingSpinner::new().size(size::glyph_small()).name(words)),
                ),
            )
        }
        Some(ClipPhase::Playing) => {
            let pause_ui = ui.clone();
            round_button(
                t,
                ui.t("message.audio_pause"),
                MdIcon::outlined_filled("pause", outlined::filled::ICON_PAUSE),
                move || pause_ui.pause_audio(),
            )
        }
        Some(ClipPhase::Paused) | None => {
            let (play_ui, id) = (ui.clone(), item.id.clone());
            round_button(
                t,
                ui.t("message.audio_play"),
                MdIcon::outlined_filled("play_arrow", outlined::filled::ICON_PLAY_ARROW),
                move || play_ui.play_audio(&id),
            )
        }
    }
}

/// The clip's main action: its glyph on a disc of the accent, so the button shows where it
/// can be clicked, as the round Play over a video does. The pointer's wash is round too.
fn round_button(
    t: &Theme,
    name: String,
    glyph: MdIcon,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    let edge = crate::theme::PLAY_ROUND;
    let (fill, ink) = crate::theme::strong_fill(t.accent);
    boxed(
        Stack::new()
            .size(edge, edge)
            .child(
                Panel::new()
                    .padding(space::none())
                    .width(edge)
                    .height(edge)
                    .radius(size::ROUND)
                    .no_outline()
                    .surface(fill)
                    .child(
                        Row::new()
                            .fill()
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .child(glyph.size(size::glyph_nav()).color(ink)),
                    ),
            )
            .child(schnellui::widgets::ThemeProvider::new(
                crate::theme::round(*t),
                super::common::button(name.clone())
                    .icon_only()
                    .tooltip(name)
                    .appearance(schnellui::widgets::ButtonAppearance::Ghost)
                    .width(edge)
                    .height(edge)
                    .on_click(on_click),
            )),
    )
}

/// The seek bar: a slider over the share played. A voice message's waveform lies over it,
/// the part played in the accent color; the slider under it still takes the pointer and the
/// keyboard. Moving the bar of another clip starts that clip there.
pub(super) fn seek_bar(
    ui: &Ui,
    t: &Theme,
    item: &TimelineItem,
    waveform: &[u16],
    share: impl Fn() -> f32 + Clone + 'static,
) -> AnyView {
    let (seek_ui, id) = (ui.clone(), item.id.clone());
    let now = share();
    let at = share.clone();
    // The value follows the clip in place, so the slider keeps the keyboard and its ring.
    let slider = ReactiveAttr::new(
        Slider::new(now, SEEK_START, SEEK_END)
            .fill()
            .name(ui.t("message.audio_seek"))
            .on_change(move |v| seek_ui.seek_audio(&id, v)),
        at,
        Attribute::Value,
    );
    let bars = wave_bars(waveform, size::AUDIO_BARS, now);
    // Under a waveform the slider draws nothing: its track ran through the bars as a grey
    // line and its thumb covered the first of them. The bars in the accent show how far the
    // clip has played; the slider still takes the pointer and the keyboard, and its ring
    // marks the position while it has the keyboard.
    let ground = t.surface_muted;
    let slider = schnellui::widgets::ThemeProvider::new(
        if bars.is_empty() {
            *t
        } else {
            crate::theme::bare_slider(t, ground)
        },
        slider,
    );
    // A clip with no waveform has its seek bar across the card's whole column, up to the
    // button that saves it: at the waveform's width it left a blank stretch before the button.
    if bars.is_empty() {
        return boxed(Row::new().child(Flex::new().grow(GROW).child(slider)));
    }
    let mut wave = Row::new()
        .fill()
        .gap(size::audio_bar_gap())
        .align(Align::Center);
    let (played, unplayed) = (t.accent, crate::theme::wave_rest(t));
    let count = bars.len();
    for (i, bar) in bars.into_iter().enumerate() {
        let color = if bar.played { played } else { unplayed };
        let at = share.clone();
        wave = wave.child(
            Panel::new()
                .width(size::AUDIO_BAR_W)
                .height(crate::theme::wave_bar_h(bar.height))
                .radius(size::AUDIO_BAR_RADIUS)
                .no_outline()
                .surface(color)
                .reactive_attr(Attribute::Color, move || {
                    if bar_played(i, count, at()) {
                        played
                    } else {
                        unplayed
                    }
                }),
        );
    }
    boxed(
        Stack::new()
            .size(size::AUDIO_SEEK_W, size::AUDIO_SEEK_H)
            .child(
                Row::new()
                    .fill()
                    .align(Align::Center)
                    .child(Flex::new().grow(GROW).child(slider)),
            )
            .child(wave),
    )
}
