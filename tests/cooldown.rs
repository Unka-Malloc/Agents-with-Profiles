//! Differentiated profile cooldowns: a classified refusal parks the
//! serving profile so the binding's next candidate answers instead, each
//! class on its own deadline.

use awp::{
    AdapterError, CooldownBook, FailureClass, ProfilePatch, PromptChannel, Registry,
    RegistryDocument, RetryPolicy,
};

mod common;
use common::cli_spec;

fn instant(raw: &str) -> jiff::Timestamp {
    raw.parse().expect("valid test timestamp")
}

fn document() -> RegistryDocument {
    let mut document = RegistryDocument::default();
    for id in ["a", "b", "c"] {
        document.agents.insert(
            id.to_string(),
            cli_spec(id, "program", &["{prompt}"], PromptChannel::ArgOnly).into(),
        );
    }
    for (id, agent) in [("p", "a"), ("q", "b"), ("r", "c")] {
        document.profiles.insert(
            id.to_string(),
            ProfilePatch {
                agent: Some(agent.to_string()),
                ..Default::default()
            },
        );
    }
    document.bindings.insert(
        "role".to_owned(),
        awp::Binding::Full(awp::BindingFull {
            profile: "p".to_owned(),
            strict: false,
            prompt: None,
            availability: None,
            fallbacks: vec![
                awp::Fallback::Id("q".to_owned()),
                awp::Fallback::Id("r".to_owned()),
            ],
        }),
    );
    document
}

fn refusal(class: FailureClass, retry_after_ms: Option<u64>) -> AdapterError {
    let mut error = AdapterError::retryable("agent_quota_exhausted", "session/prompt")
        .with_failure_class(class);
    if let Some(ms) = retry_after_ms {
        error = error.with_retry_after_ms(ms);
    }
    error
}

fn profile(registry: &Registry, id: &str) -> awp::Profile {
    registry.resolve(id).unwrap().profile().clone()
}

fn ids_at(book: &CooldownBook, registry: &Registry, now: jiff::Timestamp) -> Vec<String> {
    book.resolve_chain_at(registry, "role", &now)
        .unwrap()
        .iter()
        .map(|agent| agent.profile().id.clone())
        .collect()
}

#[test]
fn classified_refusals_park_and_release_in_deadline_order() {
    // A quota refusal parks the primary for the long window; a rate
    // limit with a printed `retryAfterMs` parks the first fallback for
    // exactly the provider's delay. Each candidate returns only when its
    // own deadline elapses.
    let base = instant("2026-10-20T12:00:00Z");
    let registry = Registry::from_document(document()).unwrap();
    let mut book = CooldownBook::new();

    book.record(
        &profile(&registry, "p"),
        &refusal(FailureClass::QuotaExhausted, None),
        &base,
    );
    book.record(
        &profile(&registry, "q"),
        &refusal(FailureClass::RateLimited, Some(30_000)),
        &base,
    );

    // Both refused candidates are out; the unconditional tail serves.
    assert_eq!(ids_at(&book, &registry, base), vec!["r"]);
    assert_eq!(book.active(&base), vec!["p", "q"]);

    // The rate-limited fallback re-enters on the millisecond of its
    // provider deadline while the quota park still holds.
    let rate_expiry = base + jiff::SignedDuration::from_millis(30_000);
    assert_eq!(ids_at(&book, &registry, rate_expiry), vec!["q", "r"]);
    assert_eq!(
        ids_at(
            &book,
            &registry,
            rate_expiry - jiff::SignedDuration::from_millis(1)
        ),
        vec!["r"]
    );

    // The quota cooldown lifts last and restores the primary first.
    let quota_expiry = base + jiff::SignedDuration::from_secs(300);
    assert_eq!(
        ids_at(
            &book,
            &registry,
            quota_expiry - jiff::SignedDuration::from_secs(1)
        ),
        vec!["q", "r"]
    );
    assert_eq!(ids_at(&book, &registry, quota_expiry), vec!["p", "q", "r"]);
}

#[test]
fn auth_expired_parks_until_cleared() {
    // Expired credentials have no timed recovery: the candidate stays out
    // of every resolution until the host re-admits it after refreshing.
    let base = instant("2026-10-20T12:00:00Z");
    let registry = Registry::from_document(document()).unwrap();
    let mut book = CooldownBook::new();

    let entry = book
        .record(
            &profile(&registry, "p"),
            &refusal(FailureClass::AuthExpired, Some(5_000)),
            &base,
        )
        .unwrap();
    assert_eq!(entry.until, None);

    // Even far past any plausible printed delay the profile stays parked.
    let later = base + jiff::SignedDuration::from_hours(48);
    assert_eq!(ids_at(&book, &registry, later), vec!["q", "r"]);

    // `clear` re-admits it — the credential-refresh hook.
    book.clear("p");
    assert_eq!(ids_at(&book, &registry, later), vec!["p", "q", "r"]);
    assert!(book.active(&later).is_empty());
}

#[test]
fn unclassified_failures_never_park_a_profile() {
    // Transport faults and permanent errors are not provider refusals:
    // the chain walks on the failure itself, nothing cools.
    let base = instant("2026-10-20T12:00:00Z");
    let registry = Registry::from_document(document()).unwrap();
    let mut book = CooldownBook::new();

    assert_eq!(
        book.record(
            &profile(&registry, "p"),
            &AdapterError::uncertain("agent_transport_failed", "rpc/call"),
            &base,
        ),
        None
    );
    assert_eq!(
        book.record(
            &profile(&registry, "p"),
            &AdapterError::permanent("agent_configuration_unavailable", "session/open"),
            &base,
        ),
        None
    );
    assert_eq!(ids_at(&book, &registry, base), vec!["p", "q", "r"]);
    assert!(book.active(&base).is_empty());
}

#[test]
fn refusal_code_alone_parks_when_no_structured_class_arrives() {
    // Older adapters report `agent_quota_exhausted`/`agent_auth_required`
    // without `failureClass`: the stable codes still classify the refusal.
    let base = instant("2026-10-20T12:00:00Z");
    let registry = Registry::from_document(document()).unwrap();
    let mut book = CooldownBook::new();

    let quota = book
        .record(
            &profile(&registry, "p"),
            &AdapterError::retryable("agent_quota_exhausted", "session/prompt"),
            &base,
        )
        .unwrap();
    assert_eq!(quota.failure_class, FailureClass::QuotaExhausted);

    let auth = book
        .record(
            &profile(&registry, "q"),
            &AdapterError::retryable("agent_auth_required", "session/open"),
            &base,
        )
        .unwrap();
    assert_eq!(auth.failure_class, FailureClass::AuthExpired);
    assert_eq!(auth.until, None);

    assert_eq!(ids_at(&book, &registry, base), vec!["r"]);
}

#[test]
fn retry_policy_and_provider_delay_compose_the_deadline() {
    // The profile's `retry.interval` schedules a quota refusal the
    // provider gave no delay for; `retryAfterMs` is the reset instant the
    // policy's grace lands on top of.
    let base = instant("2026-10-20T12:00:00Z");
    let mut document = document();
    let patch = document.profiles.get_mut("p").unwrap();
    patch.retry = Some(RetryPolicy {
        interval: Some(jiff::SignedDuration::from_hours(2)),
        reset_grace: Some(jiff::SignedDuration::from_secs(10)),
    });
    let registry = Registry::from_document(document).unwrap();
    let mut book = CooldownBook::new();

    // No provider delay: the declared interval is the schedule.
    let entry = book
        .record(
            &profile(&registry, "p"),
            &refusal(FailureClass::QuotaExhausted, None),
            &base,
        )
        .unwrap();
    assert_eq!(
        entry.until,
        Some(base + jiff::SignedDuration::from_hours(2))
    );

    // Provider delay + declared grace: reset 30s out, grace adds 10s.
    let mut other = book.clone();
    other.clear("p");
    let entry = other
        .record(
            &profile(&registry, "p"),
            &refusal(FailureClass::RateLimited, Some(30_000)),
            &base,
        )
        .unwrap();
    assert_eq!(
        entry.until,
        Some(base + jiff::SignedDuration::from_secs(40))
    );
}

#[test]
fn a_later_refusal_never_shortens_the_park() {
    let base = instant("2026-10-20T12:00:00Z");
    let registry = Registry::from_document(document()).unwrap();
    let mut book = CooldownBook::new();

    book.record(
        &profile(&registry, "p"),
        &refusal(FailureClass::QuotaExhausted, None),
        &base,
    );
    // A shorter rate-limit window arriving second must not pull the
    // re-entry instant forward.
    let kept = book
        .record(
            &profile(&registry, "p"),
            &refusal(FailureClass::RateLimited, Some(1_000)),
            &(base + jiff::SignedDuration::from_secs(10)),
        )
        .unwrap();
    assert_eq!(
        kept.until,
        Some(base + jiff::SignedDuration::from_secs(300))
    );
}

#[test]
fn provider_delay_is_clamped_into_the_bounded_window() {
    // An absurd printed delay cannot park a profile beyond 24h; a
    // sub-second one still waits at least one second.
    let base = instant("2026-10-20T12:00:00Z");
    let registry = Registry::from_document(document()).unwrap();
    let mut book = CooldownBook::new();

    let huge = book
        .record(
            &profile(&registry, "p"),
            &refusal(FailureClass::RateLimited, Some(u64::MAX)),
            &base,
        )
        .unwrap();
    assert_eq!(
        huge.until,
        Some(base + jiff::SignedDuration::from_hours(24))
    );

    let mut other = CooldownBook::new();
    let tiny = other
        .record(
            &profile(&registry, "q"),
            &refusal(FailureClass::RateLimited, Some(5)),
            &base,
        )
        .unwrap();
    assert_eq!(tiny.until, Some(base + jiff::SignedDuration::from_secs(1)));
}
