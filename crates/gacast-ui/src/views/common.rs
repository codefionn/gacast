//! Helpers every view file shares.

use schnellui::a11y::Role;
use schnellui::layout::EdgeInsets;
use schnellui::scene::WidgetId;
use schnellui::widgets::{
    Align, AnyView, Attribute, BuildCtx, Button, Column, Divider, Image, Justify, Pad, Panel,
    Radio, Responsive, ResponsiveQuery, Row, Stack, Text, TextAlign, TextInput, Theme, View,
    WrapMode, theme,
};

use crate::theme::{Swatch, size, space, text};

/// Builds its child with the theme the app runs under right now, so a view
/// replaced later still follows a light or dark switch.
pub(crate) struct Themed(Box<dyn FnOnce(&Theme) -> AnyView>);

pub(crate) fn themed(f: impl FnOnce(&Theme) -> AnyView + 'static) -> Themed {
    Themed(Box::new(f))
}

impl View for Themed {
    fn build(self: Box<Self>, ctx: &mut BuildCtx, parent: Option<WidgetId>) -> WidgetId {
        let t = theme(&ctx.runtime);
        (self.0)(&t).build(ctx, parent)
    }
}

/// A button whose label has the layout's control size and whose height is a field's, so a
/// button beside a field or a dropdown lines up with it. Its label keeps `size::button_pad()`
/// to each side. A call that sets its own size after this one wins.
pub(crate) fn button(label: impl Into<std::borrow::Cow<'static, str>>) -> Button {
    Button::new(label)
        .text_size(text::control())
        .height(size::field())
        .side_pad(size::button_pad())
}

/// An outlined button for an action that takes something away: sign out, remove, hang up. Its
/// label and outline have the attention color, so it stands apart from the neutral outlined
/// buttons beside it. The words still say what it does.
pub(crate) fn danger(t: &Theme, button: Button) -> impl View + use<> {
    // Off, it has the grey edge and words of every disabled button (`danger_outline`).
    schnellui::widgets::ThemeProvider::new(
        crate::theme::danger_outline(t),
        button.appearance(schnellui::widgets::ButtonAppearance::Outline),
    )
}

/// The one filled attention button: the last step of a dialog that asks whether to take
/// something away (Leave, Kick, Ban, Ignore, Save anyway). Everywhere else a destructive action
/// is `danger`, outlined, so a page never has a red fill that one click acts on. Every such
/// dialog has the same red, `theme::danger_fill`: a deepened pale red of a dark layout read
/// as brown beside the Leave button.
pub(crate) fn danger_confirm(t: &Theme, button: impl View) -> schnellui::widgets::ThemeProvider {
    let (fill, ink) = crate::theme::danger_fill(t);
    schnellui::widgets::ThemeProvider::new(
        Theme {
            accent: fill,
            on_accent: ink,
            ..*t
        },
        boxed(button),
    )
}

/// A square button with no outline that shows only `glyph`: an action of a header that is not
/// the screen's main one. `name` is its accessible name and its tooltip.
pub(crate) fn icon_button(
    t: &Theme,
    name: String,
    glyph: schnellui_icons_md::MdIcon,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    icon_button_clear(t, name, glyph, space::none(), on_click)
}

/// `icon_button` whose button carries `kept`, so the keyboard stays on it when a click
/// builds its region again.
pub(crate) fn icon_button_kept(
    t: &Theme,
    name: String,
    glyph: schnellui_icons_md::MdIcon,
    kept: schnellui::scene::ComponentRef,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    boxed(
        Stack::new()
            .size(size::ACTION, size::ACTION)
            .child(Pad::all(size::action_inset()).child(glyph.size(size::glyph()).color(t.text)))
            .child(crate::ui::AnyViewRef::new(
                kept,
                button(name.clone())
                    .icon_only()
                    .tooltip(name)
                    .appearance(schnellui::widgets::ButtonAppearance::Ghost)
                    .width(size::ACTION)
                    .height(size::ACTION)
                    .on_click(on_click),
            )),
    )
}

/// `icon_button` for a header with a rule under it: the tooltip stands below the rule, not
/// across it.
pub(crate) fn header_icon_button(
    t: &Theme,
    name: String,
    glyph: schnellui_icons_md::MdIcon,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    icon_button_clear(t, name, glyph, crate::theme::header_tip_clear(), on_click)
}

/// `icon_button` for a button inside a frame, as the composer's are: its tooltip stands
/// `clear` further off, past the frame's edge, and does not lie across the frame's line.
pub(crate) fn icon_button_clear(
    t: &Theme,
    name: String,
    glyph: schnellui_icons_md::MdIcon,
    clear: f32,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    icon_button_clear_on(t, name, glyph, clear, false, on_click)
}

/// [`icon_button_clear`] that shows, while `on` holds, that what it opens is open: the fill
/// and the accent glyph of a header button whose panel is open. The view is built again when
/// `on` changes.
pub(crate) fn icon_button_clear_on(
    t: &Theme,
    name: String,
    glyph: schnellui_icons_md::MdIcon,
    clear: f32,
    on: bool,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    let ink = if on {
        crate::theme::open_ink(t)
    } else {
        t.text
    };
    let fill = if on { t.selection } else { crate::theme::CLEAR };
    boxed(
        Stack::new()
            .size(size::ACTION, size::ACTION)
            .child(
                Panel::new()
                    .width(size::ACTION)
                    .height(size::ACTION)
                    .no_outline()
                    .radius(size::ROW_RADIUS)
                    .surface(fill),
            )
            .child(Pad::all(size::action_inset()).child(glyph.size(size::glyph()).color(ink)))
            .child(
                button(name.clone())
                    .icon_only()
                    .tooltip(name)
                    .tooltip_gap(clear)
                    .appearance(schnellui::widgets::ButtonAppearance::Ghost)
                    .width(size::ACTION)
                    .height(size::ACTION)
                    .on_click(on_click),
            ),
    )
}

/// An icon button of a header that opens a panel and shows that the panel is open: a fill in
/// the selection color lies under it and its glyph takes the accent while `on` holds. Under
/// the pointer it has the plain tint of every icon button, so open and hovered differ. The
/// fill follows `on` without the button being built again, so the keyboard stays on it.
/// `count` stands right of the glyph, inside the button.
pub(crate) fn icon_button_on(
    t: &Theme,
    name: String,
    glyph: schnellui_icons_md::MdIcon,
    count: Option<String>,
    on: schnellui::signal::Signal<bool>,
    on_click: impl FnMut() + 'static,
) -> AnyView {
    let (ink, accent) = (t.text, crate::theme::open_ink(t));
    let width = crate::theme::counted_action(count.as_deref().map_or(0, |c| c.chars().count()));
    let edge = move |full: f32| {
        move || {
            if on.get() { full } else { space::none() }
        }
    };
    let mut face = Row::new().align(Align::Center).child(
        Pad::all(size::action_inset()).child(glyph.size(size::glyph()).color(ink).reactive_attr(
            Attribute::Color,
            move || if on.get() { accent } else { ink },
        )),
    );
    if let Some(count) = count {
        face = face.child(Text::new(count).size(text::body()).reactive_attr(
            Attribute::Color,
            // In the glyph's ink, so the count reads as part of the button, not a stray digit.
            move || if on.get() { accent } else { ink },
        ));
    }
    boxed(
        Stack::new()
            .size(width, size::ACTION)
            .child(
                // A stack stretches what lies in it. The column lets the fill keep its own
                // size, which is nothing while the panel is shut.
                Column::new().align(Align::Start).child(
                    Panel::new()
                        .padding(space::none())
                        .no_outline()
                        .radius(size::ROW_RADIUS)
                        .surface(t.selection)
                        .child(
                            Column::new()
                                .reactive_attr(Attribute::MinWidth, edge(width))
                                .reactive_attr(Attribute::MinHeight, edge(size::ACTION)),
                        ),
                ),
            )
            .child(face)
            .child(
                button(name.clone())
                    .icon_only()
                    .tooltip(name)
                    .tooltip_gap(crate::theme::header_tip_clear())
                    .appearance(schnellui::widgets::ButtonAppearance::Ghost)
                    .width(width)
                    .height(size::ACTION)
                    .on_click(on_click),
            ),
    )
}

/// The button that leaves a dialog or a panel without doing anything: outlined, as tall as
/// the other controls, the same in every dialog and panel.
pub(crate) fn cancel_button(label: impl Into<std::borrow::Cow<'static, str>>) -> Button {
    button(label).appearance(schnellui::widgets::ButtonAppearance::Outline)
}

/// The head of a page that has the main pane to itself: its title on a line as tall as the
/// bar of Settings, and a rule under it. Home, Explore and Settings start at the same height,
/// and what scrolls under the head is cut by the rule.
pub(crate) fn page_header(
    nav: AnyView,
    title: impl Into<std::borrow::Cow<'static, str>>,
) -> AnyView {
    boxed(
        Column::new()
            .gap(space::m())
            .align(Align::Stretch)
            .child(
                Row::new()
                    .height(size::ACTION)
                    .gap(space::s())
                    .align(Align::Center)
                    .child(nav)
                    .child(Text::new(title).size(text::title()).bold()),
            )
            .child(Divider::new()),
    )
}

/// A scroll area of a dialog between two hairlines: what scrolls out of sight is cut by a
/// line at the top and at the bottom, not by nothing. The area keeps its own air inside.
pub(crate) fn scroll_frame(scroll: impl View) -> AnyView {
    boxed(
        Column::new()
            .gap(space::none())
            .align(Align::Stretch)
            .child(Divider::new())
            .child(scroll)
            .child(Divider::new()),
    )
}

/// The content of a scroll area under a dialog's title: a little air above its first line,
/// so the line does not touch the rule or the fade at the top.
pub(crate) fn top_air(content: impl View) -> AnyView {
    boxed(
        schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
            top: space::s(),
            ..schnellui::layout::EdgeInsets::default()
        })
        .child(content),
    )
}

/// A dialog's scroll area that starts right under the title's rule: that rule cuts its top,
/// so only the bottom gets a line of its own. Two rules on top of each other read as a
/// gap in the frame. The content keeps a little air under the title's rule.
pub(crate) fn scroll_under_title(scroll: impl View) -> AnyView {
    boxed(
        Column::new()
            .gap(space::none())
            .align(Align::Stretch)
            .child(scroll)
            .child(Divider::new()),
    )
}

/// The frame of a panel docked beside the room: one rule down its left edge, where it meets
/// the room, and no line at the top or at the window's edge. Its ground is the surface, which
/// is not the page's color in any palette. In the room's place (`beside` false) the room list
/// or the rail is left of it, and the list draws its own rule: a second one made it 2px.
pub(crate) fn side_panel(t: &Theme, content: impl View, beside: bool) -> Row {
    let rule = if beside { size::RULE } else { space::none() };
    Row::new()
        .fill()
        .gap(space::none())
        .align(Align::Stretch)
        .child(
            Panel::new()
                .width(rule)
                .padding(space::none())
                .radius(space::none())
                .no_outline()
                .surface(t.separator),
        )
        .child(
            schnellui::widgets::Flex::new()
                .grow(crate::theme::GROW)
                .shrink(crate::theme::SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(
                    Panel::new()
                        .padding(space::l())
                        .radius(space::none())
                        .no_outline()
                        .surface(t.surface)
                        .child(content),
                ),
        )
}

/// A scroll area whose edges cast a soft shadow on `ground`, the color it lies on
/// (`theme::edge_shadow`): a row that scrolls out goes under the edge and is not cut through. An edge fades only while more content lies beyond
/// it, so a page at its top has a clear top and a page at its end a clear bottom. The toolkit
/// draws the fade one pixel row at a time over the area, short of the scrollbar, and it is
/// nothing to click on. Give the content `scroll_pad` so its first and last rows clear the
/// fade.
pub(crate) fn scroll_edges(
    ground: schnellui::scene::Color,
    scroll: schnellui::widgets::Scroll,
) -> AnyView {
    boxed(scroll.edge_fade(crate::theme::edge_shadow(ground), crate::theme::edge_fade()))
}

/// The content of a `scroll_edges` area with air above and below it, as tall as the fade.
pub(crate) fn scroll_pad(content: impl View) -> Pad {
    Pad::insets(EdgeInsets {
        top: space::m(),
        bottom: space::m(),
        ..EdgeInsets::default()
    })
    .child(content)
}

/// The row of buttons that ends a dialog, `width` wide. `buttons` stand at the right in the
/// order given: the way out first, outlined, and the dialog's filled button last. `aside` is a
/// third choice such as Skip. It stands at the left as a text button, away from the two that
/// answer the dialog's question.
pub(crate) fn dialog_footer(width: f32, aside: Option<AnyView>, buttons: Vec<AnyView>) -> AnyView {
    let mut row = Row::new().width(width).gap(space::s()).align(Align::Center);
    if let Some(aside) = aside {
        row = row.child(aside);
    }
    row = row.child(schnellui::widgets::Spacer::new());
    for button in buttons {
        row = row.child(button);
    }
    boxed(row)
}

/// A text action that stands in a line or under a form: `button` as a link. The toolkit draws
/// a rule under its words while the pointer is on it and a ring while it has the keyboard, so
/// every link in the app shows its state in the same place. Use this and not a rule of your
/// own under a link.
pub(crate) fn link_action(button: Button) -> Button {
    button.appearance(schnellui::widgets::ButtonAppearance::Link)
}

/// Text in the mono face, one paragraph per line of `lines`: a key that is copied by hand a
/// few groups at a time. A token span is mono in a color of our choosing; a code span would
/// take the attention color.
pub(crate) fn mono_lines(t: &Theme, lines: &[&str], size: f32, name: String) -> AnyView {
    use schnellui::widgets::{RichDoc, RichSpan, RichText, SpanStyle};
    let style = SpanStyle::token(t.text);
    let mut doc = RichDoc::new();
    for line in lines {
        doc = doc.paragraph([RichSpan::new(*line, style)]);
    }
    boxed(with_label(RichText::new(doc).size(size), name))
}

/// A button that reads as a word in a line: a name in the timeline. It keeps its own height,
/// so the line it sits in is as tall as its text.
pub(crate) fn inline_button(label: impl Into<std::borrow::Cow<'static, str>>) -> Button {
    Button::new(label).text_size(text::control())
}

/// A view that takes no room, so it adds no gap to the column it sits in. For a section that
/// is empty now and may fill later.
pub(crate) fn nothing() -> AnyView {
    boxed(
        Responsive::new(ResponsiveQuery::viewport().max_width(size::NO_WINDOW))
            .child(Column::new()),
    )
}

/// Sets the accessible value or description-like extras on the child's root.
pub(crate) struct WithValue {
    child: AnyView,
    value: String,
}

pub(crate) fn with_value(child: impl View, value: impl Into<String>) -> WithValue {
    WithValue {
        child: Box::new(child),
        value: value.into(),
    }
}

impl View for WithValue {
    fn build(self: Box<Self>, ctx: &mut BuildCtx, parent: Option<WidgetId>) -> WidgetId {
        let this = *self;
        let id = this.child.build(ctx, parent);
        ctx.scene.a11y_mut(id).value = Some(this.value);
        id
    }
}

/// Sets the accessible role of the child's root.
pub(crate) struct WithRole {
    child: AnyView,
    role: Role,
}

pub(crate) fn with_role(child: impl View, role: Role) -> WithRole {
    WithRole {
        child: Box::new(child),
        role,
    }
}

impl View for WithRole {
    fn build(self: Box<Self>, ctx: &mut BuildCtx, parent: Option<WidgetId>) -> WidgetId {
        let this = *self;
        let id = this.child.build(ctx, parent);
        ctx.scene.a11y_mut(id).role = this.role.as_u16();
        id
    }
}

/// Sets the accessible name of the child's root.
pub(crate) struct WithName {
    child: AnyView,
    name: String,
}

pub(crate) fn with_name(child: impl View, name: impl Into<String>) -> WithName {
    WithName {
        child: Box::new(child),
        name: name.into(),
    }
}

impl View for WithName {
    fn build(self: Box<Self>, ctx: &mut BuildCtx, parent: Option<WidgetId>) -> WidgetId {
        let this = *self;
        let id = this.child.build(ctx, parent);
        ctx.scene.a11y_mut(id).name = Some(this.name);
        id
    }
}

/// Sets the accessible name of the child's root to a name built at run time.
pub(crate) struct WithLabel {
    child: AnyView,
    label: String,
}

pub(crate) fn with_label(child: impl View, label: impl Into<String>) -> WithLabel {
    WithLabel {
        child: Box::new(child),
        label: label.into(),
    }
}

impl View for WithLabel {
    fn build(self: Box<Self>, ctx: &mut BuildCtx, parent: Option<WidgetId>) -> WidgetId {
        let this = *self;
        let id = this.child.build(ctx, parent);
        ctx.scene.a11y_mut(id).name = Some(this.label);
        id
    }
}

/// Space under a row of a virtual list, which has no gap between its rows.
pub(crate) fn row_gap(under: f32) -> Pad {
    Pad::insets(EdgeInsets {
        bottom: under,
        ..EdgeInsets::default()
    })
}

/// `child` in a column at most `most` wide, in the middle of the width its parent gives:
/// as wide as `most` where there is room, as wide as the parent where there is not. Every
/// page that caps its width in a wide pane stands in the middle, so the room, Settings, Home
/// and Explore put their column in one place.
pub(crate) fn centered(most: f32, child: impl View + 'static) -> Column {
    // Too thin to see: a rule claims all the width there is, so the column is as wide as its
    // parent also where nothing stretches it, as in a list's row or a scroll's content. The
    // child grows from nothing up to `most`, so a narrow parent never makes it run past the
    // edge, and the row puts what is left at both sides.
    Column::new()
        .align(Align::Stretch)
        .child(Divider::new().thickness(space::none()))
        .child(
            Row::new().justify(Justify::Center).child(
                schnellui::widgets::Flex::new()
                    .grow(crate::theme::GROW)
                    .shrink(crate::theme::SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .max_width(most)
                    // A plain column takes the flex settings, whatever the child is: a
                    // region's stand-in took them and kept its own width.
                    .child(Column::new().align(Align::Stretch).child(child)),
            ),
        )
}

pub(crate) fn boxed(view: impl View) -> AnyView {
    Box::new(view)
}

/// Body text in the muted color.
pub(crate) fn muted(t: &Theme, content: impl Into<std::borrow::Cow<'static, str>>) -> AnyView {
    let color = t.text_muted;
    boxed(
        Text::new(content)
            .size(text::body())
            .reactive_attr(Attribute::Color, move || color),
    )
}

/// Body text in the text color that wraps inside its parent: what a dialog says.
pub(crate) fn body_wrapped(content: impl Into<std::borrow::Cow<'static, str>>) -> AnyView {
    boxed(Text::new(content).size(text::body()).wrap(WrapMode::Word))
}

/// Muted body text that wraps inside its parent.
pub(crate) fn muted_wrapped(
    t: &Theme,
    content: impl Into<std::borrow::Cow<'static, str>>,
) -> AnyView {
    let color = t.text_muted;
    boxed(
        Text::new(content)
            .size(text::body())
            .wrap(WrapMode::Word)
            .reactive_attr(Attribute::Color, move || color),
    )
}

/// Body text in the caution's amber that wraps inside its parent: advice the user should
/// see, such as a room without encryption or a slower device in use. Red is for failures.
pub(crate) fn warning_wrapped(
    t: &Theme,
    content: impl Into<std::borrow::Cow<'static, str>>,
) -> AnyView {
    let color = crate::theme::caution(t);
    // The warning triangle before the words, as an error has its mark: the line does not
    // rest on its color alone.
    boxed(
        Row::new()
            .gap(space::xs())
            .align(Align::Start)
            .min_height(size::status_line())
            .child(
                Pad::insets(EdgeInsets {
                    top: size::error_mark_drop(),
                    ..EdgeInsets::default()
                })
                .child(
                    schnellui_icons_md::MdIcon::outlined(
                        "warning",
                        schnellui_icons_md::outlined::ICON_WARNING,
                    )
                    .size(size::glyph_small())
                    .color(color),
                ),
            )
            .child(
                schnellui::widgets::Flex::new()
                    .shrink(crate::theme::SHRINK)
                    .min_width(space::none())
                    .child(
                        Text::new(content)
                            .size(text::body())
                            .wrap(WrapMode::Word)
                            .reactive_attr(Attribute::Color, move || color),
                    ),
            ),
    )
}

/// A warning that must be read before a risky button: a tinted card with the warning mark
/// and the words in the body color, not a thin colored line that is easy to skip.
pub(crate) fn warning_panel(
    t: &Theme,
    content: impl Into<std::borrow::Cow<'static, str>>,
) -> AnyView {
    let mark = crate::theme::caution(t);
    let ink = t.text;
    boxed(
        Panel::new()
            .padding(space::s())
            .radius(size::CARD_RADIUS)
            .outline(mark)
            .surface(crate::theme::caution_surface(t))
            .child(
                Row::new()
                    .gap(space::s())
                    .align(Align::Start)
                    .child(
                        schnellui_icons_md::MdIcon::outlined(
                            "warning",
                            schnellui_icons_md::outlined::ICON_WARNING,
                        )
                        .size(size::glyph())
                        .color(mark),
                    )
                    .child(
                        schnellui::widgets::Flex::new()
                            .grow(crate::theme::GROW)
                            .shrink(crate::theme::SHRINK)
                            .basis(space::none())
                            .min_width(space::none())
                            .child(
                                Text::new(content)
                                    .size(text::body())
                                    .wrap(WrapMode::Word)
                                    .reactive_attr(Attribute::Color, move || ink),
                            ),
                    ),
            ),
    )
}

/// A line that says something is on its way: the toolkit's spinner before muted words that
/// wrap inside the parent. Every loading state wears it, so waiting looks one way.
pub(crate) fn loading_line(
    t: &Theme,
    content: impl Into<std::borrow::Cow<'static, str>>,
) -> AnyView {
    let words: std::borrow::Cow<'static, str> = content.into();
    let color = t.text_muted;
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .min_height(size::status_line())
            .child(
                schnellui::widgets::LoadingSpinner::new()
                    .size(size::glyph_small())
                    .name(words.to_string()),
            )
            .child(
                schnellui::widgets::Flex::new()
                    .shrink(crate::theme::SHRINK)
                    .min_width(space::none())
                    .child(
                        Text::new(words)
                            .size(text::body())
                            .wrap(WrapMode::Word)
                            .role(Role::Status)
                            .reactive_attr(Attribute::Color, move || color),
                    ),
            ),
    )
}

/// A line that says something finished well: a green check before words in the text color,
/// wrapping inside its parent.
pub(crate) fn success_line(
    t: &Theme,
    content: impl Into<std::borrow::Cow<'static, str>>,
) -> AnyView {
    let (mark, ink) = (t.positive, t.text);
    boxed(
        Row::new()
            .gap(space::xs())
            .align(Align::Start)
            .min_height(size::status_line())
            .child(
                Pad::insets(EdgeInsets {
                    top: size::error_mark_drop(),
                    ..EdgeInsets::default()
                })
                .child(
                    schnellui_icons_md::MdIcon::outlined(
                        "check_circle",
                        schnellui_icons_md::outlined::ICON_CHECK_CIRCLE,
                    )
                    .size(size::glyph_small())
                    .color(mark),
                ),
            )
            .child(
                schnellui::widgets::Flex::new()
                    .shrink(crate::theme::SHRINK)
                    .min_width(space::none())
                    .child(
                        Text::new(content)
                            .size(text::body())
                            .wrap(WrapMode::Word)
                            .role(Role::Status)
                            .reactive_attr(Attribute::Color, move || ink),
                    ),
            ),
    )
}

/// Muted body text that follows a signal and wraps inside its parent. Its lines take
/// `align` inside the wrap width, so a centered block stays centered once it wraps.
pub(crate) fn muted_dynamic_wrapped(
    t: &Theme,
    align: TextAlign,
    f: impl FnMut() -> String + 'static,
) -> AnyView {
    let color = t.text_muted;
    boxed(
        Text::dynamic(f)
            .size(text::body())
            .wrap(WrapMode::Word)
            .align(align)
            .role(Role::Status)
            .reactive_attr(Attribute::Color, move || color),
    )
}

/// Body text in the muted color that follows a signal.
pub(crate) fn muted_dynamic(t: &Theme, f: impl FnMut() -> String + 'static) -> AnyView {
    let color = t.text_muted;
    boxed(
        Text::dynamic(f)
            .size(text::body())
            .role(Role::Status)
            .reactive_attr(Attribute::Color, move || color),
    )
}

/// An error line that follows a signal, in the attention color.
/// It has the error mark before the words, as [`error_line`] has, and the mark goes with the
/// words when there are none.
pub(crate) fn error_dynamic(t: &Theme, f: impl FnMut() -> String + 'static) -> AnyView {
    let color = t.attention;
    let f = std::rc::Rc::new(std::cell::RefCell::new(f));
    let (words, empty) = (f.clone(), f);
    let none = move || (empty.borrow_mut())().is_empty();
    let hidden = none.clone();
    boxed(
        Row::new()
            .gap(space::xs())
            .align(Align::Start)
            .child(
                Pad::insets(EdgeInsets {
                    top: size::error_mark_drop(),
                    ..EdgeInsets::default()
                })
                .child(
                    schnellui_icons_md::MdIcon::outlined(
                        "error",
                        schnellui_icons_md::outlined::ICON_ERROR,
                    )
                    .size(size::glyph_small())
                    .color(color)
                    // Nothing to say: the mark is not drawn either.
                    .reactive_attr(Attribute::Color, move || {
                        if hidden() { crate::theme::CLEAR } else { color }
                    }),
                )
                .reactive_attr(Attribute::MaxWidth, move || {
                    if none() {
                        space::none()
                    } else {
                        size::glyph_small() + size::glyph_small()
                    }
                }),
            )
            .child(
                schnellui::widgets::Flex::new()
                    .shrink(crate::theme::SHRINK)
                    .min_width(space::none())
                    .child(
                        Text::dynamic(move || full_stop(&(words.borrow_mut())()))
                            .size(text::body())
                            .wrap(WrapMode::Word)
                            .role(Role::Status)
                            .reactive_attr(Attribute::Color, move || color),
                    ),
            ),
    )
}

/// One line for a dialog's progress and its error: muted while it reports progress, in the
/// attention color when `f` says the text is an error. One line, so an idle dialog has one
/// empty row above its buttons and not two.
pub(crate) fn outcome_dynamic(
    t: &Theme,
    f: impl Fn() -> (String, bool) + Clone + 'static,
) -> AnyView {
    let (muted, attention) = (t.text_muted, t.attention);
    let (failed, words, mark, room) = (f.clone(), f.clone(), f.clone(), f);
    // An error has the error mark before it, as `error_line` has; progress has no mark and
    // the mark takes no room.
    let shown = move |f: &dyn Fn() -> (String, bool)| {
        let (w, e) = f();
        e && !w.is_empty()
    };
    boxed(
        Row::new()
            .align(Align::Start)
            .child(
                // The gap after the mark is inside its box, so progress, with no mark,
                // starts at the edge.
                Pad::insets(EdgeInsets {
                    top: size::error_mark_drop(),
                    right: space::xs(),
                    ..EdgeInsets::default()
                })
                .child(
                    schnellui_icons_md::MdIcon::outlined(
                        "error",
                        schnellui_icons_md::outlined::ICON_ERROR,
                    )
                    .size(size::glyph_small())
                    .color(attention)
                    .reactive_attr(Attribute::Color, move || {
                        if shown(&mark) {
                            attention
                        } else {
                            crate::theme::CLEAR
                        }
                    }),
                )
                .reactive_attr(Attribute::MaxWidth, move || {
                    if shown(&room) {
                        size::glyph_small() + size::glyph_small()
                    } else {
                        space::none()
                    }
                }),
            )
            .child(
                schnellui::widgets::Flex::new()
                    .shrink(crate::theme::SHRINK)
                    .min_width(space::none())
                    .child(
                        Text::dynamic(move || words().0)
                            .size(text::body())
                            .wrap(WrapMode::Word)
                            .role(Role::Status)
                            .reactive_attr(Attribute::Color, move || {
                                if failed().1 { attention } else { muted }
                            }),
                    ),
            ),
    )
}

/// A status line that exists only when there is something to say, so an idle
/// action leaves no empty row and no gap behind.
pub(crate) fn status_line(t: &Theme, content: &str) -> AnyView {
    let (color, content) = (t.text_muted, content.to_owned());
    boxed(
        Text::new(content)
            .size(text::body())
            .wrap(WrapMode::Word)
            .role(Role::Status)
            .reactive_attr(Attribute::Color, move || color),
    )
}

/// An error line that exists only when something failed.
/// `words` as a sentence of its own: with a full stop when it has no closing mark. Every
/// status line ends the same way, whether gacast or a server wrote its words.
pub(crate) fn full_stop(words: &str) -> String {
    let trimmed = words.trim_end();
    if trimmed.is_empty() || trimmed.ends_with(['.', '!', '?', '…', ')', '"', ':']) {
        trimmed.to_owned()
    } else {
        format!("{trimmed}.")
    }
}

pub(crate) fn error_line(t: &Theme, content: &str) -> AnyView {
    let (color, content) = (t.attention, full_stop(content));
    // A mark before the words, so the error does not rest on its color alone. As tall as a
    // progress line, so a form keeps its buttons in place from checking to an error.
    boxed(
        Row::new()
            .gap(space::xs())
            .align(Align::Start)
            .min_height(size::status_line())
            .child(
                Pad::insets(EdgeInsets {
                    top: size::error_mark_drop(),
                    ..EdgeInsets::default()
                })
                .child(
                    schnellui_icons_md::MdIcon::outlined(
                        "error",
                        schnellui_icons_md::outlined::ICON_ERROR,
                    )
                    .size(size::glyph_small())
                    .color(color),
                ),
            )
            .child(
                schnellui::widgets::Flex::new()
                    .shrink(crate::theme::SHRINK)
                    .min_width(space::none())
                    .child(
                        Text::new(content)
                            .size(text::body())
                            .wrap(WrapMode::Word)
                            .role(Role::Status)
                            .reactive_attr(Attribute::Color, move || color),
                    ),
            ),
    )
}

/// The busy and error lines of `action`, each only when set.
pub(crate) fn action_lines(
    ui: &crate::ui::Ui,
    t: &Theme,
    mut column: Column,
    action: &crate::ui::Action,
) -> Column {
    if let Some(busy) = action.busy {
        column = column.child(status_line(t, &ui.t(busy)));
    }
    if let Some(error) = &action.error {
        column = column.child(error_line(t, &ui.why(error)));
    }
    column
}

/// A modal dialog as every dialog of the app is built, without its content: undecorated (see
/// [`titled`]), over the scrim, scoped to the overlay, `size::dialog()` wide. A dialog opens
/// in the middle of the window, at most as tall as the window less `theme::dialog_edge_for` at
/// both ends, and scrolls inside past that. One at the window's top read as a sheet hanging
/// off it and covered the title of the page under it. Once laid out its top stays put while it
/// is open (`DialogPin`): a line that appears in it grows it downward, so its buttons do not
/// move under the pointer as they did when it was centered again on every change.
pub(crate) fn dialog_shell(
    ui: &crate::ui::Ui,
    t: &Theme,
    title: impl Into<std::borrow::Cow<'static, str>>,
) -> schnellui::widgets::Dialog {
    dialog_shell_wide(ui, t, title, size::dialog())
}

/// [`dialog_shell`] `width` wide, for a dialog that is not a form: the viewer of a picture.
pub(crate) fn dialog_shell_wide(
    ui: &crate::ui::Ui,
    t: &Theme,
    title: impl Into<std::borrow::Cow<'static, str>>,
    width: f32,
) -> schnellui::widgets::Dialog {
    let title: std::borrow::Cow<'static, str> = title.into();
    let window = ui.inner.window.get();
    let measured = crate::theme::window_key(window);
    let kept = ui
        .inner
        .dialog_tops
        .borrow()
        .iter()
        .find(|(name, _, at)| *name == title && *at == measured)
        .map(|(_, top, _)| *top);
    let dialog = schnellui::widgets::Dialog::new(title)
        .undecorated()
        .backdrop(crate::theme::scrim(t))
        .modal()
        .non_fixed()
        .width(width)
        .padding(space::l())
        .viewport_inset(crate::theme::dialog_edge_for(window.1));
    if window.0 <= space::none() || window.1 <= space::none() {
        // Nothing drawn yet: the toolkit centers it until the window has a size.
        return dialog.position(schnellui::widgets::DialogPosition::Center);
    }
    match kept {
        Some(top) => {
            let (left, top, most) = crate::theme::dialog_pinned(window, width, top);
            dialog.at(left, top).max_height(most)
        }
        None => dialog
            .position(schnellui::widgets::DialogPosition::Center)
            .max_height(crate::theme::dialog_most(window.1)),
    }
}

/// A stand-in that takes no room in the overlay, built again once after the overlay's dialogs
/// were laid out. It notes where each of them stands, by title, for [`dialog_shell`] to build
/// it there again, and fixes that place on the dialog that is on screen: a list in it that
/// grows (rooms that match a filter, a line under its buttons) then grows it downward and does
/// not center it again.
pub(crate) struct DialogPin {
    pub(crate) ui: crate::ui::Ui,
}

impl View for DialogPin {
    fn build(self: Box<Self>, ctx: &mut BuildCtx, parent: Option<WidgetId>) -> WidgetId {
        if let Some(overlay) = parent {
            let window = self.ui.inner.window.get();
            let measured = crate::theme::window_key(window);
            let mut tops = Vec::new();
            for id in ctx.scene.subtree_nodes(overlay) {
                if ctx.scene.node(id).map(|n| n.kind) != Some(schnellui::scene::WidgetKind::Dialog)
                {
                    continue;
                }
                let Some(stage) = ctx.scene.node(id).and_then(|n| n.parent) else {
                    continue;
                };
                let (Some(rect), Some(ground)) = (
                    ctx.scene.layout(id).map(|b| b.rect),
                    ctx.scene.layout(stage).map(|b| b.rect),
                ) else {
                    continue;
                };
                // Not laid out yet: it keeps the middle.
                if rect.height <= space::none() || ground.height <= space::none() {
                    continue;
                }
                let name = ctx
                    .scene
                    .a11y(id)
                    .and_then(|a| a.name.clone())
                    .unwrap_or_default();
                // A dialog that grew past the stage's foot since it was pinned (its content came
                // in after it opened) moves up until its foot is in view again. The stage is
                // already inside the window's edge.
                let mut top = rect.y - ground.y;
                let over = top + rect.height - ground.height;
                if over > space::none() {
                    top = (top - over).max(space::none());
                }
                tops.push((name, top, measured));
                if let Some(mut style) = ctx.layout.container_style(id) {
                    style.anchor = Some(schnellui::scene::Point {
                        x: rect.x - ground.x,
                        y: top,
                    });
                    ctx.layout.set_container(id, style);
                }
                // As tall as in the middle: one that grows past the window's foot is moved up
                // until it fits (the toolkit keeps an anchored box in view).
                let mut flex = ctx.layout.flex(id);
                flex.max_height = Some(ground.height);
                ctx.layout.set_flex(id, flex);
            }
            *self.ui.inner.dialog_tops.borrow_mut() = tops;
        }
        nothing().build(ctx, parent)
    }
}

/// A whole dialog: [`dialog_shell`] with `title` over its rule and `body` under it. Escape
/// and a click on the scrim call `on_dismiss`.
pub(crate) fn dialog_frame(
    ui: &crate::ui::Ui,
    t: &Theme,
    title: impl Into<std::borrow::Cow<'static, str>>,
    body: impl View,
    on_dismiss: impl FnMut() + 'static,
) -> AnyView {
    let title: std::borrow::Cow<'static, str> = title.into();
    boxed(
        dialog_shell(ui, t, title.clone())
            .child(titled(title, body))
            .on_dismiss(on_dismiss),
    )
}

/// What failed and why, as one block: the error mark and the headline in the attention
/// color, and the cause under the headline in the text color, indented to the headline's
/// words. Two loose lines, a red one and a grey one, read as two messages.
pub(crate) fn error_with_cause(t: &Theme, headline: &str, cause: &str) -> AnyView {
    let ink = t.text;
    let cause = full_stop(cause);
    let mut block = Column::new()
        .gap(space::xs())
        .align(Align::Stretch)
        .child(error_line(t, headline));
    if !cause.is_empty() {
        // Under the headline's words, past the mark and its gap.
        block = block.child(
            Pad::insets(EdgeInsets {
                left: size::glyph_small() + space::xs(),
                ..EdgeInsets::default()
            })
            .child(
                Text::new(cause)
                    .size(text::body())
                    .wrap(WrapMode::Word)
                    .reactive_attr(Attribute::Color, move || ink),
            ),
        );
    }
    boxed(block)
}

/// Puts a dialog's title and a divider above its body. The dialogs are
/// undecorated: schnellui's title bar paints a square accent rail that sticks
/// out of the rounded corner, so the title is part of the content.
pub(crate) fn titled(title: impl Into<std::borrow::Cow<'static, str>>, body: impl View) -> AnyView {
    boxed(
        Column::new()
            .gap(space::m())
            .align(Align::Stretch)
            .child(heading(title))
            .child(Divider::new())
            .child(body),
    )
}

pub(crate) fn heading(content: impl Into<std::borrow::Cow<'static, str>>) -> AnyView {
    boxed(Text::new(content).size(text::title()).bold())
}

/// The title of a side panel's bar, on one line with the bar's close button: centered on
/// it, as the panel shows no state line under its title. Lifted to the room name's line it
/// stood higher than the X beside it.
pub(crate) fn bar_title(content: impl Into<std::borrow::Cow<'static, str>>) -> AnyView {
    boxed(Text::new(content).size(text::lead()).bold().ellipsis())
}

pub(crate) fn label_line(content: impl Into<std::borrow::Cow<'static, str>>) -> AnyView {
    boxed(Text::new(content).size(text::body()).bold())
}

/// A hairline with room around it that starts a new part of a card, so the heading after it
/// does not read as one more row of the list above.
pub(crate) fn part_rule() -> AnyView {
    boxed(
        Pad::insets(EdgeInsets {
            top: space::s(),
            bottom: space::xs(),
            ..EdgeInsets::default()
        })
        .child(Divider::new()),
    )
}

/// The small bold line over a field that names it.
pub(crate) fn caption(content: impl Into<std::borrow::Cow<'static, str>>) -> Text {
    Text::new(content).size(text::caption()).bold()
}

/// `body` under the caption that names it: the one way a form labels a field, a text area or
/// a row of a field and its button.
pub(crate) fn captioned(
    label: impl Into<std::borrow::Cow<'static, str>>,
    body: impl View,
) -> AnyView {
    // Air over the caption as well, so in a stack of fields a caption sits nearer its own
    // field than the one above it and reads as that field's.
    boxed(
        Pad::insets(EdgeInsets {
            top: space::xs(),
            ..EdgeInsets::default()
        })
        .child(
            Column::new()
                .gap(space::xs())
                .align(Align::Start)
                .child(caption(label))
                .child(body),
        ),
    )
}

/// `input` under a caption with `label`, which is also its accessible name. For a field built
/// at its call site, such as a password field.
pub(crate) fn named_caption(label: impl Into<String>, input: impl View) -> AnyView {
    let label = label.into();
    captioned(label.clone(), with_label(input, label))
}

/// A password field that can show its text: a plain text field while the group's show box is
/// ticked, a password field otherwise. `$cfg` sets the field up from `$i` and runs for either.
macro_rules! secret_input {
    ($shown:expr, $value:expr, |$i:ident| $cfg:expr) => {
        if $shown {
            let $i = schnellui::widgets::TextInput::new($value);
            $crate::views::common::boxed($cfg)
        } else {
            let $i = schnellui::widgets::PasswordInput::new($value);
            $crate::views::common::boxed($cfg)
        }
    };
}
pub(crate) use secret_input;

/// The box under a form's password fields that shows what they hold, so a typo is caught
/// before it is sent. Call it before the fields of `group` are made: it starts the group.
pub(crate) fn show_toggle(ui: &crate::ui::Ui, group: &'static str, label: String) -> AnyView {
    ui.clear_secret_group(group);
    let toggle_ui = ui.clone();
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(
                schnellui::widgets::Checkbox::new(ui.secret_shown(group))
                    .name(label.clone())
                    .on_toggle(move |on| toggle_ui.set_secret_shown(group, on)),
            )
            .child(Text::new(label).size(text::body())),
    )
}

/// A one-line text field as tall as a button, with no words inside it. `label` is its
/// accessible name: a caption or the row it sits in shows it.
pub(crate) fn field_input(
    label: impl Into<String>,
    width: f32,
    value: &str,
    on_input: impl FnMut(&str) + 'static,
) -> WithLabel {
    with_label(
        TextInput::new(value)
            .width(width)
            .text_size(text::body())
            .height(size::field())
            .on_input(on_input),
        label,
    )
}

/// A one-line text field under the caption that names it.
pub(crate) fn field(
    label: impl Into<String>,
    width: f32,
    value: &str,
    on_input: impl FnMut(&str) + 'static,
) -> AnyView {
    let label = label.into();
    captioned(label.clone(), field_input(label, width, value, on_input))
}

/// `field` whose input carries the kept reference `key`, so a dialog can put the keyboard in
/// it when it opens.
pub(crate) fn field_kept(
    ui: &crate::ui::Ui,
    key: &str,
    label: impl Into<String>,
    width: f32,
    value: &str,
    on_input: impl FnMut(&str) + 'static,
) -> AnyView {
    let label = label.into();
    captioned(
        label.clone(),
        crate::ui::AnyViewRef::new(ui.kept_ref(key), field_input(label, width, value, on_input)),
    )
}

/// [`field_kept`] whose value core may refuse: while `refused` says so the field wears the
/// error outline, also with the keyboard in it.
pub(crate) fn field_kept_checked(
    ui: &crate::ui::Ui,
    key: &str,
    label: impl Into<String>,
    width: f32,
    value: &str,
    refused: impl Fn() -> bool + 'static,
    on_input: impl FnMut(&str) + 'static,
) -> AnyView {
    let label = label.into();
    captioned(
        label.clone(),
        crate::ui::AnyViewRef::new(
            ui.kept_ref(key),
            with_label(
                TextInput::new(value)
                    .width(width)
                    .text_size(text::body())
                    .height(size::field())
                    .on_input(on_input)
                    .reactive_attr(Attribute::Invalid, refused),
                label,
            ),
        ),
    )
}

/// The picture of a person or a room, `edge` across and round, from its thumbnail `pixels`.
/// Without one, the initials badge of [`avatar`]. It is only drawn, as the badge is.
pub(crate) fn face(
    t: &Theme,
    pixels: Option<&gacast_core::Thumbnail>,
    seed: &str,
    name: &str,
    edge: f32,
) -> AnyView {
    match pixels {
        Some(thumb) => {
            let (rgba, width, height) = crate::ui::avatars::round_face(thumb, edge);
            boxed(Image::from_rgba(width, height, rgba).size(edge, edge))
        }
        None => avatar(t, seed, name, edge),
    }
}

/// A round badge with the initials of `name`, `edge` across, for a person or a room without a
/// picture. `seed` picks the color: the user id or the room id, so it stays the same wherever
/// they show up. It is only drawn: the row or button it sits in carries the name.
pub(crate) fn avatar(t: &Theme, seed: &str, name: &str, edge: f32) -> AnyView {
    let tint = crate::theme::avatar_tint(t, seed);
    let ink = crate::theme::avatar_ink(t, seed);
    let letters = if edge <= size::RECEIPT_AVATAR {
        crate::theme::receipt_letters()
    } else if edge < size::member_avatar() {
        text::caption()
    } else if edge < size::PERSON_AVATAR {
        text::body()
    } else {
        text::title()
    };
    // Two letters, as on the rail: one letter tells few people apart. A read receipt's badge
    // has them too, in smaller letters, so it names the reader as every other avatar does.
    let initials = gacast_core::space_initials(name);
    boxed(
        Stack::new()
            .size(edge, edge)
            .child(
                Panel::new()
                    .width(edge)
                    .height(edge)
                    .no_outline()
                    .radius(size::ROUND)
                    .surface(tint),
            )
            .child(
                // A container is transparent to the pointer.
                Column::new()
                    .size(edge, edge)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .child(
                        Text::new(initials)
                            .size(letters)
                            .bold()
                            .reactive_attr(Attribute::Color, move || ink),
                    ),
            ),
    )
}

/// A panel inside a card, on the card's muted ground. Where that ground is hardly a step off
/// the card, as in high contrast where both are near black, it has a hairline of the
/// separator color, so panels side by side do not run into one another.
pub(crate) fn inset_panel(t: &Theme) -> Panel {
    let panel = Panel::new().surface(t.surface_muted);
    if crate::theme::inset_needs_edge(t) {
        panel.outline(t.outline)
    } else {
        panel.no_outline()
    }
}

/// A card that takes the width its parent gives it.
pub(crate) fn card_grow(t: &Theme, child: impl View) -> AnyView {
    boxed(
        Panel::new()
            .padding(space::l())
            .radius(size::CARD_RADIUS)
            .surface(t.surface)
            .child(child),
    )
}

/// The accessible name of the sign-in QR code. The payload is not in any
/// accessible node: it carries a secret for the other device.
pub(crate) const QR_NAME: &str = "Sign-in QR code";

/// Draws `payload` as a QR code in the language of the window. If it cannot be drawn, says so.
pub(crate) fn qr_image_ui(ui: &crate::ui::Ui, t: &Theme, payload: &[u8]) -> AnyView {
    match crate::qr::bitmap(payload, crate::theme::QR_INK, crate::theme::QR_PAPER) {
        Some(b) => boxed(
            Image::from_rgba(b.width, b.height, b.rgba)
                .alt(ui.t("qr.name"))
                .size(size::qr(), size::qr()),
        ),
        None => error_line(t, &ui.t("qr.too_large")),
    }
}

/// Draws `payload` as a QR code. If it cannot be drawn, says so.
pub(crate) fn qr_image(ui: &crate::ui::Ui, t: &Theme, payload: &[u8]) -> AnyView {
    qr_image_within(ui, t, payload, ui.t("qr.name"), size::qr())
}

/// Like `qr_image`, at most `side` across. A code that is cut off cannot be scanned,
/// so a narrow parent gets a smaller code.
pub(crate) fn qr_image_within(
    ui: &crate::ui::Ui,
    t: &Theme,
    payload: &[u8],
    name: String,
    side: f32,
) -> AnyView {
    let side = size::qr().min(side);
    match crate::qr::bitmap(payload, crate::theme::QR_INK, crate::theme::QR_PAPER) {
        Some(b) => boxed(
            Image::from_rgba(b.width, b.height, b.rgba)
                .alt(name)
                .size(side, side),
        ),
        None => error_line(t, &ui.t("qr.too_large")),
    }
}

/// A titled card of a settings page: a heading, one line that says what the
/// settings in it do, then the settings.
pub(crate) fn settings_card(
    t: &Theme,
    title: impl Into<std::borrow::Cow<'static, str>>,
    about: impl Into<std::borrow::Cow<'static, str>>,
    body: impl View,
) -> AnyView {
    boxed(
        Panel::new()
            .padding(space::l())
            .radius(size::CARD_RADIUS)
            .surface(t.surface)
            .child(
                Column::new()
                    .gap(space::m())
                    .align(Align::Stretch)
                    .child(
                        Column::new()
                            .gap(space::xs())
                            .align(Align::Stretch)
                            // A size step over the bold labels of the fields and switches in
                            // the card, so those do not read as heavy as the title.
                            .child(
                                Text::new(title)
                                    .size(crate::theme::settings_card_title())
                                    .bold(),
                            )
                            .child(muted_wrapped(t, about)),
                    )
                    .child(body),
            ),
    )
}

/// One option of a radio list.
pub(crate) struct Choice {
    /// The radio's accessible name.
    pub name: String,
    /// What the row shows.
    pub label: String,
    /// A muted word after the label: "in use", "integrated GPU".
    pub detail: Option<String>,
    /// Four small squares before the label: the colors of a layout.
    pub swatch: Option<Swatch>,
    /// The swatch is two pairs a small gap apart: the colors of two layouts.
    pub split: bool,
    pub on: bool,
    pub pick: Box<dyn FnMut() + 'static>,
}

/// The squares of a layout's colors. Each has an outline in the muted text color, so a page or
/// surface square does not vanish on a window of the same color.
fn swatch_row(t: &Theme, colors: Swatch, split: bool) -> AnyView {
    let mut row = Row::new().align(Align::Center);
    for (i, color) in colors.into_iter().enumerate() {
        if split && i == crate::theme::SWATCH_HALF {
            row = row.child(Column::new().width(space::xs()));
        }
        row = row.child(
            Panel::new()
                .width(size::swatch())
                .height(size::swatch())
                .surface(color)
                .outline(t.text_muted),
        );
    }
    // Every swatch is as wide as a split one, so the labels after them start on one line.
    if !split {
        row = row.child(Column::new().width(space::xs()));
    }
    boxed(row)
}

/// A radio list: one row per option with the radio mark, the label and a muted detail.
///
/// The radios are direct children of one column, so schnellui treats them as one group. Each
/// radio fills its row and lies over the row's label, so a click on the label or the detail
/// selects it, and the row is one tab stop. Arrows move between the radios without selecting,
/// since every pick switches a device; Space or a click selects. With `keep`, each radio carries
/// a kept reference, so a rebuilt list keeps the keyboard on the radio that had it. Only one
/// list on screen may use a group with `keep`. The accessible name `label` changes with the
/// language, and `group` stays the same in every language: it keys the kept references.
pub(crate) fn radio_list_keyed(
    ui: &crate::ui::Ui,
    t: &Theme,
    group: &str,
    label: &str,
    keep: bool,
    choices: Vec<Choice>,
) -> AnyView {
    radio_rows(ui, t, group, label, keep, choices, false)
}

/// [`radio_list_keyed`] with each choice's detail on a line of its own under its label, for
/// details that say what the choice means ("invite-only", "anyone in the space"). The details
/// start at one edge under the labels; beside labels of different lengths they started
/// wherever the label ended. The mark stands in the middle of its two lines.
pub(crate) fn radio_list_described(
    ui: &crate::ui::Ui,
    t: &Theme,
    group: &str,
    label: &str,
    keep: bool,
    choices: Vec<Choice>,
) -> AnyView {
    radio_rows(ui, t, group, label, keep, choices, true)
}

fn radio_rows(
    ui: &crate::ui::Ui,
    t: &Theme,
    group: &str,
    label: &str,
    keep: bool,
    choices: Vec<Choice>,
    described: bool,
) -> AnyView {
    let rows = choices.len();
    let height = if described {
        crate::theme::radio_row_described()
    } else {
        size::radio_row()
    };
    let mut marks = Column::new().align(Align::Stretch);
    let mut labels = Column::new().align(Align::Start);
    for choice in choices {
        let (mut pick, on) = (choice.pick, choice.on);
        let kept = keep.then(|| ui.kept_ref(&format!("{group}/{}", choice.name)));
        let radio = Radio::new(on)
            .name(choice.name)
            .arrows_select(false)
            .row(height)
            .on_select(move || {
                // A click on the checked row changes nothing.
                if !on {
                    pick();
                }
            });
        let radio: AnyView = match kept {
            Some(reference) => boxed(crate::ui::AnyViewRef::new(reference, radio)),
            None => boxed(radio),
        };
        marks = marks.child(radio);
        if described {
            // The muted ink holds 4.5:1 on every card and dialog ground.
            let mut lines = Column::new()
                .height(height)
                .align(Align::Start)
                .justify(schnellui::widgets::Justify::Center)
                .child(Text::new(choice.label).size(text::body()));
            if let Some(detail) = choice.detail {
                lines = lines.child(muted(t, detail));
            }
            labels = labels.child(lines);
            continue;
        }
        let mut row = Row::new()
            .height(height)
            .gap(space::s())
            .align(Align::Center);
        // A choice without a swatch adds no child, so no gap either.
        if let Some(colors) = choice.swatch {
            row = row.child(swatch_row(t, colors, choice.split));
        }
        let mut row = row.child(Text::new(choice.label).size(text::body()));
        if let Some(detail) = choice.detail {
            row = row.child(muted(t, detail));
        }
        labels = labels.child(row);
    }
    // The labels start after the mark and the gap that follows it.
    let labels = Pad::insets(EdgeInsets {
        left: size::RADIO + space::s(),
        ..EdgeInsets::default()
    })
    .child(labels);
    // The rows span the content they stand in, as its fields do, so the wash and the focus
    // ring of a row have the same edges in every card and dialog. A stack places its children
    // out of flow, so it cannot take the width of its longest label. The list stands in by
    // the room the wash takes before the dot at both ends, so a scroll area that ends at the
    // column's edge cuts neither side of the ring.
    boxed(with_role(
        with_label(
            Row::new()
                .child(Column::new().width(space::s()))
                .child(
                    schnellui::widgets::Flex::new()
                        .grow(crate::theme::GROW)
                        .basis(space::none())
                        .child(
                            Stack::new()
                                .fill()
                                .height(height * rows as f32)
                                .child(labels)
                                .child(marks),
                        ),
                )
                .child(Column::new().width(space::s())),
            label,
        ),
        Role::Group,
    ))
}
