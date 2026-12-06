# roost build plan

## Decisions (2026-12-05)

- **Personal tool, macOS only** for now. Ad-hoc signed (no Developer ID or notarization); no Windows/Linux.
- **App is primary and must do everything.** The CLI supplements it — mainly so
  AI agents and scripts can feed the vault. CLI commands get `--json` output and
  non-interactive forms.
- **Settings screen in the app.** Settings live in the vault (`settings` table) so
  CLI and app share one config; env vars override. Vault path stays env/default.
  Secrets (Outline token) go in the macOS Keychain.
- **Extension ↔ app transport:** localhost HTTP on `127.0.0.1`, with a pairing token.
- **Capture:** global hotkey saves the clipboard. No clipboard watching.
- **Outline:** a self-hosted instance; import everything.
  Needs native (system) TLS roots for the likely local CA.

## Architecture

- `roost-core::ingest` is the one capture pipeline: capture → dedupe check →
  insert → enrich. CLI, app, hotkey, extension, and Outline sync all call it.
- The tray app is the long-running owner of capture (hotkey + localhost endpoint).
- SQLite in WAL mode with `busy_timeout`, since CLI and app both write.
- Schema versioned with `PRAGMA user_version`.

## Phases

### Phase 0 — Foundations
- [x] Schema versioning + WAL + busy_timeout
- [x] `settings` table; `Settings` loaded from vault with env overrides
- [x] `ingest` pipeline in core; CLI uses it
- [x] Unify Cargo workspace (app/src-tauri joins root workspace)
- [x] App: refresh on window focus; links open in browser (opener plugin)
- [x] Skip summarizing short snippets
- [x] Lighter list payload to frontend (no full `content`)
- [x] CLI: `drop` errors on missing id; `pop` re-prompts; no broken-pipe panic
- [x] CLI: `--json` output; `add --stdin`, `review <id> <verdict>`, `show <id>`

### Phase 1 — Menu-bar app
- [x] Tray icon with due count; click toggles review window
- [x] No Dock icon (accessory activation policy); close hides
- [x] Launch at login (autostart)
- [x] Daily due notification

### Phase 2 — App does everything
- [x] Add (paste URL/text) in app; enrichment in background, card updates live
- [x] Vault browser: search, filter by tag/status, edit title/tags, archive/restore, delete
- [x] Re-enrich from the app
- [x] Settings screen: Ollama host + models (picked from installed, shows the
      model actually used), hotkey, launch at login, notification time
      (dedupe threshold, Outline URL/token and extension pairing token land
      with Phases 3–5)
- [x] Global hotkey (default ⌃⌥R) → save clipboard

### Phase 3 — Dedupe
- [x] Normalized-URL exact dedupe (scheme, `www.`, fragment, tracking params, trailing slash)
- [x] Embedding similarity at ingest ("already have #12 — review it again?"); default threshold 0.85
- [x] Backfill embeddings (automatic at app start, `roost enrich`, `roost dupes`)
- [x] Duplicates panel in the Vault tab + `roost dupes` / `roost dupes dismiss`
- [x] Requires `ollama pull nomic-embed-text`

### Phase 4 — Browser extension
- [x] MV3 extension in `extension/` (built for Edge; any Chromium browser): toolbar
      popup (⌥⇧R) saves the page with its rendered text, so pages behind a login work;
      selection or page choice; same duplicate prompt as the app
- [x] Context menu: save page / link / selection, result shown on the toolbar badge
- [x] App serves 127.0.0.1:47821 (`/v1/status`, `/v1/add`, `/v1/bump`); bearer
      pairing token from Settings; loopback Host and extension Origin enforced

### Phase 5 — Outline import
- [x] Import every document as archived reference (searchable, used for dedupe,
      scheduled only if restored; enriched on restore); `source_id` links item ↔ doc
- [x] Incremental sync (newest-edit first, cursor); edits update text/title and
      re-enrich; pages saved earlier from the browser get linked, not duplicated
- [x] Settings: URL, API key (macOS Keychain), Sync now, hourly auto-sync;
      `roost outline status|sync [--full]|set-key|forget-key`
- [x] Native TLS roots (trusts the home-lab CA from the macOS keychain)

### Phase 6 — Polish
- [x] App icon (birdhouse; tray keeps its template icon)
- [x] Export: Markdown (file per item, front matter) / JSON — Settings → Export, `roost export`
- [x] Release build installed to /Applications on the real vault
- [x] Vault multi-select: bulk enrich / restore / archive, serialized enrichment queue
