# roost

Anki for your dev brain. Save docs, articles, and snippets — and they come
back to you on a spaced-repetition schedule instead of dying in a vault.

**The loop:** capture → local AI enriches (summarize, tag, embed) → scheduled
resurfacing → you prune or promote. Nothing rots unreviewed.

## Layout

```
crates/
  roost-core/   shared library: SQLite vault, SM-2 scheduler,
                page capture, Ollama enrichment client
  roost-cli/    the `roost` CLI binary
app/
  src/          React review UI
  src-tauri/    Tauri v2 shell (menu-bar app is a v1.1 goal)
```

## Quickstart

```sh
# App (primary) — lives in the menu bar; click the birdhouse to review
cd app && npm install && npm run tauri dev

# A real .app bundle (needed for notifications, which macOS ties to a bundle id)
cd app && npm run tauri build -- --debug --bundles app
open ../target/debug/bundle/macos/roost.app

# CLI — for scripts and AI agents feeding the vault
cargo run -p roost-cli -- add https://example.com/some-doc
echo "a note" | cargo run -p roost-cli -- add --stdin --title "Note"
cargo run -p roost-cli -- --json list --due
cargo run -p roost-cli -- review 3 useful
cargo run -p roost-cli -- pop          # interactive review
```

Every CLI command accepts `--json`. Errors go to stderr (as `{"error": ...}`
with `--json`) with a nonzero exit. `add --no-enrich` skips Ollama for fast
bulk loading; `roost enrich` catches up later.

The vault lives at `~/.roost/roost.db` (override with `$ROOST_DB`).

## Config

Settings are stored in the vault, so the app and CLI share them
(`roost settings`, `roost settings set <key> <value>`). Env vars override:

| Setting | Env override | Default |
|---|---|---|
| `ollama_host` | `OLLAMA_HOST` | `http://localhost:11434` |
| `chat_model` | `ROOST_CHAT_MODEL` | `llama3.1:8b` (falls back to any installed chat model) |
| `embed_model` | `ROOST_EMBED_MODEL` | `nomic-embed-text` |
| `min_summary_chars` | — | `280` (shorter text isn't summarized, just tagged) |
| `notify_enabled` | — | `true` (daily "N due" notification) |
| `notify_time` | — | `09:00` (local, 24h) |

Enrichment is best-effort: if Ollama isn't running, items still save.

See [docs/PLAN.md](docs/PLAN.md) for the build plan.

## Roadmap

- [x] CLI capture + Ollama enrichment + SM-2 scheduling
- [x] Review window (Tauri)
- [x] Tray / menu-bar app instead of a window
- [ ] Browser extension share button
- [ ] Global hotkey + clipboard watch
- [ ] Outline capture (pull items via the Outline API)
- [ ] Dedupe at capture time via embedding similarity (helper exists)
- [ ] Proper app icons (`npm run tauri icon <png>`)

## Verbs

Review verdicts map to SM-2 quality scores:

- **useful** (q=5) — interval grows by ease factor
- **hard** (q=3) — interval shortens, ease drops
- **snooze** — reappears tomorrow
- **dead** — archived, summary kept