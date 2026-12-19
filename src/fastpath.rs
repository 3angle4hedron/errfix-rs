//! Known-error fast paths: exact remedies applied in Rust, verified, and recorded.
//!
//! Automatic paths edit `~/.hermes/config.yaml` (always after a timestamped backup under
//! `~/.local/share/errfix/backups/`) and verify the change by re-reading the file. Manual paths
//! return the exact operator remedy and are recorded as `needs-human`; the agent path is never
//! spawned for a known error.

use crate::model::ErrorEntry;
use crate::paths::Roots;
use crate::scan::now_compact;
use crate::store::write_atomic;
use serde::Serialize;
use std::fs;
use std::path::Path;

/// Fast-path kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Dashboard bind refused because `webapp.public_url` is set without auth.
    DashboardBindRefusal,
    /// Unknown / unrecognized config key.
    UnknownConfigKey,
    /// Gateway port already in use.
    GatewayPortInUse,
    /// Plugin failed to import (missing module / import error).
    PluginImportError,
    /// Provider auth failure / missing token / 401.
    MissingToken,
    /// state.db replaced underneath the gateway.
    StateDbReplaced,
    /// Live voice ChatGPT sign-in unavailable.
    LiveVoiceAuth,
    /// Profile workers did not stop.
    ProfileWorkers,
    /// Plugin manifest has an unknown field the loader ignores.
    PluginManifestField,
    /// Graceful restart waiting on live background work (status warning, not a failure).
    RestartWaiting,
}

/// A detected known error with its remedy.
#[derive(Clone, Debug)]
pub struct FastPath {
    /// Stable fast-path id.
    pub id: &'static str,
    /// Human name.
    pub name: &'static str,
    /// Whether `apply` performs the edit itself.
    pub automatic: bool,
    /// Exact remedy text (what apply does or what the operator must run).
    pub remedy: String,
    /// Kind.
    pub kind: Kind,
}

/// Result of applying (or planning) a fast path.
#[derive(Clone, Debug, Serialize)]
pub struct ApplyOutcome {
    /// `fixed`, `needs-human` or `failed`.
    pub status: String,
    /// Why / what happened.
    pub reason: String,
    /// Files changed.
    pub files: Vec<String>,
    /// Verification result when an edit was made.
    pub verified: Option<bool>,
}

/// Catalog of every known fast path, for `errfix fastpaths` and docs.
pub const CATALOG: &[(&str, &str, &str, &str)] = &[
    (
        "dashboard-bind-refusal",
        "Dashboard bind refused: webapp.public_url set without auth",
        "auto",
        "Comment out webapp.public_url in ~/.hermes/config.yaml (backup kept) so the dashboard serves local-only.",
    ),
    (
        "unknown-config-key",
        "Unknown config key",
        "auto",
        "Comment out the offending key definition in ~/.hermes/config.yaml (backup kept).",
    ),
    (
        "plugin-import-error",
        "Plugin import error",
        "auto",
        "Remove the broken plugin from plugins.enabled in ~/.hermes/config.yaml (backup kept) so Hermes loads; install the missing module before re-enabling.",
    ),
    (
        "gateway-port-in-use",
        "Gateway port already in use",
        "manual",
        "Find the holder (`ss -ltnp | grep :<port>`), stop it or change the port in config.yaml, then `hermes gateway restart`.",
    ),
    (
        "missing-token",
        "Provider auth failure / missing token (401)",
        "manual",
        "Set the provider key in ~/.hermes/.env (or run `hermes model` / `hermes login <provider>`), then verify with `hermes doctor`; never paste keys into logs.",
    ),
    (
        "state-db-replaced",
        "state.db replaced underneath the gateway",
        "manual",
        "Stop the gateway, move the stray replacement aside, restore ~/.hermes/state.db from backup, then `hermes gateway restart`.",
    ),
    (
        "live-voice-auth",
        "Live voice ChatGPT sign-in unavailable",
        "manual",
        "Re-sign-in for ChatGPT live voice, or disable speech.voice.live in config.yaml; the warning repeats every few seconds until one of those is done.",
    ),
    (
        "profile-workers-retained",
        "Profile workers did not stop; ownership retained",
        "manual",
        "Restart the gateway (`hermes gateway restart`) and check the profile's stuck workers before serving it again.",
    ),
    (
        "plugin-manifest-field",
        "Plugin manifest has an unknown field the loader ignores",
        "auto",
        "Comment out the unknown field block in the plugin's plugin.yaml (backup kept); the loader already ignores it and dashboard/manifest.json still carries it.",
    ),
    (
        "restart-waiting",
        "Graceful restart still waiting on live work (gateway keeps serving)",
        "manual",
        "Nothing is failing: the restart waits for the named background process or delegation, and the gateway serves meanwhile. Let it finish, stop that work (`/stop` in that session), or force a restart with `hermes gateway stop && hermes gateway start` (SIGTERM stops live work at once).",
    ),
];

fn machine_fix(reason: String, files: Vec<String>, verified: Option<bool>) -> ApplyOutcome {
    ApplyOutcome { status: "fixed".to_string(), reason, files, verified }
}

fn manual(name: &str, remedy: &str) -> ApplyOutcome {
    ApplyOutcome {
        status: "needs-human".to_string(),
        reason: format!("{name}: {remedy}"),
        files: Vec::new(),
        verified: None,
    }
}

fn failed(reason: String) -> ApplyOutcome {
    ApplyOutcome { status: "failed".to_string(), reason, files: Vec::new(), verified: None }
}

fn lower(entry: &ErrorEntry) -> String {
    format!("{} {}", entry.title, entry.detail).to_lowercase()
}

/// Extract the first quoted token (`'x'`, `"x"`, `` `x` ``) that looks like a key or module.
fn extract_quoted(text: &str) -> Option<String> {
    for open in ['\'', '"', '`'] {
        if let Some(start) = text.find(open) {
            if let Some(rel) = text[start + 1..].find(open) {
                let inner = &text[start + 1..start + 1 + rel];
                if !inner.is_empty() && inner.len() <= 120 && !inner.contains(' ') {
                    return Some(inner.to_string());
                }
            }
        }
    }
    None
}

fn extract_config_key(text: &str) -> Option<String> {
    // Prefer a quoted token that appears after the word "key".
    let lower = text.to_lowercase();
    if let Some(pos) = lower.find("key") {
        if let Some(q) = extract_quoted(&text[pos..]) {
            return Some(q);
        }
    }
    if let Some(q) = extract_quoted(text) {
        return Some(q);
    }
    // Bare: `unknown key foo.bar` / `unknown key: foo`
    let words: Vec<&str> = text.split_whitespace().collect();
    for (i, w) in words.iter().enumerate() {
        let lower_w = w.to_lowercase();
        let lw = lower_w
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-' && c != '.');
        if lw == "key" || lw == "key:" {
            if let Some(next) = words.get(i + 1) {
                let tok = next.trim_matches(|c: char| {
                    !c.is_ascii_alphanumeric() && c != '_' && c != '-' && c != '.' && c != ':'
                });
                if !tok.is_empty() && tok.len() <= 80 {
                    return Some(tok.to_string());
                }
            }
        }
    }
    None
}

fn extract_plugin(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    for prefix in ["plugin/", "plugins/", "plugin '", "plugin \"", "plugin `", "plugin "] {
        if let Some(pos) = lower.find(prefix) {
            let rest = &text[pos + prefix.len()..];
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || *c == '.')
                .collect();
            let name = name.trim_end_matches('.').to_string();
            if !name.is_empty() && name.len() <= 80 {
                return Some(name);
            }
        }
    }
    None
}

fn extract_module(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    if let Some(pos) = lower.find("no module named") {
        return extract_quoted(&text[pos..]);
    }
    if let Some(pos) = lower.find("modulenotfounderror") {
        return extract_quoted(&text[pos..]);
    }
    None
}

fn extract_port(text: &str) -> String {
    let lower = text.to_lowercase();
    if let Some(pos) = lower.find("port") {
        let digits: String = text[pos..]
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if digits.len() >= 3 && digits.len() <= 5 {
            return digits;
        }
    }
    if let Some(pos) = text.find("127.0.0.1:") {
        let digits: String = text[pos + 10..].chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 3 && digits.len() <= 5 {
            return digits;
        }
    }
    "<port>".to_string()
}

fn extract_provider(text: &str) -> String {
    let lower = text.to_lowercase();
    for needle in ["provider=", "provider:", "provider "] {
        if let Some(pos) = lower.find(needle) {
            let rest = text[pos + needle.len()..].trim_start();
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || *c == '.')
                .collect();
            if !name.is_empty() && name.len() <= 40 {
                return name;
            }
        }
    }
    "the provider".to_string()
}

fn extract_manifest_issue(text: &str) -> Option<(String, Vec<String>)> {
    let lower = text.to_lowercase();
    let pos = lower.find("unknown manifest field")?;
    let before = &text[..pos];
    let lower_before = before.to_lowercase();
    let ppos = lower_before.rfind("plugin ")?;
    let plugin = before[ppos + 7..]
        .trim()
        .split(':')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .to_string();
    if plugin.is_empty() || plugin.len() > 80 {
        return None;
    }
    let after = &text[pos..];
    let rest = after.split_once("ignored:").map(|(_, r)| r).unwrap_or("");
    let fields_part = rest.split(" (").next().unwrap_or(rest);
    let fields: Vec<String> = fields_part
        .split(',')
        .map(|f| {
            f.trim()
                .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
                .to_string()
        })
        .filter(|f| !f.is_empty() && f.len() <= 40)
        .collect();
    if fields.is_empty() {
        None
    } else {
        Some((plugin, fields))
    }
}

/// Detect a known error and build its remedy.
pub fn detect(entry: &ErrorEntry) -> Option<FastPath> {
    let l = lower(entry);
    // 1. Dashboard bind refusal (must precede the generic auth check: its text mentions auth).
    if l.contains("refusing to bind dashboard")
        || (l.contains("webapp.public_url") && l.contains("auth"))
    {
        return Some(FastPath {
            id: "dashboard-bind-refusal",
            name: "Dashboard bind refused: webapp.public_url set without auth",
            automatic: true,
            remedy: "Comment out webapp.public_url in ~/.hermes/config.yaml (backup kept), then `hermes gateway restart`.".to_string(),
            kind: Kind::DashboardBindRefusal,
        });
    }
    if l.contains("state.db was replaced") || l.contains("storereplaced") {
        return Some(FastPath {
            id: "state-db-replaced",
            name: "state.db replaced underneath the gateway",
            automatic: false,
            remedy: "Stop the gateway (`hermes gateway stop`), move the stray replacement to attic/, restore ~/.hermes/state.db from backup, then `hermes gateway restart`.".to_string(),
            kind: Kind::StateDbReplaced,
        });
    }
    if l.contains("gpt-live: the chatgpt sign-in is unavailable") {
        return Some(FastPath {
            id: "live-voice-auth",
            name: "Live voice ChatGPT sign-in unavailable",
            automatic: false,
            remedy: "Re-sign-in for ChatGPT live voice, or disable speech.voice.live in ~/.hermes/config.yaml, then restart the gateway.".to_string(),
            kind: Kind::LiveVoiceAuth,
        });
    }
    if l.contains("restart still waiting after") {
        return Some(FastPath {
            id: "restart-waiting",
            name: "Graceful restart still waiting on live work (gateway keeps serving)",
            automatic: false,
            remedy: "Nothing is failing: the restart waits for the named background process or delegation, and the gateway serves meanwhile. Let it finish, stop that work (`/stop` in that session), or force a restart with `hermes gateway stop && hermes gateway start` (SIGTERM stops live work at once).".to_string(),
            kind: Kind::RestartWaiting,
        });
    }
    if l.contains("workers did not stop") || l.contains("ownership retained") {
        return Some(FastPath {
            id: "profile-workers-retained",
            name: "Profile workers did not stop; ownership retained",
            automatic: false,
            remedy: "Restart the gateway (`hermes gateway restart`) and check the profile's stuck workers before serving it again.".to_string(),
            kind: Kind::ProfileWorkers,
        });
    }
    if l.contains("address already in use")
        || l.contains("eaddrinuse")
        || l.contains("port is already in use")
    {
        let port = extract_port(&format!("{} {}", entry.title, entry.detail));
        return Some(FastPath {
            id: "gateway-port-in-use",
            name: "Gateway port already in use",
            automatic: false,
            remedy: format!(
                "Find the holder: `ss -ltnp | grep :{port}`, stop it or change the port in ~/.hermes/config.yaml, then `hermes gateway restart`."
            ),
            kind: Kind::GatewayPortInUse,
        });
    }
    if l.contains("modulenotfounderror")
        || l.contains("importerror")
        || l.contains("no module named")
    {
        let plugin = extract_plugin(&entry.detail).or_else(|| extract_plugin(&entry.title));
        let module = extract_module(&format!("{} {}", entry.title, entry.detail));
        let what = module.clone().unwrap_or_else(|| "a Python module".to_string());
        let automatic = plugin.is_some();
        let remedy = match (&plugin, &module) {
            (Some(p), Some(m)) => format!(
                "Remove plugin '{p}' from plugins.enabled in ~/.hermes/config.yaml (backup kept) so Hermes loads; install the missing module '{m}' (or fix the plugin import) then re-enable it."
            ),
            (Some(p), None) => format!(
                "Remove plugin '{p}' from plugins.enabled in ~/.hermes/config.yaml (backup kept) so Hermes loads; fix the plugin import, then re-enable it."
            ),
            _ => format!("Install the missing module '{what}' or fix the plugin import, then reload the gateway."),
        };
        return Some(FastPath {
            id: "plugin-import-error",
            name: "Plugin import error",
            automatic,
            remedy,
            kind: Kind::PluginImportError,
        });
    }
    if l.contains("unknown config key")
        || l.contains("unrecognized config key")
        || l.contains("unrecognised config key")
        || l.contains("invalid config key")
        || (l.contains("config.yaml") && l.contains("unknown key"))
    {
        let key = extract_config_key(&format!("{} {}", entry.title, entry.detail));
        let automatic = key.is_some();
        let remedy = match &key {
            Some(k) => format!(
                "Comment out the '{k}' key in ~/.hermes/config.yaml (backup kept) so the config loads cleanly."
            ),
            None => "Remove the unknown key from ~/.hermes/config.yaml, then run `hermes doctor`.".to_string(),
        };
        return Some(FastPath {
            id: "unknown-config-key",
            name: "Unknown config key",
            automatic,
            remedy,
            kind: Kind::UnknownConfigKey,
        });
    }
    if l.contains("unknown manifest field") {
        if let Some((plugin, fields)) =
            extract_manifest_issue(&entry.detail).or_else(|| extract_manifest_issue(&entry.title))
        {
            let list = fields.join(", ");
            return Some(FastPath {
                id: "plugin-manifest-field",
                name: "Plugin manifest has an unknown field the loader ignores",
                automatic: true,
                remedy: format!(
                    "Comment out the '{list}' block in ~/.hermes/plugins/{plugin}/plugin.yaml (backup kept); the loader already ignores it and dashboard/manifest.json still carries it."
                ),
                kind: Kind::PluginManifestField,
            });
        }
    }
    let auth = l.contains(" 401")
        || l.contains("401 ")
        || l.contains("unauthorized")
        || l.contains("authenticationerror")
        || l.contains("autherror")
        || l.contains("no api key")
        || l.contains("missing token")
        || l.contains("invalid api key")
        || l.contains("invalid_api_key")
        || l.contains("invalid x-api-key")
        || l.contains("api key not valid");
    if auth {
        let provider = extract_provider(&format!("{} {}", entry.title, entry.detail));
        return Some(FastPath {
            id: "missing-token",
            name: "Provider auth failure / missing token (401)",
            automatic: false,
            remedy: format!(
                "Set the key for {provider} in ~/.hermes/.env (or run `hermes model` / `hermes login <provider>`), verify with `hermes doctor`; never paste keys into logs."
            ),
            kind: Kind::MissingToken,
        });
    }
    None
}

fn backup_config(roots: &Roots, path: &Path) -> Result<String, String> {
    let original = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let name = format!("config.yaml.bak-errfix-{}", now_compact());
    let dst = roots.backups_dir().join(name);
    write_atomic(&dst, &original, 0o600).map_err(|e| format!("backup {}: {e}", dst.display()))?;
    Ok(roots.tilde(&dst))
}

fn comment_lines(text: &str, mut predicate: impl FnMut(&str, &str) -> bool) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut section = String::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        let indent = &line[..line.len() - trimmed.len()];
        if !trimmed.is_empty()
            && !trimmed.starts_with('#')
            && indent.is_empty()
            && trimmed.ends_with(':')
        {
            section = trimmed.trim_end_matches(':').to_string();
        }
        if !trimmed.starts_with('#') && predicate(&section, line) {
            out.push(format!("{indent}# errfix: {trimmed}"));
        } else {
            out.push(line.to_string());
        }
    }
    let mut joined = out.join("\n");
    if text.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

fn apply_config_edit(
    roots: &Roots,
    edit: impl FnOnce(&str) -> String,
    verify: impl FnOnce(&str) -> bool,
    what: &str,
) -> ApplyOutcome {
    let path = roots.config_yaml();
    let original = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => return failed(format!("cannot read {}: {e}", path.display())),
    };
    let updated = edit(&original);
    if updated == original {
        return failed(format!("{what}: no matching line found in {}", path.display()));
    }
    let backup = match backup_config(roots, &path) {
        Ok(b) => b,
        Err(e) => return failed(e),
    };
    if let Err(e) = write_atomic(&path, updated.as_bytes(), 0o600) {
        return failed(format!("write {}: {e}", path.display()));
    }
    let reread = fs::read_to_string(&path).unwrap_or_default();
    let verified = verify(&reread);
    let files = vec![roots.tilde(&path), backup];
    if verified {
        machine_fix(format!("{what}: edited {} (verified)", roots.tilde(&path)), files, Some(true))
    } else {
        ApplyOutcome {
            status: "failed".to_string(),
            reason: format!("{what}: edit applied but verification failed"),
            files,
            verified: Some(false),
        }
    }
}

fn has_active_key(text: &str, section_wanted: &str, key: &str) -> bool {
    let mut section = String::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        let indent = &line[..line.len() - trimmed.len()];
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if indent.is_empty() && trimmed.ends_with(':') {
            section = trimmed.trim_end_matches(':').to_string();
            continue;
        }
        let k = trimmed.split(':').next().unwrap_or("").trim();
        if k == format!("{section_wanted}.{key}") || (section == section_wanted && k == key) {
            return true;
        }
    }
    false
}

fn apply_dashboard(roots: &Roots) -> ApplyOutcome {
    apply_config_edit(
        roots,
        |text| {
            comment_lines(text, |section, line| {
                let t = line.trim_start();
                (section == "webapp" && t.starts_with("public_url:"))
                    || t.starts_with("webapp.public_url:")
            })
        },
        |text| !has_active_key(text, "webapp", "public_url"),
        "dashboard-bind-refusal",
    )
}

fn apply_unknown_key(roots: &Roots, key: &str) -> ApplyOutcome {
    let last = key.rsplit('.').next().unwrap_or(key);
    let dotted = key.contains('.');
    // Only top-level keys are safe to comment when the key is not dotted.
    let prefix = format!("{last}:");
    apply_config_edit(
        roots,
        |text| {
            comment_lines(text, |_section, line| {
                let trimmed = line.trim_start();
                let indent = &line[..line.len() - trimmed.len()];
                if trimmed.starts_with('#') {
                    return false;
                }
                if dotted {
                    trimmed.starts_with(&prefix)
                } else {
                    indent.is_empty() && (trimmed.starts_with(&prefix) || trimmed == last)
                }
            })
        },
        |text| {
            let mut found = false;
            for line in text.lines() {
                let t = line.trim_start();
                let indent = &line[..line.len() - t.len()];
                if t.starts_with('#') {
                    continue;
                }
                if dotted {
                    if t.starts_with(&prefix) {
                        found = true;
                    }
                } else if indent.is_empty() && (t.starts_with(&prefix) || t == last) {
                    found = true;
                }
            }
            !found
        },
        &format!("unknown-config-key({key})"),
    )
}

fn apply_plugin_import(roots: &Roots, plugin: &str) -> ApplyOutcome {
    let mut removed = false;
    let outcome = apply_config_edit(
        roots,
        |text| {
            let mut out: Vec<String> = Vec::new();
            let mut section = String::new();
            let mut in_enabled = false;
            for line in text.lines() {
                let trimmed = line.trim_start();
                let indent = &line[..line.len() - trimmed.len()];
                if !trimmed.is_empty() && indent.is_empty() && trimmed.ends_with(':') {
                    section = trimmed.trim_end_matches(':').to_string();
                    in_enabled = false;
                } else if section == "plugins"
                    && trimmed.trim_end_matches(':') == "enabled"
                    && trimmed.ends_with(':')
                {
                    in_enabled = true;
                } else if section == "plugins" && indent.is_empty() {
                    in_enabled = false;
                }
                if in_enabled && trimmed.starts_with('-') {
                    let item = trimmed[1..].trim().to_string();
                    if item == plugin || item.starts_with(&format!("{plugin}/")) {
                        removed = true;
                        continue;
                    }
                }
                out.push(line.to_string());
            }
            let mut joined = out.join("\n");
            if text.ends_with('\n') {
                joined.push('\n');
            }
            joined
        },
        |text| {
            // Verify the plugin no longer appears in the plugins.enabled list.
            let mut section = String::new();
            let mut in_enabled = false;
            for line in text.lines() {
                let trimmed = line.trim_start();
                let indent = &line[..line.len() - trimmed.len()];
                if !trimmed.is_empty() && indent.is_empty() && trimmed.ends_with(':') {
                    section = trimmed.trim_end_matches(':').to_string();
                    in_enabled = false;
                } else if section == "plugins"
                    && trimmed.trim_end_matches(':') == "enabled"
                    && trimmed.ends_with(':')
                {
                    in_enabled = true;
                } else if section == "plugins" && indent.is_empty() {
                    in_enabled = false;
                }
                if in_enabled && trimmed.starts_with('-') {
                    let item = trimmed[1..].trim();
                    if item == plugin || item.starts_with(&format!("{plugin}/")) {
                        return false;
                    }
                }
            }
            true
        },
        &format!("plugin-import-error({plugin})"),
    );
    if !removed && outcome.status == "failed" {
        return failed(format!(
            "plugin-import-error: plugin '{plugin}' not found in plugins.enabled; fix the import or run `hermes plugins disable {plugin}`"
        ));
    }
    outcome
}

fn comment_yaml_block(text: &str, field: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut in_block = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        let indented = line.len() != trimmed.len();
        if !in_block {
            if !indented && trimmed.starts_with(&format!("{field}:")) {
                out.push(format!("# errfix: {line}"));
                in_block = true;
            } else {
                out.push(line.to_string());
            }
        } else if trimmed.is_empty() || indented {
            out.push(format!("# errfix: {line}"));
        } else {
            in_block = false;
            if trimmed.starts_with(&format!("{field}:")) {
                out.push(format!("# errfix: {line}"));
                in_block = true;
            } else {
                out.push(line.to_string());
            }
        }
    }
    let mut joined = out.join("\n");
    if text.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

fn has_yaml_field(text: &str, field: &str) -> bool {
    text.lines().any(|line| {
        let trimmed = line.trim_start();
        !trimmed.starts_with('#')
            && line.len() == trimmed.len()
            && trimmed.starts_with(&format!("{field}:"))
    })
}

fn apply_plugin_manifest(roots: &Roots, plugin: &str, fields: &[String]) -> ApplyOutcome {
    let dir = roots.hermes_dir().join("plugins").join(plugin);
    let yaml_path = dir.join("plugin.yaml");
    let manifest_path = dir.join("dashboard").join("manifest.json");
    let Ok(original) = fs::read_to_string(&yaml_path) else {
        return failed(format!("plugin-manifest-field: cannot read {}", yaml_path.display()));
    };
    let manifest: serde_json::Value = fs::read_to_string(&manifest_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(serde_json::Value::Null);
    let safe = fields.iter().all(|f| manifest.get(f).is_some());
    if !safe {
        return manual(
            "Plugin manifest has an unknown field the loader ignores",
            &format!(
                "Field(s) {} of plugin '{plugin}' are not in dashboard/manifest.json; remove them from {} by hand after checking they are unused.",
                fields.join(", "),
                roots.tilde(&yaml_path)
            ),
        );
    }
    let mut updated = original.clone();
    for f in fields {
        updated = comment_yaml_block(&updated, f);
    }
    if updated == original {
        return failed(format!(
            "plugin-manifest-field: no matching field block in {}",
            yaml_path.display()
        ));
    }
    let backup_name = format!("plugin.yaml.bak-errfix-{plugin}-{}", now_compact());
    let backup_dst = roots.backups_dir().join(backup_name);
    if let Err(e) = write_atomic(&backup_dst, original.as_bytes(), 0o600) {
        return failed(format!("backup {}: {e}", backup_dst.display()));
    }
    if let Err(e) = write_atomic(&yaml_path, updated.as_bytes(), 0o644) {
        return failed(format!("write {}: {e}", yaml_path.display()));
    }
    let reread = fs::read_to_string(&yaml_path).unwrap_or_default();
    let verified = fields.iter().all(|f| !has_yaml_field(&reread, f));
    let files = vec![roots.tilde(&yaml_path), roots.tilde(&backup_dst)];
    if verified {
        machine_fix(
            format!(
                "plugin-manifest-field({plugin}): commented out {} in {} (verified)",
                fields.join(", "),
                roots.tilde(&yaml_path)
            ),
            files,
            Some(true),
        )
    } else {
        ApplyOutcome {
            status: "failed".to_string(),
            reason: format!(
                "plugin-manifest-field({plugin}): edit applied but verification failed"
            ),
            files,
            verified: Some(false),
        }
    }
}

/// Plan or apply the fast path for `entry`. `dry_run` never modifies anything.
pub fn apply(entry: &ErrorEntry, roots: &Roots, dry_run: bool) -> ApplyOutcome {
    let Some(fp) = detect(entry) else {
        return failed("no known fast path for this error".to_string());
    };
    if dry_run {
        if fp.automatic {
            return ApplyOutcome {
                status: "would-run".to_string(),
                reason: format!("fastpath {}: {}", fp.id, fp.remedy),
                files: vec![roots.tilde(&roots.config_yaml())],
                verified: None,
            };
        }
        return ApplyOutcome {
            status: "would-run".to_string(),
            reason: format!("fastpath {} (manual): {}", fp.id, fp.remedy),
            files: Vec::new(),
            verified: None,
        };
    }
    if !fp.automatic {
        return manual(fp.name, &fp.remedy);
    }
    let text = format!("{} {}", entry.title, entry.detail);
    match fp.kind {
        Kind::DashboardBindRefusal => apply_dashboard(roots),
        Kind::UnknownConfigKey => match extract_config_key(&text) {
            Some(k) => apply_unknown_key(roots, &k),
            None => manual(fp.name, &fp.remedy),
        },
        Kind::PluginImportError => {
            match extract_plugin(&entry.detail).or_else(|| extract_plugin(&entry.title)) {
                Some(p) => apply_plugin_import(roots, &p),
                None => manual(fp.name, &fp.remedy),
            }
        }
        Kind::PluginManifestField => match extract_manifest_issue(&entry.detail)
            .or_else(|| extract_manifest_issue(&entry.title))
        {
            Some((p, fields)) => apply_plugin_manifest(roots, &p, &fields),
            None => manual(fp.name, &fp.remedy),
        },
        _ => manual(fp.name, &fp.remedy),
    }
}

/// Compact JSON view of a detected fast path.
pub fn to_json(fp: &FastPath) -> serde_json::Value {
    serde_json::json!({
        "id": fp.id,
        "name": fp.name,
        "automatic": fp.automatic,
        "remedy": fp.remedy,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{dedupe, RawError, Severity};
    use tempfile::tempdir;

    fn entry(title: &str, detail: &str) -> ErrorEntry {
        dedupe(vec![RawError {
            source: "gateway-log".into(),
            severity: Severity::Error,
            time: "2026-12-18 04:30:21,029".into(),
            logger: "gateway.run_runtime".into(),
            title: title.into(),
            detail: detail.into(),
            context: vec![detail.into()],
        }])
        .remove(0)
    }

    fn roots_with_config(dir: &Path, config: &str) -> Roots {
        let roots = Roots::new(dir.join("home"), dir.join("data"));
        fs::create_dir_all(roots.hermes_dir()).unwrap();
        fs::write(roots.config_yaml(), config).unwrap();
        roots
    }

    #[test]
    fn detects_every_known_kind() {
        assert_eq!(
            detect(&entry(
                "x",
                "Refusing to bind dashboard to 127.0.0.1 — webapp.public_url is set to https://x"
            ))
            .unwrap()
            .id,
            "dashboard-bind-refusal"
        );
        assert_eq!(
            detect(&entry("Unknown config key 'foo.bar' in config.yaml", "")).unwrap().id,
            "unknown-config-key"
        );
        assert_eq!(
            detect(&entry("bind failed", "Address already in use (127.0.0.1:8642)")).unwrap().id,
            "gateway-port-in-use"
        );
        assert_eq!(
            detect(&entry(
                "plugin crash",
                "plugin brokenplug: ModuleNotFoundError: No module named 'foo'"
            ))
            .unwrap()
            .id,
            "plugin-import-error"
        );
        assert_eq!(
            detect(&entry("provider error", "HTTP 401 Unauthorized for provider openrouter"))
                .unwrap()
                .id,
            "missing-token"
        );
        assert_eq!(
            detect(&entry("x", "state.db was replaced underneath the gateway")).unwrap().id,
            "state-db-replaced"
        );
        assert_eq!(
            detect(&entry("x", "GPT-Live: the ChatGPT sign-in is unavailable (AuthError)"))
                .unwrap()
                .id,
            "live-voice-auth"
        );
        assert_eq!(
            detect(&entry("x", "Profile workers did not stop; ownership retained")).unwrap().id,
            "profile-workers-retained"
        );
        let fp = detect(&entry(
            "Restart still waiting after 1800s; live work is NOT interrupted (only a forced restart stops it). Waiting on: process(session=agent:x, process_id=proc_1, pid=2)",
            "Restart still waiting after 1800s; live work is NOT interrupted (only a forced restart stops it). Waiting on: delegation(session=local-1, delegation_id=deleg_1, pid=2)",
        ))
        .unwrap();
        assert_eq!(fp.id, "restart-waiting");
        assert!(!fp.automatic);
        assert!(detect(&entry("unrelated error", "something else broke")).is_none());
    }

    #[test]
    fn dashboard_fastpath_comments_public_url_with_backup() {
        let dir = tempdir().unwrap();
        let config = "model:\n  default: sonnet\nwebapp:\n  public_url: https://example.ts.net\n  port: 9120\ndashboard:\n  port: 9120\n";
        let roots = roots_with_config(dir.path(), config);
        let e = entry(
            "Refusing to bind dashboard to 127.0.0.1",
            "Refusing to bind dashboard to 127.0.0.1 — webapp.public_url is set to https://example.ts.net — an operator-declared external URL engages the auth gate",
        );
        let plan = apply(&e, &roots, true);
        assert_eq!(plan.status, "would-run");
        assert_eq!(fs::read_to_string(roots.config_yaml()).unwrap(), config);
        let out = apply(&e, &roots, false);
        assert_eq!(out.status, "fixed", "{out:?}");
        assert_eq!(out.verified, Some(true));
        let text = fs::read_to_string(roots.config_yaml()).unwrap();
        assert!(text.contains("# errfix: public_url: https://example.ts.net"));
        assert!(text.contains("  port: 9120\n"));
        // Backup exists with the original.
        let backup_name = out.files.iter().find(|f| f.contains("config.yaml.bak-errfix")).unwrap();
        let backup_path = roots.home.join(backup_name.trim_start_matches("~/"));
        assert_eq!(fs::read_to_string(backup_path).unwrap(), config);
    }

    #[test]
    fn unknown_config_key_fastpath_edits_top_level_only() {
        let dir = tempdir().unwrap();
        let config = "model:\n  default: sonnet\nbogus_key: 1\n";
        let roots = roots_with_config(dir.path(), config);
        let e = entry(
            "Unknown config key 'bogus_key' in config.yaml",
            "Unknown config key 'bogus_key' in config.yaml (line 3)",
        );
        let out = apply(&e, &roots, false);
        assert_eq!(out.status, "fixed", "{out:?}");
        assert_eq!(out.verified, Some(true));
        let text = fs::read_to_string(roots.config_yaml()).unwrap();
        assert!(text.contains("# errfix: bogus_key: 1"));
        assert!(text.contains("  default: sonnet"));
        // Applying again fails cleanly (already commented).
        let again = apply(&e, &roots, false);
        assert_eq!(again.status, "failed");
    }

    #[test]
    fn plugin_import_fastpath_removes_enabled_entry() {
        let dir = tempdir().unwrap();
        let config = "model:\n  default: sonnet\nplugins:\n  enabled:\n    - spend\n    - brokenplug\n    - brokenplug/extra\n  disabled: []\n";
        let roots = roots_with_config(dir.path(), config);
        let e = entry(
            "plugin failed",
            "plugin brokenplug failed: ModuleNotFoundError: No module named 'missingmod'",
        );
        let out = apply(&e, &roots, false);
        assert_eq!(out.status, "fixed", "{out:?}");
        let text = fs::read_to_string(roots.config_yaml()).unwrap();
        assert!(!text.contains("- brokenplug\n"));
        assert!(!text.contains("brokenplug/extra"));
        assert!(text.contains("- spend"));
        assert!(text.contains("  disabled: []"));
    }

    #[test]
    fn manual_fastpaths_do_not_edit_config() {
        let dir = tempdir().unwrap();
        let config = "model:\n  default: sonnet\n";
        let roots = roots_with_config(dir.path(), config);
        let e = entry("bind", "listen tcp 127.0.0.1:8642: bind: address already in use");
        let out = apply(&e, &roots, false);
        assert_eq!(out.status, "needs-human");
        assert!(out.reason.contains("ss -ltnp"));
        assert_eq!(fs::read_to_string(roots.config_yaml()).unwrap(), config);
        let plan = apply(&e, &roots, true);
        assert_eq!(plan.status, "would-run");
        assert!(plan.reason.contains("ss -ltnp"));
    }

    #[test]
    fn manual_auth_fastpath_names_provider() {
        let e = entry("provider error", "HTTP 401 Unauthorized provider=openrouter");
        let fp = detect(&e).unwrap();
        assert_eq!(fp.id, "missing-token");
        assert!(fp.remedy.contains("openrouter"));
        assert!(!fp.automatic);
    }

    #[test]
    fn plugin_manifest_field_fastpath_comments_block_only_when_manifest_keeps_it() {
        let dir = tempdir().unwrap();
        let roots = Roots::new(dir.path().join("home"), dir.path().join("data"));
        let pdir = roots.hermes_dir().join("plugins").join("demo");
        fs::create_dir_all(pdir.join("dashboard")).unwrap();
        let yaml =
            "name: demo\nversion: 0.1.0\nauto:\n  triggers:\n    - error\nprovides_tools: []\n";
        fs::write(pdir.join("plugin.yaml"), yaml).unwrap();
        fs::write(
            pdir.join("dashboard").join("manifest.json"),
            r#"{"name":"demo","auto":{"triggers":["error"]}}"#,
        )
        .unwrap();
        let e = entry(
            "Plugin demo: unknown manifest field(s) ignored: auto",
            "Plugin demo: unknown manifest field(s) ignored: auto (newer manifest schema or typo; plugin still loads)",
        );
        let fp = detect(&e).unwrap();
        assert_eq!(fp.id, "plugin-manifest-field");
        assert!(fp.remedy.contains("~/.hermes/plugins/demo/plugin.yaml"));
        let out = apply(&e, &roots, false);
        assert_eq!(out.status, "fixed", "{out:?}");
        assert_eq!(out.verified, Some(true));
        let updated = fs::read_to_string(pdir.join("plugin.yaml")).unwrap();
        assert!(updated.contains("# errfix: auto:"));
        assert!(updated.contains("# errfix:   triggers:"));
        assert!(updated.contains("# errfix:     - error"));
        assert!(updated.contains("provides_tools: []"));
        assert!(!updated.contains("\nauto:"));
        // Manifest still carries auto (the loader/auto-router falls back to it).
        let manifest = fs::read_to_string(pdir.join("dashboard").join("manifest.json")).unwrap();
        assert!(manifest.contains("\"auto\""));
        // A manifest without that field makes the remedy manual instead of editing.
        let pdir2 = roots.hermes_dir().join("plugins").join("other");
        fs::create_dir_all(pdir2.join("dashboard")).unwrap();
        fs::write(pdir2.join("plugin.yaml"), "name: other\nauto:\n  triggers:\n    - x\n").unwrap();
        fs::write(pdir2.join("dashboard").join("manifest.json"), r#"{"name":"other"}"#).unwrap();
        let e2 = entry(
            "Plugin other: unknown manifest field(s) ignored: auto",
            "Plugin other: unknown manifest field(s) ignored: auto (newer manifest schema or typo; plugin still loads)",
        );
        let out2 = apply(&e2, &roots, false);
        assert_eq!(out2.status, "needs-human");
        assert_eq!(
            fs::read_to_string(pdir2.join("plugin.yaml")).unwrap(),
            "name: other\nauto:\n  triggers:\n    - x\n"
        );
    }

    #[test]
    fn rewrite_backup_failure_is_reported_not_ignored() {
        let dir = tempdir().unwrap();
        let roots = Roots::new(dir.path().join("home"), dir.path().join("data"));
        let e = entry("Refusing to bind dashboard", "webapp.public_url is set");
        // No config.yaml at all: clean failure, no panic.
        let out = apply(&e, &roots, false);
        assert_eq!(out.status, "failed");
        assert!(out.reason.contains("cannot read"));
    }
}
