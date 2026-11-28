//! A picture or a video of a message made bigger: a dialog as large as the window allows, the
//! file's name and Close over it, and under a video its controls once it plays. Escape and a
//! click on the scrim close it, as they close every dialog.
//!
//! The picture is drawn from the pixels the timeline already has, scaled down to fit the
//! window less the dialog's edges and never up past its own size; a small one stands in the
//! middle of the dialog.
//! A video plays in the same player as its row: the row and the viewer show one clip.

use std::cell::RefCell;
use std::rc::Rc;

use gacast_core::{
    Attachment, MediaId, MediaState, Thumbnail, TimelineBody, TimelineItem, VideoAttachment,
};
use schnellui::widgets::{
    Align, AnyView, ButtonAppearance, Column, Flex, Image, Justify, Row, Text, Theme,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, button, dialog_shell_wide};
use super::message::{note, picture_place, save_button, save_note, square_icon_button};
use crate::theme::{GROW, SHRINK, size, space, text};
use crate::ui::{EnlargedKey, Ui};

/// Names the tests click.
pub mod names {
    /// The button in the corner of the viewer.
    pub const CLOSE: &str = "Close";
}

/// The viewer of the picture or the video of `key`'s message.
pub(super) fn dialog(ui: &Ui, t: &Theme, key: &EnlargedKey) -> AnyView {
    let item = &key.item;
    let window = ui.inner.window.get();
    let (file, (shown, media_w)) = match &item.body {
        TimelineBody::Image(file) => (&**file, picture(ui, t, file, window)),
        TimelineBody::Video(video) => (&video.file, film(ui, t, item, video, window)),
        _ => return boxed(Column::new()),
    };
    let width = crate::theme::viewer_width(media_w, window);
    let body_w = crate::theme::viewer_body(width);
    let (close_ui, dismiss_ui) = (ui.clone(), ui.clone());
    // The name on one line beside Close: a long one loses its end, not the button.
    let mut head = Row::new()
        .width(body_w)
        .height(crate::theme::viewer_head())
        .gap(space::s())
        .align(Align::Center)
        .child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(
                    Text::new(file.name.clone())
                        .size(text::title())
                        .bold()
                        .ellipsis(),
                ),
        );
    // Save beside Close, as a file's card has it: the bigger picture is often the moment the
    // user wants to keep it, and the way back to the row's button was through Close.
    if file.media.is_some() {
        head = head.child(save_button(ui, t, item, file));
    }
    let head = head.child(square_icon_button(
        size::SMALL,
        ui.t("dialog.close"),
        MdIcon::outlined("close", outlined::ICON_CLOSE),
        t.text,
        move || close_ui.close_enlarged(),
    ));
    let mut body = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(head);
    // Where saving stands, under the head, as the row says it under the card.
    if let Some(line) = save_note(ui, t, item) {
        body = body.child(line);
    }
    let body = body.child(
        Row::new()
            .width(body_w)
            .justify(Justify::Center)
            .child(shown),
    );
    boxed(
        dialog_shell_wide(ui, t, file.name.clone(), width)
            .max_width(width)
            .child(body)
            .on_dismiss(move || dismiss_ui.close_enlarged()),
    )
}

/// The picture as large as the window allows, or its place while its pixels load or when
/// they could not be had. Returns the view and how wide it is.
fn picture(ui: &Ui, t: &Theme, file: &Attachment, window: (f32, f32)) -> (AnyView, f32) {
    let place = crate::theme::viewer_fit(window, file.width.zip(file.height), space::none());
    let Some(media) = &file.media else {
        return (
            picture_place(t, place, ui.t("message.uploading"), true, None),
            place.0,
        );
    };
    match ui.media_state(media) {
        None => {
            ui.want_media(media);
            (
                picture_place(t, place, ui.t("message.picture_loading"), true, None),
                place.0,
            )
        }
        Some(MediaState::Loading) => (
            picture_place(t, place, ui.t("message.picture_loading"), true, None),
            place.0,
        ),
        Some(MediaState::Ready(pixels)) => {
            // The size the sender gave, as the row has it: the pixels here may be a copy
            // scaled down to fit the timeline. A sender that gave none has the pixels' size.
            let (width, height) = crate::theme::viewer_fit(
                window,
                file.width
                    .zip(file.height)
                    .or(Some((pixels.width, pixels.height))),
                space::none(),
            );
            // Square corners: the picture stands alone in the dialog, and cutting round ones
            // into pixels drawn at twice their size meant scaling all of them on every build.
            // Scaled up here with a blend of the four pixels around each new one: the
            // renderer takes the nearest pixel, and a picture shown at twice its size had
            // stairs along every slanted edge.
            let (rgba, across, down) = smooth(media, &pixels, (width, height));
            let image = Image::from_shared_rgba(across, down, rgba)
                .alt(ui.f("message.picture", &[("name", &file.name)]))
                .size(width, height);
            (boxed(image), width)
        }
        Some(MediaState::Failed(_)) => {
            let (retry_ui, retry_media) = (ui.clone(), media.clone());
            let again = boxed(
                button(ui.t("message.picture_retry"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || retry_ui.retry_media(&retry_media)),
            );
            (
                picture_place(t, place, ui.t("message.picture_failed"), false, Some(again)),
                place.0,
            )
        }
    }
}

/// The video as large as the window allows with room for its controls under it, so the
/// picture keeps its size when they come with the first Play. Returns the view and how wide
/// it is.
fn film(
    ui: &Ui,
    t: &Theme,
    item: &TimelineItem,
    video: &VideoAttachment,
    window: (f32, f32),
) -> (AnyView, f32) {
    let below = crate::theme::viewer_controls();
    let place = crate::theme::viewer_fit(window, video.file.width.zip(video.file.height), below);
    let Some(media) = &video.file.media else {
        return (
            picture_place(t, place, ui.t("message.uploading"), true, None),
            place.0,
        );
    };
    if ui.audio_failed(media).is_some() {
        // The poster with the line the row has: it cannot play here either.
        let column = Column::new()
            .gap(space::xs())
            .align(Align::Start)
            .child(super::film::backdrop(ui, t, video, place))
            .child(note(
                MdIcon::outlined("error", outlined::ICON_ERROR),
                ui.t("message.video_failed"),
                t.attention,
            ));
        return (boxed(column), place.0);
    }
    (
        boxed(super::film::player(ui, t, item, video, media, place)),
        place.0,
    )
}

/// The last picture the viewer scaled up: which media, at what size, and its pixels.
type Smooth = (MediaId, u32, u32, Rc<[u8]>, u32, u32);

thread_local! {
    /// The blend is done once even though the dialog is built again on many changes of the
    /// window.
    static SMOOTH: RefCell<Option<Smooth>> = const { RefCell::new(None) };
}

/// The pixels of `media` scaled up to the size the viewer shows them at, from the cache when
/// the same picture was scaled to the same size before.
fn smooth(
    media: &MediaId,
    pixels: &Thumbnail,
    (width, height): (f32, f32),
) -> (Rc<[u8]>, u32, u32) {
    let key = (width.round() as u32, height.round() as u32);
    let cached = SMOOTH.with(|cache| {
        cache
            .borrow()
            .as_ref()
            .filter(|(id, w, h, ..)| id == media && (*w, *h) == key)
            .map(|(.., rgba, across, down)| (rgba.clone(), *across, *down))
    });
    if let Some(found) = cached {
        return found;
    }
    let (rgba, across, down) = crate::pictures::rounded(
        &pixels.rgba,
        (pixels.width, pixels.height),
        (width, height),
        space::none(),
    );
    let rgba: Rc<[u8]> = Rc::from(rgba);
    SMOOTH.with(|cache| {
        *cache.borrow_mut() = Some((media.clone(), key.0, key.1, rgba.clone(), across, down));
    });
    (rgba, across, down)
}
