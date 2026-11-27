//! `beeust install` / `beeust uninstall`: register the MCP server and the
//! usage skill with every agent harness found on this machine.
//!
//! Safety rules: only harnesses whose config folder already exists are
//! touched; every config file is backed up once (`<file>.beeust-backup`)
//! before its first change; TOML is only appended to, never rewritten; JSON
//! files that can't be parsed as plain JSON (e.g. with comments) are skipped
//! with manual instructions. `--dry-run` prints the plan and changes nothing.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};

use crate::SKILL_MD;
use crate::native_host;

const NAME: &str = "beeust";
const SKILL_DIR: &str = "beeust-computer-use";

#[derive(Clone, Copy, PartialEq)]
enum Mcp {
    /// `claude mcp add/remove` CLI.
    ClaudeCli,
    /// Append/remove a `[mcp_servers.beeust]` table in config.toml.
    CodexToml,
    /// JSON object `<key>.beeust = <entry>`.
    Json { key: &'static str, style: JsonStyle },
}

#[derive(Clone, Copy, PartialEq)]
enum JsonStyle {
    /// {"command": "...", "args": []}  (Cursor, Gemini CLI)
    Plain,
    /// {"type": "stdio", "command": "...", "args": []}  (VS Code)
    VsCode,
    /// {"type": "local", "command": ["..."], "enabled": true}  (opencode)
    OpenCode,
}

struct Harness {
    id: &'static str,
    name: &'static str,
    /// Exists ⇒ the harness is installed.
    detect: PathBuf,
    config: PathBuf,
    mcp: Mcp,
    /// Where it reads personal skills; None if it has no skills support.
    skills: Option<PathBuf>,
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

fn xdg_config() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".config"))
}

fn harnesses() -> Vec<Harness> {
    let h = home();
    let opencode_dir = xdg_config().join("opencode");
    // opencode reads both; prefer the plain-JSON one.
    let opencode_cfg = ["opencode.json", "opencode.jsonc"]
        .iter()
        .map(|f| opencode_dir.join(f))
        .find(|p| p.exists())
        .unwrap_or_else(|| opencode_dir.join("opencode.json"));
    vec![
        Harness {
            id: "claude-code",
            name: "Claude Code",
            detect: h.join(".claude"),
            config: h.join(".claude.json"),
            mcp: Mcp::ClaudeCli,
            skills: Some(h.join(".claude/skills")),
        },
        Harness {
            id: "codex",
            name: "Codex",
            detect: h.join(".codex"),
            config: h.join(".codex/config.toml"),
            mcp: Mcp::CodexToml,
            skills: Some(h.join(".codex/skills")),
        },
        Harness {
            id: "cursor",
            name: "Cursor",
            detect: h.join(".cursor"),
            config: h.join(".cursor/mcp.json"),
            mcp: Mcp::Json { key: "mcpServers", style: JsonStyle::Plain },
            skills: Some(h.join(".cursor/skills")),
        },
        Harness {
            id: "gemini",
            name: "Gemini CLI",
            detect: h.join(".gemini"),
            config: h.join(".gemini/settings.json"),
            mcp: Mcp::Json { key: "mcpServers", style: JsonStyle::Plain },
            skills: Some(h.join(".gemini/skills")),
        },
        Harness {
            id: "opencode",
            name: "opencode",
            detect: opencode_dir.clone(),
            config: opencode_cfg,
            mcp: Mcp::Json { key: "mcp", style: JsonStyle::OpenCode },
            skills: Some(opencode_dir.join("skills")),
        },
        Harness {
            id: "vscode",
            name: "VS Code (Copilot)",
            detect: xdg_config().join("Code/User"),
            config: xdg_config().join("Code/User/mcp.json"),
            mcp: Mcp::Json { key: "servers", style: JsonStyle::VsCode },
            // VS Code reads personal skills from both ~/.copilot/skills and
            // ~/.claude/skills; use the shared one so it never sees two copies.
            skills: Some(h.join(".claude/skills")),
        },
    ]
}

pub struct Opts {
    pub dry_run: bool,
    pub only: Option<Vec<String>>,
    pub uninstall: bool,
}

pub fn parse_args(args: &[String]) -> Result<Opts> {
    let mut o = Opts { dry_run: false, only: None, uninstall: false };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dry-run" | "-n" => o.dry_run = true,
            "--only" => {
                let v = it.next().context("--only needs a comma-separated list")?;
                o.only = Some(v.split(',').map(|s| s.trim().to_owned()).collect());
            }
            "-h" | "--help" => {
                println!(
                    "usage: beeust install|uninstall [--dry-run] [--only {}]",
                    harnesses()
                        .iter()
                        .map(|h| h.id)
                        .chain(native_host::browsers().iter().map(|b| b.id))
                        .collect::<Vec<_>>()
                        .join(",")
                );
                std::process::exit(0);
            }
            x => bail!("unknown option {x}"),
        }
    }
    Ok(o)
}

pub fn run(o: Opts) -> Result<()> {
    let bin = std::env::current_exe()?.canonicalize()?;
    let bin = bin.to_str().context("binary path isn't UTF-8")?.to_owned();
    let all = harnesses();
    if let Some(only) = &o.only {
        let browsers = native_host::browsers();
        for id in only {
            if !all.iter().any(|h| h.id == id) && !browsers.iter().any(|b| b.id == id) {
                bail!("unknown harness or browser {id}");
            }
        }
    }
    let verb = if o.uninstall { "Uninstalling" } else { "Installing" };
    println!("{verb} Beeust{} (server: {bin})\n", if o.dry_run { " [dry run, nothing will change]" } else { "" });
    let mut failures = 0;
    for h in &all {
        if o.only.as_ref().is_some_and(|only| !only.iter().any(|i| i == h.id)) {
            continue;
        }
        if !h.detect.exists() {
            println!("· {:<18} not installed, skipped", h.name);
            continue;
        }
        println!("● {}", h.name);
        let mcp = if o.uninstall { remove_mcp(h, o.dry_run) } else { add_mcp(h, &bin, o.dry_run) };
        report("MCP server", mcp, &mut failures);
        if let Some(dir) = &h.skills {
            let skill = if o.uninstall {
                if skill_still_wanted(dir, h.id, &all, &bin) {
                    Ok(format!("kept at {} — another connected app shares it", dir.display()))
                } else {
                    remove_skill(dir, o.dry_run)
                }
            } else {
                add_skill(dir, o.dry_run)
            };
            report("skill", skill, &mut failures);
        }
    }
    // Browsers: let the Beeust browser extension reach this binary.
    let browsers = native_host::browsers();
    let mut any_browser = false;
    let mut registered = false;
    for b in &browsers {
        if o.only.as_ref().is_some_and(|only| !only.iter().any(|i| i == b.id)) {
            continue;
        }
        if !any_browser {
            println!("\nBrowsers (for the Beeust browser extension)");
            any_browser = true;
        }
        if !b.detect_exists() {
            println!("· {:<18} not installed, skipped", b.name);
            continue;
        }
        println!("● {}", b.name);
        let r = native_host::apply(b, &bin, o.uninstall, o.dry_run);
        registered |= r.is_ok();
        report("native host", r, &mut failures);
    }
    println!();
    if failures > 0 {
        println!("{failures} step(s) need attention (see above).");
    }
    if !o.uninstall && !o.dry_run {
        println!("Restart your agent apps so they pick up Beeust.");
        if registered {
            println!("Then install the Beeust browser extension in your browser and restart it.");
        }
    }
    Ok(())
}

fn report(what: &str, r: Result<String>, failures: &mut u32) {
    match r {
        Ok(msg) => println!("    {what:<11} {msg}"),
        Err(e) => {
            *failures += 1;
            println!("    {what:<11} ✗ {e:#}");
        }
    }
}

// ---------------------------------------------------------------- status

/// Where Beeust stands in one harness. Printed by `beeust status --json`
/// and read by Beeust Settings.
#[derive(serde::Serialize)]
pub struct Status {
    pub id: &'static str,
    pub name: &'static str,
    pub installed: bool,
    /// "registered" | "other-path" | "missing" | "error"
    pub mcp: &'static str,
    pub mcp_detail: String,
    pub skill: bool,
    pub config: String,
    pub skill_path: Option<String>,
}

/// True if some OTHER installed, still-MCP-registered harness also points at
/// `dir` as its skill folder (e.g. VS Code reads Claude Code's, so agents
/// don't see the skill twice) — meaning uninstalling `excluding_id` must not
/// delete it out from under that other, still-connected tool.
fn skill_still_wanted(dir: &Path, excluding_id: &str, all: &[Harness], bin: &str) -> bool {
    all.iter().any(|other| {
        other.id != excluding_id
            && other.skills.as_deref() == Some(dir)
            && other.detect.exists()
            && mcp_status(other, bin).0 == "registered"
    })
}

fn mcp_status(h: &Harness, bin: &str) -> (&'static str, String) {
    let found = |cmd: Option<String>| match cmd {
        Some(c) if c == bin => ("registered", c),
        Some(c) => ("other-path", c),
        None => ("missing", String::new()),
    };
    match h.mcp {
        Mcp::ClaudeCli => match Command::new("claude").args(["mcp", "get", NAME]).output() {
            Err(_) => ("error", "claude CLI not found".into()),
            Ok(o) if !o.status.success() => ("missing", String::new()),
            Ok(o) => {
                let text = String::from_utf8_lossy(&o.stdout).to_string();
                let cmd = text.lines().find_map(|l| l.trim().strip_prefix("Command:")).map(|c| c.trim().to_owned());
                found(cmd.or(Some(text)))
            }
        },
        Mcp::CodexToml => {
            let text = std::fs::read_to_string(&h.config).unwrap_or_default();
            let Some(start) = text.lines().position(|l| l.trim() == format!("[mcp_servers.{NAME}]")) else {
                return ("missing", String::new());
            };
            let cmd = text
                .lines()
                .skip(start + 1)
                .take_while(|l| !l.trim_start().starts_with('['))
                .find_map(|l| l.trim().strip_prefix("command").map(|r| r.trim_start_matches([' ', '=']).trim().to_owned()))
                .and_then(|v| serde_json::from_str::<String>(&v).ok());
            found(cmd.or(Some("?".into())))
        }
        Mcp::Json { key, .. } => match read_json(&h.config) {
            Err(e) => ("error", format!("{e:#}")),
            Ok(m) => {
                let entry = m.get(key).and_then(|s| s.get(NAME));
                let cmd = entry.map(|e| match &e["command"] {
                    Value::String(c) => c.clone(),
                    Value::Array(a) => a.first().and_then(Value::as_str).unwrap_or("?").to_owned(),
                    _ => "?".into(),
                });
                found(cmd)
            }
        },
    }
}

pub fn status() -> Result<Vec<Status>> {
    let bin = std::env::current_exe()?.canonicalize()?.to_string_lossy().into_owned();
    Ok(harnesses()
        .into_iter()
        .map(|h| {
            let installed = h.detect.exists();
            let (mcp, mcp_detail) = if installed { mcp_status(&h, &bin) } else { ("missing", String::new()) };
            let skill_path = h.skills.as_ref().map(|d| d.join(SKILL_DIR).join("SKILL.md"));
            Status {
                id: h.id,
                name: h.name,
                installed,
                mcp,
                mcp_detail,
                skill: skill_path.as_ref().is_some_and(|p| p.exists()),
                config: h.config.display().to_string(),
                skill_path: skill_path.map(|p| p.display().to_string()),
            }
        })
        .collect())
}

pub fn print_status(json: bool) -> Result<()> {
    let all = status()?;
    if json {
        let bin = std::env::current_exe()?.canonicalize()?.to_string_lossy().into_owned();
        println!("{}", serde_json::to_string_pretty(&json!({ "server": bin, "harnesses": all }))?);
        return Ok(());
    }
    for s in &all {
        if !s.installed {
            println!("· {:<18} not installed", s.name);
            continue;
        }
        let mcp = match s.mcp {
            "registered" => "MCP ✓".to_owned(),
            "other-path" => format!("MCP points elsewhere ({})", s.mcp_detail),
            "error" => format!("MCP ? ({})", s.mcp_detail),
            _ => "MCP ✗".to_owned(),
        };
        println!("● {:<18} {mcp:<10} skill {}   {}", s.name, if s.skill { "✓" } else { "✗" }, s.config);
    }
    let bin = std::env::current_exe()?.canonicalize()?.to_string_lossy().into_owned();
    println!();
    for b in native_host::browsers() {
        println!("{}", native_host::status_line(&b, &bin));
    }
    Ok(())
}

// ---------------------------------------------------------------- skills

fn add_skill(dir: &Path, dry: bool) -> Result<String> {
    let path = dir.join(SKILL_DIR).join("SKILL.md");
    if std::fs::read_to_string(&path).is_ok_and(|s| s == SKILL_MD) {
        return Ok(format!("up to date ({})", path.display()));
    }
    if !dry {
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(&path, SKILL_MD)?;
    }
    Ok(format!("{} {}", if dry { "would write" } else { "written to" }, path.display()))
}

fn remove_skill(dir: &Path, dry: bool) -> Result<String> {
    let d = dir.join(SKILL_DIR);
    if !d.exists() {
        return Ok("not installed".into());
    }
    // Only remove what we installed: the folder must hold just our SKILL.md.
    let entries: Vec<_> = std::fs::read_dir(&d)?.filter_map(|e| e.ok()).map(|e| e.file_name()).collect();
    if entries.len() != 1 || entries[0] != "SKILL.md" {
        bail!("{} has other files; remove it yourself", d.display());
    }
    if !dry {
        std::fs::remove_dir_all(&d)?;
    }
    Ok(format!("{} {}", if dry { "would remove" } else { "removed" }, d.display()))
}

// ---------------------------------------------------------------- MCP config

fn backup(path: &Path, dry: bool) -> Result<()> {
    let b = PathBuf::from(format!("{}.beeust-backup", path.display()));
    if !dry && path.exists() && !b.exists() {
        std::fs::copy(path, &b).with_context(|| format!("backing up {}", path.display()))?;
    }
    Ok(())
}

fn entry(style: JsonStyle, bin: &str) -> Value {
    match style {
        JsonStyle::Plain => json!({ "command": bin, "args": [] }),
        JsonStyle::VsCode => json!({ "type": "stdio", "command": bin, "args": [] }),
        JsonStyle::OpenCode => json!({ "type": "local", "command": [bin], "enabled": true }),
    }
}

fn read_json(path: &Path) -> Result<Map<String, Value>> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => bail!("{} isn't a JSON object", path.display()),
        Err(_) => bail!(
            "{} isn't plain JSON (comments?), so it was left untouched",
            path.display()
        ),
    }
}

fn write_json(path: &Path, m: &Map<String, Value>) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut text = serde_json::to_string_pretty(m)?;
    text.push('\n');
    let tmp = PathBuf::from(format!("{}.beeust-tmp", path.display()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Formats for `beeust config`, for agent apps Beeust can't set up itself.
pub const CONFIG_FORMATS: &[(&str, &str)] = &[
    ("json", "mcpServers JSON (Claude Desktop, Cursor, Windsurf, Cline, most apps)"),
    ("vscode", "VS Code style \"servers\" JSON"),
    ("opencode", "opencode \"mcp\" JSON"),
    ("toml", "Codex style TOML"),
    ("command", "just the command to run (stdio, no arguments)"),
];

/// The manual-setup snippet for one format (see CONFIG_FORMATS).
pub fn config_snippet(format: &str, bin: &str) -> Result<String> {
    let wrap = |key: &str, style| {
        let mut text = serde_json::to_string_pretty(&json!({ key: { NAME: entry(style, bin) } })).unwrap();
        text.push('\n');
        text
    };
    Ok(match format {
        "json" => wrap("mcpServers", JsonStyle::Plain),
        "vscode" => wrap("servers", JsonStyle::VsCode),
        "opencode" => wrap("mcp", JsonStyle::OpenCode),
        "toml" => codex_table(bin).trim_start().to_owned(),
        "command" => format!("{bin}\n"),
        x => bail!(
            "unknown format {x} (one of {})",
            CONFIG_FORMATS.iter().map(|f| f.0).collect::<Vec<_>>().join(", ")
        ),
    })
}

/// `beeust config [--format F] [--skill]`: print setup for any other MCP client.
pub fn print_config(args: &[String]) -> Result<()> {
    let mut format = "json".to_owned();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--format" | "-f" => format = it.next().context("--format needs a value")?.clone(),
            "--skill" => {
                print!("{SKILL_MD}");
                return Ok(());
            }
            "-h" | "--help" => {
                println!("usage: beeust config [--format FORMAT] [--skill]\n\nFormats:");
                for (f, d) in CONFIG_FORMATS {
                    println!("  {f:<9} {d}");
                }
                println!("\n--skill prints the usage guide (SKILL.md) to give the agent.");
                return Ok(());
            }
            x => bail!("unknown option {x}"),
        }
    }
    let bin = std::env::current_exe()?.canonicalize()?;
    print!("{}", config_snippet(&format, bin.to_str().context("binary path isn't UTF-8")?)?);
    Ok(())
}

fn codex_table(bin: &str) -> String {
    format!("\n[mcp_servers.{NAME}]\ncommand = {}\nargs = []\n", serde_json::to_string(bin).unwrap())
}

/// `text` without the `[mcp_servers.beeust]` table (which runs until the next
/// table header or end of file); None if it isn't there.
fn remove_codex_table(text: &str) -> Option<String> {
    let header = format!("[mcp_servers.{NAME}]");
    let start = text.lines().scan(0, |pos, l| {
        let here = *pos;
        *pos += l.len() + 1;
        Some((here, l))
    }).find(|(_, l)| l.trim() == header)?.0;
    let after = start + header.len();
    let end = text[after..].find("\n[").map(|i| after + i + 1).unwrap_or(text.len());
    let mut new = String::with_capacity(text.len());
    new.push_str(text[..start].trim_end_matches('\n'));
    new.push('\n');
    if end < text.len() {
        new.push('\n');
        new.push_str(&text[end..]);
    }
    Some(new)
}

fn add_mcp(h: &Harness, bin: &str, dry: bool) -> Result<String> {
    match h.mcp {
        Mcp::ClaudeCli => {
            let current = Command::new("claude").args(["mcp", "get", NAME]).output();
            let Ok(out) = current else {
                bail!("`claude` CLI not found; run: claude mcp add --scope user {NAME} -- {bin}");
            };
            let text = String::from_utf8_lossy(&out.stdout);
            if out.status.success() && text.contains(bin) {
                return Ok("already registered".into());
            }
            if dry {
                return Ok(format!("would run: claude mcp add --scope user {NAME} -- {bin}"));
            }
            if out.status.success() {
                // Registered with a different path: replace it.
                let _ = Command::new("claude").args(["mcp", "remove", "--scope", "user", NAME]).output();
            }
            let st = Command::new("claude")
                .args(["mcp", "add", "--scope", "user", NAME, "--", bin])
                .output()?;
            if !st.status.success() {
                bail!("claude mcp add failed: {}", String::from_utf8_lossy(&st.stderr).trim());
            }
            Ok("registered (user scope)".into())
        }
        Mcp::CodexToml => {
            let text = std::fs::read_to_string(&h.config).unwrap_or_default();
            let header = format!("[mcp_servers.{NAME}]");
            if text.lines().any(|l| l.trim() == header) {
                if text.contains(&serde_json::to_string(bin)?) {
                    return Ok("already registered".into());
                }
                bail!("{} already has {header} with another command; edit it to `command = \"{bin}\"`", h.config.display());
            }
            if !dry {
                backup(&h.config, dry)?;
                use std::io::Write;
                let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&h.config)?;
                f.write_all(codex_table(bin).as_bytes())?;
            }
            Ok(format!("{} {header} to {}", if dry { "would append" } else { "appended" }, h.config.display()))
        }
        Mcp::Json { key, style } => {
            let mut m = read_json(&h.config).map_err(|e| {
                e.context(format!("add manually under \"{key}\": \"{NAME}\": {}", entry(style, bin)))
            })?;
            let want = entry(style, bin);
            let servers = m.entry(key).or_insert_with(|| Value::Object(Map::new()));
            let Value::Object(servers) = servers else { bail!("\"{key}\" in {} isn't an object", h.config.display()) };
            if servers.get(NAME) == Some(&want) {
                return Ok("already registered".into());
            }
            servers.insert(NAME.into(), want);
            if !dry {
                backup(&h.config, dry)?;
                write_json(&h.config, &m)?;
            }
            Ok(format!("{} \"{key}\".{NAME} in {}", if dry { "would set" } else { "set" }, h.config.display()))
        }
    }
}

fn remove_mcp(h: &Harness, dry: bool) -> Result<String> {
    match h.mcp {
        Mcp::ClaudeCli => {
            let Ok(out) = Command::new("claude").args(["mcp", "get", NAME]).output() else {
                bail!("`claude` CLI not found; run: claude mcp remove --scope user {NAME}");
            };
            if !out.status.success() {
                return Ok("not registered".into());
            }
            if !dry {
                Command::new("claude").args(["mcp", "remove", "--scope", "user", NAME]).output()?;
            }
            Ok(if dry { "would run: claude mcp remove --scope user beeust".into() } else { "removed".into() })
        }
        Mcp::CodexToml => {
            let text = std::fs::read_to_string(&h.config).unwrap_or_default();
            let header = format!("[mcp_servers.{NAME}]");
            let Some(new) = remove_codex_table(&text) else { return Ok("not registered".into()) };
            if !dry {
                backup(&h.config, dry)?;
                std::fs::write(&h.config, new)?;
            }
            Ok(format!("{} {header} from {}", if dry { "would remove" } else { "removed" }, h.config.display()))
        }
        Mcp::Json { key, .. } => {
            let mut m = read_json(&h.config)?;
            let removed = m.get_mut(key).and_then(Value::as_object_mut).and_then(|s| s.remove(NAME)).is_some();
            if !removed {
                return Ok("not registered".into());
            }
            if !dry {
                backup(&h.config, dry)?;
                write_json(&h.config, &m)?;
            }
            Ok(format!("{} \"{key}\".{NAME} from {}", if dry { "would remove" } else { "removed" }, h.config.display()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_table_round_trip_leaves_other_tables_alone() {
        let original = "model = \"x\"\n\n[mcp_servers.paper]\ncommand = \"/p\"\nargs = [\"mcp\"]\n";
        let added = format!("{original}{}", codex_table("/opt/beeust"));
        assert!(added.contains("[mcp_servers.beeust]\ncommand = \"/opt/beeust\""));
        // At the end of the file: restores the original exactly.
        assert_eq!(remove_codex_table(&added).unwrap(), original);
        // Between tables: neighbours survive.
        let middle = format!("{added}\n[other]\nk = 1\n");
        let out = remove_codex_table(&middle).unwrap();
        assert!(!out.contains("beeust"), "{out}");
        assert!(out.contains("[mcp_servers.paper]\ncommand = \"/p\"") && out.contains("[other]\nk = 1"));
        assert!(remove_codex_table(original).is_none());
    }

    #[test]
    fn config_snippets_parse() {
        for (f, _) in CONFIG_FORMATS {
            let text = config_snippet(f, "/opt/beeust").unwrap();
            assert!(text.contains("/opt/beeust"), "{f}");
            if !matches!(*f, "toml" | "command") {
                serde_json::from_str::<Value>(&text).unwrap();
            }
        }
        assert!(config_snippet("nope", "x").is_err());
    }

    #[test]
    fn skill_has_frontmatter_name() {
        assert!(SKILL_MD.starts_with("---\nname: beeust-computer-use\n"));
    }

    /// Two tools sharing one skill folder (as Claude Code and VS Code do):
    /// uninstalling one must not delete it while the other is still
    /// registered, in either direction — and must delete it once nothing
    /// connected shares it any more.
    #[test]
    fn shared_skill_kept_while_sibling_still_connected() {
        let dir = std::env::temp_dir().join(format!("beeust-skill-test-{}-{}", std::process::id(), line!()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = "/opt/beeust";
        let shared = dir.join("skills");

        let make = |id: &'static str, registered: bool| {
            let config = dir.join(format!("{id}.json"));
            let body = if registered {
                serde_json::json!({"mcpServers": {NAME: {"command": bin, "args": []}}})
            } else {
                serde_json::json!({"mcpServers": {}})
            };
            std::fs::write(&config, serde_json::to_vec(&body).unwrap()).unwrap();
            Harness {
                id,
                name: id,
                detect: dir.clone(), // "installed": the dir exists
                config,
                mcp: Mcp::Json { key: "mcpServers", style: JsonStyle::Plain },
                skills: Some(shared.clone()),
            }
        };

        // Both share `shared` and both are registered: removing "a"'s own
        // MCP entry must not delete it, because "b" still uses it.
        let both_on = vec![make("a", true), make("b", true)];
        assert!(skill_still_wanted(&shared, "a", &both_on, bin));
        assert!(skill_still_wanted(&shared, "b", &both_on, bin)); // symmetric

        // "b" already disconnected: nothing else needs it, safe to delete.
        let b_off = vec![make("a", true), make("b", false)];
        assert!(!skill_still_wanted(&shared, "a", &b_off, bin));

        std::fs::remove_dir_all(&dir).ok();
    }
}
