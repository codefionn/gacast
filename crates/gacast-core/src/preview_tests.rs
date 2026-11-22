//! The link-preview setting, the gate in front of `LoadPreview`, and the link finder.

use crate::{
    Account, AccountId, Change, Command, Core, Event, LinkPreview, ListDiff, Membership, Message,
    PreviewState, Protection, RichBlock, RichBody, RichSpan, RoomHeader, RoomId, RoomSummary,
    TextKind, Thumbnail, TimelineBody, first_link, preview_url,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

const URL: &str = "https://example.org/page";

/// Signed in with `!plain:x` (unencrypted) and `!secret:x` (encrypted) joined, `open` open.
fn core_with(open: &str) -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    let room = |id: &str, encrypted: bool| RoomSummary {
        id: rid(id),
        name: id.into(),
        is_dm: false,
        unread: 0,
        highlight: 0,
        parent_spaces: vec![],
        encrypted,
        membership: Membership::Joined,
        dm_peer: None,
        can_join_call: true,
        marked_unread: false,
        alias: None,
        can_notify_room: false,
        can_pin: false,
        can_redact: false,
        is_call: false,
        preview: None,
        avatar: None,
    };
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![
        room("!plain:x", false),
        room("!secret:x", true),
    ])));
    c.dispatch(Command::SelectRoom(rid(open)));
    c.apply(Event::TimelineChanged {
        room: rid(open),
        diff: ListDiff::Reset(vec![]),
    });
    c
}

fn load(room: &str) -> Command {
    Command::LoadPreview {
        room: rid(room),
        url: URL.into(),
    }
}

fn card() -> LinkPreview {
    LinkPreview {
        title: Some("A page".into()),
        description: None,
        image: Some(Thumbnail {
            rgba: vec![0; 4],
            width: 1,
            height: 1,
        }),
    }
}

#[test]
fn previews_are_off_by_default_and_no_request_leaves_core() {
    let mut c = core_with("!plain:x");
    assert!(!c.state().link_previews);
    assert_eq!(c.dispatch(load("!plain:x")), None);
    assert!(c.state().previews.is_empty());
}

#[test]
fn an_encrypted_room_never_asks_for_a_preview() {
    let mut c = core_with("!secret:x");
    c.dispatch(Command::SetLinkPreviews(true));
    assert_eq!(c.dispatch(load("!secret:x")), None);
    let body = TimelineBody::Text(format!("see {URL}"));
    assert_eq!(preview_url(c.state(), &rid("!secret:x"), &body), None);
    assert!(c.state().previews.is_empty());
}

#[test]
fn a_header_that_says_encrypted_wins_over_a_stale_summary() {
    let mut c = core_with("!plain:x");
    c.dispatch(Command::SetLinkPreviews(true));
    c.apply(Event::RoomHeaderChanged {
        room: rid("!plain:x"),
        header: RoomHeader {
            name: "p".into(),
            topic: None,
            encrypted: true,
            members: 2,
        },
    });
    assert_eq!(c.dispatch(load("!plain:x")), None);
}

#[test]
fn with_the_setting_on_an_unencrypted_room_asks_once() {
    let mut c = core_with("!plain:x");
    assert_eq!(
        c.dispatch(Command::SetLinkPreviews(true)),
        Some(Command::SetLinkPreviews(true))
    );
    assert_eq!(c.dispatch(Command::SetLinkPreviews(true)), None);
    assert_eq!(c.dispatch(load("!plain:x")), Some(load("!plain:x")));
    assert_eq!(c.state().previews.get(URL), Some(&PreviewState::Loading));
    // Loading: the second ask stays in core.
    assert_eq!(c.dispatch(load("!plain:x")), None);
    let ch = c.apply(Event::PreviewLoaded {
        url: URL.into(),
        result: Ok(card()),
    });
    assert_eq!(ch, vec![Change::Preview(URL.into())]);
    assert_eq!(
        c.state().previews.get(URL),
        Some(&PreviewState::Ready(card()))
    );
    // Cached: no second request, not even from another room.
    assert_eq!(c.dispatch(load("!plain:x")), None);
}

#[test]
fn an_empty_or_failed_preview_is_kept_as_failed() {
    let mut c = core_with("!plain:x");
    c.dispatch(Command::SetLinkPreviews(true));
    c.dispatch(load("!plain:x"));
    c.apply(Event::PreviewLoaded {
        url: URL.into(),
        result: Ok(LinkPreview {
            title: None,
            description: None,
            image: None,
        }),
    });
    assert!(matches!(
        c.state().previews.get(URL),
        Some(PreviewState::Failed(_))
    ));
    // An answer nobody asked for changes nothing.
    assert!(
        c.apply(Event::PreviewLoaded {
            url: "https://other.example".into(),
            result: Err(Message::new("x")),
        })
        .is_empty()
    );
}

#[test]
fn the_loaded_setting_changes_only_when_it_differs() {
    let mut c = Core::new();
    assert!(c.apply(Event::LinkPreviewsLoaded(false)).is_empty());
    assert_eq!(
        c.apply(Event::LinkPreviewsLoaded(true)),
        vec![Change::LinkPreviews]
    );
    assert!(c.state().link_previews);
}

#[test]
fn the_first_web_link_is_found_in_plain_and_formatted_messages() {
    let text = |s: &str| first_link(&TimelineBody::Text(s.into()));
    assert_eq!(
        text("look (https://a.example/x). and http://b.example").as_deref(),
        Some("https://a.example/x")
    );
    assert_eq!(text("mailto:me@x ftp://y no links"), None);
    assert_eq!(text("https://"), None);
    let rich = RichBody {
        kind: TextKind::Text,
        plain: "click here".into(),
        blocks: vec![RichBlock::Paragraph(vec![
            RichSpan {
                link: Some("mailto:a@b".into()),
                ..RichSpan::plain("mail")
            },
            RichSpan {
                link: Some("https://c.example".into()),
                ..RichSpan::plain("here")
            },
        ])],
    };
    assert_eq!(
        first_link(&TimelineBody::Rich(Box::new(rich))).as_deref(),
        Some("https://c.example")
    );
    assert_eq!(first_link(&TimelineBody::Encrypted), None);
}

#[test]
fn switching_the_account_turns_previews_off_and_drops_the_cache() {
    let mut c = core_with("!plain:x");
    c.dispatch(Command::SetLinkPreviews(true));
    assert!(c.dispatch(load("!plain:x")).is_some());
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@b:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c.dispatch(Command::SwitchAccount(AccountId::new("@b:x").unwrap()));
    assert!(!c.state().link_previews);
    assert!(c.state().previews.is_empty());
    c.apply(Event::PreviewLoaded {
        url: URL.into(),
        result: Ok(card()),
    });
    assert!(c.state().previews.is_empty());
    let fresh = core_with("!plain:x");
    c.apply(Event::RoomsChanged(ListDiff::Reset(
        fresh.state().rooms.clone(),
    )));
    c.dispatch(Command::SelectRoom(rid("!plain:x")));
    c.apply(Event::TimelineChanged {
        room: rid("!plain:x"),
        diff: ListDiff::Reset(vec![]),
    });
    assert_eq!(c.dispatch(load("!plain:x")), None);
    // The same room asks once the second account turns previews on, so the gate is the setting.
    c.dispatch(Command::SetLinkPreviews(true));
    assert!(c.dispatch(load("!plain:x")).is_some());
}
