//! `roost` — the CLI companion to the roost app.
//!
//! Every command takes `--json` for machine-readable output, so scripts and AI
//! agents can feed and query the vault. Errors in JSON mode are printed to
//! stderr as `{"error": "..."}` with a nonzero exit code.

use anyhow::{anyhow, bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use roost_core::enrich::{Enricher, Enrichment};
use roost_core::dedupe::{self, MatchKind};
use roost_core::ingest::{self, AddOptions, Added, Input, OnDuplicate};
use roost_core::{export, outline};
use roost_core::scheduler::{self, Outcome};
use roost_core::settings::{self, Settings};
use roost_core::{Db, Item};
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{Read, Write};

#[derive(Parser)]
#[command(
    name = "roost",
    version,
    about = "Anki for your dev brain — save it, and it comes back to you."
)]
struct Cli {
    /// Machine-readable JSON output (for scripts and agents)
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Capture a URL or a snippet of text
    Add {
        /// URL or text to save (omit with --stdin)
        value: Option<String>,
        /// Read the value from stdin instead
        #[arg(long)]
        stdin: bool,
        /// Use this title instead of the page title / first line
        #[arg(long)]
        title: Option<String>,
        /// Skip AI enrichment (run `roost enrich` later). Also skips the
        /// similarity check; same-URL duplicates are still caught.
        #[arg(long)]
        no_enrich: bool,
        /// Save even if it duplicates something already in the vault
        #[arg(long, conflicts_with = "bump")]
        force: bool,
        /// If it's a duplicate, bring the existing item back for review instead
        #[arg(long)]
        bump: bool,
    },
    /// List items in the vault
    List {
        #[arg(long, value_enum, default_value_t = StatusFilter::All)]
        status: StatusFilter,
        /// Only active items due for review now
        #[arg(long)]
        due: bool,
    },
    /// Show one item in full
    Show { id: i64 },
    /// Record a review verdict: useful | hard | snooze | dead
    Review { id: i64, verdict: String },
    /// Interactively review today's due items
    Pop,
    /// Archive an item — it's dead
    Drop { id: i64 },
    /// Un-archive an item
    Restore { id: i64 },
    /// Permanently delete an item (prefer `drop`)
    Delete {
        id: i64,
        /// Required: confirms you mean it
        #[arg(long)]
        yes: bool,
    },
    /// Change an item's title and/or tags
    Edit {
        id: i64,
        #[arg(long)]
        title: Option<String>,
        /// Comma-separated; replaces all tags ("" clears them)
        #[arg(long)]
        tags: Option<String>,
    },
    /// (Re-)run AI enrichment on the given items, or on every un-enriched
    /// active item (and embed items that are missing an embedding)
    Enrich { ids: Vec<i64> },
    /// List likely duplicates already in the vault
    Dupes {
        /// Similarity cutoff (0.5–1.0); defaults to the dedupe_threshold setting
        #[arg(long)]
        threshold: Option<f64>,
        #[command(subcommand)]
        action: Option<DupesCmd>,
    },
    /// Import from your Outline wiki (as archived reference items)
    Outline {
        #[command(subcommand)]
        action: OutlineCmd,
    },
    /// Export the vault: JSON (to stdout or --out) or Markdown files (--out DIR)
    Export {
        #[arg(value_enum)]
        format: ExportFormat,
        /// File (json) or empty/new directory (markdown)
        #[arg(long)]
        out: Option<std::path::PathBuf>,
    },
    /// Show or change settings shared with the app
    Settings {
        #[command(subcommand)]
        action: Option<SettingsCmd>,
    },
}

#[derive(Subcommand)]
enum SettingsCmd {
    /// Change a stored setting (env vars still override it)
    Set { key: String, value: String },
}

#[derive(Subcommand)]
enum OutlineCmd {
    /// Whether Outline is set up, and the last sync's result
    Status,
    /// Import new and edited documents now
    Sync {
        /// Re-check every document, not just ones edited since the last sync
        #[arg(long)]
        full: bool,
    },
    /// Save the Outline API key (read from stdin) to the macOS Keychain
    SetKey,
    /// Remove the API key from the Keychain
    ForgetKey,
}

#[derive(Subcommand)]
enum DupesCmd {
    /// Mark two items as not duplicates, so they stop being listed
    Dismiss { a: i64, b: i64 },
}

/// Exit code for `add` when the capture duplicates an existing item and
/// nothing was saved (neither --force nor --bump).
const EXIT_DUPLICATE: i32 = 3;

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum ExportFormat {
    Json,
    Markdown,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum StatusFilter {
    Active,
    Archived,
    All,
}

/// Where output goes: JSON for machines, prose for people.
#[derive(Clone, Copy)]
struct Out {
    json: bool,
}

impl Out {
    /// Print `value` as JSON, or run `human` to print prose.
    fn emit<T: Serialize>(self, value: &T, human: impl FnOnce()) -> Result<()> {
        if self.json {
            println!("{}", serde_json::to_string_pretty(value)?);
        } else {
            human();
        }
        Ok(())
    }

    /// A progress line that only humans see.
    fn note(self, msg: impl AsRef<str>) {
        if !self.json {
            println!("{}", msg.as_ref());
        }
    }
}

#[tokio::main]
async fn main() {
    // Exit quietly when piped into `head` and friends instead of panicking.
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let cli = Cli::parse();
    let out = Out { json: cli.json };
    if let Err(e) = run(cli.cmd, out).await {
        if out.json {
            eprintln!("{}", json!({ "error": format!("{e:#}") }));
        } else {
            eprintln!("error: {e:#}");
        }
        std::process::exit(1);
    }
}

async fn run(cmd: Cmd, out: Out) -> Result<()> {
    let db = Db::open_default()?;
    match cmd {
        Cmd::Add {
            value,
            stdin,
            title,
            no_enrich,
            force,
            bump,
        } => {
            let on_duplicate = match (force, bump) {
                (true, _) => OnDuplicate::Save,
                (_, true) => OnDuplicate::Bump,
                _ => OnDuplicate::Report,
            };
            let value = read_value(value, stdin)?;
            add(&db, out, value, title, !no_enrich, on_duplicate).await
        }
        Cmd::List { status, due } => list(&db, out, status, due),
        Cmd::Show { id } => show(&db, out, id),
        Cmd::Review { id, verdict } => {
            let outcome = parse_verdict(&verdict)?;
            review(&db, out, id, outcome)
        }
        Cmd::Pop => {
            if out.json {
                bail!("pop is interactive; use `list --due --json` + `review`");
            }
            pop(&db)
        }
        Cmd::Drop { id } => review(&db, out, id, Outcome::Dead),
        Cmd::Restore { id } => {
            db.restore(id)?;
            let item = db.get(id)?;
            out.emit(&item, || println!("restored #{id} — {}", item.title))
        }
        Cmd::Delete { id, yes } => {
            if !yes {
                bail!("deleting is permanent; pass --yes (or use `drop` to archive)");
            }
            db.delete(id)?;
            out.emit(&json!({ "deleted": id }), || println!("deleted #{id}"))
        }
        Cmd::Edit { id, title, tags } => edit(&db, out, id, title, tags),
        Cmd::Enrich { ids } => enrich(&db, out, ids).await,
        Cmd::Dupes {
            action: Some(DupesCmd::Dismiss { a, b }),
            ..
        } => {
            db.get(a)?;
            db.get(b)?;
            db.dismiss_duplicate(a, b)?;
            out.emit(&json!({ "dismissed": [a, b] }), || {
                println!("#{a} and #{b} won't be listed as duplicates again")
            })
        }
        Cmd::Dupes {
            threshold,
            action: None,
        } => dupes(&db, out, threshold).await,
        Cmd::Outline { action } => outline(&db, out, action).await,
        Cmd::Export { format, out: path } => match (format, path) {
            (ExportFormat::Json, None) => {
                println!("{}", export::to_json(&db)?);
                Ok(())
            }
            (ExportFormat::Json, Some(p)) => {
                std::fs::write(&p, export::to_json(&db)?)
                    .with_context(|| format!("writing {}", p.display()))?;
                out.emit(&json!({ "path": p }), || println!("exported to {}", p.display()))
            }
            (ExportFormat::Markdown, None) => bail!("markdown export needs --out DIR"),
            (ExportFormat::Markdown, Some(dir)) => {
                let n = export::to_markdown(&db, &dir)?;
                out.emit(&json!({ "path": dir, "count": n }), || {
                    println!("exported {n} item(s) to {}", dir.display())
                })
            }
        },
        Cmd::Settings { action: None } => show_settings(&db, out).await,
        Cmd::Settings {
            action: Some(SettingsCmd::Set { key, value }),
        } => set_setting(&db, out, &key, &value),
    }
}

fn read_value(value: Option<String>, stdin: bool) -> Result<String> {
    match (value, stdin) {
        (Some(v), false) => Ok(v),
        (None, true) => {
            let mut buf = String::new();
            std::io::stdin()
                .read_to_string(&mut buf)
                .context("reading stdin")?;
            Ok(buf.trim().to_string())
        }
        (Some(_), true) => bail!("give a VALUE or --stdin, not both"),
        (None, false) => bail!("nothing to add: give a URL/text, or --stdin"),
    }
}

fn parse_verdict(verdict: &str) -> Result<Outcome> {
    Outcome::parse(verdict)
        .ok_or_else(|| anyhow!("unknown verdict '{verdict}' (useful | hard | snooze | dead)"))
}

// ---------------------------------------------------------------- add / enrich

async fn add(
    db: &Db,
    out: Out,
    value: String,
    title: Option<String>,
    enrich: bool,
    on_duplicate: OnDuplicate,
) -> Result<()> {
    let opts = AddOptions {
        on_duplicate,
        semantic: enrich,
    };
    let added = ingest::add(db, Input::parse_titled(&value, title), opts).await?;
    let item = match &added {
        Added::Saved { item } => item.clone(),
        Added::Bumped { duplicate: d } => {
            return out.emit(&added, || {
                println!("already in your vault ({}): #{} {}", d.reason(), d.item.id, d.item.title);
                println!("  bumped — it's due for review now.");
            });
        }
        Added::Duplicate { duplicate: d, .. } => {
            out.emit(&added, || {
                let archived = if d.item.status == "archived" { ", archived" } else { "" };
                println!(
                    "already in your vault ({}{archived}): #{} {}",
                    d.reason(),
                    d.item.id,
                    d.item.title
                );
                println!("  nothing saved. --bump to bring it back for review, --force to save anyway.");
            })?;
            std::process::exit(EXIT_DUPLICATE);
        }
    };
    let id = item.id;
    out.note(format!("saved #{id} — {}", item.title));

    if enrich {
        let text = item.content.as_deref().unwrap_or_default();
        let enricher = Enricher::new(&Settings::effective(db)?);
        match enrich_one(db, &enricher, id, text).await? {
            Some(e) => out.note(describe_enrichment("  ", &e)),
            None => out.note("  (ollama unreachable — saved without enrichment)"),
        }
    } else {
        out.note("  (enrichment skipped — `roost enrich` to run it later)");
    }

    let item = db.get(id)?;
    out.emit(&Added::Saved { item }, || {})
}

/// The one enrichment path: ask Ollama, store whatever came back.
/// `None` means Ollama was unreachable and nothing was stored.
async fn enrich_one(
    db: &Db,
    enricher: &Enricher,
    id: i64,
    text: &str,
) -> Result<Option<Enrichment>> {
    let enrichment = enricher.enrich(text).await;
    ingest::store_enrichment(db, id, enrichment.as_ref())?;
    Ok(enrichment)
}

fn describe_enrichment(indent: &str, e: &Enrichment) -> String {
    let mut lines = Vec::new();
    if let Some(s) = &e.summary {
        lines.push(format!("{indent}summary: {s}"));
    }
    if !e.tags.is_empty() {
        lines.push(format!("{indent}tags:    {}", e.tags.join(", ")));
    }
    if lines.is_empty() {
        lines.push(format!("{indent}(enriched — nothing to add)"));
    }
    lines.join("\n")
}

async fn enrich(db: &Db, out: Out, ids: Vec<i64>) -> Result<()> {
    let targets = if ids.is_empty() {
        db.unenriched_items()?
    } else {
        ids.iter().map(|id| db.get(*id)).collect::<Result<Vec<_>>>()?
    };
    let enricher = Enricher::new(&Settings::effective(db)?);
    if ids.is_empty() {
        backfill(db, out, &enricher).await?;
    }
    if targets.is_empty() {
        out.note("nothing to enrich — every active item is already enriched.");
        return out.emit(&Vec::<Value>::new(), || {});
    }
    let mut results = Vec::new();
    for item in targets {
        let Some(text) = item.content.as_deref() else {
            out.note(format!("#{} — no content stored, skipped", item.id));
            results.push(json!({ "id": item.id, "status": "no_content" }));
            continue;
        };
        match enrich_one(db, &enricher, item.id, text).await? {
            Some(e) => {
                out.note(format!("#{} enriched — {}", item.id, item.title));
                out.note(describe_enrichment("   ", &e));
                results.push(json!({ "id": item.id, "status": "enriched", "item": db.get(item.id)? }));
            }
            None => {
                out.note(format!("#{} — ollama unreachable, skipped", item.id));
                results.push(json!({ "id": item.id, "status": "unreachable" }));
            }
        }
    }
    out.emit(&results, || {})
}

/// Embed items that were enriched before an embedding model was installed.
async fn backfill(db: &Db, out: Out, enricher: &Enricher) -> Result<()> {
    let missing = db.items_missing_embedding()?.len();
    if missing == 0 {
        return Ok(());
    }
    out.note(format!("embedding {missing} item(s) for duplicate detection…"));
    let done = dedupe::backfill_embeddings(db, enricher, |_, _| {}).await?;
    if done < missing {
        out.note(format!(
            "  embedded {done} of {missing} — is Ollama running with an embedding model? (ollama pull nomic-embed-text)"
        ));
    }
    Ok(())
}

async fn dupes(db: &Db, out: Out, threshold: Option<f64>) -> Result<()> {
    let settings = Settings::effective(db)?;
    let threshold = threshold.unwrap_or(settings.dedupe_threshold);
    if !(0.5..=1.0).contains(&threshold) {
        bail!("--threshold must be between 0.5 and 1.0");
    }
    backfill(db, out, &Enricher::new(&settings)).await?;
    let pairs = dedupe::pairs(db, threshold)?;
    out.emit(&pairs, || {
        if pairs.is_empty() {
            println!("no duplicates at {:.0}% similarity or above.", threshold * 100.0);
        }
        for p in &pairs {
            let why = match p.kind {
                MatchKind::Url => "same URL".to_string(),
                MatchKind::Similar => format!("{:.0}% similar", p.similarity * 100.0),
            };
            println!("{why}");
            for item in [&p.a, &p.b] {
                let x = if item.status == "archived" { " (archived)" } else { "" };
                println!("  #{:<4} {}{x}", item.id, item.title);
            }
        }
        if !pairs.is_empty() {
            println!("
`roost drop <id>` archives one; `roost dupes dismiss <a> <b>` if they're not duplicates.");
        }
    })
}

// ---------------------------------------------------------------- outline

fn outline_client(db: &Db) -> Result<outline::Client> {
    let url = Settings::effective(db)?.outline_url;
    if url.trim().is_empty() {
        bail!("Outline isn't set up: roost settings set outline_url https://your-outline");
    }
    let key = outline::api_key()?
        .ok_or_else(|| anyhow!("no Outline API key: create one in Outline → Settings → API, then `roost outline set-key`"))?;
    outline::Client::new(&url, &key)
}

async fn outline(db: &Db, out: Out, action: OutlineCmd) -> Result<()> {
    match action {
        OutlineCmd::Status => {
            let url = Settings::effective(db)?.outline_url;
            let has_key = outline::api_key()?.is_some();
            let last = outline::last_sync(db)?;
            let report = json!({ "url": url, "has_key": has_key, "last_sync": last });
            out.emit(&report, || {
                println!("url:       {}", if url.is_empty() { "(not set)" } else { &url });
                println!("api key:   {}", if has_key { "saved in Keychain" } else { "(not set)" });
                match &last {
                    None => println!("last sync: never"),
                    Some(r) => println!("last sync: {} — {}", short_date(&r.at), describe_sync(r)),
                }
            })
        }
        OutlineCmd::SetKey => {
            let mut key = String::new();
            if !out.json {
                eprint!("Outline API key: ");
            }
            std::io::stdin().read_line(&mut key)?;
            let key = key.trim();
            if key.is_empty() {
                bail!("no key given");
            }
            let url = Settings::effective(db)?.outline_url;
            let who = if url.trim().is_empty() {
                None
            } else {
                Some(outline::Client::new(&url, key)?.whoami().await?)
            };
            outline::set_api_key(key)?;
            out.emit(&json!({ "saved": true, "whoami": who }), || match &who {
                Some(w) => println!("saved — signed in to {} as {}", w.team, w.user),
                None => println!("saved (set outline_url to check it)"),
            })
        }
        OutlineCmd::ForgetKey => {
            outline::forget_api_key()?;
            out.emit(&json!({ "forgotten": true }), || println!("API key removed from the Keychain"))
        }
        OutlineCmd::Sync { full } => {
            let client = outline_client(db)?;
            if full {
                outline::reset_cursor(db)?;
            }
            out.note("syncing Outline…");
            let report = outline::sync(db, &client, |n| {
                if !out.json && n % 50 == 0 {
                    println!("  {n} documents…");
                }
            })
            .await?;
            let enricher = Enricher::new(&Settings::effective(db)?);
            backfill(db, out, &enricher).await?;
            for id in &report.reenrich {
                let item = db.get(*id)?;
                if let Some(text) = item.content.as_deref() {
                    out.note(format!("re-enriching #{id} — {}", item.title));
                    enrich_one(db, &enricher, *id, text).await?;
                }
            }
            out.emit(&report, || println!("{}", describe_sync(&report)))?;
            if report.error.is_some() {
                std::process::exit(1);
            }
            Ok(())
        }
    }
}

fn describe_sync(r: &outline::SyncReport) -> String {
    let mut s = format!(
        "{} added, {} updated, {} linked, {} unchanged",
        r.added, r.updated, r.linked, r.unchanged
    );
    if let Some(e) = &r.error {
        s.push_str(&format!(" — stopped: {e}"));
    }
    s
}

// ---------------------------------------------------------------- read

fn list(db: &Db, out: Out, status: StatusFilter, due: bool) -> Result<()> {
    let items: Vec<Item> = if due {
        if status == StatusFilter::Archived {
            bail!("--due only applies to active items");
        }
        db.due_items()?
    } else {
        db.all_items()?
            .into_iter()
            .filter(|i| match status {
                StatusFilter::All => true,
                StatusFilter::Active => i.status == "active",
                StatusFilter::Archived => i.status == "archived",
            })
            .collect()
    };
    out.emit(&items, || {
        if items.is_empty() {
            println!("nothing here — `roost add <url>` to start.");
        }
        for item in &items {
            let marker = if item.status == "active" { " " } else { "x" };
            println!(
                "{} #{}  {:<28}  due {}  [{}]",
                marker,
                item.id,
                item.title.chars().take(28).collect::<String>(),
                short_date(&item.due_at),
                item.tags.join(", ")
            );
        }
    })
}

fn show(db: &Db, out: Out, id: i64) -> Result<()> {
    let item = db.get(id)?;
    out.emit(&item, || {
        println!("#{} {}  [{}]", item.id, item.title, item.status);
        if let Some(u) = &item.url {
            println!("url:      {u}");
        }
        if !item.tags.is_empty() {
            println!("tags:     {}", item.tags.join(", "));
        }
        println!(
            "schedule: due {} · seen {}× · interval {:.1}d · ease {:.2}",
            short_date(&item.due_at),
            item.repetitions,
            item.interval_days,
            item.ease
        );
        println!(
            "saved:    {} · enriched {}",
            short_date(&item.created_at),
            item.enriched_at
                .as_deref()
                .map(short_date)
                .unwrap_or_else(|| "never".into())
        );
        if let Some(s) = &item.summary {
            println!("\n{s}");
        }
        if let Some(c) = &item.content {
            println!("\n---\n{c}");
        }
    })
}

/// A stored UTC timestamp as a local calendar date (stored dates are UTC, so
/// slicing the string would show tomorrow's date every evening).
fn short_date(rfc3339: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(rfc3339)
        .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string())
        .unwrap_or_else(|_| rfc3339.get(..10).unwrap_or(rfc3339).to_string())
}

// ---------------------------------------------------------------- review

/// Apply a verdict. Returns a one-line human description of what happened.
fn apply_verdict(db: &Db, id: i64, outcome: Outcome) -> Result<String> {
    if outcome == Outcome::Dead {
        db.archive(id)?;
        return Ok(format!("dropped #{id} — it's dead. Summary kept."));
    }
    let item = db.get(id)?;
    let sched = scheduler::next_state(item.ease, item.interval_days, item.repetitions, outcome);
    db.apply_schedule(id, &sched)?;
    Ok(format!(
        "#{id} next review in {:.1} days ({})",
        (sched.due_at - chrono::Utc::now()).num_hours() as f64 / 24.0,
        sched.due_at.with_timezone(&chrono::Local).format("%Y-%m-%d")
    ))
}

fn review(db: &Db, out: Out, id: i64, outcome: Outcome) -> Result<()> {
    let msg = apply_verdict(db, id, outcome)?;
    let item = db.get(id)?;
    out.emit(&item, || println!("{msg}"))
}

fn pop(db: &Db) -> Result<()> {
    let due = db.due_items()?;
    if due.is_empty() {
        println!("nothing due — the roost is quiet. `roost add <url>` to save something.");
        return Ok(());
    }
    println!(
        "{} item(s) due.\n  u = useful · h = hard · s = snooze · d = dead · q = quit\n",
        due.len()
    );
    for item in &due {
        println!("#{} {}", item.id, item.title);
        if let Some(u) = &item.url {
            println!("   {u}");
        }
        match &item.summary {
            Some(s) => println!("   {s}"),
            None => {
                if let Some(c) = &item.content {
                    println!("   {}", c.chars().take(280).collect::<String>());
                }
            }
        }
        if !item.tags.is_empty() {
            println!("   [{}]", item.tags.join(", "));
        }
        let Some(outcome) = prompt_verdict()? else {
            return Ok(());
        };
        println!("   {}", apply_verdict(db, item.id, outcome)?);
    }
    Ok(())
}

/// Ask until we get a verdict. `None` = quit (q, or end of input).
fn prompt_verdict() -> Result<Option<Outcome>> {
    loop {
        print!("   verdict> ");
        std::io::stdout().flush()?;
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line)? == 0 {
            println!();
            return Ok(None);
        }
        match line.trim() {
            "q" | "quit" => return Ok(None),
            s => match Outcome::parse(s) {
                Some(o) => return Ok(Some(o)),
                None => println!("   (u / h / s / d / q)"),
            },
        }
    }
}

// ---------------------------------------------------------------- settings

/// Fields currently overridden by a (non-empty) environment variable.
fn env_overridden() -> Vec<(&'static str, &'static str)> {
    settings::ENV_OVERRIDES
        .iter()
        .filter(|(var, _)| std::env::var(var).is_ok_and(|v| !v.trim().is_empty()))
        .map(|(var, field)| (*var, *field))
        .collect()
}

async fn show_settings(db: &Db, out: Out) -> Result<()> {
    let effective = Settings::effective(db)?;
    let overridden = env_overridden();
    // Which models enrichment really uses (configured ones may be missing).
    let models = Enricher::new(&effective).model_report().await;
    let report = json!({
        "settings": effective,
        "env_overrides": overridden.iter().map(|(_, f)| f).collect::<Vec<_>>(),
        "resolved_models": models,
    });
    out.emit(&report, || {
        if let Value::Object(fields) = &report["settings"] {
            for (key, value) in fields {
                let shown = value.as_str().map(str::to_string).unwrap_or(value.to_string());
                match overridden.iter().find(|(_, f)| f == key) {
                    Some((var, _)) => println!("{key:<18} {shown}   (from ${var})"),
                    None => println!("{key:<18} {shown}"),
                }
            }
        }
        match &models {
            None => println!("\nollama: unreachable at {}", effective.ollama_host),
            Some(m) => {
                let used = |v: &Option<String>| v.clone().unwrap_or_else(|| "none installed".into());
                println!("\nin use:  summaries/tags → {}", used(&m.chat));
                println!("         embeddings     → {}", used(&m.embed));
            }
        }
    })
}

fn edit(db: &Db, out: Out, id: i64, title: Option<String>, tags: Option<String>) -> Result<()> {
    if title.is_none() && tags.is_none() {
        bail!("nothing to change: give --title and/or --tags");
    }
    let item = db.get(id)?;
    let title = title.unwrap_or(item.title);
    let tags = match tags {
        Some(t) => t.split(',').map(str::to_string).collect(),
        None => item.tags,
    };
    db.update_item(id, &title, &tags)?;
    let item = db.get(id)?;
    out.emit(&item, || {
        println!("#{id} {}  [{}]", item.title, item.tags.join(", "))
    })
}

fn set_setting(db: &Db, out: Out, key: &str, value: &str) -> Result<()> {
    let mut fields = match serde_json::to_value(Settings::stored(db)?)? {
        Value::Object(map) => map,
        _ => unreachable!("Settings serializes to an object"),
    };
    let current = fields.get(key).ok_or_else(|| {
        let known: Vec<_> = fields.keys().map(String::as_str).collect();
        anyhow!("unknown setting '{key}' (known: {})", known.join(", "))
    })?;
    let parsed = match current {
        Value::Number(n) if n.is_f64() => json!(value
            .parse::<f64>()
            .with_context(|| format!("{key} must be a number"))?),
        Value::Number(_) => json!(value
            .parse::<usize>()
            .with_context(|| format!("{key} must be a whole number"))?),
        Value::Bool(_) => json!(parse_bool(value)
            .ok_or_else(|| anyhow!("{key} must be true/false (or on/off, yes/no)"))?),
        _ => Value::String(value.to_string()),
    };
    fields.insert(key.to_string(), parsed);
    let updated: Settings = serde_json::from_value(Value::Object(fields))?;
    updated.save(db)?;

    let shadowed_by = env_overridden()
        .into_iter()
        .find(|(_, f)| *f == key)
        .map(|(var, _)| var);
    out.emit(&updated, || {
        println!("{key} = {value}");
        if let Some(var) = shadowed_by {
            println!("  note: ${var} is set and overrides this until unset");
        }
    })
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_lowercase().as_str() {
        "true" | "on" | "yes" | "1" => Some(true),
        "false" | "off" | "no" | "0" => Some(false),
        _ => None,
    }
}
