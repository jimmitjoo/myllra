//! Where the client finds the server, the key and the session label, and how `myller login` writes
//! the config file.
//!
//! Every function takes the environment as a lookup function rather than reading the process
//! environment, so tests can hand it a map.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::api::{DEFAULT_SESSION, MAX_SESSION_CHARS};

/// Looks up one environment variable.
pub type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

/// The process environment, for the binary.
pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// A variable that is set but empty counts as unset, so `MYLLER_KEY= myller me` falls through to
/// the file instead of sending an empty key.
fn var(env: Env<'_>, name: &str) -> Option<String> {
    env(name).filter(|value| !value.is_empty())
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value.filter(|v| !v.is_empty()).map(str::to_owned)
}

/// The config file, `url = "..."` and `key = "..."`. Other keys are ignored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FileConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

/// Where the config file lives: `$MYLLER_CONFIG`, else `$XDG_CONFIG_HOME/myller/config.toml`, else
/// `~/.config/myller/config.toml`. `None` when not even `HOME` is set.
pub fn config_path(env: Env<'_>) -> Option<PathBuf> {
    if let Some(path) = var(env, "MYLLER_CONFIG") {
        return Some(PathBuf::from(path));
    }
    if let Some(dir) = var(env, "XDG_CONFIG_HOME") {
        return Some(PathBuf::from(dir).join("myller").join("config.toml"));
    }
    var(env, "HOME").map(|home| {
        PathBuf::from(home)
            .join(".config")
            .join("myller")
            .join("config.toml")
    })
}

/// Reads the config file. A file that is not there is no error: it reads as empty.
pub fn read_file(path: &Path) -> Result<FileConfig, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(FileConfig::default()),
        Err(err) => return Err(format!("could not read {}: {err}", path.display())),
    };
    // Only the short message: the full error quotes the line, and that line may hold the key.
    toml::from_str(&text)
        .map_err(|err| format!("{} is not valid TOML: {}", path.display(), err.message()))
}

/// Reads the file at `config_path`, if there is one.
fn read_default_file(env: Env<'_>) -> Result<FileConfig, String> {
    match config_path(env) {
        Some(path) => read_file(&path),
        None => Ok(FileConfig::default()),
    }
}

/// The address of the server and the bearer token to send it.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub url: String,
    pub token: String,
}

pub const NO_URL: &str =
    "no server address: run myller login --url URL, or set MYLLER_URL and MYLLER_KEY";
pub const NO_KEY: &str = "no key: run myller login --url URL, or set MYLLER_KEY";
pub const NO_ADMIN_TOKEN: &str = "myller admin needs the admin token in MYLLER_ADMIN_TOKEN";

/// The url and key for an agent: the flags, then `MYLLER_URL` and `MYLLER_KEY`, then the file. Each
/// of the two is looked up on its own, so a key in the file works with a url from the
/// environment. The file is read only when one of them is still missing.
pub fn agent_target(
    flag_url: Option<&str>,
    flag_key: Option<&str>,
    env: Env<'_>,
) -> Result<Target, String> {
    let mut url = non_empty(flag_url).or_else(|| var(env, "MYLLER_URL"));
    let mut key = non_empty(flag_key).or_else(|| var(env, "MYLLER_KEY"));
    if url.is_none() || key.is_none() {
        let file = read_default_file(env)?;
        url = url.or(file.url.filter(|v| !v.is_empty()));
        key = key.or(file.key.filter(|v| !v.is_empty()));
    }
    match (url, key) {
        (Some(url), Some(token)) => Ok(Target { url, token }),
        (None, _) => Err(NO_URL.to_owned()),
        (Some(_), None) => Err(NO_KEY.to_owned()),
    }
}

/// The url and token for `myller admin`. The url comes from the usual places; the token only from
/// `MYLLER_ADMIN_TOKEN`, never from a flag or the file.
pub fn admin_target(flag_url: Option<&str>, env: Env<'_>) -> Result<Target, String> {
    let token = var(env, "MYLLER_ADMIN_TOKEN").ok_or_else(|| NO_ADMIN_TOKEN.to_owned())?;
    let url = match non_empty(flag_url).or_else(|| var(env, "MYLLER_URL")) {
        Some(url) => url,
        None => read_default_file(env)?
            .url
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                "no server address: pass --url, set MYLLER_URL, or run myller login".to_owned()
            })?,
    };
    Ok(Target { url, token })
}

/// The url for `myller login`: the flag, then `MYLLER_URL`, then the file it is about to replace,
/// so that `myller login` alone can swap the key.
pub fn login_url(flag_url: Option<&str>, env: Env<'_>) -> Result<String, String> {
    if let Some(url) = non_empty(flag_url).or_else(|| var(env, "MYLLER_URL")) {
        return Ok(url);
    }
    read_default_file(env)?
        .url
        .filter(|v| !v.is_empty())
        .ok_or_else(|| "myller login needs --url URL".to_owned())
}

/// Writes the config file so that it is never readable by others, not even for a moment: the
/// folder is made with mode 0700, and the file is written under a new name with mode 0600 from
/// the start and then renamed over the old one.
pub fn write_file(path: &Path, config: &FileConfig) -> io::Result<()> {
    let text = toml::to_string(config).map_err(io::Error::other)?;
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.to_path_buf(),
        _ => PathBuf::from("."),
    };
    create_private_dir(&dir)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config.toml".to_owned());
    let temp = dir.join(format!(".{name}.{:016x}.tmp", rand::random::<u64>()));
    let written = write_new_private(&temp, text.as_bytes()).and_then(|()| fs::rename(&temp, path));
    if written.is_err() {
        // Best effort: the temp file holds the key and should not linger.
        let _ = fs::remove_file(&temp);
    }
    written
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)
}

fn write_new_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// The session label: `--session`, else `MYLLER_SESSION`, else `<host name>/<working folder>`.
/// A source that is empty once cleaned counts as missing.
pub fn session(flag: Option<&str>, env: Env<'_>) -> String {
    flag.and_then(clean_session)
        .or_else(|| var(env, "MYLLER_SESSION").and_then(|s| clean_session(&s)))
        .or_else(|| {
            let host = gethostname::gethostname().to_string_lossy().into_owned();
            let cwd = std::env::current_dir().ok();
            clean_session(&default_label(&host, cwd.as_deref()))
        })
        .unwrap_or_else(|| DEFAULT_SESSION.to_owned())
}

/// `<host>/<folder>`. The host name is cut at its first dot, so `mac.local` reads as `mac`. With
/// no folder name (the root, or a folder that is gone) the label is the host alone.
pub fn default_label(host: &str, cwd: Option<&Path>) -> String {
    let host = host.split('.').next().unwrap_or_default();
    let folder = cwd
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned());
    match folder {
        Some(folder) if !folder.is_empty() => format!("{host}/{folder}"),
        _ => host.to_owned(),
    }
}

/// Drops control characters, trims, and cuts to the longest label the server takes.
pub fn clean_session(raw: &str) -> Option<String> {
    let kept: String = raw.chars().filter(|c| !c.is_control()).collect();
    let cut: String = kept.trim().chars().take(MAX_SESSION_CHARS).collect();
    let cut = cut.trim_end();
    (!cut.is_empty()).then(|| cut.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| map.get(name).cloned()
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "myller-config-test-{}-{:016x}",
                std::process::id(),
                rand::random::<u64>()
            ));
            fs::create_dir_all(&path).unwrap();
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn config_path_prefers_myller_config_then_xdg_then_home() {
        let all = env_of(&[
            ("MYLLER_CONFIG", "/a/myller.toml"),
            ("XDG_CONFIG_HOME", "/x"),
            ("HOME", "/h"),
        ]);
        assert_eq!(config_path(&all), Some(PathBuf::from("/a/myller.toml")));
        let xdg = env_of(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")]);
        assert_eq!(
            config_path(&xdg),
            Some(PathBuf::from("/x/myller/config.toml"))
        );
        let home = env_of(&[("HOME", "/h"), ("XDG_CONFIG_HOME", "")]);
        assert_eq!(
            config_path(&home),
            Some(PathBuf::from("/h/.config/myller/config.toml"))
        );
        assert_eq!(config_path(&env_of(&[])), None);
    }

    #[test]
    fn flags_beat_environment_beats_file() {
        let dir = TempDir::new();
        let file = dir.0.join("c.toml");
        fs::write(&file, "url = \"http://file\"\nkey = \"file-key\"\n").unwrap();
        let file_s = file.to_str().unwrap();

        let env = env_of(&[
            ("MYLLER_CONFIG", file_s),
            ("MYLLER_URL", "http://env"),
            ("MYLLER_KEY", "env-key"),
        ]);
        let got = agent_target(Some("http://flag"), Some("flag-key"), &env).unwrap();
        assert_eq!(got.url, "http://flag");
        assert_eq!(got.token, "flag-key");

        let got = agent_target(None, None, &env).unwrap();
        assert_eq!(got.url, "http://env");
        assert_eq!(got.token, "env-key");

        let only_file = env_of(&[("MYLLER_CONFIG", file_s)]);
        let got = agent_target(None, None, &only_file).unwrap();
        assert_eq!(got.url, "http://file");
        assert_eq!(got.token, "file-key");
    }

    #[test]
    fn each_value_falls_through_on_its_own() {
        let dir = TempDir::new();
        let file = dir.0.join("c.toml");
        fs::write(&file, "url = \"http://file\"\nkey = \"file-key\"\n").unwrap();
        let env = env_of(&[
            ("MYLLER_CONFIG", file.to_str().unwrap()),
            ("MYLLER_URL", "http://env"),
            ("MYLLER_KEY", ""),
        ]);
        let got = agent_target(None, None, &env).unwrap();
        assert_eq!(got.url, "http://env");
        assert_eq!(got.token, "file-key");
        let got = agent_target(Some(""), Some("flag-key"), &env).unwrap();
        assert_eq!(got.url, "http://env");
        assert_eq!(got.token, "flag-key");
    }

    #[test]
    fn missing_values_say_how_to_set_them() {
        let dir = TempDir::new();
        let env_owned = env_of(&[("HOME", dir.0.to_str().unwrap())]);
        assert_eq!(agent_target(None, None, &env_owned), Err(NO_URL.to_owned()));
        assert_eq!(
            agent_target(Some("http://x"), None, &env_owned),
            Err(NO_KEY.to_owned())
        );
        assert!(NO_URL.contains("myller login") && NO_URL.contains("MYLLER_URL"));
    }

    #[test]
    fn a_broken_file_is_an_error_that_does_not_quote_the_key() {
        let dir = TempDir::new();
        let file = dir.0.join("c.toml");
        fs::write(&file, "key = \"myller_sk_secret\nurl = 1").unwrap();
        let env = env_of(&[("MYLLER_CONFIG", file.to_str().unwrap())]);
        let err = agent_target(None, None, &env).unwrap_err();
        assert!(err.contains("is not valid TOML"), "{err}");
        assert!(!err.contains("myller_sk_secret"), "{err}");
        // With both values given elsewhere the file is never read.
        let env = env_of(&[
            ("MYLLER_CONFIG", file.to_str().unwrap()),
            ("MYLLER_URL", "http://env"),
            ("MYLLER_KEY", "k"),
        ]);
        assert!(agent_target(None, None, &env).is_ok());
    }

    #[test]
    fn admin_token_comes_only_from_its_variable() {
        let dir = TempDir::new();
        let file = dir.0.join("c.toml");
        fs::write(&file, "url = \"http://file\"\nkey = \"agent-key\"\n").unwrap();
        let f = file.to_str().unwrap();
        let env = env_of(&[("MYLLER_CONFIG", f), ("MYLLER_KEY", "agent-key")]);
        assert_eq!(admin_target(None, &env), Err(NO_ADMIN_TOKEN.to_owned()));
        let env = env_of(&[("MYLLER_CONFIG", f), ("MYLLER_ADMIN_TOKEN", "admin")]);
        assert_eq!(
            admin_target(None, &env).unwrap(),
            Target {
                url: "http://file".into(),
                token: "admin".into()
            }
        );
        assert_eq!(
            admin_target(Some("http://flag"), &env).unwrap().url,
            "http://flag"
        );
    }

    #[test]
    fn login_url_falls_back_to_the_file() {
        let dir = TempDir::new();
        let file = dir.0.join("c.toml");
        let f = file.to_str().unwrap();
        let env = env_of(&[("MYLLER_CONFIG", f)]);
        assert!(login_url(None, &env).is_err());
        fs::write(&file, "url = \"http://file\"\n").unwrap();
        assert_eq!(login_url(None, &env).unwrap(), "http://file");
        assert_eq!(login_url(Some("http://flag"), &env).unwrap(), "http://flag");
    }

    #[cfg(unix)]
    #[test]
    fn write_file_makes_a_private_folder_and_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new();
        let path = dir.0.join("deep").join("myller").join("config.toml");
        let config = FileConfig {
            url: Some("http://x".into()),
            key: Some("myller_sk_abc".into()),
        };
        write_file(&path, &config).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        assert_eq!(read_file(&path).unwrap(), config);

        // An old file with a loose mode is replaced, not reused.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        write_file(&path, &config).unwrap();
        assert_eq!(mode(&path), 0o600);
        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(leftovers.len(), 1, "{leftovers:?}");
    }

    #[test]
    fn session_precedence() {
        let env = env_of(&[("MYLLER_SESSION", "from-env")]);
        assert_eq!(session(Some("from-flag"), &env), "from-flag");
        assert_eq!(session(None, &env), "from-env");
        // A flag that is empty once cleaned falls through.
        assert_eq!(session(Some("\u{7}"), &env), "from-env");
        let none = env_of(&[]);
        let host = gethostname::gethostname().to_string_lossy().into_owned();
        let short = host.split('.').next().unwrap().to_owned();
        assert!(session(None, &none).starts_with(&short));
    }

    #[test]
    fn default_label_is_host_and_folder() {
        assert_eq!(
            default_label("mac.local", Some(Path::new("/Users/f/myller"))),
            "mac/myller"
        );
        assert_eq!(default_label("box", Some(Path::new("/"))), "box");
        assert_eq!(default_label("box", None), "box");
    }

    #[test]
    fn clean_session_drops_controls_trims_and_cuts() {
        assert_eq!(
            clean_session("  a\tb\u{1b}[31mc\n "),
            Some("ab[31mc".into())
        );
        assert_eq!(clean_session(" \n\t "), None);
        let long = "é".repeat(150);
        let cut = clean_session(&long).unwrap();
        assert_eq!(cut.chars().count(), MAX_SESSION_CHARS);
        let spaced = format!("{}  x", "a".repeat(99));
        assert_eq!(clean_session(&spaced).unwrap(), "a".repeat(99));
    }
}
