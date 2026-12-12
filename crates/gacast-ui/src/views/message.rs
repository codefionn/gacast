//! What a message row shows besides its words: the quote of the message it answers, its
//! reactions, its actions, a file or a picture, and the state of an edit, a delete or a
//! reaction that is on its way or failed.

use gacast_core::{
    Attachment, ItemOpKind, MediaState, Reaction, ReplyTo, RichBlock, RichBody, RichSpan,
    SaveState, TextKind, TimelineBody, TimelineId, TimelineItem,
};
use schnellui::a11y::Role;
use schnellui::scene::Color;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Flex, Image, Justify, LoadingSpinner, Pad,
    Panel, Row, Spacer, Stack, Text, Theme, View, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{
    body_wrapped, boxed, button, danger, inline_button, muted_wrapped, titled, with_label,
    with_role,
};
use crate::theme::{GROW, SHRINK, dialog_body, size, space, text};
use crate::ui::{DeleteAsk, Ui};

/// Names the tests click.
pub mod names {
    /// The button that shows and hides the actions of a message.
    pub const ACTIONS: &str = "Message actions";
    pub const REACT: &str = "React";
    pub const REPLY: &str = "Reply";
    pub const EDIT: &str = "Edit";
    pub const DELETE: &str = "Delete";
    pub const COPY: &str = "Copy text";
    pub const FORWARD: &str = "Forward";
    pub const PIN: &str = "Pin";
    pub const UNPIN: &str = "Unpin";
    pub const REPORT: &str = "Report";
    pub const EDITED: &str = "(edited)";
    pub const DISMISS: &str = "Dismiss";
    pub const DELETE_TITLE: &str = "Delete message?";
    pub const CANCEL: &str = "Cancel";
    pub const PICKER: &str = "Reactions";
    /// The button at the end of the quick reactions that opens the emoji picker.
    pub const MORE_REACTIONS: &str = "More reactions";
    pub const QUOTE_MISSING: &str = "Message not loaded";
    /// The button over the quote of a loaded message.
    pub const QUOTE_SHOW: &str = "Show replied message";
    pub const UPLOADING: &str = "Uploading";
    pub const SAVING: &str = "Saving to Downloads…";
    /// The button beside a saved file's path that opens its folder in the file manager.
    pub const SHOW_IN_FOLDER: &str = "Show in folder";
    pub const PICTURE_LOADING: &str = "Loading picture…";
    pub const PICTURE_RETRY: &str = "Retry";
    /// The link that stands for a hidden spoiler; a click shows its words. A no-break space
    /// at each end keeps its fill clear of the words.
    pub const SPOILER: &str = "\u{a0}Spoiler, click to show\u{a0}";

    /// The name of a reaction pill: the emoji's name and how many reacted with it.
    pub fn reaction(emoji: &str, count: u32) -> String {
        format!("{emoji}, {count}")
    }

    /// The name of the read receipt avatars under a message.
    pub fn read_by(names: &str) -> String {
        format!("Read by {names}")
    }

    /// The name of one emoji in the reaction picker.
    pub fn pick(emoji: &str) -> String {
        format!("React with {emoji}")
    }

    /// The name of the button that saves the attachment `name`.
    pub fn save(name: &str) -> String {
        format!("Save {name}")
    }

    /// The button under a picture or a video that opens it bigger.
    pub fn enlarge(name: &str) -> String {
        format!("Make {name} bigger")
    }

    /// The entry of the More menu of a picture or a video that opens it bigger.
    pub const ENLARGE: &str = "Make bigger";

    /// The cover over the picture or the video `name` its sender marked as a spoiler.
    pub fn show_spoiler(name: &str) -> String {
        format!("Show spoiler {name}")
    }

    /// The button under a revealed spoiler picture or video that covers it again.
    pub fn cover_spoiler(name: &str) -> String {
        format!("Cover {name} again")
    }
}

/// A small square button with no outline that shows only `glyph`. `name` is its accessible
/// name and its tooltip.
fn small_icon_button(
    name: String,
    glyph: MdIcon,
    ink: Color,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    glyph_button_rect(
        (
            crate::theme::message_action(),
            crate::theme::message_bar_h(),
        ),
        crate::theme::message_action_glyph(),
        name,
        glyph,
        ink,
        on_click,
    )
}

/// Like `small_icon_button`, with a square of `edge`: the glyph of the navigation size in its
/// middle, big enough to tell reply, edit and delete apart at a glance, and the tint of a ghost
/// button under the pointer.
pub(super) fn square_icon_button(
    edge: f32,
    name: String,
    glyph: MdIcon,
    ink: Color,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    glyph_button(edge, size::glyph_nav(), name, glyph, ink, on_click)
}

/// A square button of `edge` with a glyph of `glyph_size` in its middle. A button on a caption
/// line has the caption's small glyph, so it does not outweigh the words it acts on.
pub(super) fn glyph_button(
    edge: f32,
    glyph_size: f32,
    name: String,
    glyph: MdIcon,
    ink: Color,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    glyph_button_rect((edge, edge), glyph_size, name, glyph, ink, on_click)
}

/// Like `glyph_button`, `width` by `height`: the buttons of the floating actions are a
/// little lower than wide, so the bar fits inside a row of one line.
fn glyph_button_rect(
    (width, height): (f32, f32),
    glyph_size: f32,
    name: String,
    glyph: MdIcon,
    ink: Color,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    let edge = width;
    boxed(
        Stack::new()
            .size(width, height)
            .child(
                Row::new()
                    .fill()
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .child(glyph.size(glyph_size).color(ink)),
            )
            .child(
                button(name.clone())
                    .icon_only()
                    .tooltip(name)
                    .appearance(ButtonAppearance::Ghost)
                    .width(edge)
                    .height(height)
                    .on_click(on_click),
            ),
    )
}

/// A square button whose face is an emoji. The one the user already picked has the selection
/// fill behind it: an emoji has its own colors, so it cannot take the accent as an icon does.
fn emoji_button(
    t: &Theme,
    name: String,
    emoji: &'static str,
    picked: bool,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    // As low as the actions it takes the place of, so the quick reactions stand inside the
    // row's corner as they do.
    let high = crate::theme::message_bar_h();
    let ground = Panel::new()
        .width(size::EMOJI_PICK)
        .height(high)
        .radius(size::ROW_RADIUS);
    let ground = if picked {
        ground.outline(t.accent).surface(t.selection)
    } else {
        // No fill of its own: it would paint over the rounded outline of the strip it is in.
        ground.no_outline().surface(crate::theme::CLEAR)
    };
    boxed(
        Stack::new()
            .size(size::EMOJI_PICK, high)
            .child(
                ground.child(
                    Row::new()
                        .fill()
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .child(Text::new(emoji).size(size::QUICK_FACE)),
                ),
            )
            .child(
                button(name.clone())
                    .icon_only()
                    .tooltip(name)
                    .appearance(ButtonAppearance::Ghost)
                    .width(size::EMOJI_PICK)
                    .height(high)
                    .on_click(on_click),
            ),
    )
}

/// An icon followed by words that wrap at the row's width, both in `color`.
pub(super) fn note(glyph: MdIcon, words: String, color: Color) -> AnyView {
    boxed(
        Row::new()
            .gap(space::xs())
            .align(Align::Center)
            .child(glyph.size(size::glyph_small()).color(color))
            .child(
                Flex::new().shrink(SHRINK).min_width(space::none()).child(
                    Text::new(words)
                        .size(text::caption())
                        .wrap(WrapMode::Word)
                        .reactive_attr(Attribute::Color, move || color),
                ),
            ),
    )
}

/// A file or a picture on its way to the server: a spinner and the word for it.
pub(super) fn uploading(ui: &Ui, t: &Theme) -> AnyView {
    let (words, muted) = (ui.t("message.uploading"), t.text_muted);
    boxed(
        Row::new()
            .gap(space::xs())
            .align(Align::Center)
            .child(
                LoadingSpinner::new()
                    .size(size::glyph_small())
                    .name(words.clone()),
            )
            .child(
                Text::new(words)
                    .size(text::caption())
                    .reactive_attr(Attribute::Color, move || muted),
            ),
    )
}

/// What a message says, in one line of plain words: for a quote and for a question about it.
pub(super) fn body_words(ui: &Ui, body: &TimelineBody) -> String {
    match body {
        TimelineBody::Text(words) => words.clone(),
        TimelineBody::Rich(rich) => rich.plain.clone(),
        TimelineBody::File(file) | TimelineBody::Image(file) | TimelineBody::Sticker(file) => {
            file.name.clone()
        }
        TimelineBody::Location(location) => super::location::words(ui, location),
        TimelineBody::Audio(audio) => audio.file.name.clone(),
        TimelineBody::Video(video) => video.file.name.clone(),
        TimelineBody::Encrypted => ui.t("timeline.undecryptable"),
        TimelineBody::Notice(words) => ui.m(words),
        TimelineBody::Poll(poll) => ui.f("poll.line", &[("question", &poll.question)]),
        TimelineBody::Other(kind) => other_words(ui, kind),
    }
}

/// The line of a message gacast cannot show. An event or message type gacast does not know
/// says so in one sentence: "Unsupported message type: unsupported event" said it twice. A
/// deleted message is no type at all: it says it was deleted.
pub(super) fn other_words(ui: &Ui, kind: &gacast_core::Message) -> String {
    if kind.id() == "timeline.kind.deleted" {
        ui.m(kind)
    } else if matches!(
        kind.id(),
        "timeline.kind.unsupported_event" | "timeline.kind.unsupported_message"
    ) {
        ui.t("timeline.unsupported")
    } else {
        ui.f("timeline.unknown_kind", &[("kind", &ui.m(kind))])
    }
}

/// The button that shows the actions of a message and hides them again. It is the way to
/// them without a pointer, so every row has it. It shows no picture until the actions are
/// open: the keyboard's focus ring and its tooltip say where it is.
fn more_button(ui: &Ui, t: &Theme, item: &TimelineItem, shown: bool) -> AnyView {
    let (toggle_ui, toggle_id) = (ui.clone(), item.id.clone());
    // The text color of every icon button of the bar. Alone and unseen, it waits for the
    // keyboard.
    let ink = if shown { t.text } else { crate::theme::CLEAR };
    // The dots, opened or not: the menu under the bar shows that it is open, and a close
    // mark in a bar of actions read as one more action.
    let glyph = MdIcon::outlined("more_horiz", outlined::ICON_MORE_HORIZ);
    if shown && ui.message_actions_open(&item.id) {
        // Open, it has the fill and the accent of a header button whose panel is open, so it
        // is plain which button the menu belongs to.
        let (edge, high) = (
            crate::theme::message_action(),
            crate::theme::message_bar_h(),
        );
        return boxed(
            Stack::new()
                .size(edge, high)
                .child(
                    Panel::new()
                        .width(edge)
                        .height(high)
                        .no_outline()
                        .radius(size::ROW_RADIUS)
                        .surface(t.selection),
                )
                .child(small_icon_button(
                    ui.t("message.actions"),
                    glyph,
                    crate::theme::open_ink(t),
                    move || toggle_ui.toggle_message_actions(&toggle_id),
                )),
        );
    }
    if shown {
        return small_icon_button(ui.t("message.actions"), glyph, ink, move || {
            toggle_ui.toggle_message_actions(&toggle_id);
        });
    }
    // Unseen until the keyboard comes to it: then it shows its dots inside the ring, so the
    // ring is not an empty box at the row's end.
    let focused = schnellui::signal::create_signal(false);
    let ink_on = t.text;
    let name = ui.t("message.actions");
    let (edge, high) = (
        crate::theme::message_action(),
        crate::theme::message_bar_h(),
    );
    boxed(
        schnellui::widgets::FocusWithin::new(
            Stack::new()
                .size(edge, high)
                .child(
                    Row::new()
                        .fill()
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .child(
                            glyph
                                .size(crate::theme::message_action_glyph())
                                .color(ink)
                                .reactive_attr(Attribute::Color, move || {
                                    if focused.get() {
                                        ink_on
                                    } else {
                                        crate::theme::CLEAR
                                    }
                                }),
                        ),
                )
                .child(
                    button(name.clone())
                        .icon_only()
                        .tooltip(name)
                        .appearance(ButtonAppearance::Ghost)
                        .width(edge)
                        .height(high)
                        .on_click(move || toggle_ui.toggle_message_actions(&toggle_id)),
                ),
        )
        .on_change(move |inside| focused.set(inside)),
    )
}

/// The kept reference of the first entry of an open message menu, which takes the keyboard
/// when the menu opens.
pub(crate) const MESSAGE_MENU_FIRST: &str = "message-menu-first";

/// The kept reference of More in the actions of the row that shows them, which takes the
/// keyboard back when Escape closes its menu.
pub(crate) const MESSAGE_MORE: &str = "message-more";

/// A layer over the box it is a child of. It takes no place there, so what lies under it
/// keeps its size, and it is nothing to click on itself: only `child` takes the pointer.
/// The layer starts `up` above the top of its parent and is `height` tall, or as tall as
/// the parent with no height. `child` sits at the layer's right end, or its left end with
/// `left`, at its top or its bottom.
pub(super) struct Layer {
    pub up: f32,
    pub height: Option<f32>,
    pub bottom: bool,
    pub left: bool,
    /// The overlay level it is drawn and hit at, before the rest of the window and its
    /// tooltip controls, for a layer that lies on a neighbour. `None` keeps it in the flow's
    /// order.
    pub level: Option<u8>,
    /// Draws the layer lower, at the top of what the list shows, when the list's edge cuts
    /// off its top, as far as its parent's bottom. The actions over a row partly under the
    /// room's header came out as a sliver of their foot. The list does not scroll for them:
    /// content moving under the pointer is a surprise. Give the layer a `height`: one as
    /// tall as its parent has no room to slide.
    pub top_in_view: bool,
    pub child: AnyView,
}

impl View for Layer {
    fn build(
        self: Box<Self>,
        ctx: &mut schnellui::widgets::BuildCtx,
        parent: Option<schnellui::scene::WidgetId>,
    ) -> schnellui::scene::WidgetId {
        use schnellui::layout::{Container, ContainerStyle};
        let layer = ctx.scene.insert(schnellui::scene::WidgetKind::Row, parent);
        let mut style = ContainerStyle::new(Container::Row);
        style.fill = true;
        style.height = self.height;
        style.justify = if self.left {
            Justify::Start
        } else {
            Justify::End
        };
        style.align = if self.bottom {
            Align::End
        } else {
            Align::Start
        };
        // Out of the parent's flow, from its left edge.
        style.anchor = Some(schnellui::scene::Point {
            x: space::none(),
            y: -self.up,
        });
        // The layer is where its parent is. Nothing has to move it back into view.
        style.keep_in_view = false;
        ctx.layout.set_container(layer, style);
        if let Some(level) = self.level {
            ctx.scene.set_overlay_level(layer, level);
        }
        if self.top_in_view {
            ctx.scene.set_top_in_view(layer);
        }
        self.child.build(ctx, Some(layer));
        layer
    }
}

/// The actions of a message, floating over the top right corner of its row, half above it,
/// so they do not lie on the row's first line. They show on the row
/// under the pointer and on the row whose button opened them with the keyboard, so a room
/// full of messages is not a room full of buttons. What a message cannot do is not offered:
/// only a message the server has takes a reaction or an answer, and only an own one can be
/// changed or deleted. React swaps the actions for the quick reactions, in the same place.
/// One message has them at a time.
///
/// The bar holds the everyday actions as icons: React, Reply, Reply in thread and Edit. More
/// opens a menu under it whose entries say what they do in words: Copy, Forward, Pin, Report
/// and Delete. A strip of nine bare icons made the rarer ones a guess.
/// With `menu_up` the menu opens above the bar instead, for a row near the timeline's end,
/// where a menu under it would run past the list's bottom edge.
pub(super) fn toolbar(
    ui: &Ui,
    t: &Theme,
    item: &TimelineItem,
    hovered: bool,
    menu_up: bool,
) -> AnyView {
    let remote = item.is_remote();
    // Copy takes the words of a location too. Forward does not: core forwards only
    // texts, files and pictures.
    let has_words = matches!(
        item.body,
        TimelineBody::Text(_)
            | TimelineBody::Rich(_)
            | TimelineBody::File(_)
            | TimelineBody::Image(_)
            | TimelineBody::Location(_)
            | TimelineBody::Audio(_)
            | TimelineBody::Video(_)
    );
    let can_forward = has_words && !matches!(item.body, TimelineBody::Location(_));
    // A change to the room takes no reaction and no answer.
    if matches!(item.body, TimelineBody::Notice(_)) || (!remote && !has_words) {
        // Nothing to do with it yet.
        return boxed(Column::new());
    }
    if remote && ui.reaction_picker_open(&item.id) {
        return quick_reactions(ui, t, item);
    }
    let open = ui.message_actions_open(&item.id);
    if !open && !hovered && ui.emoji_open() {
        // The emoji picker lies on the rows. A button nobody sees must not sit under it.
        return boxed(Column::new());
    }
    if !open && !hovered {
        return more_button(ui, t, item, false);
    }
    let mut row = Row::new().align(Align::Center);
    if remote {
        let (react_ui, react_id) = (ui.clone(), item.id.clone());
        let (reply_ui, reply_id) = (ui.clone(), item.id.clone());
        let (thread_ui, thread_id) = (ui.clone(), item.id.clone());
        row = row
            .child(small_icon_button(
                ui.t("message.react"),
                MdIcon::outlined("add_reaction", outlined::ICON_ADD_REACTION),
                t.text,
                move || react_ui.toggle_reaction_picker(&react_id),
            ))
            .child(small_icon_button(
                ui.t("message.reply"),
                MdIcon::outlined("reply", outlined::ICON_REPLY),
                t.text,
                move || reply_ui.begin_reply(&reply_id),
            ))
            .child(small_icon_button(
                ui.t("thread.reply_in_thread"),
                MdIcon::outlined("forum", outlined::ICON_FORUM),
                t.text,
                move || thread_ui.reply_in_thread(&thread_id),
            ));
    }
    if item.can_edit {
        let (edit_ui, edit_id) = (ui.clone(), item.id.clone());
        row = row.child(small_icon_button(
            ui.t("message.edit"),
            MdIcon::outlined("edit", outlined::ICON_EDIT),
            t.text,
            move || edit_ui.begin_edit(&edit_id),
        ));
    }
    // More stays in its place at the end, opened or under the pointer, and keeps the
    // keyboard: it closes the menu again, and so does Escape.
    row = row.child(if hovered {
        boxed(crate::ui::AnyViewRef::new(
            ui.kept_ref(MESSAGE_MORE),
            more_button(ui, t, item, true),
        ))
    } else {
        more_button(ui, t, item, true)
    });
    let bar = floating(t, row, ui.t("message.actions"));
    if !open {
        return bar;
    }
    // The menu under the bar, its right edge on the bar's.
    let mut entries: Vec<AnyView> = Vec::new();
    if has_words {
        let (copy_ui, copy_id) = (ui.clone(), item.id.clone());
        entries.push(menu_entry(
            ui.t("message.copy"),
            MdIcon::outlined("content_copy", outlined::ICON_CONTENT_COPY),
            t.text,
            move || copy_ui.copy_message(&copy_id),
        ));
    }
    // A picture or a video that is on the server opens bigger from the menu too, for the
    // keyboard: the button under it is one of many stops in the row.
    // A covered spoiler is revealed first, by a click on its cover.
    let shown = match &item.body {
        TimelineBody::Image(file) => file.media.is_some() && !ui.media_covered(&item.id, file),
        TimelineBody::Video(video) => {
            video.file.media.is_some() && !ui.media_covered(&item.id, &video.file)
        }
        _ => false,
    };
    if shown {
        let (enlarge_ui, enlarge_id) = (ui.clone(), item.id.clone());
        entries.push(menu_entry(
            ui.t("message.enlarge"),
            MdIcon::outlined("open_in_full", outlined::ICON_OPEN_IN_FULL),
            t.text,
            move || enlarge_ui.enlarge_media(&enlarge_id),
        ));
    }
    if remote && can_forward {
        let (forward_ui, forward_id) = (ui.clone(), item.id.clone());
        entries.push(menu_entry(
            ui.t("message.forward"),
            MdIcon::outlined("forward", outlined::ICON_FORWARD),
            t.text,
            move || forward_ui.open_forward(&forward_id),
        ));
    }
    if let Some(event) = item.event_id.as_ref().filter(|_| remote && ui.can_pin()) {
        let (pin_ui, pin_id) = (ui.clone(), item.id.clone());
        let (name, glyph) = if ui.is_pinned(event) {
            (
                ui.t("message.unpin"),
                MdIcon::outlined("keep_off", outlined::ICON_KEEP_OFF),
            )
        } else {
            (
                ui.t("message.pin"),
                MdIcon::outlined("push_pin", outlined::ICON_PUSH_PIN),
            )
        };
        entries.push(menu_entry(name, glyph, t.text, move || {
            pin_ui.toggle_pin(&pin_id);
        }));
    }
    let mut last: Vec<AnyView> = Vec::new();
    if remote && !item.own && item.event_id.is_some() {
        let (report_ui, report_id) = (ui.clone(), item.id.clone());
        last.push(menu_entry(
            ui.t("message.report"),
            MdIcon::outlined("flag", outlined::ICON_FLAG),
            t.text,
            move || report_ui.open_report_message(&report_id),
        ));
    }
    if item.own && remote {
        let (delete_ui, delete_id) = (ui.clone(), item.id.clone());
        // In the attention color, as every action that takes something away is.
        last.push(menu_entry(
            ui.t("message.delete"),
            MdIcon::outlined("delete", outlined::ICON_DELETE),
            t.attention,
            move || delete_ui.ask_delete_message(&delete_id),
        ));
    }
    let mut menu = Column::new().align(Align::Stretch);
    // The first entry carries a kept reference: opening the menu hands it the keyboard, as a
    // menu does, so Enter on More and then Enter again copies.
    let first_kept = |entry: AnyView| -> AnyView {
        boxed(crate::ui::AnyViewRef::new(
            ui.kept_ref(MESSAGE_MENU_FIRST),
            entry,
        ))
    };
    let any_first = !entries.is_empty();
    for (at, entry) in entries.into_iter().enumerate() {
        menu = menu.child(if at == 0 { first_kept(entry) } else { entry });
    }
    // Report and Delete are of another kind: a rule keeps them apart, so a reach for Copy
    // does not land on them.
    if any_first && !last.is_empty() {
        menu = menu.child(
            Pad::insets(schnellui::layout::EdgeInsets {
                top: space::xs(),
                bottom: space::xs(),
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(schnellui::widgets::Divider::new()),
        );
    }
    for (at, entry) in last.into_iter().enumerate() {
        menu = menu.child(if at == 0 && !any_first {
            first_kept(entry)
        } else {
            entry
        });
    }
    let menu = with_label(
        with_role(
            Panel::new()
                .padding(space::xs())
                .radius(size::ROW_RADIUS)
                .outline(t.outline)
                .surface(t.surface)
                .shadow()
                .child(menu),
            Role::Menu,
        ),
        ui.t("message.more_menu"),
    );
    let column = Column::new().align(Align::End).gap(space::xs());
    boxed(if menu_up {
        column.child(menu).child(bar)
    } else {
        column.child(bar).child(menu)
    })
}

/// One entry of a message's menu: an icon and the words of what it does, the whole row one
/// button named by the words.
fn menu_entry(
    name: String,
    glyph: MdIcon,
    ink: Color,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    let (width, height) = (crate::theme::message_menu(), crate::theme::menu_row());
    boxed(
        Stack::new()
            .size(width, height)
            .child(
                Row::new()
                    .fill()
                    .gap(space::s())
                    .align(Align::Center)
                    .child(Column::new().width(space::xs()))
                    .child(glyph.size(size::glyph_small()).color(ink))
                    .child(
                        Text::new(name.clone())
                            .size(text::control())
                            .reactive_attr(Attribute::Color, move || ink),
                    ),
            )
            .child(
                button(name)
                    .icon_only()
                    .appearance(ButtonAppearance::Ghost)
                    .width(width)
                    .height(height)
                    .on_click(on_click),
            ),
    )
}

/// A thin upright rule with a gap on each side, between actions of another kind.
pub(super) fn action_rule(t: &Theme) -> AnyView {
    let rule = t.separator;
    boxed(
        Row::new()
            .align(Align::Center)
            .child(Column::new().width(space::xs()))
            .child(
                Panel::new()
                    .width(size::HAIRLINE)
                    .height(size::glyph_small())
                    .no_outline()
                    .radius(space::none())
                    .surface(rule),
            )
            .child(Column::new().width(space::xs())),
    )
}

/// The box of the floating actions and of the quick reactions, with its name.
fn floating(t: &Theme, row: Row, name: String) -> AnyView {
    boxed(with_label(
        with_role(
            Panel::new()
                .padding(space::none())
                .radius(size::ROW_RADIUS)
                .outline(t.outline)
                .surface(t.surface)
                .shadow()
                .child(row),
            Role::Group,
        ),
        name,
    ))
}

/// The quick reactions, where the actions were: one click reacts and closes them. Escape
/// closes them without a reaction, and so does the pointer leaving the row.
fn quick_reactions(ui: &Ui, t: &Theme, item: &TimelineItem) -> AnyView {
    let mut row = Row::new().align(Align::Center);
    for known in crate::reactions::FREQUENT {
        let emoji = ui.t(&format!("reaction.emoji.{}", known.id));
        let own = item
            .reactions
            .iter()
            .any(|r| r.own && crate::reactions::known(&r.key) == Some(known));
        let (pick_ui, pick_id) = (ui.clone(), item.id.clone());
        row = row.child(emoji_button(
            t,
            ui.f("reaction.pick", &[("emoji", &emoji)]),
            known.key,
            own,
            move || pick_ui.react(&pick_id, known.key),
        ));
    }
    // The last one opens the emoji picker, for a reaction that is not among these.
    let (more_ui, more_id) = (ui.clone(), item.id.clone());
    row = row.child(glyph_button_rect(
        (size::EMOJI_PICK, crate::theme::message_bar_h()),
        size::glyph_nav(),
        ui.t("reaction.more"),
        MdIcon::outlined("add", outlined::ICON_ADD),
        t.text,
        move || more_ui.pick_reaction(&more_id),
    ));
    floating(t, row, ui.t("reaction.picker"))
}

/// The message a reply answers, above the reply: a tinted card with a rule in the color of
/// the answered person, their name and the start of what they wrote.
pub(super) fn quote(ui: &Ui, t: &Theme, reply: &ReplyTo) -> AnyView {
    // The words of a loaded message read as words. The line that says there are none is
    // quieter.
    let (ink, name_ink) = match &reply.quoted {
        Some(quoted) => (t.text, crate::theme::sender_ink(t, quoted.sender.as_str())),
        None => (t.text_muted, t.text),
    };
    let (rule, name, words) = match &reply.quoted {
        Some(quoted) => {
            let name = quoted
                .sender_name
                .clone()
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| quoted.sender.as_str().to_owned());
            let words = match &quoted.body {
                TimelineBody::Rich(rich) if rich.kind == TextKind::Emote => {
                    ui.emote_line(&name, &rich.plain)
                }
                body => body_words(ui, body),
            };
            (
                crate::theme::avatar_tint(t, quoted.sender.as_str()),
                name,
                words,
            )
        }
        None => (t.outline, String::new(), ui.t("message.quote_missing")),
    };
    let mut lines = Column::new().align(Align::Start);
    if name.is_empty() {
        // Nothing to name: no link either.
    } else if ui.message_loaded(&reply.event_id) {
        // The name of a loaded message is a link: a click scrolls to that message.
        let (show_ui, event) = (ui.clone(), reply.event_id.clone());
        // In the color the person has over their own messages.
        lines = lines.child(schnellui::widgets::ThemeProvider::new(
            Theme {
                accent: name_ink,
                ..*t
            },
            crate::views::common::inline_button(ui.t("message.quote_show"))
                .display(name)
                .tooltip(ui.t("message.quote_show"))
                .appearance(ButtonAppearance::Link)
                .text_size(text::caption())
                .on_click(move || {
                    show_ui.show_message(&event);
                }),
        ));
    } else {
        lines = lines.child(
            Text::new(name)
                .size(text::caption())
                .bold()
                .reactive_attr(Attribute::Color, move || name_ink),
        );
    }
    lines = lines.child(if reply.quoted.is_some() {
        boxed(
            Text::new(words)
                .size(text::caption())
                .wrap(WrapMode::Word)
                .reactive_attr(Attribute::Color, move || ink),
        )
    } else {
        // No words to show: the reply mark and a quiet line say that this answers a message
        // which is not on this device, so the card does not read as an empty box. A link
        // after it fetches the message and scrolls there.
        let (jump_ui, event) = (ui.clone(), reply.event_id.clone());
        boxed(
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .child(note(
                    MdIcon::outlined("reply", outlined::ICON_REPLY),
                    words,
                    ink,
                ))
                .child(
                    crate::views::common::inline_button(ui.t("message.quote_load"))
                        .tooltip(ui.t("message.quote_show"))
                        .appearance(ButtonAppearance::Link)
                        .text_size(text::caption())
                        // A target as tall as a small button, not the caption's line.
                        .height(crate::theme::link_target())
                        .on_click(move || jump_ui.jump_to(&event)),
                ),
        )
    });
    // The card is as wide as its words and gives way in a narrow pane.
    let card = Panel::new()
        .padding(space::none())
        .radius(size::ROW_RADIUS)
        .outline(crate::theme::chip_edge(t, t.surface_muted))
        .surface(t.surface_muted)
        .child(
            Row::new()
                .align(Align::Stretch)
                .child(
                    Panel::new()
                        .width(size::QUOTE_RULE)
                        .no_outline()
                        .surface(rule),
                )
                .child(
                    Flex::new()
                        .shrink(SHRINK)
                        .min_width(space::none())
                        .child(Pad::all(space::s()).child(lines)),
                ),
        );
    boxed(
        Row::new().child(
            Flex::new()
                .shrink(SHRINK)
                .min_width(space::none())
                .child(card),
        ),
    )
}

/// The name of a reaction's emoji: the catalog's for one the app can draw, else the key.
fn emoji_name(ui: &Ui, key: &str) -> String {
    crate::reactions::known(key).map_or_else(
        || key.to_owned(),
        |known| ui.t(&format!("reaction.emoji.{}", known.id)),
    )
}

/// One reaction: its picture and how many reacted with it. The user's own has the selection
/// fill and an accent outline. A click adds the user's reaction or takes it back.
fn pill(ui: &Ui, t: &Theme, id: &TimelineId, reaction: &Reaction) -> AnyView {
    let emoji = emoji_name(ui, &reaction.key);
    let name = ui.f(
        "reaction.name",
        &[("emoji", &emoji), ("count", &reaction.count)],
    );
    let who = ui.f(
        "reaction.who",
        &[
            ("names", &ui.reactor_names(&reaction.senders)),
            ("emoji", &emoji),
        ],
    );
    // The key itself: an emoji, or the few letters somebody reacted with. Letters are set
    // like the count beside them, in a pill wide enough for them, so they read as a
    // reaction somebody typed and not as a picture that failed to draw.
    let (face, width) = match crate::reactions::letters(&reaction.key) {
        Some(count) => (
            Text::new(reaction.key.clone()).size(text::caption()).bold(),
            size::reaction_w(count),
        ),
        None => (
            Text::new(reaction.key.clone()).size(text::body()),
            size::REACTION,
        ),
    };
    let chip = Panel::new()
        .padding(space::none())
        .width(width)
        .height(size::MESSAGE_ACTION)
        .radius(size::ROW_RADIUS);
    // The user's own pill is the strongest on any row: the selection fill, an accent edge and
    // the count in the accent. The others stand on the plain surface, so on a tinted row (the
    // one the composer answers) they do not outshine it.
    let (chip, count_ink) = if reaction.own {
        (
            chip.outline(t.accent)
                .frame(crate::theme::OWN_REACTION_EDGE)
                .surface(t.selection),
            crate::theme::open_ink(t),
        )
    } else {
        // The outline of a control, not a card's separator: the pill is a toggle, and in the
        // separator's grey its edge hardly showed on the page.
        (chip.outline(t.outline).surface(t.surface), t.text)
    };
    let (click_ui, click_id, key) = (ui.clone(), id.clone(), reaction.key.clone());
    boxed(
        Stack::new()
            .size(width, size::MESSAGE_ACTION)
            .child(
                chip.child(
                    Row::new()
                        .fill()
                        .gap(space::xs())
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .child(face)
                        .child(
                            Text::new(reaction.count.to_string())
                                .size(text::caption())
                                .bold()
                                .reactive_attr(Attribute::Color, move || count_ink),
                        ),
                ),
            )
            .child(
                button(name)
                    .icon_only()
                    .tooltip(who)
                    .appearance(ButtonAppearance::Ghost)
                    .width(width)
                    .height(size::MESSAGE_ACTION)
                    .on_click(move || click_ui.react(&click_id, &key)),
            ),
    )
}

/// The reactions under a message, and a button that opens the quick reactions for one more.
/// Nothing for a message nobody reacted to: its quick reactions open from the actions.
pub(super) fn reactions(ui: &Ui, t: &Theme, item: &TimelineItem) -> Option<AnyView> {
    if item.reactions.is_empty() {
        return None;
    }
    let mut row = Row::new().gap(space::xs()).align(Align::Center).wrap();
    for reaction in &item.reactions {
        row = row.child(pill(ui, t, &item.id, reaction));
    }
    if item.is_remote() {
        let (more_ui, more_id) = (ui.clone(), item.id.clone());
        row = row.child(add_reaction(ui, t, move || {
            more_ui.toggle_reaction_picker(&more_id);
        }));
    }
    Some(boxed(row))
}

/// The button after the reactions that opens the quick reactions: a chip as tall as the
/// reactions and edged like them, so it reads as a target of their size and not as a stray
/// icon at the end of the line.
fn add_reaction(ui: &Ui, t: &Theme, on_click: impl FnMut() + 'static) -> AnyView {
    let name = ui.t("message.react");
    let edge = size::MESSAGE_ACTION;
    boxed(
        Stack::new()
            .size(edge, edge)
            .child(
                Panel::new()
                    .padding(space::none())
                    .width(edge)
                    .height(edge)
                    .radius(size::ROW_RADIUS)
                    .outline(t.outline)
                    .surface(t.surface)
                    .child(
                        Row::new()
                            .fill()
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .child(
                                MdIcon::outlined("add_reaction", outlined::ICON_ADD_REACTION)
                                    .size(size::glyph_small())
                                    .color(t.text_muted),
                            ),
                    ),
            )
            .child(
                button(name.clone())
                    .icon_only()
                    .tooltip(name)
                    .appearance(ButtonAppearance::Ghost)
                    .width(edge)
                    .height(edge)
                    .on_click(on_click),
            ),
    )
}

/// Small avatars at the end of a message for the other members whose read receipt is on it:
/// the last message each of them read. Nothing when no one else stopped here.
pub(super) fn receipts(ui: &Ui, t: &Theme, item: &TimelineItem) -> Option<AnyView> {
    let me = ui.with_state(|s| s.active_account.as_ref().map(|a| a.as_str().to_owned()));
    let readers: Vec<_> = item
        .read_by
        .iter()
        .filter(|r| Some(r.user.as_str()) != me.as_deref())
        // The sender has read their own message: a face that says so tells nobody anything.
        .filter(|r| r.user != item.sender)
        .collect();
    if readers.is_empty() {
        return None;
    }
    // The name each receipt came with, as its face has it: a reader the room's member list
    // does not hold yet was named by its Matrix ID.
    let names = readers
        .iter()
        .map(|r| {
            r.name
                .clone()
                .unwrap_or_else(|| ui.reactor_names(std::slice::from_ref(&r.user)))
        })
        .collect::<Vec<_>>()
        .join(", ");
    // The faces overlap in a short stack, each in a ring of the page, as chats show who
    // read: side by side with gaps they read as a row of separate marks.
    let shown: Vec<_> = readers.iter().take(size::RECEIPTS_SHOWN).collect();
    let disc = crate::theme::receipt_disc();
    let mut stack = Stack::new().size(crate::theme::receipt_stack(shown.len()), disc);
    for (at, reader) in shown.iter().enumerate() {
        let name = reader
            .name
            .clone()
            .unwrap_or_else(|| ui.reactor_names(std::slice::from_ref(&reader.user)));
        stack = stack.child(
            Pad::insets(schnellui::layout::EdgeInsets {
                left: crate::theme::receipt_step() * at as f32,
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(
                Panel::new()
                    .width(disc)
                    .height(disc)
                    .padding(size::RING_WIDTH)
                    .radius(size::ROUND)
                    .no_outline()
                    .surface(t.page)
                    .child(super::common::face(
                        t,
                        ui.person_pixels(&reader.user).as_ref(),
                        reader.user.as_str(),
                        &name,
                        size::RECEIPT_AVATAR,
                    )),
            ),
        );
    }
    let mut row = Row::new()
        .gap(space::xs())
        .align(Align::Center)
        .child(stack);
    if let Some(more) = readers
        .len()
        .checked_sub(size::RECEIPTS_SHOWN)
        .filter(|n| *n > 0)
    {
        let color = t.text_muted;
        row = row.child(
            Text::new(ui.f("receipts.more", &[("count", &more)]))
                .size(text::caption())
                .reactive_attr(Attribute::Color, move || color),
        );
    }
    let label = ui.f("receipts.read_by", &[("names", &names)]);
    // Air before the scrollbar's strip, so the faces do not read as marks on it.
    Some(boxed(with_label(
        with_role(
            Pad::insets(schnellui::layout::EdgeInsets {
                right: space::s(),
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(row),
            Role::Image,
        ),
        label,
    )))
}

/// The "(edited)" of a message whose sender changed it, a link that opens the edit
/// history of the message `id`.
pub(super) fn edited(ui: &Ui, id: &TimelineId) -> AnyView {
    let (open_ui, id) = (ui.clone(), id.clone());
    let (words, tip) = (ui.t("message.edited"), ui.t("edit_history.title"));
    // In the time's grey and plain weight, as a quiet note beside it: as a bold blue link it
    // was louder than the time and the name. It still opens the history, and its tooltip
    // says so.
    boxed(super::common::themed(move |t| {
        boxed(schnellui::widgets::ThemeProvider::new(
            Theme {
                text: t.text_muted,
                ..*t
            },
            inline_button(words)
                .appearance(ButtonAppearance::Ghost)
                // A hairline, not none: none keeps the button's own side room, which put
                // the word twice the name's gap away from the time.
                .side_pad(size::HAIRLINE)
                .text_size(text::caption())
                .tooltip(tip)
                .on_click(move || open_ui.open_edit_history(&id)),
        ))
    }))
}

/// An edit, delete or reaction of the user that is on its way, or that failed with the
/// reason and a button that drops the line.
pub(super) fn op_line(ui: &Ui, t: &Theme, item: &TimelineItem) -> Option<AnyView> {
    let op = ui.item_op(&item.id)?;
    let Some(error) = &op.error else {
        let words = ui.t(match op.kind {
            ItemOpKind::Edit => "message.saving_edit",
            ItemOpKind::Delete => "message.deleting",
            ItemOpKind::React => "message.reacting",
            ItemOpKind::Vote => "poll.voting",
            ItemOpKind::EndPoll => "poll.ending",
        });
        return Some(note(
            MdIcon::outlined("schedule", outlined::ICON_SCHEDULE),
            words,
            t.text_muted,
        ));
    };
    let color = t.attention;
    let what = ui.t(match op.kind {
        ItemOpKind::Edit => "message.edit_failed",
        ItemOpKind::Delete => "message.delete_failed",
        ItemOpKind::React => "message.react_failed",
        ItemOpKind::Vote => "poll.vote_failed",
        ItemOpKind::EndPoll => "poll.end_failed",
    });
    let why = ui.m(error);
    // One line at the size of a note: what failed and why, and a word that drops it.
    let words = if why.trim().is_empty() {
        what
    } else {
        ui.f(
            "message.reasoned",
            &[("what", &what), ("why", &sentence(&why))],
        )
    };
    let (dismiss_ui, dismiss_id) = (ui.clone(), item.id.clone());
    Some(failure_chip(
        t,
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(
                Flex::new()
                    .shrink(SHRINK)
                    .min_width(space::none())
                    .child(note(
                        MdIcon::outlined("error", outlined::ICON_ERROR),
                        words,
                        color,
                    )),
            )
            .child(
                inline_button(ui.t("message.dismiss"))
                    .appearance(ButtonAppearance::Link)
                    .text_size(text::caption())
                    .on_click(move || dismiss_ui.dismiss_item_error(&dismiss_id)),
            ),
    ))
}

/// `rich` with the ground of its code blocks: the muted surface, and in high contrast the grey
/// of an inline code chip, since the muted surface there is a near-black block on the black page.
fn code_ground(t: &Theme, rich: schnellui::widgets::RichText) -> AnyView {
    if crate::theme::is_high_contrast(t) {
        let ground = Theme {
            surface_muted: crate::theme::code_chip(t),
            ..*t
        };
        boxed(schnellui::widgets::ThemeProvider::new(ground, rich))
    } else {
        boxed(rich)
    }
}

/// A failure under a message on a thin red tint, as wide as its words: bare red words under
/// a message read as part of what was said.
pub(super) fn failure_chip(t: &Theme, line: impl View) -> AnyView {
    boxed(
        Row::new().child(
            Flex::new().shrink(SHRINK).min_width(space::none()).child(
                Panel::new()
                    .insets(schnellui::layout::EdgeInsets {
                        left: space::s(),
                        right: space::s(),
                        top: space::xs(),
                        bottom: space::xs(),
                    })
                    .radius(size::ROW_RADIUS)
                    .outline(crate::theme::chip_edge(t, crate::theme::composer_notice(t)))
                    .surface(crate::theme::composer_notice(t))
                    .child(line),
            ),
        ),
    )
}

/// Where saving the attachment of `item` is, in words. Nothing before the first save.
pub(super) fn save_note(ui: &Ui, t: &Theme, item: &TimelineItem) -> Option<AnyView> {
    Some(match ui.save_state(&item.id)? {
        SaveState::Saving => note(
            MdIcon::outlined("schedule", outlined::ICON_SCHEDULE),
            ui.t("message.saving"),
            t.text_muted,
        ),
        // A long path loses its middle on screen and keeps its start and the file's name.
        // A screen reader gets all of it.
        // A copy button after the path, as every address has, so the file is found from a
        // file manager or a terminal, and Show in folder, which opens the file manager there
        // with the file selected. A failure of either reads under the path.
        SaveState::Saved(path) => {
            let short = crate::ui::short_path(&path, size::SAVED_PATH);
            let slot = super::login::copy_slot();
            boxed(
                Column::new()
                    .align(Align::Start)
                    .child(
                        Row::new()
                            .gap(space::xs())
                            .align(Align::Center)
                            .child(with_label(
                                note(
                                    MdIcon::outlined("check_circle", outlined::ICON_CHECK_CIRCLE),
                                    ui.f("message.saved", &[("path", &short)]),
                                    t.positive,
                                ),
                                ui.f("message.saved", &[("path", &path)]),
                            ))
                            // A button of the file card's save button size with the caption's
                            // small glyph: the line is a caption.
                            .child({
                                let (copy_ui, copied, mine) =
                                    (ui.clone(), path.clone(), slot.clone());
                                glyph_button(
                                    size::MESSAGE_ACTION,
                                    size::glyph_small(),
                                    ui.t("copy.path"),
                                    MdIcon::outlined("content_copy", outlined::ICON_CONTENT_COPY),
                                    // The text color of every icon button.
                                    t.text,
                                    move || {
                                        mine.set(0);
                                        copy_ui.copy_text(&copied);
                                    },
                                )
                            })
                            .child({
                                let (show_ui, shown, mine) =
                                    (ui.clone(), path.clone(), slot.clone());
                                glyph_button(
                                    size::MESSAGE_ACTION,
                                    size::glyph_small(),
                                    ui.t("message.show_in_folder"),
                                    MdIcon::outlined("folder_open", outlined::ICON_FOLDER_OPEN),
                                    t.text,
                                    move || {
                                        mine.set(0);
                                        show_ui.show_in_folder(&shown);
                                    },
                                )
                            }),
                    )
                    .child(super::login::copy_note(ui, t, &slot, 0)),
            )
        }
        SaveState::Failed(why) => {
            let (what, why) = (ui.t("message.save_failed"), ui.m(&why));
            let words = if why.trim().is_empty() {
                what
            } else {
                ui.f(
                    "message.reasoned",
                    &[("what", &what), ("why", &sentence(&why))],
                )
            };
            note(
                MdIcon::outlined("error", outlined::ICON_ERROR),
                words,
                t.attention,
            )
        }
    })
}

/// The button that writes the attachment of `item` to the Downloads folder.
pub(super) fn save_button(ui: &Ui, t: &Theme, item: &TimelineItem, file: &Attachment) -> AnyView {
    let (save_ui, save_id) = (ui.clone(), item.id.clone());
    square_icon_button(
        size::SMALL,
        ui.f("message.save_named", &[("name", &file.name)]),
        MdIcon::outlined("download", outlined::ICON_DOWNLOAD),
        t.text,
        move || save_ui.save_attachment(&save_id),
    )
}

/// The button beside Save that opens a picture or a video bigger, in a dialog over the app.
pub(super) fn enlarge_button(
    ui: &Ui,
    t: &Theme,
    item: &TimelineItem,
    file: &Attachment,
) -> AnyView {
    let (open_ui, open_id) = (ui.clone(), item.id.clone());
    square_icon_button(
        size::SMALL,
        ui.f("message.enlarge_named", &[("name", &file.name)]),
        MdIcon::outlined("open_in_full", outlined::ICON_OPEN_IN_FULL),
        t.text,
        move || open_ui.enlarge_media(&open_id),
    )
}

/// What stands under a picture or a video before Save: Make bigger, or, while it is a covered
/// spoiler, nothing, since the click on the cover shows it first. A revealed spoiler has a
/// button that covers it again, as a click on a shown text spoiler does.
pub(super) fn media_buttons(ui: &Ui, t: &Theme, item: &TimelineItem, file: &Attachment) -> Row {
    let mut row = Row::new().gap(space::xs()).align(Align::Center);
    if ui.media_covered(&item.id, file) {
        return row;
    }
    if file.spoiler {
        let (cover_ui, cover_id) = (ui.clone(), item.id.clone());
        row = row.child(square_icon_button(
            size::SMALL,
            ui.f("message.spoiler_cover", &[("name", &file.name)]),
            MdIcon::outlined("visibility_off", outlined::ICON_VISIBILITY_OFF),
            t.text,
            move || cover_ui.hide_media_spoiler(&cover_id),
        ));
    }
    row.child(enlarge_button(ui, t, item, file))
}

/// A picture or a video its sender marked as a spoiler, covered: a block of its shape in the
/// fill of a hidden text spoiler, with the same hint in its middle. A click on it shows what
/// is under it; it does not open bigger.
pub(super) fn media_cover(
    ui: &Ui,
    t: &Theme,
    item: &TimelineItem,
    file: &Attachment,
    (width, height): (f32, f32),
) -> AnyView {
    let (fill, ink) = crate::theme::spoiler_cover(t);
    let name = ui.f("message.spoiler_show", &[("name", &file.name)]);
    let (show_ui, id) = (ui.clone(), item.id.clone());
    boxed(
        Stack::new()
            .size(width, height)
            .child(
                Panel::new()
                    .width(width)
                    .height(height)
                    .radius(size::ROW_RADIUS)
                    .no_outline()
                    .surface(fill)
                    .child(
                        Row::new()
                            .fill()
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .child(
                                Column::new()
                                    .gap(space::xs())
                                    .align(Align::Center)
                                    .child(
                                        MdIcon::outlined(
                                            "visibility_off",
                                            outlined::ICON_VISIBILITY_OFF,
                                        )
                                        .size(size::glyph())
                                        .color(ink),
                                    )
                                    .child(
                                        Text::new(ui.t("message.spoiler"))
                                            .size(text::caption())
                                            .reactive_attr(Attribute::Color, move || ink),
                                    ),
                            ),
                    ),
            )
            .child(
                button(name.clone())
                    .icon_only()
                    .tooltip(name)
                    .appearance(ButtonAppearance::Ghost)
                    .width(width)
                    .height(height)
                    .on_click(move || show_ui.show_media_spoiler(&id)),
            ),
    )
}

/// The words a sender wrote with a file or a picture, under it.
pub(super) fn caption(file: &Attachment) -> Option<AnyView> {
    let words = file.caption.clone().filter(|c| !c.trim().is_empty())?;
    Some(boxed(
        Text::new(words).size(text::body()).wrap(WrapMode::Word),
    ))
}

/// A file in a message: a card with its name, its size and a button that saves it. An own
/// file that is still on its way to the server says so where the size goes.
pub(super) fn file(ui: &Ui, t: &Theme, item: &TimelineItem, file: &Attachment) -> AnyView {
    let muted = t.text_muted;
    let detail = match (&file.media, file.size) {
        (Some(_), Some(bytes)) => ui.file_size(bytes),
        _ => String::new(),
    };
    let mut words = Column::new().align(Align::Stretch).child(
        Text::new(file.name.clone())
            .size(text::body())
            .wrap(WrapMode::Anywhere),
    );
    if file.media.is_none() {
        words = words.child(uploading(ui, t));
    } else if !detail.is_empty() {
        words = words.child(
            Text::new(detail)
                .size(text::caption())
                .reactive_attr(Attribute::Color, move || muted),
        );
    }
    let mut row = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .child(
            MdIcon::outlined("description", outlined::ICON_DESCRIPTION)
                .size(size::glyph())
                .color(muted),
        )
        .child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(words),
        );
    if file.media.is_some() {
        row = row.child(save_button(ui, t, item, file));
    }
    let mut column = Column::new()
        .gap(space::xs())
        .align(Align::Stretch)
        .child(file_card(t, row));
    if let Some(line) = save_note(ui, t, item) {
        column = column.child(line);
    }
    if let Some(words) = caption(file) {
        column = column.child(words);
    }
    boxed(column)
}

/// A file card without the sender's words under it: a video that cannot play puts why right
/// under the card, above the words.
pub(super) fn uncaptioned(ui: &Ui, t: &Theme, item: &TimelineItem, file: &Attachment) -> AnyView {
    self::file(
        ui,
        t,
        item,
        &Attachment {
            caption: None,
            ..file.clone()
        },
    )
}

/// The frame of a file card around `row`.
fn file_card(t: &Theme, row: Row) -> AnyView {
    boxed(
        // The card has its width and gives way in a pane that is narrower.
        Row::new().child(
            Flex::new()
                .shrink(SHRINK)
                .basis(crate::theme::file_card())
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
    )
}

/// The size a picture of `width` by `height` pixels is drawn at: its own shape, no larger
/// than the most a message gives a picture. A picture with no size gets a square.
fn fit(width: Option<u32>, height: Option<u32>) -> (f32, f32) {
    let (Some(width), Some(height)) = (width.filter(|w| *w > 0), height.filter(|h| *h > 0)) else {
        return (size::IMAGE_UNKNOWN, size::IMAGE_UNKNOWN);
    };
    let (width, height) = (width as f32, height as f32);
    let scale = (size::IMAGE_MAX_W / width)
        .min(size::IMAGE_MAX_H / height)
        .min(size::IMAGE_SCALE_MAX);
    (width * scale, height * scale)
}

/// The place of a picture that is not on screen yet: a box of the picture's shape with the
/// state in words, and what the user can do about it.
pub(super) fn picture_place(
    t: &Theme,
    (width, height): (f32, f32),
    words: String,
    busy: bool,
    more: Option<AnyView>,
) -> AnyView {
    let muted = t.text_muted;
    // A picture that is being sent or fetched turns, one that is not there stands still.
    let mark: AnyView = if busy {
        boxed(
            LoadingSpinner::new()
                .size(size::glyph())
                .name(words.clone()),
        )
    } else {
        boxed(
            MdIcon::outlined("image", outlined::ICON_IMAGE)
                .size(size::glyph())
                .color(muted),
        )
    };
    let mut column = Column::new()
        .gap(space::xs())
        .align(Align::Center)
        .child(mark)
        .child(
            Text::new(words)
                .size(text::caption())
                .reactive_attr(Attribute::Color, move || muted),
        );
    if let Some(more) = more {
        column = column.child(more);
    }
    boxed(
        Panel::new()
            .width(width)
            .height(height)
            .radius(size::ROW_RADIUS)
            .no_outline()
            .surface(t.media)
            .child(
                Row::new()
                    .fill()
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .child(column),
            ),
    )
}

/// The size a sticker of `width` by `height` pixels is drawn at: its own shape within
/// [`size::STICKER_MAX`], never larger than its pixels.
fn fit_sticker(width: Option<u32>, height: Option<u32>) -> (f32, f32) {
    let (Some(width), Some(height)) = (width.filter(|w| *w > 0), height.filter(|h| *h > 0)) else {
        return (size::STICKER_MAX, size::STICKER_MAX);
    };
    let (width, height) = (width as f32, height as f32);
    let scale = (size::STICKER_MAX / width)
        .min(size::STICKER_MAX / height)
        .min(size::IMAGE_SCALE_MAX);
    (width * scale, height * scale)
}

/// A sticker: its picture alone, size-capped, with its body as the accessible name. No file
/// line and no Save: a sticker is a reaction in picture form, not a file.
pub(super) fn sticker(ui: &Ui, t: &Theme, file: &Attachment) -> AnyView {
    let place = fit_sticker(file.width, file.height);
    let name = ui.f("message.sticker", &[("name", &file.name)]);
    match &file.media {
        None => picture_place(t, place, ui.t("message.uploading"), true, None),
        Some(media) => match ui.media_state(media) {
            None => {
                ui.want_media(media);
                picture_place(t, place, ui.t("message.sticker_loading"), true, None)
            }
            Some(MediaState::Loading) => {
                picture_place(t, place, ui.t("message.sticker_loading"), true, None)
            }
            Some(MediaState::Ready(pixels)) => {
                let (width, height) = if file.width.is_some() && file.height.is_some() {
                    place
                } else {
                    fit_sticker(Some(pixels.width), Some(pixels.height))
                };
                // Square corners, as the sticker was drawn: the picture's rounded corners
                // made it look like any photo sent in the room.
                let (rgba, across, down) = crate::pictures::rounded(
                    &pixels.rgba,
                    (pixels.width, pixels.height),
                    (width, height),
                    space::none(),
                );
                boxed(
                    Image::from_rgba(across, down, rgba)
                        .alt(name)
                        .size(width, height),
                )
            }
            Some(MediaState::Failed(why)) => {
                let (retry_ui, retry_media) = (ui.clone(), media.clone());
                let again = boxed(
                    button(ui.t("message.picture_retry"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || retry_ui.retry_media(&retry_media)),
                );
                let mut column =
                    Column::new()
                        .gap(space::xs())
                        .align(Align::Start)
                        .child(picture_place(
                            t,
                            place,
                            ui.t("message.sticker_failed"),
                            false,
                            Some(again),
                        ));
                let why = ui.m(&why);
                if !why.trim().is_empty() {
                    column = column.child(muted_wrapped(t, why));
                }
                boxed(column)
            }
        },
    }
}

/// A picture in a message. The row asks for the pixels the first time it is built, shows a
/// box of the picture's shape until they are there, and says why when they cannot be had.
pub(super) fn image(ui: &Ui, t: &Theme, item: &TimelineItem, file: &Attachment) -> AnyView {
    let place = fit(file.width, file.height);
    // The width the picture is drawn at: the line under it ends at its right edge.
    let mut shown_w = place.0;
    let picture: AnyView = match &file.media {
        None => picture_place(t, place, ui.t("message.uploading"), true, None),
        // The pixels load behind the cover, so the picture is there at once when revealed.
        Some(media) if ui.media_covered(&item.id, file) => {
            if ui.media_state(media).is_none() {
                ui.want_media(media);
            }
            media_cover(ui, t, item, file, place)
        }
        Some(media) => match ui.media_state(media) {
            None => {
                ui.want_media(media);
                picture_place(t, place, ui.t("message.picture_loading"), true, None)
            }
            Some(MediaState::Loading) => {
                picture_place(t, place, ui.t("message.picture_loading"), true, None)
            }
            Some(MediaState::Ready(pixels)) => {
                // A sender that gave no size: the pixels say the shape.
                let (width, height) = if file.width.is_some() && file.height.is_some() {
                    place
                } else {
                    fit(Some(pixels.width), Some(pixels.height))
                };
                shown_w = width;
                // The corners are cut out of the pixels: the picture has the corners of the
                // file card beside it.
                let (rgba, across, down) = crate::pictures::rounded(
                    &pixels.rgba,
                    (pixels.width, pixels.height),
                    (width, height),
                    size::ROW_RADIUS,
                );
                boxed(
                    Image::from_rgba(across, down, rgba)
                        .alt(ui.f("message.picture", &[("name", &file.name)]))
                        .size(width, height),
                )
            }
            Some(MediaState::Failed(why)) => {
                let (retry_ui, retry_media) = (ui.clone(), media.clone());
                let again = boxed(
                    button(ui.t("message.picture_retry"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || retry_ui.retry_media(&retry_media)),
                );
                let (what, why) = (ui.t("message.picture_failed"), ui.m(&why));
                let mut column = Column::new()
                    .gap(space::xs())
                    .align(Align::Start)
                    .child(picture_place(t, place, what, false, Some(again)));
                if !why.trim().is_empty() {
                    column = column.child(muted_wrapped(t, why));
                }
                boxed(column)
            }
        },
    };
    // In the frame a video has, so a picture and a film in the same room look alike.
    let mut column = Column::new()
        .gap(space::xs())
        .align(Align::Start)
        .child(media_frame(t, picture));
    if file.media.is_some() {
        let muted = t.text_muted;
        let detail = match file.size {
            Some(bytes) => ui.f(
                "message.detail",
                &[("name", &file.name), ("size", &ui.file_size(bytes))],
            ),
            None => file.name.clone(),
        };
        // The save button stands at the frame's right edge, where a file card has it.
        column = column.child(
            Row::new()
                .width(shown_w + space::xs() + space::xs())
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
                .child(media_buttons(ui, t, item, file))
                .child(save_button(ui, t, item, file)),
        );
    }
    if let Some(line) = save_note(ui, t, item) {
        column = column.child(line);
    }
    if let Some(words) = caption(file) {
        column = column.child(words);
    }
    boxed(column)
}

/// The card a picture or a video stands in, in a message: a thin line and the muted ground
/// around it. The name, Enlarge and Save follow under it.
pub(super) fn media_frame(t: &Theme, child: impl View + 'static) -> Panel {
    Panel::new()
        .padding(space::xs())
        .radius(size::ROW_RADIUS)
        .outline(t.separator)
        .surface(t.surface_muted)
        .child(child)
}

/// The question before a message is deleted: what goes, and Cancel beside the red Delete.
pub(super) fn delete_dialog(ui: &Ui, t: &Theme, ask: &DeleteAsk) -> AnyView {
    let (cancel_ui, delete_ui, dismiss_ui) = (ui.clone(), ui.clone(), ui.clone());
    let mut body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        .child(body_wrapped(ui.t("message.delete_about")));
    if !ask.excerpt.trim().is_empty() {
        body = body.child(
            Panel::new()
                .padding(space::s())
                .radius(size::ROW_RADIUS)
                .outline(crate::theme::chip_edge(t, t.surface_muted))
                .surface(t.surface_muted)
                .child(
                    Text::new(ask.excerpt.clone())
                        .size(text::body())
                        .wrap(WrapMode::Word),
                ),
        );
    }
    let body = body.child(
        Row::new()
            .width(dialog_body())
            .gap(space::s())
            .child(Spacer::new())
            .child(
                button(ui.t("dialog.cancel"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || cancel_ui.close_delete_message()),
            )
            .child(danger(
                t,
                button(ui.t("message.delete")).on_click(move || delete_ui.confirm_delete_message()),
            )),
    );
    boxed(
        crate::views::common::dialog_shell(ui, t, ui.t("message.delete_title"))
            .child(titled(ui.t("message.delete_title"), body))
            .on_dismiss(move || dismiss_ui.close_delete_message()),
    )
}

/// The link target of a hidden spoiler. Real links are http, https or mailto, so it never
/// meets one.
const SPOILER_TARGET: &str = "gacast-spoiler:";
/// The link target of a shown spoiler: a click covers its words again.
const SPOILER_HIDE: &str = "gacast-spoiler-hide:";

/// A written message with its formatting: blocks, inline styles, links and spoilers. An emote
/// is italic and starts with "* Alice" when `sender` is given; under a name line that names
/// Alice already it is the italic action alone. A notice is in the muted ink, with the Bot tag
/// on its name line (see the timeline's `sender_line`). Links open in the
/// system browser; a hidden spoiler is a link that shows its words.
///
/// A paragraph with pills is a wrapping run of formatted pieces and chips, like
/// [`mention_text`]: the rich text widget draws no fill behind a span. A pill in a heading, a
/// list item or a quote stays in the text, bold, in the attention color when it is the user's
/// and the accent color otherwise.
pub(super) fn rich(
    ui: &Ui,
    t: &Theme,
    item: &TimelineItem,
    body: &RichBody,
    sender: Option<&str>,
) -> AnyView {
    use schnellui::widgets::{
        ListMarker, RichBlock as Block, RichDoc, RichSpan as Span, RichText, SpanStyle,
    };
    let emote = body.kind == TextKind::Emote;
    // A notice, what a bot posts, is in the muted ink, so the people's words stand out from
    // it. Its name line says "Bot", so it does not read as a line of the app's.
    let notice = (body.kind == TextKind::Notice).then_some(t.text_muted);
    let me = my_id(ui);
    let hidden = |span: &RichSpan| span.spoiler.filter(|i| !ui.spoiler_shown(&item.id, *i));
    let spans = |spans: &[RichSpan]| -> Vec<Span> {
        let mut out = Vec::with_capacity(spans.len());
        let mut shown_hidden: Option<u16> = None;
        for (n, span) in spans.iter().enumerate() {
            if let Some(index) = hidden(span) {
                if shown_hidden != Some(index) {
                    shown_hidden = Some(index);
                    // A covered block, not a link: the hint in the page's color on a dark
                    // fill, as a chip in the flow of the words. A light grey fill read as
                    // selected text.
                    let (fill, ink) = crate::theme::spoiler_cover(t);
                    // A no-break space at each end, as a pill has, so the fill stands clear
                    // of the hint's first and last letters.
                    let mut s = Span::new(
                        pill_words(&ui.t("message.spoiler")),
                        SpanStyle {
                            color: Some(ink),
                            background: Some(fill),
                            ..SpanStyle::PLAIN
                        },
                    );
                    s = s.href(format!("{SPOILER_TARGET}{index}"));
                    s.style.underline = false;
                    out.push(s);
                }
                continue;
            }
            shown_hidden = None;
            // A pill is a chip in the flow of the words: a rounded fill behind its bold name,
            // wrapping with the line as a word does.
            let pill = span
                .mention
                .as_ref()
                .map(|target| chip_colors(t, mention_is_mine(target, me.as_ref(), item)));
            // A shown spoiler keeps a faint tint, so it still reads as one, and a click on
            // it covers it again.
            let shown_spoiler = span.spoiler.filter(|_| span.link.is_none());
            // Inline code is a neutral chip, as the code block is: red words read as an error.
            let code = span.style.code.then(|| crate::theme::code_chip(t));
            let style = SpanStyle {
                bold: span.style.bold || pill.is_some(),
                italic: span.style.italic || emote,
                code: span.style.code,
                // The words carry their own stroke (`struck`): the toolkit's line is thinner than
                // a pixel at the body's size and fell between the pixel rows.
                strike: false,
                underline: span.style.underline,
                link: false,
                color: pill
                    .map(|(_, ink)| ink)
                    .or(code.map(|_| t.text))
                    .or(shown_spoiler.map(|_| t.text))
                    .or(notice),
                background: pill
                    .map(|(fill, _)| fill)
                    .or(code)
                    .or(shown_spoiler.map(|_| crate::theme::spoiler_shown(t))),
            };
            let words = if let Some(target) = span.mention.as_ref() {
                pill_words(pill_label(&span.text, target, me.as_ref()))
            } else if span.style.strike {
                crate::theme::struck(&span.text)
            } else {
                span.text.clone()
            };
            let mut s = Span::new(words, style);
            if let Some(link) = &span.link {
                s = s.href(link.clone());
                // A pill's fill already says it can be clicked: no underline on top of it.
                if pill.is_some() {
                    s.style.underline = span.style.underline;
                }
            } else if let Some(index) = shown_spoiler {
                s = s.href(format!("{SPOILER_HIDE}{index}"));
                s.style.underline = span.style.underline;
            }
            // A pill keeps a little air from a comma or a full stop right against it.
            let (before, after) = if pill.is_some() {
                (
                    n.checked_sub(1)
                        .and_then(|p| spans.get(p))
                        .is_some_and(|p| ends_tight(&p.text)),
                    spans
                        .get(n + 1)
                        .is_some_and(|next| starts_tight(&next.text)),
                )
            } else {
                (false, false)
            };
            if before {
                out.push(Span::new(crate::theme::PILL_AIR, SpanStyle::PLAIN));
            }
            out.push(s);
            if after {
                out.push(Span::new(crate::theme::PILL_AIR, SpanStyle::PLAIN));
            }
        }
        out
    };
    let prefix = |text: String| {
        Span::new(
            text,
            SpanStyle {
                italic: true,
                ..SpanStyle::PLAIN
            },
        )
    };
    let view = |doc: RichDoc| -> AnyView {
        let (link_ui, id) = (ui.clone(), item.id.clone());
        code_ground(
            t,
            RichText::new(doc)
                .size(text::body())
                .on_link(move |target| {
                    if let Some(index) = target.strip_prefix(SPOILER_HIDE) {
                        if let Ok(index) = index.parse() {
                            link_ui.hide_spoiler(&id, index);
                        }
                    } else if let Some(index) = target.strip_prefix(SPOILER_TARGET) {
                        if let Ok(index) = index.parse() {
                            link_ui.show_spoiler(&id, index);
                        }
                    } else {
                        (link_ui.inner.opener.borrow())(target);
                    }
                }),
        )
    };
    let mut parts: Vec<AnyView> = Vec::new();
    let mut doc = RichDoc::new();
    let named = sender.filter(|_| emote);
    if let Some(sender) = named
        && !matches!(body.blocks.first(), Some(RichBlock::Paragraph(_)))
    {
        let words = ui.f("message.emote", &[("name", &sender)]);
        doc = doc.block(Block::Paragraph(vec![prefix(words)]));
    }
    for (n, block) in body.blocks.iter().enumerate() {
        let lead = named
            .filter(|_| n == 0)
            .map(|sender| ui.f("message.emote", &[("name", &sender)]));
        let block = match block {
            RichBlock::Paragraph(s) => {
                let mut s = spans(s);
                if let Some(lead) = lead {
                    s.insert(0, prefix(lead + " "));
                }
                Block::Paragraph(s)
            }
            RichBlock::Heading { level, spans: s } => Block::Heading {
                level: *level,
                spans: spans(s),
            },
            RichBlock::Code(code) => Block::CodeBlock {
                language: String::new(),
                lines: code.lines().map(|l| vec![Span::plain(l)]).collect(),
            },
            RichBlock::ListItem {
                depth,
                number,
                spans: s,
            } => Block::ListItem {
                depth: *depth,
                marker: number.map_or(ListMarker::Bullet, ListMarker::Number),
                spans: spans(s),
            },
            RichBlock::Quote(s) => Block::Quote(spans(s)),
        };
        doc = doc.block(block);
    }
    if parts.is_empty() {
        return view(doc);
    }
    if !doc.blocks.is_empty() {
        parts.push(view(doc));
    }
    let mut column = Column::new().align(Align::Stretch).gap(space::xs());
    for part in parts {
        column = column.child(part);
    }
    boxed(column)
}

/// The signed-in user.
fn my_id(ui: &Ui) -> Option<gacast_core::UserId> {
    ui.with_state(|s| s.active_account.clone().map(gacast_core::UserId::from))
}

/// Whether a pill is the user's: it names them, or it is `@room` in a message that mentions
/// them.
fn mention_is_mine(
    target: &gacast_core::MentionTarget,
    me: Option<&gacast_core::UserId>,
    item: &TimelineItem,
) -> bool {
    match target {
        gacast_core::MentionTarget::User(user) => me == Some(user),
        gacast_core::MentionTarget::Everyone => item.mentions_me,
        gacast_core::MentionTarget::Room(_) => false,
    }
}

/// The fill and the ink of a chip: one pill style everywhere, the selection's pale accent,
/// and for the user's own the accent itself, filled. A dark amber pill for the user beside
/// pale blue ones read as two kinds of thing; the row's amber wash already says "you".
fn chip_colors(t: &Theme, mine: bool) -> (Color, Color) {
    if mine {
        crate::theme::strong_fill(t.accent)
    } else {
        (t.selection, t.text)
    }
}

/// What a pill shows: a room on the user's own server by its alias alone ("#general"), the
/// way the room list names it. The server only tells rooms apart across servers. Only strips
/// `:<home>` when the mention target itself belongs to `<home>`, preventing a cross-server link
/// with spoofed display text from appearing local.
fn pill_label<'a>(
    label: &'a str,
    target: &gacast_core::MentionTarget,
    me: Option<&gacast_core::UserId>,
) -> &'a str {
    let home = me
        .and_then(|me| me.as_str().split_once(':'))
        .map(|(_, server)| server);
    match (target, home) {
        (gacast_core::MentionTarget::Room(room_target), Some(home))
            if label.starts_with('#')
                && room_target
                    .strip_suffix(home)
                    .is_some_and(|prefix| prefix.ends_with(':')) =>
        {
            label
                .trim()
                .strip_suffix(home)
                .and_then(|alias| alias.strip_suffix(':'))
                .unwrap_or(label)
        }
        _ => label,
    }
}

/// A text with pills: each line of the text as a wrapping run, with each pill as a chip in
/// it. A pill that names the user, or `@room` in a message that mentions them, has the
/// attention fill.
pub(super) fn mention_text(ui: &Ui, t: &Theme, content: &str, item: &TimelineItem) -> AnyView {
    use schnellui::widgets::{RichBlock as Block, RichDoc, RichSpan as Span, RichText, SpanStyle};
    let me = my_id(ui);
    let mut doc = RichDoc::new();
    let mut pills = item.mentions.iter().peekable();
    let mut line_start = 0;
    for line in content.split('\n') {
        let line_end = line_start + line.len();
        let mut spans: Vec<Span> = Vec::new();
        let mut at = line_start;
        while let Some(pill) = pills.peek() {
            if pill.start >= line_end {
                break;
            }
            let pill = pills.next().expect("peeked");
            // A pill across a line break is not one a client makes; its words stay plain.
            if pill.end > line_end || pill.start < at {
                continue;
            }
            let (Some(before), Some(label)) = (
                content.get(at..pill.start),
                content.get(pill.start..pill.end),
            ) else {
                continue;
            };
            if !before.is_empty() {
                spans.extend(linked_spans(before));
            }
            // A pill keeps a little air from a comma or a full stop right against it.
            if ends_tight(before) {
                spans.push(Span::new(crate::theme::PILL_AIR, SpanStyle::PLAIN));
            }
            let after = content.get(pill.end..line_end).is_some_and(starts_tight);
            let (fill, ink) = chip_colors(t, mention_is_mine(&pill.target, me.as_ref(), item));
            spans.push(Span::new(
                pill_words(pill_label(label, &pill.target, me.as_ref())),
                SpanStyle {
                    bold: true,
                    color: Some(ink),
                    background: Some(fill),
                    ..SpanStyle::PLAIN
                },
            ));
            if after {
                spans.push(Span::new(crate::theme::PILL_AIR, SpanStyle::PLAIN));
            }
            at = pill.end;
        }
        let rest = content.get(at..line_end).unwrap_or_default();
        if !rest.is_empty() || spans.is_empty() {
            spans.extend(linked_spans(rest));
        }
        doc = doc.block(Block::Paragraph(spans));
        line_start = line_end + 1;
    }
    let link_ui = ui.clone();
    boxed(
        RichText::new(doc)
            .size(text::body())
            .on_link(move |target| (link_ui.inner.opener.borrow())(target)),
    )
}

/// `text` as spans, with each web address in it a link: a bare URL reads as clickable as a
/// formatted one does.
pub(super) fn linked_spans(text: &str) -> Vec<schnellui::widgets::RichSpan> {
    use schnellui::widgets::RichSpan as Span;
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest
        .find("https://")
        .into_iter()
        .chain(rest.find("http://"))
        .min()
    {
        let tail = &rest[start..];
        let mut end = tail.find(char::is_whitespace).unwrap_or(tail.len());
        // A full stop or a closing bracket after an address belongs to the sentence.
        while end > 0 && tail[..end].ends_with(['.', ',', ')', '!', '?', ';', ':', '"', '\'']) {
            end -= 1;
        }
        let url = &tail[..end];
        if url.len() <= "https://".len() {
            out.push(Span::plain(&rest[..start + end.max(1)]));
            rest = &rest[start + end.max(1)..];
            continue;
        }
        if start > 0 {
            out.push(Span::plain(&rest[..start]));
        }
        out.push(Span::plain(url).href(url));
        rest = &tail[end..];
    }
    if !rest.is_empty() || out.is_empty() {
        out.push(Span::plain(rest));
    }
    out
}

/// Whether `text` holds a web address to make a link of.
pub(super) fn has_url(text: &str) -> bool {
    text.contains("https://") || text.contains("http://")
}

/// Plain words with their web addresses as links that open in the browser.
pub(super) fn linked_text(ui: &Ui, content: &str) -> AnyView {
    use schnellui::widgets::{RichBlock as Block, RichDoc, RichText};
    let mut doc = RichDoc::new();
    for line in content.split('\n') {
        doc = doc.block(Block::Paragraph(linked_spans(line)));
    }
    let link_ui = ui.clone();
    boxed(
        RichText::new(doc)
            .size(text::body())
            .on_link(move |target| (link_ui.inner.opener.borrow())(target)),
    )
}

/// A pill's name with a no-break space at each end, so its fill stands a few pixels clear of
/// the letters: with the narrow one the fill all but touched the words beside it.
/// Whether `text` ends in a letter or a mark, with no space before a pill after it.
fn ends_tight(text: &str) -> bool {
    text.chars().next_back().is_some_and(|c| !c.is_whitespace())
}

/// Whether `text` starts with a letter or a mark, with no space after a pill before it.
fn starts_tight(text: &str) -> bool {
    text.chars().next().is_some_and(|c| !c.is_whitespace())
}

fn pill_words(name: &str) -> String {
    format!("\u{00A0}{}\u{00A0}", name.trim())
}

/// `words` as a sentence: a reason from the server often lacks the full stop that the line
/// of gacast's own words before it has.
pub(super) fn sentence(words: &str) -> String {
    let words = words.trim();
    if words.ends_with(['.', '!', '?']) {
        words.to_owned()
    } else {
        format!("{words}.")
    }
}
