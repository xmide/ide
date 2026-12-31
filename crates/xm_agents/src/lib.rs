//! Talking to coding agents (the Agent Client Protocol, version 1; decision-121).
//!
//! This crate is a pure model: it knows nothing about windows, and no agent by name. Which
//! agents there are is said by plugins; what one can do, by itself when it is connected.
//!
//! - `agent`: an agent as a process, greeted, talked to, and ended.
//! - `greeting`: what is said in the first message, and what the agent answers: its name, what
//!   it can do and how one signs in to it.
//! - `provider`: a key of the user's own, which an agent is given in place of its account, through
//!   the protocol or in variables (`provider_variables`).
//! - `auth`: whether the user is signed in to it, and signing in and out.
//! - `accounts`: who they are signed in as.
//! - `sessions`: the sessions of an agent, the model that a view draws: made, prompted,
//!   cancelled and closed. How a view follows it is said there.
//! - `early`: what is said of a session before it is known to be there.
//! - `session`: one of them: its state, how its last prompt ended, what it asks the user.
//! - `child`: one that the agent made under another, for a subagent.
//! - `past`: those that the agent keeps from before, as it lists them.
//! - `options`: what can be chosen in one, as its model and its mode.
//! - `commands`: what it does for a prompt that starts with `/`.
//! - `usage`: how full its context is, and what it cost.
//! - `quota`: how much of what the account allows is used.
//! - `elicitation`: what an agent asks the user beside that: to open a page, or to fill in a form.
//! - `form`: the fields of a form, and whether what is written in them is right.
//! - `conversation`: what was said and done in one, in order.
//! - `tool_call`: what an agent does with a tool, one of the entries of a conversation.
//! - `printed`: what a command of a tool prints, and how it ended.
//! - `content`: what messages and tool calls hold.
//! - `tools`: what xmide lends to an agent (decision-127), in sets.
//! - `tool_question`: what xmide asks the user before one of those does something.
//! - `updates`: whether there is a newer version of an agent, as npm says it.
//! - `user_servers`: the user's own servers, which the agent is told of beside that.
//! - `mcp_json`: what an agent does about the servers of a project that it starts by itself.
//! - `secrets`: what is taken out of an error before anybody reads it.
//! - `served`: the sets of a session, and what the agent asked of them.
//! - `mcp`: what a server of the Model Context Protocol answers for a set.
//! - `mcp_over_acp`: how that travels on the connection with the agent, which is a draft.
//! - `mcp_lines`, `carried`: how it does as the lines of a program, for an agent that knows no other
//!   way.
//! - `installed`: which agents this machine has, and in what version.
//! - `role`: a file of an agent that describes one of its subagents (decision-128), and the
//!   list of those there are.
//!
//! A message is JSON-RPC on a line of its own. The conversation, and how an agent's process is
//! run, are those of `xm_process`, shared with language servers and debug adapters.

mod accounts;
mod agent;
mod auth;
mod carried;
mod child;
mod commands;
mod content;
mod conversation;
mod early;
mod elicitation;
mod form;
mod greeting;
mod installed;
mod instructions;
mod mcp;
mod mcp_json;
mod mcp_lines;
mod mcp_over_acp;
mod options;
mod past;
mod platform;
mod printed;
mod provider;
mod provider_variables;
mod quota;
mod role;
mod secrets;
mod served;
mod session;
mod sessions;
mod skills;
mod tool_call;
mod tool_question;
mod tools;
mod updates;
mod usage;
mod user_servers;
mod user_variables;

pub use accounts::{Account, Accounts};
pub use agent::{Agent, AgentEvent, AgentSpec, Call};
pub use auth::{AUTH_REQUIRED, Auth, AuthWork, SignedIn};
pub use carried::ToolsDoor;
pub use child::{Activity, ActivityKind, Child, Work};
pub use commands::{AgentCommand, AgentCommands};
pub use content::{Content, Picture};
pub use conversation::{
    Compaction, CompactionStatus, Conversation, Entry, EntryKind, Message, MessageId, MessageKind,
    Notice, PlanItem, PlanPriority, PlanStatus, SessionMessage, Severity, Since,
};
pub use elicitation::{Elicitation, ElicitationAnswer, ElicitationId, Wanted};
pub use form::{Choice, Field, FieldKind, Filled, Form, Format, Limits, Pattern, Real, Written};
pub use greeting::{AgentDetails, AuthKind, AuthMethod, Implementation, PROTOCOL_VERSION};
pub use installed::{
    AgentPrograms, Installed, InstalledAgent, LookNews, Search, Version, look_for, version_of,
};
pub use instructions::{
    InstructionFile, InstructionList, InstructionPlace, InstructionRule, InstructionRules,
    InstructionState,
};
pub use mcp_json::{LeaveOut, McpJsonRules};
pub use options::{OptionId, OptionNews, OptionRefusal, OptionValue, Options, SessionOption};
pub use past::{PastAbilities, PastSession, PastSessions, PastWork};
pub use printed::{Ended, Printed, PrintedUpdate};
pub use provider::{KeyHeader, Provider, ProviderKind};
pub use provider_variables::{KindVariables, ProviderVariables};
pub use quota::{Limit, LimitStatus, QUOTA_EXCEEDED, Quota};
pub use role::{
    EmptyTools, FolderState, LostList, Role, RoleCopy, RoleDoubt, RoleError, RoleField, RoleFile,
    RoleFolder, RoleFormat, RoleId, RoleKeys, RoleList, RolePlan, RoleRemoval, RoleRules,
    RoleStart, RoleTemplate, RoleUse, RoleValue, RoleWriteError,
};
pub use secrets::without_secrets;
pub use session::{
    Asked, Failure, Permission, PermissionId, PermissionKind, PermissionOption, Session,
    SessionState, StopReason,
};
pub use sessions::{Change, ForkPoint, News, SessionKey, Sessions, Way};
pub use skills::{SkillBeside, SkillFirst, SkillList, SkillRules, SkillUse};
pub use tool_call::{
    ToolCall, ToolCallUpdate, ToolContent, ToolInput, ToolKind, ToolLocation, ToolStatus,
};
pub use tool_question::{PATIENCE, ToolQuestion};
pub use tools::{Tool, ToolRequest, ToolRequestId, ToolSet};
pub use updates::{UpdateRules, is_newer};
pub use usage::{Cost, Usage};
pub use user_servers::{AddressKind, Given, LeftOut, Reached, UserServer, WhyLeftOut};
pub use user_variables::{SetVariables, UserVariables};
pub use xm_process::rpc::{RequestError, RequestId, ResponseError};
pub use xm_process::{Exit, STOP_TIMEOUT, SearchPath, StartError, UserShell};
