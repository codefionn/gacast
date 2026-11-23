//! The composer while a voice message records: Cancel, a red dot and the elapsed time, a
//! live level meter, and Send. A microphone that did not open shows why, with Cancel to go
//! back to typing. The bar takes the field's place, so nothing else moves.

use gacast_core::{RecordPhase, VoiceRecording, elapsed_label};
use schnellui::widgets::{
    Align, AnyView, Attribute, Column, Flex, Panel, Row, Text, Theme, View as _,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, icon_button_clear};
use super::message::note;
use crate::theme::{GROW, MIC_FILL_STEPS, SHRINK, size, space, text};
use crate::ui::Ui;

/// Names the tests click.
pub mod names {
    pub const RECORD: &str = "Record a voice message";
    pub const CANCEL: &str = "Cancel recording";
    pub const SEND: &str = "Send voice message";
    pub const RECORDING: &str = "Recording";
}

/// Why a recording did not start, as one line. No microphone is said in plain words with what
/// to do about it: the system's own reason ("no input device") helps nobody and stays in the
/// log. Any other failure keeps its reason.
pub(crate) fn failed_words(ui: &Ui, why: &gacast_core::Message) -> String {
    if why.id() == "err.no_microphone" {
        return ui.t("composer.no_microphone");
    }
    ui.f(
        "message.reasoned",
        &[
            ("what", &ui.t("composer.recording_failed")),
            ("why", &ui.why(why)),
        ],
    )
}

/// The bar of `rec`, in the composer's frame.
pub(crate) fn recording_bar(ui: &Ui, t: &Theme, rec: &VoiceRecording) -> AnyView {
    let cancel_ui = ui.clone();
    let cancel = icon_button_clear(
        t,
        ui.t("composer.cancel_recording"),
        MdIcon::outlined("close", outlined::ICON_CLOSE),
        space::m(),
        move || cancel_ui.cancel_recording(),
    );
    let mut row = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .child(cancel)
        // Air between the X and the red microphone, so the two do not read as one mark.
        .child(Column::new().width(space::xs()));
    if let RecordPhase::Failed(why) = &rec.phase {
        let words = failed_words(ui, why);
        row = row.child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .min_width(space::none())
                .child(note(
                    MdIcon::outlined("mic_off", outlined::ICON_MIC_OFF),
                    words,
                    t.attention,
                )),
        );
        return frame(t, row);
    }
    let dot = t.attention;
    let status = ui.t(match rec.phase {
        RecordPhase::Full => "composer.recording_full",
        _ => "composer.recording",
    });
    let time = elapsed_label(rec.elapsed_ms);
    row = row
        // At the glyph size of the bar's buttons: at the caption's it was a speck beside them.
        .child(
            MdIcon::outlined("mic", outlined::ICON_MIC)
                .size(size::glyph())
                .color(dot),
        )
        // The time in bold, the bar's main word: how long the message is so far.
        .child(Text::new(time).size(text::body()).bold())
        // "Recording" in the microphone's red, bold: grey words beside a small mark did not
        // say that the microphone is live.
        .child(
            Text::new(status)
                .size(text::caption())
                .bold()
                .reactive_attr(Attribute::Color, move || dot),
        )
        // The meter follows the words and spreads over the room up to Send, up to a width
        // where its bars still read as one meter: a short meter at the start of a wide bar
        // left most of it empty.
        .child(Column::new().width(space::s()))
        .child(
            Flex::new()
                .grow(GROW)
                .basis(space::none())
                .min_width(space::none())
                .max_width(crate::theme::record_meter_most())
                .child(meter(ui, t)),
        )
        .child(
            Flex::new()
                .grow(GROW)
                .basis(space::none())
                .min_width(space::none()),
        );
    let send_ui = ui.clone();
    // Air before Send, twice the bar's gap, so the meter's last bar does not run into it.
    row = row.child(Column::new().width(space::s()));
    // Nothing to send until the microphone is open.
    row = row.child(
        crate::views::common::button(ui.t("composer.send_voice"))
            .height(size::ACTION)
            .disabled(!rec.can_send())
            .on_click(move || send_ui.send_recording()),
    );
    frame(t, row)
}

/// The level meter: a row of bars that light up from the left with the microphone's level.
/// It follows the level signal, so the bar is not built again ten times a second.
fn meter(ui: &Ui, t: &Theme) -> AnyView {
    let level = ui.inner.sig.record_level;
    // Unlit bars in the outline colour, so the meter reads as one even when it is quiet.
    let (lit, dark) = (t.accent, t.outline);
    // Spread over the width it is given, with room between the bars to read them.
    let mut bars = Row::new()
        .fill()
        .gap(space::xs())
        .align(Align::Center)
        .justify(schnellui::widgets::Justify::SpaceBetween);
    for step in 0..MIC_FILL_STEPS {
        let share = f32::from(step + 1) / f32::from(MIC_FILL_STEPS);
        bars = bars.child(
            Panel::new()
                .width(size::AUDIO_BAR_W)
                .height(size::audio_bar_h(share))
                .radius(size::AUDIO_BAR_RADIUS)
                .no_outline()
                .surface(dark)
                .reactive_attr(Attribute::Color, move || {
                    if level.get() > step { lit } else { dark }
                }),
        );
    }
    boxed(bars)
}

/// As tall as the composer it replaces, so the timeline's foot does not move when a
/// recording starts or ends.
fn frame(t: &Theme, row: Row) -> AnyView {
    boxed(
        Panel::new()
            // The composer's two hairlines of frame and focus ring, and its inner pad.
            .padding(space::s() + size::HAIRLINE + size::HAIRLINE)
            .radius(size::CARD_RADIUS)
            .outline(t.outline)
            .surface(t.surface)
            .child(row),
    )
}
