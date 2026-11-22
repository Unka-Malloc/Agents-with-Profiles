//! Per-profile refusal cooldowns for candidate-chain failover.
//!
//! The runtime counterpart of an `availability` bound: when a profile's
//! session reports a classified provider refusal, the book parks it so
//! the next [`resolve_chain`](CooldownBook::resolve_chain) walks past it
//! to the binding's fallback. Parking is per profile id — a refusal is a
//! property of the backing account, so the same profile parks in every
//! binding that names it.
//!
//! The deadline is differentiated by the refusal's [`FailureClass`]:
//!
//! - `rate_limited` and `model_overloaded` park for the provider's
//!   `retryAfterMs` — or the short transient window when no delay was
//!   printed — because the same request may succeed shortly after.
//! - `quota_exhausted` parks for the provider's `retryAfterMs`, the
//!   profile's `retry` policy wakeup, or the long quota window: the
//!   allowance resets on a billing schedule, not on request timing.
//! - `auth_expired` parks until [`clear`](CooldownBook::clear) — expired
//!   credentials heal by refresh, never by waiting, so no timed window
//!   re-admits the profile on its own.
//!
//! Only classified refusals park a profile; transport faults, malformed
//! configuration and other unclassified failures are reported to the
//! caller untouched. Timed windows clamp to `[1s, 24h]`, the same bounds
//! the custody layer applies to its persisted cooldowns.

use std::collections::BTreeMap;

use a4aa::{AdapterError, FailureClass};
use jiff::{SignedDuration, Timestamp};

use crate::profile::Profile;
use crate::registry::Registry;
use crate::VirtualAgent;

const MIN_COOLDOWN_MS: u64 = 1_000;
const MAX_COOLDOWN_MS: u64 = 24 * 60 * 60 * 1_000;
/// Fallback window for `quota_exhausted` when neither the provider nor the
/// profile's `retry` policy names a deadline.
const QUOTA_COOLDOWN_MS: u64 = 300_000;
/// Fallback window for `rate_limited`/`model_overloaded` without a
/// provider `retryAfterMs`.
const TRANSIENT_COOLDOWN_MS: u64 = 60_000;

/// One parked candidate: the classified refusal that stopped it and when
/// it may serve again.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Cooldown {
    /// The refusal class that parked the profile.
    pub failure_class: FailureClass,
    /// Re-entry instant. `None` parks the profile until
    /// [`CooldownBook::clear`] — an `auth_expired` profile's credentials
    /// heal by refresh, not by waiting.
    pub until: Option<Timestamp>,
}

/// The runtime cooldown ledger for one candidate set. It never sleeps or
/// polls: hosts record refusals as they happen and re-resolve the chain
/// whenever a candidate must serve; parked profiles simply do not appear.
#[derive(Clone, Debug, Default)]
pub struct CooldownBook {
    entries: BTreeMap<String, Cooldown>,
}

impl CooldownBook {
    pub fn new() -> Self {
        Self::default()
    }

    /// The refusal class `error` carries: the structured `failureClass`
    /// first, then the stable refusal codes older adapters report
    /// (`agent_quota_exhausted`, `agent_auth_required`). `None` for every
    /// failure that is not a provider refusal.
    pub fn refusal_class(error: &AdapterError) -> Option<FailureClass> {
        error.failure_class.or(match error.code {
            "agent_quota_exhausted" => Some(FailureClass::QuotaExhausted),
            "agent_auth_required" => Some(FailureClass::AuthExpired),
            _ => None,
        })
    }

    /// The record for `profile`, parked or elapsed.
    pub fn get(&self, profile: &str) -> Option<&Cooldown> {
        self.entries.get(profile)
    }

    /// Whether `profile` is parked at `now`: a timed deadline is
    /// exclusive, a parked-until-clear entry always cools.
    pub fn cooling(&self, profile: &str, now: &Timestamp) -> bool {
        match self.entries.get(profile) {
            None => false,
            Some(entry) => entry.until.is_none_or(|until| until > *now),
        }
    }

    /// Profile ids parked at `now`, in sorted order. Elapsed entries stay
    /// recorded until the next `record` prunes them — the book never
    /// wakes on its own.
    pub fn active(&self, now: &Timestamp) -> Vec<String> {
        self.entries
            .iter()
            .filter(|(profile, _)| self.cooling(profile, now))
            .map(|(profile, _)| profile.clone())
            .collect()
    }

    /// Re-admit `profile` before its deadline — after a credential
    /// refresh for `auth_expired`, or when the host knows the refusal
    /// cleared. Returns the discarded record, if any.
    pub fn clear(&mut self, profile: &str) -> Option<Cooldown> {
        self.entries.remove(profile)
    }

    /// Record `error` against `profile`, returning the cooldown when the
    /// error is a classified refusal. A profile already parked keeps the
    /// longer stay: a later refusal never shortens the re-entry instant,
    /// and a park-until-clear entry stands until `clear`.
    pub fn record(
        &mut self,
        profile: &Profile,
        error: &AdapterError,
        now: &Timestamp,
    ) -> Option<Cooldown> {
        let failure_class = Self::refusal_class(error)?;
        let entry = Cooldown {
            failure_class,
            until: match failure_class {
                FailureClass::AuthExpired => None,
                _ => Some(deadline(profile, error, failure_class, *now)),
            },
        };
        let replace = match self.entries.get(&profile.id).map(|e| e.until) {
            None => true,
            Some(None) => false,
            Some(Some(existing)) => match entry.until {
                None => true,
                Some(fresh) => fresh > existing,
            },
        };
        // Elapsed entries drop out as new refusals land.
        self.entries
            .retain(|_, e| e.until.is_none_or(|until| until > *now));
        if replace {
            self.entries.insert(profile.id.clone(), entry.clone());
            return Some(entry);
        }
        self.entries.get(&profile.id).cloned()
    }

    /// `binding`'s ordered candidates minus the profiles parked at `now`,
    /// materialized exactly as [`Registry::resolve_chain_at`] would —
    /// availability bounds, retirement and strict sealing unchanged.
    pub fn resolve_chain_at(
        &self,
        registry: &Registry,
        binding: &str,
        now: &Timestamp,
    ) -> a4aa::Result<Vec<VirtualAgent>> {
        Ok(registry
            .resolve_chain_at(binding, now)?
            .into_iter()
            .filter(|agent| !self.cooling(&agent.profile().id, now))
            .collect())
    }

    /// [`resolve_chain_at`](Self::resolve_chain_at) against the current
    /// instant — the shape a host uses after recording a refusal.
    pub fn resolve_chain(
        &self,
        registry: &Registry,
        binding: &str,
    ) -> a4aa::Result<Vec<VirtualAgent>> {
        self.resolve_chain_at(registry, binding, &Timestamp::now())
    }
}

/// The re-entry instant for a timed refusal: the provider's printed
/// `retryAfterMs` (clamped) is the reset instant; a declared `retry`
/// policy may add its grace, and without a printed delay its interval is
/// the schedule. With neither, the refusal class's default window applies.
fn deadline(
    profile: &Profile,
    error: &AdapterError,
    failure_class: FailureClass,
    now: Timestamp,
) -> Timestamp {
    let zoned_now = now.to_zoned(jiff::tz::TimeZone::UTC);
    let reset = error
        .retry_after_ms
        .map(|ms| ms.clamp(MIN_COOLDOWN_MS, MAX_COOLDOWN_MS) as i64)
        .and_then(|ms| now.checked_add(SignedDuration::from_millis(ms)).ok())
        .map(|instant| instant.to_zoned(jiff::tz::TimeZone::UTC));
    if let Some(policy) = &profile.retry {
        if let Some(wake) = policy.wakeup(&zoned_now, reset.clone()) {
            return wake.timestamp();
        }
    }
    if let Some(reset) = reset {
        return reset.timestamp();
    }
    let window = match failure_class {
        FailureClass::QuotaExhausted => QUOTA_COOLDOWN_MS,
        _ => TRANSIENT_COOLDOWN_MS,
    };
    now.checked_add(SignedDuration::from_millis(window as i64))
        .unwrap_or(now)
}
