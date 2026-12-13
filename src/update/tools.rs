//! Help's Tools tab (F51, Q111): everything SozoIDE can install besides its own `git`, `curl`
//! and `ffmpeg` (the Dependencies tab), in groups — a language is one line with its runtime or
//! compiler, its language server and its debugger — and the commands to install, update and
//! uninstall several at once, one command per package manager, in order.

use super::deps::{Component, TOOLS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Languages,
    Databases,
    Other,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Self::Languages => "Languages",
            Self::Databases => "Databases",
            Self::Other => "Other",
        }
    }
}

/// A line of the Tools tab: a language with its parts, or one tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pack {
    pub name: &'static str,
    pub group: Group,
    pub parts: Vec<Component>,
}

/// The languages and what each brings, by the program of each part: the runtime or compiler
/// first, then the server, then the debugger.
const LANGUAGES: [(&str, &[&str]); 9] = [
    ("Rust", &["rustc", "rust-analyzer"]),
    (
        "Python",
        &["python3", "python", "pyright-langserver", "debugpy"],
    ),
    ("Go", &["go", "gopls", "dlv"]),
    ("Java", &["java", "jdtls"]),
    (
        "JavaScript / TypeScript",
        &["node", "typescript-language-server"],
    ),
    ("C / C++", &["clangd", "gdb"]),
    ("Lua", &["lua-language-server"]),
    ("PHP", &["php", "intelephense"]),
    // elan installs Lean 4 and Lake, whose `lake serve` is the server (no debugger).
    ("Lean", &["elan"]),
];

const DATABASES: [(&str, &str); 2] = [("MySQL", "mysql"), ("PostgreSQL", "psql")];

/// Every component outside the Dependencies tab, in its pack.
pub fn packs(components: &[Component]) -> Vec<Pack> {
    let part = |program: &str| components.iter().find(|c| c.program == program).cloned();
    let mut used: Vec<&str> = TOOLS.to_vec();
    let mut packs = Vec::new();
    for (name, programs) in LANGUAGES {
        let parts: Vec<Component> = programs
            .iter()
            .filter_map(|program| part(program))
            .collect();
        used.extend(programs);
        if !parts.is_empty() {
            packs.push(Pack {
                name,
                group: Group::Languages,
                parts,
            });
        }
    }
    for (name, program) in DATABASES {
        used.push(program);
        if let Some(part) = part(program) {
            packs.push(Pack {
                name,
                group: Group::Databases,
                parts: vec![part],
            });
        }
    }
    for component in components {
        if !used.contains(&component.program) {
            packs.push(Pack {
                name: component.name,
                group: Group::Other,
                parts: vec![component.clone()],
            });
        }
    }
    packs
}

/// The command that removes what `install` installed, with the same package manager; none
/// where it has no way (`go install`: the binary is deleted by hand).
pub fn uninstall(install: &[String]) -> Option<Vec<String>> {
    let position = |word: &str| install.iter().position(|known| known == word);
    let mut command = install.to_vec();
    if let Some(index) = position("brew") {
        command[index + 1] = "uninstall".into();
    } else if let Some(index) = position("winget") {
        command[index + 1] = "uninstall".into();
        command.retain(|word| word != "--accept-package-agreements");
    } else if let Some(index) = position("apt-get").or_else(|| position("dnf")) {
        command[index + 1] = "remove".into();
    } else if let Some(index) = position("npm") {
        command[index + 1] = "uninstall".into();
        // `typescript@6` is removed by its name.
        for word in &mut command[index + 2..] {
            if let Some(at) = word[1..].find('@') {
                word.truncate(at + 1);
            }
        }
    } else if let Some(index) = position("pip") {
        command.truncate(index + 1);
        command.extend(["uninstall".into(), "-y".into()]);
        command.extend(
            install[index + 2..]
                .iter()
                .filter(|w| *w != "--user")
                .cloned(),
        );
    } else if install.first().is_some_and(|program| program == "rustup") {
        let index = position("add")?;
        command[index] = "remove".into();
    } else {
        return None;
    }
    Some(command)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Install,
    Update,
    Uninstall,
}

impl Action {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Install => "Install",
            Self::Update => "Update",
            Self::Uninstall => "Uninstall",
        }
    }

    /// The command of `component` for this action, from the table, never from a file.
    pub fn command(self, component: &Component) -> Option<Vec<String>> {
        match self {
            Self::Install => component.install.clone(),
            Self::Update => component.update.clone(),
            Self::Uninstall => component.install.as_deref().and_then(uninstall),
        }
    }
}

/// How many words of `command` come before its packages, when it can take more than one:
/// the package managers that install a list at once.
fn prefix(command: &[String]) -> Option<usize> {
    let position = |word: &str| command.iter().position(|known| known == word);
    if command.iter().any(|word| word == "--cask" || word == "go") {
        return None;
    }
    if let Some(index) = position("apt-get").or_else(|| position("dnf")) {
        return Some(index + 3);
    }
    if let Some(index) = position("brew") {
        return Some(index + 2);
    }
    if let Some(index) = position("npm") {
        return Some(index + 3);
    }
    if let Some(index) = position("pip") {
        let user = command
            .get(index + 2)
            .is_some_and(|word| word == "--user" || word == "-y");
        return Some(index + if user { 3 } else { 2 });
    }
    if command.first().is_some_and(|program| program == "rustup") {
        return position("add")
            .or_else(|| position("remove"))
            .map(|index| index + 1);
    }
    None
}

/// The commands that run `commands` (already in order): one per package manager where it
/// takes a list (`brew install a b`, `apt-get install -y a b`, `npm install --global a b`),
/// the rest one by one; the order of the first of each is kept, and nothing twice.
pub fn batch(commands: &[Vec<String>]) -> Vec<Vec<String>> {
    let mut joined: Vec<Vec<String>> = Vec::new();
    for command in commands {
        let length = prefix(command);
        let merged = length.and_then(|length| {
            joined
                .iter()
                .position(|known| {
                    prefix(known) == Some(length) && known[..length] == command[..length]
                })
                .map(|index| (index, length))
        });
        match merged {
            Some((index, length)) => {
                for package in &command[length..] {
                    if !joined[index][length..].contains(package) {
                        joined[index].push(package.clone());
                    }
                }
            }
            None if !joined.contains(command) => joined.push(command.clone()),
            None => {}
        }
    }
    joined
}

/// Where a part comes in a batch: what others need first.
pub fn order(kind: &str) -> usize {
    match kind {
        "Runtime" | "Compiler" | "Toolchain" | "Database" | "Tool" | "Server" | "Build tool" => 0,
        "Language server" => 1,
        _ => 2,
    }
}

/// A pack's state, for the filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Missing,
    Installed,
    UpdateAvailable,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Missing => "Missing",
            Self::Installed => "Installed",
            Self::UpdateAvailable => "Update available",
        }
    }
}

/// Whether a pack shows with the filter: the text in its name or a part's (any case), its
/// group, its state.
pub fn shown(
    pack: &Pack,
    text: &str,
    group: Option<Group>,
    state: Option<State>,
    its_state: Option<State>,
) -> bool {
    let text = text.to_lowercase();
    let named = text.is_empty()
        || pack.name.to_lowercase().contains(&text)
        || pack
            .parts
            .iter()
            .any(|part| part.program.to_lowercase().contains(&text));
    named
        && group.is_none_or(|group| group == pack.group)
        && (state.is_none() || state == its_state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::deps::components;

    fn line(command: &Option<Vec<String>>) -> Option<String> {
        command.as_ref().map(|command| command.join(" "))
    }

    fn only(managers: &'static [&'static str]) -> impl Fn(&str) -> bool {
        move |tool| managers.contains(&tool)
    }

    #[test]
    fn dependencies_are_git_curl_and_ffmpeg_and_tools_group_the_rest() {
        let all = components(
            "linux",
            only(&["apt-get", "npm", "go", "rustup"]),
            &["sudo"],
        );
        let packs = packs(&all);
        // Nothing of the Dependencies tab, and every other component once.
        let programs: Vec<&str> = packs
            .iter()
            .flat_map(|pack| pack.parts.iter().map(|part| part.program))
            .collect();
        for tool in TOOLS {
            assert!(!programs.contains(&tool), "{tool}");
        }
        for component in &all {
            let count = programs.iter().filter(|p| **p == component.program).count();
            assert_eq!(
                count,
                usize::from(!TOOLS.contains(&component.program)),
                "{}",
                component.name
            );
        }
        let group = |name: &str| packs.iter().find(|pack| pack.name == name).unwrap().group;
        assert_eq!(group("Rust"), Group::Languages);
        assert_eq!(group("Lean"), Group::Languages);
        assert_eq!(group("MySQL"), Group::Databases);
        assert_eq!(group("PostgreSQL"), Group::Databases);
        assert_eq!(group("tmux"), Group::Other);
        assert_eq!(group("Docker"), Group::Other);
        assert_eq!(group("yaml-language-server"), Group::Other);
        let groups: Vec<Group> = packs.iter().map(|pack| pack.group).collect();
        let mut sorted = groups.clone();
        sorted.sort_by_key(|group| *group as u8);
        assert_eq!(groups, sorted, "languages, then databases, then the rest");
    }

    #[test]
    fn a_language_installs_its_runtime_server_and_debugger_together() {
        let all = components("linux", only(&["apt-get", "go", "python3"]), &["sudo"]);
        let go = packs(&all)
            .into_iter()
            .find(|pack| pack.name == "Go")
            .unwrap();
        let names: Vec<&str> = go.parts.iter().map(|part| part.program).collect();
        assert_eq!(names, ["go", "gopls", "dlv"]);
        let commands: Vec<Vec<String>> = go
            .parts
            .iter()
            .filter_map(|part| Action::Install.command(part))
            .collect();
        let lines: Vec<String> = batch(&commands).iter().map(|c| c.join(" ")).collect();
        assert_eq!(
            lines,
            [
                "sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y golang-go",
                "go install golang.org/x/tools/gopls@latest",
                "go install github.com/go-delve/delve/cmd/dlv@latest",
            ]
        );
        let python = packs(&all)
            .into_iter()
            .find(|pack| pack.name == "Python")
            .unwrap();
        assert_eq!(
            python.parts.iter().map(|p| p.program).collect::<Vec<_>>(),
            ["python3", "pyright-langserver", "debugpy"]
        );
    }

    #[test]
    fn lean_mysql_and_postgresql_have_commands_on_every_os() {
        let find = |os, has, program: &str| {
            components(os, has, &[])
                .into_iter()
                .find(|component| component.program == program)
                .unwrap()
        };
        for program in ["elan", "mysql", "psql", "php"] {
            let mac = find("macos", only(&["brew"]), program);
            let windows = find("windows", only(&["winget"]), program);
            assert!(
                line(&mac.install).unwrap().starts_with("brew install "),
                "{program}"
            );
            assert!(
                line(&windows.install)
                    .unwrap()
                    .starts_with("winget install --id "),
                "{program}"
            );
            assert!(
                line(&mac.update).unwrap().starts_with("brew upgrade "),
                "{program}"
            );
            let removed = line(&Action::Uninstall.command(&windows)).unwrap();
            assert!(
                removed.starts_with("winget uninstall --id ")
                    && !removed.contains("package-agreements")
            );
        }
        assert_eq!(
            line(&find("macos", only(&["brew"]), "elan").install).unwrap(),
            "brew install elan-init"
        );
        assert_eq!(
            line(&find("linux", only(&["apt-get"]), "psql").install).unwrap(),
            "env DEBIAN_FRONTEND=noninteractive apt-get install -y postgresql postgresql-client"
        );
        assert_eq!(
            line(&find("linux", only(&["dnf"]), "mysql").install).unwrap(),
            "dnf install -y mysql-server mysql"
        );
        // No Linux package of elan: by hand, never a script piped to a shell.
        assert_eq!(find("linux", only(&["apt-get"]), "elan").install, None);
        assert_eq!(find("linux", only(&["dnf"]), "elan").install, None);
    }

    #[test]
    fn a_batch_joins_choices_by_package_manager_in_order() {
        let words = |text: &str| text.split(' ').map(str::to_owned).collect::<Vec<_>>();
        let joined: Vec<String> = batch(&[
            words("brew install rust"),
            words("brew install --cask docker"),
            words("npm install --global pyright"),
            words("brew install cmake"),
            words("npm install --global typescript-language-server typescript@6"),
            words("npm install --global pyright"),
            words("go install golang.org/x/tools/gopls@latest"),
            words("rustup component add rust-analyzer"),
            words("rustup component add rust-src"),
            words("python3 -m pip install --user debugpy"),
            words("python3 -m pip install --user pyright"),
            words("sudo dnf install -y gdb"),
            words("sudo dnf install -y cmake"),
        ])
        .iter()
        .map(|command| command.join(" "))
        .collect();
        assert_eq!(
            joined,
            [
                "brew install rust cmake",
                "brew install --cask docker",
                "npm install --global pyright typescript-language-server typescript@6",
                "go install golang.org/x/tools/gopls@latest",
                "rustup component add rust-analyzer rust-src",
                "python3 -m pip install --user debugpy pyright",
                "sudo dnf install -y gdb cmake",
            ]
        );
        assert!(batch(&[]).is_empty());
        // Uninstall: each manager's own word, and a name without its version.
        let removed = |text: &str| uninstall(&words(text)).map(|c| c.join(" "));
        assert_eq!(
            removed("brew install --cask docker").unwrap(),
            "brew uninstall --cask docker"
        );
        assert_eq!(
            removed("sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y tmux").unwrap(),
            "sudo env DEBIAN_FRONTEND=noninteractive apt-get remove -y tmux"
        );
        assert_eq!(
            removed("sudo dnf install -y gdb").unwrap(),
            "sudo dnf remove -y gdb"
        );
        assert_eq!(
            removed("npm install --global typescript-language-server typescript@6").unwrap(),
            "npm uninstall --global typescript-language-server typescript"
        );
        assert_eq!(
            removed("npm install --global @scope/pkg@2").unwrap(),
            "npm uninstall --global @scope/pkg"
        );
        assert_eq!(
            removed("python3 -m pip install --user debugpy").unwrap(),
            "python3 -m pip uninstall -y debugpy"
        );
        assert_eq!(
            removed("rustup component add rust-analyzer").unwrap(),
            "rustup component remove rust-analyzer"
        );
        assert_eq!(removed("go install golang.org/x/tools/gopls@latest"), None);
        assert_eq!(removed(""), None);
        // Runtimes before servers before debuggers.
        assert!(order("Runtime") < order("Language server"));
        assert!(order("Language server") < order("Debugger"));
    }

    #[test]
    fn the_filter_finds_by_text_group_and_state() {
        let all = components("macos", only(&["brew", "npm"]), &[]);
        let packs = packs(&all);
        let rust = packs.iter().find(|pack| pack.name == "Rust").unwrap();
        assert!(shown(rust, "", None, None, None));
        assert!(
            shown(rust, "ANALYZER", None, None, None),
            "by a part, any case"
        );
        assert!(!shown(rust, "mysql", None, None, None));
        assert!(!shown(rust, "", Some(Group::Databases), None, None));
        assert!(shown(
            rust,
            "",
            Some(Group::Languages),
            Some(State::Missing),
            Some(State::Missing)
        ));
        assert!(!shown(
            rust,
            "",
            None,
            Some(State::Installed),
            Some(State::Missing)
        ));
        assert!(
            !shown(rust, "\u{0}..'\"", None, None, None),
            "hostile text finds nothing"
        );
        assert_eq!(State::UpdateAvailable.label(), "Update available");
        assert_eq!(Group::Other.label(), "Other");
    }
}
