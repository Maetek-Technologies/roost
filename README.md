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
extension/      MV3 browser extension (talks to the app on 127.0.0.1)
app/
  src/          React UI: review deck, vault browser, settings
  src-tauri/    Tauri v2 menu-bar shell (tray, hotkey, notifications)
```

## Quickstart

```sh
# App (primary) — lives in the menu bar; click the birdhouse to review
cd app && npm install && npm run tauri dev

# A real .app bundle (needed for notifications, which macOS ties to a bundle id)
cd app && npm run tauri build -- --debug --bundles app
open ../target/debug/bundle/macos/roost.app

# Install: release build into /Applications (uses ~/.roost/roost.db)
cd app && npm run tauri build -- --bundles app
ditto ../target/release/bundle/macos/roost.app /Applications/roost.app

# CLI — for scripts and AI agents feeding the vault
cargo run -p roost-cli -- add https://example.com/some-doc
echo "a note" | cargo run -p roost-cli -- add --stdin --title "Note"
cargo run -p roost-cli -- --json list --due
cargo run -p roost-cli -- review 3 useful
cargo run -p roost-cli -- pop          # interactive review
cargo run -p roost-cli -- edit 3 --title "Better title" --tags "rust,sqlite"
cargo run -p roost-cli -- drop 3       # archive; `restore 3` undoes it
cargo run -p roost-cli -- delete 3 --yes
cargo run -p roost-cli -- export markdown --out ~/roost-notes   # or: export json > vault.json
```

In the app, press **⌃⌥R** anywhere to save the clipboard (change it in
Settings → Capture hotkey).

Every CLI command accepts `--json`. Errors go to stderr (as `{"error": ...}`
with `--json`) with a nonzero exit. `add --no-enrich` skips Ollama for fast
bulk loading; `roost enrich` catches up later.

### Browser extension (Edge)

`extension/` is an unpacked MV3 extension. Load it in `edge://extensions`
(turn on Developer mode, then Load unpacked), click it on any page, and paste
the pairing token from roost → Settings → Browser extension. The toolbar
button (or ⌥⇧R) saves the page, using the text as rendered in the browser so
pages behind a login save properly. Right-click saves a page, link or
selection. The app must be running: it listens on `127.0.0.1:47821` and
accepts only requests that carry the token.

### Outline

Set your Outline URL and API key in Settings → Outline (or
`roost settings set outline_url https://…` and `roost outline set-key`, which
reads the key from stdin). The key is kept in the macOS Keychain. Every
document is imported as an **archived reference item**: you can search it in
the Vault (filter: Archived/All) and duplicate checks use it, but it's only
scheduled for review if you restore it. Restoring it also generates its
summary and tags. roost syncs every hour while it runs, or on demand with
"Sync now" or `roost outline sync`. When a doc is edited in Outline, roost
updates the item and regenerates its summary, keeping its schedule.

### Duplicates

Before saving, roost checks for the same URL (ignoring `www.`, `#fragments`,
tracking parameters and trailing slashes) and, with an embedding model
installed, for content at least `dedupe_threshold` similar. On a match
nothing is saved and you choose:

- **App / extension popup:** "Review it again" (makes the existing item due now), "Save anyway", or cancel.
- **Hotkey:** a URL you already have is put back into today's review; similar
  content is saved anyway, and the notification names the item it resembles.
- **CLI:** `roost add` exits with code **3** and prints
  `{"status": "duplicate", "duplicate": {...}}` with `--json`. Use `--bump` to
  put the existing item back into review, or `--force` to save anyway. A
  successful add prints `{"status": "saved", "item": {...}}`.

`roost dupes` (or Vault → Duplicates) lists duplicate pairs already in the
vault. `roost dupes dismiss <a> <b>` marks a pair as not duplicates.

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
| `hotkey` | — | `Control+Alt+R` (empty disables it) |
| `dedupe_threshold` | — | `0.85` (0.5–1.0; related docs score ~0.6–0.75) |

Enrichment is best-effort: if Ollama isn't running, items still save. If a
configured model isn't installed, roost uses the closest installed one;
`roost settings` and the Settings screen show which model is actually in use.

See [docs/PLAN.md](docs/PLAN.md) for the build plan.

## Roadmap

- [x] CLI capture + Ollama enrichment + SM-2 scheduling
- [x] Review window (Tauri)
- [x] Tray / menu-bar app instead of a window
- [x] Browser extension (Edge/Chromium)
- [x] Global capture hotkey (saves the clipboard)
- [x] In-app add, vault browser, settings screen
- [x] Outline import (reference items, hourly sync)
- [x] Dedupe at capture time (same URL or embedding similarity)
- [x] App icon, Markdown/JSON export

## Verbs

Review verdicts map to SM-2 quality scores:

- **useful** (q=5) — interval grows by ease factor
- **hard** (q=3) — interval shortens, ease drops
- **snooze** — reappears tomorrow
- **dead** — archived, summary kept

## License

Copyright © 2026 Maetek Technologies. Licensed under Apache-2.0, see [LICENSE](LICENSE).
