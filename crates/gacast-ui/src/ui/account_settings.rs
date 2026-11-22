//! Deactivating the account and its emails and phone numbers: the keys of the two Account
//! cards and the dialog, and the Ui methods behind their buttons.

use std::cell::{Cell, RefCell};

use gacast_core::{Command, DeactivateStep, EmailStep, Message, PendingOp, SignIn, ThreePid};
use zeroize::{Zeroize, Zeroizing};

use super::{Ui, active_account};

/// What the user typed into the dialog and the card. Kept outside the views, so a rebuild
/// keeps it.
#[derive(Default)]
pub(crate) struct AccountForms {
    pub deactivate_password: RefCell<String>,
    pub erase: Cell<bool>,
    pub email: RefCell<String>,
    pub email_password: RefCell<String>,
    /// The address whose Remove was clicked and waits for the confirmation.
    pub confirm_remove: RefCell<Option<ThreePid>>,
}

/// The Deactivate account dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeactivateKey {
    pub sign_in: SignIn,
    pub user: String,
    pub step: DeactivateStep,
    pub pending: bool,
    pub error: Option<Message>,
}

/// The Email and phone card of Account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ThreePidKey {
    pub sign_in: SignIn,
    pub list: Option<Vec<ThreePid>>,
    pub email: EmailStep,
    pub managed: Option<String>,
    pub loading: bool,
    pub removing: bool,
    pub adding: bool,
    pub load_error: Option<Message>,
    pub remove_error: Option<Message>,
    pub add_error: Option<Message>,
    /// The address that waits for the user to confirm its removal.
    pub confirm_remove: Option<ThreePid>,
}

impl Ui {
    /// `None` while the dialog is closed.
    pub(crate) fn deactivate_key(&self) -> Option<DeactivateKey> {
        self.with_state(|s| {
            if s.deactivate == DeactivateStep::Idle {
                return None;
            }
            let account = active_account(s)?;
            Some(DeactivateKey {
                sign_in: account.sign_in,
                user: account.id.as_str().to_owned(),
                step: s.deactivate.clone(),
                pending: s.pending.contains(&PendingOp::DeactivateAccount),
                error: s.error_of(PendingOp::DeactivateAccount).cloned(),
            })
        })
    }

    /// `None` when no account is signed in.
    pub(crate) fn threepid_key(&self) -> Option<ThreePidKey> {
        self.with_state(|s| {
            Some(ThreePidKey {
                sign_in: active_account(s)?.sign_in,
                list: s.threepids.list.clone(),
                email: s.threepids.email.clone(),
                managed: s.threepids.managed.clone(),
                loading: s.pending.contains(&PendingOp::LoadThreePids),
                removing: s.pending.contains(&PendingOp::RemoveThreePid),
                adding: s.pending.contains(&PendingOp::AddEmail),
                load_error: s.error_of(PendingOp::LoadThreePids).cloned(),
                remove_error: s.error_of(PendingOp::RemoveThreePid).cloned(),
                add_error: s.error_of(PendingOp::AddEmail).cloned(),
                confirm_remove: self.inner.account_forms.confirm_remove.borrow().clone(),
            })
        })
    }

    /// Opens the Deactivate account dialog with an empty form.
    pub fn open_deactivate(&self) {
        let forms = &self.inner.account_forms;
        forms.deactivate_password.borrow_mut().zeroize();
        forms.erase.set(false);
        self.dispatch(Command::AskDeactivate);
    }

    /// Closes it and forgets the typed password.
    pub fn close_deactivate(&self) {
        self.inner
            .account_forms
            .deactivate_password
            .borrow_mut()
            .zeroize();
        self.dispatch(Command::CloseDeactivate);
    }

    pub fn deactivate_is_open(&self) -> bool {
        self.deactivate_key().is_some()
    }

    pub(crate) fn set_deactivate_password(&self, typed: &str) {
        let mut field = self.inner.account_forms.deactivate_password.borrow_mut();
        field.zeroize();
        field.push_str(typed);
        drop(field);
        self.note_deactivate_filled();
    }

    /// Tells Deactivate whether the password field has text.
    pub(crate) fn note_deactivate_filled(&self) {
        let now = !self
            .inner
            .account_forms
            .deactivate_password
            .borrow()
            .is_empty();
        let filled = self.inner.sig.deactivate_filled;
        if filled.peek(|was| *was != now) {
            filled.set(now);
        }
    }

    pub(crate) fn deactivate_password(&self) -> String {
        self.inner
            .account_forms
            .deactivate_password
            .borrow()
            .clone()
    }

    pub fn set_erase(&self, on: bool) {
        self.inner.account_forms.erase.set(on);
    }

    pub fn erase(&self) -> bool {
        self.inner.account_forms.erase.get()
    }

    /// Sends the deactivation with the typed password and the erase choice.
    pub fn submit_deactivate(&self) {
        let password = Zeroizing::new(self.deactivate_password());
        let erase = self.erase();
        self.dispatch(Command::DeactivateAccount { password, erase });
    }

    pub(crate) fn email_text(&self) -> String {
        self.inner.account_forms.email.borrow().clone()
    }

    pub(crate) fn set_email_text(&self, typed: &str) {
        *self.inner.account_forms.email.borrow_mut() = typed.to_owned();
        self.note_email_filled();
    }

    /// Follows whether the address and the password hold text.
    pub(crate) fn note_email_filled(&self) {
        let forms = &self.inner.account_forms;
        let now = (
            !forms.email.borrow().trim().is_empty(),
            !forms.email_password.borrow().is_empty(),
        );
        let filled = self.inner.sig.email_filled;
        if filled.peek(|was| *was != now) {
            filled.set(now);
        }
    }

    pub(crate) fn email_password(&self) -> String {
        self.inner.account_forms.email_password.borrow().clone()
    }

    pub(crate) fn set_email_password(&self, typed: &str) {
        {
            let mut field = self.inner.account_forms.email_password.borrow_mut();
            field.zeroize();
            field.push_str(typed);
        }
        self.note_email_filled();
    }

    /// Asks the server to mail a link to the typed address.
    pub fn submit_email(&self) {
        let email = self.email_text();
        self.dispatch(Command::RequestEmailToken { email });
    }

    /// The user clicked the mailed link: adds the address with the typed password.
    pub fn submit_email_clicked(&self) {
        let password = Zeroizing::new(self.email_password());
        self.inner
            .account_forms
            .email_password
            .borrow_mut()
            .zeroize();
        self.note_email_filled();
        self.dispatch(Command::AddEmail { password });
    }

    pub fn cancel_email(&self) {
        let forms = &self.inner.account_forms;
        forms.email_password.borrow_mut().zeroize();
        forms.email.borrow_mut().clear();
        self.note_email_filled();
        self.dispatch(Command::CancelAddEmail);
    }

    /// The added address is not typed again: the field empties.
    pub(crate) fn email_added(&self) {
        let forms = &self.inner.account_forms;
        forms.email.borrow_mut().clear();
        forms.email_password.borrow_mut().zeroize();
        self.note_email_filled();
    }

    /// Remove was clicked on `id`: the row asks for a confirmation first.
    pub fn ask_remove_threepid(&self, id: ThreePid) {
        *self.inner.account_forms.confirm_remove.borrow_mut() = Some(id);
    }

    /// The row's question goes away without removing anything.
    pub fn cancel_remove_threepid(&self) {
        self.inner.account_forms.confirm_remove.borrow_mut().take();
    }

    /// The user confirmed: removes the address.
    pub fn confirm_remove_threepid(&self) {
        let id = self.inner.account_forms.confirm_remove.borrow_mut().take();
        if let Some(id) = id {
            self.dispatch(Command::RemoveThreePid(id));
        }
    }
}
