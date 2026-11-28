//! What moderation adds to the member list: each member's role, the menu with Kick, Ban and
//! Unban, and the Banned section under the joined members. The menu offers only what the
//! room's power levels allow the user against that member.

use gacast_core::{ModerationAction, Role};
use schnellui::widgets::{
    AnyView, ButtonAppearance, ContextMenu, ContextMenuItem, Pad, Stack, Theme,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, button};
use crate::theme::size;
use crate::ui::{MemberRow, Ui};

/// Names the tests look for.
pub mod names {
    pub const BANNED: &str = "Banned";
    pub const CREATOR: &str = "Creator";
    pub const ADMIN: &str = "Admin";
    pub const MODERATOR: &str = "Moderator";
    pub const KICK: &str = "Kick";
    pub const BAN: &str = "Ban";
    pub const UNBAN: &str = "Unban";
    /// The room header's menu button.
    pub const ROOM_MENU: &str = "Room options";
    /// Its entry that opens the Report dialog for the room.
    pub const REPORT_ROOM: &str = "Report room";

    /// A level that is neither 100, 50 nor the room's default.
    pub fn custom(level: i64) -> String {
        format!("Custom ({level})")
    }
    /// The button that opens a member's moderation menu.
    pub fn moderate(name: &str) -> String {
        format!("Moderate {name}")
    }
    /// The Unban button beside a banned person's row.
    pub fn unban(name: &str) -> String {
        format!("Lift the ban on {name}")
    }
    /// The captions of the member list's groups by role.
    pub const ADMINS: &str = "Admins";
    pub const MODERATORS: &str = "Moderators";
    pub const MEMBERS: &str = "Members";
}

/// The words for a role. A level with no name of its own says so, with its number: "Custom
/// (20)", as the power levels page calls it. "Level 20" alone was the protocol's word.
pub(crate) fn role_words(ui: &Ui, role: Role) -> String {
    match role {
        Role::Creator => ui.t("members.role.creator"),
        Role::Admin => ui.t("members.role.admin"),
        Role::Moderator => ui.t("members.role.moderator"),
        Role::Default => ui.t("power.role.default"),
        Role::Custom(_) => ui.f("members.role.custom", &[("level", &role.level())]),
    }
}

fn action_words(ui: &Ui, action: ModerationAction) -> String {
    ui.t(match action {
        ModerationAction::Kick => "moderation.kick",
        ModerationAction::Ban => "moderation.ban",
        ModerationAction::Unban => "moderation.unban",
    })
}

/// An icon button that opens `menu`, with `name` as its tooltip and accessible name.
pub(super) fn menu_button(t: &Theme, name: String, menu: ContextMenu) -> AnyView {
    menu_button_tip(t, name.clone(), name, menu)
}

/// `menu_button` with a tooltip shorter than its accessible name: "More actions" over the
/// glyph, where the name says whose actions they are.
pub(super) fn menu_button_tip(t: &Theme, name: String, tip: String, menu: ContextMenu) -> AnyView {
    // The words of the app's controls, not the toolkit's larger default, on full rows.
    let menu = menu
        .text_size(crate::theme::text::control())
        .row_height(crate::theme::menu_row());
    boxed(
        Stack::new()
            .size(size::ACTION, size::ACTION)
            .child(
                Pad::all(size::action_inset()).child(
                    MdIcon::outlined("more_vert", outlined::ICON_MORE_VERT)
                        .size(size::glyph())
                        .color(t.text),
                ),
            )
            .child(
                button(name)
                    .icon_only()
                    .tooltip(tip)
                    .appearance(ButtonAppearance::Ghost)
                    .width(size::ACTION)
                    .height(size::ACTION)
                    .menu(menu),
            ),
    )
}

/// The room header's menu: the buttons a narrow header folds away, then the room's own menu,
/// the one its row in the room list has (see `rooms::room_items`). Leaving is rare and takes
/// the room away, so it waits behind the menu instead of standing in the bar beside the
/// everyday buttons.
pub(super) fn room_menu_button(
    ui: &Ui,
    t: &Theme,
    key: &crate::ui::HeaderKey,
    joined: bool,
) -> AnyView {
    let mut menu = ContextMenu::new().name(ui.t("report.room_menu"));
    // A narrow header has no room for Search and Threads: they head its menu.
    if key.folded {
        let search_ui = ui.clone();
        menu = menu.item(
            ContextMenuItem::new(ui.t("search.button"))
                .on_select(move || search_ui.toggle_room_search()),
        );
    }
    // Threads goes a step before Search, so a header with room for one keeps Search.
    if key.folded || key.no_threads {
        let threads_ui = ui.clone();
        menu = menu.item(
            ContextMenuItem::new(ui.t("thread.button"))
                .on_select(move || threads_ui.toggle_threads()),
        );
    }
    // A narrower one has no room for the person, Members and Invite either.
    if key.crowded {
        menu = crowded_items(ui, key, menu);
    }
    if key.folded || key.no_threads || key.crowded {
        menu = menu.item(ContextMenuItem::separator());
    }
    if let Some(room) = &key.room {
        let about = super::rooms::RoomMenu {
            room,
            name: &key.name,
            marked_unread: key.marked_unread,
            tag: key.tag,
            mode: key.mode,
            joined,
        };
        for item in super::rooms::room_items(ui, &about) {
            menu = menu.item(item);
        }
    }
    menu_button(t, ui.t("report.room_menu"), menu)
}

/// The header buttons a crowded header folds into its menu: a direct message's person, then
/// Members and Invite.
fn crowded_items(ui: &Ui, key: &crate::ui::HeaderKey, mut menu: ContextMenu) -> ContextMenu {
    if let Some((user, name)) = &key.peer {
        let (person_ui, user) = (ui.clone(), user.clone());
        menu = menu.item(
            ContextMenuItem::new(ui.f("people.show", &[("name", name)])).on_select(move || {
                person_ui.dispatch(gacast_core::Command::OpenUserPanel(user.clone()));
            }),
        );
    }
    if key.members.is_some() {
        let members_ui = ui.clone();
        menu = menu.item(
            ContextMenuItem::new(ui.t("people.members"))
                .on_select(move || members_ui.dispatch(gacast_core::Command::OpenMembers)),
        );
        if key.can_invite {
            let invite_ui = ui.clone();
            menu = menu.item(
                ContextMenuItem::new(ui.t("invite.button"))
                    .on_select(move || invite_ui.open_invite()),
            );
        }
    }
    menu
}

/// The button beside a member that opens the menu of what the user may do to them, or
/// `None` when the power levels allow nothing.
pub(super) fn moderate_button(ui: &Ui, t: &Theme, member: &MemberRow) -> Option<AnyView> {
    if member.actions.is_empty() {
        return None;
    }
    // The member's name heads the menu, so it says whom Kick and Ban act on; a rule keeps
    // the two apart.
    let mut menu = ContextMenu::new()
        .name(ui.f("members.moderate", &[("name", &member.name)]))
        .item(ContextMenuItem::heading(member.name.clone()));
    // Their role first, as the person panel has it beside Message: whoever may remove or ban
    // someone is the one who changes their role, and the menu had only the two that take
    // something away.
    // A banned person has no role to change.
    if !member.actions.contains(&ModerationAction::Unban) {
        let (role_ui, role_user) = (ui.clone(), member.user.clone());
        menu = menu
            .item(
                ContextMenuItem::new(ui.t("power.open"))
                    .on_select(move || role_ui.open_member_power(&role_user)),
            )
            .item(ContextMenuItem::separator());
    }
    // The actions that take someone out are one group under the rule, Kick then Ban: a rule
    // between every item made all three look alike, and Ban's red alone sets the worse one
    // apart within the group.
    for action in &member.actions {
        let (item_ui, user, action) = (ui.clone(), member.user.clone(), *action);
        menu = menu.item(
            ContextMenuItem::new(action_words(ui, action))
                // Ban keeps someone out for good: red, as Leave room is in its menu. Kick lets
                // them come back, so it stays in text ink and the worse action stands apart.
                .danger(matches!(action, ModerationAction::Ban))
                .on_select(move || item_ui.open_moderation(&user, action)),
        );
    }
    Some(menu_button(
        t,
        ui.f("members.moderate", &[("name", &member.name)]),
        menu,
    ))
}
