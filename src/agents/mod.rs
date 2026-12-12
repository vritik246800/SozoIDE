//! Specialized agents (F56, Q115, Q116): the agent is the AI CLI the user opens in a SozoIDE
//! terminal — Claude Code or any other with MCP. SozoIDE gives it tools through `sozo --mcp`
//! (`crate::mcp`), the roles, the Knowledge Engine and, for Claude Code, the roles as
//! subagents. SozoIDE never starts an AI CLI, never calls a model provider and never reads,
//! keeps or passes anyone's credentials.

pub mod claude_code;
pub mod clients;
pub mod guard;
pub mod knowledge;
pub mod roles;

pub use roles::Role;
