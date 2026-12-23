//! Locked domain ports. Blocking calls run on bounded workers, never on the
//! control loop. This module holds no IO and no vendor types: tracker, chat
//! and runner are domain names, and every identifier is source-scoped where
//! its source could reuse the same spelling.

use serde::{Deserialize, Serialize};
use std::{
    fmt,
    num::{NonZeroU32, NonZeroU64},
    time::Duration,
};

macro_rules! ids {
    ($($name:ident : $ty:ty),*) => {$(
        #[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
        pub struct $name(pub $ty);
    )*};
}
ids!(TicketId:u64, PullId:u64, RunNo:u32, Revision:u64, Seq:u64, At:i64,
     LabelId:String, MentionId:String, ThreadId:String, MessageId:String,
     EffectId:String, Commit:String, Branch:String, Login:String, ChatId:String,
     Repo:String, Url:String, Cursor:String, SourceOffset:u64, Digest:String);

/// Never reusable for a ticket, including after stop, failure or removal.
/// Allocate from the ticket-wide high-water mark, never from live runs only.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub struct RunId {
    pub ticket: TicketId,
    pub number: RunNo,
}

impl RunId {
    pub fn next_after(ticket: &TicketId, seen: &[RunId]) -> RunId {
        let highest = seen
            .iter()
            .filter(|run| &run.ticket == ticket)
            .map(|run| run.number.0)
            .fold(0, |highest, number| highest.max(number));
        RunId {
            ticket: ticket.clone(),
            number: RunNo(highest.saturating_add(1).max(1)),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub enum ErrorKind {
    Invalid,
    Unauthorized,
    Forbidden,
    Missing,
    Conflict,
    Stale,
    Busy,
    Unavailable,
    Timeout,
    IncompleteCopy,
    InvalidReport,
    PushRejected,
    Disconnected,
}

/// One safe plain sentence in `message`. Never raw remote diagnostics.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("{message}")]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
    pub fields: Vec<(String, String)>,
}

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Error {
            kind,
            message: message.into(),
            fields: Vec::new(),
        }
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Error::new(ErrorKind::Invalid, message)
    }
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Error::new(ErrorKind::Unauthorized, message)
    }
    pub fn stale(message: impl Into<String>) -> Self {
        Error::new(ErrorKind::Stale, message)
    }
    pub fn with_fields(mut self, fields: Vec<(String, String)>) -> Self {
        self.fields = fields;
        self
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ErrorKind::Invalid => "invalid",
            ErrorKind::Unauthorized => "unauthorized",
            ErrorKind::Forbidden => "forbidden",
            ErrorKind::Missing => "missing",
            ErrorKind::Conflict => "conflict",
            ErrorKind::Stale => "stale",
            ErrorKind::Busy => "busy",
            ErrorKind::Unavailable => "unavailable",
            ErrorKind::Timeout => "timeout",
            ErrorKind::IncompleteCopy => "incomplete copy",
            ErrorKind::InvalidReport => "invalid report",
            ErrorKind::PushRejected => "push rejected",
            ErrorKind::Disconnected => "disconnected",
        })
    }
}

pub fn normalize_login(login: &str) -> String {
    login.trim().to_ascii_lowercase()
}

pub fn same_login(a: &Login, b: &Login) -> bool {
    normalize_login(&a.0) == normalize_login(&b.0)
}

/// Logins compare case-insensitively everywhere. Normalize on input and
/// compare through these helpers rather than by raw string equality.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Person {
    pub login: Login,
    pub chat: ChatId,
}

impl Person {
    pub fn matches_login(&self, login: &Login) -> bool {
        same_login(&self.login, login)
    }
    pub fn matches_chat(&self, chat: &ChatId) -> bool {
        self.chat == *chat
    }
}

/// The account a chat sender is authorized as, if any person binds it.
pub fn authorized_login(people: &[Person], sender: &ChatId) -> Option<Login> {
    people
        .iter()
        .find(|person| person.matches_chat(sender))
        .map(|person| person.login.clone())
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Models {
    pub planner: String,
    pub implementer: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub repo: Repo,
    pub label: String,
    pub channel: Option<String>,
    pub people: Vec<Person>,
    pub models: Models,
    pub limit_micro_usd: NonZeroU64,
    pub max_concurrent: NonZeroU32,
}

pub const DEFAULT_LIMIT_MICRO_USD: u64 = 1_000_000;
pub type Cost = Option<u64>;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Policy {
    pub bot: Login,
    pub chat_bot: Option<ChatId>,
    pub poll: Duration,
    pub timeout: Duration,
    pub registries: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Versioned<T> {
    pub revision: Revision,
    pub value: T,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Read<T> {
    Unchanged,
    Changed(T),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub enum Source {
    Tracker,
    Chat,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub enum Actor {
    Account(Login),
    Chat(ChatId),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub id: MessageId,
    pub author: Actor,
    pub at: At,
    pub text: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub id: ThreadId,
    pub url: Url,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Mention {
    pub id: MentionId,
    pub thread: Thread,
    pub sender: ChatId,
    pub text: String,
}

/// Saved before any tracker creation. `creation_key` and `label` are part of
/// the durable request so an interrupted creation can be reconciled by key
/// and a bot label can be matched to exactly this intent.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub mention: Mention,
    pub authorized_as: Login,
    pub creation_key: EffectId,
    pub label: String,
    pub opened: Option<TicketId>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    pub id: TicketId,
    pub title: String,
    pub body: String,
    pub url: Url,
    pub open: bool,
    pub labelled: bool,
    pub conversation: Vec<Message>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum PullState {
    Open,
    Closed,
    Merged,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Pull {
    pub id: PullId,
    pub url: Url,
    pub head: Commit,
    pub state: PullState,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Change {
    Labelled {
        ticket: TicketId,
        event: LabelId,
        by: Login,
        request: Option<MentionId>,
    },
    Unlabelled(TicketId),
    Closed(TicketId),
    Updated(TicketId),
    PullChanged(Pull),
    Reply(TicketId, Message),
    Mention(Mention),
    ThreadReply(ThreadId, Message),
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub enum Feed {
    Repository,
    Channel(String),
    Thread(ThreadId),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Batch {
    pub changes: Vec<Change>,
    pub next: Cursor,
}

/// Per-source conversation boundary captured in `Input`. A reply is newer
/// than the boundary only within its own source: strictly after `at`, or at
/// the same instant with a later message id. Equal timestamps never cross
/// sources, and an old reply delivered late cannot supersede a run.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SourceBoundary {
    pub source: Source,
    pub cursor: Option<Cursor>,
    pub last_at: At,
    pub last_id: Option<MessageId>,
}

impl SourceBoundary {
    pub fn is_newer(&self, source: Source, message: &Message) -> bool {
        if self.source != source {
            return false;
        }
        match &self.last_id {
            None => message.at.0 >= self.last_at.0,
            Some(last) => {
                message.at.0 > self.last_at.0
                    || (message.at.0 == self.last_at.0 && message.id.0.as_str() > last.0.as_str())
            }
        }
    }
    pub fn advance(&mut self, message: &Message) {
        if message.at.0 > self.last_at.0
            || (message.at.0 == self.last_at.0
                && self
                    .last_id
                    .as_ref()
                    .is_none_or(|last| message.id.0.as_str() > last.0.as_str()))
        {
            self.last_at = message.at.clone();
            self.last_id = Some(message.id.clone());
        }
    }
}

/// Whether any authorized reply arriving after the boundary should coalesce
/// into one replacement input. Callers refresh both sources first.
pub fn has_new_reply(boundaries: &[SourceBoundary], source: Source, message: &Message) -> bool {
    boundaries
        .iter()
        .any(|boundary| boundary.is_newer(source, message))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Input {
    pub issue: Issue,
    pub thread_messages: Vec<Message>,
    pub boundaries: Vec<SourceBoundary>,
    pub base: Commit,
    pub models: Models,
    pub limit_micro_usd: NonZeroU64,
    pub timeout: Duration,
    pub registries: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum Stage {
    Planning,
    Working,
    Checking,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Signal {
    pub stage: Stage,
    pub at: At,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct History {
    pub run: RunNo,
    pub at: At,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum StopReason {
    Person,
    Unlabelled,
    Closed,
    PullClosed,
    Superseded,
}

/// CI authorization is bound to the requesting login, an open pull and the
/// exact head at request time. A later head, a different requester, or a
/// pull that is no longer open never inherits it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Ci {
    NotRun,
    Requested {
        by: Login,
        pull: PullId,
        head: Commit,
    },
    Allowed {
        by: Login,
        pull: PullId,
        head: Commit,
    },
}

impl Ci {
    pub fn request(by: &Login, pull: &Pull) -> Result<Ci> {
        if normalize_login(&by.0).is_empty() {
            return Err(Error::invalid("CI requester is empty."));
        }
        if pull.state != PullState::Open {
            return Err(Error::unauthorized("CI requires an open pull."));
        }
        if pull.head.0.trim().is_empty() {
            return Err(Error::invalid("CI pull head is empty."));
        }
        Ok(Ci::Requested {
            by: by.clone(),
            pull: pull.id.clone(),
            head: pull.head.clone(),
        })
    }

    pub fn allow(&self, by: &Login, pull: &Pull) -> Result<Ci> {
        let (requested_by, requested_pull, requested_head) = match self {
            Ci::Requested { by, pull, head } => (by, pull, head),
            Ci::Allowed { .. } => return Err(Error::invalid("CI is already allowed.")),
            Ci::NotRun => return Err(Error::unauthorized("CI has not been requested.")),
        };
        if !same_login(requested_by, by) {
            return Err(Error::unauthorized(
                "CI requester does not match the saved requester.",
            ));
        }
        if pull.state != PullState::Open {
            return Err(Error::unauthorized("CI requires an open pull."));
        }
        if &pull.id != requested_pull {
            return Err(Error::unauthorized("CI pull does not match the request."));
        }
        if &pull.head != requested_head {
            return Err(Error::stale("CI head changed since the request."));
        }
        Ok(Ci::Allowed {
            by: by.clone(),
            pull: pull.id.clone(),
            head: pull.head.clone(),
        })
    }

    pub fn can_run(&self) -> bool {
        matches!(self, Ci::Allowed { .. })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum Status {
    Queued,
    Running,
    Question,
    NoPr,
    PrOpen,
    Merged,
    Failed,
    Stopped,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Phase {
    Queued,
    Starting,
    Executing,
    Checking,
    Publishing,
    Ended(Outcome),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    pub id: MessageId,
    pub at: At,
}

/// One destination's receipt for a question, in actual delivery order.
/// `order` is the ticket-wide delivery sequence, so answers posted to two
/// destinations can be ordered across both.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DestinationReceipt {
    pub destination: Destination,
    pub receipt: Receipt,
    pub order: Seq,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Outcome {
    Question {
        question: String,
        recommendation: String,
        posted: Vec<DestinationReceipt>,
    },
    NoPr {
        evidence: String,
    },
    Pull {
        pull: Pull,
        unfinished: bool,
        ci: Ci,
    },
    Failed(String),
    Stopped(StopReason),
}

impl Outcome {
    pub fn question_receipts(&self) -> &[DestinationReceipt] {
        match self {
            Outcome::Question { posted, .. } => posted,
            _ => &[],
        }
    }
}

/// Durable publishing state. The completion is stored before any delivery,
/// receipts are recorded per destination by stable key across crashes, and
/// `Remove` may be enqueued only from the commit that records the last
/// required publication together with the terminal outcome.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Publishing {
    NotStarted,
    Stored {
        completion: Box<Completion>,
    },
    Publishing {
        completion: Box<Completion>,
        receipts: Vec<DestinationReceipt>,
    },
    Complete {
        receipts: Vec<DestinationReceipt>,
    },
}

impl Publishing {
    pub fn store(completion: Completion) -> Publishing {
        Publishing::Stored {
            completion: Box::new(completion),
        }
    }

    pub fn completion(&self) -> Option<&Completion> {
        match self {
            Publishing::Stored { completion } | Publishing::Publishing { completion, .. } => {
                Some(completion)
            }
            Publishing::NotStarted | Publishing::Complete { .. } => None,
        }
    }

    pub fn receipts(&self) -> &[DestinationReceipt] {
        match self {
            Publishing::Publishing { receipts, .. } | Publishing::Complete { receipts } => receipts,
            Publishing::NotStarted | Publishing::Stored { .. } => &[],
        }
    }

    /// Record a required receipt durably. Preserves the original receipt by
    /// stable destination key: a retry never replaces an accepted receipt.
    pub fn record(&mut self, incoming: DestinationReceipt) -> Result<()> {
        match self {
            Publishing::Stored { completion } => {
                let completion = completion.clone();
                *self = Publishing::Publishing {
                    completion,
                    receipts: Vec::new(),
                };
            }
            Publishing::Publishing { .. } => {}
            Publishing::Complete { .. } | Publishing::NotStarted => {
                return Err(Error::invalid(
                    "No stored completion is waiting for publication.",
                ));
            }
        }
        let receipts = match self {
            Publishing::Publishing { receipts, .. } => receipts,
            _ => {
                return Err(Error::invalid(
                    "No stored completion is waiting for publication.",
                ));
            }
        };
        if receipts
            .iter()
            .any(|existing| existing.destination == incoming.destination)
        {
            return Ok(());
        }
        receipts.push(incoming);
        receipts.sort_by_key(|receipt| receipt.order.0);
        Ok(())
    }

    pub fn is_complete(&self, required: &[Destination]) -> bool {
        required
            .iter()
            .all(|want| self.receipts().iter().any(|got| &got.destination == want))
    }

    pub fn finish(&mut self, required: &[Destination]) -> Result<()> {
        if !self.is_complete(required) {
            return Err(Error::invalid(
                "Required publications are not all recorded.",
            ));
        }
        let receipts = self.receipts().to_vec();
        *self = Publishing::Complete { receipts };
        Ok(())
    }

    /// Gate for enqueueing `Remove`: terminal outcome recorded and every
    /// required destination receipt durably present.
    pub fn can_enqueue_remove(&self, required: &[Destination], terminal: bool) -> Result<()> {
        if !terminal {
            return Err(Error::invalid("Remove requires a terminal outcome."));
        }
        if !matches!(self, Publishing::Complete { .. }) || !self.is_complete(required) {
            return Err(Error::invalid(
                "Remove requires the last required publication.",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Details {
    pub title: String,
    pub summary: String,
    pub tested: Vec<String>,
    pub untested: Vec<String>,
    pub decisions: Vec<String>,
    pub plan: String,
    pub models: Option<Models>,
    pub cost: Cost,
}

/// Fence for every transition, delivery, stage write and output write.
/// All four parts must match the live run: current `RunId`, permitted
/// phase, expected ticket revision and the pending effect key. Stop or
/// replacement invalidates pending writes; generation-specific cleanup
/// (`Remove` for that exact run) is the only retained write.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RunFence {
    pub run: RunId,
    pub phase: Phase,
    pub revision: Revision,
    pub pending_key: EffectId,
}

pub fn permitted_transition(from: &Phase, to: &Phase) -> bool {
    use Phase::*;
    matches!(
        (from, to),
        (Queued, Starting)
            | (Starting, Executing)
            | (Executing, Checking)
            | (Checking, Publishing)
            | (Executing, Publishing)
            | (Publishing, Ended(_))
            | (Queued, Ended(_))
            | (Starting, Ended(_))
            | (Executing, Ended(_))
            | (Checking, Ended(_))
    )
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub id: RunId,
    pub phase: Phase,
    pub queued: At,
    pub started: Option<At>,
    pub ended: Option<At>,
    pub signals: Vec<Signal>,
    pub input: Option<Input>,
    pub details: Option<Details>,
    pub superseded: bool,
    pub publishing: Publishing,
}

impl Run {
    pub fn fence(&self, revision: Revision, pending_key: EffectId) -> RunFence {
        RunFence {
            run: self.id.clone(),
            phase: self.phase.clone(),
            revision,
            pending_key,
        }
    }

    fn check_fence(&self, fence: &RunFence, expected_revision: &Revision) -> Result<()> {
        if self.id != fence.run {
            return Err(Error::stale("Run is no longer current."));
        }
        if self.superseded {
            return Err(Error::stale("Run has been superseded."));
        }
        if fence.revision != *expected_revision {
            return Err(Error::stale("Ticket revision changed."));
        }
        if fence.pending_key.0.trim().is_empty() {
            return Err(Error::invalid("Pending key is empty."));
        }
        Ok(())
    }

    /// Ordinary transition: requires current run, the phase recorded in the
    /// fence, the expected revision, a pending key, and a permitted move.
    pub fn transition(
        &mut self,
        fence: &RunFence,
        expected_revision: &Revision,
        to: Phase,
    ) -> Result<()> {
        self.check_fence(fence, expected_revision)?;
        if self.phase != fence.phase {
            return Err(Error::stale("Run phase changed."));
        }
        if !permitted_transition(&self.phase, &to) {
            return Err(Error::invalid("Phase transition is not permitted."));
        }
        self.phase = to;
        Ok(())
    }

    /// Stage and output writes are fenced exactly like transitions, and a
    /// terminal or superseded run accepts no further writes at all. A late
    /// finish from an old generation therefore cannot overwrite new state.
    pub fn check_write(&self, fence: &RunFence, expected_revision: &Revision) -> Result<()> {
        self.check_fence(fence, expected_revision)?;
        if self.phase != fence.phase {
            return Err(Error::stale("Run phase changed."));
        }
        if matches!(self.phase, Phase::Ended(_)) {
            return Err(Error::stale("Run has ended."));
        }
        Ok(())
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self.phase, Phase::Ended(_))
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Ticket {
    pub issue: Issue,
    pub issue_cursor: Option<Cursor>,
    pub thread: Option<Thread>,
    pub replies: Vec<Message>,
    pub created: At,
    pub updated: At,
    pub current: Run,
    pub dismissed: bool,
    pub total_cost: Cost,
    pub timeline: Vec<History>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum Group {
    Needs,
    Working,
    Done,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum Action {
    Review,
    Answer,
    Retry,
    None,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub ticket: Ticket,
    pub group: Group,
    pub status: Status,
    pub action: Action,
    pub instruction: String,
    pub link: Option<Url>,
    pub can_stop: bool,
    pub can_retry: bool,
    pub can_dismiss: bool,
    pub can_run_ci: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Command {
    Stop(TicketId),
    Retry(TicketId),
    Dismiss(TicketId),
    RunCi(TicketId),
    Pause,
    Resume,
    Configure(Settings),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Claim {
    Pull,
    Question {
        question: String,
        recommendation: String,
    },
    NoPr(String),
}

/// Missing and malformed reports stay distinct from an invalid claim, so a
/// worker failure is never silently read as a claim the engine rejected.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Report {
    Missing,
    Malformed,
    InvalidClaim(String),
    Claimed(Claim, Box<Details>),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Exit {
    Success,
    Crash(i32),
    Timeout,
    WrapperFailure(String),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Patch(pub Vec<u8>);

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Completion {
    pub exit: Exit,
    pub report: Report,
    pub patch: Patch,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Job {
    Absent,
    Active,
    Finished(Box<Completion>),
    Failed(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum Rejection {
    Workflow,
    Metadata,
    Outside,
    Symlink,
    Submodule,
    Mode,
    InvalidPatch,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Checked {
    pub base: Commit,
    pub tree: Digest,
    pub patch: Patch,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum PatchCheck {
    Empty,
    Refused(Rejection),
    Accepted(Checked),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Proposal {
    pub base: Commit,
    pub head: Commit,
    pub branch: Branch,
    pub title: String,
    pub body: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum Kind {
    Read,
    Plan,
    Edit,
    Run,
    Say,
    Raw,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub at: At,
    pub kind: Kind,
    pub text: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Record {
    Stage(Signal),
    Output(Line),
}

/// Ticket-wide sequence: unique and monotonic across all runs of a ticket,
/// assigned once when a record is committed. A replay of the same source
/// offset never receives a second sequence.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Output {
    pub seq: Seq,
    pub line: Line,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub lines: Vec<Output>,
    pub next: Seq,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Event {
    Database,
    Job(RunId),
    Logs(RunId),
    Timer,
    Shutdown,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub enum Destination {
    Issue(TicketId),
    Thread(ThreadId),
}

/// Durable effects. `Remove` is enqueued only in the commit recording the
/// last required publication and the terminal outcome; stop and supersession
/// commit cancellation before cleanup and suppress late publication.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Effect {
    Open(MentionId),
    EnsureLabel {
        ticket: TicketId,
        label: String,
    },
    Start(RunId),
    Remove(RunId),
    Check(RunId, Completion),
    Push(RunId, Branch, Checked),
    Propose(RunId, Proposal),
    /// CI delivery carries the requester beside the pull and exact head.
    Allow {
        pull: PullId,
        head: Commit,
        requester: Login,
    },
    Notify(Destination, String),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub key: EffectId,
    pub owner: Option<RunId>,
    pub effect: Effect,
    pub retry_at: Option<At>,
    pub last_failure: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub enum Seen {
    Label(LabelId),
    Mention(MentionId),
    Reply(MessageId),
}

impl Seen {
    pub fn label(event: &LabelId) -> Seen {
        Seen::Label(event.clone())
    }
}

/// Refusals deduplicate by event: an unmatched bot label is refused once
/// per label event, not once per delivery attempt.
pub fn refusal_seen(seen: &[Seen], event: &LabelId) -> bool {
    seen.contains(&Seen::Label(event.clone()))
}

/// Bot-label provenance. A label authorizes admission only when all of these
/// hold: the saved request is bound to this exact ticket, the labeler is
/// the actual bot (case-insensitive), and the label matches the saved
/// intent. A copied request marker, an unbound request, or a merely
/// allowlisted bot never authorizes another ticket.
pub fn authorize_label(
    request: &Request,
    ticket: &TicketId,
    by_bot: &Login,
    bot: &Login,
    label: &str,
) -> Result<()> {
    match &request.opened {
        Some(bound) if bound == ticket => {}
        _ => {
            return Err(Error::unauthorized(
                "Label does not match a bound request for this ticket.",
            ));
        }
    }
    if !same_login(by_bot, bot) {
        return Err(Error::unauthorized("Label was not applied by the bot."));
    }
    if normalize_login(label) != normalize_login(&request.label) {
        return Err(Error::unauthorized(
            "Label does not match the saved intent.",
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Control {
    pub settings: Settings,
    pub paused: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Work {
    pub control: Versioned<Control>,
    pub active: Vec<Versioned<Ticket>>,
    pub feeds: Vec<(Feed, Option<Cursor>)>,
    pub pending: Vec<Pending>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Update {
    pub control_revision: Revision,
    pub control: Option<Control>,
    /// None as expected revision means insert only. Replacing a run archives it.
    pub tickets: Vec<(Option<Revision>, Ticket)>,
    pub requests: Vec<Request>,
    pub seen: Vec<Seen>,
    pub advance: Option<(Feed, Option<Cursor>, Cursor)>,
    pub enqueue: Vec<Pending>,
    pub acknowledge: Vec<EffectId>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub control: Control,
    pub tickets: Vec<Ticket>,
}

pub trait Store {
    /// Pending work and live subscriptions only. Include waiting questions and open pulls.
    fn work(&self) -> Result<Work>;
    /// Fetch on demand, including archived ticket heads on relabel or retry.
    fn ticket(&self, id: &TicketId) -> Result<Option<Versioned<Ticket>>>;
    /// Authenticate bot labels against the durable request, including an interrupted open.
    fn request(&self, id: &MentionId) -> Result<Option<Request>>;
    /// Skip duplicates before reducing a batch. Commit rechecks uniqueness.
    fn seen(&self, event: &Seen) -> Result<bool>;
    /// Atomic compare and swap, including cursor, dedup, effects and wake.
    /// Serialize capacity and pause checks inside the commit. Reject stale
    /// runs and invalidate stale effects except generation-specific cleanup.
    /// Offset advancement and the record it covers commit together; a replay
    /// of a committed offset is a no-op and never takes a second sequence.
    fn commit(&self, update: Update) -> Result<Revision>;
    /// Run slow checks outside dispatch, then commit against the original
    /// revision. For external writes only, recheck run fence (current
    /// `RunId`, permitted phase, expected revision, pending key) under a
    /// per-ticket dispatch lock. Bound delivery time and serialize with stop
    /// and replacement. Retry ambiguous delivery by stable key and recover
    /// accepted remote objects by that key.
    fn dispatch(
        &self,
        key: &EffectId,
        deliver: &mut dyn FnMut(&Pending) -> Result<Update>,
    ) -> Result<Revision>;
    /// Conditional full snapshot or changed tickets since a revision, including control.
    fn snapshot(
        &self,
        after: Option<&Revision>,
        changes_only: bool,
    ) -> Result<Read<Versioned<Snapshot>>>;
    /// Exclusive ticket-wide sequence, oldest first. Empty page preserves the cursor.
    fn output(&self, ticket: &TicketId, after: Seq, limit: NonZeroU32) -> Result<Page>;
    /// Resume trusted records at the last committed source position for this run.
    fn offset(&self, run: &RunId) -> Result<SourceOffset>;
}

pub trait Tracker {
    /// Conditional repository-wide label, issue, reply and pull deltas.
    /// Cursor covers pagination and validators. Replay until committed,
    /// independent of run history.
    fn changes(&self, since: Option<&Cursor>) -> Result<Read<Batch>>;
    /// Conditional complete conversation on admission or reconciliation.
    fn issue(&self, id: &TicketId, known: Option<&Cursor>) -> Result<Read<(Issue, Cursor)>>;
    /// Create only. The caller saves sender, login, thread, label and
    /// creation key before calling; reconcile an interrupted creation by
    /// that key before creating again. Atomically bind the returned ticket
    /// to the request once, then queue labelling as its own effect.
    fn ensure_issue(&self, key: &EffectId, request: &Request) -> Result<Issue>;
    /// Label only, for an already bound ticket. Idempotent by key and
    /// ticket: reapplying the saved label intent succeeds without creating
    /// a second label event worth re-admitting.
    fn ensure_label(&self, key: &EffectId, ticket: &TicketId, label: &str) -> Result<()>;
    /// Recover by key and exact head, including closed pulls. CI stays gated.
    fn propose(&self, key: &EffectId, ticket: &TicketId, proposal: &Proposal) -> Result<Pull>;
    /// Only for a saved authorized request: the requester, an open pull and
    /// the exact head must all match the durable CI state at dispatch time.
    /// Repeat safely by key.
    fn allow_ci(
        &self,
        key: &EffectId,
        pull: &PullId,
        head: &Commit,
        requester: &Login,
    ) -> Result<()>;
}

pub trait Chat {
    /// Conditional mentions or active thread replies, source-scoped by
    /// channel and thread. Replay from the saved cursor; a reply read here
    /// can be compared against the per-source boundary in `Input`.
    fn changes(
        &self,
        channel: &str,
        thread: Option<&ThreadId>,
        since: Option<&Cursor>,
    ) -> Result<Read<Batch>>;
}

pub trait Notifier {
    /// Reconcile destination and stable key before posting. Each destination
    /// returns its own receipt; the caller records every required receipt
    /// durably in actual delivery order before any dependent step.
    fn post(&self, key: &EffectId, to: &Destination, text: &str) -> Result<Receipt>;
}

pub trait Runner {
    /// Ensure one isolated, metered two-stage job per run with a verified base copy.
    ///
    /// Isolation and egress invariants, verified in the runner and image
    /// without adding infrastructure types to core:
    /// 1. The base is a fixed commit verified before the clean planner reset;
    ///    a moved or unverified base fails closed.
    /// 2. Stage signals and exit status come from the trusted wrapper, and
    ///    output comes from an independent collector, under one shared timeout.
    /// 3. DNS resolution stays blocked inside the agent. Permitted endpoints
    ///    are resolved outside the agent and supplied as IPs.
    /// 4. Clone waits for verified general internet access; Postgres blocks
    ///    until its own readiness check passes. Setup failure fails closed.
    /// 5. Metering runs as another user, owns the only model key, serializes
    ///    paid calls, enforces the positive shared cap, and redacts gateway
    ///    errors before any output reaches the sink.
    ///
    /// #18 to #23 apply at this boundary; core only passes domain values.
    fn ensure(&self, run: &RunId, input: &Input) -> Result<()>;
    /// Read current state and the independent collector even after timeout.
    /// The same isolation, egress and metering invariants as `ensure` hold
    /// for the whole life of the job: no DNS inside the agent, endpoints by
    /// supplied IP only, clone gating, fail-closed setup, and gateway errors
    /// redacted before output. Collector output stays separate from job
    /// control so a crashed agent cannot forge its own completion.
    fn inspect(&self, run: &RunId) -> Result<Job>;
    /// Delete only this generation and its inputs. Absence succeeds. Called
    /// only after trusted logs are drained and, for normal completion, after
    /// the last required publication; cancellation cleanup uses the exact
    /// run id and never a reused one.
    fn remove(&self, run: &RunId) -> Result<()>;
    /// Follow trusted stages and sanitized lines separately from job control.
    /// Replay after offset. Return on completion, cancellation, disconnect or sink rejection.
    fn follow(&self, run: &RunId, after: SourceOffset, sink: &mut dyn OutputSink) -> Result<()>;
}

pub trait OutputSink {
    /// Atomically fence run (current `RunId`, permitted phase, expected
    /// revision, pending key), dedup by source offset, save the signal or
    /// assign the ticket-wide sequence, and wake. Offset and record persist
    /// together in the same commit.
    fn append(&mut self, run: &RunId, position: SourceOffset, record: Record) -> Result<()>;
}

pub trait Git {
    /// Fresh default tip once per admitted run. Persist before creating the job.
    fn base(&self) -> Result<Commit>;
    /// Clean hookless base, inspect both paths and modes, drop generated additions.
    /// Check actual tree delta and complete binary copy. Preserve unchanged links and executable bits.
    fn check(&self, base: &Commit, patch: &Patch) -> Result<PatchCheck>;
    /// Reverify checked tree, publish only to gated branch. Recover exact remote head.
    /// Divergence or rejection fails. Never overwrite an unrelated branch.
    fn push(&self, key: &EffectId, branch: &Branch, checked: &Checked) -> Result<Commit>;
}

pub trait Clock {
    /// Unix time for observed transitions, never infer missing stages.
    fn now(&self) -> At;
}

pub trait Wake {
    /// Independent subscription per reader. Hints only, reread truth on timeout.
    /// Timed reconciliation runs alongside these hints so a missed hint
    /// cannot stall the loop.
    fn wait(&mut self, max_wait: Duration) -> Result<Event>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(value: &str) -> Login {
        Login(value.to_string())
    }

    fn request(opened: Option<u64>) -> Request {
        Request {
            mention: Mention {
                id: MentionId("m1".to_string()),
                thread: Thread {
                    id: ThreadId("t1".to_string()),
                    url: Url("https://chat.example/t1".to_string()),
                },
                sender: ChatId("U1".to_string()),
                text: "fix it".to_string(),
            },
            authorized_as: login("Alice"),
            creation_key: EffectId("create-1".to_string()),
            label: "ttf".to_string(),
            opened: opened.map(TicketId),
        }
    }

    fn run(phase: Phase) -> Run {
        Run {
            id: RunId {
                ticket: TicketId(7),
                number: RunNo(2),
            },
            phase,
            queued: At(10),
            started: None,
            ended: None,
            signals: Vec::new(),
            input: None,
            details: None,
            superseded: false,
            publishing: Publishing::NotStarted,
        }
    }

    fn pull(state: PullState, head: &str) -> Pull {
        Pull {
            id: PullId(3),
            url: Url("https://tracker.example/pr/3".to_string()),
            head: Commit(head.to_string()),
            state,
        }
    }

    fn completion() -> Completion {
        Completion {
            exit: Exit::Success,
            report: Report::Missing,
            patch: Patch(Vec::new()),
        }
    }

    fn dest_receipt(destination: Destination, order: u64) -> DestinationReceipt {
        DestinationReceipt {
            destination,
            receipt: Receipt {
                id: MessageId(format!("msg-{order}")),
                at: At(20),
            },
            order: Seq(order),
        }
    }

    #[test]
    fn login_matching_is_case_insensitive() {
        let person = Person {
            login: login("Alice"),
            chat: ChatId("U1".to_string()),
        };
        assert!(person.matches_login(&login("ALICE")));
        assert!(person.matches_login(&login(" alice ")));
        assert!(!person.matches_login(&login("bob")));
        assert_eq!(
            authorized_login(&[person], &ChatId("U1".to_string())),
            Some(login("Alice"))
        );
        assert_eq!(authorized_login(&[], &ChatId("U9".to_string())), None);
    }

    #[test]
    fn bot_label_requires_bound_ticket_even_from_the_bot() {
        let unbound = request(None);
        assert_eq!(
            authorize_label(
                &unbound,
                &TicketId(7),
                &login("TTFBOT"),
                &login("ttfbot"),
                "ttf"
            )
            .map_err(|error| error.kind),
            Err(ErrorKind::Unauthorized)
        );
        let bound = request(Some(7));
        assert!(authorize_label(
            &bound,
            &TicketId(8),
            &login("ttfbot"),
            &login("ttfbot"),
            "ttf"
        )
        .is_err());
    }

    #[test]
    fn bot_label_requires_actual_bot_and_saved_intent() {
        let bound = request(Some(7));
        assert!(authorize_label(
            &bound,
            &TicketId(7),
            &login("TTFBOT"),
            &login("ttfbot"),
            "TTF"
        )
        .is_ok());
        assert!(authorize_label(
            &bound,
            &TicketId(7),
            &login("someone"),
            &login("ttfbot"),
            "ttf"
        )
        .is_err());
        assert!(authorize_label(
            &bound,
            &TicketId(7),
            &login("ttfbot"),
            &login("ttfbot"),
            "other"
        )
        .is_err());
    }

    #[test]
    fn refusal_deduplicates_by_label_event() {
        let seen = vec![Seen::label(&LabelId("e1".to_string()))];
        assert!(refusal_seen(&seen, &LabelId("e1".to_string())));
        assert!(!refusal_seen(&seen, &LabelId("e2".to_string())));
    }

    #[test]
    fn run_id_is_never_reused_after_stop() {
        let stopped = RunId {
            ticket: TicketId(7),
            number: RunNo(2),
        };
        let next = RunId::next_after(&TicketId(7), &[stopped]);
        assert_eq!(next.number, RunNo(3));
        assert_eq!(RunId::next_after(&TicketId(7), &[]).number, RunNo(1));
        let other_ticket = RunId {
            ticket: TicketId(9),
            number: RunNo(5),
        };
        assert_eq!(
            RunId::next_after(&TicketId(7), &[other_ticket]).number,
            RunNo(1)
        );
    }

    #[test]
    fn fence_rejects_stale_run_revision_and_empty_key() {
        let mut current = run(Phase::Executing);
        let revision = Revision(4);
        let fence = current.fence(revision.clone(), EffectId("k1".to_string()));
        assert!(current
            .transition(&fence, &revision, Phase::Checking)
            .is_ok());
        let mut stale_run = run(Phase::Executing);
        let mut wrong = fence.clone();
        wrong.run.number = RunNo(1);
        assert!(stale_run
            .transition(&wrong, &revision, Phase::Checking)
            .is_err());
        assert!(stale_run
            .transition(&fence, &Revision(9), Phase::Checking)
            .is_err());
        let empty_key = RunFence {
            pending_key: EffectId(" ".to_string()),
            ..fence.clone()
        };
        assert!(stale_run
            .transition(&empty_key, &revision, Phase::Checking)
            .is_err());
    }

    #[test]
    fn transitions_are_permitted_and_terminal_writes_are_fenced() {
        let revision = Revision(1);
        let mut current = run(Phase::Queued);
        let fence = current.fence(revision.clone(), EffectId("k".to_string()));
        assert!(current
            .transition(&fence, &revision, Phase::Executing)
            .is_err());
        assert!(current.check_write(&fence, &revision).is_ok());
        let mut ended = run(Phase::Ended(Outcome::Failed("boom".to_string())));
        let ended_fence = ended.fence(revision.clone(), EffectId("k".to_string()));
        assert!(ended.check_write(&ended_fence, &revision).is_err());
        assert!(ended
            .transition(&ended_fence, &revision, Phase::Executing)
            .is_err());
        let mut superseded = run(Phase::Executing);
        superseded.superseded = true;
        let fence = superseded.fence(revision.clone(), EffectId("k".to_string()));
        assert!(superseded.check_write(&fence, &revision).is_err());
    }

    #[test]
    fn ci_binds_requester_open_pull_and_exact_head() {
        let open = pull(PullState::Open, "abc");
        assert!(Ci::request(&login("Alice"), &pull(PullState::Merged, "abc")).is_err());
        let requested = Ci::request(&login("Alice"), &open);
        assert_eq!(requested.map(|ci| ci.can_run()), Ok(false));
        let requested = match Ci::request(&login("Alice"), &open) {
            Ok(ci) => ci,
            Err(error) => {
                assert!(error.message.contains("pull"));
                Ci::NotRun
            }
        };
        assert!(requested.allow(&login("bob"), &open).is_err());
        assert_eq!(
            requested
                .allow(&login("ALICE"), &pull(PullState::Open, "def"))
                .map_err(|error| error.kind),
            Err(ErrorKind::Stale)
        );
        assert!(requested
            .allow(&login("alice"), &pull(PullState::Closed, "abc"))
            .is_err());
        let allowed = requested.allow(&login("ALICE"), &open);
        assert_eq!(allowed.as_ref().map(|ci| ci.can_run()), Ok(true));
    }

    #[test]
    fn ci_allow_without_request_is_rejected() {
        assert!(Ci::NotRun
            .allow(&login("Alice"), &pull(PullState::Open, "abc"))
            .is_err());
    }

    #[test]
    fn publishing_requires_stored_completion_before_remove() {
        let mut publishing = Publishing::NotStarted;
        assert!(publishing
            .record(dest_receipt(Destination::Issue(TicketId(7)), 1))
            .is_err());
        let required = vec![
            Destination::Issue(TicketId(7)),
            Destination::Thread(ThreadId("t1".to_string())),
        ];
        publishing = Publishing::store(completion());
        assert!(publishing.can_enqueue_remove(&required, true).is_err());
        assert!(publishing
            .record(dest_receipt(
                Destination::Thread(ThreadId("t1".to_string())),
                2
            ))
            .is_ok());
        assert!(publishing
            .record(dest_receipt(Destination::Issue(TicketId(7)), 1))
            .is_ok());
        assert!(publishing.can_enqueue_remove(&required, true).is_err());
        assert_eq!(
            publishing
                .receipts()
                .iter()
                .map(|receipt| receipt.order.0)
                .collect::<Vec<u64>>(),
            vec![1, 2]
        );
        assert!(publishing.finish(&required).is_ok());
        assert!(publishing.can_enqueue_remove(&required, false).is_err());
        assert!(publishing.can_enqueue_remove(&required, true).is_ok());
    }

    #[test]
    fn duplicate_receipt_keeps_the_original() {
        let mut publishing = Publishing::store(completion());
        let first = dest_receipt(Destination::Issue(TicketId(7)), 1);
        assert!(publishing.record(first.clone()).is_ok());
        let mut retry = first;
        retry.receipt.id = MessageId("other".to_string());
        assert!(publishing.record(retry).is_ok());
        assert_eq!(publishing.receipts().len(), 1);
        assert_eq!(publishing.receipts()[0].receipt.id.0, "msg-1");
    }

    #[test]
    fn boundary_compares_within_source_at_equal_timestamps() {
        let boundary = SourceBoundary {
            source: Source::Tracker,
            cursor: None,
            last_at: At(10),
            last_id: Some(MessageId("m2".to_string())),
        };
        let chat_message = Message {
            id: MessageId("m9".to_string()),
            author: Actor::Chat(ChatId("U1".to_string())),
            at: At(10),
            text: "hi".to_string(),
        };
        let same = Message {
            id: MessageId("m2".to_string()),
            author: Actor::Account(login("Alice")),
            at: At(10),
            text: "hi".to_string(),
        };
        let newer = Message {
            id: MessageId("m3".to_string()),
            author: Actor::Account(login("Alice")),
            at: At(10),
            text: "hi".to_string(),
        };
        let late_old = Message {
            id: MessageId("m9".to_string()),
            author: Actor::Account(login("Alice")),
            at: At(9),
            text: "hi".to_string(),
        };
        assert!(!boundary.is_newer(Source::Chat, &chat_message));
        assert!(!boundary.is_newer(Source::Tracker, &same));
        assert!(boundary.is_newer(Source::Tracker, &newer));
        assert!(!boundary.is_newer(Source::Tracker, &late_old));
        assert!(has_new_reply(&[boundary], Source::Tracker, &newer));
    }

    #[test]
    fn missing_malformed_and_invalid_claim_reports_stay_distinct() {
        assert_ne!(Report::Missing, Report::Malformed);
        assert_ne!(Report::Missing, Report::InvalidClaim("x".to_string()));
        assert_ne!(Report::Malformed, Report::InvalidClaim("x".to_string()));
    }
}
