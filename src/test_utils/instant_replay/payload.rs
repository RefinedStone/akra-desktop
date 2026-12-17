//! Only synthetic scalar projections of Tunnel's audit-diagnostics contract.
//! The receipt join is explicit: a shared time window is not ownership.
use super::Ticket;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Debug, Default, PartialEq, Eq)]
struct Traffic {
    exec: (usize, u64),
    polls: (usize, u64),
    empty_polls: (usize, u64),
    terminal_empty_polls: usize,
    details: (usize, u64),
    json_bytes: u64,
    text_bytes: u64,
    structured_bytes: u64,
    meta_bytes: u64,
    output_bytes: u64,
    missing_json: usize,
    missing_output: usize,
    missing_response: usize,
    truncated: usize,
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

fn traffic(ticket: Ticket, route: Route, receipts: &[Receipt], audit: &[Value]) -> Traffic {
    let mut totals = Traffic::default();
    let mut seen = BTreeSet::new();
    for receipt in receipts
        .iter()
        .filter(|r| r.ticket == ticket && r.route == route)
    {
        if !seen.insert((receipt.run, receipt.trace)) {
            continue;
        }
        let response = audit
            .iter()
            .filter(|row| {
                row["runId"] == receipt.run
                    && row["traceId"] == receipt.trace
                    && row["event"] == "response.written"
                    && row["method"] == "tools/call"
            })
            .max_by_key(|row| row["seq"].as_u64());
        let Some(row) = response else {
            totals.missing_response += 1;
            continue;
        };
        let Some(bytes) = row["resultJsonBytes"].as_u64() else {
            totals.missing_json += 1;
            continue;
        };
        // These fields overlap. Only the envelope contributes to json_bytes.
        totals.json_bytes += bytes;
        totals.text_bytes += row["contentTextBytes"].as_u64().unwrap_or_default();
        totals.structured_bytes += row["structuredContentBytes"].as_u64().unwrap_or_default();
        totals.meta_bytes += row["uiMetaBytes"].as_u64().unwrap_or_default();
        totals.truncated += usize::from(row["droppedOutputBytes"].as_u64().is_some_and(|n| n > 0));
        let output = row["returnedOutputBytes"].as_u64();
        if let Some(n) = output {
            totals.output_bytes += n;
        } else {
            totals.missing_output += 1;
        }
        let group = match row["tool"].as_str() {
            Some("exec_command" | "task_submit") => &mut totals.exec,
            Some("read_process_tail") => &mut totals.details,
            Some("read_process" | "task_wait") => {
                if output == Some(0) {
                    totals.empty_polls.0 += 1;
                    totals.empty_polls.1 += bytes;
                    totals.terminal_empty_polls += usize::from(row["running"] == false);
                }
                &mut totals.polls
            }
            _ => continue,
        };
        group.0 += 1;
        group.1 += bytes;
    }
    totals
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
    assert_eq!(t.exec, (5, 93039));
    assert_eq!(t.polls, (13, 112672));
    assert_eq!(t.json_bytes, 205711);
    assert_eq!(t.empty_polls, (9, 29630));
    assert_eq!(t.terminal_empty_polls, 1); // not all removable
    assert_eq!(
        (
            t.text_bytes,
            t.structured_bytes,
            t.meta_bytes,
            t.output_bytes
        ),
        (18000, 21600, 180, 4608)
    );
    audit.extend_from_within(..);
    receipts.extend_from_within(..);
    assert_eq!(traffic(FIRST, Ordinary, &receipts, &audit), t);
    let managed = traffic(FIRST, Managed, &receipts, &audit);
    assert_eq!(
        (
            managed.json_bytes,
            managed.missing_output,
            managed.empty_polls.0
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
fn i0_detail_reads_and_gaps_are_not_empty_polls() {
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
            "tool":"read_process","returnedOutputBytes":0}),
        json!({"runId":1,"traceId":3,"seq":3,"method":"tools/call","event":"response.failed",
            "tool":"read_process","resultJsonBytes":100}),
    ];
    let t = traffic(FIRST, Route::Ordinary, &receipts, &audit);
    assert_eq!((t.missing_response, t.missing_json, t.truncated), (1, 1, 1));
    assert_eq!((t.details, t.json_bytes, t.empty_polls.0), ((1, 41), 41, 0));
}
