// Report errors — native Lobotomy Labs Desktop plugin.
// Plain ESM, no build step. Backend: plugin_api.py routes under /api/plugins/errfix via ctx.rest.
// Registers a main page (/errors), a sidebar row labelled "Report errors", and a palette command.
import { ROUTES_AREA, SIDEBAR_NAV_AREA, PALETTE_AREA, host } from '@lobotomy/plugin-sdk'
import { useState, useEffect, useCallback } from 'react'
import { jsx, jsxs } from 'react/jsx-runtime'

const ID = 'errfix'
let pluginCtx = null

const card = { background: 'var(--card, rgba(255,255,255,0.04))', border: '1px solid var(--border, rgba(255,255,255,0.12))', borderRadius: 10, padding: 14, marginBottom: 12 }
const row = { display: 'flex', gap: 10, alignItems: 'center', padding: '8px 10px', borderRadius: 8, cursor: 'pointer' }
const btn = { padding: '6px 12px', borderRadius: 7, border: '1px solid rgba(255,255,255,0.2)', background: '#6d4fd6', color: '#fff', cursor: 'pointer', fontSize: 13 }
const btnAlt = { padding: '6px 12px', borderRadius: 7, border: '1px solid rgba(255,255,255,0.2)', background: 'transparent', color: 'inherit', cursor: 'pointer', fontSize: 13 }
const mono = { fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace', fontSize: 12 }

function sevBadge(sev) {
  const error = sev === 'error'
  return jsx('span', {
    style: { fontSize: 11, padding: '2px 7px', borderRadius: 999, background: error ? '#4a1f24' : '#4a3d1f', color: error ? '#fca5a5' : '#fcd34d', textTransform: 'uppercase' },
    children: sev || 'error'
  })
}

function ErrFixPage() {
  const [scan, setScan] = useState(null)
  const [err, setErr] = useState('')
  const [busy, setBusy] = useState(false)
  const [selected, setSelected] = useState(null)
  const [detail, setDetail] = useState(null)
  const [jobs, setJobs] = useState([])
  const [note, setNote] = useState('')

  const loadJobs = useCallback(() => {
    if (!pluginCtx) return
    pluginCtx.rest('jobs').then(d => setJobs((d && d.jobs) || [])).catch(() => {})
  }, [])

  const refresh = useCallback(() => {
    if (!pluginCtx) return
    setBusy(true); setErr('')
    pluginCtx.rest('errors').then(d => { setScan(d); setNote('') })
      .catch(e => setErr(String((e && e.message) || e)))
      .then(() => { setBusy(false); loadJobs() })
  }, [loadJobs])

  useEffect(() => { refresh() }, [refresh])

  function select(id) {
    setSelected(id)
    if (!id) { setDetail(null); return }
    pluginCtx.rest('report/' + encodeURIComponent(id)).then(setDetail).catch(e => setErr(String((e && e.message) || e)))
  }

  function fix(payload) {
    if (!pluginCtx) return
    setBusy(true); setErr('')
    pluginCtx.rest('fix', { method: 'POST', body: payload }).then(d => {
      const js = (d && d.jobs) || []
      setNote(js.map(j => j.status + ' · ' + (j.reason || j.title)).join(' | ') || 'done')
      loadJobs()
      return pluginCtx.rest('errors').then(setScan)
    }).catch(e => setErr(String((e && e.message) || e))).then(() => setBusy(false))
  }

  function github(id) {
    if (!pluginCtx) return
    setBusy(true); setErr('')
    pluginCtx.rest('github', { method: 'POST', body: { id } }).then(d => {
      if (d && d.action === 'queued') setNote('queued in local outbox — ' + (d.outbox_path || d.issue_url || ''))
      else if (d && d.action === 'commented') setNote('commented on existing issue ' + (d.issue_url || ''))
      else setNote('created GitHub issue ' + ((d && d.issue_url) || ''))
      return pluginCtx.rest('errors').then(setScan)
    }).catch(e => setErr(String((e && e.message) || e))).then(() => setBusy(false))
  }

  const errors = (scan && scan.errors) || []
  return jsxs('div', { style: { padding: 18, maxWidth: 1100, margin: '0 auto', color: 'inherit' }, children: [
    jsxs('div', { style: { display: 'flex', alignItems: 'center', gap: 12, marginBottom: 14 }, children: [
      jsx('h1', { style: { fontSize: 22, fontWeight: 600, margin: 0 }, children: 'Report errors' }),
      jsx('span', { style: { opacity: 0.7, fontSize: 13 }, children: scan ? errors.length + ' open' : 'loading…' }),
      jsx('span', { style: { flex: 1 } }),
      jsx('button', { style: btnAlt, onClick: refresh, disabled: busy, children: busy ? 'Working…' : 'Scan' }),
      jsx('button', { style: btn, onClick: () => fix({ all: true }), disabled: busy || errors.length === 0, children: 'Fix all' })
    ] }),
    err ? jsx('div', { style: { ...card, borderColor: '#7f1d1d', color: '#fca5a5' }, children: err }) : null,
    note ? jsx('div', { style: { ...card, borderColor: '#4a3d1f', color: '#fcd34d' }, children: note }) : null,
    jsxs('div', { style: card, children: [
      jsx('div', { style: { fontSize: 13, opacity: 0.7, marginBottom: 8 }, children: 'Open errors — scan of gateway.log, journald, desktop log, plugins, config issues and doctor/stack-sync failures, deduplicated by signature.' }),
      errors.length === 0 && !busy ? jsx('div', { style: { opacity: 0.7 }, children: 'No open errors.' }) : null,
      ...errors.map(e => jsxs('div', {
        style: { ...row, background: selected === e.id ? 'rgba(109,79,214,0.16)' : 'transparent' },
        onClick: () => select(selected === e.id ? null : e.id),
        children: [
          sevBadge(e.severity),
          jsx('span', { style: { flex: 1, fontWeight: 500 }, children: e.title }),
          jsx('span', { style: { ...mono, opacity: 0.65 }, children: e.source + ' · ' + e.occurrences + 'x' }),
          e.fastpath
            ? jsx('span', { style: { fontSize: 11, padding: '2px 7px', borderRadius: 999, background: '#1f3a2a', color: '#86efac' }, children: 'fastpath' })
            : jsx('span', { style: { fontSize: 11, padding: '2px 7px', borderRadius: 999, background: '#2b2a44', color: '#c7d2fe' }, children: 'agent' }),
          jsx('button', { style: btnAlt, disabled: busy, onClick: ev => { ev.stopPropagation(); github(e.id) }, title: 'Report to GitHub (labels bug, errfix, auto-fix)', children: 'GitHub' }),
          jsx('button', { style: btn, disabled: busy, onClick: ev => { ev.stopPropagation(); fix({ id: e.id }) }, children: 'Fix' })
        ]
      }, e.id))
    ] }),
    scan && scan.sources && scan.sources.length ? jsxs('div', { style: card, children: [
      jsx('div', { style: { fontWeight: 600, marginBottom: 8 }, children: 'Sources' }),
      ...scan.sources.map(s => jsxs('div', { style: { display: 'flex', gap: 8, padding: '3px 0' }, children: [
        jsx('span', { style: { ...mono, minWidth: 90, color: s.ok ? '#86efac' : '#fcd34d' }, children: (s.ok ? 'read ' : 'skipped ') + s.name }),
        jsx('span', { style: { ...mono, opacity: 0.7 }, children: s.detail })
      ] }, s.name))
    ] }) : null,
    detail ? jsxs('div', { style: card, children: [
      jsxs('div', { style: { display: 'flex', alignItems: 'center', gap: 10, marginBottom: 8 }, children: [
        jsx('strong', { children: detail.title }),
        jsx('span', { style: { ...mono, opacity: 0.65 }, children: detail.id }),
        jsx('span', { style: { flex: 1 } }),
        jsx('button', { style: btnAlt, onClick: () => fix({ id: detail.id, dry_run: true }), children: 'Dry run' }),
        jsx('button', { style: btnAlt, disabled: busy, onClick: () => github(detail.id), children: 'Report to GitHub' }),
        jsx('button', { style: btn, onClick: () => fix({ id: detail.id }), children: 'Fix' })
      ] }),
      jsx('div', { style: { ...mono, opacity: 0.75, marginBottom: 8 }, children: detail.source + ' · ' + detail.severity + ' · ' + detail.occurrences + 'x · first ' + (detail.time || '?') + ' · last ' + (detail.last_seen || '?') }),
      detail.fastpath_detail ? jsx('div', { style: { marginBottom: 8, color: '#86efac' }, children: 'fastpath: ' + detail.fastpath_detail.id + ' (' + (detail.fastpath_detail.automatic ? 'auto' : 'manual') + ') — ' + detail.fastpath_detail.remedy }) : null,
      detail.resolved ? jsx('div', { style: { marginBottom: 8, color: '#86efac' }, children: 'resolved: ' + detail.resolved_at + ' — ' + detail.resolution }) : null,
      jsx('pre', { style: { ...mono, whiteSpace: 'pre-wrap', maxHeight: 320, overflow: 'auto', margin: 0 }, children: detail.detail || '' })
    ] }) : null,
    jsxs('div', { style: card, children: [
      jsx('div', { style: { fontWeight: 600, marginBottom: 8 }, children: 'Fix jobs' }),
      jobs.length === 0 ? jsx('div', { style: { opacity: 0.7 }, children: 'No jobs yet.' }) : null,
      ...jobs.slice().reverse().map(j => jsxs('div', { style: { padding: '6px 0', borderBottom: '1px solid rgba(255,255,255,0.06)' }, children: [
        jsxs('div', { style: { display: 'flex', gap: 8, alignItems: 'center' }, children: [
          jsx('span', { style: { ...mono, color: j.status === 'fixed' ? '#86efac' : j.status === 'failed' ? '#fca5a5' : j.status === 'needs-human' ? '#fcd34d' : '#c7d2fe' }, children: j.status }),
          jsx('span', { style: { ...mono, opacity: 0.7 }, children: j.id + ' · ' + (j.kind === 'fastpath' ? 'fastpath:' + j.fastpath : 'agent') }),
          jsx('span', { style: { flex: 1 } }),
          jsx('span', { style: { opacity: 0.75 }, children: j.title })
        ] }),
        j.reason ? jsx('div', { style: { ...mono, opacity: 0.7, marginTop: 2 }, children: j.reason }) : null,
        j.log ? jsx('div', { style: { ...mono, opacity: 0.55, marginTop: 2 }, children: 'log: ' + j.log }) : null
      ] }, j.id))
    ] })
  ] })
}

export default {
  id: ID,
  name: 'Report errors',
  defaultEnabled: true,
  register(ctx) {
    pluginCtx = ctx
    ctx.registerMany([
      { id: 'page', area: ROUTES_AREA, data: { path: '/errors' }, render: () => jsx(ErrFixPage, {}) },
      { id: 'nav', area: SIDEBAR_NAV_AREA, data: { path: '/errors', label: 'Report errors', codicon: 'warning', group: 'tools' } },
      { id: 'open', area: PALETTE_AREA, data: { id: 'errfix.open', label: 'Open Report errors', keywords: ['errors', 'errfix', 'bugs', 'fix'], run: () => host.navigate('/errors') } }
    ])
    ctx.onDispose(() => { pluginCtx = null })
  }
}
