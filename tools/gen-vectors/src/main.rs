//! Writes vectors/errfix-v1.jsonl. Every expectation comes from the pure-Rust twin
//! (`errfix::rattle_wire::handle`), the oracle the Rattle core must match.
//!
//! usage: gen-vectors <out.jsonl>

use errfix::rattle_wire::{encode, handle};
use serde_json::json;

const NAME_TABLE: [(&str, &str); 34] = [
    ("lobby-multiplayer", "lobby-multiplayer-rs"),
    ("lobby-hub", "lobby-hub-rs"),
    ("lobby", "lobby-hub-rs"),
    ("errfix", "errfix-rs"),
    ("host-exec", "host-exec-rs"),
    ("community-build", "community-build-rs"),
    ("hermes-parity", "hermes-parity-rs"),
    ("hermes-port", "hermes-port-rs"),
    ("hermes-backup", "hermes-backup-rs"),
    ("littlebit", "littlebit-hermes-rs"),
    ("powerkit-android", "powerkit-android"),
    ("powerkit", "hermes-powerkit"),
    ("stack-sync", "lobotomy-stack"),
    ("imgrid", "imgrid-rs"),
    ("token-spend", "token-spend-rs"),
    ("jarvis", "jarvis-vr-rs"),
    ("context-meter", "context-meter-rs"),
    ("gateway-trust", "gateway-trust-rs"),
    ("skill-review", "skill-review-rs"),
    ("skill-router", "skill-router-rs"),
    ("lane-router", "lane-router-rs"),
    ("dag-run", "dag-run-rs"),
    ("license-guard", "license-guard-rs"),
    ("secure-tree", "secure-tree-rs"),
    ("platform-dev", "platform-dev-rs"),
    ("verified-core", "verified-core-rs"),
    ("nedo", "nedo-strix-rs"),
    ("artbridge", "artbridge-rs"),
    ("free-council", "free-council-rs"),
    ("demiurge", "demiurge-rs"),
    ("researcher-loop", "researcher-loop-rs"),
    ("bot-avatars", "bot-avatars-rs"),
    ("audit-agent", "audit-agent-rs"),
    ("hermes-tui", "hermes-tui-rs"),
];

const GATEWAY_ROOTS: [&str; 9] = [
    "gateway",
    "tui_gateway",
    "tools",
    "agent",
    "hermes_cli",
    "persistence",
    "cron",
    "hermes_state",
    "run_agent",
];

fn main() {
    let out = std::env::args().nth(1).expect("usage: gen-vectors <out.jsonl>");
    let mut lines: Vec<String> = Vec::new();

    let mut add = |name: &str, source: &str, sev: &str, logger: &str, message: &str| -> String {
        let req = encode(source, sev, logger, message);
        let expect = handle(&req);
        lines.push(
            json!({
                "name": name,
                "source": source,
                "severity": sev,
                "logger": logger,
                "message": message,
                "expect": expect,
            })
            .to_string(),
        );
        expect
    };

    // --- repo map: every name-table entry through plugin/<name> and hermes_plugins.__
    for (needle, repo) in NAME_TABLE {
        let expect = add(
            &format!("plugin-name-{needle}"),
            "plugin",
            "error",
            &format!("plugin/{needle}"),
            &format!("plugin {needle} failed"),
        );
        assert!(
            expect.ends_with(&hex(&format!("Lobotomy-Labs/{repo}"))),
            "plugin {needle} -> {repo}: {expect}"
        );
        let expect = add(
            &format!("plugin-logger-{needle}"),
            "gateway-log",
            "warning",
            &format!("hermes_plugins.autonomous_ai_agents__{needle}"),
            "logger failure",
        );
        assert!(
            expect.ends_with(&hex(&format!("Lobotomy-Labs/{repo}"))),
            "logger {needle} -> {repo}: {expect}"
        );
    }

    // --- repo map: gateway logger roots
    for root in GATEWAY_ROOTS {
        add(
            &format!("gateway-root-{root}"),
            "gateway-log",
            "error",
            &format!("{root}.run"),
            "connection reset",
        );
        add(
            &format!("gateway-root-journal-{root}"),
            "journal",
            "warning",
            &format!("{root}.machine"),
            "slow replay",
        );
    }

    // --- repo map: source collectors
    add("source-stack-sync", "stack-sync", "error", "drift.run", "drift found");
    add("source-stack-sync-table-logger", "stack-sync", "error", "stack-sync check", "drift found");
    add("source-doctor", "doctor", "error", "probe.run", "probe failed");
    add("source-doctor-table-logger", "doctor", "error", "hermes-powerkit doctor", "probe failed");
    add("source-android", "android", "error", "AndroidRuntime", "FATAL EXCEPTION");
    add("source-config", "config", "error", "config", "bad yaml");
    add("source-desktop-log", "desktop-log", "error", "hermes_desktop", "window gone");
    add("source-journal-unknown-logger", "journal", "warning", "systemd", "unit degraded");
    add("source-gateway-log-unknown-logger", "gateway-log", "error", "somethingelse", "x");
    add("source-plugin-empty-name", "plugin", "error", "plugin/", "x");
    add("source-plugin-unknown", "plugin", "error", "plugin/hermes-crm", "x");
    add("source-plugin-uppercase", "plugin", "error", "plugin/ERRFIX", "x");
    add("source-plugin-underscore", "plugin", "error", "plugin/Lobby_Multiplayer", "x");

    // --- repo map: logger prefix variants and boundary cases
    add("logger-plugin-prefix", "plugin", "error", "plugin/errfix", "x");
    add("logger-plugin-space", "plugin", "error", "plugin/lobby-hub", "x");
    add("logger-hermes-plugin-unknown", "gateway-log", "warning", "hermes_plugins.cat__agent_checkpoint", "x");
    add("logger-hermes-plugin-multi", "gateway-log", "warning", "hermes_plugins.cat__sub__errfix", "x");
    add("logger-hermes-plugin-nocat", "gateway-log", "warning", "hermes_plugins.errfix", "x");
    add("logger-hermes-plugin-prefix-only", "gateway-log", "warning", "hermes_plugins.", "x");
    add("logger-gateway-root-no-dot", "gateway-log", "error", "gateway", "x");
    add("logger-gateway-root-partial", "gateway-log", "error", "gatewayx", "x");
    add("logger-gateway-sub", "gateway-log", "error", "gateway.platforms.api_server", "x");
    add("logger-tui-gateway", "gateway-log", "error", "tui_gateway.ws", "x");
    add("logger-nedo-boundary", "plugin", "error", "plugin/nedoc", "x");
    add("logger-nedo", "plugin", "error", "plugin/nedo", "x");
    add("logger-lobby-cli", "plugin", "error", "plugin/lobby-cli", "x");
    add("logger-unrelated", "plugin", "error", "plugin/unrelated", "x");
    add("logger-root-table-fallback", "gateway-log", "error", "errfix.run", "x");
    add("logger-with-space-colon", "gateway-log", "error", "gateway.run: extra", "x");
    add("logger-message-never-decides", "gateway-log", "warning", "gateway.run", "errfix lobby host-exec");
    add("logger-empty", "gateway-log", "error", "", "boom");
    add("logger-empty-other-source", "weird", "error", "", "boom");
    add("source-empty", "", "error", "gateway.run", "boom");
    add("logger-stack-sync-in-gateway", "gateway-log", "error", "stack-sync check", "x");

    // --- repo map: winning precedence
    add("precedence-plugin-over-source", "doctor", "error", "plugin/errfix", "x");
    add("precedence-hermes-plugin-over-source", "stack-sync", "error", "hermes_plugins.cat__lobby", "x");
    add("precedence-source-over-gateway-root", "config", "error", "gateway.run", "x");
    add("precedence-source-over-table", "desktop-log", "error", "errfix", "x");
    add("precedence-gateway-root-over-table", "gateway-log", "error", "gateway.errfix", "x");

    // --- normalize_token: uuids
    add("uuid-basic", "gateway-log", "error", "gateway.run", "session 550e8400-e29b-41d4-a716-446655440000 failed");
    add("uuid-upper", "gateway-log", "error", "gateway.run", "id 550E8400-E29B-41D4-A716-446655440000 failed");
    add("uuid-quoted", "gateway-log", "error", "gateway.run", "id (550e8400-e29b-41d4-a716-446655440000) failed");
    add("uuid-short", "gateway-log", "error", "gateway.run", "id 550e8400-e29b-41d4-a716-44665544000 failed");
    add("uuid-wrong-parts", "gateway-log", "error", "gateway.run", "id 550e8400-e29b-41d4-a716-4466554400-0 failed");
    add("uuid-non-hex", "gateway-log", "error", "gateway.run", "id 550e8400-e29b-41d4-a716-44665544zzzz failed");
    add("uuid-only-dashes", "gateway-log", "error", "gateway.run", "------------------------------------");

    // --- normalize_token: local ids
    add("local-id-lower", "gateway-log", "error", "gateway.run", "job local-9f8e7d6c5b4a started");
    add("local-id-short", "gateway-log", "error", "gateway.run", "job local-9f8e7d started");
    add("local-id-dashes", "gateway-log", "error", "gateway.run", "job local-9f8e-7d6c-5b4a started");
    add("local-id-bad", "gateway-log", "error", "gateway.run", "job local-9f8e7d6cXY started");
    add("local-id-boundary-8", "gateway-log", "error", "gateway.run", "job local-9f8e7d6c started");
    add("local-id-boundary-7", "gateway-log", "error", "gateway.run", "job local-9f8e7d6 started");
    add("local-prefix-only", "gateway-log", "error", "gateway.run", "local-");

    // --- normalize_token: hex
    add("hex-mixed-8", "gateway-log", "error", "gateway.run", "token deadbe12 rejected");
    add("hex-mixed-7", "gateway-log", "error", "gateway.run", "token deadbe1 rejected");
    add("hex-only-letters", "gateway-log", "error", "gateway.run", "token deadbeefcafe rejected");
    add("hex-only-digits", "gateway-log", "error", "gateway.run", "token 1234567890 rejected");
    add("hex-upper", "gateway-log", "error", "gateway.run", "token DEADBE12 rejected");
    add("hex-with-dashes", "gateway-log", "error", "gateway.run", "token dead-be12 rejected");
    add("hex-long", "gateway-log", "error", "gateway.run", "token 0a1b2c3d4e5f60718293 rejected");
    add("hex-short", "gateway-log", "error", "gateway.run", "token a1b2c3d rejected");

    // --- normalize_token: numbers and punctuation
    add("numbers-single", "gateway-log", "error", "gateway.run", "failed after 42 retries");
    add("numbers-runs", "gateway-log", "error", "gateway.run", "port 8080 pid 12345 exit 1");
    add("numbers-leading-zero", "gateway-log", "error", "gateway.run", "value 007 and 0");
    add("numbers-attached", "gateway-log", "error", "gateway.run", "x12y345z");
    add("numbers-only", "gateway-log", "error", "gateway.run", "12345678901234567890");
    add("punct-preserved", "gateway-log", "error", "gateway.run", "a/b:c=d,e;f(g)");
    add("underscore-token", "gateway-log", "error", "gateway.run", "module foo_bar_baz failed");
    add("unicode-word", "gateway-log", "error", "gateway.run", "échec de la café 42 fois");
    add("unicode-digits", "gateway-log", "error", "gateway.run", "count １２３ wrong");
    add("non-ascii-token", "gateway-log", "error", "gateway.run", "错误 42 échec");
    add("dash-word", "gateway-log", "error", "gateway.run", "hyphen-word-here");

    // --- normalize_message: whitespace
    add("ws-multiple-spaces", "gateway-log", "error", "gateway.run", "a    b\t\tc");
    add("ws-newlines", "gateway-log", "error", "gateway.run", "line one\nline two\r\nline three");
    add("ws-leading-trailing", "gateway-log", "error", "gateway.run", "   padded message   ");
    add("ws-only", "gateway-log", "error", "gateway.run", "   \t\n  ");
    add("ws-empty", "gateway-log", "error", "gateway.run", "");
    add("ws-nbsp", "gateway-log", "error", "gateway.run", "a\u{a0}b c");
    add("ws-ideographic", "gateway-log", "error", "gateway.run", "a\u{3000}b c");
    add("ws-unicode-space", "gateway-log", "error", "gateway.run", "a\u{2028}b\u{2029}c");
    add("ws-nel", "gateway-log", "error", "gateway.run", "a\u{85}b");

    // --- truncation
    let m199 = "a".repeat(199);
    let m200 = "a".repeat(200);
    let m201 = "a".repeat(201);
    add("trunc-199", "gateway-log", "error", "gateway.run", &m199);
    add("trunc-200", "gateway-log", "error", "gateway.run", &m200);
    add("trunc-201", "gateway-log", "error", "gateway.run", &m201);
    add("trunc-logger-long", "gateway-log", "error", "gateway.run", &format!("prefix {m200}"));
    add(
        "trunc-multibyte",
        "gateway-log",
        "error",
        "gateway.run",
        &format!("{}é", "a".repeat(198)),
    );
    add(
        "trunc-multibyte-exact",
        "gateway-log",
        "error",
        "gateway.run",
        &format!("{}b", "é".repeat(199)),
    );

    // --- severity and signature shape
    add("severity-error", "gateway-log", "error", "gateway.run", "boom");
    add("severity-warning", "gateway-log", "warning", "gateway.run", "boom");
    add("logger-special-chars", "gateway-log", "error", "a:b:c d", "boom");
    add("source-with-colon", "src:col", "error", "gateway.run", "boom");
    add("source-uppercase", "Gateway-Log", "error", "gateway.run", "boom");
    add("message-colon-space", "gateway-log", "error", "gateway.run", "part: second: third");

    // --- malformed requests (wire refusals)
    let mut add_raw = |name: &str, raw: &str, expect: &str| {
        assert_eq!(handle(raw), expect, "{name}");
        lines.push(json!({"name": name, "raw": raw, "expect": expect}).to_string());
    };
    let good = encode("gateway-log", "error", "gateway.run", "boom");
    add_raw("raw-empty", "", "ERR bad_header");
    add_raw("raw-no-final-lf", good.trim_end(), "ERR bad_header");
    add_raw("raw-wrong-version", &good.replace("EF1", "EF2"), "ERR bad_header");
    add_raw("raw-crlf", &good.replace('\n', "\r\n"), "ERR bad_header");
    add_raw("raw-bad-src-prefix", &good.replace("SRC ", "XRC "), "ERR bad_src");
    add_raw("raw-bad-sev-fatal", &good.replace("SEV error", "SEV fatal"), "ERR bad_sev");
    add_raw("raw-bad-sev-empty", &good.replace("SEV error", "SEV "), "ERR bad_sev");
    add_raw("raw-bad-sev-case", &good.replace("SEV error", "SEV ERROR"), "ERR bad_sev");
    add_raw("raw-bad-sev-prefix", &good.replace("SEV ", "SEVX "), "ERR bad_sev");
    add_raw("raw-bad-logger-prefix", &good.replace("LOGGER ", "LOG "), "ERR bad_logger");
    add_raw("raw-bad-msg-prefix", &good.replace("MSG ", "TXT "), "ERR bad_msg");
    add_raw("raw-odd-hex", &good.replace("676174", "67617"), "ERR bad_hex");
    add_raw("raw-upper-hex", &good.replace("6f", "6F"), "ERR bad_hex");
    add_raw("raw-non-hex", &good.replace("676174", "zz6174"), "ERR bad_hex");
    add_raw("raw-src-bad-utf8", &good.replace("676174657761792d6c6f67", "ff"), "ERR bad_utf8");
    add_raw("raw-logger-bad-utf8", &good.replace("676174657761792e72756e", "fe"), "ERR bad_utf8");
    add_raw("raw-msg-bad-utf8", &good.replace("626f6f6d", "ff"), "ERR bad_utf8");
    add_raw("raw-short-body-2", "EF1 SIG\nSRC 61\n", "ERR short_body");
    add_raw("raw-short-body-3", "EF1 SIG\nSRC 61\nSEV error\n", "ERR short_body");
    add_raw("raw-short-body-4", "EF1 SIG\nSRC 61\nSEV error\nLOGGER \n", "ERR short_body");
    add_raw("raw-trailing-line", &format!("{good}00\n"), "ERR trailing_data");
    add_raw("raw-trailing-blank", &format!("{good}\n"), "ERR trailing_data");

    std::fs::write(&out, lines.join("\n") + "\n").unwrap();
    eprintln!("wrote {} vectors to {out}", lines.len());
}

fn hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}
