use crate::{
    Account, AccountId, Change, Command, Core, Event, MAX_DISPLAY_NAME, MediaRef, Message,
    NameProblem, PendingOp, Protection, SignIn, display_name_problem,
};

fn signed_in() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: SignIn::Password,
    }));
    c
}

fn me() -> AccountId {
    AccountId::new("@a:x").unwrap()
}

#[test]
fn a_display_name_must_have_text_and_fit() {
    assert_eq!(display_name_problem("  "), Some(NameProblem::Empty));
    let long = "a".repeat(MAX_DISPLAY_NAME + 1);
    assert_eq!(display_name_problem(&long), Some(NameProblem::TooLong));
    assert_eq!(display_name_problem(&"ä".repeat(MAX_DISPLAY_NAME)), None);
}

#[test]
fn an_empty_or_long_name_is_refused_and_a_good_one_goes_out_trimmed() {
    let mut c = signed_in();
    assert_eq!(c.dispatch(Command::SetDisplayName(" ".into())), None);
    let long = "a".repeat(MAX_DISPLAY_NAME + 1);
    assert_eq!(c.dispatch(Command::SetDisplayName(long)), None);
    assert!(!c.state.pending.contains(&PendingOp::SetDisplayName));

    assert_eq!(
        c.dispatch(Command::SetDisplayName(" Alice ".into())),
        Some(Command::SetDisplayName("Alice".into()))
    );
    assert!(c.state.pending.contains(&PendingOp::SetDisplayName));
    // One save at a time.
    assert_eq!(c.dispatch(Command::SetDisplayName("Bob".into())), None);

    let changes = c.apply(Event::AccountNamed {
        account: me(),
        name: "Alice".into(),
    });
    assert!(changes.contains(&Change::Accounts));
    c.apply(Event::OpFinished {
        op: PendingOp::SetDisplayName,
        error: None,
    });
    assert!(!c.state.pending.contains(&PendingOp::SetDisplayName));
    assert_eq!(c.state.accounts[0].display_name.as_deref(), Some("Alice"));
}

#[test]
fn a_failed_save_keeps_its_error_until_the_next_one() {
    let mut c = signed_in();
    c.dispatch(Command::SetDisplayName("Alice".into()));
    c.apply(Event::OpFinished {
        op: PendingOp::SetDisplayName,
        error: Some(Message::new("err.external")),
    });
    assert!(c.state.errors.contains_key(&PendingOp::SetDisplayName));
    c.dispatch(Command::SetDisplayName("Alice".into()));
    assert!(!c.state.errors.contains_key(&PendingOp::SetDisplayName));
}

#[test]
fn the_avatar_is_set_and_removed_once_the_server_confirms() {
    let mut c = signed_in();
    assert!(c.dispatch(Command::RemoveAvatar).is_some());
    assert!(c.state.pending.contains(&PendingOp::SetAvatar));
    // No second change and no picker while one runs.
    assert_eq!(c.dispatch(Command::RemoveAvatar), None);
    let pick = Command::PickAvatar {
        title: "t".into(),
        filter: "f".into(),
    };
    assert_eq!(c.dispatch(pick.clone()), None);
    c.apply(Event::OpFinished {
        op: PendingOp::SetAvatar,
        error: None,
    });
    assert_eq!(c.dispatch(pick.clone()), Some(pick));

    let face = MediaRef {
        mxc: "mxc://x/1".into(),
        thumbnail: None,
    };
    let changes = c.apply(Event::AccountAvatar {
        account: me(),
        avatar: Some(face.clone()),
    });
    assert_eq!(changes, vec![Change::AccountAvatar]);
    assert_eq!(c.state.account_avatars.get(&me()), Some(&face));
    assert!(
        c.apply(Event::AccountAvatar {
            account: me(),
            avatar: Some(face),
        })
        .is_empty()
    );
    c.apply(Event::AccountAvatar {
        account: me(),
        avatar: None,
    });
    assert!(c.state.account_avatars.is_empty());
}

#[test]
fn nothing_changes_the_profile_while_signed_out() {
    let mut c = Core::new();
    assert_eq!(c.dispatch(Command::SetDisplayName("Alice".into())), None);
    assert_eq!(c.dispatch(Command::RemoveAvatar), None);
    assert!(
        c.apply(Event::AccountAvatar {
            account: me(),
            avatar: None,
        })
        .is_empty()
    );
}

#[test]
fn signing_out_forgets_the_account_avatar() {
    let mut c = signed_in();
    c.apply(Event::AccountAvatar {
        account: me(),
        avatar: Some(MediaRef {
            mxc: "mxc://x/1".into(),
            thumbnail: None,
        }),
    });
    let changes = c.apply(Event::SignedOut(me()));
    assert!(changes.contains(&Change::AccountAvatar));
    assert!(c.state.account_avatars.is_empty());
}
