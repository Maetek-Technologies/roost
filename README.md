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
# CLI
cargo run -p roost-cli -- add https://example.com/some-doc
cargo run -p roost-cli -- pop     # review what's due
cargo run -p roost-cli -- list
cargo run -p roost-cli -- drop 3  # it's dead

# App
cd app && npm install && npm run tauri dev
```

The vault lives at `~/.roost/roost.db` (override with `$ROOST_DB`).

## Config (env vars)

| Var | Default | What |
|---|---|---|
| `ROOST_DB` | `~/.roost/roost.db` | vault location |
| `OLLAMA_HOST` | `http://localhost:11434` | Ollama server |
| `ROOST_CHAT_MODEL` | `llama3.1:8b` | summarizer / tagger |
| `ROOST_EMBED_MODEL` | `nomic-embed-text` | embeddings for dedupe |

Enrichment is best-effort: if Ollama isn't running, items still save.

## Roadmap

- [x] CLI capture + Ollama enrichment + SM-2 scheduling
- [x] Review window (Tauri)
- [ ] Tray / menu-bar app instead of a window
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