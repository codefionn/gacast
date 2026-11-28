//! The sign-in screens: the server, the methods it offers, and the waiting
//! screens of the browser and device flows.

use gacast_core::Message;
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, Button, ButtonAppearance, Column, Flex, Form, Justify,
    LoadingSpinner, Pad, Panel, Row, Stack, Text, TextInput, Theme, View, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{
    boxed, error_line, heading, muted, muted_dynamic, muted_wrapped, qr_image_ui, status_line,
    with_label,
};
use super::video;
use crate::format::host;
use crate::theme::{GROW, form_body, size, space, text};
use crate::ui::{AnyViewRef, ScanKey, Ui};
use gacast_core::{
    Command, LoginMethod, Need, QrPhase, QrPurpose, Signup, SignupInput, SignupStage, SignupStep,
};
use schnellui::widgets::Checkbox;

/// Names the e2e tests click and type into.
pub mod names {
    pub const HOMESERVER: &str = "Homeserver";
    pub const USERNAME: &str = "Username";
    pub const PASSWORD: &str = "Password";
    pub const SIGN_IN: &str = "Sign in";
    pub const CREATE_ACCOUNT: &str = "Create account";
    pub const CONTINUE: &str = "Continue";
    pub const CHANGE_SERVER: &str = "Change server";
    pub const DEVICE_GRANT: &str = "Sign in with another device";
    pub const OPEN_AGAIN: &str = "Open again";
    pub const CANCEL: &str = "Cancel";
    pub const LINK: &str = "Sign-in link";
    pub const CHECKING: &str = "Checking server\u{2026}";
    pub const SIGN_IN_CODE: &str = "Sign-in code";
    pub const CONTACTING: &str = "Contacting the homeserver\u{2026}";
    pub const BROWSER_TITLE: &str = "Finish sign-in in your browser";
    pub const DEVICE_TITLE: &str = "Sign in with another device";
    pub const QR: &str = "Sign in with QR code";
    pub const QR_TITLE: &str = "Sign in with QR code";
    /// The accessible name of the QR image.
    pub const QR_CODE: &str = crate::views::common::QR_NAME;
    pub const SCAN_HINT: &str = "Scan this with a signed-in Matrix app.";
    pub const CHECK_CODE: &str = "Check code";
    /// The link under the QR code that starts the camera to scan the other device's code.
    pub const SCAN_INSTEAD: &str = "Scan the other device's code instead";
    pub const BACK: &str = "Back";
    /// The registration form's title and its submit button, as on the methods screen.
    pub const SIGNUP_TITLE: &str = "Create account";
    pub const CONFIRM_PASSWORD: &str = "Confirm password";
    pub const INVITE_CODE: &str = "Invite code";
    pub const EMAIL: &str = "Email address";
    pub const ACCEPT_TERMS: &str = "I accept these terms";
    pub const EMAIL_TITLE: &str = "Check your email";
    pub const SIGNUP_BROWSER_TITLE: &str = "Finish in your browser";
    pub const CREATING: &str = "Creating your account…";

    /// The OAuth button. The line under it names the server whose page opens.
    pub const CONTINUE_BROWSER: &str = "Continue in browser";

    /// An SSO provider's button: "Continue with <provider>".
    pub fn continue_with(who: &str) -> String {
        format!("Continue with {who}")
    }
}

/// Where a sign-in page sits: alone in the window, or as a step of the setup wizard.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Window,
    Step,
}

impl Place {
    /// `body` in a card centered in the whole window, or, as a step of the wizard, on the
    /// page at the step's left edge, under the line that says what the step does. A card
    /// around it was either as narrow as the form, with the wizard's buttons standing out past
    /// it, or as wide as the column, with the form floating in its middle or a blank half
    /// beside it. Without a frame the form lines up with the head, the line and the buttons.
    pub(super) fn wrap(self, t: &Theme, body: impl View) -> AnyView {
        match self {
            Place::Window => screen(t, body),
            // In the same card as the wizard's other steps, so the layout does not shift
            // between steps; the form stands at its left edge.
            Place::Step => boxed(
                Panel::new()
                    .padding(space::l())
                    .radius(size::CARD_RADIUS)
                    .surface(t.surface)
                    .child(Column::new().align(Align::Start).child(body)),
            ),
        }
    }

    /// [`Place::wrap`] for the registration form, which is taller than every sign-in card:
    /// in the window its place is as tall as it is.
    pub(super) fn wrap_tall(self, t: &Theme, body: impl View) -> AnyView {
        match self {
            Place::Window => screen_in(
                t,
                (crate::theme::signup_slot(), crate::theme::signup_slot()),
                body,
            ),
            Place::Step => self.wrap(t, body),
        }
    }
}

/// The kept reference of the homeserver field: the page asks for nothing else, so it takes
/// the keyboard when it shows.
pub(crate) const FOCUS_SERVER: &str = "login/server";

/// The kept reference of the check code field: the step asks for nothing else, so it takes
/// the keyboard when it shows.
pub(crate) const FOCUS_CHECK_CODE: &str = "login/check_code";

/// The kept reference of the username field: the password form takes the keyboard there when
/// it shows, so typing works at once.
pub(crate) const FOCUS_USERNAME: &str = "login/username";

/// The kept reference of the password field: a sign-in that failed hands it the keyboard.
pub(crate) const FOCUS_PASSWORD: &str = "login/password";

/// The app's mark: a chat glyph on a rounded square in the accent color. It stands over the
/// title of the sign-in card, the lock screen and the setup wizard. Only drawn: the title
/// beside or under it names the app.
pub(super) fn app_mark(t: &Theme) -> AnyView {
    let (fill, ink) = crate::theme::strong_fill(t.accent);
    boxed(
        Stack::new()
            .size(size::ACTION, size::ACTION)
            .child(
                Panel::new()
                    .width(size::ACTION)
                    .height(size::ACTION)
                    .radius(size::CARD_RADIUS)
                    .no_outline()
                    .surface(fill),
            )
            .child(
                Pad::all(size::action_inset()).child(
                    MdIcon::outlined("forum", outlined::ICON_FORUM)
                        .size(size::glyph())
                        .color(ink),
                ),
            ),
    )
}

/// A field of a sign-in or an unlock form with its label as a caption over it. The label
/// reads the same whether the field is empty, filled or has the keyboard. The field carries
/// the label as its accessible name itself.
pub(super) fn captioned(label: String, field: impl View) -> AnyView {
    boxed(
        Column::new()
            .gap(space::xs())
            .align(Align::Start)
            .child(Text::new(label).size(text::caption()).bold())
            .child(field),
    )
}

/// A one-line text field of such a form that shows `hint` while it is empty: an example of
/// what goes in. `label` is its accessible name: the caption over it shows it.
fn hinted_field(
    label: String,
    hint: Option<String>,
    width: f32,
    value: &str,
    on_input: impl FnMut(&str) + 'static,
) -> AnyView {
    boxed(with_label(
        hinted_input(hint, width, value, on_input),
        label,
    ))
}

/// The input of a [`hinted_field`], for a caller that adds to it.
fn hinted_input(
    hint: Option<String>,
    width: f32,
    value: &str,
    on_input: impl FnMut(&str) + 'static,
) -> TextInput {
    let mut field = TextInput::new(value)
        .width(width)
        .text_size(text::body())
        .height(size::field())
        .on_input(on_input);
    if let Some(hint) = hint {
        field = field.hint(hint);
    }
    field
}

/// A card with `body` in the middle of the window, across and down. Each step of the sign-in
/// is centred as it is: hung from the top of a place as tall as the tallest step, a long card
/// (the providers, an error) left a strip of 17 pixels under it and ten times that over it.
/// A step keeps its height while it checks and when it fails (`progress_line`), so its
/// buttons do not move then.
pub(super) fn screen(t: &Theme, body: impl View) -> AnyView {
    screen_in(t, (size::auth_slot(), size::auth_typical()), body)
}

/// A card with `body`, centred across the window and hung from the top of a place `slot.0`
/// high. The place is as tall as the flow's tall cards, so the logo and title stay put between
/// steps of different length. Its top is where a card `slot.1` high stands in the middle of
/// the window: the first step's card is centred, and a taller one grows down from there. Hung
/// from the top of a centred place, the short first card sat high in a tall window and at the
/// top of a short one with most of the window empty below it. In a window too short for the
/// place, the room over the card and the place's empty foot give way alike, so the card stays
/// in the middle until the window is not much taller than it. The place never gives way past
/// the card itself, so a tall card moves up instead of running off the window's foot.
pub(super) fn screen_in(t: &Theme, slot: (f32, f32), body: impl View) -> AnyView {
    let (slot, typical) = slot;
    let room = || {
        Flex::new()
            .grow(GROW)
            .basis(space::none())
            .min_height(crate::theme::auth_edge())
    };
    let over = (slot - typical).max(space::none());
    // Both give up the same pixels of a window too short: the toolkit takes from each in
    // step with its shrink times its size.
    let over_shrink = if over > space::none() {
        crate::theme::SHRINK * slot / over
    } else {
        crate::theme::SHRINK
    };
    boxed(
        Column::new()
            .fill()
            .align(Align::Center)
            .child(room())
            .child(
                Flex::new()
                    .basis(over)
                    .shrink(over_shrink)
                    .min_height(space::none())
                    .child(Column::new()),
            )
            .child(
                Flex::new()
                    .basis(slot)
                    .shrink(crate::theme::SHRINK)
                    // No least height of its own: the place gives way down to the card's
                    // height and no further, so a short window takes the rest from the room
                    // over the card. With none at all, a card with an error ran past the
                    // window's bottom edge at 700 pixels.
                    .child(Column::new().align(Align::Center).child(gate_card(t, body))),
            )
            .child(room()),
    )
}

/// The card of a gate screen: raised off the page with the corner and the shadow of a dialog,
/// as the storage passphrase prompt is, which is a dialog. The sign-in, lock and passphrase
/// cards are one flow, and a flat card beside a raised one read as two styles.
fn gate_card(t: &Theme, body: impl View) -> AnyView {
    boxed(
        Panel::new()
            .width(size::form())
            .padding(space::l())
            .radius(crate::theme::gate_radius(t))
            .surface(t.surface)
            .shadow()
            .child(body),
    )
}

/// A line that says something is under way: a spinner and the words.
pub(super) fn progress_line(ui: &Ui, t: &Theme, content: &str) -> AnyView {
    boxed(
        // Built as an error line is, mark dropped onto the words' first line, so the card
        // keeps its height and Sign in its place between checking and an error.
        // The spinner stands a small gap off its words, as every spinner line in the app.
        Row::new()
            .gap(space::s())
            .align(Align::Start)
            .min_height(size::status_line())
            .width(form_body())
            .child(
                Pad::insets(EdgeInsets {
                    top: size::error_mark_drop(),
                    ..EdgeInsets::default()
                })
                .child(
                    LoadingSpinner::new()
                        .size(size::glyph_small())
                        .name(ui.t("login.busy")),
                ),
            )
            .child(
                Flex::new()
                    .grow(GROW)
                    .basis(space::none())
                    .child(status_line(t, content)),
            ),
    )
}

/// The word "or" between two rules: it parts the buttons of other ways in from the password
/// form.
fn or_divider(ui: &Ui, t: &Theme) -> AnyView {
    // In the outline's grey, as a field's edge: the separator's pale line nearly vanished on
    // the white card and left "or" floating.
    let edge = t.outline;
    let rule = move || {
        Flex::new().grow(GROW).basis(space::none()).child(
            Panel::new()
                .height(size::HAIRLINE)
                .no_outline()
                .radius(space::none())
                .surface(edge),
        )
    };
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .width(form_body())
            .child(rule())
            .child(muted(t, ui.t("login.or")))
            .child(rule()),
    )
}

/// A web address after a link icon, and `copy` at the end of the line. A long address wraps
/// under itself.
/// It takes the width of its column, so a long address in a wide settings card stays on one
/// or two lines. The copy button stands at the column's edge.
pub(super) fn address_line(t: &Theme, address: &str, copy: AnyView) -> AnyView {
    // In the text color: the address is not a link, and its one control is the copy button
    // at the end of the line.
    let link = t.text;
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(
                // The size the link icon has before the browser sign-in's link field.
                MdIcon::outlined("link", outlined::ICON_LINK)
                    .size(size::glyph())
                    .color(t.text_muted),
            )
            .child(
                // The address takes the room the copy button leaves and wraps in it, so the
                // button stands at the column's edge on every screen.
                Flex::new().grow(GROW).basis(space::none()).child(
                    Text::new(address.to_owned())
                        .size(text::body())
                        .wrap(WrapMode::Anywhere)
                        .reactive_attr(Attribute::Color, move || link),
                ),
            )
            .child(copy),
    )
}

/// `address` with the middle cut out when it is long, so the start (the host) and the end
/// (the path's last part) both show. The whole address is the text's value and what the copy
/// button copies.
fn middle_cut(address: &str) -> String {
    let chars: Vec<char> = address.chars().collect();
    if chars.len() <= crate::theme::LINK_SHOWN {
        return address.to_owned();
    }
    let start: String = chars[..crate::theme::LINK_HEAD].iter().collect();
    let end: String = chars[chars.len() - crate::theme::LINK_TAIL..]
        .iter()
        .collect();
    format!("{start}\u{2026}{end}")
}

/// An [`address_line`] on one line: an address too long for it ends in an ellipsis. For a
/// screen where the address is only there to be copied, as the browser sign-in's.
pub(super) fn address_line_one(t: &Theme, address: &str, copy: AnyView) -> AnyView {
    let link = t.text;
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(
                MdIcon::outlined("link", outlined::ICON_LINK)
                    .size(size::glyph())
                    .color(t.text_muted),
            )
            .child(
                Flex::new()
                    .grow(GROW)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(super::common::with_value(
                        Text::new(middle_cut(address))
                            .size(text::body())
                            .ellipsis()
                            .reactive_attr(Attribute::Color, move || link),
                        address.to_owned(),
                    )),
            )
            .child(copy),
    )
}

/// Which copy button of a screen was used last, so "Copied." shows by the thing it copied.
pub(super) type CopySlot = std::rc::Rc<std::cell::Cell<usize>>;

/// The slot of a screen's copy buttons.
pub(super) fn copy_slot() -> CopySlot {
    CopySlot::default()
}

/// A square button with the copy glyph that puts `content` on the clipboard. It stands at the
/// end of the line it copies. `label` is a catalog id: the button's accessible name and its
/// tooltip. `index` tells the screen's copy buttons apart.
pub(super) fn copy_icon(
    ui: &Ui,
    t: &Theme,
    label: &str,
    content: &str,
    slot: &CopySlot,
    index: usize,
) -> AnyView {
    let (copy_ui, content, slot) = (ui.clone(), content.to_owned(), slot.clone());
    // In the muted ink of the link mark at the line's start, as a tool beside the line: in the
    // text color it was the heaviest mark on the card.
    let quiet = Theme {
        text: t.text_muted,
        ..*t
    };
    crate::views::common::icon_button(
        &quiet,
        ui.t(label),
        MdIcon::outlined("content_copy", outlined::ICON_CONTENT_COPY),
        move || {
            slot.set(index);
            copy_ui.copy_text(&content);
        },
    )
}

/// "Copied." or why the clipboard refused, once the copy button `index` was used. It stands
/// right under the line that button copies. Empty before that: the note of an earlier screen
/// is dropped when this one is built.
pub(super) fn copy_note(ui: &Ui, t: &Theme, slot: &CopySlot, index: usize) -> AnyView {
    let note = ui.inner.sig.copy_note;
    note.set(None);
    let (said_ui, slot) = (ui.clone(), slot.clone());
    let mine = slot.clone();
    // No note, no line: an empty one reads as a hole in the form.
    super::create::collapsing(
        muted_dynamic(t, move || {
            let said = said_ui.said(note.get().as_ref());
            if mine.get() == index {
                said
            } else {
                String::new()
            }
        }),
        move || note.get().is_none() || slot.get() != index,
    )
}

/// A quiet way out of a card under its buttons: a link at the card's left edge, where the
/// title, the fields and the error start too.
pub(super) fn link_row(link: impl View) -> AnyView {
    boxed(
        Row::new()
            .width(form_body())
            .justify(Justify::Start)
            .child(link),
    )
}

/// The buttons of a sign-in card, one under the other and as wide as the fields: the main
/// action (filled, or outlined when it is a way out such as Cancel) and under it the outlined
/// way back, if any. Every card of the sign-in has its buttons so: some had them stacked and
/// some small at the right, and the two looked like two apps.
fn stacked(first: Button, second: Option<Button>) -> AnyView {
    stacked_view(boxed(first.width(form_body())), second)
}

/// [`stacked`] with a first button that is built already, as wide as the fields
/// (`form_body`), such as one that is off while something runs.
fn stacked_view(first: AnyView, second: Option<Button>) -> AnyView {
    let mut column = Column::new()
        // The gap of the password card's stacked buttons.
        .gap(space::m())
        .align(Align::Stretch)
        .width(form_body())
        .child(first);
    if let Some(second) = second {
        column = column.child(
            second
                .appearance(ButtonAppearance::Outline)
                .width(form_body()),
        );
    }
    boxed(column)
}

fn form_column() -> Column {
    Column::new().gap(space::m()).width(form_body())
}

/// A [`form_column`] that starts with the app's mark when it is a card in the window. The
/// wizard has the mark in its own head.
fn marked_column(t: &Theme, place: Place) -> Column {
    if place == Place::Window {
        form_column().child(app_mark(t))
    } else {
        form_column()
    }
}

/// A form laid out like [`form_column`]. Enter in one of its fields and its
/// submit button both run `on_submit`.
fn form(on_submit: impl FnMut() + 'static) -> Form {
    Form::new()
        .gap(space::m())
        .width(form_body())
        .on_submit(on_submit)
}

/// Step 1: the homeserver and Continue.
///
/// The error line and the check line are there only when `message` or
/// `pending` say so, so an idle form leaves no empty row and no gap. The
/// screen is built again when either changes.
pub(super) fn server(ui: &Ui, t: &Theme, message: &str, pending: bool, place: Place) -> AnyView {
    let busy = ui.inner.sig.login_pending;
    // After an ended session the field starts with that account's server.
    if ui.inner.forms.borrow().homeserver.is_empty()
        && let Some(server) = ui.with_state(|s| s.login_server.clone())
    {
        ui.inner.forms.borrow_mut().homeserver = server;
    }
    let value = ui.inner.forms.borrow().homeserver.clone();
    // Continue waits for an address: with nothing typed it has nothing to check.
    let typed = ui.inner.sig.server_typed;
    typed.set(!value.trim().is_empty());
    let (hs_ui, go_ui, cancel_ui) = (ui.clone(), ui.clone(), ui.clone());
    // Enter does nothing while a check runs, as the disabled button does.
    let mut form = form(move || {
        if !busy.get() {
            submit_server(&go_ui);
        }
    })
    .label(ui.t("login.title"));
    // The title names the app, so the mark over it carries no name. The wizard has the
    // mark in its head already.
    if place == Place::Window {
        form = form.child(app_mark(t));
    }
    form = form
        .child(heading(ui.t("login.title")))
        // Wrapped as the other sign-in cards' lines are, so the field under it stands where
        // theirs does.
        .child(muted_wrapped(t, ui.t("login.subtitle")))
        .child(captioned(
            ui.t("login.homeserver"),
            AnyViewRef::new(
                ui.kept_ref(FOCUS_SERVER),
                // While the check runs the field is off, as the sign-in's fields are while
                // that is on its way: the check has taken the address already.
                with_label(
                    hinted_input(
                        Some(ui.t("login.homeserver_hint")),
                        form_body(),
                        &value,
                        move |v| {
                            hs_ui.inner.forms.borrow_mut().homeserver = v.to_owned();
                            let has = !v.trim().is_empty();
                            if typed.get() != has {
                                typed.set(has);
                            }
                        },
                    )
                    // A refused address keeps the error edge, also with the keyboard in it.
                    .invalid(!message.is_empty())
                    .reactive_attr(Attribute::Disabled, move || busy.get()),
                    ui.t("login.homeserver"),
                ),
            ),
        ));
    if !message.is_empty() {
        form = form.child(error_line(t, message));
    }
    if pending {
        form = form.child(progress_line(ui, t, &ui.t("login.checking")));
    }
    let go = crate::views::common::button(ui.t("login.continue")).submit();
    let off = move || busy.get() || !typed.get();
    let cancel =
        crate::views::common::button(ui.t("login.cancel")).appearance(ButtonAppearance::Outline);
    // The one action of the card is as wide as the field over it, and stays so while the
    // check runs: Cancel comes in under it, so Continue does not move under the pointer.
    // Adding an account has Cancel from the start: the signed-in one is still there to go
    // back to.
    let active = ui.with_state(|s| s.active_account.clone());
    let cancel = (pending || active.is_some()).then(|| {
        cancel.on_click(move || match (&active, pending) {
            (Some(active), false) => cancel_ui.dispatch(Command::SwitchAccount(active.clone())),
            _ => cancel_ui.dispatch(Command::CancelLogin),
        })
    });
    let actions = stacked_view(
        boxed(
            go.width(form_body())
                .reactive_attr(Attribute::Disabled, off),
        ),
        cancel,
    );
    place.wrap(t, form.child(actions))
}

/// Step 2: only the methods the server offers. The caller puts the card in its place.
#[allow(clippy::too_many_arguments)]
pub(super) fn methods(
    ui: &Ui,
    t: &Theme,
    server: &str,
    methods: &[LoginMethod],
    starting: bool,
    message: &str,
    busy: bool,
    place: Place,
) -> AnyView {
    let pending = ui.inner.sig.login_pending;
    let mut form = form_column();
    if place == Place::Step {
        // The wizard's frame has less height to spare than the card in the window.
        form = form.gap(space::s());
    }
    if place == Place::Window {
        // The wizard's step has the mark and a title already. The title is the first step's,
        // so the card does not read as another screen once the server is known.
        form = form.child(app_mark(t)).child(heading(ui.t("login.title")));
    }
    form = form.child(muted_wrapped(
        t,
        ui.f("login.server", &[("host", &host(server))]),
    ));
    let mut password_form = false;
    let can_register = gacast_core::signup_of(methods).is_some();
    let mut any = can_register;
    // Ways in that are one button each. They come first, over the password form.
    let mut others = false;
    // The quieter ways, links each, which stand together at the card's foot with Change
    // server: one link under the other, with no gap between them beyond their own height.
    let mut quiet: Vec<AnyView> = Vec::new();
    for method in methods {
        others |= !matches!(method, LoginMethod::Password | LoginMethod::Register(_));
        match method {
            LoginMethod::OAuth {
                issuer,
                can_register,
            } => {
                any = true;
                let (ui_a, srv) = (ui.clone(), server.to_owned());
                // The button says what happens, the line over it where: the issuer's host
                // on the button made a long, technical label of the one main action. Under
                // the button the line stood between it and Create account, and the two
                // buttons no longer read as a pair.
                form = form.child(
                    Column::new()
                        .gap(space::s())
                        .align(Align::Stretch)
                        .child(muted_wrapped(
                            t,
                            ui.f("login.browser_at", &[("host", &host(issuer))]),
                        ))
                        .child(
                            crate::views::common::button(ui.t("login.continue_browser"))
                                .width(form_body())
                                .on_click(move || {
                                    ui_a.dispatch(Command::LoginOAuth {
                                        flow: 0,
                                        server: srv.clone(),
                                        register: false,
                                    });
                                })
                                .reactive_attr(Attribute::Disabled, move || pending.get()),
                        ),
                );
                if *can_register {
                    let (ui_b, srv) = (ui.clone(), server.to_owned());
                    form = form.child(
                        crate::views::common::button(ui.t("login.create_account"))
                            .appearance(ButtonAppearance::Outline)
                            .width(form_body())
                            .on_click(move || {
                                ui_b.dispatch(Command::LoginOAuth {
                                    flow: 0,
                                    server: srv.clone(),
                                    register: true,
                                });
                            })
                            .reactive_attr(Attribute::Disabled, move || pending.get()),
                    );
                }
            }
            LoginMethod::Sso { providers } => {
                for provider in providers {
                    any = true;
                    let (ui_a, srv, id) = (ui.clone(), server.to_owned(), provider.id.clone());
                    form = form.child(
                        crate::views::common::button(
                            ui.f("login.continue_with", &[("who", &provider.name)]),
                        )
                        // A server can offer several providers. Filled, they would be
                        // several primary actions in one card.
                        .appearance(ButtonAppearance::Outline)
                        .width(form_body())
                        .on_click(move || {
                            ui_a.dispatch(Command::LoginSso {
                                flow: 0,
                                server: srv.clone(),
                                provider: Some(id.clone()),
                            });
                        })
                        .reactive_attr(Attribute::Disabled, move || pending.get()),
                    );
                }
            }
            LoginMethod::DeviceGrant => {
                any = true;
                let (ui_a, srv) = (ui.clone(), server.to_owned());
                // A link, as Change server is: signing in from another device is the quieter
                // way, so the main way and Create account stand out as the two choices.
                quiet.push(boxed(
                    crate::views::common::link_action(crate::views::common::button(
                        ui.t("login.device_grant"),
                    ))
                    .side_pad(space::none())
                    .on_click(move || {
                        ui_a.dispatch(Command::LoginDeviceGrant {
                            flow: 0,
                            server: srv.clone(),
                        });
                    })
                    .reactive_attr(Attribute::Disabled, move || pending.get()),
                ));
            }
            LoginMethod::Qr => {
                any = true;
                let (ui_a, srv) = (ui.clone(), server.to_owned());
                // A link too, for the same reason as the device sign-in above.
                quiet.push(boxed(
                    crate::views::common::link_action(crate::views::common::button(
                        ui.t("login.qr"),
                    ))
                    .side_pad(space::none())
                    .on_click(move || {
                        ui_a.inner.sig.login_local.set(None);
                        ui_a.dispatch(Command::LoginQr {
                            flow: 0,
                            server: srv.clone(),
                        });
                    })
                    .reactive_attr(Attribute::Disabled, move || pending.get()),
                ));
            }
            LoginMethod::Password => {
                any = true;
                password_form = true;
            }
            // Its button goes under the password form.
            LoginMethod::Register(_) => {}
        }
    }
    if password_form {
        if others {
            form = form.child(or_divider(ui, t));
        }
        // The error sits under the fields it is about, over the buttons.
        form = form.child(password_fields(ui, t, server, message, can_register, busy));
    } else if can_register {
        form = form.child(create_account_button(ui));
    }
    if !any {
        form = form.child(muted_wrapped(t, ui.t("login.no_methods")));
    }
    if !message.is_empty() && !password_form {
        form = form.child(error_line(t, message));
    }
    if busy && !password_form {
        form = form.child(progress_line(ui, t, &ui.t("login.contacting")));
    }
    let (change_ui, cancel_ui) = (ui.clone(), ui.clone());
    if starting {
        form = form.child(stacked(
            crate::views::common::button(ui.t("login.cancel"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || cancel_ui.dispatch(Command::CancelLogin)),
            None,
        ));
    }
    // A password sign-in on its way cannot be stopped (the core refuses to cancel it), so
    // the link that would leave it is not shown greyed out: it comes back with the answer.
    if !(busy && password_form) {
        // The other way out is a link under the buttons at the form's left edge, as the lock
        // screen's is.
        quiet.push(boxed(
            crate::views::common::link_action(
                crate::views::common::button(ui.t("login.change_server"))
                    .side_pad(space::none())
                    .on_click(move || change_server(&change_ui)),
            )
            .reactive_attr(Attribute::Disabled, move || pending.get()),
        ));
    }
    if quiet.is_empty() {
        return boxed(form);
    }
    let mut links = Column::new()
        .gap(space::none())
        .width(form_body())
        .align(Align::Start);
    for link in quiet {
        links = links.child(link);
    }
    boxed(form.child(links))
}

/// Username, password, Create account and Sign in of a password server.
///
/// A form of its own, so Enter in either field signs in and the other
/// methods' buttons stay out of it.
fn password_fields(
    ui: &Ui,
    t: &Theme,
    server: &str,
    message: &str,
    can_register: bool,
    busy: bool,
) -> Form {
    let sig = ui.inner.sig;
    let forms = ui.inner.forms.borrow();
    let user_ui = ui.clone();
    let sign_ui = ui.clone();
    let sign_srv = server.to_owned();
    let pending = sig.login_pending;
    // Sign in has nothing to send until both fields have text. Enter in a field still asks
    // the form, which says what is missing.
    let ready = sig.login_ready;
    mark_login_ready(ui);
    let mut form = form(move || {
        if !pending.get() {
            submit_password(&sign_ui, &sign_srv);
        }
    })
    .label(ui.t("login.sign_in"))
    // While the sign-in is on its way the fields are off with the buttons, so nothing looks
    // editable that the request has already taken.
    .child(captioned(
        ui.t("login.username"),
        AnyViewRef::new(
            ui.kept_ref(FOCUS_USERNAME),
            with_label(
                TextInput::new(forms.username.clone())
                    .width(form_body())
                    .text_size(text::body())
                    .height(size::field())
                    .on_input(move |v| {
                        user_ui.inner.forms.borrow_mut().username = v.to_owned();
                        mark_login_ready(&user_ui);
                    })
                    .reactive_attr(Attribute::Disabled, move || pending.get()),
                ui.t("login.username"),
            ),
        ),
    ));
    // A sign-in that failed: the password has the keyboard and the toolkit's outline of a
    // rejected value, and the reason stands right under it. The username stays neutral: the
    // server does not say which of the two it refused, and the message covers both.
    let reveal = crate::views::common::show_toggle(ui, "login", ui.t("secret.show_password"));
    let invalid = !message.is_empty();
    let field_ui = ui.clone();
    let width = form_body();
    let password = ui.secret_field(
        "login/password",
        "login",
        ui.t("login.password"),
        move |shown| {
            let (pass_ui, field_ui) = (field_ui.clone(), field_ui.clone());
            let value = field_ui.inner.forms.borrow().password.clone();
            crate::views::common::boxed(AnyViewRef::new(
                field_ui.kept_ref(FOCUS_PASSWORD),
                with_label(
                    crate::views::common::secret_input!(shown, value, |input| input
                        .invalid(invalid)
                        .text_size(text::body())
                        .width(width)
                        .height(size::field())
                        .on_input(move |v| {
                            pass_ui.inner.forms.borrow_mut().password = v.to_owned();
                            mark_login_ready(&pass_ui);
                        })
                        .reactive_attr(Attribute::Disabled, move || pending.get())),
                    field_ui.t("login.password"),
                ),
            ))
        },
    );
    form = if message.is_empty() {
        form.child(captioned(ui.t("login.password"), password))
    } else {
        form.child(captioned(ui.t("login.password"), password))
            .child(error_line(t, message))
    };
    form = form.child(reveal);
    // A refused password: what to do when it is forgotten. gacast has no reset flow of its
    // own, and a homeserver's admins can set a new one.
    let refused = ui.t("err.bad_credentials");
    if !message.is_empty() && message.trim_end_matches('.') == refused.trim_end_matches('.') {
        // A muted line at the fields' edge, as every hint of the form has it: in under the
        // error's mark it read as more of the error, not as what to do about it.
        form = form.child(muted_wrapped(
            t,
            ui.f("login.forgot", &[("host", &host(server))]),
        ));
    }
    // What is under way stands under the fields and over Sign in, where the eye is after
    // the click, as the server step has its check over Continue.
    if busy {
        form = form.child(progress_line(ui, t, &ui.t("login.contacting")));
    }
    // Sign in is the main action and as wide as the fields. Create account sits under it,
    // outlined like the other ways in, where the server takes new accounts.
    // While it runs the line over it says so; the button keeps its label, disabled.
    let go = crate::views::common::button(ui.t("login.sign_in"));
    form = form.child(
        go.submit()
            .width(form_body())
            .reactive_attr(Attribute::Disabled, move || pending.get() || !ready.get()),
    );
    // While the sign-in is on its way the core cannot stop it, and nothing else on the card
    // can be used: Create account goes rather than stand greyed under the only line that
    // matters.
    if can_register && !busy {
        form = form.child(create_account_button(ui));
    }
    form
}

/// Create account: opens the registration form of the server.
fn create_account_button(ui: &Ui) -> AnyView {
    let (create_ui, pending) = (ui.clone(), ui.inner.sig.login_pending);
    boxed(
        crate::views::common::button(ui.t("login.create_account"))
            .appearance(ButtonAppearance::Outline)
            .width(form_body())
            .on_click(move || {
                create_ui.inner.sig.login_local.set(None);
                create_ui.dispatch(Command::OpenSignup);
            })
            .reactive_attr(Attribute::Disabled, move || pending.get()),
    )
}

/// The wait for the system browser: the link, Open again and Cancel.
pub(super) fn waiting(ui: &Ui, t: &Theme, url: &str, place: Place) -> AnyView {
    browser_page(
        ui,
        t,
        url,
        place,
        "login.browser_title",
        "login.browser_hint",
    )
}

/// A page that waits for the browser at `url`, under the title `title` and the hint `hint`
/// (catalog ids).
fn browser_page(
    ui: &Ui,
    t: &Theme,
    url: &str,
    place: Place,
    title: &'static str,
    hint: &'static str,
) -> AnyView {
    let (open_ui, cancel_ui) = (ui.clone(), ui.clone());
    let link = url.to_owned();
    let slot = copy_slot();
    let copy = copy_icon(ui, t, "copy.link", url, &slot, 0);
    let form = marked_column(t, place)
        .child(heading(ui.t(title)))
        .child(muted_wrapped(t, ui.t(hint)))
        .child(
            // The field and what its copy button says are one block: no gap parts them.
            Column::new()
                .gap(space::xs())
                .width(form_body())
                // The address line spans the column, so it wraps inside the card.
                .align(Align::Stretch)
                // One line that ends in an ellipsis: wrapped, a long address broke at
                // arbitrary points over three lines. The copy button at its end and the
                // text's accessible value carry the whole address.
                .child(with_label(
                    address_line_one(t, url, copy),
                    ui.t("login.link"),
                ))
                .child(copy_note(ui, t, &slot, 0)),
        )
        .child(progress_line(ui, t, &ui.t("login.browser_waiting")))
        // Opening the page again and the way out. Open again is the one thing the user can do
        // here when the browser did not come up, so it is the filled button on top; Cancel is
        // outlined under it. Copying stands by the link.
        .child(stacked(
            crate::views::common::button(ui.t("login.open_again")).on_click(move || {
                (open_ui.inner.opener.borrow())(&link);
            }),
            Some(
                crate::views::common::button(ui.t("login.cancel"))
                    .on_click(move || cancel_ui.dispatch(Command::CancelLogin)),
            ),
        ));
    place.wrap(t, form)
}

/// The code large and bold in the app's own face, its characters set apart, so each one
/// reads on its own when someone types it on another device. The mono face was a typewriter
/// serif beside the sans of the card. The codes servers hand out leave out the letters that
/// look like digits, so the sans loses nothing. The code is the row's value, whole, for
/// screen readers and the copy button's neighbors.
pub(super) fn user_code_view(ui: &Ui, _t: &Theme, user_code: &str) -> AnyView {
    let mut letters = Row::new().gap(space::xs()).align(Align::Center);
    for letter in user_code.chars() {
        letters = letters.child(Text::new(letter.to_string()).size(text::display()).bold());
    }
    boxed(super::common::with_value(
        with_label(
            super::common::with_role(letters, schnellui::a11y::Role::Group),
            ui.t("login.code"),
        ),
        user_code.to_owned(),
    ))
}

/// The device grant: the code to type on the other device.
pub(super) fn device(
    ui: &Ui,
    t: &Theme,
    user_code: &str,
    verification_uri: &str,
    place: Place,
) -> AnyView {
    let cancel_ui = ui.clone();
    let left = ui.inner.sig.device_left;
    let slot = copy_slot();
    let copy_link = copy_icon(ui, t, "copy.link", verification_uri, &slot, 0);
    let copy_code = copy_icon(ui, t, "copy.code", user_code, &slot, 1);
    // Each line and what its copy button says are one block: no gap parts them.
    let block = || {
        Column::new()
            .gap(space::xs())
            .width(form_body())
            .align(Align::Stretch)
    };
    let form = marked_column(t, place)
        .child(heading(ui.t("login.device_title")))
        .child(muted_wrapped(t, ui.t("login.device_hint")))
        .child(
            block()
                .child(address_line(t, verification_uri, copy_link))
                .child(copy_note(ui, t, &slot, 0)),
        )
        .child(muted_wrapped(t, ui.t("login.device_code_hint")))
        .child(
            block()
                .child(
                    // The copy button at the line's end, under the address's: the two
                    // copy buttons stand in one column.
                    Row::new()
                        .gap(space::s())
                        .align(Align::Center)
                        .width(form_body())
                        // The code takes the room the button leaves. It measured wider than
                        // its letters and pushed the button past the address's.
                        .child(
                            Flex::new()
                                .grow(GROW)
                                .shrink(crate::theme::SHRINK)
                                .basis(space::none())
                                .min_width(space::none())
                                .child(user_code_view(ui, t, user_code)),
                        )
                        .child(copy_code),
                )
                .child(copy_note(ui, t, &slot, 1)),
        )
        .child(muted_dynamic(t, move || left.get()))
        .child(progress_line(ui, t, &ui.t("login.qr_waiting")))
        // Only the way out, outlined and as wide as the card: copying stands by the address
        // and the code.
        .child(stacked(
            crate::views::common::button(ui.t("login.cancel"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || cancel_ui.dispatch(Command::CancelLogin)),
            None,
        ));
    place.wrap(t, form)
}

/// A QR code, centered.
fn centered(view: AnyView) -> AnyView {
    boxed(
        Row::new()
            .width(form_body())
            .justify(Justify::Center)
            .child(view),
    )
}

/// The check code field of a QR sign-in or a device link, and the hint under
/// it. The field is for the two digits the other device shows. Enter in the
/// field does what [`check_code_stack`] does, which the caller puts in its
/// action row next to Cancel. `link` says the code belongs to a device link,
/// not a sign-in.
pub(super) fn check_code_form(ui: &Ui, message: &str, t: &Theme, link: bool) -> Form {
    let (edit_ui, go_ui) = (ui.clone(), ui.clone());
    let value = ui.inner.forms.borrow().check_code.clone();
    let mut form = form(move || go_ui.submit_check_code(link)).child(captioned(
        ui.t("login.check_code"),
        AnyViewRef::new(
            ui.kept_ref(FOCUS_CHECK_CODE),
            // Narrow, with the digits as large as a title: the code is held against the one
            // on the other screen, so it reads at a glance.
            with_label(
                TextInput::new(value)
                    .width(form_body())
                    .text_size(crate::theme::check_code_text())
                    .height(size::field())
                    .on_input(move |v| {
                        edit_ui.inner.forms.borrow_mut().check_code = v.to_owned();
                    }),
                ui.t("login.check_code"),
            ),
        ),
    ));
    if !message.is_empty() {
        form = form.child(error_line(t, message));
    }
    form
}

/// The buttons of a check code step: Continue filled over Cancel, both as wide as the fields,
/// as every other sign-in step has its buttons, on the sign-in card and in Settings alike.
pub(super) fn check_code_stack(ui: &Ui, link: bool, cancel: Command) -> AnyView {
    let (go_ui, cancel_ui) = (ui.clone(), ui.clone());
    stacked(
        crate::views::common::button(ui.t("login.continue"))
            .on_click(move || go_ui.submit_check_code(link)),
        Some(
            crate::views::common::button(ui.t("login.cancel"))
                .on_click(move || cancel_ui.dispatch(cancel.clone())),
        ),
    )
}

/// Signing in with a QR code: the code to scan, the check code to type, and
/// what follows.
pub(super) fn qr(
    ui: &Ui,
    t: &Theme,
    phase: &QrPhase,
    message: &str,
    scan: Option<&ScanKey>,
    place: Place,
) -> AnyView {
    let (cancel_ui, back_ui) = (ui.clone(), ui.clone());
    let mut form = marked_column(t, place).child(heading(ui.t("login.qr_title")));
    let mut failed = false;
    let mut scan_instead: Option<AnyView> = None;
    match phase {
        QrPhase::ShowingCode { qr } => {
            form = match scan {
                Some(scan) => form.child(video::scan_view(ui, t, scan)),
                None => {
                    // The other way round is a quiet link at the left of the footer, across
                    // from Cancel, as the other ways out of a dialog stand: it changes how the
                    // two devices meet, it does not move the sign-in on.
                    let scan_ui = ui.clone();
                    scan_instead = Some(boxed(crate::views::common::link_action(
                        crate::views::common::button(ui.t("login.qr_scan_instead")).on_click(
                            move || scan_ui.dispatch(Command::StartQrScan(QrPurpose::Login)),
                        ),
                    )));
                    // The app waits for the other device, as every shown code says.
                    form.child(muted_wrapped(t, ui.t("login.qr_hint")))
                        .child(centered(crate::views::trust::qr_plate(
                            t,
                            qr_image_ui(ui, t, qr),
                        )))
                        .child(progress_line(ui, t, &ui.t("login.qr_waiting")))
                }
            };
        }
        QrPhase::EnterCheckCode => {
            form = form
                .child(muted_wrapped(t, ui.t("login.check_code_enter")))
                .child(check_code_form(ui, message, t, false));
        }
        QrPhase::ShowCheckCode { code } => {
            form = form
                .child(muted_wrapped(t, ui.t("login.check_code_show")))
                .child(user_code_view(ui, t, &format!("{code:02}")));
        }
        QrPhase::ShowUserCode { code } => {
            form = form
                .child(muted_wrapped(t, ui.t("login.user_code_show")))
                .child(user_code_view(ui, t, code));
        }
        QrPhase::WaitingForOther => {
            form = form.child(progress_line(ui, t, &ui.t("login.qr_waiting")));
        }
        QrPhase::Done => {
            form = form.child(progress_line(ui, t, &ui.t("login.qr_done")));
        }
        QrPhase::Failed(why) => {
            failed = true;
            form = form.child(error_line(t, &ui.why(why)));
        }
    }
    if matches!(phase, QrPhase::EnterCheckCode) {
        return place.wrap(
            t,
            form.child(check_code_stack(ui, false, Command::CancelLogin)),
        );
    }
    let mut actions = Row::new()
        .width(form_body())
        .gap(space::s())
        .align(Align::Center)
        .justify(Justify::End);
    if let Some(link) = scan_instead {
        actions = actions.child(link).child(schnellui::widgets::Spacer::new());
    }
    if failed {
        actions = actions.child(
            crate::views::common::button(ui.t("login.back"))
                .on_click(move || back_ui.dispatch(Command::CancelLogin)),
        );
    } else {
        actions = actions.child(
            crate::views::common::button(ui.t("login.cancel"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || cancel_ui.dispatch(Command::CancelLogin)),
        );
        if matches!(phase, QrPhase::ShowingCode { .. }) && scan.is_some() {
            let scan_ui = ui.clone();
            actions = actions.child(
                crate::views::common::button(ui.t("login.qr_stop_scan"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || scan_ui.dispatch(Command::StopQrScan)),
            );
        }
    }
    place.wrap(t, form.child(actions))
}

/// Sends DiscoverServer. An empty address never reaches core.
fn submit_server(ui: &Ui) {
    let server = ui.inner.forms.borrow().homeserver.trim().to_owned();
    if server.is_empty() {
        ui.inner
            .sig
            .login_local
            .set(Some(Message::new("login.need_server")));
        return;
    }
    ui.inner.sig.login_local.set(None);
    ui.dispatch(Command::DiscoverServer { server });
}

/// Goes back to step 1 and forgets the password.
fn change_server(ui: &Ui) {
    ui.inner.forms.borrow_mut().password.clear();
    ui.inner.sig.login_local.set(None);
    ui.dispatch(Command::CancelLogin);
}

/// Reads the password form and sends Login. Empty fields never reach core.
///
/// The password stays in the form, matching what the field shows, so a retry after a
/// validation error or a failed sign-in sends it again. `Ui::patch` clears it once the
/// account is signed in, and the login view is rebuilt empty after sign-out.
/// Tells Sign in whether the username and password both have text.
fn mark_login_ready(ui: &Ui) {
    let ready = {
        let forms = ui.inner.forms.borrow();
        !forms.username.trim().is_empty() && !forms.password.is_empty()
    };
    let signal = ui.inner.sig.login_ready;
    if signal.get() != ready {
        signal.set(ready);
    }
}

fn submit_password(ui: &Ui, homeserver: &str) {
    let (username, password) = {
        let forms = ui.inner.forms.borrow();
        (forms.username.trim().to_owned(), forms.password.clone())
    };
    if username.is_empty() || password.is_empty() {
        ui.inner
            .sig
            .login_local
            .set(Some(Message::new("login.need_fields")));
        return;
    }
    ui.inner.sig.login_local.set(None);
    ui.dispatch(Command::Login {
        homeserver: homeserver.to_owned(),
        username,
        password,
    });
}

/// Creating an account: the form, or the wait for the email or browser stage of a
/// registration under way. The caller puts nothing around it: the page wraps itself.
#[allow(clippy::too_many_arguments)]
pub(super) fn register(
    ui: &Ui,
    t: &Theme,
    server: &str,
    signup: &Signup,
    step: &SignupStep,
    message: &str,
    pending: bool,
    place: Place,
) -> AnyView {
    match step {
        SignupStep::Form => signup_form(ui, t, server, signup, message, pending, place),
        SignupStep::CheckEmail { address } => {
            let (cancel_ui, other_ui) = (ui.clone(), ui.clone());
            let form = marked_column(t, place)
                .child(heading(ui.t("signup.email_title")))
                .child(muted_wrapped(
                    t,
                    ui.f("signup.email_hint", &[("address", address)]),
                ))
                .child(progress_line(ui, t, &ui.t("signup.email_waiting")))
                .child(stacked(
                    crate::views::common::button(ui.t("login.cancel"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || cancel_ui.dispatch(Command::CancelLogin)),
                    None,
                ))
                // A typo in the address is mended on the form, which keeps what was typed.
                .child(link_row(boxed(
                    crate::views::common::link_action(crate::views::common::button(
                        ui.t("signup.other_address"),
                    ))
                    .side_pad(space::none())
                    .on_click(move || other_ui.dispatch(Command::CancelLogin)),
                )));
            place.wrap(t, form)
        }
        SignupStep::Browser { url } => browser_page(
            ui,
            t,
            url,
            place,
            "signup.browser_title",
            "signup.browser_hint",
        ),
    }
}

/// What the registration form holds, as far as choosing a flow goes.
fn signup_input(ui: &Ui) -> SignupInput {
    let forms = ui.inner.forms.borrow();
    SignupInput {
        token: !forms.signup_token.trim().is_empty(),
        email: !forms.signup_email.trim().is_empty(),
        terms: forms.signup_terms,
    }
}

/// The registration form: username, password twice, and what the server asks for besides,
/// an invite code, an email address, the terms. Only the fields some flow of the server
/// needs show. A field only some flows need says it is optional.
#[allow(clippy::too_many_arguments)]
fn signup_form(
    ui: &Ui,
    t: &Theme,
    server: &str,
    signup: &Signup,
    message: &str,
    pending: bool,
    place: Place,
) -> AnyView {
    let busy = ui.inner.sig.login_pending;
    let forms = ui.inner.forms.borrow();
    let (go_ui, go_srv, go_signup) = (ui.clone(), server.to_owned(), signup.clone());
    let mut form = form(move || {
        if !busy.get() {
            submit_signup(&go_ui, &go_srv, &go_signup);
        }
    })
    .label(ui.t("signup.title"));
    if place == Place::Window {
        form = form.child(app_mark(t));
    }
    form = form
        .child(heading(ui.t("signup.title")))
        .child(muted_wrapped(
            t,
            ui.f("login.server", &[("host", &host(server))]),
        ));
    let user_ui = ui.clone();
    // The id the name makes, under the field, so the server part is no surprise. It follows
    // what is typed, and names the parts while the field is empty.
    let name = ui.inner.sig.signup_name;
    name.set(forms.username.trim().to_owned());
    let (id_ui, id_host, id_ink) = (ui.clone(), host(server).to_owned(), t.text_muted);
    // The id stands a little further under the field than a caption over one, so its line
    // does not touch the field's edge, and still nearer the field than the next caption.
    form = form.child(
        Column::new()
            .gap(space::s())
            .align(Align::Stretch)
            .child(captioned(
                ui.t("login.username"),
                hinted_field(
                    ui.t("login.username"),
                    Some(ui.t("signup.username_hint")),
                    form_body(),
                    &forms.username,
                    move |v| {
                        user_ui.inner.forms.borrow_mut().username = v.to_owned();
                        name.set(v.trim().to_owned());
                    },
                ),
            ))
            .child(
                Text::dynamic(move || {
                    let typed = name.get();
                    if typed.is_empty() {
                        id_ui.f("signup.id_hint", &[("host", &id_host)])
                    } else {
                        id_ui.f("signup.id_typed", &[("id", &format!("@{typed}:{id_host}"))])
                    }
                })
                .size(text::body())
                .wrap(WrapMode::Word)
                .reactive_attr(Attribute::Color, move || id_ink),
            ),
    );
    let reveal = crate::views::common::show_toggle(ui, "signup", ui.t("secret.show_password"));
    let secret = |id: &'static str,
                  label: String,
                  get: fn(&crate::ui::Forms) -> String,
                  set: fn(&mut crate::ui::Forms, &str)| {
        let field_ui = ui.clone();
        let name = label.clone();
        let width = form_body();
        captioned(
            label,
            ui.secret_field(id, "signup", name.clone(), move |shown| {
                let set_ui = field_ui.clone();
                let value = get(&field_ui.inner.forms.borrow());
                crate::views::common::boxed(with_label(
                    crate::views::common::secret_input!(shown, value, |input| input
                        .text_size(text::body())
                        .width(width)
                        .height(size::field())
                        .on_input(move |v| set(&mut set_ui.inner.forms.borrow_mut(), v))),
                    name.clone(),
                ))
            }),
        )
    };
    form = form
        .child(secret(
            "signup/password",
            ui.t("login.password"),
            |f| f.password.clone(),
            |f, v| f.password = v.to_owned(),
        ))
        .child(secret(
            "signup/confirm",
            ui.t("signup.confirm"),
            |f| f.signup_confirm.clone(),
            |f, v| f.signup_confirm = v.to_owned(),
        ))
        .child(reveal);
    // A field some flows need and others do not says so in its caption.
    let caption = |id: &'static str, need: Need| match need {
        Need::Optional => ui.f("signup.optional", &[("field", &ui.t(id))]),
        _ => ui.t(id),
    };
    let token = signup.need(&SignupStage::Token);
    if token != Need::Never {
        let set_ui = ui.clone();
        form = form.child(captioned(
            caption("signup.token", token),
            hinted_field(
                ui.t("signup.token"),
                Some(ui.t("signup.token_hint")),
                form_body(),
                &forms.signup_token,
                move |v| set_ui.inner.forms.borrow_mut().signup_token = v.to_owned(),
            ),
        ));
    }
    let email = signup.need(&SignupStage::Email);
    if email != Need::Never {
        let set_ui = ui.clone();
        form = form.child(captioned(
            caption("signup.email", email),
            hinted_field(
                ui.t("signup.email"),
                Some(ui.t("signup.email_hint_field")),
                form_body(),
                &forms.signup_email,
                move |v| set_ui.inner.forms.borrow_mut().signup_email = v.to_owned(),
            ),
        ));
    }
    if signup.need(&SignupStage::Terms) != Need::Never {
        form = form.child(terms_block(ui, t, signup, forms.signup_terms));
    }
    drop(forms);
    // Said before the user is sent off to a page they did not expect.
    let browser_input = SignupInput {
        token: true,
        email: true,
        terms: true,
    };
    if signup.browser(signup_input(ui)) || signup.browser(browser_input) {
        form = form.child(muted_wrapped(t, ui.t("signup.browser_note")));
    }
    if !message.is_empty() {
        form = form.child(error_line(t, message));
    }
    if pending {
        form = form.child(progress_line(ui, t, &ui.t("signup.creating")));
    }
    let back_ui = ui.clone();
    let back = if pending {
        crate::views::common::button(ui.t("login.cancel"))
    } else {
        crate::views::common::button(ui.t("login.back"))
    };
    let actions = stacked_view(
        boxed(
            crate::views::common::button(ui.t("signup.submit"))
                .submit()
                .width(form_body())
                .reactive_attr(Attribute::Disabled, move || busy.get()),
        ),
        Some(back.on_click(move || back_ui.dispatch(Command::CancelLogin))),
    );
    // A little more air over the buttons than between the fields, so the terms box above
    // does not crowd them.
    let actions = Pad::insets(EdgeInsets {
        top: space::s(),
        ..EdgeInsets::default()
    })
    .child(actions);
    place.wrap_tall(t, form.child(actions))
}

/// The server's policies as links, and the box that accepts them.
fn terms_block(ui: &Ui, t: &Theme, signup: &Signup, accepted: bool) -> AnyView {
    let toggle_ui = ui.clone();
    let label = ui.t("signup.accept_terms");
    let check = Checkbox::new(accepted)
        .name(label.clone())
        .on_toggle(move |on| {
            toggle_ui.inner.forms.borrow_mut().signup_terms = on;
        });
    // One policy is the common case: the box and its link make one line, "I accept the Terms
    // of Service". On a line of its own between a lead line and the box, the link read as a
    // third thing to do.
    if let [policy] = signup.policies.as_slice() {
        let (open_ui, url) = (ui.clone(), policy.url.clone());
        return boxed(
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .width(form_body())
                .child(check)
                .child(Text::new(ui.t("signup.accept_the")).size(text::body()))
                .child(crate::views::common::link_action(
                    crate::views::common::button(policy.name.clone())
                        .side_pad(space::none())
                        .on_click(move || (open_ui.inner.opener.borrow())(&url)),
                )),
        );
    }
    let mut col = Column::new()
        .gap(space::xs())
        .width(form_body())
        .align(Align::Start)
        .child(muted_wrapped(t, ui.t("signup.terms_intro")));
    for policy in &signup.policies {
        let (open_ui, url) = (ui.clone(), policy.url.clone());
        col = col.child(link_row(crate::views::common::link_action(
            crate::views::common::button(policy.name.clone())
                .side_pad(space::none())
                .on_click(move || (open_ui.inner.opener.borrow())(&url)),
        )));
    }
    col = col.child(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .width(form_body())
            .child(check)
            .child(
                Flex::new()
                    .grow(GROW)
                    .basis(space::none())
                    .child(Text::new(label).size(text::body()).wrap(WrapMode::Word)),
            ),
    );
    boxed(col)
}

/// Reads the registration form and sends Register. A form that cannot work never reaches
/// core: the line under the form says what is missing.
fn submit_signup(ui: &Ui, homeserver: &str, signup: &Signup) {
    let local = |id: &'static str| {
        ui.inner.sig.login_local.set(Some(Message::new(id)));
    };
    let (username, password, confirm, token, email) = {
        let f = ui.inner.forms.borrow();
        (
            f.username.trim().to_owned(),
            f.password.clone(),
            f.signup_confirm.clone(),
            f.signup_token.trim().to_owned(),
            f.signup_email.trim().to_owned(),
        )
    };
    if username.is_empty() || password.is_empty() || confirm.is_empty() {
        return local("signup.need_basics");
    }
    if password != confirm {
        return local("signup.mismatch");
    }
    let input = signup_input(ui);
    if let Some(missing) = signup.missing(input) {
        ui.inner.sig.login_local.set(Some(missing));
        return;
    }
    ui.inner.sig.login_local.set(None);
    let given = |v: String| (!v.is_empty()).then_some(v);
    ui.dispatch(Command::Register {
        homeserver: homeserver.to_owned(),
        username,
        password,
        token: given(token),
        email: given(email),
        accept_terms: input.terms,
        flow: 0,
    });
}
