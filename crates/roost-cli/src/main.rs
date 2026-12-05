use anyhow::Result;
use clap::{Parser, Subcommand};
use roost_core::{capture, db, enrich, scheduler};
use std::io::Write;

#[derive(Parser)]
#[command(
    name = "roost",
    version,
    about = "Anki for your dev brain — save it, and it comes back to you."
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Capture a URL or a snippet of text
    Add { value: String },
    /// Pop today's due items back and review them
    Pop,
    /// List everything in the vault
    List,
    /// Archive an item — it's dead
    Drop { id: i64 },
    /// (Re-)run AI enrichment on an item, or every un-enriched item
    Enrich { id: Option<i64> },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let db = db::Db::open_default()?;
    match cli.cmd {
        Cmd::Add { value } => add(&db, value).await,
        Cmd::Pop => pop(&db),
        Cmd::List => list(&db),
        Cmd::Drop { id } => {
            db.archive(id)?;
            println!("dropped #{} — it's dead. Summary kept.", id);
            Ok(())
        }
        Cmd::Enrich { id } => enrich(&db, id).await,
    }
}

async fn enrich(db: &db::Db, id: Option<i64>) -> Result<()> {
    let targets: Vec<db::Item> = match id {
        Some(id) => vec![db.get(id)?],
        None => db
            .all_items()?
            .into_iter()
            .filter(|i| i.status == "active" && i.summary.is_none())
            .collect(),
    };
    if targets.is_empty() {
        println!("nothing to enrich — every active item already has a summary.");
        return Ok(());
    }
    let enricher = enrich::Enricher::new();
    for item in targets {
        let Some(text) = item.content.clone() else {
            println!("#{} — no content stored, skipped", item.id);
            continue;
        };
        match enricher.summarize(&text).await {
            Some(summary) => {
                let tags = enricher.tags(&text).await.unwrap_or_default();
                let embedding = enricher.embed(&text).await;
                db.set_enrichment(item.id, Some(&summary), &tags, embedding.as_deref())?;
                println!("#{} enriched — {}", item.id, summary);
                if !tags.is_empty() {
                    println!("   tags: {}", tags.join(", "));
                }
            }
            None => println!("#{} — ollama unreachable, skipped", item.id),
        }
    }
    Ok(())
}

async fn add(db: &db::Db, value: String) -> Result<()> {
    let is_url = value.starts_with("http://") || value.starts_with("https://");
    let (kind, title, url, content) = if is_url {
        let cap = capture::fetch_url(&value).await?;
        ("url".to_string(), cap.title, Some(value.clone()), Some(cap.text))
    } else {
        let first_line = value.lines().next().unwrap_or("untitled").trim();
        let title: String = first_line.chars().take(80).collect();
        ("text".to_string(), title, None, Some(value.clone()))
    };

    let item = db::NewItem {
        kind,
        title: title.clone(),
        url,
        content: content.clone(),
    };
    let id = db.insert(&item)?;
    println!("saved #{} — {}", id, title);

    // Enrich with local AI (best-effort; the save already succeeded).
    let Some(text) = content else { return Ok(()) };
    let enricher = enrich::Enricher::new();
    match enricher.summarize(&text).await {
        Some(summary) => {
            let tags = enricher.tags(&text).await.unwrap_or_default();
            let embedding = enricher.embed(&text).await;
            db.set_enrichment(id, Some(&summary), &tags, embedding.as_deref())?;
            println!("  summary: {}", summary);
            if !tags.is_empty() {
                println!("  tags:    {}", tags.join(", "));
            }
        }
        None => println!("  (ollama unreachable — saved without enrichment)"),
    }
    Ok(())
}

fn pop(db: &db::Db) -> Result<()> {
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
            println!("   {}", u);
        }
        if let Some(s) = &item.summary {
            println!("   {}", s);
        }
        if !item.tags.is_empty() {
            println!("   [{}]", item.tags.join(", "));
        }
        print!("   verdict> ");
        std::io::stdout().flush()?;
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        match line.trim() {
            "u" => apply(db, item.id, scheduler::Outcome::Useful)?,
            "h" => apply(db, item.id, scheduler::Outcome::Hard)?,
            "s" => apply(db, item.id, scheduler::Outcome::Snooze)?,
            "d" => {
                db.archive(item.id)?;
                println!("   dropped.");
            }
            "q" | "" => break,
            _ => println!("   (u / h / s / d / q)"),
        }
    }
    Ok(())
}

fn apply(db: &db::Db, id: i64, outcome: scheduler::Outcome) -> Result<()> {
    let item = db.get(id)?;
    let sched = scheduler::next_state(item.ease, item.interval_days, item.repetitions, outcome);
    db.apply_schedule(id, &sched)?;
    println!("   next review in {:.1} days", sched.interval_days);
    Ok(())
}

fn list(db: &db::Db) -> Result<()> {
    let items = db.all_items()?;
    if items.is_empty() {
        println!("vault is empty — `roost add <url>` to start.");
        return Ok(());
    }
    for item in items {
        let marker = if item.status == "active" { " " } else { "x" };
        println!(
            "{} #{}  {:<28}  due {}  [{}]",
            marker,
            item.id,
            item.title.chars().take(28).collect::<String>(),
            item.due_at.chars().take(10).collect::<String>(),
            item.tags.join(", ")
        );
    }
    Ok(())
}