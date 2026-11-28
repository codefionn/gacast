//! The echo setup: its card on Audio and calls, and its own page under that tab. The page
//! runs the setup for the microphone and speakers in use, shows each step while it runs,
//! and shows the profile it made: what each speaker's echo looks like, how echo
//! cancellation is set up for it, and the check rounds. Below that it lists the profiles of
//! the account's other setups, each with a way to remove it.

use gacast_core::{
    Command, EchoChange, EchoProfile, EchoRound, EchoSetupRun, EchoSetupStep, Speaker, SpeakerEcho,
};
use schnellui::widgets::{
    Align, AnyView, Button, ButtonAppearance, Column, Flex, Panel, Row, Stack, Text, Theme,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{
    body_wrapped, boxed, error_line, muted, muted_wrapped, settings_card, success_line, themed,
    warning_wrapped, with_name, with_value,
};
use crate::theme::{GROW, SHRINK, size, space, text};
use crate::ui::{AnyViewRef, AudioKey, EchoKey, Ui};

/// Names the tests click and read.
pub mod names {
    /// The button on Audio and calls that opens the page.
    pub const OPEN: &str = "Open echo setup";
    /// The page's cards.
    pub const SETUP: &str = "Echo setup";
    pub const PROFILE: &str = "Echo profile";
    pub const START: &str = "Start echo setup";
    pub const CANCEL: &str = "Cancel echo setup";
    pub const REMOVE: &str = "Delete echo profile";
    pub const OTHERS: &str = "Other echo profiles";
    /// The button that shows and hides what the setup measured.
    pub const DETAILS: &str = "Echo profile details";

    /// The delete button of the profile for another microphone and speakers.
    pub fn remove_other(input: &str, output: &str) -> String {
        format!("Delete echo profile of {input} and {output}")
    }
}

/// What the card on Audio and calls says of the devices in use.
fn summary(ui: &Ui, key: &AudioKey) -> String {
    if key.echo_running {
        return ui.t("echo.summary_running");
    }
    match &key.echo_profile {
        None => ui.t("echo.summary_none"),
        Some(p) => match p.removed_db() {
            Some(db) => ui.f("echo.summary", &[("db", &db)]),
            None if p.heard() => ui.t("echo.summary_quiet"),
            None => ui.t("echo.summary_unheard"),
        },
    }
}

/// The card on Audio and calls: whether a profile is in use, and the way to the page.
pub(super) fn card(ui: &Ui, t: &Theme, key: &AudioKey) -> AnyView {
    let open_ui = ui.clone();
    settings_card(
        t,
        ui.t("echo.title"),
        ui.t("echo.about"),
        Column::new()
            .gap(space::s())
            .align(Align::Stretch)
            .child(muted_wrapped(t, summary(ui, key)))
            .child(
                Row::new().child(AnyViewRef::new(
                    ui.kept_ref(names::OPEN),
                    super::common::button(names::OPEN)
                        .display(ui.t("echo.open"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || open_ui.open_echo_setup()),
                )),
            ),
    )
}

/// The page under Audio and calls.
pub(crate) fn page(ui: &Ui, key: &EchoKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| {
        let mut column = Column::new()
            .gap(space::m())
            .align(Align::Stretch)
            .child(setup_card(&ui, t, &key));
        if let Some(profile) = &key.profile {
            column = column.child(profile_card(&ui, t, profile, key.running(), key.details));
        }
        if !key.others.is_empty() {
            column = column.child(others_card(&ui, t, &key.others, key.running()));
        }
        boxed(column)
    }))
}

fn step_words(ui: &Ui, step: Option<EchoSetupStep>) -> String {
    match step {
        None => ui.t("echo.step.start"),
        Some(EchoSetupStep::Quiet) => ui.t("echo.step.quiet"),
        Some(EchoSetupStep::Speaker(Speaker::Left)) => ui.t("echo.step.left"),
        Some(EchoSetupStep::Speaker(Speaker::Right)) => ui.t("echo.step.right"),
        Some(EchoSetupStep::Speaker(Speaker::Both)) => ui.t("echo.step.both"),
        Some(EchoSetupStep::Check(n)) => ui.f("echo.step.check", &[("n", &n)]),
    }
}

/// The steps a run of the setup has taken at `step`, and the most it takes: opening the
/// devices, the room's noise, the speakers, and up to three checks.
fn echo_progress(step: Option<EchoSetupStep>) -> (f32, f32) {
    // The steps before the checks, in their order. One sound on both speakers stands where
    // the right one does.
    let before = [
        None,
        Some(EchoSetupStep::Quiet),
        Some(EchoSetupStep::Speaker(Speaker::Left)),
        Some(EchoSetupStep::Speaker(Speaker::Right)),
    ];
    let last = before.len() - 1;
    let done = match step {
        Some(EchoSetupStep::Check(n)) => last + usize::from(n),
        Some(EchoSetupStep::Speaker(Speaker::Both)) => last,
        step => before.iter().position(|s| *s == step).unwrap_or_default(),
    };
    let most = last + usize::from(crate::theme::ECHO_CHECKS) + 1;
    (done as f32, most as f32)
}

/// How far a run is, `done` steps of `most`, as a thin bar as wide as the card's text: at a
/// width of its own it ended in the middle of the card, under nothing.
fn progress_track(ui: &Ui, t: &Theme, done: f32, most: f32) -> AnyView {
    let height = crate::theme::echo_progress_h();
    let track = Stack::new()
        .height(height)
        .child(
            Panel::new()
                .height(height)
                .no_outline()
                .radius(size::ROUND)
                .surface(t.separator),
        )
        .child(
            Row::new()
                .align(Align::Stretch)
                .child(
                    Flex::new().grow(done).basis(space::none()).child(
                        Panel::new()
                            .height(height)
                            .no_outline()
                            .radius(size::ROUND)
                            .surface(t.accent),
                    ),
                )
                .child(
                    Flex::new()
                        .grow(most - done)
                        .basis(space::none())
                        .child(Column::new()),
                ),
        );
    let percent = (done / most * crate::theme::LEVEL_FULL).round();
    boxed(super::common::with_role(
        with_value(
            with_name(track, ui.t("echo.progress")),
            ui.f("call.level_percent", &[("percent", &percent)]),
        ),
        schnellui::a11y::Role::ProgressIndicator,
    ))
}

fn setup_card(ui: &Ui, t: &Theme, key: &EchoKey) -> AnyView {
    let mut body = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(body_wrapped(ui.t("echo.page_before")));
    match &key.devices {
        Some((input, output)) => {
            body = body
                .child(muted(t, ui.f("echo.microphone", &[("name", input)])))
                .child(muted(t, ui.f("echo.speakers", &[("name", output)])));
        }
        None => body = body.child(muted_wrapped(t, ui.t("echo.no_devices"))),
    }
    if key.call {
        body = body.child(muted_wrapped(t, ui.t("echo.in_call")));
    }
    let mut row = Row::new().gap(space::m()).align(Align::Center);
    match &key.run {
        EchoSetupRun::Running { step, .. } => {
            let words = step_words(ui, *step);
            let cancel_ui = ui.clone();
            row = row
                .child(AnyViewRef::new(
                    ui.kept_ref(names::CANCEL),
                    super::common::button(names::CANCEL)
                        .display(ui.t("echo.cancel"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || cancel_ui.dispatch(Command::CancelEchoSetup)),
                ))
                .child(
                    Text::new(words)
                        .size(text::body())
                        .role(schnellui::a11y::Role::Status),
                );
            // How far the run is: the steps it took of the most it can take. A check that
            // meets its target ends the run early, and the bar ends with it. The bar is the
            // run's one sign of work: with a spinner beside the step and another in the
            // profile's card, one run looked like three.
            let (done, most) = echo_progress(*step);
            body = body.child(row).child(progress_track(ui, t, done, most));
            return settings_card(t, ui.t("echo.run"), ui.t("echo.page_about"), body);
        }
        _ => {
            let start_ui = ui.clone();
            let again = key.profile.is_some();
            row = row.child(AnyViewRef::new(
                ui.kept_ref(names::START),
                super::common::button(names::START)
                    .display(ui.t(if again {
                        "echo.start_again"
                    } else {
                        "echo.start"
                    }))
                    .disabled(key.devices.is_none() || key.call)
                    .on_click(move || start_ui.dispatch(Command::StartEchoSetup)),
            ));
        }
    }
    body = body.child(row);
    if let EchoSetupRun::Failed { input, output, why } = &key.run
        && key
            .devices
            .as_ref()
            .is_some_and(|(i, o)| i == input && o == output)
    {
        body = body.child(error_line(t, &ui.why(why)));
    }
    settings_card(t, ui.t("echo.run"), ui.t("echo.page_about"), body)
}

fn speaker_name(ui: &Ui, speaker: Speaker) -> String {
    ui.t(match speaker {
        Speaker::Left => "echo.speaker.left",
        Speaker::Right => "echo.speaker.right",
        Speaker::Both => "echo.speaker.both",
    })
}

/// One group of what the setup measured: its name in bold over its lines in the muted ink.
/// Every group has a name, so the readings stand apart and none reads as part of the one
/// before it.
fn group(heading: String, lines: Vec<AnyView>) -> AnyView {
    let mut column = Column::new()
        .gap(space::xs())
        .align(Align::Stretch)
        .child(Text::new(heading).size(text::body()).bold());
    for line in lines {
        column = column.child(line);
    }
    boxed(column)
}

/// A level in decibels with the minus sign, not the hyphen, as the voice gate's slider
/// shows it.
fn level(db: impl std::fmt::Display) -> String {
    db.to_string().replace('-', "\u{2212}")
}

/// How distorted an echo is, in words with its number: "-31 dB" alone said nothing to most
/// people. The steps are where the setup's plan turns the suppression up.
fn distortion(ui: &Ui, db: i16) -> String {
    let key = if db >= crate::theme::ECHO_DISTORTION_STRONG {
        "echo.distortion.strong"
    } else if db >= crate::theme::ECHO_DISTORTION_SOME {
        "echo.distortion.some"
    } else {
        "echo.distortion.little"
    };
    ui.f(key, &[("db", &level(db))])
}

/// How noisy the room is, in words with its number.
fn room_noise(ui: &Ui, dbfs: i16) -> String {
    let key = if dbfs < crate::theme::ROOM_QUIET_DBFS {
        "echo.noise.quiet"
    } else if dbfs < crate::theme::ROOM_NOISY_DBFS {
        "echo.noise.some"
    } else {
        "echo.noise.loud"
    };
    ui.f(key, &[("db", &level(dbfs))])
}

fn speaker_line(ui: &Ui, t: &Theme, s: &SpeakerEcho) -> AnyView {
    let words = if s.heard {
        ui.f(
            "echo.heard",
            &[
                ("delay", &s.delay_ms),
                ("level", &level(s.level_db)),
                ("tail", &s.tail_ms),
                ("distortion", &distortion(ui, s.distortion_db)),
            ],
        )
    } else {
        ui.t("echo.not_heard")
    };
    group(speaker_name(ui, s.speaker), vec![muted_wrapped(t, words)])
}

fn round_line(ui: &Ui, n: usize, r: &EchoRound) -> String {
    let n = n + 1;
    if r.below_noise {
        return ui.f("echo.round_quiet", &[("n", &n)]);
    }
    match (r.good, r.change, r.expected_db) {
        (true, _, _) => ui.f("echo.round_good", &[("n", &n), ("db", &r.removed_db)]),
        (false, Some(change), Some(expected)) => {
            let change = ui.t(match change {
                EchoChange::Delay => "echo.change.delay",
                EchoChange::Longer => "echo.change.longer",
                EchoChange::Stronger => "echo.change.stronger",
            });
            ui.f(
                "echo.round_change",
                &[
                    ("n", &n),
                    ("db", &r.removed_db),
                    ("change", &change),
                    ("expected", &expected),
                ],
            )
        }
        _ => ui.f("echo.round_kept", &[("n", &n), ("db", &r.removed_db)]),
    }
}

/// A bin at the end of a header line that takes something away, in the muted ink and red
/// while the pointer is on it, as the bins beside a poll's answers. `tip` names what it
/// removes. An outlined red Remove on every row of a list made the removals the loudest marks
/// of the page; the bin is found where it is looked for and stays quiet elsewhere. Off
/// (`on` false), it is pale and its tooltip says why.
pub(super) fn remove_button(
    t: &Theme,
    tip: String,
    on: bool,
    button: Button,
    armed: schnellui::signal::Signal<bool>,
) -> AnyView {
    use schnellui::widgets::View as _;
    let hot = schnellui::signal::create_signal(false);
    let (rest, danger) = if on {
        (t.text_muted, t.attention)
    } else {
        let pale = crate::theme::pale_ink(t);
        (pale, pale)
    };
    boxed(
        schnellui::widgets::HoverWithin::new(
            Stack::new()
                .size(size::ACTION, size::ACTION)
                .child(
                    schnellui::widgets::Pad::all(size::action_inset()).child(
                        MdIcon::outlined("delete", outlined::ICON_DELETE)
                            .size(size::glyph())
                            .color(rest)
                            .reactive_attr(schnellui::widgets::Attribute::Color, move || {
                                // Armed, the bin stays red until the second click, as an
                                // armed Remove of an extension does.
                                if hot.get() || armed.get() {
                                    danger
                                } else {
                                    rest
                                }
                            }),
                    ),
                )
                .child(
                    button
                        .icon_only()
                        .tooltip(tip)
                        .appearance(ButtonAppearance::Ghost)
                        .width(size::ACTION)
                        .height(size::ACTION)
                        .disabled(!on),
                ),
        )
        .on_change(move |inside| hot.set(inside)),
    )
}

/// A bin that removes on its second click, as Remove of the storage passphrase asks again:
/// the first click arms it and says beside it, in red, that a second click removes. A profile
/// took a twenty-second run to measure, and one slip of the pointer threw it away.
fn confirm_bin(
    ui: &Ui,
    t: &Theme,
    tip: String,
    on: bool,
    name: String,
    remove: impl Fn() + 'static,
) -> AnyView {
    use schnellui::widgets::View as _;
    let armed = schnellui::signal::create_signal(false);
    let (ink, again) = (t.attention, ui.t("echo.remove_again"));
    let button = super::common::button(name).on_click(move || {
        if armed.get() {
            armed.set(false);
            remove();
        } else {
            armed.set(true);
        }
    });
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(
                schnellui::widgets::Text::dynamic(move || {
                    if armed.get() {
                        again.clone()
                    } else {
                        String::new()
                    }
                })
                .size(text::caption())
                .role(schnellui::a11y::Role::Status)
                .reactive_attr(schnellui::widgets::Attribute::Color, move || ink),
            )
            .child(remove_button(t, tip, on, button, armed)),
    )
}

/// The verdict on a profile in one line, with a green check when echo cancellation does its
/// job and the amber triangle when some echo may remain. The numbers behind it are under
/// Details.
fn verdict(ui: &Ui, t: &Theme, p: &EchoProfile) -> AnyView {
    match p.removed_db() {
        Some(db) if p.rounds.iter().any(|r| r.good) => {
            success_line(t, ui.f("echo.verdict.good", &[("db", &db)]))
        }
        Some(db) => warning_wrapped(t, ui.f("echo.verdict.short", &[("db", &db)])),
        None if p.heard() => success_line(t, ui.t("echo.verdict.quiet")),
        None => success_line(t, ui.t("echo.verdict.unheard")),
    }
}

/// The row that shows and hides the details under it: the arrow says which.
fn details_toggle(ui: &Ui, t: &Theme, open: bool) -> AnyView {
    let toggle_ui = ui.clone();
    boxed(
        Row::new()
            .gap(space::xs())
            .align(Align::Center)
            .child(
                if open {
                    MdIcon::outlined("expand_more", outlined::ICON_EXPAND_MORE)
                } else {
                    MdIcon::outlined("chevron_right", outlined::ICON_CHEVRON_RIGHT)
                }
                .size(size::glyph())
                // A link's color, as the words: in the text color the toggle read as one
                // more line of the profile.
                .color(t.accent),
            )
            .child(AnyViewRef::new(
                ui.kept_ref(names::DETAILS),
                super::common::link_action(super::common::button(names::DETAILS).display(ui.t(
                    if open {
                        "echo.details_hide"
                    } else {
                        "echo.details_show"
                    },
                )))
                // The arrow belongs to these words, so little room lies between them.
                .side_pad(space::xs())
                .on_click(move || toggle_ui.toggle_echo_details()),
            )),
    )
}

/// What the setup measured, in named groups: each speaker's echo, the room's noise, how echo
/// cancellation is set up, and the check rounds. One line under them says how to read the
/// decibels.
fn measured(ui: &Ui, t: &Theme, p: &EchoProfile) -> AnyView {
    let mut body = Column::new().gap(space::m()).align(Align::Stretch);
    for s in &p.speakers {
        body = body.child(speaker_line(ui, t, s));
    }
    body = body.child(group(
        ui.t("echo.group.room"),
        vec![muted(t, room_noise(ui, p.noise_dbfs))],
    ));
    if p.heard() {
        let tuning = &p.tuning;
        body = body.child(group(
            ui.t("echo.group.tuning"),
            vec![
                muted_wrapped(
                    t,
                    match tuning.delay_ms {
                        Some(delay) => ui.f(
                            "echo.tuning",
                            &[("delay", &delay), ("length", &tuning.length_ms)],
                        ),
                        None => ui.f("echo.tuning_auto", &[("length", &tuning.length_ms)]),
                    },
                ),
                muted_wrapped(
                    t,
                    ui.t(match tuning.suppression {
                        ..0 => "echo.suppression.light",
                        0 => "echo.suppression.normal",
                        1 => "echo.suppression.strong",
                        _ => "echo.suppression.strongest",
                    }),
                ),
            ],
        ));
        let rounds = p
            .rounds
            .iter()
            .enumerate()
            .map(|(n, r)| muted_wrapped(t, round_line(ui, n, r)))
            .collect::<Vec<_>>();
        if !rounds.is_empty() {
            body = body.child(group(ui.t("echo.group.checks"), rounds));
        }
    } else {
        body = body.child(group(
            ui.t("echo.group.checks"),
            vec![muted_wrapped(t, ui.t("echo.no_rounds"))],
        ));
    }
    boxed(body.child(muted_wrapped(t, ui.t("echo.db_note"))))
}

/// The profile of the devices in use: a verdict with Remove at its end, and what the setup
/// measured behind Details. While a run measures again, the old numbers make way for a
/// spinner: under "Check 2" they read as the running check's result.
fn profile_card(ui: &Ui, t: &Theme, p: &EchoProfile, running: bool, open: bool) -> AnyView {
    let about = ui.t("echo.profile_about");
    if running {
        return settings_card(
            t,
            ui.t("echo.profile"),
            about,
            muted_wrapped(t, ui.t("echo.profile_running")),
        );
    }
    let remove_ui = ui.clone();
    let (input, output) = (p.input.clone(), p.output.clone());
    let head = Row::new()
        .gap(space::m())
        .align(Align::Center)
        .child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(verdict(ui, t, p)),
        )
        .child(AnyViewRef::new(
            ui.kept_ref(names::REMOVE),
            confirm_bin(
                ui,
                t,
                ui.t("echo.remove"),
                true,
                names::REMOVE.to_owned(),
                move || {
                    remove_ui.dispatch(Command::RemoveEchoProfile {
                        input: input.clone(),
                        output: output.clone(),
                    });
                },
            ),
        ));
    let mut body = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(head)
        .child(details_toggle(ui, t, open));
    if open {
        body = body.child(measured(ui, t, p));
    }
    settings_card(t, ui.t("echo.profile"), about, body)
}

/// The devices of a profile in one line: one name when the microphone and the speakers are
/// one device, as a headset is, with what it is used for: the name alone stood beside
/// "Microphone and Speakers" pairs as if it were half of one.
fn pair(ui: &Ui, p: &EchoProfile) -> String {
    if p.input == p.output {
        ui.f("echo.one_device", &[("device", &p.input)])
    } else {
        ui.f("echo.pair", &[("input", &p.input), ("output", &p.output)])
    }
}

/// What a profile of another setup does, in one line with its mark: green when there is
/// nothing left to worry about, amber when some echo may remain.
fn other_summary(ui: &Ui, t: &Theme, p: &EchoProfile) -> AnyView {
    match p.removed_db() {
        Some(db) if p.rounds.iter().any(|r| r.good) => {
            success_line(t, ui.f("echo.other_removes", &[("db", &db)]))
        }
        Some(db) => warning_wrapped(t, ui.f("echo.other_removes", &[("db", &db)])),
        None if p.heard() => success_line(t, ui.t("echo.other_quiet")),
        None => success_line(t, ui.t("echo.other_unheard")),
    }
}

/// The profiles of the other microphones and speakers the setup ran on. Each applies again
/// when its devices are in use. While a run measures, none can be removed: the run saves
/// the profiles when it ends.
fn others_card(ui: &Ui, t: &Theme, others: &[EchoProfile], running: bool) -> AnyView {
    let mut body = Column::new().gap(space::m()).align(Align::Stretch);
    for p in others {
        let name = names::remove_other(&p.input, &p.output);
        let remove_ui = ui.clone();
        let (input, output) = (p.input.clone(), p.output.clone());
        // The devices head the profile with Remove at the end of their line, and the verdict
        // under them.
        let head = Row::new()
            .gap(space::m())
            .align(Align::Center)
            .child(
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(Text::new(pair(ui, p)).size(text::body()).bold().ellipsis()),
            )
            .child(AnyViewRef::new(
                ui.kept_ref(&name),
                // A greyed bin says why under the pointer.
                confirm_bin(
                    ui,
                    t,
                    ui.t(if running {
                        "echo.remove_wait"
                    } else {
                        "echo.remove"
                    }),
                    !running,
                    name.clone(),
                    move || {
                        remove_ui.dispatch(Command::RemoveEchoProfile {
                            input: input.clone(),
                            output: output.clone(),
                        });
                    },
                ),
            ));
        body = body.child(boxed(
            Column::new()
                .gap(space::none())
                .align(Align::Stretch)
                .child(head)
                .child(other_summary(ui, t, p)),
        ));
    }
    settings_card(t, ui.t("echo.others"), ui.t("echo.others_about"), body)
}
