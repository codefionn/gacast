//! The user's own layouts in the window: choosing one, the editor with its draft, saving,
//! deleting, and the export and import of layout files.

use gacast_core::{Command, Message};
use schnellui::scene::Color;

use super::SettingsTab;
use super::Ui;
use crate::layouts::{self, CustomLayout, Draft, Editor, Group, LayoutError};
use crate::theme::{Layout, LayoutId};
use gacast_core::Selection;

/// What the user chose in the Appearance list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutChoice {
    Builtin(LayoutId),
    /// A layout of the user's, by its uuid.
    Custom(String),
}

impl LayoutChoice {
    /// The id the app stores under `ui.layout`.
    #[must_use]
    pub fn code(&self) -> String {
        match self {
            LayoutChoice::Builtin(id) => id.code().to_owned(),
            LayoutChoice::Custom(id) => format!("{}{id}", layouts::ID_PREFIX),
        }
    }
}

/// What the Appearance card says about the last export or import.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LayoutNote {
    None,
    /// A layout file was written to `path`. `copied` says how Copy path went.
    Exported {
        path: String,
        copied: Option<bool>,
    },
    /// A layout file became the custom layout called so.
    Imported(String),
    /// A file was refused. Nothing changed.
    Refused(LayoutError),
    /// The file could not be written or read.
    Failed(Message),
}

/// A question about layouts the user has to answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LayoutAsk {
    /// Cancel with unsaved changes.
    Discard,
    /// Delete the custom layout with this uuid.
    Delete(String),
}

/// How long a slider must rest before the window follows it.
const SLIDER_REST: std::time::Duration = std::time::Duration::from_millis(400);

impl Ui {
    /// The layouts of the user's own, in the order they were made.
    #[must_use]
    pub fn custom_layouts(&self) -> Vec<CustomLayout> {
        self.inner.customs.borrow().clone()
    }

    /// Sets the user's layouts before the first frame. Nothing is stored.
    pub fn set_custom_layouts(&self, list: Vec<CustomLayout>) {
        *self.inner.customs.borrow_mut() = list;
        self.apply_layout();
    }

    /// Sets the layout from a stored id (`system`, a built-in id or `custom:<uuid>`) before the
    /// first frame. An id that names nothing leaves the layout alone. Nothing is stored.
    pub fn set_layout_code(&self, code: &str) {
        let (code, size) = crate::theme::split_layout_code(code);
        self.inner.size.set(size);
        if let Some(id) = layouts::custom_id(code) {
            if self.inner.customs.borrow().iter().any(|c| c.id == id) {
                *self.inner.custom_active.borrow_mut() = Some(id.to_owned());
                self.apply_layout();
            }
        } else if let Some(id) = LayoutId::from_code(code) {
            self.set_layout(id);
        }
    }

    /// What the window shows: a built-in layout, or one of the user's.
    #[must_use]
    pub fn layout_choice(&self) -> LayoutChoice {
        match self.inner.custom_active.borrow().clone() {
            Some(id) if self.inner.customs.borrow().iter().any(|c| c.id == id) => {
                LayoutChoice::Custom(id)
            }
            _ => LayoutChoice::Builtin(self.inner.layout.get()),
        }
    }

    /// The saved custom layout in use, if the choice is one.
    pub(super) fn custom_layout_now(&self) -> Option<CustomLayout> {
        let active = self.inner.custom_active.borrow().clone()?;
        self.inner
            .customs
            .borrow()
            .iter()
            .find(|c| c.id == active)
            .cloned()
    }

    /// The Appearance list: switches to the user's layout `id` and sends `SetLayout`.
    pub fn choose_custom(&self, id: &str) {
        if self.layout_choice() == LayoutChoice::Custom(id.to_owned())
            || !self.inner.customs.borrow().iter().any(|c| c.id == id)
        {
            return;
        }
        *self.inner.custom_active.borrow_mut() = Some(id.to_owned());
        self.apply_layout();
        self.inner.layout_switched.set(true);
        self.dispatch(Command::SetLayout(self.layout_code()));
    }

    fn store_layouts(&self) {
        let list = layouts::list_to_json(&self.inner.customs.borrow());
        self.dispatch(Command::SetLayouts(list));
    }

    /// Rebuilds the General page: the list or the note on it changed.
    fn refresh_page(&self) {
        self.inner.regions.settings_page.mark_stale();
    }

    /// The names a layout may not take: the built-in ones in the window's language, and the
    /// user's layouts except `except`.
    fn taken_names(&self, except: Option<&str>) -> Vec<String> {
        use strum::IntoEnumIterator as _;
        let mut taken: Vec<String> = LayoutId::iter()
            .map(|id| self.t(&format!("appearance.layout.{}", id.key())))
            .collect();
        taken.extend(
            self.inner
                .customs
                .borrow()
                .iter()
                .filter(|c| Some(c.id.as_str()) != except)
                .map(|c| c.name.clone()),
        );
        taken
    }

    pub(crate) fn settings_page_key(&self) -> (super::SettingsTab, bool, bool) {
        let narrow = self.editing() && !crate::stage::beside(self.inner.window.get().0);
        (self.settings_tab(), narrow, self.echo_page())
    }

    pub(crate) fn preview_key(&self) -> Option<(u64, bool)> {
        let narrow = !crate::stage::beside(self.inner.window.get().0);
        self.inner
            .editor
            .borrow()
            .as_ref()
            .map(|e| (e.revision, narrow))
    }

    // -----------------------------------------------------------------------------------
    // The editor
    // -----------------------------------------------------------------------------------

    /// Whether the Edit layout page is open.
    #[must_use]
    pub fn editing(&self) -> bool {
        self.inner.editor.borrow().is_some()
    }

    /// True while the Edit layout page is on screen: the editor is open, the
    /// Profile area shows and its General tab is selected, and no question (Drop changes,
    /// Delete) covers it. The undo shortcuts act only then, so elsewhere the chord reaches the
    /// focused text field.
    pub fn editor_page_showing(&self) -> bool {
        self.editing()
            && self.inner.layout_ask.borrow().is_none()
            && self.with_state(|s| s.selection == Selection::Profile)
            && self.settings_tab() == SettingsTab::General
    }

    /// Reads the open editor.
    pub(crate) fn with_editor<R>(&self, f: impl FnOnce(&Editor) -> R) -> Option<R> {
        self.inner.editor.borrow().as_ref().map(f)
    }

    /// The draft being edited.
    #[must_use]
    pub fn editor_draft(&self) -> Option<Draft> {
        self.with_editor(|e| e.draft.clone())
    }

    fn open_editor(&self, editor: Editor) {
        *self.inner.editor.borrow_mut() = Some(editor);
        self.inner.sig.editor_rev.set(0);
        *self.inner.layout_note.borrow_mut() = LayoutNote::None;
        self.inner.page_scroll.set(Self::TOP);
        self.apply_layout();
        self.refresh_page();
    }

    fn close_editor(&self) {
        self.inner.slider_pending.borrow_mut().take();
        *self.inner.editor.borrow_mut() = None;
        *self.inner.layout_ask.borrow_mut() = None;
        self.apply_layout();
        self.refresh_page();
    }

    /// Customize: copies the layout in use into a new custom one and opens the editor. `dark`
    /// says whether the window shows a dark theme, which decides what Follow the system copies.
    pub fn customize(&self, dark: bool) {
        if self.editing() {
            return;
        }
        let (layout, is_dark) = match self.custom_layout_now() {
            Some(custom) => (custom.layout, custom.dark),
            None => {
                // The copy starts as the window looks: these colors at this size.
                let (layout, is_dark) = layouts::copy_of(self.inner.layout.get(), dark);
                (layout.sized(self.size()), is_dark)
            }
        };
        let source = match self.layout_choice() {
            LayoutChoice::Custom(id) => self
                .inner
                .customs
                .borrow()
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.name.clone())
                .unwrap_or_default(),
            LayoutChoice::Builtin(_) => self.t(&format!("appearance.layout.{}", layout.id.key())),
        };
        let name = layouts::unique_name(
            &self.f("layout.copy_name", &[("name", &source)]),
            &self.taken_names(None),
        );
        let draft = Draft { name, layout };
        self.open_editor(Editor::new(layouts::new_id(), true, is_dark, draft));
    }

    /// Edit: opens the editor on the user's layout `id`.
    pub fn edit_custom(&self, id: &str) {
        if self.editing() {
            return;
        }
        let Some(custom) = self
            .inner
            .customs
            .borrow()
            .iter()
            .find(|c| c.id == id)
            .cloned()
        else {
            return;
        };
        let draft = Draft {
            name: custom.name,
            layout: custom.layout,
        };
        self.open_editor(Editor::new(custom.id, false, custom.dark, draft));
    }

    /// Changes the draft. `rebuild` redraws the page after the change: a slider or the name
    /// field being typed in must keep its widget, so those pass false.
    fn edit(&self, key: &str, rebuild: bool, focus: Option<String>, f: impl FnOnce(&mut Draft)) {
        let revision = {
            let mut editor = self.inner.editor.borrow_mut();
            let Some(editor) = editor.as_mut() else {
                return;
            };
            if !editor.edit(key, f) {
                return;
            }
            editor.revision
        };
        self.inner.sig.editor_rev.set(revision);
        if rebuild {
            self.rebuilt_by_edit(focus);
        }
    }

    /// The page and, when the layout in use is the one edited, the whole window follow the
    /// draft. `focus` is the control that keeps the keyboard.
    fn rebuilt_by_edit(&self, focus: Option<String>) {
        self.inner.slider_pending.borrow_mut().take();
        *self.inner.focus_key.borrow_mut() = focus;
        self.refresh_page();
        let before = self.inner.sig.layout.get();
        self.apply_layout();
        // A rebuilt root replaces the page too, and keeps the keyboard where `focus` says.
        if self.inner.sig.layout.get() != before {
            self.inner.layout_switched.set(true);
        }
    }

    pub fn editor_set_name(&self, name: &str) {
        let name = name.to_owned();
        self.edit("name", false, None, move |d| d.name = name);
    }

    /// Sets a color of the draft. The page is rebuilt and nothing keeps the keyboard.
    pub fn editor_set_color(&self, key: &str, color: Color) {
        self.set_color(key, color, None);
    }

    /// A color typed into the hex field of `key`: the field keeps the keyboard.
    pub(crate) fn editor_type_color(&self, key: &str, color: Color) {
        self.set_color(key, color, Some(format!("editor/hex/{key}")));
    }

    /// A preset clicked: the preset keeps the keyboard.
    pub(crate) fn editor_preset(&self, key: &str, color: Color, index: usize) {
        self.set_color(key, color, Some(format!("editor/preset/{index}")));
    }

    fn set_color(&self, key: &str, color: Color, focus: Option<String>) {
        let Some(token) = layouts::color_token(key) else {
            return;
        };
        self.edit(&format!("color.{key}"), true, focus, |d| {
            (token.set)(&mut d.layout, color);
        });
    }

    /// A slider or a field of a number. Clamped to the token's range.
    pub fn editor_set_number(&self, group: Group, key: &str, value: f32) {
        self.edit(&format!("{}.{key}", group.key()), false, None, |d| {
            layouts::set_number(&mut d.layout, group, key, value);
        });
        let kind = if group == Group::Type {
            "number"
        } else {
            "slider"
        };
        self.follow_slider(&format!("editor/{kind}/{}.{key}", group.key()), false);
    }

    /// When the layout in use is the one edited, the whole window follows a slider at once and
    /// the slider keeps the keyboard. Otherwise only the preview changes.
    ///
    /// `moves_others`: the slider sets other sliders of the page, as the type scale does. The
    /// page then rebuilds once the slider rests, so their thumbs show the new values.
    fn follow_slider(&self, focus: &str, moves_others: bool) {
        let active =
            self.inner.editor.borrow().as_ref().is_some_and(|e| {
                self.inner.custom_active.borrow().as_deref() == Some(e.id.as_str())
            });
        if active || moves_others {
            // Rebuilding now would replace the slider under the pointer and end the drag. The
            // window follows once the slider has been still for a moment, or at the next edit.
            *self.inner.slider_pending.borrow_mut() =
                Some((std::time::Instant::now(), focus.to_owned()));
        }
    }

    /// Whether a slider edit of the layout in use waits to reach the whole window. The window
    /// host keeps waking the window while it does, so the edit lands without further input.
    pub fn slider_edit_pending(&self) -> bool {
        self.inner.slider_pending.borrow().is_some()
    }

    /// Applies slider edits the window has not followed yet. `updates` calls it once no slider
    /// has moved for [`SLIDER_REST`]; `force` applies them at once.
    pub fn flush_slider_edits(&self, force: bool) {
        let due = match &*self.inner.slider_pending.borrow() {
            Some((at, _)) => force || at.elapsed() >= SLIDER_REST,
            None => false,
        };
        if !due {
            return;
        }
        let pending = self.inner.slider_pending.borrow_mut().take();
        if let Some((_, focus)) = pending {
            self.rebuilt_by_edit(Some(focus));
        }
    }

    /// Sets every size of the type scale to the base size times `scale`.
    pub fn editor_set_type_scale(&self, scale: f32) {
        self.edit("type.scale", false, None, |d| {
            for key in crate::theme::Texts::NAMES {
                if let Some(base) = crate::theme::Texts::BASE.get(key) {
                    layouts::set_number(&mut d.layout, Group::Type, key, base * scale);
                }
            }
        });
        self.follow_slider("editor/slider/type.scale", true);
    }

    /// The color token the preset palette sets.
    pub fn editor_select_color(&self, key: &str) {
        let Some(token) = layouts::color_token(key) else {
            return;
        };
        if let Some(editor) = self.inner.editor.borrow_mut().as_mut() {
            editor.selected = token.key;
        }
        *self.inner.focus_key.borrow_mut() = Some(format!("editor/pick/{key}"));
        self.refresh_page();
    }

    pub fn editor_undo(&self) {
        let done = self
            .inner
            .editor
            .borrow_mut()
            .as_mut()
            .is_some_and(Editor::undo);
        self.after_history(done, "editor/undo");
    }

    pub fn editor_redo(&self) {
        let done = self
            .inner
            .editor
            .borrow_mut()
            .as_mut()
            .is_some_and(Editor::redo);
        self.after_history(done, "editor/redo");
    }

    pub fn editor_reset(&self) {
        let done = self
            .inner
            .editor
            .borrow_mut()
            .as_mut()
            .is_some_and(Editor::reset);
        self.after_history(done, "editor/reset");
    }

    fn after_history(&self, done: bool, focus: &str) {
        if !done {
            return;
        }
        let revision = self.with_editor(|e| e.revision).unwrap_or_default();
        self.inner.sig.editor_rev.set(revision);
        self.rebuilt_by_edit(Some(focus.to_owned()));
    }

    #[must_use]
    pub fn editor_can_undo(&self) -> bool {
        self.with_editor(Editor::can_undo).unwrap_or(false)
    }

    #[must_use]
    pub fn editor_can_redo(&self) -> bool {
        self.with_editor(Editor::can_redo).unwrap_or(false)
    }

    /// Whether Save may write the draft: it has a name and every text is readable.
    #[must_use]
    pub fn editor_can_save(&self) -> bool {
        self.with_editor(|e| {
            layouts::clean_name(&e.draft.name).is_some()
                && layouts::unreadable(&e.draft.layout).is_none()
                && (e.dirty() || e.is_new)
        })
        .unwrap_or(false)
    }

    /// Writes the draft to the list and closes the editor. A new layout becomes the one in use.
    pub fn editor_save(&self) {
        if !self.editor_can_save() {
            return;
        }
        let Some(editor) = self.inner.editor.borrow().clone() else {
            return;
        };
        let name = layouts::clean_name(&editor.draft.name).unwrap_or_default();
        let name = layouts::unique_name(&name, &self.taken_names(Some(&editor.id)));
        let custom = CustomLayout {
            id: editor.id.clone(),
            name,
            dark: editor.dark,
            layout: editor.draft.layout,
        };
        {
            let mut list = self.inner.customs.borrow_mut();
            match list.iter_mut().find(|c| c.id == custom.id) {
                Some(slot) => *slot = custom,
                None => list.push(custom),
            }
        }
        if editor.is_new {
            *self.inner.custom_active.borrow_mut() = Some(editor.id.clone());
        }
        self.close_editor();
        self.store_layouts();
        if editor.is_new {
            self.inner.layout_switched.set(true);
            self.dispatch(Command::SetLayout(self.layout_code()));
        }
    }

    /// Cancel and Back: closes the editor, or asks first when there are unsaved changes.
    pub fn editor_cancel(&self) {
        match self.with_editor(Editor::dirty) {
            Some(true) => {
                *self.inner.layout_ask.borrow_mut() = Some(LayoutAsk::Discard);
            }
            Some(false) => self.close_editor(),
            None => {}
        }
    }

    // -----------------------------------------------------------------------------------
    // Questions
    // -----------------------------------------------------------------------------------

    /// Delete on a custom layout asks first.
    pub fn ask_delete(&self, id: &str) {
        if self.inner.customs.borrow().iter().any(|c| c.id == id) {
            *self.inner.layout_ask.borrow_mut() = Some(LayoutAsk::Delete(id.to_owned()));
        }
    }

    /// The question's "no": the editor or the list stays as it is.
    pub fn layout_ask_dismiss(&self) {
        *self.inner.layout_ask.borrow_mut() = None;
    }

    /// The question's "yes": drops the unsaved changes, or deletes the layout.
    pub fn layout_ask_confirm(&self) {
        let ask = self.inner.layout_ask.borrow_mut().take();
        match ask {
            Some(LayoutAsk::Discard) => self.close_editor(),
            Some(LayoutAsk::Delete(id)) => {
                let was_active = self.layout_choice() == LayoutChoice::Custom(id.clone());
                self.inner.customs.borrow_mut().retain(|c| c.id != id);
                self.store_layouts();
                if was_active {
                    *self.inner.custom_active.borrow_mut() = None;
                    self.inner.layout.set(LayoutId::System);
                    self.apply_layout();
                    self.inner.layout_switched.set(true);
                    self.dispatch(Command::SetLayout(self.layout_code()));
                }
                self.refresh_page();
            }
            None => {}
        }
    }

    // -----------------------------------------------------------------------------------
    // Files
    // -----------------------------------------------------------------------------------

    /// Export: the app writes `<name>.gacast-layout.json` to the Downloads folder.
    pub fn export_custom(&self, id: &str) {
        let Some(custom) = self
            .inner
            .customs
            .borrow()
            .iter()
            .find(|c| c.id == id)
            .cloned()
        else {
            return;
        };
        *self.inner.layout_note.borrow_mut() = LayoutNote::None;
        self.refresh_page();
        self.dispatch(Command::ExportLayout {
            name: layouts::file_stem(&custom.name),
            json: layouts::to_json(&custom),
        });
    }

    /// Import layout: the app opens the system's open-file dialog.
    pub fn import_layout(&self) {
        *self.inner.layout_note.borrow_mut() = LayoutNote::None;
        self.refresh_page();
        self.dispatch(Command::ImportLayout {
            title: self.t("layout.import.title"),
            filter: self.t("layout.import.filter"),
        });
    }

    /// Copy path: puts the exported file's path on the clipboard.
    pub fn copy_layout_path(&self) {
        let path = match &*self.inner.layout_note.borrow() {
            LayoutNote::Exported { path, .. } => path.clone(),
            _ => return,
        };
        let copied = self.inner.clipboard.borrow().write_text(&path).is_ok();
        *self.inner.layout_note.borrow_mut() = LayoutNote::Exported {
            path,
            copied: Some(copied),
        };
        self.refresh_page();
    }

    /// What the last export or import said.
    pub(crate) fn layout_note(&self) -> LayoutNote {
        self.inner.layout_note.borrow().clone()
    }

    /// Why the last export or import failed, in the language of the window: the picker or the
    /// read said no, or the file did not hold a layout. `None` when it did not fail.
    #[must_use]
    pub fn layout_problem(&self) -> Option<String> {
        match self.layout_note() {
            LayoutNote::Failed(message) => Some(self.m(&message)),
            LayoutNote::Refused(error) => Some(self.layout_error_text(&error)),
            _ => None,
        }
    }

    pub(super) fn layout_exported(&self, result: Result<String, Message>) {
        *self.inner.layout_note.borrow_mut() = match result {
            Ok(path) => LayoutNote::Exported { path, copied: None },
            Err(message) => LayoutNote::Failed(message),
        };
        self.refresh_page();
    }

    /// The text of the file the user picked, or why it could not be read. The whole file is
    /// checked first: a file with any problem changes nothing but the note.
    pub(super) fn layout_file_picked(&self, result: Result<String, Message>) {
        let note = match result {
            Err(message) => LayoutNote::Failed(message),
            Ok(text) => match layouts::from_json(&text) {
                Err(error) => LayoutNote::Refused(error),
                Ok(loaded) => {
                    let name = layouts::unique_name(&loaded.name, &self.taken_names(None));
                    self.inner.customs.borrow_mut().push(CustomLayout {
                        id: layouts::new_id(),
                        name: name.clone(),
                        dark: loaded.dark,
                        layout: loaded.layout,
                    });
                    self.store_layouts();
                    LayoutNote::Imported(name)
                }
            },
        };
        // A refusal takes the keyboard to its line, which scrolls the line into view.
        if matches!(note, LayoutNote::Refused(_)) {
            *self.inner.focus_key.borrow_mut() = Some(crate::views::LAYOUT_NOTE_FOCUS.to_owned());
        }
        *self.inner.layout_note.borrow_mut() = note;
        self.refresh_page();
    }

    /// The words for a refused file.
    #[must_use]
    pub fn layout_error_text(&self, error: &LayoutError) -> String {
        match error {
            LayoutError::NotJson => self.t("layout.error.not_json"),
            LayoutError::NotLayout => self.t("layout.error.not_layout"),
            LayoutError::Version(version) => {
                self.f("layout.error.version", &[("version", version)])
            }
            LayoutError::Missing(token) => self.f("layout.error.missing", &[("token", token)]),
            LayoutError::Invalid(token) => self.f("layout.error.invalid", &[("token", token)]),
            LayoutError::OutOfRange {
                token,
                value,
                min,
                max,
            } => self.f(
                "layout.error.range",
                &[
                    ("token", token),
                    ("value", &self.number(*value)),
                    ("min", &self.number(*min)),
                    ("max", &self.number(*max)),
                ],
            ),
            LayoutError::Contrast(pair) => self.f(
                "layout.error.contrast",
                &[
                    ("text", &self.t(&format!("layout.color.{}", pair.text))),
                    ("ground", &self.t(&format!("layout.color.{}", pair.ground))),
                    ("ratio", &self.decimal(pair.ratio)),
                ],
            ),
        }
    }

    /// The preview's window: a second [`Ui`] with fixture rooms and messages, made once. The
    /// preview builds real views from it under the draft's layout.
    pub(crate) fn preview_ui(&self) -> Ui {
        let ui = match self.inner.preview.borrow().as_ref() {
            Some(ui) => ui.clone(),
            None => crate::fixtures::preview_window(self.language()),
        };
        // The preview speaks the language the window speaks now.
        *ui.inner.locale.borrow_mut() = self.inner.locale.borrow().clone();
        *self.inner.preview.borrow_mut() = Some(ui.clone());
        ui
    }

    /// The layout the editor draws its preview in.
    pub(crate) fn preview_layout(&self) -> Layout {
        self.with_editor(|e| e.draft.layout)
            .unwrap_or_else(|| self.layout())
    }
}
