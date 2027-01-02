//! Requests and answers of the link.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::Route;

pub const VERSION: u32 = 1;
pub const DEFAULT_PORT: u16 = 47811;

/// Largest JSON frame a phone may send. A prompt fits many times over.
pub const MAX_REQUEST: usize = 512 * 1024;
/// Largest JSON frame a desktop sends.
pub const MAX_ANSWER: usize = 32 * 1024 * 1024;
pub const MAX_ATTACHMENT: u64 = 20 * 1024 * 1024;
pub const MAX_ATTACHMENTS: usize = 10;
pub const MAX_PROMPT: usize = 200_000;
pub const MAX_RULE: usize = 16 * 1024;
/// The desktop says something at least this often on a watch.
pub const PING_SECS: u64 = 20;

/// Last seen event number per thread: where a watch picks up again.
pub type Cursor = BTreeMap<String, u64>;

/// How much a thread may do to a project, least first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Plan mode in a private copy: reads and answers, changes nothing.
    #[default]
    Read,
    /// Changes files in a private copy; the folder changes only on Apply.
    Sandbox,
    /// Changes the project folder itself. At the desk only: no phone is ever given this.
    Direct,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Read, Level::Sandbox, Level::Direct];
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Read => "read",
            Level::Sandbox => "sandbox",
            Level::Direct => "direct",
        }
    }
    pub fn parse(s: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|l| l.as_str() == s)
    }
}

/// What one phone may do. Set on the desktop only. The default is the safest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Permissions {
    /// The most a thread this phone starts or writes to may do.
    pub level: Level,
    /// Project folders it can see and use, with everything inside them. None listed: none.
    pub projects: Vec<String>,
    /// May start threads with no project (each gets a new empty folder).
    pub no_project: bool,
    /// May answer "needs you": apply, discard, and carry on a thread that waits for a person.
    /// Writing to a finished thread this phone started itself needs no permission.
    pub answer: bool,
}

/// One request. On the wire: `{"op": "...", ...}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Who the desktop is and what this phone may do. Ask first, and after `not_allowed`.
    Hello,
    List {
        #[serde(default)]
        archived: bool,
    },
    Show {
        id: String,
        /// Only events after this number; 0 for all.
        #[serde(default)]
        after: u64,
    },
    /// Live events. No `after`: from now on. With it: everything missed first.
    Watch {
        #[serde(default)]
        after: Option<Cursor>,
    },
    New(NewReq),
    Send(MessageReq),
    /// Sent when the current run ends, or now if the thread is idle.
    Queue(MessageReq),
    /// Interrupts the current run and continues with this message.
    Steer(MessageReq),
    Delegate(DelegateReq),
    Switch {
        id: String,
        route: Route,
    },
    Cancel {
        id: String,
        /// Its sub-threads too.
        #[serde(default = "yes")]
        children: bool,
    },
    Retry { id: String },
    Settle {
        id: String,
        /// Throw away changes nobody applied. Needs the `answer` permission.
        #[serde(default)]
        force: bool,
    },
    Archive {
        id: String,
        #[serde(default = "yes")]
        on: bool,
    },
    Delete { id: String },
    Group {
        id: String,
        /// "" takes it out of its group.
        #[serde(default)]
        name: String,
    },
    Rename { id: String, title: String },
    Diff { id: String },
    /// Puts the changes into the project folder. `seen` is the `id` of the diff the person was shown, every name in it:
    /// other changes than those are refused, and so are changes with a file that can run something.
    Apply {
        id: String,
        #[serde(default)]
        seen: String,
    },
    Discard { id: String },
    Groups,
    Projects,
    Providers,
    Models,
    Accounts,
    Usage,
    /// Rules that apply to a thread, or the global one, or a group's.
    RulesGet {
        #[serde(default)]
        scope: String,
        #[serde(default)]
        target: String,
    },
    /// For a thread this phone started. "" removes it. Global and group rules are changed at the desk.
    RulesSet {
        scope: String,
        #[serde(default)]
        target: String,
        text: String,
    },
    /// Followed by one raw frame with the bytes, once the desktop says `go`.
    Attach(AttachReq),
    /// The bytes of an attachment: an [`crate::model::Attachment`], then one raw frame.
    Attachment { id: String, attachment: String },
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewReq {
    pub prompt: String,
    /// A folder from `projects`, or one inside it. "" for no project.
    pub project: String,
    pub title: String,
    pub group: String,
    pub route: Route,
    /// Keep it on that provider and account.
    pub pin: bool,
    /// None: this phone's own level, or `sandbox` if that is less.
    pub level: Option<Level>,
    /// off | auto | local | small | medium | large
    pub tier: String,
    /// Upload ids from `attach`.
    pub attachments: Vec<String>,
    /// Your own id for this message (at most 64 of `A-Za-z0-9_-`). Sending it again
    /// gives the first answer again and does nothing else.
    pub client_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MessageReq {
    pub id: String,
    pub prompt: String,
    pub attachments: Vec<String>,
    pub client_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DelegateReq {
    /// The parent.
    pub id: String,
    pub prompt: String,
    pub title: String,
    pub route: Route,
    pub tier: String,
    pub attachments: Vec<String>,
    pub client_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AttachReq {
    pub name: String,
    /// picture | file | text
    pub kind: String,
    pub size: u64,
    /// Lower-case hex SHA-256 of the bytes.
    pub sha256: String,
}

/// `hello`'s answer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hello {
    pub desktop: String,
    pub version: u32,
    /// The name the desktop has for this phone.
    pub device: String,
    pub permissions: Permissions,
    pub max_attachment: u64,
    pub max_attachments: usize,
    /// The desktop's clock, seconds since 1970.
    pub now: u64,
}

/// One row of `projects`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub path: String,
    pub name: String,
}

/// Why something was refused, so a front end can offer the right button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    /// The desktop doesn't know this phone, or the pairing link was wrong or old.
    Unpaired,
    /// It was paired once and has been removed on the desktop.
    Revoked,
    /// Pairing: that isn't the login password of the desktop's user.
    WrongPassword,
    /// The desktop knows it and says no: a permission.
    NotAllowed,
    /// Too many requests. Wait a minute.
    Limited,
    NotFound,
    /// The thread is working or waiting, so this can't be done now.
    Busy,
    TooBig,
    BadRequest,
    /// Old or repeated. The client deals with it by itself.
    Stale,
    /// The hub tried and it didn't work; the words say why.
    Failed,
    /// No answer from the desktop. Made by the client.
    Offline,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LinkError {
    pub code: Code,
    pub message: String,
}

impl LinkError {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        LinkError { code, message: message.into() }
    }
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LinkError {}
