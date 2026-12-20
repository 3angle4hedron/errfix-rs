//! Conformance: every vector in vectors/errfix-v1.jsonl must produce the recorded response through
//! the wire codec, both in-process (the Rust twin) and through the real Rattle binary when
//! `ERRFIX_RATTLE_CORE_BIN` names it (`rattle/check.sh` sets it). A vector both sides pass is the
//! only thing "agree" means.

use errfix::rattle_wire::{encode, handle};
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::Write;
use std::process::{Command, Stdio};

fn vectors() -> Vec<Value> {
    let text =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/vectors/errfix-v1.jsonl"))
            .unwrap();
    text.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn request(v: &Value) -> String {
    if let Some(raw) = v.get("raw") {
        return raw.as_str().unwrap().to_string();
    }
    encode(
        v["source"].as_str().unwrap(),
        v["severity"].as_str().unwrap(),
        v["logger"].as_str().unwrap(),
        v["message"].as_str().unwrap(),
    )
}

fn core_path() -> Option<String> {
    match std::env::var("ERRFIX_RATTLE_CORE_BIN") {
        Ok(path) => {
            assert!(
                std::path::Path::new(&path).is_file(),
                "ERRFIX_RATTLE_CORE_BIN {path} is not a file"
            );
            Some(path)
        }
        Err(_) => None,
    }
}

fn run_binary_bytes(binary: &str, req: &[u8]) -> String {
    let mut child =
        Command::new(binary).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(req).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "core exited {}", out.status);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.ends_with('\n'), "response must end in LF: {text:?}");
    text.trim_end_matches('\n').to_string()
}

fn run_binary(binary: &str, req: &str) -> String {
    run_binary_bytes(binary, req.as_bytes())
}

#[test]
fn vectors_pass_in_process() {
    let all = vectors();
    assert!(all.len() >= 100, "vector file shrank to {}", all.len());
    for v in &all {
        assert_eq!(handle(&request(v)), v["expect"].as_str().unwrap(), "{}", v["name"]);
    }
}

#[test]
fn vectors_pass_through_the_binary() {
    let Some(binary) = core_path() else {
        return;
    };
    for v in &vectors() {
        assert_eq!(
            run_binary(&binary, &request(v)),
            v["expect"].as_str().unwrap(),
            "{}",
            v["name"]
        );
    }
}

/// A vector set that never expects a refusal would pass a core that accepts everything.
#[test]
fn vectors_cover_every_outcome_and_refusal_code() {
    let all = vectors();
    let seen: BTreeSet<String> = all
        .iter()
        .map(|v| {
            let e = v["expect"].as_str().unwrap();
            if e.starts_with("OK ") {
                "OK".into()
            } else {
                e.to_string()
            }
        })
        .collect();
    for want in [
        "OK",
        "ERR bad_header",
        "ERR bad_src",
        "ERR bad_sev",
        "ERR bad_logger",
        "ERR bad_msg",
        "ERR bad_hex",
        "ERR bad_utf8",
        "ERR short_body",
        "ERR trailing_data",
    ] {
        assert!(seen.contains(want), "no vector expects {want}");
    }
    let repos: BTreeSet<String> = all
        .iter()
        .filter(|v| v["expect"].as_str().unwrap().starts_with("OK "))
        .map(|v| {
            let line = v["expect"].as_str().unwrap();
            let hexrepo = line.split(' ').nth(3).unwrap();
            ::errfix::rattle_wire::unhex(hexrepo).unwrap()
        })
        .collect();
    for want in [
        "Lobotomy-Labs/Hermes-Agent-Rs",
        "Lobotomy-Labs/guild-gateway-fixes",
        "Lobotomy-Labs/lobotomy-stack",
        "Lobotomy-Labs/hermes-powerkit",
    ] {
        assert!(repos.contains(want), "no vector maps to {want}");
    }
    assert!(repos.len() >= 30, "only {} distinct repos covered", repos.len());
}

/// A well-formed request must never answer like a malformed one, and vice versa.
#[test]
fn malformed_requests_fail_loud_and_never_ok() {
    let binary = core_path();
    let good = encode("gateway-log", "error", "gateway.run", "boom");
    let ok = handle(&good);
    assert!(ok.starts_with("OK "));
    let cases: &[(&str, String, &str)] = &[
        ("empty", String::new(), "ERR bad_header"),
        ("no-final-lf", good.trim_end().to_string(), "ERR bad_header"),
        ("wrong-version", good.replace("EF1", "EF2"), "ERR bad_header"),
        ("crlf", good.replace('\n', "\r\n"), "ERR bad_header"),
        ("bad-src", good.replace("SRC ", "XRC "), "ERR bad_src"),
        ("bad-sev", good.replace("SEV error", "SEV fatal"), "ERR bad_sev"),
        ("bad-logger", good.replace("LOGGER ", "LOG "), "ERR bad_logger"),
        ("bad-msg", good.replace("MSG ", "TXT "), "ERR bad_msg"),
        ("odd-hex", good.replace("676174", "67617"), "ERR bad_hex"),
        ("upper-hex", good.replace("6f", "6F"), "ERR bad_hex"),
        ("non-hex", good.replace("676174", "zz6174"), "ERR bad_hex"),
        ("bad-utf8", good.replace("626f6f6d", "ff"), "ERR bad_utf8"),
        ("short-body", "EF1 SIG\nSRC 61\n".to_string(), "ERR short_body"),
        ("trailing", format!("{good}00\n"), "ERR trailing_data"),
    ];
    for (name, req, want) in cases {
        let got = handle(req);
        assert_eq!(&got, want, "{name}");
        assert!(!got.starts_with("OK"), "{name} must never answer OK");
        if let Some(binary) = &binary {
            let got = run_binary(binary, req);
            assert_eq!(&got, want, "{name} via binary");
            assert!(!got.starts_with("OK"), "{name} must never answer OK via binary");
        }
    }
}

#[test]
fn oversized_input_is_refused_by_the_binary() {
    let Some(binary) = core_path() else {
        return;
    };
    let big = "0".repeat((1 << 20) + 16);
    assert_eq!(run_binary(&binary, &big), "ERR too_large");
}

#[test]
fn oversized_input_is_too_large_even_when_the_cut_splits_a_utf8_sequence() {
    let Some(binary) = core_path() else {
        return;
    };
    let mut data = b"EF1 SIG\n".to_vec();
    data.resize((1 << 20) - 1, b'a');
    data.extend_from_slice("€".as_bytes());
    assert!(data.len() > (1 << 20));
    assert_eq!(run_binary_bytes(&binary, &data), "ERR too_large");
}

#[test]
fn encode_parse_round_trip() {
    let text = encode("gateway-log", "warning", "gateway.run", "boom 42");
    let req = ::errfix::rattle_wire::parse(&text).unwrap();
    assert_eq!(req.source, "gateway-log");
    assert_eq!(req.severity, "warning");
    assert_eq!(req.logger, "gateway.run");
    assert_eq!(req.message, "boom 42");
}

/// Differential check of the Rattle build against the twin on pseudo-random requests. Only runs
/// when `ERRFIX_RATTLE_CORE_BIN` names that build; fixed vectors cannot cover the cross product of
/// names, ids, unicode and whitespace shapes.
#[test]
fn other_build_agrees_with_the_twin_on_random_requests() {
    let Some(binary) = core_path() else {
        return;
    };
    const SOURCES: &[&str] = &[
        "gateway-log",
        "journal",
        "desktop-log",
        "plugin",
        "config",
        "doctor",
        "stack-sync",
        "android",
        "",
        "weird",
    ];
    const SEVS: &[&str] = &["error", "warning"];
    const LOGGERS: &[&str] = &[
        "",
        "gateway.run",
        "gateway",
        "gatewayx",
        "tui_gateway.ws",
        "tools.vision_tools",
        "agent.x",
        "hermes_cli.main",
        "persistence.db",
        "cron.tick",
        "hermes_state.x",
        "run_agent.loop",
        "plugin/errfix",
        "plugin/lobby",
        "plugin/lobby-multiplayer",
        "plugin/nedo",
        "plugin/hermes-crm",
        "plugin/host-exec",
        "plugin/littlebit",
        "plugin/powerkit-android",
        "plugin/skill-router",
        "plugin/dag-run",
        "plugin/audit-agent",
        "plugin/hermes-tui",
        "plugin/Lobby_Underscore",
        "plugin/",
        "hermes_plugins.cat__errfix",
        "hermes_plugins.cat__sub__powerkit",
        "hermes_plugins.cat__unknown",
        "hermes_plugins.",
        "stack-sync check",
        "hermes-powerkit doctor",
        "errfix",
        "verified-core",
        "somethingelse",
        "gateway.run: extra",
        "a.b.c",
    ];
    const WORDS: &[&str] = &[
        "failed",
        "boom",
        "error",
        "retry",
        "42",
        "0",
        "12345",
        "007",
        "x12y345z",
        "550e8400-e29b-41d4-a716-446655440000",
        "550E8400-E29B-41D4-A716-446655440000",
        "(550e8400-e29b-41d4-a716-446655440000)",
        "local-9f8e7d6c5b4a",
        "local-9f8e7d",
        "local-9f8e-7d6c",
        "deadbe12",
        "deadbeefcafe",
        "1234567890",
        "DEADBE12",
        "a1b2c3d",
        "errfix",
        "lobby",
        "gateway",
        "hermes_plugins.cat__lobby",
        "a/b:c=d,e",
        "échec",
        "错误",
        "１２３",
        "-",
        "_",
        ":",
        "a\u{a0}b",
        "a\u{3000}b",
        "a\u{85}b",
        "x\ty",
        "line1\nline2",
        "note:",
    ];
    let mut state: u64 = 0x2545F4914F6CDD1D;
    let mut next = move || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (state >> 33) as usize
    };
    let mut covered: BTreeSet<String> = BTreeSet::new();
    for i in 0..1500 {
        let source = SOURCES[next() % SOURCES.len()];
        let sev = SEVS[next() % SEVS.len()];
        let logger = LOGGERS[next() % LOGGERS.len()];
        let n = next() % 7;
        let mut message = String::new();
        for j in 0..n {
            if j > 0 {
                message.push(if next() % 5 == 0 { '\t' } else { ' ' });
            }
            let w = WORDS[next() % WORDS.len()];
            message.push_str(w);
        }
        if i % 37 == 0 {
            message = "z".repeat(180 + next() % 40);
        }
        let req = encode(source, sev, logger, &message);
        let twin = handle(&req);
        if let Some(hex_repo) = twin.split(' ').nth(3) {
            covered.insert(::errfix::rattle_wire::unhex(hex_repo).unwrap());
        }
        let got = run_binary(&binary, &req);
        assert_eq!(
            got, twin,
            "case {i}: source={source:?} sev={sev:?} logger={logger:?} message={message:?}"
        );
    }
    assert!(covered.len() >= 15, "sweep only hit {} repos: {covered:?}", covered.len());
}
