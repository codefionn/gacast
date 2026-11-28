//! Voice calls: the Join call button in the room header, the call bar at the bottom of the
//! room list column, the call card above the timeline and Profile, Audio, video and calls.

use gacast_core::{CallParticipant, CallPhase, Command, MicTestPhase, VoiceGate, VoiceGateMode};
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Divider, Dropdown, DropdownOption, Flex,
    Justify, Pad, Panel, Row, Slider, Stack, Switch, Text, Theme, ThemeProvider, TooltipSide,
    View as _, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{
    Choice, boxed, error_line, label_line, muted, muted_wrapped, part_rule, radio_list_keyed,
    settings_card, themed, warning_wrapped, with_label, with_name,
};
use super::video;
use crate::theme::{
    GROW, MIC_FILL_STEPS, SHRINK, mic_bar_svg, mic_fill_color, ring_inner, round, size, space, text,
};
use crate::ui::{
    AnyViewRef, AudioKey, BarCall, CallBarKey, CallBlock, CallPanelKey, DevicePick, JoinKey,
    PanelCall, RoomLayout, Ui,
};
use schnellui::scene::Color;
use schnellui::signal::Signal;

/// Names the tests click and read.
pub mod names {
    pub const JOIN: &str = "Join call";
    pub const MUTE: &str = "Mute";
    pub const UNMUTE: &str = "Unmute";
    pub const DEAFEN: &str = "Deafen";
    pub const UNDEAFEN: &str = "Undeafen";
    pub const LEAVE: &str = "Leave call";
    pub const THEATER: &str = "Theater mode";
    pub const LEAVE_THEATER: &str = "Leave theater mode";
    pub const SHOW_CHAT: &str = "Show chat";
    pub const HIDE_CHAT: &str = "Hide chat";
    /// The button over a picture that fills the window.
    pub const LEAVE_FULL: &str = "Back to the call";

    /// The button that lets the tile `name` fill the window.
    #[must_use]
    pub fn full(name: &str) -> String {
        format!("Fill window with {name}")
    }
    /// The call bar's accessible name.
    pub const BAR: &str = "Call";
    /// The participant list's accessible name.
    pub const PARTICIPANTS: &str = "Call participants";
    pub const CALL_SERVER: &str = "Call server";
    /// The link under the Join call button that has no call server to join.
    pub const OPEN_AUDIO: &str = "Open Audio and calls settings";
    /// The titles of the cards of Audio and calls.
    pub const MICROPHONE: &str = "Microphone";
    pub const SPEAKERS: &str = "Speakers";
    pub const PROCESSING: &str = "Microphone processing";
    pub const CAMERA: &str = "Camera";
    /// The tab's page title.
    pub const PAGE: &str = "Audio and calls";
    pub const SAVE_SERVER: &str = "Save call server";
    /// The switches for the microphone processing: their accessible names.
    pub const NOISE_SUPPRESSION: &str = "Noise suppression";
    pub const ECHO_CANCELLATION: &str = "Echo cancellation";
    pub const GAIN_CONTROL: &str = "Gain control";
    /// The title of the voice gate's mode list.
    pub const VOICE_GATE: &str = "Voice gate";
    /// The voice gate's sliders.
    pub const GATE_THRESHOLD: &str = "Opens at";
    pub const GATE_RELEASE: &str = "Cuts off after";
    /// The level sliders of the microphone and the speakers.
    pub const MIC_LEVEL: &str = "Microphone volume";
    pub const SPEAKERS_LEVEL: &str = "Speaker volume";
    /// The button that starts the microphone test, and the one that stops it.
    pub const TEST_MIC: &str = "Test microphone";
    pub const STOP_TEST: &str = "Stop test";
    /// The bars of the microphone meter: what the microphone picks up, what the others hear,
    /// and what the voice gate hears.
    pub const METER_INPUT: &str = "Microphone input";
    pub const METER_OUTPUT: &str = "What others hear after processing";
    pub const METER_GATE: &str = "Voice gate level";

    /// The radio that sets the voice gate to `choice` ("Off", "Automatic" or "Manual").
    #[must_use]
    pub fn gate_choice(choice: &str) -> String {
        format!("Voice gate: {choice}")
    }

    /// What the line under the switches says while the app has not found out yet.
    pub const BACKEND_UNKNOWN: &str = "Noise suppression: detecting device…";
    pub const MUTED: &str = "Muted";
    pub const SPEAKING: &str = "Speaking";
    pub const ENCRYPTED: &str = "Encrypted";
    pub const NOT_ENCRYPTED: &str = "Not encrypted";

    /// The call glyph at the end of the row of the room for calls `room`.
    #[must_use]
    pub fn join_in(room: &str) -> String {
        format!("Join the call in {room}")
    }

    /// The hang-up disc at the end of the row of the room for calls `room` the user is in.
    #[must_use]
    pub fn leave_in(room: &str) -> String {
        format!("Leave the call in {room}")
    }

    /// The Join call button: with the member count when a call runs.
    #[must_use]
    pub fn join(members: usize) -> String {
        if members == 0 {
            JOIN.to_owned()
        } else {
            format!("{JOIN} ({members})")
        }
    }

    /// The line that says what runs the noise suppression: `runs_on` is "the CPU" or "the
    /// Intel Arc B580 (dedicated GPU)".
    #[must_use]
    pub fn backend(runs_on: &str) -> String {
        format!("Noise suppression runs on {runs_on}.")
    }

    /// The detail of a saved GPU that no probe listed.
    pub const NOT_FOUND: &str = "(not found)";

    /// The title of the picker for where the noise suppression runs.
    pub const DENOISE_DEVICE: &str = "Noise suppression device";

    /// The button that picks `choice` ("Automatic", "CPU" or a GPU with its kind).
    #[must_use]
    pub fn denoise_choice(choice: &str) -> String {
        format!("Run noise suppression on {choice}")
    }

    /// The reason the chosen device is not the one running.
    #[must_use]
    pub fn denoise_fallback(reason: &str) -> String {
        format!("{reason}. Pick Automatic or another device.")
    }

    /// A GPU in the picker: its name and its kind, in the language of `ui`.
    #[must_use]
    pub fn gpu(ui: &crate::Ui, device: &gacast_core::GpuDevice) -> String {
        super::gpu_text(ui, device)
    }

    /// What a device dropdown reads while no device is chosen.
    pub const SYSTEM_DEFAULT: &str = "System default";
}

/// The phase in words.
#[must_use]
pub fn phase_text(ui: &Ui, phase: &CallPhase) -> String {
    ui.t(match phase {
        CallPhase::Connecting => "call.phase.connecting",
        CallPhase::Connected => "call.phase.connected",
        CallPhase::Reconnecting => "call.phase.reconnecting",
        CallPhase::Failed(..) => "call.phase.failed",
    })
}

/// The Join call button of the room header, with the reason under it when it is disabled.
///
/// With no call in the room it is a quiet icon like the header's other actions, so the room
/// has one filled button, Send. While people are in a call it is filled and says how many.
pub(super) fn join_button(ui: &Ui, t: &Theme, key: &JoinKey) -> AnyView {
    let click_ui = ui.clone();
    let join = move || {
        if let Some(room) = click_ui.selected_room() {
            click_ui.dispatch(Command::JoinCall { room });
        }
    };
    let blocked = key.blocked.is_some();
    if key.here {
        // In the call: the call glyph stays in its slot, lit as an open panel's button is,
        // and does nothing; the call card has the controls.
        let name = ui.t("call.here");
        return boxed(
            Stack::new()
                .size(size::ACTION, size::ACTION)
                .child(
                    schnellui::widgets::Panel::new()
                        .width(size::ACTION)
                        .height(size::ACTION)
                        .no_outline()
                        .radius(size::ROW_RADIUS)
                        .surface(t.selection),
                )
                .child(
                    Pad::all(size::action_inset()).child(
                        MdIcon::outlined("call", outlined::ICON_CALL)
                            .size(size::glyph())
                            .color(crate::theme::open_ink(t)),
                    ),
                )
                .child(crate::views::common::with_label(
                    crate::views::common::with_role(
                        Column::new().size(size::ACTION, size::ACTION),
                        schnellui::a11y::Role::Image,
                    ),
                    name,
                )),
        );
    }
    let button: AnyView = if key.members == 0 {
        let name = ui.t("call.join");
        let ink = if blocked {
            crate::theme::pale_ink(t)
        } else {
            t.text
        };
        boxed(
            Stack::new()
                .size(size::ACTION, size::ACTION)
                .child(
                    Pad::all(size::action_inset()).child(
                        MdIcon::outlined("call", outlined::ICON_CALL)
                            .size(size::glyph())
                            .color(ink),
                    ),
                )
                .child(ThemeProvider::new(
                    Theme {
                        disabled: crate::theme::CLEAR,
                        ..*t
                    },
                    crate::views::common::button(name.clone())
                        .icon_only()
                        .tooltip(name)
                        .tooltip_gap(crate::theme::header_tip_clear())
                        .appearance(ButtonAppearance::Ghost)
                        .width(size::ACTION)
                        .height(size::ACTION)
                        .disabled(blocked)
                        .on_click(join),
                )),
        )
    } else {
        // The button says what it does and the caption beside it says how many are in the
        // call. The button's name keeps the count, for a screen reader and the tests.
        // The caption is body text, so it reads at the size of the button's words, with a
        // button's gap before the button and more before the caption, so it does not read as
        // a word of the icon buttons at its left.
        // The faces of the first people say who is in the call: "1 in call" did not. The
        // count stays for a call of more people than faces, and for one with nobody but the
        // user's own other devices.
        let muted_ink = t.text_muted;
        let mut who = Row::new().gap(space::xs()).align(Align::Center);
        for (name, user) in &key.faces {
            who = who.child(with_label(
                avatar_disc(
                    t,
                    &gacast_core::space_initials(name),
                    user,
                    false,
                    crate::theme::call_face(),
                ),
                ui.f("call.face_in_call", &[("name", name)]),
            ));
        }
        // The count follows the faces in words, "1 in call": a lone face beside Join call
        // did not say that it stood for the people in the call. A call of more people than
        // faces counts them all, so the faces need no "+2" of their own.
        {
            let words = if key.faces.is_empty() {
                ui.f("call.in_call", &[("count", &key.members)])
            } else {
                ui.f(
                    "call.in_call",
                    &[("count", &key.people.max(key.faces.len()))],
                )
            };
            who = who.child(
                Text::new(words)
                    .size(text::body())
                    .reactive_attr(Attribute::Color, move || muted_ink),
            );
        }
        boxed(
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .child(Column::new().width(space::xs()))
                .child(who)
                .child(
                    crate::views::common::button(
                        ui.f("call.join_count", &[("count", &key.members)]),
                    )
                    .display(ui.t("call.join"))
                    .text_size(crate::theme::text::body())
                    .disabled(blocked)
                    .on_click(join),
                ),
        )
    };
    let mut column = Column::new()
        .gap(space::xs())
        .align(Align::End)
        .child(button);
    if let Some(reason) = key.blocked {
        let shown = ui.t(match reason {
            CallBlock::NoServer => "call.no_server",
            CallBlock::NoPower => "call.no_power",
        });
        column = column.child(muted_wrapped(t, shown));
        // The hint is a link to the setting it names.
        if reason == CallBlock::NoServer {
            let link_ui = ui.clone();
            column = column.child(
                crate::views::common::button(ui.t("call.open_audio"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || link_ui.open_settings(crate::ui::SettingsTab::Audio)),
            );
        }
    }
    boxed(column)
}

/// The control at the end of the row of a room for calls, so one click joins its call
/// without opening the room first: the call glyph, green while people are in the call. While
/// the user is in that call, or joining it, it is the red hang-up disc of the call bar, and a
/// click leaves. `name` is the room's name, for the control's own name: a list of rows that
/// all said "Join call" did not say which call. `selected` lifts the green on the open room's
/// fill.
pub(super) fn row_call_control(
    ui: &Ui,
    t: &Theme,
    room: &gacast_core::RoomId,
    name: &str,
    selected: bool,
) -> AnyView {
    let Some(key) = ui.with_state(|s| crate::ui::join_key(s, room)) else {
        return super::common::nothing();
    };
    let side = crate::theme::row_call();
    let glyph_side = size::glyph();
    let disc = |fill: Color| {
        Panel::new()
            .width(side)
            .height(side)
            .padding(space::none())
            .radius(size::ROUND)
            .no_outline()
            .surface(fill)
    };
    let glyph = |icon: MdIcon, ink: Color| {
        Row::new()
            .width(side)
            .height(side)
            .justify(Justify::Center)
            .align(Align::Center)
            .child(icon.size(glyph_side).color(ink))
    };
    if key.here {
        let (fill, ink) = crate::theme::white_ink_fill(crate::theme::HANG_UP);
        let leave_ui = ui.clone();
        return boxed(
            Stack::new()
                .size(side, side)
                .child(disc(fill))
                .child(glyph(
                    MdIcon::outlined("call_end", outlined::ICON_CALL_END),
                    ink,
                ))
                .child(ThemeProvider::new(
                    crate::theme::hang_up_button(round(*t)),
                    crate::views::common::button(ui.f("call.leave_in", &[("room", &name)]))
                        .icon_only()
                        .tooltip(ui.t("call.leave"))
                        // Beside it: above or below, it covered the next room's control.
                        .tooltip_side(TooltipSide::Before)
                        .appearance(ButtonAppearance::Ghost)
                        .width(side)
                        .height(side)
                        .on_click(move || leave_ui.dispatch(Command::LeaveCall)),
                )),
        );
    }
    let ground = if selected { t.selection } else { t.surface };
    let ink = match key.blocked {
        Some(_) => crate::theme::pale_ink(t),
        None if key.members > 0 => crate::theme::readable_on(t, t.positive, ground),
        None => crate::theme::readable_on(t, t.text_muted, ground),
    };
    // A call the user cannot join says why under the pointer, as the header's button does
    // under itself.
    let tip = ui.t(match key.blocked {
        Some(CallBlock::NoServer) => "call.no_server",
        Some(CallBlock::NoPower) => "call.no_power",
        None => "call.join",
    });
    let join_ui = ui.clone();
    let target = room.clone();
    boxed(
        Stack::new()
            .size(side, side)
            .child(glyph(MdIcon::outlined("call", outlined::ICON_CALL), ink))
            .child(ThemeProvider::new(
                // A disabled ghost button paints no ground of its own: the pale glyph says it.
                Theme {
                    disabled: crate::theme::CLEAR,
                    ..crate::theme::call_control(*t)
                },
                crate::views::common::button(ui.f("call.join_in", &[("room", &name)]))
                    .icon_only()
                    .tooltip(tip)
                    .tooltip_side(TooltipSide::Before)
                    .appearance(ButtonAppearance::Ghost)
                    .width(side)
                    .height(side)
                    .disabled(key.blocked.is_some())
                    .on_click(move || {
                        join_ui.dispatch(Command::JoinCall {
                            room: target.clone(),
                        });
                    }),
            )),
    )
}

/// The entry of a room row's menu that does what the call control at the row's end does:
/// Join call, or Leave call while the user is in the room's call. The list is one stop for
/// Tab and its arrow keys move between the rows, so the menu is the keyboard's way to it.
pub(super) fn row_call_item(
    ui: &Ui,
    room: &gacast_core::RoomId,
) -> Option<schnellui::widgets::ContextMenuItem> {
    use schnellui::widgets::ContextMenuItem;
    let key = ui.with_state(|s| crate::ui::join_key(s, room))?;
    let act_ui = ui.clone();
    if key.here {
        return Some(
            ContextMenuItem::new(ui.t("call.leave"))
                .on_select(move || act_ui.dispatch(Command::LeaveCall)),
        );
    }
    let target = room.clone();
    Some(
        ContextMenuItem::new(ui.t("call.join"))
            .enabled(key.blocked.is_none())
            .on_select(move || {
                act_ui.dispatch(Command::JoinCall {
                    room: target.clone(),
                });
            }),
    )
}

/// The words under a room row that has a call.
#[must_use]
pub fn row_marker(ui: &Ui, members: usize) -> String {
    ui.n("call.marker", members as u64, &[])
}

/// Who is in the call of `room`, for the line under a room for calls: up to four names, those
/// the user has a direct message with first, and "…" when there are more. `None` with nobody
/// else in the call.
#[must_use]
pub fn row_people(ui: &Ui, room: &gacast_core::RoomId) -> Option<String> {
    ui.with_state(|s| {
        let people = gacast_core::call_people(s, room);
        let mut names: Vec<String> = people
            .iter()
            .take(gacast_core::CALL_ROW_PEOPLE)
            .map(|member| {
                member
                    .display_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map_or_else(
                        || crate::ui::display_name_of(s, &member.user),
                        str::to_owned,
                    )
            })
            .collect();
        if names.is_empty() {
            return None;
        }
        if people.len() > gacast_core::CALL_ROW_PEOPLE {
            names.push("…".to_owned());
        }
        Some(names.join(", "))
    })
}

/// The same words for the middle of a sentence, as the translator wrote them for it.
#[must_use]
pub fn row_marker_inline(ui: &Ui, members: usize) -> String {
    ui.n("call.marker_inline", members as u64, &[])
}

/// How a call bar control is painted. One scheme for every toggle, in the dock and in the
/// call card alike: what runs as it should (the microphone open, the sound on, the camera
/// sending) is a neutral disc with a plain icon, as a control that only starts something
/// is. What the user cut off (muted, deafened, the camera off) is a pale red disc with a red
/// edge and a slashed red icon, so a glance at the row finds what is off. A solid grey disc
/// for off looked pressed, like a switch that is on, and in a dark layout it was the
/// brightest disc of the row. Sending the screen has the accent's tint: the others see
/// something of the user's that they did not see before. Leaving is the one solid disc, red. The icon changes with the state, so the color is never the only sign, and the
/// tooltip names what a click does and how things stand now. Under the pointer the disc has
/// the button's plain tint.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    /// At rest: a toggle that is on, or a control that starts something. A neutral disc.
    Live,
    /// A toggle the user turned off: muted, deafened, the camera off. A light red disc with the
    /// slashed icon in red, in every layout. Leave alone is solid red.
    Off,
    /// Sharing the screen. An accent tint.
    Sending,
    /// Leaving the call.
    Leave,
}

/// A round control of the call bar: a painted disc, the icon on it, and an icon-only ghost
/// button on top that takes the clicks. `name` says what a click does and is the accessible
/// name; `tip` says it in full, naming what it acts on ("Mute microphone"), so the icon is
/// never the only thing that tells it. `tip_at` is `None` while the control's word stands
/// under it: the tooltip said the word again and covered the tiles and the timeline.
#[allow(clippy::too_many_arguments)]
fn control(
    t: &Theme,
    name: String,
    tip: String,
    glyph: MdIcon,
    tone: Tone,
    disabled: bool,
    tip_at: Option<(f32, TooltipSide)>,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    control_over(t, name, tip, glyph, tone, disabled, tip_at, None, on_click)
}

/// One step of the microphone control's level bar as an icon: a bar under the glyph as wide
/// as that step.
#[derive(Clone, Copy)]
struct MicRing(u8);

impl schnellui::icons::IconSource for MicRing {
    fn id(&self) -> schnellui::icons::IconId {
        schnellui::icons::IconId::new("gacast", "mic_bar", mic_rings()[usize::from(self.0)].0)
    }

    fn svg(&self) -> &'static str {
        mic_rings()[usize::from(self.0)].1
    }
}

/// The cache name and the SVG of every step of the ring, made once.
fn mic_rings() -> &'static [(&'static str, &'static str)] {
    static RINGS: std::sync::OnceLock<Vec<(&'static str, &'static str)>> =
        std::sync::OnceLock::new();
    RINGS.get_or_init(|| {
        (0..=MIC_FILL_STEPS)
            .map(|step| {
                let name: &'static str = Box::leak(step.to_string().into_boxed_str());
                let svg: &'static str = Box::leak(mic_bar_svg(step).into_boxed_str());
                (name, svg)
            })
            .collect()
    })
}

/// The level of the microphone control: a short bar under the glyph that grows wider as the
/// microphone gets louder, grey for sound and green for speech, and while the user speaks the
/// glyph turns green too. A green ring round the disc read as the keyboard's focus ring. Each
/// step of the bar is its own icon laid on the disc, and only the one for the current level
/// has a color, so the bar follows two signals and is never rebuilt. The green glyph lies on
/// the plain one and has a color only while the user speaks.
fn level_ring(ui: &Ui, t: &Theme) -> AnyView {
    let (level, speaking) = (ui.inner.sig.mic_level, ui.inner.sig.mic_speaking);
    let t = *t;
    let edge = size::call_button();
    let mut steps = Stack::new().size(edge, edge);
    for step in 1..=MIC_FILL_STEPS {
        steps = steps.child(
            schnellui::icons::Icon::new(MicRing(step))
                .size(edge)
                .color(mic_fill_color(&t, false, false))
                .reactive_attr(Attribute::Color, move || {
                    mic_fill_color(&t, level.get() == step, speaking.get())
                }),
        );
    }
    let voice = t.positive;
    let glyph = Row::new()
        .width(edge)
        .height(edge)
        .justify(Justify::Center)
        .align(Align::Center)
        .child(
            MdIcon::outlined("mic", outlined::ICON_MIC)
                .size(size::glyph())
                .color(crate::theme::shown_if(false, voice))
                .reactive_attr(Attribute::Color, move || {
                    crate::theme::shown_if(speaking.get(), voice)
                }),
        );
    boxed(steps.child(glyph))
}

/// [`control`] with a layer over the icon, and its tooltip on `side` of it, `clear` further
/// off than the usual gap.
#[allow(clippy::too_many_arguments)]
fn control_over(
    t: &Theme,
    name: String,
    tip: String,
    glyph: MdIcon,
    tone: Tone,
    disabled: bool,
    tip_at: Option<(f32, TooltipSide)>,
    layer: Option<AnyView>,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    let (disc, ink) = match tone {
        _ if disabled => (t.surface_muted, crate::theme::pale_ink(t)),
        Tone::Live => (t.surface_muted, t.text),
        // A toggle the user turned off is a light red tint with a red slashed glyph: it
        // warns that the others do not hear or see the user. The solid dark disc read as
        // "on", the dark layout's grey as disabled. Leave is solid red, so the two differ.
        Tone::Off => crate::theme::off_fill(t),
        Tone::Sending => crate::theme::mark_tint(t, t.accent, t.surface),
        // A saturated red with a white glyph in every layout: in a dark one the attention
        // color is a light salmon, and with dark ink it looked softer than the neutral discs.
        Tone::Leave => crate::theme::white_ink_fill(crate::theme::HANG_UP),
    };
    let width = if matches!(tone, Tone::Leave) {
        size::call_leave()
    } else {
        size::call_button()
    };
    // A neutral disc is hardly a step off the list, light or dark: an edge gives it its round
    // shape. It is the muted text's grey thinned over the disc, a step over a field's outline,
    // which stood at 3 to 1 and no more.
    let plain = disabled || matches!(tone, Tone::Live);
    let face = Panel::new()
        .width(width)
        .height(size::call_button())
        .radius(size::ROUND)
        .surface(disc);
    // A tinted disc has an edge in its glyph's color, so the row does not alternate
    // between discs with an edge and discs without. Leave, the one solid disc, has none.
    let tinted = !disabled && matches!(tone, Tone::Sending);
    let face = if plain {
        face.outline(crate::theme::tint_edge(t.text_muted, disc))
    } else if tinted {
        face.outline(crate::theme::tint_edge(ink, disc))
    } else {
        face.no_outline()
    };
    boxed(
        Stack::new()
            .size(width, size::call_button())
            .child(face)
            .child(
                Row::new()
                    .width(width)
                    .height(size::call_button())
                    .justify(Justify::Center)
                    .align(Align::Center)
                    .child(glyph.size(size::glyph()).color(ink)),
            )
            .child(layer.unwrap_or_else(|| boxed(Column::new())))
            .child(ThemeProvider::new(
                // Leave darkens its own red under the pointer; the accent's wash of the other
                // controls turned the red magenta. The others, an off toggle's light red disc
                // too, take the text's ink on their edge, so the one under the pointer stands
                // out of the row.
                if !disabled && matches!(tone, Tone::Leave) {
                    crate::theme::hang_up_button(round(*t))
                } else {
                    crate::theme::call_control(*t)
                },
                {
                    let button = crate::views::common::button(name).icon_only();
                    // In the dock `clear` lifts the tooltip over the state line, which it
                    // covered.
                    let button = match tip_at {
                        Some((clear, side)) => {
                            button.tooltip(tip).tooltip_side(side).tooltip_gap(clear)
                        }
                        None => button,
                    };
                    button
                        .appearance(ButtonAppearance::Ghost)
                        .width(width)
                        .height(size::call_button())
                        .disabled(disabled)
                        .on_click(on_click)
                },
            )),
    )
}

/// The call bar: the room and the state with Leave at its end, then one row of round
/// toggles: microphone, sound, camera, screen. Empty when there is no call. While the open
/// room's call card shows (`CallBarKey::in_card`), the card has the controls and the bar is
/// the room and the state alone.
pub(crate) fn call_bar(ui: &Ui, key: &CallBarKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| {
        let Some(call) = &key.call else {
            return boxed(Column::new());
        };
        // A phone, not the waveform: the waveform says someone is speaking, under a tile.
        let (state_glyph, state_color) = match &call.state {
            CallPhase::Connected => (MdIcon::outlined("call", outlined::ICON_CALL), t.positive),
            CallPhase::Failed(..) => (
                MdIcon::outlined("warning", outlined::ICON_WARNING),
                t.attention,
            ),
            CallPhase::Connecting | CallPhase::Reconnecting => {
                (MdIcon::outlined("call", outlined::ICON_CALL), t.text_muted)
            }
        };
        let mut words = Column::new()
            .gap(space::none())
            .align(Align::Stretch)
            .child(
                Text::new(call.room_name.clone())
                    .size(text::body())
                    .bold()
                    .ellipsis(),
            )
            .child(phase_line(&ui, t, &call.state, state_color));
        if let CallPhase::Failed(why, _) = &call.state {
            words = words.child(small(ui.m(why), t.text_muted));
        }
        // Leave ends the state line, a row away from the toggles: at the end of their row it
        // stood a gap from Share, and a slip ended the call.
        let mut state = Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(state_glyph.size(size::glyph()).color(state_color))
            .child(
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .child(words),
            );
        let mut column = Column::new()
            .width(crate::theme::call_bar())
            .gap(space::s())
            .align(Align::Stretch)
            .child(Divider::new());
        let dock = Placed {
            tip_at: (space::none(), TooltipSide::Above),
            labels: false,
        };
        if key.in_card {
            // The card has the controls and their failures. The bar says which call runs,
            // so it is not lost when the user opens another room, and keeps the two the
            // user wants from anywhere: the microphone and Leave. Without them a user in
            // Settings had to go back to the call's room to mute.
            // Leave stands a wide gap off the microphone: a row's gap away, a slip that
            // meant to mute ended the call.
            state = state.child(mute_control(&ui, t, call, dock)).child(
                schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                    left: crate::theme::dock_leave_gap() - space::s(),
                    ..Default::default()
                })
                .child(leave_control(&ui, t, dock)),
            );
            column = column.child(state);
        } else {
            state = state.child(leave_control(&ui, t, dock));
            // The toggles spread over the dock's width, so each has air on both sides.
            let controls = toggles(
                &ui,
                t,
                call,
                Placed {
                    tip_at: (crate::theme::dock_tip_clear(), TooltipSide::Above),
                    labels: false,
                },
            )
            .width(crate::theme::call_bar())
            .justify(Justify::SpaceBetween);
            column = column.child(state).child(controls);
            for why in [&call.camera_error, &call.share_error]
                .into_iter()
                .flatten()
            {
                column = column.child(error_small(t, ui.m(why)));
            }
        }
        // The column's own padding is small; the rest lifts the buttons onto the composer's
        // bottom line beside them, so the two bars end on one line.
        let column = schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
            bottom: space::l() - space::s(),
            ..Default::default()
        })
        .child(column);
        // A named group, so a test can measure the bar itself.
        boxed(with_name(column, ui.t("call.bar")))
    }))
}

/// Where a row of the call's controls stands: on which side their tooltips go and how far
/// off (`tip_at`), and whether each has its word under it.
#[derive(Clone, Copy)]
struct Placed {
    tip_at: (f32, TooltipSide),
    labels: bool,
}

impl Placed {
    /// Where the tooltips stand, or `None` while the word under each control says it.
    fn tip(self) -> Option<(f32, TooltipSide)> {
        (!self.labels).then_some(self.tip_at)
    }
}

/// The round controls of a call as one group: microphone, sound, camera, screen, and Leave at
/// the end, past a rule and a gap twice as wide as the toggles have between them, so the red
/// pill is never the next button over. A call that fills the window has them, where the dock
/// is gone. With `labels` each has a short word under it ("Mic", "Camera"): icons alone
/// left the user to hover each one to learn what it was.
///
/// With words they have no tooltips: the tooltip said the word again and covered the tiles
/// and the date line under the card. Without words their tooltips stand under them: above, in
/// the card, they covered the marks under the tiles (who is muted, who speaks), and in a call
/// that fills the window the bar is at the window's top.
fn controls(ui: &Ui, t: &Theme, call: &BarCall, labels: bool) -> Row {
    let placed = Placed {
        tip_at: (space::none(), TooltipSide::Below),
        labels,
    };
    // With words under the controls, the gap round the rule is wider still, so Leave's word
    // does not read as one more of the toggles'.
    let apart = if labels {
        space::l() + space::s()
    } else {
        space::l()
    };
    toggles(ui, t, call, placed)
        .child(Column::new().width(apart))
        .child(
            // On the discs' middle, also while words stand under them.
            Column::new()
                .height(size::call_button())
                .justify(Justify::Center)
                .child(
                    Panel::new()
                        .width(size::RULE)
                        .height(size::call_button() - space::s())
                        .padding(space::none())
                        .radius(space::none())
                        .no_outline()
                        .surface(t.separator),
                ),
        )
        .child(Column::new().width(apart))
        .child(leave_control(ui, t, placed))
}

/// `control` with `word` under it in the caption's size while `placed.labels`.
fn labelled(t: &Theme, placed: Placed, control: AnyView, word: String) -> AnyView {
    if !placed.labels {
        return control;
    }
    let ink = t.text_muted;
    boxed(
        Column::new()
            .gap(space::xs())
            .align(Align::Center)
            .child(control)
            .child(
                Text::new(word)
                    .size(text::caption())
                    .reactive_attr(Attribute::Color, move || ink),
            ),
    )
}

/// The red pill that leaves the call. `placed` places its tooltip as [`control`]'s.
fn leave_control(ui: &Ui, t: &Theme, placed: Placed) -> AnyView {
    let leave_ui = ui.clone();
    let name = ui.t("call.leave");
    labelled(
        t,
        placed,
        control(
            t,
            name.clone(),
            name,
            MdIcon::outlined("call_end", outlined::ICON_CALL_END),
            Tone::Leave,
            false,
            placed.tip(),
            move || leave_ui.dispatch(Command::LeaveCall),
        ),
        ui.t("call.label.leave"),
    )
}

/// The microphone's toggle with its level ring while it is on.
fn mute_control(ui: &Ui, t: &Theme, call: &BarCall, placed: Placed) -> AnyView {
    let mute_ui = ui.clone();
    let muted = call.muted;
    // The tooltips name the action and what it acts on. "Mute (microphone on)" said the
    // state a second time, and its length ran over the controls beside it.
    let (mute, mute_tip) = if muted {
        ("call.unmute", "call.tip.unmute")
    } else {
        ("call.mute", "call.tip.mute")
    };
    labelled(
        t,
        placed,
        control_over(
            t,
            ui.t(mute),
            ui.t(mute_tip),
            if muted {
                MdIcon::outlined("mic_off", outlined::ICON_MIC_OFF)
            } else {
                MdIcon::outlined("mic", outlined::ICON_MIC)
            },
            if muted { Tone::Off } else { Tone::Live },
            false,
            placed.tip(),
            // A muted microphone sends nothing, so it shows no level.
            (!muted).then(|| level_ring(ui, t)),
            move || mute_ui.dispatch(Command::SetMuted(!muted)),
        ),
        // The word says the state while the microphone is off, as the slashed glyph does.
        ui.t(if muted {
            "call.label.muted"
        } else {
            "call.label.mic"
        }),
    )
}

/// The call's toggles: microphone, sound, camera and screen. `placed` says on which side of
/// the row their tooltips stand, how far off, to clear what stands there, and whether each
/// has its word under it.
fn toggles(ui: &Ui, t: &Theme, call: &BarCall, placed: Placed) -> Row {
    let (deafen_ui, camera_ui, share_ui) = (ui.clone(), ui.clone(), ui.clone());
    let deafened = call.deafened;
    let (camera_on, sharing, share_pending) = (call.camera_on, call.sharing, call.share_pending);
    let (deafen, deafen_tip) = if deafened {
        ("call.undeafen", "call.tip.undeafen")
    } else {
        ("call.deafen", "call.tip.deafen")
    };
    let camera = if camera_on {
        "video.camera_off"
    } else {
        "video.camera_on"
    };
    let off = |off: bool| if off { Tone::Off } else { Tone::Live };
    let share = ui.t(if sharing {
        "video.stop_share"
    } else {
        "video.share"
    });
    let tip_at = placed.tip();
    // Every tooltip stands above or under its control, so none covers the control beside it.
    // The discs stand on one line; the words under them hang from it.
    Row::new()
        .gap(space::s())
        .align(Align::Start)
        .child(mute_control(ui, t, call, placed))
        .child(labelled(
            t,
            placed,
            control(
                t,
                ui.t(deafen),
                ui.t(deafen_tip),
                if deafened {
                    MdIcon::outlined("headset_off", outlined::ICON_HEADSET_OFF)
                } else {
                    MdIcon::outlined("headphones", outlined::ICON_HEADPHONES)
                },
                off(deafened),
                false,
                tip_at,
                move || deafen_ui.dispatch(Command::SetDeafened(!deafened)),
            ),
            ui.t(if deafened {
                "call.label.sound_off"
            } else {
                "call.label.sound"
            }),
        ))
        .child(labelled(
            t,
            placed,
            control(
                t,
                ui.t(camera),
                ui.t(camera),
                if camera_on {
                    MdIcon::outlined("videocam", outlined::ICON_VIDEOCAM)
                } else {
                    MdIcon::outlined("videocam_off", outlined::ICON_VIDEOCAM_OFF)
                },
                off(!camera_on),
                false,
                tip_at,
                move || camera_ui.dispatch(Command::SetCamera(!camera_on)),
            ),
            ui.t(if camera_on {
                "call.label.camera"
            } else {
                "call.label.camera_off"
            }),
        ))
        .child(labelled(
            t,
            placed,
            control(
                t,
                share.clone(),
                share,
                if sharing {
                    MdIcon::outlined("stop_screen_share", outlined::ICON_STOP_SCREEN_SHARE)
                } else {
                    MdIcon::outlined("screen_share", outlined::ICON_SCREEN_SHARE)
                },
                if sharing { Tone::Sending } else { Tone::Live },
                share_pending && !sharing,
                tip_at,
                move || {
                    share_ui.dispatch(if sharing {
                        Command::StopScreenShare
                    } else {
                        Command::StartScreenShare(None)
                    });
                },
            ),
            ui.t("call.label.share"),
        ))
}

/// The call's phase in words, and beside "In call" how long the call has run. The time is a
/// text of its own that follows the clock, so a second that passes rebuilds nothing.
fn phase_line(ui: &Ui, t: &Theme, phase: &CallPhase, color: Color) -> AnyView {
    let words = small(phase_text(ui, phase), color);
    if !matches!(phase, CallPhase::Connected) {
        return words;
    }
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(words)
            .child(call_time(ui, t)),
    )
}

/// How long the call has run, `m:ss`, in the muted ink of a caption. Empty until the clock
/// has seen the call connect.
fn call_time(ui: &Ui, t: &Theme) -> AnyView {
    call_time_in(ui, text::caption(), t.text_muted)
}

/// [`call_time`] at the text size `text_size` in `ink`, after a stopwatch in the same ink: the
/// bare "12:34" after "3 people" read as a time of day, not as how long the call has run.
fn call_time_in(ui: &Ui, text_size: f32, ink: Color) -> AnyView {
    let clock = ui.inner.sig.call_clock;
    let words = ui.t("call.duration");
    boxed(
        Row::new()
            .gap(space::xs())
            .align(Align::Center)
            .child(with_label(
                MdIcon::outlined("timer", outlined::ICON_TIMER)
                    .size(size::glyph_small())
                    .color(ink),
                words,
            ))
            .child(
                Text::dynamic(move || {
                    clock.get().map_or_else(String::new, |seconds| {
                        crate::format::clip_time(u64::from(seconds) * crate::theme::MS_PER_SECOND)
                    })
                })
                .size(text_size)
                .reactive_attr(Attribute::Color, move || ink),
            ),
    )
}

/// A failure under the call bar's buttons, in the attention color.
fn error_small(t: &Theme, content: String) -> AnyView {
    let color = t.attention;
    boxed(
        Text::new(content)
            .size(text::caption())
            .wrap(WrapMode::Word)
            .role(schnellui::a11y::Role::Status)
            .reactive_attr(schnellui::widgets::Attribute::Color, move || color),
    )
}

/// A caption line in `color`.
fn small(content: String, color: schnellui::scene::Color) -> AnyView {
    boxed(
        Text::new(content)
            .size(text::caption())
            .wrap(WrapMode::Word)
            .reactive_attr(schnellui::widgets::Attribute::Color, move || color),
    )
}

/// `small` on one line, for a row with a button at its end: a wrapping text there was measured
/// wider than its words and pushed the button past the card's padding.
/// In a narrow card it gives way first and ends in an ellipsis, so the fold button keeps its
/// place at the card's edge.
fn caption_line(content: String, color: schnellui::scene::Color) -> AnyView {
    boxed(
        Flex::new()
            .shrink(crate::theme::SHRINK)
            .min_width(space::none())
            .child(
                Text::new(content)
                    .size(text::caption())
                    .ellipsis()
                    .reactive_attr(schnellui::widgets::Attribute::Color, move || color),
            ),
    )
}

/// How many are in the call, in words.
fn people(ui: &Ui, count: usize) -> String {
    ui.n("call.people", count as u64, &[])
}

/// The call above the timeline: a card with the state and one tile per device, a picture where
/// there is one and the avatar where there is none. Empty when the user is not in this room's
/// call.
pub(crate) fn call_panel(ui: &Ui, key: &CallPanelKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| {
        let Some(call) = &key.call else {
            return boxed(Column::new());
        };
        if call.layout == RoomLayout::Full
            && let Some(view) = full_view(&ui, t, call)
        {
            return view;
        }
        let theater = matches!(call.layout, RoomLayout::Theater { .. });
        let mut title = Row::new().gap(space::s()).align(Align::Center).child(
            Text::new(ui.t("call.participants"))
                .size(text::lead())
                .bold(),
        );
        // The count belongs to the title ("Call participants  3 people"); the encryption
        // mark stands apart at the other end, so the two do not read as one phrase.
        // A narrow pane leaves it out, so the fold button stays inside the card's padding
        // and the card is a line shorter in a small window: the tiles under it show the
        // people, and the room's row and the dock say how many.
        let inline =
            schnellui::widgets::ResponsiveQuery::viewport().min_width(size::call_mark_inline());
        let alone =
            schnellui::widgets::ResponsiveQuery::viewport().max_width(size::call_mark_alone());
        // Folded, the faces under the title say who is there and how many more: the count
        // beside them said it twice, and its width pushed Show call out of a narrow card.
        let folded = !theater
            && key
                .folded
                .unwrap_or_else(|| key.short || video::crowded(call));
        if !call.participants.is_empty() && !folded {
            let count = muted(t, people(&ui, call.participants.len()));
            title = title.child(boxed(
                schnellui::widgets::Responsive::new(inline).child(count),
            ));
        }
        // Folded, the faces of the first few stand after the title, the speaker's in its green
        // ring: a glance tells the call is live and who talks, where the count alone did not.
        if folded && !call.participants.is_empty() {
            title = title.child(faces(&ui, t, call));
        }
        // "In call" is what the dock and the room's row already say. The card names a phase
        // only while it is something else: connecting, reconnecting or failed.
        if !matches!(call.state, CallPhase::Connected) {
            title = title.child(muted(t, phase_text(&ui, &call.state)));
        } else if !folded || !call.docked {
            // How long the call has run, in every layout of the open card: it had it only
            // while the dock with its own time was gone, so the time came and went with
            // theater mode. A folded card beside the dock leaves it to the dock: its title
            // line has the faces, and a narrow one had no room for the time as well.
            title = title.child(call_time(&ui, t));
        }
        title = title.child(Flex::new().grow(GROW).child(Column::new()));
        // One mark for the whole call while every device encrypts. A device that does not
        // has its warning on its own tile.
        let mark_row = |locked: bool, words: String, color| {
            let icon = if locked {
                MdIcon::outlined("lock", outlined::ICON_LOCK)
            } else {
                MdIcon::outlined("warning", outlined::ICON_WARNING)
            };
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .child(icon.size(size::glyph_small()).color(color))
                .child(caption_line(words, color))
        };
        let mark = if !call.participants.is_empty() && call.participants.iter().all(|p| p.encrypted)
        {
            Some((true, ui.t("call.encrypted"), t.positive))
        } else if call.participants.iter().any(|p| !p.encrypted) {
            // Said here as well as on the tile: the room's header says "Encrypted", and the
            // call's own line must not leave that standing for its media. A caution, not a
            // loss: amber, as every warning that nothing is gone yet.
            Some((
                false,
                ui.t("call.partly_encrypted"),
                crate::theme::caution(t),
            ))
        } else {
            None
        };
        // In a wide pane the mark ends the title line; in a narrow one it has a line of its
        // own under the title, so its words stay whole and the fold button stays in the card.
        // A call that fills the window has the room list's width too, so the mark always
        // fits its title line there.
        let fills = call.layout.fills();
        let own_line = mark
            .as_ref()
            .filter(|_| !fills)
            .map(|(icon, words, color)| {
                schnellui::widgets::Responsive::new(alone).child(mark_row(
                    *icon,
                    words.clone(),
                    *color,
                ))
            });
        // Folded beside the dock, the mark stands on the controls' line, at its start, which
        // is empty: on the title's line, after four faces, "Encrypted" ended in an ellipsis.
        let folded_mark = mark
            .clone()
            .filter(|_| folded && call.bar.is_some())
            .map(|(icon, words, color)| mark_row(icon, words, color));
        if let Some((icon, words, color)) = mark.filter(|_| folded_mark.is_none()) {
            title = if fills {
                title.child(mark_row(icon, words, color))
            } else {
                title.child(
                    schnellui::widgets::Responsive::new(inline).child(mark_row(icon, words, color)),
                )
            };
        }
        // Folded, the card is its title line and the chat under it has the room. Theater
        // mode does not fold: it hides the chat instead.
        // A window too low for the tiles, or a call too crowded for its share, starts with
        // the card folded, until the user opens or folds it.
        let fold_ui = ui.clone();
        // A wider gap before the buttons than between the words, so their keyboard rings
        // stand clear of the encryption mark.
        title = title.child(Column::new().width(space::xs()));
        for button in view_buttons(&ui, t, call, folded) {
            title = title.child(button);
        }
        if folded {
            // Folded, the way back to the tiles is a button in words: a small chevron at the
            // card's end was the only way to the video, and few found it.
            title = title.child(
                crate::views::common::button(ui.t("call.unfold"))
                    .display(ui.t("call.unfold_word"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || fold_ui.fold_call(false)),
            );
        } else if !theater {
            title = title.child(crate::views::common::icon_button(
                t,
                ui.t("call.fold"),
                MdIcon::outlined("expand_less", outlined::ICON_EXPAND_LESS),
                move || fold_ui.fold_call(true),
            ));
        }
        let mut head = Column::new()
            .gap(space::xs())
            .align(Align::Stretch)
            .child(title);
        // Folded, the card has the call's controls on the line under its title, as it has
        // them under its tiles while open: the controls have one home while the card shows.
        let folded_bar = call.bar.as_ref().filter(|_| folded);
        match (folded_bar, own_line) {
            (Some(bar), _) => {
                let mut row = Row::new().gap(space::s()).align(Align::Center);
                if let Some(mark) = folded_mark {
                    row = row.child(mark);
                }
                row = row
                    .child(Flex::new().grow(GROW).child(Column::new()))
                    .child(controls(&ui, t, bar, false));
                head = head.child(row);
                for why in [&bar.camera_error, &bar.share_error].into_iter().flatten() {
                    head = head.child(error_small(t, ui.m(why)));
                }
            }
            (None, Some(line)) => head = head.child(line),
            (None, None) => {}
        }
        let mut column = Column::new()
            .gap(space::m())
            .align(Align::Stretch)
            .child(head);
        if folded {
            // Folded, the card is as high as its title, also beside the chat, where its
            // column would stretch it: it stands at the column's top.
            return boxed(
                Column::new().align(Align::Stretch).child(
                    Panel::new()
                        .padding(space::l())
                        .radius(size::CARD_RADIUS)
                        .surface(t.surface)
                        .child(column),
                ),
            );
        }
        if let CallPhase::Failed(why, _) = &call.state {
            column = column.child(error_line(t, &ui.why(why)));
        }
        if call.participants.is_empty() && !matches!(call.state, CallPhase::Failed(..)) {
            column = column.child(muted(t, ui.t("call.waiting")));
        }
        let grid = video::grid(&ui, t, call);
        let card = Panel::new()
            .padding(space::l())
            .radius(size::CARD_RADIUS)
            .surface(t.surface);
        // Beside the chat the tiles are sized for the height of the column, and the card is as
        // high as its tiles: a card stretched to the composer's foot left a blank band under
        // them. Above the chat it is as high as its tiles too, so the chat keeps the rest of
        // the window.
        if call.stage.is_some() && call.layout != (RoomLayout::Theater { chat: true }) {
            // Beside the chat the card ends where the composer ends, and its tiles stand right
            // under its title: a card as high as its tiles left a blank band under it in a
            // window whose column is higher than the tiles need, and tiles in the middle of
            // the height stood apart from their title.
            // The call's controls stand under the tiles, as `stage::stage_box` leaves them
            // room.
            if call.layout == RoomLayout::Beside {
                // The tiles and the controls are one block, the controls right under the
                // names, and the block stands in the middle of the card's height. Spread apart,
                // a big window whose width keeps the tiles short of the height left a blank
                // band between the names and the controls. No filler: a filler added a gap the
                // box did not count, and the card ran to the window's edge.
                let mut middle = Column::new()
                    .fill()
                    .gap(space::m())
                    .align(Align::Stretch)
                    .justify(Justify::Center);
                if let Some(grid) = grid {
                    middle = middle.child(grid);
                }
                middle = middle.child(with_controls(
                    &ui,
                    t,
                    call,
                    Column::new().gap(space::m()).align(Align::Stretch),
                ));
                column = column
                    .fill()
                    .child(Flex::new().grow(GROW).basis(space::none()).child(middle));
                return boxed(
                    Column::new()
                        .fill()
                        .align(Align::Stretch)
                        .child(card.min_height(call.beside_high as f32).child(column)),
                );
            }
            if let Some(grid) = grid {
                column = column.child(grid);
            }
            column = with_controls(&ui, t, call, column);
            return boxed(
                Column::new()
                    .fill()
                    .align(Align::Stretch)
                    .child(card.child(column)),
            );
        }
        if let Some(grid) = grid {
            column = column.child(grid);
        }
        column = with_controls(&ui, t, call, column);
        boxed(card.child(column))
    }))
}

/// The buttons of the call card's title line that change how the call lays out: the focused
/// tile in the whole window, the chat in theater mode, and theater mode itself.
fn view_buttons(ui: &Ui, t: &Theme, call: &PanelCall, folded: bool) -> Vec<AnyView> {
    let mut buttons = Vec::new();
    // Only a tile with a picture fills the window: an avatar that large says nothing more.
    // With none focused the button is there too while any tile has a picture, and fills the
    // window with the first: it came and went with the focus, and a call with a shared screen
    // had no way to the whole window in sight.
    // A folded card shows no tile, so it has no button that fills the window with one.
    let full = call
        .focus
        .clone()
        .filter(|focus| video::has_picture(ui, call, focus))
        .or_else(|| video::first_picture(ui, call))
        .filter(|_| !folded);
    if let Some(target) = full {
        let full_ui = ui.clone();
        let name = video::tile_name(ui, call, &target);
        let focused = call.focus.as_ref() == Some(&target);
        buttons.push(kept(
            ui,
            crate::ui::CALL_FULL_FOCUS,
            crate::views::common::icon_button(
                t,
                ui.f("call.full", &[("name", &name)]),
                MdIcon::outlined("fullscreen", outlined::ICON_FULLSCREEN),
                move || {
                    if !focused {
                        full_ui.focus_tile(target.clone());
                    }
                    full_ui.set_call_full(true);
                },
            ),
        ));
    }
    let window = ui.inner.window.get();
    // A window too low for the chat under the call has theater mode without it: no button
    // shows a chat that does not fit.
    if let RoomLayout::Theater { chat } = call.layout
        && crate::stage::theater_chat_fits(window)
    {
        let chat_ui = ui.clone();
        // An icon button like the others of the title line, its words in the tooltip: a
        // bordered button of words stood apart from the icons beside it. A panel at the
        // bottom closing and opening, as the chat is under the call; a crossed speech bubble
        // was a puzzle.
        buttons.push(kept(
            ui,
            crate::ui::CALL_CHAT_FOCUS,
            // One glyph either way, and no fill: the chat under the call shows whether it
            // is open. With the selection's fill while the chat showed, it stood beside the
            // lit theater button as a second lit button, and the two read as a choice of
            // layouts with no way to tell which one was on. The tooltip names what a click
            // does. A glyph that swapped with the state read as two different buttons.
            crate::views::common::icon_button_clear_on(
                t,
                ui.t(if chat {
                    "call.hide_chat"
                } else {
                    "call.show_chat"
                }),
                MdIcon::outlined("bottom_panel_open", outlined::ICON_BOTTOM_PANEL_OPEN),
                space::none(),
                false,
                move || chat_ui.show_theater_chat(!chat),
            ),
        ));
    }
    let theater = matches!(call.layout, RoomLayout::Theater { .. });
    // Under `theme::list_folds()` the call has the pane's width already: no theater mode.
    if !theater && !crate::stage::theater_fits(window) {
        return buttons;
    }
    let theater_ui = ui.clone();
    buttons.push(kept(
        ui,
        crate::ui::CALL_THEATER_FOCUS,
        // A frame as wide as the window: the corners of Fill window beside it and the
        // diagonal arrows after them were two arrows of one kind, and nobody told the two
        // apart. One glyph in and out of theater mode, with the selection's fill while it is
        // on: a frame that turned into columns read as another button.
        crate::views::common::icon_button_clear_on(
            t,
            ui.t(if theater {
                "call.leave_theater"
            } else {
                "call.theater"
            }),
            MdIcon::outlined("width_full", outlined::ICON_WIDTH_FULL),
            space::none(),
            theater,
            move || theater_ui.set_theater(!theater),
        ),
    ));
    buttons
}

/// `view` under the kept reference `key`, so the keyboard comes back to it after a rebuild.
fn kept(ui: &Ui, key: &str, view: AnyView) -> AnyView {
    boxed(AnyViewRef::new(ui.kept_ref(key), view))
}

/// `column` with the call's controls under its tiles.
fn with_controls(ui: &Ui, t: &Theme, call: &PanelCall, mut column: Column) -> Column {
    let Some(bar) = &call.bar else {
        return column;
    };
    // One group in the middle of the card, under the middle of the tiles. The words under
    // the controls go only where they do not fit (`PanelCall::labels`); the tooltips still
    // name the controls there.
    column = column.child(Row::new().justify(Justify::Center).child(controls(
        ui,
        t,
        bar,
        call.labels,
    )));
    for why in [&bar.camera_error, &bar.share_error].into_iter().flatten() {
        column = column.child(error_small(t, ui.m(why)));
    }
    column
}

/// One tile filling the window: a bar with the way back, the tile's name and the call's
/// controls, and the picture under it on a black ground, edge to edge. The rail and the pane's
/// padding are gone. `None` when the tile has no picture.
///
/// The bar is part of the stage: the stage's black with the rail's light ink, in every
/// layout. A light bar over the black stage was a bright band that drew the eye off the
/// picture, and a navy one stood apart from the black bars beside the picture.
fn full_view(ui: &Ui, t: &Theme, call: &PanelCall) -> Option<AnyView> {
    let (name, picture) = video::full_picture(ui, call)?;
    let (back_ui, labels) = (ui.clone(), call.labels);
    let dark = crate::theme::spine(*t);
    let t = &dark;
    let mut bar = Row::new()
        .gap(space::m())
        .align(Align::Center)
        // The way back in words: a lone icon in the corner of a black screen was found only
        // by those who knew it was there. Its edge is the one the round controls at the other
        // end have: the rail's faint outline on the black bar left a label, not a button. The
        // tooltip names Esc, which does the same.
        .child(kept(
            ui,
            crate::ui::CALL_FULL_LEAVE_FOCUS,
            boxed(ThemeProvider::new(
                Theme {
                    outline: t.text_muted,
                    ..*t
                },
                crate::views::common::button(ui.t("call.leave_full"))
                    .appearance(ButtonAppearance::Outline)
                    .tooltip(ui.t("call.leave_full_tip"))
                    .tooltip_side(TooltipSide::Below)
                    .on_click(move || back_ui.set_call_full(false)),
            )),
        ))
        // The key that does the same, as a key cap beside the button: in the tooltip alone
        // it was seen only by those who rested the pointer on the button.
        .child(key_cap(t, ui.t("call.leave_full_key")))
        .child(
            Flex::new()
                .shrink(SHRINK)
                .min_width(space::none())
                .child(Text::new(name).size(text::lead()).bold().ellipsis()),
        )
        // The time in the name's ink and a step over a caption: a grey caption on the black
        // bar was hard to read from where one watches a picture that fills the window.
        .child(call_time_in(ui, text::body(), t.text))
        .child(Flex::new().grow(GROW).child(Column::new()))
        // Air between the time and the controls: right against the microphone the time
        // read as the control's own.
        .child(Column::new().width(space::m()));
    if let Some(call) = &call.bar {
        // Discs a step lighter than the rail's: the rail's near-black discs on the black
        // stage showed only a thin edge.
        let lit = crate::theme::stage_controls(*t);
        bar = bar.child(controls(ui, &lit, call, labels));
    }
    // The bar keeps the air the pane's padding gave it; the picture has none. The controls
    // stand a padding's width off the window's top and right edges: 8 px off the top, Leave
    // looked cut by the edge.
    let inset = |view: AnyView| {
        Pad::insets(EdgeInsets {
            left: space::l(),
            right: space::l(),
            top: space::l(),
            bottom: space::s(),
        })
        .child(view)
    };
    let mut head = Column::new()
        .gap(space::none())
        .align(Align::Stretch)
        .child(inset(boxed(bar)));
    // Who is in the call, who speaks and who is muted, on a line under the bar: the picture
    // alone left nobody in the window who could tell who was talking.
    if let Some(line) = people_line(ui, t, call) {
        head = head.child(
            Pad::insets(EdgeInsets {
                left: space::l(),
                right: space::l(),
                top: space::none(),
                bottom: space::s(),
            })
            .child(line),
        );
    }
    if let Some(call) = &call.bar {
        for why in [&call.camera_error, &call.share_error]
            .into_iter()
            .flatten()
        {
            head = head.child(inset(error_small(t, ui.m(why))));
        }
    }
    let head = ThemeProvider::new(
        dark,
        Panel::new()
            .padding(space::none())
            .radius(space::none())
            .no_outline()
            .surface(crate::theme::STAGE)
            .child(head),
    );
    // The picture in the middle of a black ground: a window of another shape than the
    // picture has the picture's own black bars beside it, and the ground joins them.
    Some(boxed(
        Column::new()
            .fill()
            .gap(space::none())
            .align(Align::Stretch)
            .child(head)
            .child(
                Flex::new().grow(GROW).basis(space::none()).child(
                    Stack::new()
                        .fill()
                        .child(
                            Panel::new()
                                .padding(space::none())
                                .radius(space::none())
                                .no_outline()
                                .surface(crate::theme::STAGE),
                        )
                        .child(
                            Row::new()
                                .fill()
                                .justify(Justify::Center)
                                .align(Align::Center)
                                .child(picture),
                        ),
                ),
            ),
    ))
}

/// The people of a call that fills the window in one line, those who speak first: each with
/// a small avatar, green-ringed while they speak, the name, the waveform while they speak
/// and the struck microphone while they are muted, as the line under a tile has them. Names
/// alone in a caption's size were hard to read from where one watches the picture. At most `theme::FULL_PEOPLE`, then how many more there are.
/// `None` while nobody is in the call.
fn people_line(ui: &Ui, t: &Theme, call: &PanelCall) -> Option<AnyView> {
    if call.participants.is_empty() {
        return None;
    }
    let mut people: Vec<&CallParticipant> = call.participants.iter().collect();
    people.sort_by_key(|p| !p.speaking);
    let ink = t.text;
    let mut row = Row::new()
        .height(crate::stage::full_people_line())
        .gap(space::l())
        .align(Align::Center);
    for p in people.iter().take(crate::theme::FULL_PEOPLE) {
        let name = who(p);
        let mut one = Row::new()
            .gap(space::xs())
            .align(Align::Center)
            .child(avatar_disc(
                t,
                &gacast_core::space_initials(&name),
                p.user.as_str(),
                p.speaking,
                crate::theme::chip_avatar(),
            ));
        if p.speaking {
            one = one.child(with_label(
                MdIcon::outlined("graphic_eq", outlined::ICON_GRAPHIC_EQ)
                    .size(size::glyph_nav())
                    .color(t.positive),
                ui.t("call.speaking"),
            ));
        }
        one = one.child(
            Text::new(name)
                .size(text::body())
                .reactive_attr(Attribute::Color, move || ink),
        );
        if p.muted {
            one = one.child(with_label(
                MdIcon::outlined("mic_off", outlined::ICON_MIC_OFF)
                    .size(size::glyph_nav())
                    .color(t.attention),
                ui.t("call.muted"),
            ));
        }
        row = row.child(one);
    }
    let more = people.len().saturating_sub(crate::theme::FULL_PEOPLE);
    if more > 0 {
        row = row.child(muted(t, ui.f("call.more_faces", &[("count", &more)])));
    }
    Some(boxed(row))
}

/// `key` in a small frame, as a key on the keyboard: the caption's size in the muted ink,
/// with the edge the controls beside it have.
fn key_cap(t: &Theme, key: String) -> AnyView {
    let ink = t.text_muted;
    boxed(
        Panel::new()
            .padding(space::none())
            .radius(size::ROW_RADIUS)
            .outline(t.text_muted)
            .surface(crate::theme::STAGE)
            .child(
                Pad::insets(EdgeInsets {
                    left: space::s(),
                    right: space::s(),
                    top: space::xs(),
                    bottom: space::xs(),
                })
                .child(
                    Text::new(key)
                        .size(text::caption())
                        .reactive_attr(Attribute::Color, move || ink),
                ),
            ),
    )
}

/// The faces of the first `theme::CALL_FACES` people of `call` in a row, each named for a
/// screen reader, and how many more there are.
fn faces(ui: &Ui, t: &Theme, call: &PanelCall) -> AnyView {
    let edge = crate::theme::call_face();
    let mut row = Row::new().gap(space::xs()).align(Align::Center);
    for p in call.participants.iter().take(crate::theme::CALL_FACES) {
        let name = who(p);
        row = row.child(with_label(
            avatar_disc(
                t,
                &gacast_core::space_initials(&name),
                p.user.as_str(),
                p.speaking,
                edge,
            ),
            name,
        ));
    }
    let more = call
        .participants
        .len()
        .saturating_sub(crate::theme::CALL_FACES);
    if more > 0 {
        row = row.child(muted(t, ui.f("call.more_faces", &[("count", &more)])));
    }
    boxed(row)
}

/// A person's name for a call: the display name, else the user id.
pub(super) fn who(p: &CallParticipant) -> String {
    p.display_name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| p.user.as_str().to_owned())
}

/// A round badge with the person's initials, `outer` across. The ring is green while they
/// speak: in the accent it looked like the keyboard's focus ring. The ring is never the only
/// sign: the tile also says "Speaking".
///
/// The disc has the person's own color, picked by `seed` (their user id), as their avatar has
/// in the room list and the timeline.
pub(super) fn avatar_disc(
    t: &Theme,
    initials: &str,
    seed: &str,
    speaking: bool,
    outer: f32,
) -> AnyView {
    let (tint, ink) = (
        crate::theme::avatar_tint(t, seed),
        crate::theme::avatar_ink(t, seed),
    );
    let ring = if speaking { t.positive } else { t.surface };
    let inner = ring_inner(outer);
    boxed(
        Stack::new()
            .size(outer, outer)
            .child(
                Panel::new()
                    .width(outer)
                    .height(outer)
                    .no_outline()
                    .radius(size::ROUND)
                    .surface(ring),
            )
            .child(
                Pad::all(size::RING_WIDTH).child(
                    Stack::new()
                        .size(inner, inner)
                        .child(
                            Panel::new()
                                .width(inner)
                                .height(inner)
                                .no_outline()
                                .radius(size::ROUND)
                                .surface(tint),
                        )
                        .child(
                            // A container is transparent to the pointer.
                            Column::new()
                                .size(inner, inner)
                                .align(Align::Center)
                                .justify(Justify::Center)
                                .child(
                                    Text::new(initials.to_owned())
                                        .size(if outer < size::tile_ring() {
                                            text::caption()
                                        } else if outer < size::tile_ring_max() {
                                            text::lead()
                                        } else {
                                            text::display()
                                        })
                                        .bold()
                                        .reactive_attr(Attribute::Color, move || ink),
                                ),
                        ),
                ),
            ),
    )
}

/// Settings, Audio and calls: a card each for the microphone, the speakers, the microphone
/// processing, the camera and the call server.
pub(super) fn audio_section(ui: &Ui, t: &Theme, key: &AudioKey) -> AnyView {
    let (input_ui, save_ui) = (ui.clone(), ui.clone());
    let draft = ui.inner.forms.borrow().call_server.clone();
    // Save waits for a change, as the primary of every other form waits for its fields.
    let saved = key.call_server.clone().unwrap_or_default();
    let changed = ui.inner.sig.call_server_changed;
    changed.set(draft.trim() != saved.trim());
    // An unencrypted address to a non-loopback host (ws:// or http://) is saved only on a
    // second click of Save, as an armed Remove is: the first click arms it and says so.
    let armed = schnellui::signal::create_signal(false);
    let attention = t.attention;
    let insecure_text = ui.t("call.insecure_confirm");
    let note = match (key.advertised, &key.call_server) {
        (Some(true), _) => ui.t("call.note_advertised"),
        (Some(false), None) => ui.t("call.note_none"),
        (Some(false), Some(_)) => ui.t("call.note_fallback"),
        (None, _) => ui.t("call.note_unknown"),
    };
    // The field with Save beside it, as the path of an extension has Add: Save acts on the
    // field and waits for an edit of it. The field is as wide as that path's, for a long
    // address. The note under them wraps at the card's width.
    let server = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .child(AnyViewRef::new(
                    ui.kept_ref(names::CALL_SERVER),
                    crate::views::common::field_input(
                        ui.t("call.server"),
                        size::ext_path(),
                        &draft,
                        move |v| {
                            input_ui.inner.forms.borrow_mut().call_server = v.to_owned();
                            let differs = v.trim() != saved.trim();
                            if changed.get() != differs {
                                changed.set(differs);
                            }
                            // A new address is not confirmed yet.
                            armed.set(false);
                        },
                    ),
                ))
                .child(AnyViewRef::new(
                    ui.kept_ref(names::SAVE_SERVER),
                    // Off until the address changes. Outlined: the toolkit repaints the
                    // label of a filled button that a signal turns off but keeps its accent
                    // fill, and the grey word on the blue fill read as an enabled Save. An
                    // outlined button has the card's ground either way. No tooltip: on a
                    // button that is off it stood over the card as a loose hint, and Save
                    // beside an address nobody edited says why it waits.
                    crate::views::common::button(ui.t("call.save_server"))
                        .display(ui.t("call.save"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || {
                            let text = save_ui.inner.forms.borrow().call_server.trim().to_owned();
                            if text.is_empty() {
                                armed.set(false);
                                save_ui.dispatch(Command::SetCallServer(None));
                                return;
                            }
                            // Unencrypted to a non-loopback host: arm first, save on the
                            // second click. Loopback (a local test server) saves at once.
                            let plaintext = gacast_core::call_server_security(&text, false)
                                == gacast_core::CallServerSecurity::Plaintext;
                            if plaintext && !armed.get() {
                                armed.set(true);
                                return;
                            }
                            armed.set(false);
                            save_ui.dispatch(Command::SetCallServer(Some(text)));
                        })
                        .reactive_attr(Attribute::Disabled, move || !changed.get()),
                ))
                // Armed, the reason says so in red beside the button, as the armed Remove
                // of an extension does.
                .child(
                    schnellui::widgets::Text::dynamic(move || {
                        if armed.get() {
                            insecure_text.clone()
                        } else {
                            String::new()
                        }
                    })
                    .size(text::caption())
                    .role(schnellui::a11y::Role::Status)
                    .reactive_attr(Attribute::Color, move || attention),
                ),
        )
        .child(muted_wrapped(t, note));
    boxed(
        Column::new()
            .gap(space::m())
            .align(Align::Stretch)
            // Once for the page, over its cards: under the microphone and again under the
            // speakers it read as two different rules.
            .child(muted_wrapped(t, ui.t("call.devices_note")))
            // One card under the other, as every card of the page is. Side by side, a
            // running microphone test left a tall hole beside the speakers card.
            .child(settings_card(
                t,
                ui.t("call.microphone"),
                ui.t("call.microphone_about"),
                // Stretched, so the meters of the test run to the card's edge as the voice
                // gate's meter does. The dropdown keeps its own width in a row.
                Column::new()
                    .gap(space::s())
                    .align(Align::Stretch)
                    .child(Row::new().child(devices(
                        ui,
                        t,
                        &key.audio.inputs,
                        key.audio.input.as_deref(),
                        DevicePick::Input,
                        key.open,
                    )))
                    .child(level_slider(
                        ui,
                        t,
                        names::MIC_LEVEL,
                        ui.t("call.mic_level"),
                        key.audio.input_level,
                        Command::SetInputLevel,
                    ))
                    .child(mic_test(ui, t, key)),
            ))
            .child(settings_card(
                t,
                ui.t("call.speakers"),
                ui.t("call.speakers_about"),
                // Stretched for the slider; the dropdown keeps its own width in a row.
                Column::new()
                    .gap(space::s())
                    .align(Align::Stretch)
                    .child(Row::new().child(devices(
                        ui,
                        t,
                        &key.audio.outputs,
                        key.audio.output.as_deref(),
                        DevicePick::Output,
                        key.open,
                    )))
                    .child(level_slider(
                        ui,
                        t,
                        names::SPEAKERS_LEVEL,
                        ui.t("call.speakers_level"),
                        key.audio.output_level,
                        Command::SetOutputLevel,
                    )),
            ))
            .child(settings_card(
                t,
                ui.t("call.processing"),
                ui.t("call.processing_about"),
                processing_switches(ui, t, &key.audio, key.meter),
            ))
            .child(super::echo::card(ui, t, key))
            .child(settings_card(
                t,
                ui.t("call.camera"),
                ui.t("call.camera_about"),
                video::camera_section(
                    ui,
                    t,
                    &key.video,
                    key.open,
                    key.preview,
                    key.preview_error.as_ref().map(|m| ui.m(m)).as_deref(),
                ),
            ))
            .child(settings_card(
                t,
                ui.t("call.server"),
                ui.t("call.server_about"),
                server,
            )),
    )
}

/// The three microphone switches, each with a line that says what it does, and the line that
/// says what runs the noise suppression.
fn processing_switches(
    ui: &Ui,
    t: &Theme,
    audio: &gacast_core::AudioSettings,
    meter: bool,
) -> AnyView {
    let row = |key: &'static str, id: &str, on: bool, command: fn(bool) -> Command| {
        let ui = ui.clone();
        let (name, about) = (ui.t(id), ui.t(&format!("{id}_about")));
        // The name and its line at the left, the switch at the row's end: every switch of
        // Settings stands there, as an extension's does.
        Row::new()
            .gap(space::m())
            .align(Align::Center)
            .child(
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(
                        Column::new()
                            .gap(space::xs())
                            .align(Align::Stretch)
                            .child(Text::new(name.clone()).size(text::body()).bold())
                            .child(muted_wrapped(t, about)),
                    ),
            )
            .child(AnyViewRef::new(
                ui.kept_ref(key),
                with_label(
                    Switch::new(on).on_toggle(move |v| ui.dispatch(command(v))),
                    name,
                ),
            ))
    };
    // What runs it, or a spinner beside the words while the app finds out: the words alone
    // read as a state that stays.
    let backend = match audio.denoise_backend.as_ref() {
        Some(device) => muted_wrapped(t, ui.f("call.backend", &[("device", &ui.m(device))])),
        None => {
            let words = ui.t("call.backend_unknown");
            boxed(
                Row::new()
                    .gap(space::s())
                    .align(Align::Center)
                    .child(
                        schnellui::widgets::LoadingSpinner::new()
                            .size(size::glyph_small())
                            .name(words.clone()),
                    )
                    .child(muted(t, words)),
            )
        }
    };
    let column = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        // No note that changes apply at once: the line over the cards says it for the page.
        // The switches stand further apart than a name from its line, so one switch's line
        // and the next one's name do not read as one block.
        .child(
            Column::new()
                .gap(space::m())
                .align(Align::Stretch)
                .child(row(
                    names::NOISE_SUPPRESSION,
                    "call.noise",
                    audio.noise_suppression,
                    Command::SetNoiseSuppression,
                ))
                .child(row(
                    names::ECHO_CANCELLATION,
                    "call.echo",
                    audio.echo_cancellation,
                    Command::SetEchoCancellation,
                ))
                .child(row(
                    names::GAIN_CONTROL,
                    "call.gain",
                    audio.gain_control,
                    Command::SetGainControl,
                )),
        )
        .child(part_rule())
        .child(voice_gate(ui, t, audio.voice_gate, meter))
        .child(part_rule())
        .child(label_line(ui.t("call.denoise_device")))
        .child(denoise_devices(ui, t, audio));
    // One line of state under the list. A chosen device that does not run has the reason
    // there, and its row says what runs in its place. Otherwise the line says what runs.
    match audio.denoise_fallback.as_ref() {
        Some(why) => boxed(column.child(warning_wrapped(
            t,
            ui.f("call.fallback", &[("reason", &ui.m(why))]),
        ))),
        // A device picked by name runs as its row says: the line would repeat the row. It
        // speaks for Automatic, which names no device, and while the app finds out.
        None if audio.denoise_backend.is_some()
            && audio.denoise_device != gacast_core::DenoiseDevice::Automatic =>
        {
            boxed(column)
        }
        None => boxed(column.child(backend)),
    }
}

/// The voice gate: how it decides, then what it hears with the level it opens at, the
/// level it opens at (manual only) and how long it stays open after the voice stops
/// (whenever it is on). What it hears shows while the meter runs (`meter`).
fn voice_gate(ui: &Ui, t: &Theme, gate: VoiceGate, meter: bool) -> AnyView {
    let modes = [
        (VoiceGateMode::Off, "call.gate_off"),
        (VoiceGateMode::Automatic, "call.gate_auto"),
        (VoiceGateMode::Manual, "call.gate_manual"),
    ];
    let list = modes
        .into_iter()
        .map(|(mode, id)| {
            let label = ui.t(id);
            let click_ui = ui.clone();
            Choice {
                swatch: None,
                split: false,
                name: ui.f("call.gate_choice", &[("choice", &label)]),
                label,
                detail: None,
                on: gate.mode == mode,
                pick: Box::new(move || {
                    click_ui.dispatch(Command::SetVoiceGate(VoiceGate { mode, ..gate }));
                }),
            }
        })
        .collect();
    let title = ui.t("call.gate");
    let mut column = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(label_line(title.clone()))
        .child(muted_wrapped(t, ui.t("call.gate_about")))
        .child(radio_list_keyed(
            ui,
            t,
            names::VOICE_GATE,
            &title,
            true,
            list,
        ));
    if gate.mode != VoiceGateMode::Off {
        column = column.child(if meter {
            gate_meter(ui, t)
        } else {
            muted_wrapped(t, ui.t("call.gate_meter_hint"))
        });
    }
    if gate.mode == VoiceGateMode::Manual {
        // A level below full scale, with the minus sign, not the hyphen.
        let db = |db: i16| {
            ui.f(
                "call.gate_db",
                &[("db", &ui.number(f32::from(db)).replace('-', "\u{2212}"))],
            )
        };
        let slider = gate_slider(
            ui,
            GateSlider {
                key: names::GATE_THRESHOLD,
                label: ui.t("call.gate_threshold"),
                value: f32::from(gate.threshold_db),
                range: (
                    f32::from(VoiceGate::MIN_THRESHOLD_DB),
                    f32::from(VoiceGate::MAX_THRESHOLD_DB),
                ),
                step: f32::from(VoiceGate::THRESHOLD_STEP_DB),
                // A level below full scale, with the minus sign, not the hyphen.
                shown: ui.f(
                    "call.gate_db",
                    &[(
                        "db",
                        &ui.number(f32::from(gate.threshold_db))
                            .replace('-', "\u{2212}"),
                    )],
                ),
            },
            move |v| VoiceGate {
                threshold_db: v.round() as i16,
                ..gate
            },
        );
        column = column.child(with_ends(
            t,
            slider,
            db(VoiceGate::MIN_THRESHOLD_DB),
            db(VoiceGate::MAX_THRESHOLD_DB),
        ));
    }
    if gate.mode != VoiceGateMode::Off {
        column = column.child(gate_slider(
            ui,
            GateSlider {
                key: names::GATE_RELEASE,
                label: ui.t("call.gate_release"),
                value: f32::from(gate.release_ms),
                range: (
                    f32::from(VoiceGate::MIN_RELEASE_MS),
                    f32::from(VoiceGate::MAX_RELEASE_MS),
                ),
                step: f32::from(VoiceGate::RELEASE_STEP_MS),
                shown: ui.f(
                    "call.gate_ms",
                    &[("ms", &ui.number(f32::from(gate.release_ms)))],
                ),
            },
            move |v| VoiceGate {
                release_ms: v.round() as u16,
                ..gate
            },
        ));
    }
    boxed(column)
}

/// The microphone test under the microphone's dropdown: the button that starts and stops
/// it, and while it runs (or a call is up) the meter: what the microphone picks up and what
/// the others hear after the processing.
fn mic_test(ui: &Ui, t: &Theme, key: &AudioKey) -> AnyView {
    let mut column = Column::new().gap(space::s()).align(Align::Stretch);
    if key.call_mic {
        if key.meter {
            column = column.child(muted_wrapped(t, ui.t("call.meter_in_call")));
        }
    } else {
        let on = key.mic_test;
        let toggle_ui = ui.clone();
        // While the test runs a green mark beside the button says the microphone is live,
        // so the state is more than the button's word.
        let live = on.then(|| {
            super::timeline::marker(
                MdIcon::outlined("mic", outlined::ICON_MIC),
                ui.t("call.testing"),
                t.positive,
            )
        });
        let mut test_row = Row::new().gap(space::m()).align(Align::Center);
        test_row = test_row.child(AnyViewRef::new(
            ui.kept_ref("call/mic_test"),
            crate::views::common::button(ui.t(if on {
                "call.stop_test"
            } else {
                "call.test_mic"
            }))
            // While the test runs its button is the one filled button of the card: the
            // running test reads from the button, not only from the small mark beside it.
            .appearance(if on {
                ButtonAppearance::Solid
            } else {
                ButtonAppearance::Outline
            })
            // With no microphone there is nothing to test. A test that runs can still
            // be stopped.
            .disabled(key.audio.inputs.is_empty() && !on)
            .on_click(move || toggle_ui.dispatch(Command::TestMicrophone(!on))),
        ));
        if let Some(live) = live {
            test_row = test_row.child(live);
        }
        column = column.child(test_row);
        if on {
            column = column.child(replay_line(ui, t));
        }
    }
    if let Some(error) = key.mic_test_error.as_ref() {
        column = column.child(error_line(t, &ui.why(error)));
    }
    if key.meter {
        // Each bar's name says what it shows: a line over them that said it again was read
        // as one more thing to do.
        let sig = &ui.inner.sig;
        let (input, output, open) = (sig.meter_input, sig.meter_output, sig.meter_open);
        // Green, the color of sound that gets through: in the accent the bars read as
        // progress bars. A grey bar read as an idle one, so only a shut gate turns the second
        // bar grey. A loud voice turns a bar amber and one that clips red: green all the way
        // said "good" for a voice that distorted.
        let (quiet, t) = (t.text_muted, *t);
        column = column
            .child(meter_row(
                &t,
                ui.t("call.meter_input"),
                MeterBar {
                    height: size::METER_HEIGHT,
                    level: input,
                    color: Box::new(move || crate::theme::meter_zone_ink(&t, input.get())),
                    mark: Some(clip_mark(&t)),
                },
            ))
            .child(meter_row(
                &t,
                ui.t("call.meter_output"),
                MeterBar {
                    height: size::METER_HEIGHT,
                    level: output,
                    // Silence goes out while the gate is shut: a fill left over from the
                    // fade turns grey with it.
                    color: Box::new(move || {
                        if open.get() {
                            crate::theme::meter_zone_ink(&t, output.get())
                        } else {
                            quiet
                        }
                    }),
                    mark: Some(clip_mark(&t)),
                },
            ))
            // What the red mark on the bars means: without a word it was a tick nobody could
            // read.
            .child(mark_legend(&t, t.attention, ui.t("call.clip_mark")));
    }
    boxed(Flex::new().grow(GROW).child(column))
}

/// What the microphone test's replay does: waits for the user to speak, records, or plays
/// the recording back.
fn replay_line(ui: &Ui, t: &Theme) -> AnyView {
    let replay = ui.inner.sig.meter_replay;
    let listening = ui.t("call.replay_listening");
    let recording = ui.t("call.replay_recording");
    let playing = ui.t("call.replay_playing");
    super::common::muted_dynamic_wrapped(t, schnellui::widgets::TextAlign::Start, move || {
        match replay.get() {
            Some(MicTestPhase::Recording) => recording.clone(),
            Some(MicTestPhase::Playing) => playing.clone(),
            // Also while the microphone still opens.
            Some(MicTestPhase::Listening) | None => listening.clone(),
        }
    })
}

/// What the voice gate hears, with a mark where it opens, and a line that says whether it
/// lets the voice through.
fn gate_meter(ui: &Ui, t: &Theme) -> AnyView {
    let sig = &ui.inner.sig;
    let (voice, open, mark) = (sig.meter_voice, sig.meter_open, sig.meter_mark);
    // Green, as the bars of the microphone test, full while the gate lets the voice through
    // and pale while it is shut: the accent, and a dark grey fill, made the meter look like
    // the sliders under it, which are the ones to drag.
    let accent = crate::theme::level_ink(t);
    let quiet = crate::theme::tint_edge(accent, t.surface);
    let (word_open, word_closed) = (ui.t("call.gate_open_word"), ui.t("call.gate_closed_word"));
    // Closed in the muted grey of the shut gate's fill, open in its green: the word and the
    // bar beside it change together.
    let (state_color, open_color) = (t.text_muted, t.positive);
    let label = ui.t("call.gate_meter");
    // A row like the sliders' under it: its name in their names' column, and the bar where
    // their tracks run, from the same start to the same end.
    let bar = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .child(
            Text::new(ui.t("call.gate_level"))
                .size(text::body())
                .min_width(size::FACT_NAME),
        )
        .child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .child(
                    Pad::insets(EdgeInsets {
                        left: size::SLIDER_TRACK_INSET,
                        right: size::SLIDER_TRACK_INSET,
                        ..EdgeInsets::default()
                    })
                    .child(with_name(
                        meter_bar(
                            t,
                            MeterBar {
                                height: crate::theme::gate_meter_h(),
                                level: voice,
                                color: Box::new(move || if open.get() { accent } else { quiet }),
                                // The accent, as the threshold slider's knob: the mark is
                                // where that slider sets the gate to open.
                                mark: Some((mark, t.accent)),
                            },
                        ),
                        label,
                    )),
                ),
        )
        // Whether the gate is open stands in the value column, where the sliders under it
        // show their values, so the three rows keep one grid.
        .child(value_cell(
            Text::dynamic(move || {
                if open.get() {
                    word_open.clone()
                } else {
                    word_closed.clone()
                }
            })
            .size(text::body())
            .role(schnellui::a11y::Role::Status)
            .reactive_attr(Attribute::Color, move || {
                if open.get() { open_color } else { state_color }
            }),
        ));
    // What the mark on the meter is, under the meter's start: a tick without a word read as
    // a slider's knob.
    let legend = Row::new()
        .gap(space::s())
        .child(Column::new().width(size::FACT_NAME))
        .child(
            Pad::insets(EdgeInsets {
                left: size::SLIDER_TRACK_INSET,
                ..EdgeInsets::default()
            })
            .child(mark_legend(t, t.accent, ui.t("call.gate_mark"))),
        );
    boxed(
        Column::new()
            .gap(space::xs())
            .align(Align::Stretch)
            .child(bar)
            .child(legend),
    )
}

/// A line that says what a meter's mark means: a tick in the mark's `ink` and the `words` in
/// a muted caption.
fn mark_legend(t: &Theme, ink: Color, words: String) -> AnyView {
    let muted = t.text_muted;
    boxed(
        Row::new()
            .gap(space::xs())
            .align(Align::Center)
            .child(
                Panel::new()
                    .width(size::METER_MARK)
                    .height(crate::theme::mark_swatch_h())
                    .padding(space::none())
                    .no_outline()
                    .radius(crate::theme::meter_mark_radius())
                    .surface(ink),
            )
            .child(
                Text::new(words)
                    .size(text::caption())
                    .reactive_attr(Attribute::Color, move || muted),
            ),
    )
}

/// The mark on a meter of the microphone test where the voice starts to clip, in the
/// attention red: with the fill's colors alone nobody could tell how loud was too loud
/// before the bar turned red.
fn clip_mark(t: &Theme) -> (Signal<Option<u8>>, Color) {
    (
        schnellui::signal::create_signal(Some(crate::theme::METER_CLIPS)),
        t.attention,
    )
}

/// One bar of the microphone meter.
struct MeterBar {
    /// How high the bar is.
    height: f32,
    /// How full it is, 0 to 100.
    level: Signal<u8>,
    /// The fill's color, read again whenever it changes.
    color: Box<dyn Fn() -> Color>,
    /// Where a mark stands on the bar, 0 to 100, if anywhere, and its ink.
    mark: Option<(Signal<Option<u8>>, Color)>,
}

/// A meter bar with its name over it. Only the fill and the mark move, so nothing is rebuilt
/// while the levels change.
fn meter_row(t: &Theme, label: String, bar: MeterBar) -> AnyView {
    let label_color = t.text_muted;
    // The name in the body size, as the voice gate's Level, with air under it before the bar.
    boxed(
        Column::new()
            .gap(space::s())
            .align(Align::Stretch)
            .child(
                Text::new(label.clone())
                    .size(text::body())
                    .reactive_attr(Attribute::Color, move || label_color),
            )
            .child(with_name(meter_bar(t, bar), label)),
    )
}

/// A track with a fill from the left as long as the level, and a thin mark on top.
fn meter_bar(t: &Theme, bar: MeterBar) -> AnyView {
    let MeterBar {
        height,
        level,
        color,
        mark,
    } = bar;
    let filled = move || f32::from(level.get());
    let rest = move || crate::theme::LEVEL_FULL - f32::from(level.get());
    let fill = Row::new()
        .align(Align::Stretch)
        .child(
            Flex::new().basis(space::none()).child(
                Panel::new()
                    .height(height)
                    .no_outline()
                    .radius(size::ROUND)
                    .surface(color())
                    .reactive_attr(Attribute::Color, color)
                    .reactive_attr(Attribute::Grow, filled),
            ),
        )
        .child(
            Flex::new()
                .basis(space::none())
                .child(Column::new().reactive_attr(Attribute::Grow, rest)),
        );
    // A bar with a mark stands out over and under the bar by a step, as a tick: inside the
    // bar a mark of three pixels was lost on a fill of its height.
    let reach = if mark.is_some() {
        space::xs()
    } else {
        space::none()
    };
    let bars = Stack::new()
        .height(height)
        .child(
            Panel::new()
                .height(height)
                .no_outline()
                .radius(size::ROUND)
                // The muted text thinned over the card, at 3 to 1: the separator's grey was
                // 1.5 to 1 on a white card, and an empty meter hardly showed where the bar
                // would run.
                .surface(crate::theme::tint_edge(t.text_muted, t.surface)),
        )
        .child(fill);
    let mut stack = Stack::new()
        .height(crate::theme::marked_meter(height, reach))
        .child(
            Pad::insets(EdgeInsets {
                top: reach,
                bottom: reach,
                ..EdgeInsets::default()
            })
            .child(bars),
        );
    if let Some((mark, ink)) = mark {
        let before = move || f32::from(mark.get().unwrap_or(0));
        let after = move || crate::theme::LEVEL_FULL - f32::from(mark.get().unwrap_or(0));
        stack = stack.child(
            Row::new()
                .align(Align::Stretch)
                // The grow starts where the mark stands: a mark that never moves, as the
                // clip mark, otherwise stood at the start.
                .child(
                    Flex::new()
                        .basis(space::none())
                        .grow(before())
                        .child(Column::new().reactive_attr(Attribute::Grow, before)),
                )
                .child(
                    Panel::new()
                        .width(size::METER_MARK)
                        .height(crate::theme::marked_meter(height, reach))
                        .no_outline()
                        .radius(crate::theme::meter_mark_radius())
                        .surface(ink)
                        .reactive_attr(Attribute::Color, move || {
                            if mark.get().is_some() {
                                ink
                            } else {
                                crate::theme::CLEAR
                            }
                        }),
                )
                .child(
                    Flex::new()
                        .basis(space::none())
                        .grow(after())
                        .child(Column::new().reactive_attr(Attribute::Grow, after)),
                ),
        );
    }
    boxed(stack)
}

/// One slider of Audio and calls: the voice gate's or a level.
struct GateSlider {
    /// Its accessible name in English, which also keeps it across rebuilds.
    key: &'static str,
    label: String,
    value: f32,
    range: (f32, f32),
    step: f32,
    /// The value in words: "−40 dB", "250 ms".
    shown: String,
}

/// A slider with its name before it and its value after it. Each move sends the gate that
/// `gate` makes of the new value. Core drops a move that changes nothing.
fn gate_slider(ui: &Ui, s: GateSlider, gate: impl Fn(f32) -> VoiceGate + 'static) -> AnyView {
    slider_row(ui, s, move |v| Command::SetVoiceGate(gate(v)))
}

/// The level slider of the microphone or the speakers, from 50 to 150 %, with the ends of
/// its range under the track: with 100 % in the middle and nothing at the ends, the range
/// was a guess.
fn level_slider(
    ui: &Ui,
    t: &Theme,
    key: &'static str,
    label: String,
    percent: u16,
    command: fn(u16) -> Command,
) -> AnyView {
    use gacast_core::AudioSettings;
    let row = slider_row(
        ui,
        GateSlider {
            key,
            label,
            value: f32::from(percent),
            range: (
                f32::from(AudioSettings::MIN_LEVEL),
                f32::from(AudioSettings::MAX_LEVEL),
            ),
            step: f32::from(AudioSettings::LEVEL_STEP),
            shown: ui.f(
                "call.level_percent",
                &[("percent", &ui.number(f32::from(percent)))],
            ),
        },
        move |v| command(v.round() as u16),
    );
    let end = |level: u16| {
        ui.f(
            "call.level_percent",
            &[("percent", &ui.number(f32::from(level)))],
        )
    };
    with_ends(
        t,
        row,
        end(AudioSettings::MIN_LEVEL),
        end(AudioSettings::MAX_LEVEL),
    )
}

/// The slider row `row` with the ends of its range, `least` and `most`, under its track:
/// from its start to its end, the names' column before it and the values' after it, as the
/// slider's row has them. Without them the range was a guess.
fn with_ends(t: &Theme, row: AnyView, least: String, most: String) -> AnyView {
    let end = |words: String| {
        let ink = t.text_muted;
        Text::new(words)
            .size(text::caption())
            .reactive_attr(Attribute::Color, move || ink)
    };
    let scale = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .child(Column::new().width(size::FACT_NAME))
        .child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .child(
                    Pad::insets(EdgeInsets {
                        left: size::SLIDER_TRACK_INSET,
                        right: size::SLIDER_TRACK_INSET,
                        ..EdgeInsets::default()
                    })
                    .child(
                        Row::new()
                            .align(Align::Center)
                            .child(end(least))
                            .child(Flex::new().grow(GROW).child(Column::new()))
                            .child(end(most)),
                    ),
                ),
        )
        .child(Column::new().width(size::TOKEN_VALUE));
    boxed(
        Column::new()
            .gap(space::none())
            .align(Align::Stretch)
            .child(row)
            .child(scale),
    )
}

/// A slider with its name before it and its value after it. Each move sends what `command`
/// makes of the new value.
fn slider_row(ui: &Ui, s: GateSlider, command: impl Fn(f32) -> Command + 'static) -> AnyView {
    let change_ui = ui.clone();
    let slider = Slider::new(s.value, s.range.0, s.range.1)
        .fill()
        .step(s.step)
        .name(s.label.clone())
        .on_change(move |v| change_ui.dispatch(command(v)));
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            // The names take one column, so both sliders start at the same place, and each
            // slider runs on to its value.
            .child(
                Text::new(s.label)
                    .size(text::body())
                    .min_width(size::FACT_NAME),
            )
            .child(
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .child(AnyViewRef::new(
                        ui.kept_ref(&format!("call/gate/{}", s.key)),
                        slider,
                    )),
            )
            .child(value_cell(Text::new(s.shown).size(text::body()))),
    )
}

/// The value column at the end of a slider's row, and of the voice gate's meter: as wide for
/// every row, its words at the column's right edge, so "100%", "−40 dB" and "Closed" end on
/// one line. Left-aligned, values of different lengths ended at different places.
fn value_cell(value: impl schnellui::widgets::View + 'static) -> AnyView {
    boxed(
        Column::new()
            .width(size::TOKEN_VALUE)
            .align(Align::End)
            .child(value),
    )
}

/// A GPU as the picker names it: its name and its kind.
fn gpu_text(ui: &Ui, device: &gacast_core::GpuDevice) -> String {
    ui.f(
        "call.gpu",
        &[("name", &device.name), ("kind", &gpu_kind(ui, device.kind))],
    )
}

/// The kind of a GPU in the user's language, as the radio's name says it.
fn gpu_kind(ui: &Ui, kind: gacast_core::GpuKind) -> String {
    use gacast_core::GpuKind;
    match kind {
        GpuKind::Integrated => ui.t("call.gpu_kind.integrated"),
        GpuKind::Dedicated => ui.t("call.gpu_kind.dedicated"),
        GpuKind::Virtual => ui.t("call.gpu_kind.virtual"),
        GpuKind::Other => ui.t("call.gpu_kind.unknown"),
    }
}

/// A detail after a device's name, in parentheses: every device row and dropdown writes its
/// detail this way, "(dedicated GPU)", "(not found)".
pub(super) fn device_detail(ui: &Ui, detail: &str) -> String {
    ui.f("call.detail", &[("detail", &detail)])
}

/// The detail after a GPU's name: what kind of GPU it is.
fn gpu_detail(ui: &Ui, kind: gacast_core::GpuKind) -> String {
    use gacast_core::GpuKind;
    device_detail(
        ui,
        &ui.t(match kind {
            GpuKind::Integrated => "call.gpu_detail.integrated",
            GpuKind::Dedicated => "call.gpu_detail.dedicated",
            GpuKind::Virtual => "call.gpu_detail.virtual",
            GpuKind::Other => "call.gpu_detail.unknown",
        }),
    )
}

/// Where the noise suppression runs: Automatic, the CPU, and one radio per GPU found. The
/// saved choice stays checked even while the CPU runs in its place.
fn denoise_devices(ui: &Ui, t: &Theme, audio: &gacast_core::AudioSettings) -> AnyView {
    use gacast_core::DenoiseDevice;
    // The label to show, the name of the radio, the detail, and what a pick saves.
    let mut choices: Vec<(String, Option<String>, DenoiseDevice)> = vec![
        (ui.t("call.auto"), None, DenoiseDevice::Automatic),
        (ui.t("call.cpu"), None, DenoiseDevice::Cpu),
    ];
    for g in &audio.denoise_devices {
        choices.push((
            g.name.clone(),
            Some(gpu_detail(ui, g.kind)),
            DenoiseDevice::Gpu(g.clone()),
        ));
    }
    // A saved GPU the probe did not list (unplugged, or no probe yet) still shows, as chosen.
    if let DenoiseDevice::Gpu(g) = &audio.denoise_device
        && !audio.denoise_devices.contains(g)
    {
        choices.push((
            g.name.clone(),
            Some(device_detail(ui, &ui.t("call.not_found"))),
            DenoiseDevice::Gpu(g.clone()),
        ));
    }
    // The chosen device that does not run says so in its own row, in place of its kind, and
    // names the CPU it falls back to. The CPU's row says nothing more: "(in use)" there as well
    // gave the list two marks for one fact. The reason stands under the list.
    let fell_back = audio.denoise_fallback.as_ref();
    let list = choices
        .into_iter()
        .map(|(label, detail, choice)| {
            let chosen = audio.denoise_device == choice;
            // The row says only that the device is not in use: the line under the list says
            // why, and the same reason in the row read twice.
            let detail = match (&choice, fell_back) {
                (DenoiseDevice::Gpu(_), Some(_)) if chosen => Some(ui.t("call.fallback_inline")),
                _ => detail,
            };
            let click_ui = ui.clone();
            let target = choice.clone();
            let name = match &choice {
                DenoiseDevice::Gpu(g) => {
                    ui.f("call.denoise_choice", &[("choice", &gpu_text(ui, g))])
                }
                _ => ui.f("call.denoise_choice", &[("choice", &label)]),
            };
            Choice {
                swatch: None,
                split: false,
                name,
                label,
                detail,
                on: chosen,
                pick: Box::new(move || {
                    click_ui.dispatch(Command::SetDenoiseDevice(target.clone()));
                }),
            }
        })
        .collect();
    radio_list_keyed(
        ui,
        t,
        names::DENOISE_DEVICE,
        &ui.t("call.denoise_device"),
        true,
        list,
    )
}

/// A device name short enough for a dropdown, which is as wide as its longest option. The
/// settings bar cuts an extension's name the same way.
pub(super) fn short(device: &str) -> String {
    if device.chars().count() <= size::DEVICE_NAME {
        return device.to_owned();
    }
    let mut cut: String = device.chars().take(size::DEVICE_NAME).collect();
    cut.push('…');
    cut
}

/// The devices of one kind as a dropdown named like its card. With no choice saved it reads
/// "System default". The list is open while `open` names this dropdown.
pub(super) fn devices(
    ui: &Ui,
    t: &Theme,
    list: &[String],
    chosen: Option<&str>,
    which: DevicePick,
    open: Option<DevicePick>,
) -> AnyView {
    if list.is_empty() {
        return muted(
            t,
            ui.t(match which {
                DevicePick::Input => "call.no_microphone",
                DevicePick::Output => "call.no_speakers",
                DevicePick::Camera => "video.none",
            }),
        );
    }
    let (key, title) = match which {
        DevicePick::Input => (names::MICROPHONE, ui.t("call.microphone")),
        DevicePick::Output => (names::SPEAKERS, ui.t("call.speakers")),
        DevicePick::Camera => (names::CAMERA, ui.t("call.camera")),
    };
    let is_open = open == Some(which);
    let toggle_ui = ui.clone();
    // A saved device that is gone still shows, so the trigger never names another one.
    let placeholder = match chosen {
        Some(device) if !list.iter().any(|d| d == device) => ui.f(
            "call.device_with_detail",
            &[
                ("device", &short(device)),
                ("detail", &device_detail(ui, &ui.t("call.not_found"))),
            ],
        ),
        _ => ui.t("call.system_default"),
    };
    let mut dropdown = Dropdown::new(title)
        .open(is_open)
        .text_size(text::body())
        .min_height(size::field())
        .min_width(crate::theme::settings_field())
        .placeholder(placeholder)
        .on_toggle(move || {
            toggle_ui.inner.device_open.set((!is_open).then_some(which));
        });
    for device in list {
        let (click_ui, pick) = (ui.clone(), device.clone());
        let on = chosen == Some(device.as_str());
        dropdown = dropdown.option(DropdownOption::new(short(device)).selected(on).on_select(
            move || {
                click_ui.inner.device_open.set(None);
                // A pick of the device in use changes nothing.
                if on {
                    return;
                }
                click_ui.dispatch(match which {
                    DevicePick::Input => Command::SelectAudioInput(pick.clone()),
                    DevicePick::Output => Command::SelectAudioOutput(pick.clone()),
                    DevicePick::Camera => Command::SelectCamera(pick.clone()),
                });
            },
        ));
    }
    // The kept reference leaves the keyboard on the trigger when the card is rebuilt.
    boxed(crate::ui::DropdownRef(dropdown, ui.kept_ref(key)))
}
