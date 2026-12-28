use serde_json::{Value, json};
use std::fs;
use tokn::{
    collector::{Roots, claude_status, run},
    usage::{Agent, Session, limits},
};

fn event(kind: &str, payload: Value) -> String {
    json!({"timestamp":"2026-03-20T10:00:00Z","type":kind,"payload":payload}).to_string() + "\n"
}
fn legacy(n: u64) -> String {
    event(
        "event_msg",
        json!({"type":"token_count","info":{"total_token_usage":{"total_tokens":n},"last_token_usage":{"input_tokens":100,"cached_input_tokens":50,"output_tokens":20,"reasoning_output_tokens":10}},"rate_limits":{"primary":{"used_percent":55,"window_minutes":10080},"secondary":null}}),
    )
}

#[test]
fn modern_codex_counts_each_response_once_even_with_legacy_echoes() {
    let mut s = Session::default();
    let mut data = event("event_msg", json!({"type":"task_started"}));
    for (model, id) in [("first", "a"), ("first", "a"), ("second", "b")] {
        data += &event(
            "token_usage_record",
            json!({"response_id":id,"model":model,"usage":{"total_tokens":120}}),
        );
        data += &legacy(120);
    }
    s.read(Agent::Codex, data.as_bytes(), false).unwrap();
    assert_eq!(s.total, 240);
    assert!(s.active);
    assert_eq!(s.days.values().next().unwrap()["second"], 120);
    assert_eq!(s.limits.len(), 1);
    assert_eq!(s.limits[0].label(), "Weekly");
    s.read(
        Agent::Codex,
        event("event_msg", json!({"type":"task_complete"})).as_bytes(),
        false,
    )
    .unwrap();
    assert!(!s.active)
}

#[test]
fn incomplete_lines_and_legacy_duplicates() {
    let mut s = Session::default();
    let data = legacy(120)
        + &event("event_msg", json!({"type":"token_count","info":null}))
        + &legacy(120)
        + &legacy(240);
    s.read(Agent::Codex, &data.as_bytes()[..data.len() - 4], false)
        .unwrap();
    assert_eq!(s.total, 120);
    s.read(Agent::Codex, &data.as_bytes()[s.offset as usize..], false)
        .unwrap();
    assert_eq!(s.total, 240);
}

#[test]
fn future_event_cannot_pin_the_file_and_an_expired_primary_leaves_the_weekly_reading() {
    let mut s = Session::default();
    let now = chrono::Local::now().timestamp();
    let data = quota(now + 3600, weekly(100, now + 604800))
        + &quota(
            now,
            json!({
                "primary":{"used_percent":100,"window_minutes":300,"resets_at":now},
                "secondary":{"used_percent":22,"window_minutes":10080,"resets_at":now+7200}
            }),
        );
    s.read(Agent::Codex, data.as_bytes(), false).unwrap();
    assert_eq!(s.limits.len(), 1);
    assert_eq!(s.limits[0].minutes, Some(10080));
    assert_eq!(s.limits[0].remaining_at(now), Some(78.));
}

#[test]
fn claude_replays_split_messages_and_cache() {
    let mut s = Session::default();
    for (uuid, id) in [("1", "a"), ("2", "a"), ("1", "a"), ("3", "b")] {
        let line=json!({"type":"assistant","uuid":uuid,"timestamp":"2026-03-20T10:00:00Z","message":{"id":id,"model":"claude-opus","stop_reason":"end_turn","usage":{"input_tokens":10,"output_tokens":3,"cache_read_input_tokens":9,"cache_creation_input_tokens":5}}}).to_string()+"\n";
        s.read(Agent::Claude, line.as_bytes(), false).unwrap();
    }
    assert_eq!(s.total, 54);
    assert!(!s.active);
}

#[test]
fn windows_are_optional() {
    assert!(limits(&json!({"primary":null,"secondary":null}), 0).is_empty());
    let windows = limits(
        &json!({"seven_day":{"used_percentage":12,"resets_at":1798322529}}),
        1,
    );
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].minutes, Some(10080));
    assert_eq!(
        limits(&json!({"primary":{"used_percent":33}}), 0)[0].minutes,
        None
    );
}

#[test]
fn claude_status_ignores_missing_limits_and_compresses_repeated_readings() {
    let root = std::env::temp_dir().join(format!(
        "tokn-claude-{}",
        chrono::Local::now().timestamp_nanos_opt().unwrap()
    ));
    let now = chrono::Local::now().timestamp();
    let report =
        json!({"rate_limits":{"five_hour":{"used_percentage":15.5,"resets_at":now + 1800}}})
            .to_string();
    for _ in 0..5 {
        claude_status(&root, report.as_bytes()).unwrap();
    }
    let limits = root.join("claude-limits.json");
    let before = fs::read(&limits).unwrap();
    claude_status(&root, b"{}" as &[u8]).unwrap();
    claude_status(&root, br#"{"rate_limits":{"five_hour":null}}"# as &[u8]).unwrap();
    assert_eq!(fs::read(&limits).unwrap(), before);
    let history: Vec<tokn::usage::Limit> =
        serde_json::from_slice(&fs::read(root.join("claude-history.json")).unwrap()).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].used, 15.5);
    fs::remove_dir_all(root).unwrap();
}

fn quota(at: i64, data: Value) -> String {
    let timestamp = chrono::DateTime::from_timestamp(at, 0)
        .unwrap()
        .to_rfc3339();
    json!({"timestamp":timestamp,"type":"event_msg","payload":{"type":"token_count","rate_limits":data}})
        .to_string() + "\n"
}

fn weekly(used: u32, reset: i64) -> Value {
    json!({"limit_id":"codex","primary":{"used_percent":used,"window_minutes":10080,"resets_at":reset}})
}

#[test]
fn malformed_expired_and_unrelated_events_do_not_clear_a_valid_quota() {
    let mut s = Session::default();
    let now = chrono::Local::now().timestamp();
    let mut data = quota(now - 10, weekly(16, now + 900));
    for r in [
        json!({"primary":null,"secondary":null}),
        json!({"primary":{"used_percent":0}}),
        json!({"primary":{"used_percent":9,"window_minutes":0}}),
        json!({"primary":{"used_percent":9,"resets_at":"invalid"}}),
        json!({"primary":{"used_percent":101}}),
        json!({"limit_id":"other","primary":{"used_percent":100}}),
        weekly(100, now - 1),
    ] {
        data += &quota(now, r);
    }
    s.read(Agent::Codex, data.as_bytes(), false).unwrap();
    let w = &s.limits[0];
    assert_eq!(w.observed, now - 10);
    assert_eq!(w.remaining_at(now), Some(84.));
    assert_eq!(w.remaining_at(now - 11), None);
    assert_eq!(w.remaining_at(now + 900), None);
}

#[test]
fn transient_zeros_do_not_refresh_usage_or_mask_a_real_reset() {
    let now = chrono::Local::now().timestamp();
    let mut s = Session::default();
    let earlier = now - 600;
    let mut data = quota(earlier, weekly(51, now));
    for delta in [1, 200, 400, 599] {
        data += &quota(earlier + delta, weekly(0, now + 604800));
    }
    s.read(Agent::Codex, data.as_bytes(), false).unwrap();
    assert_eq!(s.limits[0].observed, earlier);
    assert_eq!(s.limits[0].used, 51.);
    s.read(
        Agent::Codex,
        quota(now, weekly(0, now + 604800)).as_bytes(),
        false,
    )
    .unwrap();
    assert_eq!(s.limits[0].observed, now);
    assert_eq!(s.limits[0].used, 0.);

    let mut s = Session::default();
    let data = quota(now - 901, weekly(12, now + 86400)) + &quota(now, weekly(0, now + 604800));
    s.read(Agent::Codex, data.as_bytes(), false).unwrap();
    assert_eq!(s.limits[0].used, 0.);
}

#[test]
fn concurrent_quota_only_streams_reconcile_echoes_and_refresh_after_cache_restart() {
    let root = std::env::temp_dir().join(format!(
        "tokn-quota-{}",
        chrono::Local::now().timestamp_nanos_opt().unwrap()
    ));
    let roots = Roots {
        codex: root.join("codex"),
        claude: root.join("claude"),
        data: root.join("data"),
    };
    let dir = roots.codex.join("sessions");
    fs::create_dir_all(&dir).unwrap();
    let now = chrono::Local::now().timestamp();
    let reset = now + 12345;
    let path = dir.join("a.jsonl");
    let log = quota(now - 300, weekly(55, reset));
    fs::write(&path, &log).unwrap();
    fs::write(dir.join("b.jsonl"), quota(now - 298, weekly(53, reset + 2))).unwrap();
    fs::write(
        dir.join("c.jsonl"),
        quota(now - 295, weekly(0, now + 604800)) + &quota(now - 100, weekly(0, now + 604800)),
    )
    .unwrap();
    let read = || {
        let mut snapshot = None;
        run(roots.clone(), false, |s| {
            if s.pending == 0 {
                snapshot = Some(s);
            }
            true
        });
        snapshot.unwrap()
    };
    let first = read();
    assert_eq!(first.limits[0].1[0].used, 55.);
    assert_eq!(first.limits[0].1[0].observed, now - 300);
    assert_eq!(first.samples[&Agent::Codex].len(), 1);
    fs::write(&path, log + &quota(now, weekly(56, reset - 1))).unwrap();
    let second = read();
    assert_eq!(second.limits[0].1[0].used, 56.);
    assert_eq!(second.samples[&Agent::Codex].len(), 2);
    assert!(first.limits[0].1[0].same_window(&second.limits[0].1[0]));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn live_append_updates_quota_and_tokens_without_reopening_the_panel() {
    use std::{io::Write, sync::mpsc, time::Duration};
    let root = std::env::temp_dir().join(format!(
        "tokn-live-{}-{}",
        std::process::id(),
        chrono::Local::now().timestamp_nanos_opt().unwrap()
    ));
    let roots = Roots {
        codex: root.join("codex"),
        claude: root.join("claude"),
        data: root.join("data"),
    };
    let dir = roots.codex.join("sessions");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("live.jsonl");
    let now = chrono::Local::now().timestamp();
    let reading = |at, used, total| {
        let mut v: Value = serde_json::from_str(&quota(at, weekly(used, now + 3600))).unwrap();
        v["payload"]["info"] = json!({"total_token_usage":{"total_tokens":total}});
        v.to_string() + "\n"
    };
    fs::write(&path, reading(now - 1, 25, 100)).unwrap();
    let (tx, rx) = mpsc::channel();
    let monitor = std::thread::spawn(move || {
        let mut prev = 0;
        run(roots, true, |s| {
            if s.pending != 0 || s.totals[0] == prev {
                return true;
            }
            prev = s.totals[0];
            tx.send((prev, s.limits[0].1[0].used)).is_ok() && prev < 150
        });
    });
    let next = || rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(next(), (100, 25.));
    fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(reading(now, 41, 150).as_bytes())
        .unwrap();
    assert_eq!(next(), (150, 41.));
    monitor.join().unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn cache_upgrade_repairs_recent_blank_quota_and_preserves_pruned_totals() {
    let root = std::env::temp_dir().join(format!(
        "tokn-old-cache-{}",
        chrono::Local::now().timestamp_nanos_opt().unwrap()
    ));
    let roots = Roots {
        codex: root.join("codex"),
        claude: root.join("claude"),
        data: root.join("data"),
    };
    let dir = roots.codex.join("sessions");
    fs::create_dir_all(&dir).unwrap();
    let now = chrono::Local::now().timestamp();
    let live = dir.join("live.jsonl");
    let pruned = dir.join("pruned.jsonl");
    fs::write(&live, legacy(120) + &quota(now, weekly(58, now + 1800))).unwrap();
    fs::write(&pruned, legacy(120)).unwrap();
    run(roots.clone(), false, |_| true);
    fs::remove_file(pruned).unwrap();
    {
        let db = rusqlite::Connection::open(roots.data.join("usage.sqlite")).unwrap();
        let path = live.to_str().unwrap();
        let summary: Vec<u8> = db
            .query_row(
                "SELECT summary FROM files_v1 WHERE path=?1",
                [path],
                |row| row.get(0),
            )
            .unwrap();
        let mut old: Value = serde_json::from_slice(&summary).unwrap();
        old.as_object_mut().unwrap().remove("limit_nanos");
        old["limits"] = json!([]);
        db.execute(
            "UPDATE files_v1 SET summary=?1 WHERE path=?2",
            rusqlite::params![serde_json::to_vec(&old).unwrap(), path],
        )
        .unwrap();
    }
    let mut repaired = false;
    run(roots, false, |s| {
        assert_eq!(s.totals[0], 240);
        if s.pending == 0 {
            assert_eq!(s.limits[0].1[0].used, 58.);
            repaired = true;
        }
        true
    });
    assert!(repaired);
    fs::remove_dir_all(root).unwrap();
}

fn compressed(bytes: &[u8]) -> Vec<u8> {
    #[cfg(target_os = "macos")]
    {
        use ruzstd::encoding::{CompressionLevel, compress_to_vec};
        compress_to_vec(bytes, CompressionLevel::Fastest)
    }
    #[cfg(not(target_os = "macos"))]
    zstd::encode_all(bytes, 1).unwrap()
}

#[test]
fn compressed_and_active_copies_do_not_double_count() {
    let root = std::env::temp_dir().join(format!(
        "tokn-test-{}-{}",
        std::process::id(),
        chrono::Local::now().timestamp_nanos_opt().unwrap()
    ));
    let roots = Roots {
        codex: root.join("codex"),
        claude: root.join("claude"),
        data: root.join("data"),
    };
    let dir = roots.codex.join("sessions");
    fs::create_dir_all(&dir).unwrap();
    let meta = event("session_meta", json!({"id":"same"}));
    let data = meta.clone() + &legacy(120);
    let mut packed = compressed(meta.as_bytes());
    packed.extend(compressed(legacy(120).as_bytes()));
    fs::write(dir.join("test.jsonl.zst"), packed).unwrap();
    fs::write(dir.join("test.jsonl"), &data).unwrap();
    for n in [120, 240] {
        let mut got = None;
        run(roots.clone(), false, |s| {
            if s.pending == 0 {
                got = Some(s.totals[0])
            }
            true
        });
        assert_eq!(got, Some(n));
        fs::write(dir.join("test.jsonl"), data.clone() + &legacy(240)).unwrap();
    }
    // Restart after the agent has rotated both source files out of its history.
    fs::remove_file(dir.join("test.jsonl.zst")).unwrap();
    fs::remove_file(dir.join("test.jsonl")).unwrap();
    let mut saved = None;
    run(roots, false, |s| {
        if s.pending == 0 {
            saved = Some((s.totals[0], s.rows.len(), s.rows[0].active));
        }
        true
    });
    assert_eq!(saved, Some((240, 1, false)));
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn prices_cached_input_once_and_marks_missing_rates() {
    use tokn::pricing::estimate;
    let u = json!({"input_tokens":1000000,"cached_input_tokens":500000,"output_tokens":100000});
    let price = estimate("gpt-5.5", &u, false, 1100000);
    assert_eq!(price.usd, 5.75);
    assert_eq!(price.covered, 1100000);
    assert_eq!(estimate("novel", &u, false, 1100000).covered, 0);
    let claude = json!({"input_tokens":1000000,"output_tokens":1000000,"cache_creation_input_tokens":1000000,"cache_read_input_tokens":1000000});
    assert_eq!(
        estimate("claude-opus-4-5-20251101", &claude, true, 4000000).usd,
        36.75
    );
}
#[test]
fn fork_keeps_its_identity() {
    let mut s = Session::default();
    let log = event("session_meta", json!({"id":"child"}))
        + &event("session_meta", json!({"id":"parent"}))
        + &event(
            "token_usage_record",
            json!({"thread_id":"parent","usage":{"total_tokens":888}}),
        )
        + &event(
            "token_usage_record",
            json!({"thread_id":"child","usage":{"total_tokens":321}}),
        );
    s.read(Agent::Codex, log.as_bytes(), false).unwrap();
    assert_eq!(s.total, 321);
    assert_eq!(s.id, "child");
}

#[test]
fn import_replaces_closed_days_and_yields_to_new_live_usage() {
    let dir = std::env::temp_dir().join(format!(
        "tokn-import-{}",
        chrono::Local::now().timestamp_nanos_opt().unwrap()
    ));
    let roots = Roots {
        data: dir.join("data"),
        codex: dir.join("codex"),
        claude: dir.join("claude"),
    };
    let sessions = roots.codex.join("sessions");
    fs::create_dir_all(&sessions).unwrap();
    fs::create_dir_all(&roots.data).unwrap();
    let day = chrono::DateTime::parse_from_rfc3339("2026-03-20T10:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Local)
        .date_naive();
    let yesterday = day.pred_opt().unwrap();
    let history = roots.data.join("history.json");
    fs::write(&history, json!({"days":{(yesterday.to_string()):{"A":500},(day.to_string()):{"B":140}}, "partial_day":day,"costs":{(yesterday.to_string()):{"usd":12.5,"covered":500}}}).to_string()).unwrap();
    let logs = legacy(120).replace("03-20", "03-19") + &legacy(240);
    for (extra, expected) in [("", 140), (&legacy(360)[..], 240)] {
        fs::write(sessions.join("a.jsonl"), logs.clone() + extra).unwrap();
        let mut final_snapshot = None;
        run(roots.clone(), false, |s| {
            if s.pending == 0 {
                final_snapshot = Some(s)
            }
            true
        });
        let s = final_snapshot.unwrap();
        assert_eq!(s.day(yesterday), 500);
        assert_eq!(s.costs[&yesterday].usd, 12.5);
        assert_eq!(s.day(day), expected);
        assert_eq!(s.rows.len(), 1);
    }
    fs::remove_dir_all(dir).unwrap();
}
