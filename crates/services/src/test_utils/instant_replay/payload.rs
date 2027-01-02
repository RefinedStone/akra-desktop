//! Only synthetic scalar projections of Tunnel's audit-diagnostics contract.
//! The receipt join is explicit: a shared time window is not ownership.
use super::Ticket;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default, PartialEq, Eq)]
struct Bytes {
    observed_sum: u64,
    missing: usize,
}

impl Bytes {
    fn observe(&mut self, sample: Option<u64>) {
        match sample {
            Some(bytes) => self.observed_sum += bytes,
            None => self.missing += 1,
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Group {
    responses: usize,
    json: Bytes,
}

impl Group {
    fn observe(&mut self, json: Option<u64>) {
        self.responses += 1;
        self.json.observe(json);
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Traffic {
    exec: Group,
    polls: Group,
    empty_polls: Group,
    terminal_empty_polls: usize,
    missing_empty_poll_running: usize,
    details: Group,
    // Denominator for each Bytes field is responses. Missing is not zero.
    responses: usize,
    json: Bytes,
    text: Bytes,
    structured: Bytes,
    meta: Bytes,
    output: Bytes,
    dropped: Bytes,
    truncated: usize,
    ambiguous_receipts: usize,
    conflicting_responses: usize,
    missing_response: usize,
}

// tools/list, instructions and model usage are independently sampled once.
// No implied reinjection, JSON-to-token multiplier or subscription calculator.
#[derive(Debug, PartialEq, Eq)]
struct ContextSample {
    tool_schema_bytes: Option<u64>,
    server_instruction_bytes: Option<u64>,
    task_instruction_bytes: Option<u64>,
    local_cl100k_base_estimate: Option<usize>,
    subscription_debit: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Route {
    Ordinary,
    Managed,
}

#[derive(Clone, Copy)]
struct Receipt {
    ticket: Ticket,
    route: Route,
    run: u64,
    trace: u64,
}

// Exact duplicates are replay. A reused sequence with different content or
// an absent sequence leaves selection untrusted, rather than order-dependent.
fn select_response(audit: &[Value], run: u64, trace: u64) -> Result<Option<&Value>, ()> {
    let mut rows = BTreeMap::new();
    for row in audit.iter().filter(|row| {
        row["runId"] == run
            && row["traceId"] == trace
            && row["event"] == "response.written"
            && row["method"] == "tools/call"
    }) {
        let seq = row["seq"].as_u64().ok_or(())?;
        if rows.insert(seq, row).is_some_and(|prior| prior != row) {
            return Err(());
        }
    }
    Ok(rows.into_values().next_back())
}

fn traffic(ticket: Ticket, route: Route, receipts: &[Receipt], audit: &[Value]) -> Traffic {
    let mut totals = Traffic::default();
    let mut owners = BTreeMap::<_, BTreeSet<_>>::new();
    for r in receipts {
        owners
            .entry((r.run, r.trace))
            .or_default()
            .insert((r.ticket, r.route));
    }
    for ((run, trace), owners) in owners {
        if !owners.contains(&(ticket, route)) {
            continue;
        }
        if owners.len() != 1 {
            totals.ambiguous_receipts += 1;
            continue;
        }
        let row = match select_response(audit, run, trace) {
            Ok(Some(row)) => row,
            Ok(None) => {
                totals.missing_response += 1;
                continue;
            }
            Err(()) => {
                totals.conflicting_responses += 1;
                continue;
            }
        };
        // These fields overlap. Only the envelope contributes to JSON bytes.
        let json = row["resultJsonBytes"].as_u64();
        let output = row["returnedOutputBytes"].as_u64();
        let dropped = row["droppedOutputBytes"].as_u64();
        totals.responses += 1;
        totals.json.observe(json);
        totals.text.observe(row["contentTextBytes"].as_u64());
        totals
            .structured
            .observe(row["structuredContentBytes"].as_u64());
        totals.meta.observe(row["uiMetaBytes"].as_u64());
        totals.output.observe(output);
        totals.dropped.observe(dropped);
        totals.truncated += usize::from(dropped.is_some_and(|n| n > 0));

        let group = match row["tool"].as_str() {
            Some("exec_command" | "task_submit") => &mut totals.exec,
            Some("read_process_tail") => &mut totals.details,
            Some("read_process" | "task_wait") => {
                if output == Some(0) {
                    totals.empty_polls.observe(json);
                    match row["running"].as_bool() {
                        Some(false) => totals.terminal_empty_polls += 1,
                        None => totals.missing_empty_poll_running += 1,
                        Some(true) => {}
                    }
                }
                &mut totals.polls
            }
            _ => continue,
        };
        group.observe(json);
    }
    totals
}

fn group_summary(group: &Group) -> (usize, u64, usize) {
    (group.responses, group.json.observed_sum, group.json.missing)
}

#[test]
fn i0_tunnel_response_envelopes_are_neither_progress_nor_tokens() {
    use super::tests::FIRST;
    use Route::*;
    let mut audit = Vec::new();
    let mut receipts = Vec::new();
    // Synthetic distribution preserving the observed group totals only.
    let sizes = [
        18000, 18000, 18000, 18000, 21039, 3300, 3300, 3300, 3300, 3300, 3300, 3300, 3300, 3230,
        20000, 20000, 20000, 23042,
    ];
    for (trace, bytes) in sizes.into_iter().enumerate() {
        receipts.push(Receipt {
            ticket: FIRST,
            route: Ordinary,
            run: 1,
            trace: trace as u64,
        });
        let tool = if trace < 5 {
            "exec_command"
        } else {
            "read_process"
        };
        let output = if (5..14).contains(&trace) { 0 } else { 512 };
        for (seq, event) in ["tool.finished", "response.written", "process.finished"]
            .into_iter()
            .enumerate()
        {
            audit.push(json!({"runId":1,"traceId":trace,"seq":seq,"event":event,
                "method":"tools/call","tool":tool,"resultJsonBytes":bytes,
                "contentTextBytes":1000,"structuredContentBytes":1200,"uiMetaBytes":10,
                "returnedOutputBytes":output,"running":trace!=13}));
        }
    }
    audit.push(
        json!({"runId":1,"traceId":0,"seq":4,"event":"response.written",
        "method":"tools/list","resultJsonBytes":9000}),
    );
    receipts.push(Receipt {
        ticket: FIRST,
        route: Managed,
        run: 2,
        trace: 0,
    });
    audit.push(
        json!({"runId":2,"traceId":0,"seq":3,"event":"response.written",
        "method":"tools/call","tool":"task_wait","resultJsonBytes":99}),
    );
    let t = traffic(FIRST, Ordinary, &receipts, &audit);
    assert_eq!(group_summary(&t.exec), (5, 93039, 0));
    assert_eq!(group_summary(&t.polls), (13, 112672, 0));
    assert_eq!(
        (t.responses, t.json.observed_sum, t.json.missing),
        (18, 205711, 0)
    );
    assert_eq!(group_summary(&t.empty_polls), (9, 29630, 0));
    assert_eq!(t.terminal_empty_polls, 1); // not all removable
    assert_eq!(
        (
            t.text.observed_sum,
            t.structured.observed_sum,
            t.meta.observed_sum,
            t.output.observed_sum
        ),
        (18000, 21600, 180, 4608)
    );
    audit.extend_from_within(..);
    receipts.extend_from_within(..);
    assert_eq!(traffic(FIRST, Ordinary, &receipts, &audit), t);
    let managed = traffic(FIRST, Managed, &receipts, &audit);
    assert_eq!(
        (
            managed.json.observed_sum,
            managed.output.missing,
            managed.empty_polls.responses
        ),
        (99, 1, 0)
    );

    // Token IDs of an approved synthetic two-token candidate, pre-tokenized
    // offline. No transport or UI content is retained or sent for estimation.
    let context = ContextSample {
        tool_schema_bytes: Some(9000),
        server_instruction_bytes: Some(800),
        task_instruction_bytes: Some(100),
        local_cl100k_base_estimate: Some([15339, 1917].len()),
        subscription_debit: None,
    };
    println!("I0 synthetic ordinary={t:?} managed={managed:?} context={context:?}");
}

#[test]
fn i0_field_coverage_does_not_treat_missing_as_zero() {
    use super::tests::FIRST;
    let receipts = (1..=3)
        .map(|trace| Receipt {
            ticket: FIRST,
            route: Route::Ordinary,
            run: 1,
            trace,
        })
        .collect::<Vec<_>>();
    let audit = [
        json!({"runId":1,"traceId":1,"seq":1,"method":"tools/call","event":"response.written",
            "tool":"read_process_tail","resultJsonBytes":41,"returnedOutputBytes":4,"droppedOutputBytes":9}),
        json!({"runId":1,"traceId":2,"seq":2,"method":"tools/call","event":"response.written",
            "tool":"read_process","returnedOutputBytes":0,"contentTextBytes":0,"droppedOutputBytes":5}),
        json!({"runId":1,"traceId":3,"seq":3,"method":"tools/call","event":"response.failed",
            "tool":"read_process","resultJsonBytes":100}),
    ];
    let t = traffic(FIRST, Route::Ordinary, &receipts, &audit);
    assert_eq!((t.responses, t.missing_response, t.truncated), (2, 1, 2));
    assert_eq!(group_summary(&t.details), (1, 41, 0));
    assert_eq!(group_summary(&t.polls), (1, 0, 1));
    assert_eq!(group_summary(&t.empty_polls), (1, 0, 1));
    assert_eq!(
        (t.terminal_empty_polls, t.missing_empty_poll_running),
        (0, 1)
    );
    assert_eq!((t.json.observed_sum, t.json.missing), (41, 1));
    assert_eq!((t.text.observed_sum, t.text.missing), (0, 1));
    assert_eq!((t.structured.observed_sum, t.structured.missing), (0, 2));
    assert_eq!((t.meta.observed_sum, t.meta.missing), (0, 2));
    assert_eq!((t.output.observed_sum, t.output.missing), (4, 0));
    assert_eq!((t.dropped.observed_sum, t.dropped.missing), (14, 0));
}

#[test]
fn i0_ambiguous_receipts_and_conflicting_responses_are_order_independent() {
    use super::tests::FIRST;
    let first = Receipt {
        ticket: FIRST,
        route: Route::Ordinary,
        run: 1,
        trace: 1,
    };
    let other = Ticket {
        attempt: 2,
        request: 2,
        ..FIRST
    };
    let mut receipts = [
        first,
        Receipt {
            ticket: other,
            ..first
        },
        Receipt { trace: 2, ..first },
        Receipt {
            route: Route::Managed,
            trace: 2,
            ..first
        },
        Receipt { trace: 3, ..first },
        Receipt { trace: 4, ..first },
        Receipt { trace: 5, ..first },
        Receipt { trace: 5, ..first },
    ];
    let response = |trace, seq, bytes| {
        json!({
            "runId":1,"traceId":trace,"seq":seq,"event":"response.written",
            "method":"tools/call","tool":"read_process","resultJsonBytes":bytes,"returnedOutputBytes":1,
        })
    };
    let mut audit = [
        response(1, Some(1), 10),
        response(2, Some(1), 20),
        response(3, Some(2), 30),
        response(3, Some(2), 31), // conflicting terminal measurements
        response(4, None, 40),    // sequence cannot order this row
        response(5, Some(1), 50),
        response(5, Some(2), 99),
        response(5, Some(2), 99), // exact replay counts once
    ];
    let ordinary = traffic(FIRST, Route::Ordinary, &receipts, &audit);
    assert_eq!(ordinary.ambiguous_receipts, 2);
    assert_eq!(ordinary.conflicting_responses, 2);
    assert_eq!(ordinary.missing_response, 0);
    assert_eq!(ordinary.responses, 1);
    assert_eq!(group_summary(&ordinary.polls), (1, 99, 0));
    let other = traffic(other, Route::Ordinary, &receipts, &audit);
    let managed = traffic(FIRST, Route::Managed, &receipts, &audit);
    let unowned = Traffic {
        ambiguous_receipts: 1,
        ..Traffic::default()
    };
    assert_eq!(other, unowned);
    assert_eq!(managed, unowned);
    receipts.reverse();
    audit.reverse();
    assert_eq!(traffic(FIRST, Route::Ordinary, &receipts, &audit), ordinary);
    assert_eq!(traffic(FIRST, Route::Managed, &receipts, &audit), managed);
}
