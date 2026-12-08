//! Scoped readiness and snapshot publication (ST-006 to ST-011, STATE-001 to
//! STATE-005, STATE-011, STATE-020 to STATE-029, STATE-050).
//!
//! A destination owner keeps one `Scoped` for each required result it reads
//! and loads it for a scope: an archive, book, folder, query or any other
//! identity that decides whether a result still applies. A result publishes
//! only for the latest request; an earlier or cancelled request, or one for
//! another scope, can never replace what the destination shows. A result
//! publishes as one value together with its scope, so related fields that
//! must agree (ST-008) belong in the same value and resolve in the same
//! request.
//!
//! Readiness comes from the accepted result, never from an initialized value:
//! until a request for the current scope succeeds there is no value to show,
//! so a pending or failed load cannot pass for an empty one (STATE-001,
//! STATE-002). A valid empty value is ready. A refresh of the same scope keeps
//! the accepted value until its replacement publishes (STATE-025), and a
//! failed refresh keeps it too, with the failure beside it (ST-010). A value
//! accepted for another scope is never current: the owner may show it as
//! retained under its own identity, with actions that need the current scope
//! unavailable (STATE-023).
//!
//! The owner holds the request's task, so closing the owner or starting
//! another request drops it. This type carries no loading presentation: the
//! window's loading owner derives that from readiness (ST-009, ST-012).

use std::future::Future;

use gpui::{Context, Task};

/// One destination's result for its current scope.
pub struct Scoped<S, T, E> {
    /// The scope the destination asks for now.
    scope: Option<S>,
    /// The last accepted value and the scope it answers.
    accepted: Option<(S, T)>,
    /// The last failure for the current scope, until a success replaces it.
    failure: Option<E>,
    /// The request whose result may publish.
    pending: Option<Ticket>,
    /// Tickets restart with a new `Scoped`; dropping the old one drops its
    /// task, so no earlier ticket can reach the new one.
    issued: u64,
    task: Option<Task<()>>,
}

/// Identifies one request, so only the latest one can publish (ST-006).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ticket(u64);

/// What a destination may show for its current scope.
#[derive(Debug, PartialEq)]
pub enum Readiness<'a, S, T, E> {
    /// No request for the current scope is pending and none has produced a
    /// result: not started, or cancelled before its first result or failure.
    /// Withhold every value that depends on it. A retry cancelled after a
    /// failure leaves the scope `Failed`.
    Idle,
    /// The current scope has no accepted value and its request is pending.
    /// Withhold dependent values; the loading owner decides any indicator.
    Pending,
    /// The current scope has an accepted value, which may be empty.
    Ready(Current<'a, S, T, E>),
    /// The current scope's request failed and it has no accepted value.
    Failed(&'a E),
}

/// The accepted value of the current scope.
#[derive(Debug, PartialEq)]
pub struct Current<'a, S, T, E> {
    pub scope: &'a S,
    pub value: &'a T,
    /// A replacement for this value is pending.
    pub refreshing: bool,
    /// The latest refresh failed; the value is the last one accepted.
    pub refresh_failed: Option<&'a E>,
}

impl<S, T, E> Default for Scoped<S, T, E> {
    fn default() -> Self {
        Self {
            scope: None,
            accepted: None,
            failure: None,
            pending: None,
            issued: 0,
            task: None,
        }
    }
}

impl<S: Clone + PartialEq, T, E> Scoped<S, T, E> {
    /// Requests the result for `scope`, superseding any earlier request.
    /// `work` resolves the result; run blocking work on the background
    /// executor. `owner` finds this `Scoped` in its view when the result
    /// arrives, and the view is notified only if the result publishes.
    pub fn load<V: 'static>(
        &mut self,
        scope: S,
        work: impl Future<Output = Result<T, E>> + 'static,
        owner: fn(&mut V) -> &mut Self,
        cx: &mut Context<V>,
    ) where
        S: 'static,
        T: 'static,
        E: 'static,
    {
        let ticket = self.begin(scope);
        self.task = Some(cx.spawn(async move |view, cx| {
            let result = work.await;
            // A closed view has nothing left to publish to.
            let _ = view.update(cx, |view, cx| {
                if owner(view).settle(ticket, result) {
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    /// Stops the pending request without publishing its result. The current
    /// scope keeps any value or failure it had; the owner notifies its view.
    pub fn cancel(&mut self) {
        self.pending = None;
        self.task = None;
    }

    /// The scope the destination asks for now.
    pub fn scope(&self) -> Option<&S> {
        self.scope.as_ref()
    }

    pub fn readiness(&self) -> Readiness<'_, S, T, E> {
        let Some(scope) = &self.scope else {
            return Readiness::Idle;
        };
        match &self.accepted {
            Some((accepted, value)) if accepted == scope => Readiness::Ready(Current {
                scope: accepted,
                value,
                refreshing: self.pending.is_some(),
                refresh_failed: self.failure.as_ref(),
            }),
            _ if self.pending.is_some() => Readiness::Pending,
            _ => self
                .failure
                .as_ref()
                .map_or(Readiness::Idle, Readiness::Failed),
        }
    }

    /// The last value accepted for a scope other than the current one, with
    /// that scope. It never authorizes an action for the current scope.
    pub fn retained(&self) -> Option<(&S, &T)> {
        self.accepted
            .as_ref()
            .filter(|(accepted, _)| self.scope.as_ref() != Some(accepted))
            .map(|(scope, value)| (scope, value))
    }

    fn begin(&mut self, scope: S) -> Ticket {
        if self.scope.as_ref() != Some(&scope) {
            self.failure = None;
            self.scope = Some(scope);
        }
        self.issued += 1;
        let ticket = Ticket(self.issued);
        self.pending = Some(ticket);
        ticket
    }

    /// Publishes `result` if `ticket` is still the latest request.
    fn settle(&mut self, ticket: Ticket, result: Result<T, E>) -> bool {
        if self.pending != Some(ticket) {
            return false;
        }
        let Some(scope) = &self.scope else {
            return false;
        };
        self.pending = None;
        match result {
            Ok(value) => {
                self.accepted = Some((scope.clone(), value));
                self.failure = None;
            }
            Err(error) => self.failure = Some(error),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Books = Scoped<&'static str, Vec<&'static str>, &'static str>;

    fn ready<'a>(
        scope: &'a &'static str,
        value: &'a Vec<&'static str>,
        refreshing: bool,
        refresh_failed: Option<&'a &'static str>,
    ) -> Readiness<'a, &'static str, Vec<&'static str>, &'static str> {
        Readiness::Ready(Current {
            scope,
            value,
            refreshing,
            refresh_failed,
        })
    }

    #[test]
    fn nothing_is_shown_until_a_result_and_a_valid_empty_result_is_ready() {
        let mut books = Books::default();
        assert_eq!(books.readiness(), Readiness::Idle);
        let first = books.begin("Novels");
        assert_eq!(books.readiness(), Readiness::Pending);
        assert!(books.settle(first, Ok(Vec::new())));
        assert_eq!(
            books.readiness(),
            ready(&"Novels", &Vec::new(), false, None)
        );
    }

    #[test]
    fn a_failed_initial_load_is_a_failure_and_a_successful_retry_clears_it() {
        let mut books = Books::default();
        let first = books.begin("Novels");
        assert!(books.settle(first, Err("unreadable")));
        assert_eq!(books.readiness(), Readiness::Failed(&"unreadable"));
        let retry = books.begin("Novels");
        assert_eq!(books.readiness(), Readiness::Pending);
        assert!(books.settle(retry, Ok(vec!["Dune"])));
        assert_eq!(
            books.readiness(),
            ready(&"Novels", &vec!["Dune"], false, None)
        );
    }

    #[test]
    fn only_the_latest_request_publishes_whatever_order_results_arrive_in() {
        let mut books = Books::default();
        let novels = books.begin("Novels");
        let essays = books.begin("Essays");
        assert!(books.settle(essays, Ok(vec!["Walden"])));
        assert!(!books.settle(novels, Ok(vec!["Dune"])));
        assert_eq!(
            books.readiness(),
            ready(&"Essays", &vec!["Walden"], false, None)
        );
        assert_eq!(books.retained(), None);

        // Returning to a scope: its earlier request is still superseded.
        let early = books.begin("Novels");
        books.begin("Essays");
        let late = books.begin("Novels");
        assert!(!books.settle(early, Ok(vec!["Old"])));
        assert_eq!(books.readiness(), Readiness::Pending);
        assert!(books.settle(late, Ok(vec!["Dune"])));
        assert_eq!(
            books.readiness(),
            ready(&"Novels", &vec!["Dune"], false, None)
        );
    }

    #[test]
    fn a_same_scope_refresh_keeps_the_accepted_value_through_failure() {
        let mut books = Books::default();
        let first = books.begin("Novels");
        books.settle(first, Ok(vec!["Dune"]));
        let refresh = books.begin("Novels");
        assert_eq!(
            books.readiness(),
            ready(&"Novels", &vec!["Dune"], true, None)
        );
        assert!(books.settle(refresh, Err("offline")));
        assert_eq!(
            books.readiness(),
            ready(&"Novels", &vec!["Dune"], false, Some(&"offline"))
        );
        let retry = books.begin("Novels");
        assert_eq!(
            books.readiness(),
            ready(&"Novels", &vec!["Dune"], true, Some(&"offline"))
        );
        assert!(books.settle(retry, Ok(Vec::new())));
        assert_eq!(
            books.readiness(),
            ready(&"Novels", &Vec::new(), false, None)
        );
    }

    #[test]
    fn another_scopes_value_is_only_retained_under_its_own_scope() {
        let mut books = Books::default();
        let novels = books.begin("Novels");
        books.settle(novels, Ok(vec!["Dune"]));
        let essays = books.begin("Essays");
        assert_eq!(books.readiness(), Readiness::Pending);
        assert_eq!(books.retained(), Some((&"Novels", &vec!["Dune"])));
        assert!(books.settle(essays, Err("unreadable")));
        assert_eq!(books.readiness(), Readiness::Failed(&"unreadable"));
        assert_eq!(books.retained(), Some((&"Novels", &vec!["Dune"])));

        // A failure belongs to its scope.
        books.begin("Novels");
        assert_eq!(
            books.readiness(),
            ready(&"Novels", &vec!["Dune"], true, None)
        );
    }

    #[test]
    fn a_cancelled_request_never_publishes() {
        let mut books = Books::default();
        let first = books.begin("Novels");
        books.cancel();
        assert_eq!(books.readiness(), Readiness::Idle);
        assert!(!books.settle(first, Ok(vec!["Dune"])));
        assert_eq!(books.readiness(), Readiness::Idle);

        let second = books.begin("Novels");
        books.settle(second, Ok(vec!["Dune"]));
        let refresh = books.begin("Novels");
        books.cancel();
        assert!(!books.settle(refresh, Ok(Vec::new())));
        assert_eq!(
            books.readiness(),
            ready(&"Novels", &vec!["Dune"], false, None)
        );

        let failing = books.begin("Essays");
        books.settle(failing, Err("unreadable"));
        books.begin("Essays");
        books.cancel();
        assert_eq!(books.readiness(), Readiness::Failed(&"unreadable"));
    }
}
