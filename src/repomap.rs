//! Source-to-repo map: which git repo owns an error.
//!
//! Signals, strongest first: the logger name parsed from the entry signature, the plugin name,
//! then the source collector. The message text is never searched: gateway lines mention
//! `errfix/jobs/...` paths and profile names that say nothing about the owning repo.

use crate::model::ErrorEntry;

/// Owner of the Rust Hermes app and of every error nothing narrower claims.
pub const APP_REPO: &str = "Lobotomy-Labs/Hermes-Agent-Rs";
/// Private fix repo for the Python gateway tree (upstream checkout; its remote is not ours).
pub const GATEWAY_REPO: &str = "Lobotomy-Labs/guild-gateway-fixes";
const STACK_REPO: &str = "Lobotomy-Labs/lobotomy-stack";
const POWERKIT_REPO: &str = "Lobotomy-Labs/hermes-powerkit";

/// Python logger roots that live in the gateway checkout.
const GATEWAY_LOGGER_ROOTS: [&str; 9] = [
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

/// (needle, repo). A needle matches a hyphen-delimited run inside a normalized name, so
/// `lobby-multiplayer` must precede `lobby`; first match wins.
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

fn normalize(s: &str) -> String {
    s.trim().to_ascii_lowercase().replace(['_', ' '], "-")
}

/// True when `needle` is a whole hyphen-delimited run of `name`.
fn has_run(name: &str, needle: &str) -> bool {
    let padded = format!("-{name}-");
    padded.contains(&format!("-{needle}-"))
}

fn table_repo(name: &str) -> Option<String> {
    let name = normalize(name);
    NAME_TABLE
        .iter()
        .find(|(needle, _)| has_run(&name, needle))
        .map(|(_, repo)| format!("Lobotomy-Labs/{repo}"))
}

/// Logger parsed from `source:severity:logger: message`.
fn logger_of(entry: &ErrorEntry) -> &str {
    let mut parts = entry.signature.splitn(3, ':');
    let _source = parts.next();
    let _severity = parts.next();
    let rest = parts.next().unwrap_or("");
    // `plugin/hermes-crm: ...`, `gateway.run: ...`, `stack-sync check: ...`
    rest.split(": ").next().unwrap_or("").trim()
}

/// Plugin name from a `hermes_plugins.<category>__<name>` logger.
fn plugin_logger_name(logger: &str) -> Option<&str> {
    let tail = logger.strip_prefix("hermes_plugins.")?;
    Some(tail.rsplit("__").next().unwrap_or(tail))
}

/// The repo that owns `entry`. Always returns a repo; unclaimed errors go to [`APP_REPO`].
pub fn owning_repo(entry: &ErrorEntry) -> String {
    let logger = logger_of(entry);
    if let Some(name) = plugin_logger_name(logger) {
        if let Some(repo) = table_repo(name) {
            return repo;
        }
        return APP_REPO.to_string();
    }
    if let Some(name) = logger.strip_prefix("plugin/") {
        return table_repo(name).unwrap_or_else(|| APP_REPO.to_string());
    }
    match entry.source.as_str() {
        "stack-sync" => return STACK_REPO.to_string(),
        "doctor" => return POWERKIT_REPO.to_string(),
        "android" | "desktop-log" | "config" => return APP_REPO.to_string(),
        _ => {}
    }
    let root = logger.split('.').next().unwrap_or("");
    if GATEWAY_LOGGER_ROOTS.contains(&root) {
        return GATEWAY_REPO.to_string();
    }
    table_repo(logger).unwrap_or_else(|| APP_REPO.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(source: &str, signature: &str, title: &str) -> ErrorEntry {
        ErrorEntry {
            id: "e0".into(),
            source: source.into(),
            time: String::new(),
            severity: crate::model::Severity::Error,
            signature: signature.into(),
            title: title.into(),
            detail: String::new(),
            occurrences: 1,
            last_seen: String::new(),
            first_seen: String::new(),
            resolved: false,
            resolved_at: String::new(),
            resolution: String::new(),
            context: Vec::new(),
            fastpath: None,
            github_issue_url: None,
        }
    }

    fn repo(source: &str, signature: &str) -> String {
        owning_repo(&entry(source, signature, "t"))
    }

    #[test]
    fn gateway_loggers_go_to_the_gateway_fix_repo() {
        for l in [
            "gateway.run",
            "tui_gateway.ws",
            "tools.vision_tools",
            "agent.x",
            "gateway.platforms.api_server",
        ] {
            assert_eq!(
                repo("gateway-log", &format!("gateway-log:error:{l}: boom")),
                GATEWAY_REPO,
                "{l}"
            );
            assert_eq!(repo("journal", &format!("journal:warning:{l}: boom")), GATEWAY_REPO, "{l}");
        }
    }

    #[test]
    fn plugin_entries_map_by_plugin_name() {
        assert_eq!(repo("plugin", "plugin:error:plugin/errfix: x"), "Lobotomy-Labs/errfix-rs");
        assert_eq!(repo("plugin", "plugin:error:plugin/lobby: x"), "Lobotomy-Labs/lobby-hub-rs");
        assert_eq!(repo("plugin", "plugin:error:plugin/nedo: x"), "Lobotomy-Labs/nedo-strix-rs");
        assert_eq!(repo("plugin", "plugin:error:plugin/hermes-crm: x"), APP_REPO);
    }

    #[test]
    fn plugin_loggers_use_the_name_after_the_category() {
        assert_eq!(
            repo(
                "gateway-log",
                "gateway-log:warning:hermes_plugins.autonomous_ai_agents__lobby: x"
            ),
            "Lobotomy-Labs/lobby-hub-rs"
        );
        assert_eq!(
            repo(
                "gateway-log",
                "gateway-log:warning:hermes_plugins.autonomous_ai_agents__agent_checkpoint: x"
            ),
            APP_REPO
        );
    }

    #[test]
    fn collectors_with_their_own_owner() {
        assert_eq!(repo("stack-sync", "stack-sync:error:stack-sync check: x"), STACK_REPO);
        assert_eq!(repo("doctor", "doctor:error:hermes-powerkit doctor: x"), POWERKIT_REPO);
        assert_eq!(repo("android", "android:error:AndroidRuntime: x"), APP_REPO);
        assert_eq!(repo("config", "config:error:config: x"), APP_REPO);
        assert_eq!(repo("desktop-log", "desktop-log:error:hermes_desktop: x"), APP_REPO);
    }

    #[test]
    fn multiplayer_wins_over_lobby_and_needles_need_whole_runs() {
        assert_eq!(table_repo("lobby_multiplayer").unwrap(), "Lobotomy-Labs/lobby-multiplayer-rs");
        assert_eq!(table_repo("lobby-cli").unwrap(), "Lobotomy-Labs/lobby-hub-rs");
        assert_eq!(table_repo("nedoc"), None);
        assert_eq!(table_repo("unrelated"), None);
    }

    #[test]
    fn message_text_never_decides_the_repo() {
        let e = entry(
            "gateway-log",
            "gateway-log:warning:gateway.run: send_document fallback for /x/errfix/jobs/j-1/SPEC.md lobby",
            "errfix lobby host-exec",
        );
        assert_eq!(owning_repo(&e), GATEWAY_REPO);
    }

    #[test]
    fn unknown_logger_and_empty_signature_fall_back_to_the_app_repo() {
        assert_eq!(repo("gateway-log", "gateway-log:error:somethingelse: x"), APP_REPO);
        assert_eq!(repo("gateway-log", ""), APP_REPO);
        assert_eq!(repo("weird", "weird"), APP_REPO);
    }

    #[test]
    fn every_mapped_repo_is_a_valid_slug() {
        for (_, r) in NAME_TABLE {
            crate::github::validate_repo(&format!("Lobotomy-Labs/{r}")).unwrap();
        }
        for r in [APP_REPO, GATEWAY_REPO, STACK_REPO, POWERKIT_REPO] {
            crate::github::validate_repo(r).unwrap();
        }
    }
}
