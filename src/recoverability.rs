//! Decide whether an encountered error should end the run.
//!
//! Some provider errors cannot be recovered from by continuing the session,
//! and letting the session continue only produces long loops. This module
//! provides the single place where that decision is named.
//!
//! The policy is a *predicate* over [MessageErrorKind] rather than a match over
//! specific variants, so no error kind is special-cased here and new error kinds
//! can be classified without touching the handler.
//!
//! It is a predicate and not a type wrapping one. A wrapper would add a type, a
//! constructor, and a second name for a decision that already has one
//! (`is_unrecoverable` was only the negation of `is_recoverable`), while the
//! policy is consulted at a single call site and appears in no public
//! signature. The predicate carries the whole policy, so the wrapper is omitted.
//!
//! The predicate configures [UnrecoverableErrorOperation], which is the
//! state-machine construct that acts on the decision. The construct is a type
//! because a step of the machine has to be one, not because the decision needs
//! a second name; the decision itself remains the predicate.
//!
//! This module supplies the mechanism only. There is no default policy: the
//! classification of any particular kind (including
//! [MessageErrorKind::ContextLengthExceeded]) belongs to the instance
//! configuration supplied at the point of wiring. The configuration is intended
//! to be adjusted programmatically and deliberately has no configuration-file,
//! CLI, or TOML/YAML surface.

use crate::{runtime::Effect, session::Session};

use anyhow::Result;
use async_trait::async_trait;
use oi_kit_agent::operation::{
    Emitter, Operation, OperationResult, not_applicable, trailing_error, yielded,
};
use oi_kit_provider_types::conversation::message::MessageErrorKind;
use oi_kit_providers::conversation::Conversation;

pub type Recoverability = Box<dyn Fn(&MessageErrorKind) -> bool + Send + Sync>;

/// Stop the run when the conversation ends in an error the policy rejects.
///
/// This is the state-machine construct that carries the recoverability
/// decision. It is configured by a [Recoverability] predicate rather than by a
/// match over error kinds, so the classification stays with the instance
/// configuration and no kind is special-cased here.
///
/// Stopping is expressed through the cancellation the machine already holds
/// ([Emitter::cancel_token]), because that is the mechanism the machine itself
/// observes: a cancelled token makes every remaining step report `Cancelled`
/// and ends the run loop. The operation therefore reports `Yielded` after
/// cancelling, which ends the turn on the spot.
///
/// Unlike a construct that returns control to the user, this one does not
/// invite another message. That distinction is the reason it exists: the cases
/// it covers are those where continuing is either inappropriate (the context
/// can no longer hold the conversation) or unavailable (there is no user left
/// to answer).
pub struct UnrecoverableErrorOperation {
    /// Classify a trailing error kind as recoverable or not.
    recoverability: Recoverability,
}

impl UnrecoverableErrorOperation {
    /// Produce an operation driven by the provided `recoverability` policy.
    pub fn new(recoverability: Recoverability) -> Self {
        Self { recoverability }
    }
}

#[async_trait]
impl Operation<Session, Effect> for UnrecoverableErrorOperation {
    fn name(&self) -> &'static str {
        "unrecoverable_error"
    }

    async fn run(
        &self,
        _session: &Session,
        conversation: &Conversation,
        emit: &Emitter,
    ) -> Result<OperationResult<Effect>> {
        // Only a trailing error is this operation's concern; an error anywhere
        // else in the history has already been dealt with or superseded.
        let Some(kind) = trailing_error(conversation) else {
            return not_applicable();
        };
        if (self.recoverability)(&kind) {
            return not_applicable();
        }
        emit.cancel_token().cancel();
        yielded()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::session_with_log;
    use oi_kit_agent::machine::MachineSession;

    use oi_kit_agent::operation::RunStatus;
    use oi_kit_providers::conversation::message::Message;
    use tokio_util::sync::CancellationToken;

    /// The policy this instance applies: a context overflow ends the run while
    /// every other kind may continue.
    fn instance_recoverability() -> Recoverability {
        Box::new(|kind| !matches!(kind, MessageErrorKind::ContextLengthExceeded))
    }

    /// Drive the operation over a conversation ending in `trailing` and report
    /// whether the run was stopped and how the step concluded.
    ///
    /// The cancellation is asserted rather than inferred from the step result,
    /// because stopping the work is the behavior the construct exists to
    /// provide and the step result alone does not express it.
    async fn stopped_by(
        recoverability: Recoverability,
        trailing: Option<MessageErrorKind>,
    ) -> (bool, RunStatus) {
        let mut messages = vec![Message::user().with_text("hello")];
        if let Some(kind) = trailing {
            messages.push(
                Message::assistant()
                    .with_error(kind, "the request could not be served")
                    .with_generated_id_if_missing(),
            );
        }
        let (session, _directory, _path) = session_with_log(messages);
        let operation = UnrecoverableErrorOperation::new(recoverability);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let cancel = CancellationToken::new();
        let emitter = Emitter::new(tx, cancel.clone());

        let conversation = session
            .conversation()
            .expect("a session should carry a conversation")
            .clone();
        let result = operation
            .run(&session, &conversation, &emitter)
            .await
            .expect("the operation should run");
        let status = match result {
            OperationResult::NotApplicable => RunStatus::Continuing,
            OperationResult::Applied(step) => step.status,
        };
        (cancel.is_cancelled(), status)
    }

    #[test]
    fn supplied_predicate_changes_the_outcome() {
        let recoverability: Recoverability = Box::new(|_| true);
        assert!(
            recoverability(&MessageErrorKind::ContextLengthExceeded),
            "a supplied predicate should be able to make the overflow recoverable"
        );
        let recoverability: Recoverability = Box::new(|_| false);
        assert!(
            !recoverability(&MessageErrorKind::Other),
            "a supplied predicate should be able to make every kind unrecoverable"
        );
    }

    #[tokio::test]
    async fn an_unrecoverable_trailing_error_stops_the_run() {
        let (cancelled, status) = stopped_by(
            instance_recoverability(),
            Some(MessageErrorKind::ContextLengthExceeded),
        )
        .await;
        assert!(cancelled, "the run should be stopped");
        assert_eq!(
            status,
            RunStatus::Yielded,
            "the turn should end rather than continue"
        );
    }

    #[tokio::test]
    async fn a_recoverable_trailing_error_leaves_the_run_going() {
        for kind in [
            MessageErrorKind::Authentication,
            MessageErrorKind::CreditsExhausted,
            MessageErrorKind::ResourceExhausted,
            MessageErrorKind::Other,
        ] {
            let (cancelled, status) = stopped_by(instance_recoverability(), Some(kind)).await;
            assert!(!cancelled, "{kind:?} should not stop the run");
            assert_eq!(
                status,
                RunStatus::Continuing,
                "{kind:?} should leave the machine applicable"
            );
        }
    }

    #[tokio::test]
    async fn a_conversation_without_an_error_is_not_applicable() {
        let (cancelled, status) = stopped_by(instance_recoverability(), None).await;
        assert!(!cancelled, "a clean conversation should not stop the run");
        assert_eq!(status, RunStatus::Continuing);
    }

    #[tokio::test]
    async fn a_supplied_predicate_can_make_the_overflow_recoverable() {
        let (cancelled, status) = stopped_by(
            Box::new(|_| true),
            Some(MessageErrorKind::ContextLengthExceeded),
        )
        .await;
        assert!(
            !cancelled,
            "the decision should follow the supplied configuration"
        );
        assert_eq!(status, RunStatus::Continuing);
    }

    #[tokio::test]
    async fn a_supplied_predicate_can_stop_on_a_kind_the_instance_allows() {
        let (cancelled, status) =
            stopped_by(Box::new(|_| false), Some(MessageErrorKind::Other)).await;
        assert!(
            cancelled,
            "the decision should follow the supplied configuration"
        );
        assert_eq!(status, RunStatus::Yielded);
    }
}
