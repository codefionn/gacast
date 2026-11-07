use crate::{
    Account, AccountId, Change, Command, Core, Event, Protection, Setup, SetupStep, SignIn,
};
use SetupStep::{Appearance, Done, Language, SignIn as SignInStep};

fn account(id: &str) -> Account {
    Account {
        id: AccountId::new(id).unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: SignIn::Password,
    }
}

fn start(step: SetupStep, again: bool) -> Core {
    let mut c = Core::new();
    c.dispatch(Command::StartSetup { step, again });
    c
}

fn step(c: &Core) -> Option<SetupStep> {
    c.state.setup.map(|w| w.step)
}

#[test]
fn there_is_no_wizard_until_it_starts() {
    assert_eq!(Core::new().state.setup, None);
}

#[test]
fn starting_shows_the_step_and_a_first_run_stores_it() {
    let mut c = Core::new();
    let out = c.dispatch(Command::StartSetup {
        step: Appearance,
        again: false,
    });
    assert_eq!(
        c.state.setup,
        Some(Setup {
            step: Appearance,
            again: false
        })
    );
    assert_eq!(out, Some(Command::SaveSetupStep(Appearance)));
}

#[test]
fn the_steps_go_in_order_and_each_move_is_stored() {
    let mut c = start(Language, false);
    assert_eq!(
        c.dispatch(Command::SetupNext),
        Some(Command::SaveSetupStep(Appearance))
    );
    assert_eq!(
        c.dispatch(Command::SetupNext),
        Some(Command::SaveSetupStep(SignInStep))
    );
    assert_eq!(step(&c), Some(SignInStep));
}

#[test]
fn back_goes_one_step_and_is_refused_on_language() {
    let mut c = start(Done, false);
    for want in [SignInStep, Appearance, Language] {
        assert_eq!(
            c.dispatch(Command::SetupBack),
            Some(Command::SaveSetupStep(want))
        );
    }
    assert_eq!(c.dispatch(Command::SetupBack), None);
    assert_eq!(step(&c), Some(Language));
}

#[test]
fn next_on_language_and_appearance_only_moves_on() {
    let mut c = start(Language, false);
    c.dispatch(Command::SetupNext);
    c.dispatch(Command::SetupNext);
    assert_eq!(step(&c), Some(SignInStep));
    assert!(c.state.accounts.is_empty());
}

#[test]
fn next_is_refused_on_sign_in_without_an_account() {
    let mut c = start(SignInStep, false);
    assert_eq!(c.dispatch(Command::SetupNext), None);
    assert_eq!(step(&c), Some(SignInStep));
}

#[test]
fn sign_in_later_skips_the_sign_in_step_only() {
    let mut c = start(SignInStep, false);
    assert_eq!(
        c.dispatch(Command::SetupSignInLater),
        Some(Command::SaveSetupStep(Done))
    );
    assert_eq!(step(&c), Some(Done));
    let mut c = start(Appearance, false);
    assert_eq!(c.dispatch(Command::SetupSignInLater), None);
    assert_eq!(step(&c), Some(Appearance));
}

#[test]
fn signed_in_during_sign_in_advances_and_is_stored() {
    let mut c = start(SignInStep, false);
    let changes = c.apply(Event::SignedIn(account("@a:x")));
    assert_eq!(step(&c), Some(Done));
    assert!(changes.contains(&Change::Setup));
    assert_eq!(c.take_forwards(), vec![Command::SaveSetupStep(Done)]);
}

#[test]
fn signed_in_on_another_step_leaves_the_wizard_alone() {
    let mut c = start(Appearance, false);
    let changes = c.apply(Event::SignedIn(account("@a:x")));
    assert_eq!(step(&c), Some(Appearance));
    assert!(!changes.contains(&Change::Setup));
    assert!(c.take_forwards().is_empty());
}

#[test]
fn next_on_sign_in_works_with_an_account() {
    let mut c = Core::new();
    c.apply(Event::SignedIn(account("@a:x")));
    c.dispatch(Command::StartSetup {
        step: SignInStep,
        again: true,
    });
    assert_eq!(c.dispatch(Command::SetupNext), None);
    assert_eq!(step(&c), Some(Done));
}

#[test]
fn finish_ends_the_wizard_on_done_and_stores_the_marker() {
    let mut c = start(Appearance, false);
    assert_eq!(c.dispatch(Command::FinishSetup), None);
    assert_eq!(step(&c), Some(Appearance));
    let mut c = start(Done, false);
    assert_eq!(c.dispatch(Command::FinishSetup), Some(Command::FinishSetup));
    assert_eq!(c.state.setup, None);
}

#[test]
fn a_wizard_resumed_at_done_finishes_at_once() {
    let mut c = start(Done, false);
    assert_eq!(step(&c), Some(Done));
    assert_eq!(c.dispatch(Command::FinishSetup), Some(Command::FinishSetup));
    assert_eq!(c.state.setup, None);
}

#[test]
fn a_wizard_resumed_at_sign_in_waits_for_an_account() {
    let mut c = start(SignInStep, false);
    assert_eq!(step(&c), Some(SignInStep));
    assert_eq!(c.dispatch(Command::SetupNext), None);
    assert_eq!(step(&c), Some(SignInStep));
}

#[test]
fn the_codes_round_trip_and_the_steps_count_from_one() {
    for (i, s) in [Language, Appearance, SignInStep, Done]
        .into_iter()
        .enumerate()
    {
        assert_eq!(SetupStep::from_code(s.code()), Some(s));
        assert_eq!(s.number(), i + 1);
    }
}

#[test]
fn run_again_with_an_account_stores_nothing_and_can_close() {
    let mut c = Core::new();
    c.apply(Event::SignedIn(account("@a:x")));
    assert_eq!(
        c.dispatch(Command::StartSetup {
            step: Language,
            again: true
        }),
        None
    );
    assert_eq!(c.dispatch(Command::SetupNext), None);
    assert_eq!(step(&c), Some(Appearance));
    assert_eq!(c.dispatch(Command::SetupBack), None);
    assert_eq!(step(&c), Some(Language));
    c.dispatch(Command::CloseSetup);
    assert_eq!(c.state.setup, None);
    // Finishing a run again writes no marker either.
    c.dispatch(Command::StartSetup {
        step: Done,
        again: true,
    });
    assert_eq!(c.dispatch(Command::FinishSetup), None);
    assert_eq!(c.state.setup, None);
}

#[test]
fn close_is_refused_on_a_first_run() {
    let mut c = start(Language, false);
    c.dispatch(Command::CloseSetup);
    assert_eq!(step(&c), Some(Language));
}

#[test]
fn setup_commands_do_nothing_without_a_wizard() {
    let mut c = Core::new();
    for cmd in [
        Command::SetupNext,
        Command::SetupBack,
        Command::SetupSignInLater,
        Command::FinishSetup,
        Command::CloseSetup,
    ] {
        assert_eq!(c.dispatch(cmd), None);
    }
    assert_eq!(c.state.setup, None);
}

#[test]
fn switching_and_signing_out_keep_the_wizard() {
    let mut c = start(SignInStep, true);
    c.apply(Event::SignedIn(account("@a:x")));
    c.dispatch(Command::StartSetup {
        step: SignInStep,
        again: true,
    });
    c.apply(Event::SignedIn(account("@b:x")));
    assert!(c.state.setup.is_some());
    c.apply(Event::SignedOut(AccountId::new("@b:x").unwrap()));
    assert!(c.state.setup.is_some());
}
