//! What SozoIDE installed (F51, F54, Q111): `installed.toml` in the configuration folder, one
//! entry per component with the package manager and the day. Only what is listed here can be
//! uninstalled from SozoIDE, never what was on the machine before; and the file keeps only
//! names — the command always comes from the table of `deps`, so a hand-written command in it
//! is never run.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::deps::Component;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Entry {
    /// The component's name in the table (`Git`, `rust-analyzer`, `MySQL`).
    pub name: String,
    /// The program that installed it (`brew`, `winget`, `apt-get`…), to say it.
    pub manager: String,
    /// `YYYY-MM-DD`.
    pub date: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct Installed {
    pub component: Vec<Entry>,
}

/// At most this many entries are kept: a hostile file never grows without end.
const MOST: usize = 500;

pub fn path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "SozoIDE")
        .map(|directories| directories.config_dir().join("installed.toml"))
}

/// The file, or an empty list: a broken one is kept aside by `storage::read`.
pub fn load(path: &Path) -> Installed {
    let mut installed: Installed = crate::storage::read(path);
    installed.component.truncate(MOST);
    installed
}

/// The package manager of an install command: the word that is one.
fn manager(install: &[String]) -> String {
    const MANAGERS: [&str; 8] = [
        "brew", "winget", "apt-get", "dnf", "npm", "pip", "go", "rustup",
    ];
    install
        .iter()
        .find(|word| MANAGERS.contains(&word.as_str()))
        .cloned()
        .unwrap_or_default()
}

impl Installed {
    pub fn has(&self, name: &str) -> bool {
        self.component.iter().any(|entry| entry.name == name)
    }

    /// `component` was installed today by SozoIDE.
    pub fn add(&mut self, component: &Component, date: &str) {
        if self.has(component.name) || self.component.len() >= MOST {
            return;
        }
        self.component.push(Entry {
            name: component.name.to_owned(),
            manager: component
                .install
                .as_deref()
                .map(manager)
                .unwrap_or_default(),
            date: date.to_owned(),
        });
    }

    pub fn remove(&mut self, name: &str) {
        self.component.retain(|entry| entry.name != name);
    }

    /// The components that may be uninstalled: in this list **and** in the table; the
    /// command is the table's.
    pub fn uninstallable<'a>(&self, table: &'a [Component]) -> Vec<&'a Component> {
        table
            .iter()
            .filter(|component| self.has(component.name))
            .collect()
    }

    /// Written whole or not at all, closed to other users (`storage::write`).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string(self).map_err(std::io::Error::other)?;
        crate::storage::write(
            path,
            &format!("# What SozoIDE installed, so it may uninstall only that.\n{text}"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::{deps::components, tools::Action};

    #[test]
    fn only_what_sozoide_installed_can_be_uninstalled() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("installed.toml");
        let table = components("macos", |tool| tool == "brew" || tool == "npm", &[]);
        let docker = table.iter().find(|c| c.name == "Docker").unwrap();
        let mut installed = load(&file);
        assert!(installed.uninstallable(&table).is_empty(), "nothing before");
        installed.add(docker, "2026-12-12");
        installed.add(docker, "2026-12-13");
        installed.save(&file).unwrap();
        let again = load(&file);
        assert_eq!(again.component.len(), 1, "once");
        assert_eq!(again.component[0].manager, "brew");
        let names: Vec<&str> = again.uninstallable(&table).iter().map(|c| c.name).collect();
        assert_eq!(names, ["Docker"], "never CMake, which was there before");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "only its owner reads it");
        }

        // A command written by hand in the file is never what runs: it comes from the table.
        std::fs::write(
            &file,
            "[[component]]\nname = \"Docker\"\nmanager = \"rm -rf /\"\ndate = \"x\"\ncommand = \"rm -rf ~\"\n[[component]]\nname = \"Unknown thing\"\nmanager = \"brew\"\ndate = \"\"\n",
        )
        .unwrap();
        let hostile = load(&file);
        let allowed = hostile.uninstallable(&table);
        assert_eq!(allowed.len(), 1, "the unknown one is left out");
        assert_eq!(
            Action::Uninstall.command(allowed[0]).unwrap().join(" "),
            "brew uninstall --cask docker"
        );

        // Broken, empty, of the wrong type, enormous: an empty list, never a panic.
        for text in ["[[component", "", "component = 3", "\u{0}\u{1}"] {
            std::fs::write(&file, text).unwrap();
            assert!(load(&file).uninstallable(&table).is_empty(), "{text:?}");
        }
        let many: String = (0..2_000)
            .map(|index| {
                format!("[[component]]\nname = \"n{index}\"\nmanager = \"\"\ndate = \"\"\n")
            })
            .collect();
        std::fs::write(&file, many).unwrap();
        assert_eq!(load(&file).component.len(), MOST);

        let mut list = Installed::default();
        list.add(docker, "2026-12-12");
        list.remove("Docker");
        assert!(!list.has("Docker"));
    }
}
