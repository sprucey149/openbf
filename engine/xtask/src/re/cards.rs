//! Technical issue cards (port of scripts/cards.py).

use anyhow::{bail, Result};
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const FIELDS: &[&str] = &[
    "id", "title", "issue", "status", "branch", "files", "declares",
];
// done means landed on private main; whether it is public yet goes in the
// card's Result, not in its status.
pub const STATUSES: &[&str] = &["todo", "in-progress", "review", "blocked", "done"];
pub const PRIVATE_START: &str = concat!("<!-- ", "private -->\n");
pub const PRIVATE_END: &str = concat!("<!-- /", "private -->\n");

#[derive(Debug, Clone)]
pub struct CardsCtx {
    pub root: PathBuf,
    pub loop_dir: PathBuf,
    pub cards_dir: PathBuf,
}

impl CardsCtx {
    pub fn default_ctx() -> Result<Self> {
        let root = crate::util::repo_root();
        let loop_dir = root.join("engine/artifacts/loop");
        let cards_dir = std::env::var("OPENBF_CARDS_DIR")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| loop_dir.join("cards/private"));
        Ok(Self {
            root,
            loop_dir,
            cards_dir,
        })
    }
}

#[derive(Debug, Clone)]
pub struct Card {
    pub fields: BTreeMap<String, String>,
    pub path: PathBuf,
    pub body: String,
    pub private: bool,
}

impl Card {
    pub fn get(&self, k: &str) -> &str {
        self.fields.get(k).map(|s| s.as_str()).unwrap_or("")
    }
}

pub fn read_card(path: &Path) -> Result<Card> {
    let mut text = fs::read_to_string(path)?;
    let private = text.starts_with(PRIVATE_START);
    if private {
        if !text.trim_end().ends_with(PRIVATE_END.trim_end()) {
            bail!("{}: unclosed private block", path.display());
        }
        let body = &text[PRIVATE_START.len()..];
        let stripped = body.strip_suffix(PRIVATE_END).unwrap_or(body);
        text = format!("{}\n", stripped.trim_end());
    }
    let header_re = Regex::new(r"(?s)^---\n(.*?)\n---\n?(.*)$").unwrap();
    let Some(cap) = header_re.captures(&text) else {
        bail!("{}: missing card header", path.display());
    };
    let mut fields = BTreeMap::new();
    for line in cap[1].lines() {
        let Some((raw_k, raw_v)) = line.split_once(':') else {
            bail!(
                "{}: invalid or duplicate header field '{line}'",
                path.display()
            );
        };
        let key = raw_k.trim();
        if key.is_empty() || fields.contains_key(key) {
            bail!(
                "{}: invalid or duplicate header field '{line}'",
                path.display()
            );
        }
        fields.insert(key.to_string(), raw_v.trim().to_string());
    }
    Ok(Card {
        fields,
        path: path.to_path_buf(),
        body: cap[2].to_string(),
        private,
    })
}

pub fn write_card(card: &Card) -> Result<()> {
    let mut unknown: Vec<&str> = card
        .fields
        .keys()
        .map(|s| s.as_str())
        .filter(|k| !FIELDS.contains(k))
        .collect();
    if !unknown.is_empty() {
        unknown.sort_unstable();
        bail!("unknown card fields: {}", unknown.join(", "));
    }
    let mut lines = Vec::new();
    for &key in FIELDS {
        if let Some(v) = card.fields.get(key) {
            if !v.is_empty() {
                lines.push(format!("{key}: {v}"));
            }
        }
    }
    let mut text = format!("---\n{}\n---\n{}", lines.join("\n"), card.body);
    text = format!("{}\n", text.trim_end());
    if card.private {
        text = format!("{PRIVATE_START}{text}{PRIVATE_END}");
    }
    fs::write(&card.path, text)?;
    Ok(())
}

pub fn load_cards(ctx: &CardsCtx) -> Result<BTreeMap<String, Card>> {
    let mut paths = Vec::new();
    if ctx.cards_dir.exists() {
        for entry in fs::read_dir(&ctx.cards_dir)? {
            let p = entry?.path();
            if p.extension().and_then(|e| e.to_str()) == Some("md") {
                paths.push(p);
            }
        }
    }
    paths.sort();
    let mut result = BTreeMap::new();
    for path in paths {
        let card = read_card(&path)?;
        let cid = card.get("id").to_string();
        if result.contains_key(&cid) {
            bail!("duplicate card id {cid}");
        }
        result.insert(cid, card);
    }
    Ok(result)
}

fn valid_id(s: &str) -> bool {
    let bytes = s.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_uppercase()
        && bytes
            .iter()
            .all(|&b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
}

fn valid_issue_num(s: &str) -> bool {
    let bytes = s.as_bytes();
    !bytes.is_empty()
        && (b'1'..=b'9').contains(&bytes[0])
        && bytes[1..].iter().all(|b| b.is_ascii_digit())
}

pub fn check_cards(ctx: &CardsCtx, records: &BTreeMap<String, Card>) -> Vec<String> {
    let mut errors = Vec::new();
    let mut issues: HashMap<String, String> = HashMap::new();
    for (cid, card) in records {
        for field in ["id", "title", "issue", "status"] {
            if card.get(field).is_empty() {
                errors.push(format!("{cid}: missing {field}"));
            }
        }
        let stem = card.path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if !valid_id(cid) || stem != cid {
            errors.push(format!("{cid}: invalid id or filename"));
        }
        let issue = card.get("issue");
        if !valid_issue_num(issue) {
            errors.push(format!("{cid}: issue must be a positive issue number"));
        } else if let Some(prev) = issues.get(issue) {
            errors.push(format!("{cid}: issue #{issue} already has card {prev}"));
        }
        issues.insert(issue.to_string(), cid.clone());
        let status = card.get("status");
        if !STATUSES.contains(&status) {
            let status_repr = if status.is_empty() {
                "None".to_string()
            } else {
                format!("'{status}'")
            };
            errors.push(format!("{cid}: unsupported status {status_repr}"));
        }
        for field in card.fields.keys() {
            if !FIELDS.contains(&field.as_str()) {
                errors.push(format!("{cid}: obsolete header field {field}"));
            }
        }
        if !card.private {
            errors.push(format!("{cid}: issue card needs an outer private block"));
        }
        for raw_entry in card.get("files").split(',') {
            let entry = raw_entry.trim();
            if !entry.is_empty() && !entry.ends_with(" (new)") && !ctx.root.join(entry).exists() {
                errors.push(format!(
                    "{cid}: path does not exist: {entry} (mark intended files '(new)')"
                ));
            }
        }
    }
    errors
}

pub fn write_backlog(ctx: &CardsCtx, records: &BTreeMap<String, Card>) -> Result<()> {
    let mut lines: Vec<String> = vec![
        "# Technical card index".to_string(),
        String::new(),
        "Generated by `cargo xtask re cards list --write-backlog`.".to_string(),
        "GitHub issues are the public to-do list and ownership record. These links locate private technical detail.".to_string(),
        String::new(),
    ];
    let mut sorted: Vec<&Card> = records.values().collect();
    sorted.sort_by_key(|c| c.get("issue").parse::<u64>().unwrap_or(0));
    for card in sorted {
        let issue = card.get("issue");
        let cid = card.get("id");
        let title = card.get("title");
        lines.push(format!(
            "- [#{issue}](https://github.com/sprucey149/openbf/issues/{issue}) [{cid}](cards/private/{cid}.md) \u{2014} {title}"
        ));
    }
    lines.push(String::new());
    lines.push("Historical technical evidence is in `cards/archive/`. An archived task does not claim acceptance or reserve work.".to_string());
    lines.push(
        "Reopen technical scope through its public issue before creating another active card."
            .to_string(),
    );
    lines.push(String::new());
    fs::write(
        ctx.loop_dir.join("BACKLOG.md"),
        format!("{PRIVATE_START}{}{PRIVATE_END}", lines.join("\n")),
    )?;
    Ok(())
}

pub fn new_card_with<F>(
    ctx: &CardsCtx,
    cid: &str,
    issue: i64,
    title: &str,
    gh_view: F,
) -> Result<PathBuf>
where
    F: FnOnce(i64) -> Result<String>,
{
    if !valid_id(cid) {
        bail!("id must contain uppercase letters, digits and hyphens");
    }
    if issue < 1 || title.trim().is_empty() || title.contains('\n') || title.contains('\r') {
        bail!("issue must be positive and title must be one nonempty line");
    }
    fs::create_dir_all(&ctx.cards_dir)?;
    let lock = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(ctx.cards_dir.join(".new.lock"))?;
    lock.lock()?;
    let records = load_cards(ctx)?;
    let issue_s = issue.to_string();
    if records.contains_key(cid) || records.values().any(|c| c.get("issue") == issue_s) {
        bail!("a card already exists for this id or issue");
    }
    let live_json = gh_view(issue)?;
    let live: serde_json::Value = serde_json::from_str(&live_json)?;
    let is_open = live.get("state").and_then(|v| v.as_str()) == Some("OPEN");
    let assigned = live
        .get("assignees")
        .and_then(|v| v.as_array())
        .is_some_and(|arr| {
            arr.iter()
                .any(|a| a.get("login").and_then(|l| l.as_str()) == Some("sprucey149"))
        });
    if !is_open || !assigned {
        bail!("new work requires an open issue assigned to sprucey149");
    }
    fs::create_dir_all(&ctx.cards_dir)?;
    let path = ctx.cards_dir.join(format!("{cid}.md"));
    let mut fields = BTreeMap::new();
    fields.insert("id".to_string(), cid.to_string());
    fields.insert("title".to_string(), title.to_string());
    fields.insert("issue".to_string(), issue_s);
    fields.insert("status".to_string(), "todo".to_string());
    let card = Card {
        fields,
        path: path.clone(),
        body: "\n## Technical scope\n\n## Evidence and acceptance\n\n## Result\n".to_string(),
        private: true,
    };
    let _ = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    write_card(&card)?;
    let all = load_cards(ctx)?;
    write_backlog(ctx, &all)?;
    Ok(path)
}

fn gh_issue_view(issue: i64) -> Result<String> {
    let out = Command::new("gh")
        .args([
            "issue",
            "view",
            &issue.to_string(),
            "--repo",
            "sprucey149/openbf",
            "--json",
            "state,assignees",
        ])
        .output()?;
    if !out.status.success() {
        bail!(
            "gh issue view failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8(out.stdout)?)
}

pub fn run(args: Vec<String>) -> Result<i32> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        println!(
            "Usage: cargo xtask re cards check | list [--write-backlog] | show ID | new ID --issue N --title TEXT"
        );
        return Ok(0);
    }
    let ctx = CardsCtx::default_ctx()?;
    match run_inner(&ctx, &args) {
        Ok(code) => Ok(code),
        Err(e) => {
            eprintln!("cards: {e}");
            Ok(1)
        }
    }
}

fn run_inner(ctx: &CardsCtx, args: &[String]) -> Result<i32> {
    match args[0].as_str() {
        "new" => {
            let mut id: Option<String> = None;
            let mut issue: Option<i64> = None;
            let mut title: Option<String> = None;
            let mut i = 1usize;
            while i < args.len() {
                match args[i].as_str() {
                    "--issue" => {
                        i += 1;
                        issue = Some(args[i].parse()?);
                    }
                    "--title" => {
                        i += 1;
                        title = Some(args[i].clone());
                    }
                    other if id.is_none() => id = Some(other.to_string()),
                    other => bail!("unknown argument: {other}"),
                }
                i += 1;
            }
            let path = new_card_with(
                ctx,
                id.as_deref().ok_or_else(|| anyhow::anyhow!("missing ID"))?,
                issue.ok_or_else(|| anyhow::anyhow!("missing --issue"))?,
                title
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("missing --title"))?,
                gh_issue_view,
            )?;
            println!("{}", path.display());
            Ok(0)
        }
        "check" => {
            let records = load_cards(ctx)?;
            let errors = check_cards(ctx, &records);
            if errors.is_empty() {
                println!("{} cards, 0 problems, 0 path warnings", records.len());
                Ok(0)
            } else {
                println!("{}", errors.join("\n"));
                Ok(1)
            }
        }
        "show" => {
            let id = args
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("missing card ID"))?;
            let records = load_cards(ctx)?;
            let path = if let Some(c) = records.get(id) {
                c.path.clone()
            } else {
                if !valid_id(id) {
                    bail!("invalid card id");
                }
                ctx.loop_dir.join("cards/archive").join(format!("{id}.md"))
            };
            print!("{}", fs::read_to_string(path)?);
            Ok(0)
        }
        "list" => {
            let write_bl = args[1..].iter().any(|a| a == "--write-backlog");
            let records = load_cards(ctx)?;
            let mut sorted: Vec<&Card> = records.values().collect();
            sorted.sort_by_key(|c| c.get("issue").parse::<u64>().unwrap_or(0));
            for card in sorted {
                println!(
                    "{}  #{}  {}  {}",
                    card.get("id"),
                    card.get("issue"),
                    card.get("status"),
                    card.get("title")
                );
            }
            if write_bl {
                write_backlog(ctx, &records)?;
            }
            Ok(0)
        }
        other => bail!("unknown cards subcommand: {other}"),
    }
}
