//! The link preview card under a message: the page's picture, title and description, as the
//! homeserver described them. Only unencrypted rooms with the setting on get one.

use gacast_core::{LinkPreview, PreviewState, TimelineItem, preview_url};
use schnellui::widgets::{
    Align, AnyView, ButtonAppearance, Column, Flex, Image, Panel, Row, Theme,
};

use super::common::{boxed, inline_button, muted_wrapped};
use crate::theme::{GROW, SHRINK, size, space};
use crate::ui::Ui;

/// Names the tests click and read.
pub mod names {
    /// The prefix of the accessible name of a preview's picture; the page title follows.
    pub const PICTURE: &str = "Link preview";
}

/// The card for the first web link of `item`, or `None` when it has none to show. A link
/// whose preview is not asked for yet is asked for in the next frame.
pub(crate) fn card(ui: &Ui, t: &Theme, item: &TimelineItem) -> Option<AnyView> {
    let state = ui.with_state(|s| {
        let room = s.timeline.as_ref().map(|(r, _)| r.clone())?;
        let url = preview_url(s, &room, &item.body)?;
        Some((url.clone(), s.previews.get(&url).cloned()))
    });
    let (url, state) = state?;
    match state {
        None => {
            ui.want_preview(&url);
            None
        }
        // Loading shows nothing: a card that pops in is better than a box that may stay empty.
        Some(PreviewState::Loading | PreviewState::Failed(_)) => None,
        Some(PreviewState::Ready(preview)) => Some(view(ui, t, &url, &preview)),
    }
}

/// The size a preview picture of `width` by `height` pixels is drawn at.
fn fit(width: u32, height: u32) -> (f32, f32) {
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    let scale = (size::PREVIEW_IMAGE_MAX_W / w)
        .min(size::PREVIEW_IMAGE_MAX_H / h)
        .min(size::IMAGE_SCALE_MAX);
    (w * scale, h * scale)
}

fn view(ui: &Ui, t: &Theme, url: &str, preview: &LinkPreview) -> AnyView {
    let mut column = Column::new().gap(space::xs()).align(Align::Start);
    let title = preview.title.clone().unwrap_or_else(|| url.to_owned());
    // The picture stands beside the words, as a thumbnail: over them it left most of the card
    // empty beside a small picture.
    let picture = preview.image.as_ref().map(|pixels| {
        let (width, height) = fit(pixels.width, pixels.height);
        let (rgba, across, down) = crate::pictures::rounded(
            &pixels.rgba,
            (pixels.width, pixels.height),
            (width, height),
            size::ROW_RADIUS,
        );
        Image::from_rgba(across, down, rgba)
            .alt(ui.f("preview.picture", &[("title", &title)]))
            .size(width, height)
    });
    // The site the page is on, over its title, as a browser's address bar would show it: a
    // title alone did not say where the click goes.
    let site = crate::format::host(url)
        .split('/')
        .next()
        .unwrap_or_default();
    column = column.child(super::common::muted(t, site.to_owned()));
    let (open_ui, link) = (ui.clone(), url.to_owned());
    column = column.child(
        inline_button(title)
            .appearance(ButtonAppearance::Link)
            .on_click(move || (open_ui.inner.opener.borrow())(&link)),
    );
    if let Some(about) = &preview.description {
        column = column.child(muted_wrapped(t, about.clone()));
    }
    let mut content = Row::new().gap(space::s()).align(Align::Start);
    if let Some(picture) = picture {
        content = content.child(picture);
    }
    let content = content.child(
        Flex::new()
            .grow(GROW)
            .shrink(SHRINK)
            .basis(space::none())
            .min_width(space::none())
            .child(column),
    );
    // The card has its width and gives way in a pane that is narrower. Wider than a file's
    // card: at that width a title wrapped beside the picture and the card stood narrower
    // than the message over it.
    boxed(
        Row::new().child(
            Flex::new()
                .shrink(SHRINK)
                .basis(crate::theme::LINK_CARD)
                .min_width(space::none())
                .child(
                    // A bar of the accent down the card's left edge marks it as the link's
                    // card, apart from the message's own words. Its edge is the outline every
                    // field has: the separator's faint line left a card with no picture
                    // reading as a quote with no frame.
                    Panel::new()
                        .padding(space::none())
                        .radius(size::ROW_RADIUS)
                        .outline(t.outline)
                        .surface(t.surface_muted)
                        .child(
                            Row::new()
                                .align(Align::Stretch)
                                .child(
                                    Panel::new()
                                        .width(space::xs())
                                        .no_outline()
                                        .radius(size::ROW_RADIUS)
                                        .surface(t.accent),
                                )
                                .child(
                                    Flex::new()
                                        .grow(GROW)
                                        .shrink(SHRINK)
                                        .basis(space::none())
                                        .min_width(space::none())
                                        .child(
                                            schnellui::widgets::Pad::all(space::s()).child(content),
                                        ),
                                ),
                        ),
                ),
        ),
    )
}
