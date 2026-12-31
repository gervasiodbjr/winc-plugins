//! Environment variables configured in plugin settings, taking individual precedence over the
//! process/terminal environment.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, PoisonError};

use crate::state::Settings;

/// Maximum size of an `.env` file loaded from settings.
const MAX_ENV_BYTES: u64 = 256 * 1024;

/// Local-machine path variables that should not be forwarded verbatim to a remote host.
const LOCAL_ONLY_FOR_REMOTE: &[&str] = &[
    "PATH",
    "HOME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "GEMINI_CLI_HOME",
];

static OVERRIDES: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

fn same_name(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

fn insert_var(map: &mut BTreeMap<String, String>, key: String, value: String) {
    if cfg!(windows) {
        let existing = map
            .keys()
            .find(|existing| existing.eq_ignore_ascii_case(&key))
            .cloned();
        if let Some(existing) = existing {
            map.remove(&existing);
        }
    }
    map.insert(key, value);
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name
            .chars()
            .any(|c| c == '=' || c == '\0' || c.is_whitespace())
}

fn unquote(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('\'') && trimmed.ends_with('\'') {
        return trimmed[1..trimmed.len() - 1].to_owned();
    }
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        return out;
    }
    trimmed.to_owned()
}

fn parse_entry(entry: &str) -> Option<(String, String)> {
    let entry = entry.trim();
    if entry.is_empty() || entry.starts_with('#') {
        return None;
    }
    let entry = entry
        .strip_prefix("export ")
        .map(str::trim_start)
        .unwrap_or(entry);
    let (name, value) = entry.split_once('=')?;
    let name = name.trim();
    if !valid_name(name) {
        return None;
    }
    Some((name.to_owned(), unquote(value)))
}

/// Parses a `.env`-style file (one `KEY=VALUE` entry per line).
pub fn parse_env_file_text(text: &str) -> Vec<(String, String)> {
    text.lines().filter_map(parse_entry).collect()
}

/// Parses inline `KEY=VALUE` pairs separated by newlines or unquoted semicolons.
pub fn parse_env_inline(text: &str) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in text.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match quote {
            Some('"') if ch == '\\' => {
                current.push(ch);
                escaped = true;
            }
            Some(q) if ch == q => {
                current.push(ch);
                quote = None;
            }
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => {
                current.push(ch);
                quote = Some(ch);
            }
            None if ch == '\n' || ch == '\r' || ch == ';' => {
                if let Some(pair) = parse_entry(&current) {
                    entries.push(pair);
                }
                current.clear();
            }
            None => current.push(ch),
        }
    }
    if let Some(pair) = parse_entry(&current) {
        entries.push(pair);
    }
    entries
}

fn load_env_file(path: &str) -> Vec<(String, String)> {
    if path.is_empty() {
        return Vec::new();
    }
    let Ok(meta) = fs::metadata(path) else {
        return Vec::new();
    };
    if !meta.is_file() || meta.len() > MAX_ENV_BYTES {
        return Vec::new();
    }
    let Ok(file) = fs::File::open(path) else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_ENV_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > MAX_ENV_BYTES
    {
        return Vec::new();
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return Vec::new();
    };
    parse_env_file_text(&text)
}

/// Computes the effective settings-defined environment overrides.
///
/// Precedence (lowest to highest):
/// 1. `envFile`
/// 2. `envVars`
/// 3. Individual settings (`envPath`, `claudeCodeExecutable`, `codexPath`, `envHome`,
///    `envAppData`, `envLocalAppData`)
pub fn resolve_settings(settings: &Settings) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for (k, v) in load_env_file(&settings.env_file) {
        insert_var(&mut map, k, v);
    }
    for (k, v) in parse_env_inline(&settings.env_vars) {
        insert_var(&mut map, k, v);
    }
    for (name, value) in [
        ("PATH", &settings.env_path),
        ("CLAUDE_CODE_EXECUTABLE", &settings.claude_code_executable),
        ("CODEX_PATH", &settings.codex_path),
        ("CLAUDE_CONFIG_DIR", &settings.claude_config_dir),
        ("CODEX_HOME", &settings.codex_home),
        ("GEMINI_CLI_HOME", &settings.gemini_cli_home),
        ("HOME", &settings.env_home),
        ("USERPROFILE", &settings.env_user_profile),
        ("APPDATA", &settings.env_appdata),
        ("LOCALAPPDATA", &settings.env_local_appdata),
    ] {
        if !value.is_empty() {
            insert_var(&mut map, name.to_owned(), value.clone());
        }
    }
    map
}

/// Updates the active environment overrides from `settings`.
pub fn apply(settings: &Settings) {
    let resolved = resolve_settings(settings);
    let mut guard = OVERRIDES.lock().unwrap_or_else(PoisonError::into_inner);
    *guard = resolved;
}

/// Returns the settings override for `name`, if configured.
pub fn override_of(name: &str) -> Option<String> {
    let guard = OVERRIDES.lock().unwrap_or_else(PoisonError::into_inner);
    if cfg!(windows) {
        guard
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    } else {
        guard.get(name).cloned()
    }
}

/// Returns whether `settings` explicitly configures `name`.
pub fn settings_has(settings: &Settings, name: &str) -> bool {
    let resolved = resolve_settings(settings);
    resolved.keys().any(|k| same_name(k, name))
}

/// Reads `name` with individual settings priority over the terminal environment.
pub fn var(name: &str) -> Result<String, std::env::VarError> {
    if let Some(value) = override_of(name) {
        return Ok(value);
    }
    std::env::var(name)
}

/// Reads `name` as an `OsString` with individual settings priority over the terminal environment.
pub fn var_os(name: &str) -> Option<OsString> {
    if let Some(value) = override_of(name) {
        return Some(OsString::from(value));
    }
    std::env::var_os(name)
}

/// Returns the home directory, preferring `USERPROFILE` (on Windows) or `HOME` from settings
/// when configured.
pub fn home_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        if let Some(profile) = override_of("USERPROFILE").filter(|p| !p.is_empty()) {
            return Some(PathBuf::from(profile));
        }
    }
    if let Some(home) = override_of("HOME").filter(|h| !h.is_empty()) {
        return Some(PathBuf::from(home));
    }
    std::env::home_dir()
}

/// All environment overrides configured in `settings` (for local processes).
pub fn overrides_for(settings: &Settings) -> Vec<(String, String)> {
    resolve_settings(settings).into_iter().collect()
}

/// Environment overrides configured in `settings` that are safe to forward to a remote host
/// (excludes local-only path variables such as `PATH`, `HOME`, `APPDATA`, `LOCALAPPDATA`).
pub fn remote_overrides_for(settings: &Settings) -> Vec<(String, String)> {
    resolve_settings(settings)
        .into_iter()
        .filter(|(k, _)| !LOCAL_ONLY_FOR_REMOTE.iter().any(|local| same_name(k, local)))
        .collect()
}

/// Snapshot of the currently active settings overrides.
pub fn current_overrides() -> Vec<(String, String)> {
    let guard = OVERRIDES.lock().unwrap_or_else(PoisonError::into_inner);
    guard.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Applies the active settings environment overrides to `command`.
pub fn apply_command(command: &mut Command) {
    let overrides = current_overrides();
    if !overrides.is_empty() {
        command.envs(overrides);
    }
}

/// Merges `extra` into `base`, replacing any existing entry with the same variable name.
pub fn merge_env(
    base: &mut Vec<(String, String)>,
    extra: impl IntoIterator<Item = (String, String)>,
) {
    for (k, v) in extra {
        if let Some(entry) = base.iter_mut().find(|(existing, _)| same_name(existing, &k)) {
            entry.1 = v;
        } else {
            base.push((k, v));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inline_env_with_semicolons_newlines_and_quotes() {
        let parsed = parse_env_inline(
            r#"
            # comment
            FOO=bar; BAZ="hello; world"
            export QUOTED='a;b=c'
            ESCAPED="line1\nline2"
            INVALID NAME=skip
            "#,
        );
        assert_eq!(
            parsed,
            vec![
                ("FOO".into(), "bar".into()),
                ("BAZ".into(), "hello; world".into()),
                ("QUOTED".into(), "a;b=c".into()),
                ("ESCAPED".into(), "line1\nline2".into()),
            ]
        );
    }

    #[test]
    fn parses_env_file_preserving_semicolons_in_unquoted_values() {
        let parsed = parse_env_file_text("PATH=C:\\a;C:\\b\n# comment\nexport FOO=bar\n");
        assert_eq!(
            parsed,
            vec![
                ("PATH".into(), "C:\\a;C:\\b".into()),
                ("FOO".into(), "bar".into()),
            ]
        );
    }

    #[test]
    fn individual_settings_override_env_vars_and_env_file() {
        let dir = std::env::temp_dir().join(format!("winc-agent-env-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let env_file = dir.join(".env");
        fs::write(&env_file, "PATH=/from/file\nHOME=/home/file\nONLY_FILE=1\n").unwrap();

        let settings = Settings {
            env_path: "/from/individual".into(),
            claude_config_dir: "/profiles/claude".into(),
            codex_home: "/profiles/codex".into(),
            gemini_cli_home: "/profiles/gemini".into(),
            env_user_profile: "C:\\Users\\custom".into(),
            env_file: env_file.to_string_lossy().into_owned(),
            env_vars: "HOME=/home/inline; ONLY_INLINE=2".into(),
            ..Settings::default()
        };

        let resolved = resolve_settings(&settings);
        assert_eq!(resolved.get("PATH").map(String::as_str), Some("/from/individual"));
        assert_eq!(resolved.get("CLAUDE_CONFIG_DIR").map(String::as_str), Some("/profiles/claude"));
        assert_eq!(resolved.get("CODEX_HOME").map(String::as_str), Some("/profiles/codex"));
        assert_eq!(resolved.get("GEMINI_CLI_HOME").map(String::as_str), Some("/profiles/gemini"));
        assert_eq!(resolved.get("USERPROFILE").map(String::as_str), Some("C:\\Users\\custom"));
        assert_eq!(resolved.get("HOME").map(String::as_str), Some("/home/inline"));
        assert_eq!(resolved.get("ONLY_FILE").map(String::as_str), Some("1"));
        assert_eq!(resolved.get("ONLY_INLINE").map(String::as_str), Some("2"));

        let remote: BTreeMap<_, _> = remote_overrides_for(&settings).into_iter().collect();
        assert!(!remote.contains_key("PATH"));
        assert!(!remote.contains_key("HOME"));
        assert!(!remote.contains_key("USERPROFILE"));
        assert!(!remote.contains_key("CLAUDE_CONFIG_DIR"));
        assert!(!remote.contains_key("CODEX_HOME"));
        assert!(!remote.contains_key("GEMINI_CLI_HOME"));
        assert_eq!(remote.get("ONLY_FILE").map(String::as_str), Some("1"));
        assert_eq!(remote.get("ONLY_INLINE").map(String::as_str), Some("2"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_override_takes_priority_over_terminal_individually() {
        let prev = Settings::default();
        let unique_set = "WINC_AGENT_TEST_SET_VAR";
        let unique_unset = "WINC_AGENT_TEST_UNSET_VAR";

        let settings = Settings {
            env_vars: format!("{unique_set}=from-settings"),
            ..Settings::default()
        };
        apply(&settings);

        assert_eq!(var(unique_set).as_deref(), Ok("from-settings"));
        assert_eq!(var_os(unique_set), Some(OsString::from("from-settings")));
        // Unconfigured variable falls back to std::env
        assert_eq!(var(unique_unset).ok(), std::env::var(unique_unset).ok());
        // PATH is not overridden in `settings`, so it falls back to terminal PATH
        assert_eq!(var_os("PATH"), std::env::var_os("PATH"));

        apply(&prev);
    }

    #[test]
    fn merge_env_replaces_existing_without_duplicates() {
        let mut env = vec![
            ("A".into(), "1".into()),
            ("B".into(), "2".into()),
        ];
        merge_env(
            &mut env,
            vec![("B".into(), "override".into()), ("C".into(), "3".into())],
        );
        assert_eq!(
            env,
            vec![
                ("A".into(), "1".into()),
                ("B".into(), "override".into()),
                ("C".into(), "3".into()),
            ]
        );
    }
}
