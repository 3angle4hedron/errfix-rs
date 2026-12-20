/* errfix dashboard page (/errors): open errors, detail, Fix buttons, job status.
 * Plain IIFE using the Lobotomy Labs web dashboard SDK (React + hooks). Calls the plugin's own
 * backend routes under /api/plugins/errfix; every number comes from the Rust `errfix` binary.
 */
(function () {
  var SDK = window.__LOBOTOMY_PLUGIN_SDK__;
  if (!SDK || !window.__LOBOTOMY_PLUGINS__) return;
  var React = SDK.React;
  var useState = SDK.hooks.useState;
  var useEffect = SDK.hooks.useEffect;
  var useCallback = SDK.hooks.useCallback;
  var h = React.createElement;
  var API = "/api/plugins/errfix";

  var card = { background: "var(--card, #1a1726)", border: "1px solid var(--border, #302b44)", borderRadius: 10, padding: 14, marginBottom: 12 };
  var row = { display: "flex", gap: 10, alignItems: "center", padding: "8px 10px", borderRadius: 8, cursor: "pointer", border: "1px solid transparent" };
  var btn = { padding: "6px 12px", borderRadius: 7, border: "1px solid var(--border, #4a4366)", background: "var(--primary, #6d4fd6)", color: "#fff", cursor: "pointer", fontSize: 13 };
  var btnAlt = { padding: "6px 12px", borderRadius: 7, border: "1px solid var(--border, #4a4366)", background: "transparent", color: "inherit", cursor: "pointer", fontSize: 13 };
  var mono = { fontFamily: "ui-monospace, SFMono-Regular, Menlo, monospace", fontSize: 12 };

  function badge(sev) {
    var error = sev === "error";
    return h("span", { style: { fontSize: 11, padding: "2px 7px", borderRadius: 999, background: error ? "#4a1f24" : "#4a3d1f", color: error ? "#fca5a5" : "#fcd34d", textTransform: "uppercase" } }, sev || "error");
  }

  function api(path, opts) {
    return fetch(API + path, opts).then(function (r) {
      return r.json().then(function (body) {
        if (!r.ok) throw new Error(body && body.error ? body.error : "HTTP " + r.status);
        return body;
      });
    });
  }

  function ErrFixPage() {
    var _s = useState(null), scan = _s[0], setScan = _s[1];
    var _e = useState(""), err = _e[0], setErr = _e[1];
    var _b = useState(false), busy = _b[0], setBusy = _b[1];
    var _sel = useState(null), selected = _sel[0], setSelected = _sel[1];
    var _det = useState(null), detail = _det[0], setDetail = _det[1];
    var _j = useState([]), jobs = _j[0], setJobs = _j[1];
    var _n = useState(""), note = _n[0], setNote = _n[1];

    var loadJobs = useCallback(function () {
      api("/jobs").then(function (d) { setJobs((d && d.jobs) || []); }).catch(function () {});
    }, []);

    var refresh = useCallback(function () {
      setBusy(true); setErr("");
      api("/errors").then(function (d) { setScan(d); setNote(""); })
        .catch(function (e) { setErr(String(e.message || e)); })
        .then(function () { setBusy(false); loadJobs(); });
    }, [loadJobs]);

    useEffect(function () { refresh(); }, [refresh]);

    function select(id) {
      setSelected(id);
      if (!id) { setDetail(null); return; }
      api("/report/" + encodeURIComponent(id)).then(setDetail).catch(function (e) { setErr(String(e.message || e)); });
    }

    function fix(payload) {
      setBusy(true); setErr("");
      api("/fix", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(payload) })
        .then(function (d) {
          var js = (d && d.jobs) || [];
          setNote(js.map(function (j) { return j.status + " · " + (j.reason || j.title); }).join(" | ") || "done");
          loadJobs();
          return api("/errors").then(function (s) { setScan(s); });
        })
        .catch(function (e) { setErr(String(e.message || e)); })
        .then(function () { setBusy(false); });
    }

    function github(id) {
      setBusy(true); setErr("");
      api("/github", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ id: id }) })
        .then(function (d) {
          if (d && d.action === "queued") {
            setNote("queued in local outbox — " + (d.outbox_path || d.issue_url || ""));
          } else if (d && d.action === "commented") {
            setNote("commented on existing issue " + (d.issue_url || ""));
          } else {
            setNote("created GitHub issue " + (d && d.issue_url ? d.issue_url : ""));
          }
          return api("/errors").then(function (s) { setScan(s); });
        })
        .catch(function (e) { setErr(String(e.message || e)); })
        .then(function () { setBusy(false); });
    }

    var errors = (scan && scan.errors) || [];
    return h("div", { style: { padding: 18, maxWidth: 1100, margin: "0 auto" } },
      h("div", { style: { display: "flex", alignItems: "center", gap: 12, marginBottom: 14 } },
        h("h1", { style: { fontSize: 22, fontWeight: 600, margin: 0 } }, "Report errors"),
        h("span", { style: { opacity: 0.7, fontSize: 13 } }, scan ? errors.length + " open" : "loading…"),
        h("span", { style: { flex: 1 } }),
        h("button", { style: btnAlt, onClick: refresh, disabled: busy }, busy ? "Working…" : "Scan"),
        h("button", { style: btn, onClick: function () { fix({ all: true }); }, disabled: busy || errors.length === 0 }, "Fix all")
      ),
      err ? h("div", { style: { ...card, borderColor: "#7f1d1d", color: "#fca5a5" } }, err) : null,
      note ? h("div", { style: { ...card, borderColor: "#4a3d1f", color: "#fcd34d" } }, note) : null,
      h("div", { style: card },
        h("div", { style: { fontSize: 13, opacity: 0.7, marginBottom: 8 } }, "Open errors — scan of gateway.log, journald, desktop log, plugins, config issues and doctor/stack-sync failures, deduplicated by signature."),
        errors.length === 0 && !busy ? h("div", { style: { opacity: 0.7 } }, "No open errors.") : null,
        errors.map(function (e) {
          var active = selected === e.id;
          return h("div", { key: e.id, style: { ...row, background: active ? "rgba(109,79,214,0.16)" : "transparent", borderColor: active ? "var(--primary, #6d4fd6)" : "transparent" }, onClick: function () { select(active ? null : e.id); } },
            badge(e.severity),
            h("span", { style: { flex: 1, fontWeight: 500 } }, e.title),
            h("span", { style: { ...mono, opacity: 0.65 } }, e.source + " · " + e.occurrences + "x"),
            e.fastpath ? h("span", { style: { fontSize: 11, padding: "2px 7px", borderRadius: 999, background: "#1f3a2a", color: "#86efac" } }, "fastpath")
              : h("span", { style: { fontSize: 11, padding: "2px 7px", borderRadius: 999, background: "#2b2a44", color: "#c7d2fe" } }, "agent"),
            h("button", { style: btnAlt, onClick: function (ev) { ev.stopPropagation(); github(e.id); }, disabled: busy, title: "Report to GitHub (labels bug, errfix, auto-fix)" }, "GitHub"),
            h("button", { style: btn, onClick: function (ev) { ev.stopPropagation(); fix({ id: e.id }); }, disabled: busy }, "Fix")
          );
        })
      ),
      detail ? h("div", { style: card },
        h("div", { style: { display: "flex", alignItems: "center", gap: 10, marginBottom: 8 } },
          h("strong", null, detail.title),
          h("span", { style: { ...mono, opacity: 0.65 } }, detail.id),
          h("span", { style: { flex: 1 } }),
          h("button", { style: btnAlt, onClick: function () { fix({ id: detail.id, dry_run: true }); } }, "Dry run"),
          h("button", { style: btnAlt, onClick: function () { github(detail.id); }, disabled: busy }, "Report to GitHub"),
          h("button", { style: btn, onClick: function () { fix({ id: detail.id }); } }, "Fix")
        ),
        h("div", { style: { ...mono, opacity: 0.75, marginBottom: 8 } }, detail.source + " · " + detail.severity + " · " + detail.occurrences + "x · first " + (detail.time || "?") + " · last " + (detail.last_seen || "?")),
        detail.fastpath_detail ? h("div", { style: { marginBottom: 8, color: "#86efac" } }, "fastpath: " + detail.fastpath_detail.id + " (" + (detail.fastpath_detail.automatic ? "auto" : "manual") + ") — " + detail.fastpath_detail.remedy) : null,
        detail.resolved ? h("div", { style: { marginBottom: 8, color: "#86efac" } }, "resolved: " + detail.resolved_at + " — " + detail.resolution) : null,
        h("pre", { style: { ...mono, whiteSpace: "pre-wrap", maxHeight: 320, overflow: "auto", margin: 0 } }, detail.detail || "")
      ) : null,
      h("div", { style: card },
        h("div", { style: { fontWeight: 600, marginBottom: 8 } }, "Fix jobs"),
        jobs.length === 0 ? h("div", { style: { opacity: 0.7 } }, "No jobs yet.") : null,
        jobs.slice().reverse().map(function (j) {
          var color = j.status === "fixed" ? "#86efac" : j.status === "failed" ? "#fca5a5" : j.status === "needs-human" ? "#fcd34d" : "#c7d2fe";
          return h("div", { key: j.id, style: { padding: "6px 0", borderBottom: "1px solid rgba(255,255,255,0.06)" } },
            h("div", { style: { display: "flex", gap: 8, alignItems: "center" } },
              h("span", { style: { color: color, ...mono } }, j.status),
              h("span", { style: { ...mono, opacity: 0.7 } }, j.id + " · " + (j.kind === "fastpath" ? "fastpath:" + j.fastpath : "agent")),
              h("span", { style: { flex: 1 } }),
              h("span", { style: { opacity: 0.75 } }, j.title)
            ),
            j.reason ? h("div", { style: { ...mono, opacity: 0.7, marginTop: 2 } }, j.reason) : null,
            j.log ? h("div", { style: { ...mono, opacity: 0.55, marginTop: 2 } }, "log: " + j.log) : null
          );
        })
      )
    );
  }

  window.__LOBOTOMY_PLUGINS__.register("errfix", ErrFixPage);
})();
