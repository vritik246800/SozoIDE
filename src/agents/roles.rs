//! The five agents (F56): roles an AI CLI takes through `sozo --mcp --role <role>`. The
//! server applies the role itself, never trusting the client: Architect and Reviewer only
//! read; Backend and Frontend write in their folders after the user's `Enter`; Testing runs
//! the tests after the user's `Enter`; none deletes, installs, pushes or reaches the network
//! (no tool of the list does), and of other servers' tools a role only gets the ones that say
//! they only read — and even those wait for `Enter`.

use crate::mcp::tools::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Architect,
    Backend,
    Frontend,
    Testing,
    Reviewer,
}

impl Role {
    pub const ALL: [Role; 5] = [
        Role::Architect,
        Role::Backend,
        Role::Frontend,
        Role::Testing,
        Role::Reviewer,
    ];
    pub const NAMES: &'static str = "architect, backend, frontend, testing or reviewer";

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Architect => "architect",
            Self::Backend => "backend",
            Self::Frontend => "frontend",
            Self::Testing => "testing",
            Self::Reviewer => "reviewer",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Architect => "Architect",
            Self::Backend => "Backend",
            Self::Frontend => "Frontend",
            Self::Testing => "Testing",
            Self::Reviewer => "Reviewer",
        }
    }

    /// What the role is for, as its prompt and its subagent say.
    pub fn duty(self) -> &'static str {
        match self {
            Self::Architect => {
                "You are the Architect. Read the requirements, the code and the documentation, and propose the architecture: modules, boundaries, data and the order of the work. You only read: write your proposal in your answer."
            }
            Self::Backend => {
                "You are the Backend developer. Build the services, APIs and data code the task needs. Write only in the folders you are given; each write waits for the user's Enter in SozoIDE. Build and test what you change."
            }
            Self::Frontend => {
                "You are the Frontend developer. Build the interface the task needs. Write only in the folders you are given; each write waits for the user's Enter in SozoIDE. Build and test what you change."
            }
            Self::Testing => {
                "You are the Tester. Run the project's tests (after the user's Enter in SozoIDE), read the failures and the diagnostics, and say exactly what is broken and where. You do not change the code."
            }
            Self::Reviewer => {
                "You are the Reviewer. Read the changes and the code around them and review correctness, security, tests and clarity. You only read: list the problems with file and line."
            }
        }
    }

    /// Whether this role may call the tool `name` of `kind`; `external` for another server's
    /// tool, with whether it says it only reads.
    pub fn allows(self, kind: Kind, name: &str) -> bool {
        let writes = matches!(self, Self::Backend | Self::Frontend);
        match kind {
            Kind::Read | Kind::Ide => true,
            Kind::Write => match name {
                "write_file" => writes,
                "remember" => writes || self == Self::Testing,
                _ => false,
            },
            Kind::Run => match name {
                "build" | "test" => writes || self == Self::Testing,
                _ => false,
            },
        }
    }

    /// Whether this role may call another server's tool that `read_only` or not.
    pub fn allows_external(self, read_only: bool) -> bool {
        read_only
    }
}

/// Whether the server of `role` (none: plain `sozo --mcp`) offers and runs the tool.
pub fn allowed(role: Option<Role>, kind: Kind, name: &str) -> bool {
    role.is_none_or(|role| role.allows(kind, name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::tools::TOOLS;

    #[test]
    fn each_role_allows_only_what_it_is_for() {
        let names = |role: Option<Role>| -> Vec<&str> {
            TOOLS
                .iter()
                .filter(|spec| allowed(role, spec.kind, spec.name))
                .map(|spec| spec.name)
                .collect()
        };
        let reading = [
            "list_files",
            "read_file",
            "search",
            "open_in_editor",
            "diagnostics",
        ];
        assert_eq!(names(Some(Role::Architect)), reading);
        assert_eq!(names(Some(Role::Reviewer)), reading);
        let mut testing = reading.to_vec();
        testing.extend(["build", "test", "remember"]);
        assert_eq!(names(Some(Role::Testing)), testing);
        let mut writing = reading.to_vec();
        writing.extend(["write_file", "build", "test", "remember"]);
        assert_eq!(names(Some(Role::Backend)), writing);
        assert_eq!(names(Some(Role::Frontend)), writing);
        assert_eq!(names(None).len(), TOOLS.len());
        // An unknown tool is never allowed to a role, whatever its kind says.
        assert!(!Role::Backend.allows(Kind::Write, "delete_file"));
        assert!(!Role::Testing.allows(Kind::Run, "install"));
        assert!(Role::ALL.iter().all(|role| !role.allows_external(false)));
        assert!(
            Role::ALL
                .iter()
                .all(|role| Role::parse(role.name()) == Some(*role))
        );
        assert_eq!(Role::parse("Admin"), None);
        assert_eq!(Role::parse(""), None);
    }
}
