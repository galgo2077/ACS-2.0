use std::{collections::HashMap, time::SystemTime};

use crate::contracts::{
    error::Diagnostic,
    event::{EventKind, Outcome, TokenUsage},
    platform::WakeState,
};

use super::{ActionKind, EventOrigin, SessionSnapshot};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Counters {
    pub commands: Option<u64>,
    pub tests: Option<u64>,
    pub fresh: Option<u64>,
    pub cached: Option<u64>,
    pub total: Option<u64>,
}

#[derive(Default)]
pub(super) struct Activity<'a> {
    pub counters: Counters,
    pub operation: Option<&'a str>,
    pub last_error: Option<&'a Diagnostic>,
    pub recovery: Option<(WakeState, Option<SystemTime>)>,
    pub last_action: Option<(Outcome, SystemTime)>,
}

#[derive(Clone, Copy)]
struct Action {
    kind: Option<ActionKind>,
    usage: Counters,
}

impl Action {
    fn from_receipt(kind: Option<ActionKind>, usage: Option<TokenUsage>) -> Self {
        let mut counters = Counters::default();
        if let Some(usage) = usage {
            match (usage.input, usage.cached_input) {
                (Some(input), Some(cached)) if cached > input => {}
                (input, cached) => {
                    counters.cached = cached;
                    counters.fresh = input.zip(cached).and_then(|(i, c)| i.checked_sub(c));
                }
            }
            counters.total = usage
                .input
                .zip(usage.output)
                .and_then(|(i, o)| i.checked_add(o));
        }
        Self {
            kind,
            usage: counters,
        }
    }

    fn reconcile(&mut self, other: Self) {
        if self.kind != other.kind {
            self.kind = None;
        }
        if self.usage.fresh != other.usage.fresh {
            self.usage.fresh = None;
        }
        if self.usage.cached != other.usage.cached {
            self.usage.cached = None;
        }
        if self.usage.total != other.usage.total {
            self.usage.total = None;
        }
    }
}

impl<'a> Activity<'a> {
    pub fn from_session(session: &'a SessionSnapshot) -> Self {
        let mut activity = Self::default();
        let mut events = HashMap::<&str, Option<&super::ObservedEvent>>::new();
        let mut actions = HashMap::<&str, Action>::new();
        let mut complete = session.complete;

        for entry in &session.events {
            let event = &entry.event;
            if entry.origin == EventOrigin::Inherited {
                continue;
            }
            match &event.kind {
                EventKind::Receipt(receipt) if receipt.binding != session.binding => continue,
                EventKind::Recovery { binding, .. } if *binding != session.binding => continue,
                _ => {}
            }
            if event.id.is_empty() {
                complete = false;
                continue;
            }
            // Preserve identical deliveries, but discard conflicting identities.
            events
                .entry(event.id.as_str())
                .and_modify(|previous| {
                    if previous.is_some_and(|first| {
                        first.event != *event || first.action_kind != entry.action_kind
                    }) {
                        *previous = None;
                        complete = false;
                    }
                })
                .or_insert(Some(entry));
        }

        let mut events: Vec<_> = events.into_values().flatten().collect();
        events.sort_unstable_by(|left, right| {
            (left.event.timestamp, &left.event.id).cmp(&(right.event.timestamp, &right.event.id))
        });
        for entry in events {
            match &entry.event.kind {
                EventKind::Operation(label) => activity.operation = Some(label),
                EventKind::Diagnostic(error) => activity.last_error = Some(error),
                EventKind::Recovery {
                    state, deadline, ..
                } => {
                    activity.recovery = Some((*state, *deadline));
                }
                EventKind::Receipt(receipt) => {
                    if receipt.action_id.is_empty() {
                        complete = false;
                        continue;
                    }
                    let action = Action::from_receipt(entry.action_kind, receipt.usage);
                    actions
                        .entry(&receipt.action_id)
                        .and_modify(|previous| previous.reconcile(action))
                        .or_insert(action);
                    activity.last_action = Some((receipt.outcome, entry.event.timestamp));
                }
            }
        }

        if complete {
            activity.counters = Counters {
                commands: Some(0),
                tests: Some(0),
                fresh: Some(0),
                cached: Some(0),
                total: Some(0),
            };
            for action in actions.into_values() {
                let counters = &mut activity.counters;
                counters.commands = add(
                    counters.commands,
                    action.kind.map(|k| u64::from(k == ActionKind::Command)),
                );
                counters.tests = add(
                    counters.tests,
                    action.kind.map(|k| u64::from(k == ActionKind::Test)),
                );
                counters.fresh = add(counters.fresh, action.usage.fresh);
                counters.cached = add(counters.cached, action.usage.cached);
                counters.total = add(counters.total, action.usage.total);
            }
        }
        activity
    }
}

fn add(left: Option<u64>, right: Option<u64>) -> Option<u64> {
    left.zip(right).and_then(|(l, r)| l.checked_add(r))
}

/// Allow printable text only, bounded by character count. In particular filter
/// terminal controls, Unicode line separators and directional overrides.
pub(super) fn safe_label(text: &str) -> String {
    text.chars()
        .take(240)
        .map(|character| {
            if character.is_control()
                || matches!(character,
            '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' |
            '\u{2066}'..='\u{2069}')
            {
                '\u{fffd}'
            } else {
                character
            }
        })
        .collect()
}
