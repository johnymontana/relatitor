//! One Ask conversation and its current question (issue #60, ADR-0032).
//!
//! Poll a [`Turn`] with the workspace's current session. The network worker
//! owns only a prompt and a client. It never keeps the database busy while
//! waiting for a reply. Only the session thread sees the database.

use std::fmt;
use std::sync::{Arc, mpsc};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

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

impl Question {
    /// The button and shortcut must agree on whether the draft can be sent.
    /// Keep line breaks and indentation inside a question or pasted query.
    pub fn ready_text(text: &str, composing: bool) -> Option<&str> {
        let text = text.trim();
        (!composing && !text.is_empty()).then_some(text)
    }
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

impl Trace {
    /// Only a draft accepted by the planner with no warnings.
    pub fn final_draft(&self) -> Option<&Draft> {
        let last = self.attempts.last()?;
        let explained = last.explain.as_ref()?.as_ref().ok()?;
        if explained.notifications.iter().any(Notification::is_warning) {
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

enum Stage {
    Context(Pending<AskContext>),
    Generate(mpsc::Receiver<Result<Attempt, ModelError>>),
    Explain(Pending<Explained>),
    Run(Pending<ResultSet>),
    Failed(AskError),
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
        mut question: Question,
    ) -> Turn {
        let now = Instant::now();
        let id = Some(session.worker_id());
        let conversation = if self.session == id {
            self.clone()
        } else {
            Self {
                session: id,
                ..Self::default()
            }
        };
        let options = &mut question.options;
        options.timeout = Some(
            options
                .timeout
                .filter(|d| !d.is_zero())
                .unwrap_or(DEFAULT_TIMEOUT),
        );
        options.namespace = Namespace::Data;
        options.safe_mode = None;
        let trace = Trace {
            options: *options,
            ..Trace::default()
        };
        let stage = if !session.kind().is_read_only() {
            Stage::Failed(AskError::ReadOnlyRequired)
        } else if question.text.trim().is_empty() {
            Stage::Failed(AskError::EmptyQuestion)
        } else {
            Stage::Context(context(
                session,
                *options,
                question.switches,
                conversation.latest.clone(),
                DEFAULT_CONTEXT_BYTES,
            ))
        };
        Turn {
            conversation,
            client,
            question,
            stage,
            cancel: CancelToken::new(),
            started: now,
            stage_started: now,
            trace,
        }
    }
}

impl Turn {
    pub fn progress(&self) -> Progress {
        match self.stage {
            Stage::Context(_) => Progress::Context,
            Stage::Generate(_) => Progress::Generating(self.trace.attempts.len() + 1),
            Stage::Explain(_) => Progress::Explaining(self.trace.attempts.len()),
            Stage::Run(_) => Progress::Running,
            Stage::Done | Stage::Failed(_) => Progress::Finished,
        }
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
        match &self.stage {
            Stage::Context(job) => job.cancel(),
            Stage::Explain(job) => job.cancel(),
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
        if let Ok(result) = &outcome {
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
            self.conversation.latest = match result {
                Outcome::Rows(rows) => Some(Arc::clone(rows)),
                Outcome::NeedsApproval => None,
            };
        }
        Some(Answer {
            trace: std::mem::take(&mut self.trace),
            outcome,
            conversation: std::mem::take(&mut self.conversation),
        })
    }

    fn advance(&mut self, session: &Session) -> Result<Option<Outcome>, AskError> {
        match &mut self.stage {
            Stage::Context(job) => {
                let Some(result) = job.try_take() else {
                    return Ok(None);
                };
                self.trace.context_time = self.stage_started.elapsed();
                self.trace.context = Some(result.map_err(AskError::Session)?);
                self.generate(None)?;
            }
            Stage::Generate(channel) => {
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
                    Err(reason) => self.generate(Some(reason.instruction.clone()))?,
                    Ok(draft) => {
                        self.stage_started = Instant::now();
                        self.stage = Stage::Explain(
                            session.explain(draft.statement.clone(), draft.params.clone()),
                        );
                    }
                }
            }
            Stage::Explain(job) => {
                let Some(result) = job.try_take() else {
                    return Ok(None);
                };
                let last = self.trace.attempts.last_mut().unwrap();
                last.explain_time = Some(self.stage_started.elapsed());
                let explained = last.explain.insert(result);
                match explained {
                    // Only a statement diagnostic is feedback. Storage errors,
                    // paths, runtime errors and cancellation stay on the device.
                    Err(SessionError::Rejected { message, .. }) => {
                        let feedback = message.clone();
                        self.generate(Some(feedback))?
                    }
                    Err(other) => return Err(AskError::Session(other.clone())),
                    Ok(plan) if plan.notifications.iter().any(Notification::is_warning) => {
                        let warnings: Vec<_> = plan
                            .notifications
                            .iter()
                            .filter(|n| n.is_warning())
                            .collect();
                        let feedback =
                            serde_json::to_string(&warnings).expect("notifications serialize");
                        self.generate(Some(feedback))?;
                    }
                    Ok(plan) if plan.query_kind.writes() => {
                        return Ok(Some(Outcome::NeedsApproval));
                    }
                    Ok(_) => {
                        let draft = last
                            .draft
                            .as_ref()
                            .expect("only valid drafts reach Explain");
                        self.stage_started = Instant::now();
                        self.stage = Stage::Run(session.run(
                            draft.statement.clone(),
                            draft.params.clone(),
                            self.question.options,
                        ));
                    }
                }
            }
            Stage::Run(job) => {
                let Some(result) = job.try_take() else {
                    return Ok(None);
                };
                self.trace.run_time = Some(self.stage_started.elapsed());
                return Ok(Some(Outcome::Rows(Arc::new(
                    result.map_err(AskError::Session)?,
                ))));
            }
            Stage::Failed(err) => return Err(err.clone()),
            Stage::Done => unreachable!(),
        }
        Ok(None)
    }

    fn generate(&mut self, correction: Option<String>) -> Result<(), AskError> {
        if self.trace.attempts.len() == MAX_ATTEMPTS {
            return Err(AskError::AttemptsExhausted);
        }
        // History carries questions and eligible Cypher. Earlier prompts,
        // generated values, answers and repairs can quote data permitted
        // then but is off now. Only the current context may supply graph data.
        let previous =
            serde_json::to_string(&self.conversation.history).expect("questions serialize");
        let context = self.trace.context.as_ref().unwrap().as_str().to_owned();
        let question = self.question.text.clone();
        let mut messages = vec![Message::User(format!(
            "Previous questions: {previous}\nDatabase context (JSON lines):\n{context}\nQuestion: {question}"
        ))];
        if let Some(reason) = correction {
            let last = self.trace.attempts.last().unwrap();
            messages.push(Message::Assistant(last.reply.clone()));
            messages.push(Message::User(format!(
                "Correct this draft. Diagnostic: {reason}"
            )));
        }
        let prompt = Prompt {
            model: self.question.model.clone(),
            system: draft::INSTRUCTIONS.into(),
            messages,
            max_tokens: 2048,
        };
        let client = Arc::clone(&self.client);
        let cancel = self.cancel.clone();
        let (sender, receiver) = mpsc::channel();
        thread::Builder::new()
            .name("relatitor-ask".into())
            .spawn(move || {
                let now = Instant::now();
                let mut reply = String::new();
                let result = client.stream(&prompt, &cancel, &mut |chunk| reply.push_str(chunk));
                let _ = sender.send(result.map(|usage| {
                    Attempt {
                        draft: draft::parse(&reply)
                            .and_then(|draft| super::category::check(draft, &question, &context)),
                        reply,
                        usage,
                        generation_time: now.elapsed(),
                        explain: None,
                        explain_time: None,
                    }
                }));
            })
            .map_err(|_| AskError::WorkerUnavailable)?;
        self.stage = Stage::Generate(receiver);
        Ok(())
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.cancel();
    }
}
