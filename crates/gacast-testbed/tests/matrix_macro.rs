//! `server_matrix!` generates `name_matrix::synapse` and
//! `name_matrix::conduit`, and leaves out the server that lacks a declared
//! capability. The generated tests run here too, so the bodies are checked
//! as well.
//!
//! Exclusions (the tests that exist only for Synapse):
//! - `needs_oauth`: `Capability::OAuth`
//! - `sync_needs_oauth`: `Capability::OAuth`
//! - `needs_sso`: `Capability::SynapseSso`
//! - `needs_qr`: `Capability::QrLogin`
//! - `needs_oauth_and_qr`: `Capability::OAuth` and `Capability::QrLogin`
//! - `needs_sliding_sync`: `Capability::SlidingSync`
//! - `needs_delayed_events`: `Capability::DelayedEvents`
//! - `needs_read_clears_counts`: `Capability::ReadClearsCounts`
//! - `needs_thread_list`: `Capability::ThreadList`
//! - `needs_threaded_receipts`: `Capability::ThreadedReceipts`
//! - `needs_url_preview`: `Capability::UrlPreview`
//! - `needs_room_report`: `Capability::RoomReport`
//! - `needs_hierarchy_paging`: `Capability::HierarchyPaging`
//! - `needs_presence`: `Capability::Presence`
//! - `needs_dehydrated_devices`: `Capability::DehydratedDevices`
//! - `needs_link_threepid`: `Capability::LinkThreePid`
//! - `needs_signup_terms`: `Capability::SignupTerms`
//! - `needs_signup_email`: `Capability::SignupEmail`

use gacast_testbed::{Capability, ServerKind};

/// A plain async test runs for both servers.
async fn plain(server: ServerKind) {
    assert!(ServerKind::ALL.contains(&server));
}
gacast_testbed::server_matrix!(plain);

async fn multi_thread(server: ServerKind) {
    assert!(ServerKind::ALL.contains(&server));
    assert_eq!(
        tokio::runtime::Handle::current().runtime_flavor(),
        tokio::runtime::RuntimeFlavor::MultiThread
    );
}
gacast_testbed::server_matrix!(multi_thread);

fn sync_plain(server: ServerKind) {
    assert!(tokio::runtime::Handle::try_current().is_err());
    assert!(ServerKind::ALL.contains(&server));
}
gacast_testbed::server_matrix!(sync_plain);

fn sync_needs_oauth(server: ServerKind) {
    assert!(tokio::runtime::Handle::try_current().is_err());
    assert!(server.supports(Capability::OAuth));
}
gacast_testbed::server_matrix!(sync_needs_oauth, needs = [Capability::OAuth]);

async fn needs_oauth(server: ServerKind) {
    assert!(server.supports(Capability::OAuth));
}
gacast_testbed::server_matrix!(needs_oauth, needs = [Capability::OAuth]);

async fn needs_sso(server: ServerKind) {
    assert!(server.supports(Capability::SynapseSso));
}
gacast_testbed::server_matrix!(needs_sso, needs = [Capability::SynapseSso]);

async fn needs_qr(server: ServerKind) {
    assert!(server.supports(Capability::QrLogin));
}
gacast_testbed::server_matrix!(needs_qr, needs = [Capability::QrLogin]);

async fn needs_sliding_sync(server: ServerKind) {
    assert!(server.supports(Capability::SlidingSync));
}
gacast_testbed::server_matrix!(needs_sliding_sync, needs = [Capability::SlidingSync]);

async fn needs_delayed_events(server: ServerKind) {
    assert!(server.supports(Capability::DelayedEvents));
}
gacast_testbed::server_matrix!(needs_delayed_events, needs = [Capability::DelayedEvents]);

async fn needs_read_clears_counts(server: ServerKind) {
    assert!(server.supports(Capability::ReadClearsCounts));
}
gacast_testbed::server_matrix!(
    needs_read_clears_counts,
    needs = [Capability::ReadClearsCounts]
);

async fn needs_thread_list(server: ServerKind) {
    assert!(server.supports(Capability::ThreadList));
}
gacast_testbed::server_matrix!(needs_thread_list, needs = [Capability::ThreadList]);

async fn needs_threaded_receipts(server: ServerKind) {
    assert!(server.supports(Capability::ThreadedReceipts));
}
gacast_testbed::server_matrix!(
    needs_threaded_receipts,
    needs = [Capability::ThreadedReceipts]
);
async fn needs_url_preview(server: ServerKind) {
    assert!(server.supports(Capability::UrlPreview));
}
gacast_testbed::server_matrix!(needs_url_preview, needs = [Capability::UrlPreview]);
async fn needs_room_report(server: ServerKind) {
    assert!(server.supports(Capability::RoomReport));
}
gacast_testbed::server_matrix!(needs_room_report, needs = [Capability::RoomReport]);
async fn needs_hierarchy_paging(server: ServerKind) {
    assert!(server.supports(Capability::HierarchyPaging));
}
gacast_testbed::server_matrix!(
    needs_hierarchy_paging,
    needs = [Capability::HierarchyPaging]
);
async fn needs_presence(server: ServerKind) {
    assert!(server.supports(Capability::Presence));
}
gacast_testbed::server_matrix!(needs_presence, needs = [Capability::Presence]);

async fn needs_dehydrated_devices(server: ServerKind) {
    assert!(server.supports(Capability::DehydratedDevices));
}
gacast_testbed::server_matrix!(
    needs_dehydrated_devices,
    needs = [Capability::DehydratedDevices]
);
async fn needs_link_threepid(server: ServerKind) {
    assert!(server.supports(Capability::LinkThreePid));
}
gacast_testbed::server_matrix!(needs_link_threepid, needs = [Capability::LinkThreePid]);

async fn needs_signup_terms(server: ServerKind) {
    assert!(server.supports(Capability::SignupTerms));
}
gacast_testbed::server_matrix!(needs_signup_terms, needs = [Capability::SignupTerms]);

async fn needs_signup_email(server: ServerKind) {
    assert!(server.supports(Capability::SignupEmail));
}
gacast_testbed::server_matrix!(needs_signup_email, needs = [Capability::SignupEmail]);

/// Several capabilities narrow the set once each; a trailing comma is fine.
async fn needs_oauth_and_qr(server: ServerKind) {
    assert!(server.supports(Capability::OAuth) && server.supports(Capability::QrLogin));
}
gacast_testbed::server_matrix!(
    needs_oauth_and_qr,
    needs = [Capability::OAuth, Capability::QrLogin,]
);

std::thread_local! {
    static FAIL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn outcome() -> Result<(), String> {
    if FAIL.with(|f| f.get()) {
        Err("armed".into())
    } else {
        Ok(())
    }
}

async fn async_result(server: ServerKind) -> Result<(), String> {
    assert!(ServerKind::ALL.contains(&server));
    outcome()
}
gacast_testbed::server_matrix!(async_result);

fn plain_result(server: ServerKind) -> Result<(), String> {
    assert!(ServerKind::ALL.contains(&server));
    outcome()
}
gacast_testbed::server_matrix!(plain_result);

/// The kinds `supports` allows for every capability in `caps`.
fn allowed(caps: &[Capability]) -> Vec<ServerKind> {
    ServerKind::ALL
        .into_iter()
        .filter(|k| caps.iter().all(|c| k.supports(*c)))
        .collect()
}

#[test]
fn a_plain_test_is_generated_for_both_servers() {
    assert_eq!(
        plain_matrix::VARIANTS,
        [ServerKind::Synapse, ServerKind::Conduit]
    );
    // These paths exist only if the functions were generated.
    let _ = (plain_matrix::synapse as fn(), plain_matrix::conduit as fn());
}

#[test]
fn sync_tests_are_generated_with_the_same_exclusions() {
    assert_eq!(
        sync_plain_matrix::VARIANTS,
        [ServerKind::Synapse, ServerKind::Conduit]
    );
    let _ = (
        sync_plain_matrix::synapse as fn(),
        sync_plain_matrix::conduit as fn(),
    );
    assert_eq!(sync_needs_oauth_matrix::VARIANTS, [ServerKind::Synapse]);
}

#[test]
fn a_test_that_needs_oauth_is_generated_for_synapse_only() {
    assert_eq!(needs_oauth_matrix::VARIANTS, [ServerKind::Synapse]);
    let _ = needs_oauth_matrix::synapse as fn();
}

#[test]
fn two_capabilities_leave_out_a_server_lacking_either() {
    assert_eq!(needs_oauth_and_qr_matrix::VARIANTS, [ServerKind::Synapse]);
    assert_eq!(
        needs_oauth_and_qr_matrix::VARIANTS,
        allowed(&[Capability::OAuth, Capability::QrLogin])
    );
}

#[test]
fn the_macro_table_agrees_with_supports_for_every_capability() {
    // Exhaustive on purpose: a new capability must be added here and to the
    // macro.
    for cap in Capability::ALL {
        let generated: &[ServerKind] = match cap {
            Capability::OAuth => needs_oauth_matrix::VARIANTS,
            Capability::SynapseSso => needs_sso_matrix::VARIANTS,
            Capability::QrLogin => needs_qr_matrix::VARIANTS,
            Capability::SlidingSync => needs_sliding_sync_matrix::VARIANTS,
            Capability::DelayedEvents => needs_delayed_events_matrix::VARIANTS,
            Capability::ReadClearsCounts => needs_read_clears_counts_matrix::VARIANTS,
            Capability::ThreadList => needs_thread_list_matrix::VARIANTS,
            Capability::ThreadedReceipts => needs_threaded_receipts_matrix::VARIANTS,
            Capability::UrlPreview => needs_url_preview_matrix::VARIANTS,
            Capability::RoomReport => needs_room_report_matrix::VARIANTS,
            Capability::HierarchyPaging => needs_hierarchy_paging_matrix::VARIANTS,
            Capability::Presence => needs_presence_matrix::VARIANTS,
            Capability::DehydratedDevices => needs_dehydrated_devices_matrix::VARIANTS,
            Capability::LinkThreePid => needs_link_threepid_matrix::VARIANTS,
            Capability::SignupTerms => needs_signup_terms_matrix::VARIANTS,
            Capability::SignupEmail => needs_signup_email_matrix::VARIANTS,
        };
        assert_eq!(generated, allowed(&[cap]), "{cap:?}");
    }
    assert_eq!(plain_matrix::VARIANTS, allowed(&[]));
}

#[test]
fn conduit_lacks_every_capability_and_synapse_has_all() {
    for cap in Capability::ALL {
        assert!(ServerKind::Synapse.supports(cap));
    }
    for cap in [
        Capability::OAuth,
        Capability::SynapseSso,
        Capability::QrLogin,
        Capability::SlidingSync,
        Capability::DelayedEvents,
        Capability::ReadClearsCounts,
        Capability::ThreadList,
        Capability::ThreadedReceipts,
        Capability::UrlPreview,
        Capability::RoomReport,
        Capability::HierarchyPaging,
        Capability::DehydratedDevices,
        Capability::LinkThreePid,
        Capability::SignupTerms,
        Capability::SignupEmail,
    ] {
        assert!(!ServerKind::Conduit.supports(cap), "{cap:?}");
    }
}

#[test]
fn a_test_returning_result_runs_its_body_and_fails_on_err() {
    // The runtime blocks on the calling thread, so the flag is visible.
    FAIL.with(|f| f.set(true));
    let results = [
        std::panic::catch_unwind(async_result_matrix::synapse),
        std::panic::catch_unwind(plain_result_matrix::synapse),
    ];
    FAIL.with(|f| f.set(false));
    assert!(
        results.iter().all(|r| r.is_err()),
        "an Err must fail the test"
    );
}
