//! `settings.toml` in the configuration folder (F42, TODO 2.1.9): what a user may want
//! different from the defaults. The `SOZO_*` variables still win; a broken file is kept aside
//! and the defaults are used, and SozoIDE says so.

use std::{
    path::{Path, PathBuf},
    sync::{OnceLock, PoisonError, RwLock},
    time::Duration,
};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    /// Seconds after the last key before a file is saved; 0 turns autosave off.
    pub autosave_seconds: u64,
    /// The indentation of a file that does not say (by its lines or `.editorconfig`).
    pub tab_width: usize,
    pub insert_spaces: bool,
    /// Long lines wrap on screen; Markdown has its own (Q94: on).
    pub wrap: bool,
    pub wrap_markdown: bool,
    /// The editor opens to read; `I` edits and `Esc` stops (F48, Q104). Off: always editing.
    pub modal_editing: bool,
    /// Every transition becomes a cut, as with `SOZO_REDUCED_MOTION`.
    pub reduced_motion: bool,
    /// Look for a new version at startup (`SOZO_NO_UPDATE_CHECK` turns it off).
    pub check_updates: bool,
    /// Count an installation or an update once, anonymously (`SOZO_NO_TELEMETRY`).
    pub telemetry: bool,
    /// The language server formats a file each time it is saved (TODO 3.1.2).
    pub format_on_save: bool,
    /// A query of the Database stops after this many seconds; 0 lets it run (TODO 4.1.2).
    pub query_timeout_seconds: u64,
    /// Rows of history each terminal keeps (TODO 5.1.4).
    pub terminal_scrollback: usize,
    /// Attributes only, no colours, as `NO_COLOR` does (TODO 5.2.7).
    pub high_contrast: bool,
    /// `stable`, or `preview` for the pre-releases too (TODO 6.1.2).
    pub update_channel: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            autosave_seconds: 2,
            tab_width: 4,
            insert_spaces: true,
            wrap: false,
            wrap_markdown: true,
            modal_editing: true,
            reduced_motion: false,
            check_updates: true,
            telemetry: true,
            format_on_save: false,
            query_timeout_seconds: 60,
            terminal_scrollback: 10_000,
            high_contrast: false,
            update_channel: "stable".into(),
        }
    }
}

/// What a new `settings.toml` says: every setting with its default, so it is easy to change.
const TEMPLATE: &str = "\
# SozoIDE settings. Delete a line to go back to its default.
autosave_seconds = 2   # 0 turns autosave off
tab_width = 4          # when a file and its .editorconfig do not say
insert_spaces = true
wrap = false           # long lines wrap on screen
wrap_markdown = true
modal_editing = true   # the editor opens to read: I edits, Esc stops
reduced_motion = false # every transition becomes a cut
check_updates = true   # SOZO_NO_UPDATE_CHECK=1 also turns it off
telemetry = true       # SOZO_NO_TELEMETRY=1 also turns it off
format_on_save = false # the language server formats each file you save
query_timeout_seconds = 60 # a Database query stops after this; 0 lets it run
terminal_scrollback = 10000 # rows of history each terminal keeps
high_contrast = false  # attributes only, no colours (NO_COLOR=1 does the same)
update_channel = \"stable\" # \"preview\" also offers the pre-releases
";

impl Settings {
    pub fn autosave(&self) -> Option<Duration> {
        (self.autosave_seconds > 0).then(|| Duration::from_secs(self.autosave_seconds))
    }

    pub fn query_timeout(&self) -> Option<Duration> {
        (self.query_timeout_seconds > 0).then(|| Duration::from_secs(self.query_timeout_seconds))
    }

    /// Values out of range come back within it: a hostile file never makes a delay of years or
    /// an indentation of a thousand spaces.
    fn clamped(mut self) -> Self {
        self.autosave_seconds = self.autosave_seconds.min(3_600);
        self.tab_width = self.tab_width.clamp(1, 16);
        self.query_timeout_seconds = self.query_timeout_seconds.min(86_400);
        self.terminal_scrollback = self.terminal_scrollback.min(100_000);
        if self.update_channel != "preview" {
            self.update_channel = "stable".into();
        }
        self
    }

    /// The variables of the environment win over the file.
    fn with_environment(mut self, variable: impl Fn(&str) -> bool) -> Self {
        if variable("SOZO_NO_UPDATE_CHECK") {
            self.check_updates = false;
        }
        if variable("SOZO_NO_TELEMETRY") {
            self.telemetry = false;
        }
        if variable("SOZO_REDUCED_MOTION") {
            self.reduced_motion = true;
        }
        self
    }
}

pub fn path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "SozoIDE")
        .map(|directories| directories.config_dir().join("settings.toml"))
}

/// The settings in `path` and, when the file was broken, what to say; a missing file is
/// written with the defaults, to be found and changed.
pub fn load(path: &Path, variable: impl Fn(&str) -> bool) -> (Settings, Option<String>) {
    let existed = path.exists();
    if !existed {
        let _ = crate::storage::write(path, TEMPLATE);
    }
    let settings: Settings = crate::storage::read(path);
    // `storage::read` keeps a broken file aside as `.broken`: the defaults are in use.
    let warning = (existed && !path.exists()).then(|| {
        format!(
            "{} could not be read: the defaults are in use and it was kept as settings.toml.broken",
            path.display()
        )
    });
    (settings.clamped().with_environment(variable), warning)
}

static SETTINGS: OnceLock<(RwLock<Settings>, Option<String>)> = OnceLock::new();

fn variable(name: &str) -> bool {
    std::env::var_os(name).is_some()
}

/// The settings of this run, read once and changed by Help's Settings tab (F52). Debug builds
/// (tests, `cargo run`) neither read nor write the file, like `keys.toml` and the sessions:
/// the defaults and the `SOZO_*` variables.
pub fn get() -> Settings {
    #[cfg(test)]
    if let Some(settings) = THIS_TEST.with(|own| own.borrow().clone()) {
        return settings;
    }
    loaded()
        .0
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// What to say about the settings file at startup, if anything.
pub fn warning() -> Option<&'static str> {
    loaded().1.as_deref()
}

/// The file's settings in use from now on, within range and with the `SOZO_*` on top.
pub fn apply(settings: &Settings) {
    let settings = settings.clone().clamped().with_environment(variable);
    // Tests run side by side: each one changes only its own.
    #[cfg(test)]
    THIS_TEST.with(|own| *own.borrow_mut() = Some(settings));
    #[cfg(not(test))]
    {
        *loaded().0.write().unwrap_or_else(PoisonError::into_inner) = settings;
    }
}

#[cfg(test)]
thread_local! {
    static THIS_TEST: std::cell::RefCell<Option<Settings>> = const { std::cell::RefCell::new(None) };
}

/// The file this build reads and writes: none in debug builds and tests.
pub fn file() -> Option<PathBuf> {
    path().filter(|_| !cfg!(test) && !cfg!(debug_assertions))
}

fn loaded() -> &'static (RwLock<Settings>, Option<String>) {
    SETTINGS.get_or_init(|| {
        let (settings, warning) = match file() {
            Some(path) => load(&path, variable),
            None => (Settings::default().with_environment(variable), None),
        };
        (RwLock::new(settings), warning)
    })
}

/// What the file says, without the variables of the environment: what the Settings tab
/// shows and writes (a `SOZO_*` never ends up in the file).
pub fn in_file(path: Option<&Path>) -> Settings {
    path.map_or_else(Settings::default, |path| {
        crate::storage::read::<Settings>(path).clamped()
    })
}

/// Every setting by its name in the file and its value, generically: a setting added to
/// `Settings` shows up with no more code.
pub fn entries(settings: &Settings) -> Vec<(String, toml::Value)> {
    toml::Value::try_from(settings)
        .ok()
        .and_then(|value| value.as_table().cloned())
        .map(|table| table.into_iter().collect())
        .unwrap_or_default()
}

/// `settings` with `key` set to `value`, or why not (unknown name, wrong type); within range.
pub fn changed(settings: &Settings, key: &str, value: toml::Value) -> Result<Settings, String> {
    let mut table = toml::Value::try_from(settings)
        .ok()
        .and_then(|value| value.as_table().cloned())
        .unwrap_or_default();
    let Some(old) = table.get(key) else {
        return Err(format!("There is no setting {key:?}"));
    };
    if old.type_str() != value.type_str() {
        return Err(format!("{key} takes a {}", old.type_str()));
    }
    table.insert(key.to_owned(), value);
    toml::Value::Table(table)
        .try_into::<Settings>()
        .map(Settings::clamped)
        .map_err(|error| format!("{key}: {error}"))
}

/// Written whole or not at all, closed to other users (`storage::write`).
pub fn save(path: &Path, settings: &Settings) -> std::io::Result<()> {
    let text = toml::to_string(settings).map_err(std::io::Error::other)?;
    crate::storage::write(
        path,
        &format!(
            "# SozoIDE settings, also changed in Help > Settings. Delete a line to go back to its default.\n{text}"
        ),
    )
}

/// The variable of the environment that decides `key` while it is set, if one does.
pub fn forced(key: &str) -> Option<&'static str> {
    let name = match key {
        "check_updates" => "SOZO_NO_UPDATE_CHECK",
        "telemetry" => "SOZO_NO_TELEMETRY",
        "reduced_motion" => "SOZO_REDUCED_MOTION",
        _ => return None,
    };
    variable(name).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_file_has_the_defaults_and_hostile_values_stay_in_range() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.toml");
        let (settings, warning) = load(&path, |_| false);
        assert_eq!((settings, warning), (Settings::default(), None));
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("autosave_seconds = 2")
        );

        std::fs::write(
            &path,
            "autosave_seconds = 999999999999\ntab_width = 1000\nquery_timeout_seconds = 99999999\nterminal_scrollback = 9999999\n",
        )
        .unwrap();
        let (settings, _) = load(&path, |_| false);
        assert_eq!((settings.autosave_seconds, settings.tab_width), (3_600, 16));
        assert_eq!(settings.query_timeout(), Some(Duration::from_secs(86_400)));
        assert_eq!(settings.terminal_scrollback, 100_000);
        std::fs::write(
            &path,
            "autosave_seconds = 0\ntab_width = 0\nwrap = true\nquery_timeout_seconds = 0\n",
        )
        .unwrap();
        let (settings, _) = load(&path, |_| false);
        assert_eq!(
            (settings.autosave(), settings.query_timeout()),
            (None, None)
        );
        assert_eq!(settings.tab_width, 1);
        assert!(
            settings.wrap && settings.insert_spaces,
            "missing keys keep their default"
        );
    }

    #[test]
    fn settings_are_listed_changed_by_name_and_written_without_the_environment() {
        let defaults = Settings::default();
        let names: Vec<String> = entries(&defaults)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        for name in [
            "wrap",
            "wrap_markdown",
            "autosave_seconds",
            "update_channel",
            "telemetry",
        ] {
            assert!(names.contains(&name.to_owned()), "{name}");
        }
        let wrapped = changed(&defaults, "wrap", toml::Value::Boolean(true)).unwrap();
        assert!(wrapped.wrap);
        // Within range, of its own type, and only names that exist.
        let long = changed(&defaults, "tab_width", toml::Value::Integer(1_000)).unwrap();
        assert_eq!(long.tab_width, 16);
        assert!(changed(&defaults, "tab_width", toml::Value::Integer(-3)).is_err());
        assert!(changed(&defaults, "wrap", toml::Value::String("yes".into())).is_err());
        assert!(changed(&defaults, "nothing", toml::Value::Boolean(true)).is_err());
        assert!(changed(&defaults, "../wrap\u{0}", toml::Value::Boolean(true)).is_err());
        let channel = changed(
            &defaults,
            "update_channel",
            toml::Value::String("evil".into()),
        );
        assert_eq!(channel.unwrap().update_channel, "stable");

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.toml");
        save(&path, &wrapped).unwrap();
        assert!(in_file(Some(&path)).wrap);
        assert_eq!(in_file(None), Settings::default());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0);
        }
        // Applied at once for everything that reads the settings.
        apply(&wrapped);
        assert!(get().wrap);
        apply(&defaults);
        assert!(!get().wrap);
        assert_eq!(forced("wrap"), None);
    }

    #[test]
    fn a_broken_file_says_so_and_the_environment_wins() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.toml");
        for broken in [
            "wrap = \"yes\"",
            "autosave_seconds = -1",
            "tab_width = [",
            "\u{0}\u{1}",
        ] {
            std::fs::write(&path, broken).unwrap();
            let (settings, warning) = load(&path, |_| false);
            assert_eq!(settings, Settings::default(), "{broken:?}");
            assert!(
                warning.unwrap().contains("defaults are in use"),
                "{broken:?}"
            );
            assert!(directory.path().join("settings.toml.broken").exists());
        }
        std::fs::write(&path, "check_updates = true\ntelemetry = true\n").unwrap();
        let (settings, _) = load(&path, |name| name != "SOZO_REDUCED_MOTION");
        assert!(!settings.check_updates && !settings.telemetry && !settings.reduced_motion);
    }
}
