//! A video in a message: its picture with a Play button over it, and under it the controls
//! of a clip (play or pause, a seek bar, the time played and the length) and the save button.
//!
//! The picture has three layers. At the bottom the place of the video, dark, or the poster
//! the sender attached. Over it the live picture of the video, which is empty until the
//! player has the film ready and then shows its first frame or the frame that plays. On top
//! the round Play button, while the video does not play. A video that does not play falls back
//! to the file card with the reason, as an audio clip does.

use gacast_core::{MediaId, MediaState, TimelineItem, VideoAttachment};
use schnellui::widgets::{
    Align, AnyView, Attribute, Column, Flex, Image, Justify, Panel, ReactiveAttr, Row, Slider,
    Stack, Text, Theme, View,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::audio::{play_button, timing};
use super::common::boxed;
use super::message::{caption, glyph_button, media_buttons, note, save_button, save_note};
use crate::pictures::{PictureSpot, disc, live_image};
use crate::theme::{GROW, SHRINK, size, space, text};
use crate::ui::Ui;
use crate::ui::audio::{SEEK_END, SEEK_START};

/// Names the tests click.
pub mod names {
    /// The round button over the picture.
    pub const PLAY_VIDEO: &str = "Play video";
}

/// The place of a video `width` by `height` pixels: no wider or taller than a picture, never
/// larger than its own pixels, 16 by 9 when the sender gave no size.
fn place(width: Option<u32>, height: Option<u32>) -> (f32, f32) {
    let (Some(width), Some(height)) = (width.filter(|w| *w > 0), height.filter(|h| *h > 0)) else {
        return (size::VIDEO_UNKNOWN_W, size::VIDEO_UNKNOWN_H);
    };
    let (width, height) = (width as f32, height as f32);
    let scale = (size::IMAGE_MAX_W / width)
        .min(size::IMAGE_MAX_H / height)
        .min(size::IMAGE_SCALE_MAX);
    (width * scale, height * scale)
}

/// The row of a video.
pub(super) fn film(ui: &Ui, t: &Theme, item: &TimelineItem, video: &VideoAttachment) -> AnyView {
    let Some(media) = &video.file.media else {
        // Still on its way to the server: the file card says so.
        return super::message::file(ui, t, item, &video.file);
    };
    if let Some(why) = ui.audio_failed(media) {
        // One short line in the chat, and the way on: save it for another player. Why it
        // does not play (FFmpeg missing, a codec it lacks) waits behind Details, so a setup
        // hint does not read as a log in the conversation.
        let shown = schnellui::signal::create_signal(false);
        let (reason, ink) = (ui.why(&why), t.text_muted);
        let words = move || {
            if shown.get() {
                reason.clone()
            } else {
                String::new()
            }
        };
        // Details on the line's first row of words: centred beside two wrapped rows it stood
        // between them and read as on neither.
        let line = Row::new()
            .gap(space::s())
            .align(Align::Start)
            .child(note(
                MdIcon::outlined("error", outlined::ICON_ERROR),
                ui.t("message.video_failed"),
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
        // Why it does not play right under the card, as an audio clip has it, and the
        // sender's words after that: under the words the line read as being about them.
        let mut column = Column::new()
            .gap(space::xs())
            .align(Align::Stretch)
            .child(super::message::uncaptioned(ui, t, item, &video.file))
            // No wider than the card it is about: across the timeline its Details stood far
            // from the card.
            .child(
                Row::new().child(
                    schnellui::widgets::Flex::new()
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
                        .wrap(schnellui::widgets::WrapMode::Word)
                        .reactive_attr(Attribute::Color, move || ink),
                ),
                move || !shown.get(),
            ));
        if let Some(words) = caption(&video.file) {
            column = column.child(words);
        }
        return boxed(column);
    }
    // With no poster the place shows nothing but Play: a smaller frame, so the empty box does
    // not take a full picture's height in the conversation. The viewer still shows it large.
    let (width, height) = if video.thumbnail.is_none() {
        crate::theme::video_bare(place(video.file.width, video.file.height))
    } else {
        place(video.file.width, video.file.height)
    };
    let muted = t.text_muted;
    // A spoiler stays under its cover until clicked; its Play is under the cover too.
    let inside: AnyView = if ui.media_covered(&item.id, &video.file) {
        super::message::media_cover(ui, t, item, &video.file, (width, height))
    } else {
        boxed(player(ui, t, item, video, media, (width, height)))
    };
    let detail = match video.file.size {
        Some(bytes) => ui.f(
            "message.detail",
            &[("name", &video.file.name), ("size", &ui.file_size(bytes))],
        ),
        None => video.file.name.clone(),
    };
    // The picture and its controls in one card, as an audio clip's are: a play button, a thin
    // slider and a save icon loose under the picture did not read as the film's own bar.
    let card = super::message::media_frame(t, inside);
    // The name and size under the card with Enlarge and Save at its right edge, as a picture
    // has them. They stay there while it plays: in the bar Enlarge moved as the film started.
    let under = Row::new()
        .width(width + space::xs() + space::xs())
        .gap(space::xs())
        .align(Align::Center)
        .child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(
                    Text::new(detail)
                        .size(text::caption())
                        .ellipsis()
                        .reactive_attr(Attribute::Color, move || muted),
                ),
        )
        .child(media_buttons(ui, t, item, &video.file));
    let mut column = Column::new()
        .gap(space::xs())
        .align(Align::Start)
        .child(card)
        .child(under.child(save_button(ui, t, item, &video.file)));
    if let Some(line) = save_note(ui, t, item) {
        column = column.child(line);
    }
    if let Some(words) = caption(&video.file) {
        column = column.child(words);
    }
    boxed(column)
}

/// The picture of a video `width` by `height` with what lies over it, and under it the
/// controls once it started. The row's card and the viewer that makes it bigger show the same.
pub(super) fn player(
    ui: &Ui,
    t: &Theme,
    item: &TimelineItem,
    video: &VideoAttachment,
    media: &MediaId,
    (width, height): (f32, f32),
) -> Column {
    let clip = ui.audio_clip(&item.id);
    let mut picture =
        Stack::new()
            .size(width, height)
            .child(backdrop(ui, t, video, (width, height)));
    // The live picture once the video has started. Before that it has no frame, and its empty
    // box drew a second frame inside the card's around the place of a video with no poster.
    if clip.is_some() {
        picture = picture.child(live_image(
            ui,
            PictureSpot::Clip(media.clone()),
            false,
            ui.f("message.video", &[("name", &video.file.name)]),
            width,
            height,
            true,
        ));
    }
    // The round Play over the picture until the video first starts. Then the controls under
    // it have Play and Pause: two Play buttons, one over the other, asked which to press.
    if clip.is_none() {
        picture = picture.child(play_over(ui, item));
        // How long it runs, in the corner, as players show it on a poster: the picture alone
        // did not say it was a film until the controls under it were found.
        if let Some(ms) = video.duration_ms.filter(|ms| *ms > 0) {
            picture = picture.child(length_chip(ms));
        }
    }
    let muted = t.text_muted;
    let (share, times) = timing(ui, clip.as_ref(), video.duration_ms);
    // Until the video first starts, the round Play over the picture and the length in its
    // corner are all it shows: a bar of controls under them had a second Play and the length
    // a second time. Once it started, the bar has Play and Pause, the seek bar and the time.
    let controls = clip.as_ref().map(|clip| {
        let bar = Row::new()
            .width(width)
            .gap(space::s())
            .align(Align::Center)
            .child(play_button(ui, t, item, Some(clip)))
            .child(
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(seek(ui, t, item, share, true)),
            )
            .child(
                Text::dynamic(times)
                    .size(text::caption())
                    .reactive_attr(Attribute::Color, move || muted),
            );
        // The sound on or off at the bar's end, where players have it.
        bar.child(mute_button(ui, t))
    });
    let mut inside = Column::new()
        .gap(space::xs())
        .align(Align::Start)
        .child(picture);
    if let Some(controls) = controls {
        inside = inside.child(controls);
    }
    inside
}

/// The sound of the video on or off, at the end of its bar. The glyph shows the state: a
/// struck speaker while it is off.
fn mute_button(ui: &Ui, t: &Theme) -> AnyView {
    let muted = ui.video_muted();
    let (name, glyph) = if muted {
        (
            ui.t("message.video_unmute"),
            MdIcon::outlined("volume_off", outlined::ICON_VOLUME_OFF),
        )
    } else {
        (
            ui.t("message.video_mute"),
            MdIcon::outlined("volume_up", outlined::ICON_VOLUME_UP),
        )
    };
    let mute_ui = ui.clone();
    super::message::square_icon_button(size::SMALL, name, glyph, t.text, move || {
        mute_ui.set_video_muted(!muted)
    })
}

/// The length of a video that has not started, in a dark chip at the picture's bottom right
/// corner. The chip is drawn as a picture, as the Play disc is, so it lies over the poster.
fn length_chip(ms: u64) -> AnyView {
    let words = crate::format::clip_time(ms);
    let (ground, ink) = crate::theme::video_play_disc();
    let (w, h) = crate::theme::video_chip(words.chars().count());
    let side = (w.ceil() as u32, h.ceil() as u32);
    let solid: Vec<u8> =
        [ground.r, ground.g, ground.b, ground.a].repeat((side.0 * side.1) as usize);
    let (rgba, across, down) = crate::pictures::rounded(&solid, side, (w, h), size::ROUND.min(h));
    boxed(
        Row::new()
            .fill()
            .align(Align::End)
            .justify(Justify::End)
            .child(
                schnellui::widgets::Pad::all(space::s()).child(
                    Stack::new()
                        .size(w, h)
                        .child(Image::from_rgba(across, down, rgba).size(w, h))
                        .child(
                            Row::new()
                                .fill()
                                .align(Align::Center)
                                .justify(Justify::Center)
                                .child(
                                    Text::new(words)
                                        .size(text::caption())
                                        .bold()
                                        .reactive_attr(Attribute::Color, move || ink),
                                ),
                        ),
                ),
            ),
    )
}

/// The bottom layer: the sender's poster once its pixels are here, else the dark place of
/// the video. The Play button over it is the mark that a video is there.
pub(super) fn backdrop(
    ui: &Ui,
    t: &Theme,
    video: &VideoAttachment,
    (width, height): (f32, f32),
) -> AnyView {
    if let Some(poster) = &video.thumbnail {
        match ui.media_state(poster) {
            Some(MediaState::Ready(pixels)) => {
                let (rgba, across, down) = crate::pictures::rounded(
                    &pixels.rgba,
                    (pixels.width, pixels.height),
                    (width, height),
                    size::ROW_RADIUS,
                );
                return boxed(Image::from_rgba(across, down, rgba).size(width, height));
            }
            None => ui.want_media(poster),
            Some(MediaState::Loading | MediaState::Failed(_)) => {}
        }
    }
    // With no poster, a film mark and "No preview" say what the place holds, so the grey box
    // does not read as a picture that failed to load. They stand centred under the Play
    // button: in the corner they read as a caption of the box, apart from the button.
    boxed(
        Stack::new()
            .size(width, height)
            .child(
                Panel::new()
                    .width(width)
                    .height(height)
                    .radius(size::ROW_RADIUS)
                    .no_outline()
                    .surface(t.media),
            )
            .child(
                Column::new().fill().align(Align::Center).child(
                    schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                        top: crate::theme::video_label_top(height),
                        ..schnellui::layout::EdgeInsets::default()
                    })
                    .child(
                        Row::new()
                            .gap(space::xs())
                            .align(Align::Center)
                            .child(
                                MdIcon::outlined("movie", outlined::ICON_MOVIE)
                                    .size(size::glyph_small())
                                    .color(t.text),
                            )
                            // In the text's own ink: the muted grey on the media grey was
                            // about 4.5 to 1 at the caption's size.
                            .child({
                                let ink = t.text;
                                Text::new(ui.t("message.video_no_preview"))
                                    .size(text::caption())
                                    .reactive_attr(Attribute::Color, move || ink)
                            }),
                    ),
                ),
            ),
    )
}

/// The round Play button in the middle of the picture: a disc of the surface color, drawn as
/// a picture so it lies over the poster, with the button on it.
fn play_over(ui: &Ui, item: &TimelineItem) -> AnyView {
    let (play_ui, id) = (ui.clone(), item.id.clone());
    // A dark see-through disc with a white glyph: it stands out on a light poster, a dark
    // one and the empty place alike.
    let (ground, ink) = crate::theme::video_play_disc();
    let (rgba, across, down) = disc(ground, size::VIDEO_PLAY);
    // A light see-through ring around the disc, so it stands clear of a dark poster and of
    // the dark place of a video with no poster in the dark theme.
    let ring_edge = crate::theme::video_play_ring_edge();
    let (ring, ring_across, ring_down) = disc(crate::theme::video_play_ring(), ring_edge);
    boxed(
        Row::new()
            .fill()
            .align(Align::Center)
            .justify(Justify::Center)
            .child(
                Stack::new()
                    .size(ring_edge, ring_edge)
                    .child(
                        Image::from_rgba(ring_across, ring_down, ring).size(ring_edge, ring_edge),
                    )
                    .child(
                        Row::new()
                            .fill()
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .child(
                                Image::from_rgba(across, down, rgba)
                                    .size(size::VIDEO_PLAY, size::VIDEO_PLAY),
                            ),
                    )
                    .child(
                        Row::new()
                            .fill()
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .child(glyph_button(
                                size::VIDEO_PLAY,
                                size::glyph(),
                                ui.t("message.video_play"),
                                MdIcon::outlined_filled(
                                    "play_arrow",
                                    outlined::filled::ICON_PLAY_ARROW,
                                ),
                                ink,
                                move || play_ui.play_audio(&id),
                            )),
                    ),
            ),
    )
}

/// A slider over the share played, as wide as the controls leave. Moving it on a video that
/// does not play starts it there.
/// Until the video first plays its thumb is in the outline's grey: in the accent at 0:00 it
/// looked as if it were playing.
fn seek(
    ui: &Ui,
    t: &Theme,
    item: &TimelineItem,
    share: impl Fn() -> f32 + Clone + 'static,
    started: bool,
) -> AnyView {
    let (seek_ui, id) = (ui.clone(), item.id.clone());
    let now = share();
    let theme = if started {
        *t
    } else {
        Theme {
            accent: t.outline,
            ..*t
        }
    };
    boxed(schnellui::widgets::ThemeProvider::new(
        theme,
        ReactiveAttr::new(
            Slider::new(now, SEEK_START, SEEK_END)
                .fill()
                .name(ui.t("message.audio_seek"))
                .on_change(move |v| seek_ui.seek_audio(&id, v)),
            share,
            Attribute::Value,
        ),
    ))
}
