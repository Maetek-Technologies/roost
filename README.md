# roost

Anki for your dev brain. Save docs, articles, and snippets, and they come
back to you on a spaced-repetition schedule instead of dying in a vault.

**The loop:** capture → a local AI model summarizes, tags and embeds it →
it resurfaces for review on a schedule → you keep it, push it out, or let it
die. Nothing rots unreviewed, and nothing leaves your Mac.

## Features

- **Menu-bar app** with a review deck, a searchable vault and a settings
  screen. The tray shows how many items are due, and a daily notification
  reminds you.
- **Capture from anywhere:** paste into the app, press a global hotkey to save
  the clipboard, use the browser extension, or call the CLI.
- **Local AI enrichment** through [Ollama](https://ollama.com): two-sentence
  summaries, tags, and embeddings. If Ollama isn't running, items still save
  and get enriched later.
- **Spaced repetition** (SM-2). Rate each item *useful*, *hard*, *snooze* or
  *dead*.
- **Duplicate detection** by normalized URL and by content similarity, both
  when you capture something and across the whole vault.
- **Outline import:** every document in a self-hosted Outline becomes
  searchable reference material, kept in sync hourly.
- **An agent-friendly CLI** with `--json` output and stable exit codes.
- **Export** to Markdown (one file per item) or JSON.

## Requirements

- macOS. roost uses the menu bar, the Keychain and macOS notifications.
- [Rust](https://rustup.rs) 1.88 or newer, and [Node.js](https://nodejs.org) 18 or newer, to build it.
- [Ollama](https://ollama.com) with:
  - a chat model for summaries and tags, for example `ollama pull llama3.1:8b`.
    Any installed model works; roost falls back to the closest one it finds.
  - `ollama pull nomic-embed-text` for duplicate detection (about 270 MB).

## Install

```sh
git clone https://github.com/Maetek-Technologies/roost.git
cd roost

# The app: build a release bundle and copy it into /Applications
cd app && npm install && npm run tauri build -- --bundles app
ditto ../target/release/bundle/macos/roost.app /Applications/roost.app
open /Applications/roost.app

# The CLI: puts `roost` on your PATH (~/.cargo/bin)
cd .. && cargo install --path crates/roost-cli
```

### First run

roost lives in the menu bar, as a birdhouse icon with a due count; there's no
Dock icon. Click the icon to open or hide the window. macOS will ask for a few
permissions the first time each one is needed:

- **Notifications:** for the daily "N items due" reminder and hotkey confirmations.
- **Local Network:** only needed if Outline or Ollama runs on another machine on your network.
- **Keychain:** when roost reads your Outline API key. Choose *Always Allow*.

Open **Settings** to pick your Ollama models and, if you want, turn on
**Launch at login**. That option only works when roost runs from
/Applications.

## Using it

### Review

The **Review** tab shows what's due. For each card, choose:

| Verdict | Effect |
|---|---|
| **useful** | The interval grows by the item's ease factor. |
| **hard** | The interval is halved (at least 1 day) and ease drops. |
| **snooze** | The item comes back tomorrow. |
| **dead** | The item is archived; its summary is kept and you can restore it. |

### Capture

- **Add box:** paste a URL or text at the top of the window and press Enter
  (⌘↩ for multi-line text). URLs are fetched; the summary and tags arrive a
  few seconds later.
- **Hotkey:** press **⌃⌥R** anywhere to save the clipboard. You can change it
  in Settings → Capture hotkey.
- **Browser extension** (Edge or any Chromium browser):
  1. Open `edge://extensions`, turn on Developer mode, click **Load unpacked**
     and choose the `extension/` folder. Settings → Browser extension shows
     the full path.
  2. Click the extension and paste the pairing token from Settings → Browser extension.

  Then click it, or press ⌥⇧R, to save the current page. It sends the text as
  your browser renders it, so pages behind a login work. Right-click to save
  a link or a selection.

### Vault

Search and filter everything you've saved, edit titles and tags, re-enrich
items, or archive, restore and delete them. ⌘-click or shift-click to select
several items for bulk enrich, restore or archive. Enrichment runs one item
at a time, and a counter shows how many are left. **Duplicates** lists pairs
that look alike; archive one, or mark the pair as not duplicates.

### Duplicates at capture

Before saving, roost checks for the same URL (ignoring `www.`, `#fragments`,
tracking parameters and trailing slashes). With an embedding model
installed, it also checks for content at least `dedupe_threshold` similar.
On a match nothing is saved, and what happens next depends on where you
captured it:

- **App and extension popup:** you choose **Review it again** (the existing
  item becomes due now), **Save anyway**, or cancel.
- **Hotkey and right-click menu:** a URL you already have goes back into
  today's review. Similar content is saved anyway, with a note naming the
  item it resembles.
- **CLI:** see the exit codes below.

### Outline

In Settings → Outline, enter your Outline URL, then paste an API key you
created in Outline under Settings → API & Apps. roost checks the key and
stores it in the macOS Keychain. Every document is imported as an
**archived reference item**: it's searchable in the Vault (set the filter to
Archived or All) and used for duplicate checks, but it isn't scheduled for
review unless you restore it. Restoring a document also generates its
summary and tags.

roost syncs every hour while it runs, or whenever you click **Sync now**.
When a document is edited in Outline, roost updates its item and regenerates
the summary, keeping its schedule. If you had already saved an Outline page
from the browser, the import links to that item instead of duplicating it.

## CLI

The app can do everything; the CLI exists so scripts and AI agents can feed
and query the same vault. Every command accepts `--json`.

| Command | What it does |
|---|---|
| `roost add <url-or-text>` | Capture something. Options: `--stdin`, `--title T`, `--no-enrich`, `--bump`, `--force`. |
| `roost list [--status active\|archived\|all] [--due]` | List items. |
| `roost show <id>` | Show one item in full. |
| `roost review <id> <useful\|hard\|snooze\|dead>` | Record a review verdict. |
| `roost pop` | Review due items interactively (human use only). |
| `roost edit <id> [--title T] [--tags a,b]` | Change an item's title or tags. |
| `roost drop <id>` / `roost restore <id>` | Archive an item, or bring it back. |
| `roost delete <id> --yes` | Delete an item permanently. |
| `roost enrich [ids…]` | Re-enrich the given items. With no ids: enrich every un-enriched active item and embed anything missing an embedding. |
| `roost dupes [--threshold X]` / `roost dupes dismiss <a> <b>` | List duplicate pairs, or mark a pair as not duplicates. |
| `roost outline status\|sync [--full]\|set-key\|forget-key` | Outline import. `set-key` reads the key from stdin. |
| `roost export json [--out FILE]` / `roost export markdown --out DIR` | Export everything. |
| `roost settings` / `roost settings set <key> <value>` | Show or change shared settings, including which models are actually in use. |

**For scripts and agents:**

- **Exit codes:** `0` success, `1` error, `3` duplicate. On a duplicate,
  `add` saved nothing; rerun with `--bump` to put the existing item back into
  review, or `--force` to save anyway.
- **`add --json` output:** `{"status": "saved", "item": {…}}`,
  `{"status": "bumped", "duplicate": {…}}`, or
  `{"status": "duplicate", "duplicate": {"item": {…}, "kind": "url"|"similar", "similarity": 0.93}}`.
- **Errors** go to stderr. With `--json`, they're printed as `{"error": "…"}`.
- **Fast bulk loading:** `add --no-enrich` skips Ollama, and the
  similarity check with it; same-URL duplicates are still caught. Run
  `roost enrich` afterwards to catch up.

## Config

Settings are stored in the vault, so the app and the CLI share them. Change
them in the app's Settings screen or with `roost settings set`. The three
env vars in the table override the stored values.

| Setting | Env override | Default |
|---|---|---|
| `ollama_host` | `OLLAMA_HOST` | `http://localhost:11434` |
| `chat_model` | `ROOST_CHAT_MODEL` | `llama3.1:8b` (falls back to the closest installed model) |
| `embed_model` | `ROOST_EMBED_MODEL` | `nomic-embed-text` |
| `min_summary_chars` | — | `280` (shorter text is tagged but not summarized) |
| `notify_enabled` | — | `true` |
| `notify_time` | — | `09:00` (local time, 24-hour) |
| `hotkey` | — | `Control+Alt+R` (empty disables it) |
| `dedupe_threshold` | — | `0.85` (0.5–1.0; related docs typically score 0.6–0.75) |
| `outline_url` | — | empty (Outline import off) |
| `outline_auto_sync` | — | `true` (hourly while the app runs) |

## Data and privacy

Everything stays on your Mac. The only network traffic is to the pages you
save, to Ollama, and to your Outline server if you set one up.

| What | Where |
|---|---|
| The vault (items, settings, extension token) | `~/.roost/roost.db`, a SQLite file. Set `$ROOST_DB` to use another path. |
| Outline API key | macOS Keychain, service `com.maetek.roost` |
| Launch at login | `~/Library/LaunchAgents/roost.plist` |
| Extension endpoint | `127.0.0.1:47821`, reachable only from this Mac. Every request must carry the pairing token. |

**To uninstall:** turn off Launch at login, quit roost, delete
/Applications/roost.app, and run `roost outline forget-key` (or delete the
`com.maetek.roost` item in Keychain Access). Remove `~/.roost` too if you
don't want to keep your vault; run `roost export` first if you want a copy.

## Development

```sh
cd app && npm install && npm run tauri dev       # hot-reloading dev app
cargo test --workspace                           # Rust tests
cargo clippy --workspace --all-targets
cd app && npx tsc --noEmit                       # type-check the UI
```

`tauri dev` uses your real vault unless you set `ROOST_DB`. Point it at a
scratch file while experimenting. Notifications only work from a bundled
`.app`, because macOS ties them to the bundle id. For a quick debug bundle,
run `npm run tauri build -- --debug --bundles app`.

```
crates/
  roost-core/   the shared library: SQLite vault and migrations, ingest
                pipeline, SM-2 scheduler, page capture, Ollama enrichment,
                dedupe, Outline sync, export, settings
  roost-cli/    the `roost` CLI
app/
  src/          React UI: review deck, vault browser, settings
  src-tauri/    Tauri v2 menu-bar shell: tray, hotkey, notifications,
                localhost server for the extension, background sync
extension/      MV3 browser extension (talks to the app on 127.0.0.1)
docs/PLAN.md    build plan and design decisions
```

Every capture path (app, hotkey, extension, CLI and Outline sync) goes
through `roost_core::ingest`, so they all share the same duplicate checks.

## License

Copyright © 2026 Maetek Technologies. Licensed under Apache-2.0, see [LICENSE](LICENSE).
