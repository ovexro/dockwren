//! Limits on wrong passwords and codes.
//!
//! Every attempt is counted against a `Scope` BEFORE it is checked (counting afterwards would let
//! parallel requests all pass). Five attempts in five minutes lock that scope; each new lock lasts
//! twice as long as the one before (60 s, 2 min, 4 min ... up to an hour), and the memory of earlier
//! locks fades after a day without one.
//!
//! * A sign-in attempt is counted against its address (an IPv6 address as its /64), and, when that
//!   address has never signed in successfully, also against one bucket shared by all such addresses.
//!   The shared bucket bounds a guesser who spreads over many addresses; because a known address
//!   skips it, someone who only fails from elsewhere can no longer keep the admin out, and the
//!   admin's own address is locked only by the admin's own mistakes.
//! * An attempt made from a signed-in session (re-entering the password for the terminal, turning
//!   2FA off) is counted against that session alone: a stolen session cannot guess its way into
//!   the sign-in of everyone else, and the admin signing in is not slowed by it.

use std::collections::HashMap;
use std::time::{Duration, Instant};

pub(super) const MAX_FAILURES: u32 = 5;
const WINDOW: Duration = Duration::from_secs(5 * 60);
const BASE_LOCK: Duration = Duration::from_secs(60);
const CAP_OWN: Duration = Duration::from_secs(60 * 60);
const CAP_SHARED: Duration = Duration::from_secs(10 * 60);
const FORGET_LOCKS: Duration = Duration::from_secs(24 * 60 * 60);
/// Scopes remembered at once; more addresses than this are a flood, and the shared bucket is what
/// still limits them.
const MAX_SCOPES: usize = 4096;

/// What the limiter says about one attempt.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum Verdict {
    /// Go ahead and check it (it is already counted).
    Go,
    /// Locked: not counted, not checked.
    Refused,
    /// This attempt was the one over the limit: a lock has just begun (raise the alert once).
    JustLocked,
}

/// The client in a proxy's list (`client, proxy, ...`).
pub(super) fn first_entry(addr: &str) -> &str {
    addr.split(',').next().unwrap_or_default().trim()
}

/// Who an attempt is counted against.
#[derive(Debug, Clone)]
pub(super) struct Scope {
    key: String,
    shared: bool,
}

impl Scope {
    /// A sign-in from `addr` (`None` when the address is not known). `known` = an address that has
    /// signed in successfully before.
    pub(super) fn address(addr: Option<&str>, known: bool) -> Self {
        let first = addr.map(first_entry).filter(|a| !a.is_empty());
        Self {
            key: format!(
                "a:{}",
                first.map_or_else(|| "?".into(), crate::signin::network_of)
            ),
            shared: !known,
        }
    }

    /// An attempt from a signed-in session; `hash` is the stored form of its token.
    pub(super) fn session(hash: Option<&str>) -> Self {
        Self {
            key: format!("s:{}", hash.unwrap_or("-")),
            shared: false,
        }
    }
}

#[derive(Default)]
struct Counter {
    failures: u32,
    window_start: Option<Instant>,
    locked_until: Option<Instant>,
    strikes: u32,
    last_lock: Option<Instant>,
    touched: Option<Instant>,
}

impl Counter {
    fn locked(&self, now: Instant) -> bool {
        self.locked_until.is_some_and(|t| now < t)
    }

    fn admit(&mut self, now: Instant, cap: Duration) -> Verdict {
        self.touched = Some(now);
        if self.locked(now) {
            return Verdict::Refused;
        }
        if self
            .window_start
            .is_none_or(|s| now.duration_since(s) > WINDOW)
        {
            self.window_start = Some(now);
            self.failures = 0;
        }
        if self.failures >= MAX_FAILURES {
            if self
                .last_lock
                .is_some_and(|t| now.duration_since(t) > FORGET_LOCKS)
            {
                self.strikes = 0;
            }
            let wait = BASE_LOCK
                .saturating_mul(1u32 << self.strikes.min(16))
                .min(cap);
            self.locked_until = Some(now + wait);
            self.last_lock = Some(now);
            self.strikes = self.strikes.saturating_add(1);
            self.failures = 0;
            self.window_start = None;
            return Verdict::JustLocked;
        }
        self.failures += 1;
        Verdict::Go
    }

    fn refund(&mut self) {
        self.failures = self.failures.saturating_sub(1);
    }

    /// Nothing here is worth remembering any more.
    fn idle(&self, now: Instant) -> bool {
        !self.locked(now)
            && self
                .window_start
                .is_none_or(|s| now.duration_since(s) > WINDOW)
            && self
                .last_lock
                .is_none_or(|t| now.duration_since(t) > FORGET_LOCKS)
    }
}

#[derive(Default)]
pub(super) struct Limits {
    by_scope: HashMap<String, Counter>,
    shared: Counter,
}

impl Limits {
    /// Counts one attempt and says whether it may be checked.
    pub(super) fn begin(&mut self, scope: &Scope, now: Instant) -> Verdict {
        if scope.shared && self.shared.locked(now) {
            return Verdict::Refused;
        }
        if self.by_scope.get(&scope.key).is_some_and(|c| c.locked(now)) {
            return Verdict::Refused;
        }
        if scope.shared {
            match self.shared.admit(now, CAP_SHARED) {
                Verdict::Go => {}
                other => return other,
            }
        }
        if !self.by_scope.contains_key(&scope.key) && self.by_scope.len() >= MAX_SCOPES {
            self.make_room(now);
        }
        let own = self.by_scope.entry(scope.key.clone()).or_default();
        let verdict = own.admit(now, CAP_OWN);
        if verdict != Verdict::Go && scope.shared {
            // The attempt was refused, so it does not use up a place in the shared bucket.
            self.shared.refund();
        }
        verdict
    }

    /// Takes back an attempt that was a step of a sign-in still going (the right password, waiting
    /// for the passkey), not a failure.
    pub(super) fn refund(&mut self, scope: &Scope) {
        if let Some(c) = self.by_scope.get_mut(&scope.key) {
            c.refund();
        }
        if scope.shared {
            self.shared.refund();
        }
    }

    /// A right password or code: forget this scope's failures and locks. The attempt also gives
    /// back its place in the shared bucket, so the admin's own sign-ins never fill it.
    pub(super) fn success(&mut self, scope: &Scope) {
        self.by_scope.remove(&scope.key);
        if scope.shared {
            self.shared.refund();
        }
    }

    fn make_room(&mut self, now: Instant) {
        self.by_scope.retain(|_, c| !c.idle(now));
        while self.by_scope.len() >= MAX_SCOPES {
            let oldest = self
                .by_scope
                .iter()
                .filter(|(_, c)| !c.locked(now))
                .min_by_key(|(_, c)| c.touched)
                .or_else(|| self.by_scope.iter().min_by_key(|(_, c)| c.touched))
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => self.by_scope.remove(&k),
                None => break,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// Fails `n` times from `scope` at `t`, returns the last verdict.
    fn fail(l: &mut Limits, scope: &Scope, t: Instant, n: u32) -> Verdict {
        let mut v = Verdict::Go;
        for _ in 0..n {
            v = l.begin(scope, t);
        }
        v
    }

    #[test]
    fn five_are_checked_and_the_sixth_starts_a_lock_that_doubles() {
        let mut l = Limits::default();
        let me = Scope::address(Some("a"), true);
        let t0 = Instant::now();
        assert_eq!(fail(&mut l, &me, t0, 5), Verdict::Go);
        assert_eq!(l.begin(&me, t0), Verdict::JustLocked);
        assert_eq!(l.begin(&me, t0 + secs(59)), Verdict::Refused);
        // 60 s later it is open again; the next lock lasts 120 s, then 240 s.
        let t1 = t0 + secs(61);
        assert_eq!(fail(&mut l, &me, t1, 5), Verdict::Go);
        assert_eq!(l.begin(&me, t1), Verdict::JustLocked);
        assert_eq!(l.begin(&me, t1 + secs(119)), Verdict::Refused);
        let t2 = t1 + secs(121);
        assert_eq!(l.begin(&me, t2), Verdict::Go);
        assert_eq!(fail(&mut l, &me, t2, 4), Verdict::Go);
        assert_eq!(l.begin(&me, t2), Verdict::JustLocked);
        assert_eq!(l.begin(&me, t2 + secs(239)), Verdict::Refused);
        assert_eq!(l.begin(&me, t2 + secs(241)), Verdict::Go);
    }

    #[test]
    fn a_lock_never_lasts_more_than_an_hour_and_is_forgotten_after_a_day() {
        let mut l = Limits::default();
        let me = Scope::address(Some("a"), true);
        let mut t = Instant::now();
        for round in 0..12 {
            assert_eq!(fail(&mut l, &me, t, 5), Verdict::Go);
            assert_eq!(l.begin(&me, t), Verdict::JustLocked);
            if round >= 7 {
                // 60 s * 2^7 is already over an hour: the lock is cut to exactly an hour.
                assert_eq!(l.begin(&me, t + secs(60 * 60 - 1)), Verdict::Refused);
                assert_eq!(l.begin(&me, t + secs(60 * 60 + 1)), Verdict::Go);
                l.refund(&me);
            }
            t += secs(60 * 60 + 1);
        }
        // A day of quiet: the next lock is a short one again.
        let later = t + secs(25 * 60 * 60);
        assert_eq!(fail(&mut l, &me, later, 5), Verdict::Go);
        assert_eq!(l.begin(&me, later), Verdict::JustLocked);
        assert_eq!(l.begin(&me, later + secs(61)), Verdict::Go);
    }

    #[test]
    fn a_stranger_cannot_lock_out_a_known_address() {
        let mut l = Limits::default();
        let admin = Scope::address(Some("home"), true);
        let t = Instant::now();
        // Strangers from many addresses fail until the shared bucket locks...
        let mut locked = false;
        for i in 0..20 {
            let s = Scope::address(Some(&format!("stranger-{i}")), false);
            locked |= l.begin(&s, t) == Verdict::JustLocked;
        }
        assert!(locked, "the shared bucket must lock");
        let newcomer = Scope::address(Some("hotel"), false);
        assert_eq!(l.begin(&newcomer, t), Verdict::Refused);
        // ...but the admin's own address is untouched.
        assert_eq!(l.begin(&admin, t), Verdict::Go);
    }

    #[test]
    fn strangers_together_get_five_guesses_per_window_not_five_each() {
        let mut l = Limits::default();
        let t = Instant::now();
        let mut checked = 0;
        for i in 0..200 {
            let s = Scope::address(Some(&format!("bot-{i}")), false);
            if l.begin(&s, t) == Verdict::Go {
                checked += 1;
            }
        }
        assert_eq!(checked, MAX_FAILURES);
    }

    #[test]
    fn a_success_gives_its_place_in_the_shared_bucket_back() {
        let mut l = Limits::default();
        let t = Instant::now();
        let me = Scope::address(Some("hotel"), false);
        for _ in 0..4 {
            assert_eq!(l.begin(&me, t), Verdict::Go);
        }
        // A right password: the failures of this scope are forgotten, one place comes back.
        l.success(&me);
        let other = Scope::address(Some("other"), false);
        assert_eq!(fail(&mut l, &other, t, 2), Verdict::Go);
        assert_eq!(l.shared.failures, 5, "4 + 2 attempts, one place given back");
    }

    #[test]
    fn the_shared_lock_doubles_but_never_lasts_more_than_ten_minutes() {
        let mut l = Limits::default();
        let mut t = Instant::now();
        let mut longest = Duration::ZERO;
        for round in 0..8 {
            let mut i = 0;
            loop {
                i += 1;
                let s = Scope::address(Some(&format!("bot-{round}-{i}")), false);
                if l.begin(&s, t) == Verdict::JustLocked {
                    break;
                }
                assert!(i < 10, "the shared bucket must lock within a few attempts");
            }
            let until = l.shared.locked_until.unwrap();
            longest = longest.max(until - t);
            assert!(until - t <= secs(10 * 60));
            t = until + secs(1);
        }
        assert_eq!(longest, secs(10 * 60));
    }

    #[test]
    fn a_session_is_counted_alone() {
        let mut l = Limits::default();
        let t = Instant::now();
        let stolen = Scope::session(Some("abc"));
        assert_eq!(fail(&mut l, &stolen, t, 5), Verdict::Go);
        assert_eq!(l.begin(&stolen, t), Verdict::JustLocked);
        // Another session, and every sign-in, are unaffected.
        assert_eq!(l.begin(&Scope::session(Some("def")), t), Verdict::Go);
        assert_eq!(l.begin(&Scope::address(Some("home"), true), t), Verdict::Go);
        assert_eq!(l.begin(&Scope::address(Some("new"), false), t), Verdict::Go);
    }

    #[test]
    fn a_refund_and_a_success_clear_what_they_should() {
        let mut l = Limits::default();
        let t = Instant::now();
        let me = Scope::address(Some("home"), true);
        assert_eq!(fail(&mut l, &me, t, 5), Verdict::Go);
        l.refund(&me);
        assert_eq!(
            l.begin(&me, t),
            Verdict::Go,
            "a refunded attempt frees a place"
        );
        assert_eq!(l.begin(&me, t), Verdict::JustLocked);
        // A success on another scope does not unlock this one; its own success does after the wait.
        l.success(&Scope::address(Some("elsewhere"), true));
        assert_eq!(l.begin(&me, t + secs(10)), Verdict::Refused);
        l.success(&me);
        assert_eq!(l.begin(&me, t + secs(10)), Verdict::Go);
    }

    #[test]
    fn an_ipv6_address_counts_as_its_network_and_a_proxy_list_as_its_first_entry() {
        let a = Scope::address(Some("2001:db8:1:2:aaaa::1"), true);
        let b = Scope::address(Some("2001:db8:1:2:bbbb::9"), true);
        assert_eq!(a.key, b.key);
        let c = Scope::address(Some("203.0.113.5, 10.0.0.1"), true);
        assert_eq!(c.key, Scope::address(Some("203.0.113.5"), true).key);
        assert_eq!(
            Scope::address(None, false).key,
            Scope::address(Some(" "), false).key
        );
    }

    #[test]
    fn the_table_stays_bounded_and_keeps_active_locks() {
        let mut l = Limits::default();
        let t = Instant::now();
        let locked = Scope::address(Some("locked"), true);
        fail(&mut l, &locked, t, 6);
        for i in 0..(MAX_SCOPES + 500) {
            let s = Scope::address(Some(&format!("flood-{i}")), true);
            l.begin(&s, t + secs(1));
        }
        assert!(l.by_scope.len() <= MAX_SCOPES);
        assert_eq!(l.begin(&locked, t + secs(2)), Verdict::Refused);
    }
}
