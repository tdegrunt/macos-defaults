use anyhow::{Context, Result, bail};
use plist::{Dictionary, Value};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::Cursor,
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Deserialize)]
struct Setting {
    key: String,
    label: String,
    #[serde(default)]
    kind: Kind,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    #[default]
    Plain,
    Boolean,
    FinderView,
    RepeatRate,
}

#[derive(Deserialize)]
struct DomainInfo {
    name: String,
    id: String,
    settings: Vec<Setting>,
}

#[derive(Deserialize)]
struct CatalogFile {
    domains: Vec<DomainInfo>,
}

static CATALOG: LazyLock<Vec<DomainInfo>> = LazyLock::new(|| {
    let catalog: CatalogFile =
        toml::from_str(include_str!("../catalog.toml")).expect("embedded catalog.toml is invalid");
    validate_catalog(&catalog.domains).expect("embedded catalog.toml failed validation");
    catalog.domains
});

fn validate_catalog(catalog: &[DomainInfo]) -> Result<()> {
    let mut keys = BTreeSet::new();
    for domain in catalog {
        if domain.name.trim().is_empty() || !valid_domain_id(&domain.id) {
            bail!("invalid catalog domain `{}`", domain.id);
        }
        for setting in &domain.settings {
            if setting.key.is_empty() || setting.label.trim().is_empty() {
                bail!("invalid setting in catalog domain `{}`", domain.id);
            }
            if !keys.insert((domain.id.as_str(), setting.key.as_str())) {
                bail!("duplicate catalog key `{}:{}`", domain.id, setting.key);
            }
        }
    }
    Ok(())
}

type Snapshot = BTreeMap<String, Dictionary>;

fn main() {
    if let Err(error) = run(env::args().skip(1).collect()) {
        eprintln!("macos-defaults: {error:#}");
        std::process::exit(1);
    }
}

fn run(args: Vec<String>) -> Result<()> {
    match args.as_slice() {
        [] => print_help(),
        [s] if s == "--help" || s == "-h" => print_help(),
        [s] if s == "--version" || s == "-V" => println!("macos-defaults {VERSION}"),
        [s] if s.eq_ignore_ascii_case("domains") => list_domains()?,
        [s] if s.eq_ignore_ascii_case("list") => compare(&default_snapshot_path())?,
        [s, flag, path] if s.eq_ignore_ascii_case("list") && flag == "--baseline" => {
            compare(Path::new(path))?
        }
        [s] if s.eq_ignore_ascii_case("snapshot") => write_snapshot(&default_snapshot_path())?,
        [s, path] if s.eq_ignore_ascii_case("snapshot") => write_snapshot(Path::new(path))?,
        [s] if s.eq_ignore_ascii_case("compare") => compare(&default_snapshot_path())?,
        [s, path] if s.eq_ignore_ascii_case("compare") => compare(Path::new(path))?,
        [domain, action] if action.eq_ignore_ascii_case("list") => list_domain(domain)?,
        _ => bail!("invalid arguments; run `macos-defaults --help`"),
    }
    Ok(())
}

fn print_help() {
    println!(
        "Friendly macOS defaults inspector\n\nUSAGE:\n  macos-defaults domains\n  macos-defaults <DOMAIN> list\n  macos-defaults snapshot [FILE]\n  macos-defaults list [--baseline FILE]\n  macos-defaults compare [FILE]\n\nThe default snapshot is {}",
        default_snapshot_path().display()
    );
}

fn default_snapshot_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("macos-defaults")
        .join("baseline.plist")
}

fn command_output(program: &str, args: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("could not run {program}"))?;
    if !output.status.success() {
        bail!(
            "{} failed: {}",
            program,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}

fn domain_ids() -> Result<Vec<String>> {
    let output = command_output("defaults", &["domains"])?;
    let mut ids: Vec<_> = String::from_utf8_lossy(&output)
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    ids.sort_by_key(|id| friendly_domain(id).to_lowercase());
    ids.dedup();
    Ok(ids)
}

fn read_domain(id: &str) -> Result<Dictionary> {
    if !valid_domain_id(id) {
        bail!("refusing malformed domain identifier `{id}`");
    }
    let bytes = command_output("defaults", &["export", id, "-"])?;
    match Value::from_reader(Cursor::new(bytes)).context("invalid plist returned by defaults")? {
        Value::Dictionary(d) => Ok(d),
        _ => bail!("domain {id} did not contain a dictionary"),
    }
}

fn valid_domain_id(id: &str) -> bool {
    !id.is_empty()
        && (id.contains('.') || matches!(id, "NSGlobalDomain" | "kCFPreferencesAnyApplication"))
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

fn capture() -> Result<Snapshot> {
    let mut snapshot = Snapshot::new();
    for id in domain_ids()? {
        if let Ok(values) = read_domain(&id) {
            snapshot.insert(id, values);
        }
    }
    // Public domain spellings are not always returned by `defaults domains`.
    for id in CATALOG
        .iter()
        .map(|info| info.id.as_str())
        .collect::<BTreeSet<_>>()
    {
        if !snapshot.contains_key(id)
            && let Ok(values) = read_domain(id)
        {
            snapshot.insert(id.into(), values);
        }
    }
    Ok(snapshot)
}

fn write_snapshot(path: &Path) -> Result<()> {
    let snapshot = capture()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let root: Dictionary = snapshot
        .into_iter()
        .map(|(id, values)| (id, Value::Dictionary(values)))
        .collect();
    plist::to_file_xml(path, &Value::Dictionary(root))
        .with_context(|| format!("could not write {}", path.display()))?;
    println!("Snapshot saved to {}", path.display());
    Ok(())
}

fn load_snapshot(path: &Path) -> Result<Snapshot> {
    let value = Value::from_file(path).with_context(|| {
        format!(
            "could not read baseline {}; create it on a clean install with `macos-defaults snapshot`",
            path.display()
        )
    })?;
    let Value::Dictionary(root) = value else {
        bail!("baseline root is not a dictionary")
    };
    root.into_iter()
        .map(|(id, value)| match value {
            Value::Dictionary(values) => Ok((id, values)),
            _ => bail!("baseline domain {id} is not a dictionary"),
        })
        .collect()
}

fn list_domains() -> Result<()> {
    for id in domain_ids()? {
        println!("{:<32}  {}", friendly_domain(&id), id);
    }
    Ok(())
}

fn list_domain(query: &str) -> Result<()> {
    let id = resolve_domain(query)?;
    let values = read_domain(&id)?;
    println!("{} ({id})", friendly_domain(&id));
    for key in ordered_keys(&id, &values) {
        let value = &values[&key];
        println!(
            "  • {}: {}",
            setting_label(&id, &key),
            format_value(&id, &key, value)
        );
    }
    Ok(())
}

fn compare(path: &Path) -> Result<()> {
    let baseline = load_snapshot(path)?;
    let current = capture()?;
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut total = 0;
    // Defaults databases contain caches, timestamps, telemetry, and window
    // state. Only catalogued preference keys are user customizations; treating
    // every plist key as one produces a different result on every invocation.
    for info in CATALOG.iter().filter(|info| !info.settings.is_empty()) {
        let id = info.id.to_string();
        let old = baseline.get(&id);
        let new = current.get(&id);
        let mut changes = Vec::new();
        for key in info.settings.iter().map(|setting| setting.key.to_string()) {
            let before = old.and_then(|d| d.get(&key));
            let after = new.and_then(|d| d.get(&key));
            if before == after {
                continue;
            }
            let rendered = match after {
                Some(value) => format_value(&id, &key, value),
                None => "removed".into(),
            };
            changes.push(format!("  • {}: {rendered}", setting_label(&id, &key)));
        }
        if !changes.is_empty() {
            total += changes.len();
            groups.entry(info.name.clone()).or_default().extend(changes);
        }
    }
    for (name, changes) in groups {
        println!("- {name}\n{}\n", changes.join("\n"));
    }
    println!("Total customizations: {total}");
    Ok(())
}

fn ordered_keys(id: &str, values: &Dictionary) -> Vec<String> {
    let known: Vec<_> = CATALOG
        .iter()
        .filter(|info| info.id == id)
        .flat_map(|info| info.settings.iter())
        .filter(|s| values.contains_key(&s.key))
        .map(|s| s.key.to_string())
        .collect();
    let known_set: BTreeSet<_> = known.iter().cloned().collect();
    known
        .into_iter()
        .chain(values.keys().filter(|k| !known_set.contains(*k)).cloned())
        .collect()
}

fn resolve_domain(query: &str) -> Result<String> {
    if let Some(info) = CATALOG
        .iter()
        .find(|d| d.name.eq_ignore_ascii_case(query) || d.id.eq_ignore_ascii_case(query))
    {
        return Ok(info.id.clone());
    }
    domain_ids()?
        .into_iter()
        .find(|id| id.eq_ignore_ascii_case(query))
        .with_context(|| format!("unknown domain `{query}`; run `macos-defaults domains`"))
}

fn domain_info(id: &str) -> Option<&'static DomainInfo> {
    CATALOG.iter().find(|d| d.id == id)
}

fn friendly_domain(id: &str) -> String {
    if id == "NSGlobalDomain" || id == ".GlobalPreferences" || id == ".GlobalPreferences_m" {
        return "Global macOS Settings".into();
    }
    if let Some(info) = domain_info(id) {
        return info.name.clone();
    }
    id.strip_prefix("com.apple.")
        .or_else(|| id.strip_prefix("com."))
        .or_else(|| id.strip_prefix("org."))
        .or_else(|| id.strip_prefix("net."))
        .unwrap_or(id)
        .replace(['.', '-', '_'], " ")
        .split_whitespace()
        .map(title_case)
        .collect::<Vec<_>>()
        .join(" ")
}

fn setting(id: &str, key: &str) -> Option<Setting> {
    CATALOG
        .iter()
        .filter(|info| info.id == id)
        .flat_map(|info| info.settings.iter())
        .find(|s| s.key == key)
        .cloned()
}

fn setting_label(id: &str, key: &str) -> String {
    setting(id, key)
        .map(|s| s.label)
        .unwrap_or_else(|| humanize_key(key))
}

fn humanize_key(key: &str) -> String {
    let mut out = String::new();
    for (i, ch) in key.chars().enumerate() {
        if ch == '-' || ch == '_' {
            out.push(' ');
        } else if i > 0 && ch.is_uppercase() && !out.ends_with(' ') {
            out.push(' ');
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(if i == 0 { ch.to_ascii_uppercase() } else { ch });
        }
    }
    out
}

fn title_case(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default()
}

fn format_value(id: &str, key: &str, value: &Value) -> String {
    let kind = setting(id, key).map(|s| s.kind).unwrap_or(Kind::Plain);
    match (kind, value) {
        (Kind::Boolean, Value::Boolean(v)) => if *v { "enabled" } else { "disabled" }.into(),
        (Kind::Boolean, Value::Integer(v)) => if v.as_signed().unwrap_or(0) != 0 {
            "enabled"
        } else {
            "disabled"
        }
        .into(),
        (Kind::FinderView, Value::String(v)) => match v.as_str() {
            "Nlsv" => "List",
            "icnv" => "Icons",
            "clmv" => "Columns",
            "Flwv" => "Gallery",
            _ => v,
        }
        .into(),
        (Kind::RepeatRate, Value::Integer(v)) => v.to_string(),
        (_, Value::Boolean(v)) => if *v { "enabled" } else { "disabled" }.into(),
        (_, Value::String(v)) => v.clone(),
        (_, Value::Integer(v)) => v.to_string(),
        (_, Value::Real(v)) => v.to_string(),
        (_, Value::Array(v)) => format!("[{} items]", v.len()),
        (_, Value::Dictionary(v)) => format!("{{{} entries}}", v.len()),
        (_, Value::Data(v)) => format!("<{} bytes>", v.len()),
        (_, Value::Date(v)) => format!("{v:?}"),
        (_, _) => format!("{value:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolves_friendly_domain() {
        assert_eq!(resolve_domain("Dock").unwrap(), "com.apple.dock");
    }
    #[test]
    fn humanizes_keys() {
        assert_eq!(humanize_key("show-recents"), "Show recents");
        assert_eq!(humanize_key("AppleShowAllFiles"), "Apple show all files");
    }
    #[test]
    fn renders_boolean() {
        assert_eq!(
            format_value("com.apple.dock", "autohide", &Value::Boolean(true)),
            "enabled"
        );
    }
    #[test]
    fn rejects_unsafe_domain_identifiers() {
        assert!(valid_domain_id("com.apple.dock"));
        assert!(valid_domain_id("NSGlobalDomain"));
        assert!(!valid_domain_id("51052637"));
        assert!(!valid_domain_id("--help"));
        assert!(!valid_domain_id("bad/domain"));
    }
    #[test]
    fn catalog_has_unique_domain_keys() {
        validate_catalog(&CATALOG).unwrap();
        let count: usize = CATALOG.iter().map(|domain| domain.settings.len()).sum();
        assert!(
            count >= 70,
            "catalog unexpectedly shrank to {count} entries"
        );
    }
}
