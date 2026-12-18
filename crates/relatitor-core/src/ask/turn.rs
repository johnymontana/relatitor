//! One Ask conversation and its current question (issue #60, ADR-0032).
//!
//! Poll a [`Turn`] with the workspace's current session. The network worker
//! owns only a prompt and a client. It never keeps the database busy while
//! waiting for a reply. Only the session thread sees the database.

use std::fmt;
use std::sync::{Arc, mpsc};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant, SystemTime};

use super::{
    AskContext, DEFAULT_CONTEXT_BYTES, context,
    draft::{self, Draft, Rejection},
};
use crate::model::{Message, ModelClient, ModelError, Prompt, Usage};
use crate::result::{Notification, ResultSet};
use crate::session::{
    CancelToken, DEFAULT_TIMEOUT, Explained, Namespace, Pending, RunOptions, Session, SessionError,
};
use crate::settings::AiDataSwitches;

/// Includes the initial generation.
pub const MAX_ATTEMPTS: usize = 4;

/// The current choices for this database. Context and execution both use
/// the data namespace and the session's own safe mode.
pub struct Question {
    pub text: String,
    pub model: String,
    pub switches: AiDataSwitches,
    pub options: RunOptions,
}

fn effective_options(mut options: RunOptions) -> RunOptions {
    options.timeout = Some(
        options
            .timeout
            .filter(|d| !d.is_zero())
            .unwrap_or(DEFAULT_TIMEOUT),
    );
    options.namespace = Namespace::Data;
    options.safe_mode = None;
    options
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewChange {
    Unchanged,
    Context,
    Draft,
}

/// Previous questions and the latest answer for one open session. Start
/// clean with `Conversation::default()`. Replacing the session also starts
/// clean, including when two in-memory stores have the same location.
#[derive(Clone, Default)]
pub struct Conversation {
    session: Option<ThreadId>,
    history: Vec<Exchange>,
    latest: Option<Arc<ResultSet>>,
}

#[derive(Clone, serde::Serialize)]
struct Exchange {
    question: String,
    // A draft generated with optional data could mention it in an alias
    // or comment. No such draft or its parameters enter future prompts.
    #[serde(skip_serializing_if = "Option::is_none")]
    statement: Option<String>,
}

/// The final draft and its values are in [`Trace::final_draft`].
pub enum Outcome {
    Rows(Arc<ResultSet>),
    /// A checked correction for Query, deliberately stopped before Run.
    Suggestion,
    /// The planner classified the proposal as a write. It was never run.
    NeedsApproval,
}

pub struct Answer {
    pub trace: Trace,
    pub outcome: Result<Outcome, AskError>,
    /// Use this for the next question. Failed or cancelled turns add no history.
    pub conversation: Conversation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskError {
    Cancelled,
    EmptyQuestion,
    ReadOnlyRequired,
    SessionChanged,
    Model(ModelError),
    Session(SessionError),
    /// See the last attempt for the exact rejection or warning.
    AttemptsExhausted,
    SuggestionRejected,
    WorkerUnavailable,
}

impl fmt::Display for AskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Stopped."),
            Self::EmptyQuestion => f.write_str("Enter a question."),
            Self::ReadOnlyRequired => f.write_str("Ask needs a read-only session."),
            Self::SessionChanged => f.write_str("The database changed. Ask again."),
            Self::Model(err) => err.fmt(f),
            Self::Session(err) => err.fmt(f),
            Self::AttemptsExhausted => {
                f.write_str("Four drafts failed validation. See the last attempt.")
            }
            Self::SuggestionRejected => f.write_str(
                "The suggestion failed validation. Edit the request and review it again.",
            ),
            Self::WorkerUnavailable => f.write_str("The model worker stopped unexpectedly."),
        }
    }
}

impl std::error::Error for AskError {}

#[derive(Default)]
pub struct Trace {
    /// Actual read options, including the nonzero timeout and row display limit.
    pub options: RunOptions,
    pub context: Option<AskContext>,
    pub context_time: Duration,
    pub attempts: Vec<Attempt>,
    pub run_time: Option<Duration>,
    pub total_time: Duration,
}

pub struct Attempt {
    /// Exact model reply, even when it could not be parsed as a proposal.
    pub reply: String,
    pub draft: Result<Draft, Rejection>,
    pub usage: Usage,
    pub generation_time: Duration,
    /// A malformed reply never reaches the planner.
    pub explain: Option<Result<Explained, SessionError>>,
    pub explain_time: Option<Duration>,
}

fn accepted(plan: &Explained) -> bool {
    !plan.notifications.iter().any(Notification::is_warning)
}

impl Trace {
    /// Only a draft accepted by the planner with no warnings.
    pub fn final_draft(&self) -> Option<&Draft> {
        let last = self.attempts.last()?;
        let explained = last.explain.as_ref()?.as_ref().ok()?;
        if !accepted(explained) {
            return None;
        }
        last.draft.as_ref().ok()
    }

    pub fn usage(&self) -> Usage {
        self.attempts
            .iter()
            .fold(Usage::default(), |total, attempt| Usage {
                input_tokens: total
                    .input_tokens
                    .saturating_add(attempt.usage.input_tokens),
                output_tokens: total
                    .output_tokens
                    .saturating_add(attempt.usage.output_tokens),
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Context,
    Generating(usize),
    Explaining(usize),
    Running,
    Finished,
}

#[derive(Clone, Copy)]
enum Purpose {
    Question,
    Correction,
}

impl Purpose {
    fn sharing(self, switches: AiDataSwitches) -> AiDataSwitches {
        match self {
            Self::Question => switches,
            Self::Correction => AiDataSwitches::default(),
        }
    }
}

/// The shared draft and planner checks stop here. Only a normal question
/// can send feedback to the model or execute a checked read.
enum Checked {
    Rejected(Arc<AskContext>, String),
    Read(Draft),
    Write,
}

impl Checked {
    fn suggestion(self) -> Result<Outcome, AskError> {
        match self {
            Self::Rejected(..) => Err(AskError::SuggestionRejected),
            Self::Read(_) => Ok(Outcome::Suggestion),
            Self::Write => Ok(Outcome::NeedsApproval),
        }
    }
}

enum Stage {
    Context(ContextRead),
    Generate(Arc<AskContext>, mpsc::Receiver<Result<Attempt, ModelError>>),
    Explain(Arc<AskContext>, Draft, Pending<Explained>),
    Run(Pending<ResultSet>),
    Done,
}

/// Poll on the foreground. All disk, database and network work is off-thread.
/// Dropping the turn stops any pending work.
pub struct Turn {
    conversation: Conversation,
    client: Arc<dyn ModelClient>,
    question: Question,
    cancel: CancelToken,
    stage: Stage,
    started: Instant,
    stage_started: Instant,
    trace: Trace,
    purpose: Purpose,
}

impl Conversation {
    /// A fresh thread has no session yet. A completed turn belongs only to
    /// the session that answered it, even if the same store is reopened.
    pub fn belongs_to(&self, session: &Session) -> bool {
        self.session.is_none_or(|id| id == session.worker_id())
    }

    pub fn start(
        &self,
        session: &Session,
        client: Arc<dyn ModelClient>,
        question: Question,
    ) -> Turn {
        self.preview(session, question).start(client)
    }

    /// Prepare exactly one request locally. No model client or key is needed.
    pub fn preview(&self, session: &Session, question: Question) -> Preview {
        self.prepare(session, question, Purpose::Question)
    }

    fn prepare(&self, session: &Session, mut question: Question, purpose: Purpose) -> Preview {
        question.switches = purpose.sharing(question.switches);
        let id = Some(session.worker_id());
        let conversation = if self.session == id {
            self.clone()
        } else {
            Self {
                session: id,
                ..Self::default()
            }
        };
        question.options = effective_options(question.options);
        let read = if !session.kind().is_read_only() {
            ContextRead::Done(Err(AskError::ReadOnlyRequired))
        } else if question.text.trim().is_empty() {
            ContextRead::Done(Err(AskError::EmptyQuestion))
        } else {
            ContextRead::Pending(context(
                session,
                question.options,
                question.switches,
                conversation.latest.clone(),
                DEFAULT_CONTEXT_BYTES,
            ))
        };
        Preview {
            purpose,
            conversation,
            question,
            read,
            snapshot: session.snapshot_time(),
        }
    }
}

enum ContextRead {
    Pending(Pending<AskContext>),
    Done(Result<Arc<AskContext>, AskError>),
}

impl ContextRead {
    fn poll(&mut self) -> bool {
        if let Self::Pending(job) = self {
            let Some(result) = job.try_take() else {
                return false;
            };
            *self = Self::Done(result.map(Arc::new).map_err(AskError::Session));
        }
        true
    }
}

impl Drop for ContextRead {
    fn drop(&mut self) {
        if let Self::Pending(job) = self {
            job.cancel();
        }
    }
}

/// Local, single-use preparation for a turn. Dropping it cancels a pending read.
pub struct Preview {
    purpose: Purpose,
    conversation: Conversation,
    question: Question,
    read: ContextRead,
    snapshot: SystemTime,
}

impl Preview {
    pub fn change(
        &self,
        session: &Session,
        text: &str,
        model: &str,
        switches: AiDataSwitches,
        options: RunOptions,
    ) -> PreviewChange {
        if !self.belongs_to(session) || self.question.text != text || self.question.model != model {
            PreviewChange::Draft
        } else if self.question.switches != self.purpose.sharing(switches)
            || self.question.options != effective_options(options)
        {
            PreviewChange::Context
        } else {
            PreviewChange::Unchanged
        }
    }

    pub fn belongs_to(&self, session: &Session) -> bool {
        self.conversation.belongs_to(session) && self.snapshot == session.snapshot_time()
    }

    pub fn question(&self) -> &Question {
        &self.question
    }

    /// Poll without waiting or starting a generation. True once the read ends.
    pub fn poll(&mut self) -> bool {
        self.read.poll()
    }

    /// Whether the actual request can be inspected and sent.
    pub fn ready(&self) -> bool {
        matches!(self.read, ContextRead::Done(Ok(_)))
    }

    pub fn request(&self) -> Option<Result<Request<'_>, &AskError>> {
        let ContextRead::Done(result) = &self.read else {
            return None;
        };
        Some(
            result
                .as_ref()
                .map(|context| self.conversation.request(&self.question, context)),
        )
    }

    /// Use the reviewed bytes even when a live database subsequently changes.
    pub fn start(self, client: Arc<dyn ModelClient>) -> Turn {
        let now = Instant::now();
        Turn {
            conversation: self.conversation,
            purpose: self.purpose,
            client,
            trace: Trace {
                options: self.question.options,
                ..Trace::default()
            },
            question: self.question,
            stage: Stage::Context(self.read),
            cancel: CancelToken::new(),
            started: now,
            stage_started: now,
        }
    }
}

/// A one-shot Query correction. Neither the database's sharing preferences
/// nor an existing conversation may supply data to this preview.
pub struct CorrectionPreview(Preview);

impl CorrectionPreview {
    pub fn new(session: &Session, question: Question) -> Self {
        Self(Conversation::default().prepare(session, question, Purpose::Correction))
    }

    pub fn poll(&mut self) -> bool {
        self.0.poll()
    }

    /// Borrow for local review only. The underlying preview cannot be moved
    /// out to run as an ordinary question.
    pub fn preview(&self) -> &Preview {
        &self.0
    }

    /// Return the same preview if it still needs polling or has a local error.
    pub fn check(self, client: Arc<dyn ModelClient>) -> Result<Turn, Box<Self>> {
        if self.0.ready() {
            Ok(self.0.start(client))
        } else {
            Err(Box::new(self))
        }
    }
}

/// The permitted portions of the initial message. Repairs append only their
/// own rejected draft and diagnostic to this same prompt.
pub struct Request<'a> {
    pub question: &'a str,
    pub thread: String,
    pub exchanges: usize,
    pub context: &'a AskContext,
    model: &'a str,
}

impl Conversation {
    fn request<'a>(&self, question: &'a Question, context: &'a AskContext) -> Request<'a> {
        Request {
            question: &question.text,
            model: &question.model,
            // Earlier prompts, generated values, answers and repairs can quote
            // data permitted then but off now. Only eligible exchanges survive.
            thread: serde_json::to_string(&self.history).expect("questions serialize"),
            exchanges: self.history.len(),
            context,
        }
    }
}

impl Request<'_> {
    pub fn prompt(&self) -> Prompt {
        let message = format!(
            "Previous questions: {}\nDatabase context (JSON lines):\n{}\nQuestion: {}",
            self.thread,
            self.context.as_str(),
            self.question
        );
        Prompt {
            model: self.model.to_owned(),
            system: draft::INSTRUCTIONS.into(),
            messages: vec![Message::User(message)],
            max_tokens: 2048,
        }
    }
}

impl Turn {
    pub fn progress(&self) -> Progress {
        match self.stage {
            Stage::Context(_) => Progress::Context,
            Stage::Generate(..) => Progress::Generating(self.trace.attempts.len() + 1),
            Stage::Explain(..) => Progress::Explaining(self.trace.attempts.len()),
            Stage::Run(_) => Progress::Running,
            Stage::Done => Progress::Finished,
        }
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
        match &self.stage {
            Stage::Context(ContextRead::Pending(job)) => job.cancel(),
            Stage::Explain(_, _, job) => job.cancel(),
            Stage::Run(job) => job.cancel(),
            _ => {}
        }
    }

    /// Advance once without waiting. Returns the answer exactly once.
    /// No stage can run against a replacement session.
    pub fn try_take(&mut self, session: &Session) -> Option<Answer> {
        if matches!(self.stage, Stage::Done) {
            return None;
        }
        let outcome = if self.cancel.is_cancelled() {
            Err(AskError::Cancelled)
        } else if self.conversation.session != Some(session.worker_id()) {
            self.cancel();
            Err(AskError::SessionChanged)
        } else {
            match self.advance(session) {
                Ok(None) => return None,
                Ok(Some(outcome)) => Ok(outcome),
                Err(
                    AskError::Session(SessionError::Cancelled)
                    | AskError::Model(ModelError::Cancelled),
                ) => Err(AskError::Cancelled),
                Err(err) => Err(err),
            }
        };
        self.stage = Stage::Done;
        self.trace.total_time = self.started.elapsed();
        Some(Answer {
            trace: std::mem::take(&mut self.trace),
            outcome,
            conversation: std::mem::take(&mut self.conversation),
        })
    }

    fn advance(&mut self, session: &Session) -> Result<Option<Outcome>, AskError> {
        match self.purpose {
            Purpose::Correction => self.check(session)?.map(Checked::suggestion).transpose(),
            Purpose::Question => self.advance_question(session),
        }
    }

    fn advance_question(&mut self, session: &Session) -> Result<Option<Outcome>, AskError> {
        let result = if let Stage::Run(job) = &mut self.stage {
            let Some(result) = job.try_take() else {
                return Ok(None);
            };
            self.trace.run_time = Some(self.stage_started.elapsed());
            Outcome::Rows(Arc::new(result.map_err(AskError::Session)?))
        } else {
            match self.check(session)? {
                None => return Ok(None),
                Some(Checked::Rejected(context, reason)) => {
                    self.generate(context, Some(reason))?;
                    return Ok(None);
                }
                Some(Checked::Read(draft)) => {
                    self.stage_started = Instant::now();
                    self.stage = Stage::Run(session.run(
                        draft.statement,
                        draft.params,
                        self.question.options,
                    ));
                    return Ok(None);
                }
                Some(Checked::Write) => Outcome::NeedsApproval,
            }
        };
        let statement = self
            .trace
            .context
            .as_ref()
            .filter(|context| context.rows() == 0 && context.samples() == 0)
            .and_then(|_| self.trace.final_draft())
            .map(|draft| draft.statement.clone());
        self.conversation.history.push(Exchange {
            question: std::mem::take(&mut self.question.text),
            statement,
        });
        self.conversation.latest = match &result {
            Outcome::Rows(rows) => Some(Arc::clone(rows)),
            Outcome::NeedsApproval | Outcome::Suggestion => None,
        };
        Ok(Some(result))
    }

    fn check(&mut self, session: &Session) -> Result<Option<Checked>, AskError> {
        match &mut self.stage {
            Stage::Context(read) => {
                read.poll();
                let ContextRead::Done(result) = read else {
                    return Ok(None);
                };
                self.trace.context_time = self.stage_started.elapsed();
                let context = result.clone()?;
                self.trace.context = Some((*context).clone());
                self.generate(context, None)?;
            }
            Stage::Generate(context, channel) => {
                let attempt = match channel.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => return Ok(None),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        return Err(AskError::WorkerUnavailable);
                    }
                    Ok(reply) => reply.map_err(AskError::Model)?,
                };
                self.trace.attempts.push(attempt);
                let last = self.trace.attempts.last().unwrap();
                match &last.draft {
                    Err(reason) => {
                        return Ok(Some(Checked::Rejected(
                            context.clone(),
                            reason.instruction.clone(),
                        )));
                    }
                    Ok(draft) => {
                        self.stage_started = Instant::now();
                        self.stage = Stage::Explain(
                            context.clone(),
                            draft.clone(),
                            session.explain(draft.statement.clone(), draft.params.clone()),
                        );
                    }
                }
            }
            Stage::Explain(context, draft, job) => {
                let Some(result) = job.try_take() else {
                    return Ok(None);
                };
                let last = self.trace.attempts.last_mut().unwrap();
                last.explain_time = Some(self.stage_started.elapsed());
                let explained = last.explain.insert(result);
                let checked = match explained {
                    // Only a statement diagnostic is feedback. Storage errors,
                    // paths, runtime errors and cancellation stay on the device.
                    Err(SessionError::Rejected { message, .. }) => {
                        Checked::Rejected(context.clone(), message.clone())
                    }
                    Err(other) => return Err(AskError::Session(other.clone())),
                    Ok(plan) if !accepted(plan) => {
                        let warnings: Vec<_> = plan
                            .notifications
                            .iter()
                            .filter(|n| n.is_warning())
                            .collect();
                        Checked::Rejected(
                            context.clone(),
                            serde_json::to_string(&warnings).expect("notifications serialize"),
                        )
                    }
                    Ok(plan) if plan.query_kind.writes() => Checked::Write,
                    Ok(_) => Checked::Read(draft.clone()),
                };
                return Ok(Some(checked));
            }
            Stage::Run(_) | Stage::Done => unreachable!(),
        }
        Ok(None)
    }

    fn generate(
        &mut self,
        context: Arc<AskContext>,
        correction: Option<String>,
    ) -> Result<(), AskError> {
        if self.trace.attempts.len() == MAX_ATTEMPTS {
            return Err(AskError::AttemptsExhausted);
        }
        let request = self.conversation.request(&self.question, &context);
        let mut prompt = request.prompt();
        let question = request.question.to_owned();
        let worker_context = context.clone();
        if let Some(reason) = correction {
            let last = self.trace.attempts.last().unwrap();
            prompt.messages.push(Message::Assistant(last.reply.clone()));
            prompt.messages.push(Message::User(format!(
                "Correct this draft. Diagnostic: {reason}"
            )));
        }
        let client = Arc::clone(&self.client);
        let cancel = self.cancel.clone();
        let (sender, receiver) = mpsc::channel();
        thread::Builder::new()
            .name("relatitor-ask".into())
            .spawn(move || {
                let now = Instant::now();
                let mut reply = String::new();
                let result = client.stream(&prompt, &cancel, &mut |chunk| reply.push_str(chunk));
                let _ = sender.send(result.map(|usage| Attempt {
                    draft: draft::parse(&reply).and_then(|draft| {
                        super::category::check(draft, &question, worker_context.as_str())
                    }),
                    reply,
                    usage,
                    generation_time: now.elapsed(),
                    explain: None,
                    explain_time: None,
                }));
            })
            .map_err(|_| AskError::WorkerUnavailable)?;
        self.stage = Stage::Generate(context, receiver);
        Ok(())
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.cancel();
    }
}
