//! Wire format v1 for the errfix signature decision core (see WIRE.md).
//!
//! The pure-Rust twin of `rattle/core/src/main.rt`: given `(source, severity, logger, message)` it
//! answers the same line as the Rattle build. It reuses the real decision functions in
//! [`crate::model`] and [`crate::repomap`] so there is one source of truth for the mapping.

use crate::model::{entry_id, make_signature, ErrorEntry, Severity};
use crate::repomap::owning_repo;

/// Largest request body the core accepts, before the `too_large` refusal.
pub const MAX_INPUT: usize = 1 << 20;

/// One decoded request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// Collector source name (`gateway-log`, `journal`, `plugin`, ...).
    pub source: String,
    /// Severity label, `error` or `warning`.
    pub severity: String,
    /// Logger / module prefix (may be empty).
    pub logger: String,
    /// Message (title) text.
    pub message: String,
}

/// The pure decision for one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    /// Dedupe signature.
    pub signature: String,
    /// Stable entry id (`e` + 12 hex).
    pub id: String,
    /// Owning repo slug.
    pub repo: String,
}

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

/// Decode one lowercase-hex field to UTF-8 text.
pub fn unhex(s: &str) -> Result<String, &'static str> {
    if s.len() % 2 != 0 {
        return Err("bad_hex");
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let b = s.as_bytes();
    for pair in b.chunks(2) {
        let hi = nibble(pair[0]).ok_or("bad_hex")?;
        let lo = nibble(pair[1]).ok_or("bad_hex")?;
        out.push(hi << 4 | lo);
    }
    String::from_utf8(out).map_err(|_| "bad_utf8")
}

/// Encode text as lowercase hex pairs.
pub fn hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

/// Parse one request. Every deviation from the grammar is an error code, never a guess.
pub fn parse(input: &str) -> Result<Request, &'static str> {
    let body = input.strip_suffix('\n').ok_or("bad_header")?;
    let mut lines = body.split('\n');
    if lines.next() != Some("EF1 SIG") {
        return Err("bad_header");
    }
    let src_line = lines.next().ok_or("short_body")?;
    let source = unhex(src_line.strip_prefix("SRC ").ok_or("bad_src")?)?;
    let sev_line = lines.next().ok_or("short_body")?;
    let severity = sev_line.strip_prefix("SEV ").ok_or("bad_sev")?;
    if severity != "error" && severity != "warning" {
        return Err("bad_sev");
    }
    let logger_line = lines.next().ok_or("short_body")?;
    let logger = unhex(logger_line.strip_prefix("LOGGER ").ok_or("bad_logger")?)?;
    let msg_line = lines.next().ok_or("short_body")?;
    let message = unhex(msg_line.strip_prefix("MSG ").ok_or("bad_msg")?)?;
    if lines.next().is_some() {
        return Err("trailing_data");
    }
    Ok(Request { source, severity: severity.to_string(), logger, message })
}

fn severity_of(label: &str) -> Option<Severity> {
    match label {
        "error" => Some(Severity::Error),
        "warning" => Some(Severity::Warning),
        _ => None,
    }
}

/// Decide signature, id and owning repo for a parsed request.
pub fn decide(req: &Request) -> Result<Decision, &'static str> {
    let severity = severity_of(&req.severity).ok_or("bad_sev")?;
    let signature = make_signature(&req.source, severity, &req.logger, &req.message);
    let id = entry_id(&signature);
    let entry = ErrorEntry {
        id: id.clone(),
        source: req.source.clone(),
        time: String::new(),
        severity,
        signature: signature.clone(),
        title: req.message.clone(),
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
    };
    let repo = owning_repo(&entry);
    Ok(Decision { signature, id, repo })
}

/// Full request-to-response step: always exactly one line without the LF.
pub fn handle(input: &str) -> String {
    match parse(input).and_then(|req| decide(&req)) {
        Err(code) => format!("ERR {code}"),
        Ok(d) => format!("OK {} {} {}", hex(&d.signature), hex(&d.id), hex(&d.repo)),
    }
}

/// Encode a request; the inverse of `parse` for valid inputs.
pub fn encode(source: &str, severity: &str, logger: &str, message: &str) -> String {
    format!(
        "EF1 SIG\nSRC {}\nSEV {}\nLOGGER {}\nMSG {}\n",
        hex(source),
        severity,
        hex(logger),
        hex(message)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_parse_round_trip() {
        let req = "gateway-log";
        let text = encode(req, "warning", "gateway.run", "boom 42");
        let parsed = parse(&text).unwrap();
        assert_eq!(
            parsed,
            Request {
                source: req.into(),
                severity: "warning".into(),
                logger: "gateway.run".into(),
                message: "boom 42".into(),
            }
        );
    }

    #[test]
    fn malformed_requests_never_ok() {
        let good = encode("gateway-log", "error", "gateway.run", "boom");
        let cases: &[(&str, String, &str)] = &[
            ("empty", String::new(), "ERR bad_header"),
            ("no-final-lf", good.trim_end().to_string(), "ERR bad_header"),
            ("wrong-version", good.replace("EF1", "EF2"), "ERR bad_header"),
            ("bad-sev", good.replace("SEV error", "SEV fatal"), "ERR bad_sev"),
            ("bad-src-prefix", good.replace("SRC ", "XRC "), "ERR bad_src"),
            ("bad-logger-prefix", good.replace("LOGGER ", "LOG "), "ERR bad_logger"),
            ("bad-msg-prefix", good.replace("MSG ", "TXT "), "ERR bad_msg"),
            ("odd-hex", good.replace("676174", "67617"), "ERR bad_hex"),
            ("upper-hex", good.replace("6f", "6F"), "ERR bad_hex"),
            ("non-hex", good.replace("676174", "zz6174"), "ERR bad_hex"),
            ("bad-utf8", good.replace("676174657761792e72756e", "ff"), "ERR bad_utf8"),
            ("trailing-line", format!("{good}00\n"), "ERR trailing_data"),
            ("short-body", "EF1 SIG\nSRC 61\n".to_string(), "ERR short_body"),
            ("crlf", good.replace('\n', "\r\n"), "ERR bad_header"),
        ];
        for (name, req, want) in cases {
            let got = handle(req);
            assert_eq!(got, *want, "{name}");
        }
    }
}
