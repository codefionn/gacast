//! Leaving a room and inviting someone to the open room: the Ui methods behind the room
//! row's menu, the header buttons, the member panel's Invite button and the two dialogs.

use gacast_core::{Command, Message, RoomId, UserId, UserProfile, UserSearch};

use super::Ui;

/// The Invite dialog without the people it found, which `InviteRowsKey` carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InviteKey {
    pub room: RoomId,
    pub room_name: String,
    /// The person whose profile shows before Send invite.
    pub picked: Option<UserProfile>,
    pub sending: bool,
    pub error: Option<Message>,
}

/// What the people list of the Invite dialog shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InviteRowsKey {
    pub search: UserSearch,
    /// The people already in the room, as far as its member list is loaded: their rows say
    /// so and do not invite.
    pub in_room: Vec<gacast_core::UserId>,
}

impl InviteRowsKey {
    /// The first person found who is not in the room yet: Enter in the field takes them.
    pub(crate) fn first_invitable(&self) -> Option<&gacast_core::UserProfile> {
        match &self.search {
            UserSearch::Found(found) => found.iter().find(|p| !self.in_room.contains(&p.user)),
            _ => None,
        }
    }
}

impl Ui {
    /// Asks whether to leave the joined room `room`.
    pub fn ask_leave_room(&self, room: &RoomId) {
        // The keyboard starts on Cancel: Enter on a question about leaving must not leave.
        self.inner
            .room_focus
            .set(Some(crate::ui::DIALOG_FOCUS_LEAVE_CANCEL));
        self.dispatch(Command::AskLeaveRoom { room: room.clone() });
    }

    /// Asks whether to leave the open room.
    pub fn ask_leave_open_room(&self) {
        if let Some(room) = self.inner.timeline_room.borrow().clone() {
            self.ask_leave_room(&room);
        }
    }

    pub fn close_leave_room(&self) {
        self.dispatch(Command::CloseLeaveRoom);
    }

    /// Leaves the room of the Leave question, then forgets it.
    pub fn confirm_leave_room(&self) {
        if let Some(room) = self.with_state(|s| s.leave.as_ref().map(|l| l.room.clone())) {
            self.dispatch(Command::LeaveRoom { room });
        }
    }

    /// The user may invite people to the open room.
    #[must_use]
    pub fn can_invite(&self) -> bool {
        let Some(room) = self.inner.timeline_room.borrow().clone() else {
            return false;
        };
        self.with_state(|s| {
            s.room_rights
                .as_ref()
                .is_some_and(|(r, rights)| *r == room && rights.can_invite)
        })
    }

    /// Opens the Invite dialog of the open room, with an empty field.
    pub fn open_invite(&self) {
        if let Some(room) = self.inner.timeline_room.borrow().clone() {
            self.inner.invite_text.borrow_mut().clear();
            self.dispatch(Command::OpenInvite { room: room.clone() });
            // The rows of people already in the room say so: the member list is asked for
            // when it is not loaded yet.
            self.dispatch(Command::ListMembers { room });
        }
    }

    /// Opens the Invite dialog of the space `space`, with an empty field.
    pub fn open_space_invite(&self, space: &RoomId) {
        self.inner.invite_text.borrow_mut().clear();
        self.dispatch(Command::OpenInvite {
            room: space.clone(),
        });
    }

    pub fn close_invite(&self) {
        self.dispatch(Command::CloseInvite);
    }

    /// What the field of the Invite dialog holds.
    #[must_use]
    pub fn invite_text(&self) -> String {
        self.inner.invite_text.borrow().clone()
    }

    /// The user typed `text` in the Invite dialog. Core and the adapter wait until the typing
    /// stops before they search.
    pub fn set_invite_text(&self, text: &str) {
        text.clone_into(&mut self.inner.invite_text.borrow_mut());
        if let Some(room) = self.with_state(|s| s.invite.as_ref().map(|d| d.room.clone())) {
            self.dispatch(Command::SearchUsers {
                room,
                term: text.to_owned(),
            });
        }
    }

    /// Shows the profile of `user` before the invite goes.
    pub fn pick_invitee(&self, user: &UserId) {
        if let Some(room) = self.with_state(|s| s.invite.as_ref().map(|d| d.room.clone())) {
            self.dispatch(Command::PickInvitee {
                room,
                user: user.clone(),
            });
        }
    }

    pub fn clear_invitee(&self) {
        self.dispatch(Command::ClearInvitee);
    }

    /// Invites the person whose profile shows.
    pub fn send_invite(&self) {
        let picked = self.with_state(|s| {
            s.invite
                .as_ref()
                .and_then(|d| d.picked.as_ref().map(|p| (d.room.clone(), p.user.clone())))
        });
        if let Some((room, user)) = picked {
            self.dispatch(Command::SendInvite { room, user });
        }
    }

    pub(crate) fn invite_key(&self) -> Option<InviteKey> {
        self.with_state(|s| {
            let d = s.invite.as_ref()?;
            let room_name = s
                .rooms
                .iter()
                .find(|r| r.id == d.room)
                .map(|r| r.name.clone())
                // The dialog of a space, which is not in the room list.
                .or_else(|| {
                    let space = s.spaces.iter().find(|space| space.id == d.room)?;
                    Some(space.name.clone())
                })
                .unwrap_or_else(|| d.room.as_str().to_owned());
            Some(InviteKey {
                room: d.room.clone(),
                room_name,
                picked: d.picked.clone(),
                sending: d.sending,
                error: d.error.clone(),
            })
        })
    }

    pub(crate) fn invite_rows_key(&self) -> InviteRowsKey {
        self.with_state(|s| InviteRowsKey {
            search: s
                .invite
                .as_ref()
                .map_or(UserSearch::Empty, |d| d.search.clone()),
            in_room: s
                .invite
                .as_ref()
                .and_then(|d| s.members.as_ref().filter(|(room, _)| *room == d.room))
                .map(|(_, members)| members.iter().map(|m| m.user.clone()).collect())
                .unwrap_or_default(),
        })
    }
}
