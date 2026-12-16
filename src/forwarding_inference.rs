//! Allow for overriding aspects of an Inference operation.
//!
//! This will wrap a delegate, and can allow for extending
//! some of the Inference methods by calling closures.
//!
//! Overrides will be added as necessary, where this
//! will only start with applies (to keep the state machine going).
//!
//! This file will definitely warrant some subsequent poking.
//! I've banged this into submission a bit so should go back and clean it up.
//! A goal was to keep compile-time polymoprhism where I'm not sure whether
//! the PhantomData is actually necessary or whether I was just missing
//! a better syntax.
use anyhow::Result;
use async_trait::async_trait;
use log::info;
use oi_kit_agent::{
    inference::InferenceEffect,
    machine::MachineSession,
    operation::{
        Emitter,
        Inference,
        InferenceInput,
        Operation,
        OperationResult,
        trailing_error,
    },
};
use oi_kit_provider_types::{
    conversation::Conversation,
    maybe_send::MaybeSend,
};
use std::marker::PhantomData;

/// Checks that are typically required before inference may be re-entered.
///
/// These are supplied as configuration of the applier during construction (see
/// [`ForwardingInference::create`]) instead of being reached for on the
/// delegate, which keeps the checks cohesive and lets them be extended without
/// changing the delegate.
fn required_checks(conversation: &Conversation) -> bool {
    trailing_error(conversation).is_none()
}

pub struct ForwardingInference<S: MachineSession, E: InferenceEffect, I: Inference<S, E>> {
    session_type: PhantomData<S>,
    effect_type: PhantomData<E>,

    /// The underlying inference implementation.
    delegate: I,
    /// The caller-supplied applier composed with [`required_checks`] at
    /// construction time, so the full check set is settled once here rather
    /// than being re-derived (and split with the delegate) on every call.
    applier: Box<dyn Fn(&Conversation) -> bool + Send + Sync>,
}
impl<S, E, I> ForwardingInference<S, E, I> where
    S: MachineSession,
    E: InferenceEffect + MaybeSend + std::marker::Sync,
    I: Inference<S,E>,
{
    pub fn create(delegate: I, applier: fn(&Conversation) -> bool) -> Self {
        ForwardingInference {
            session_type: PhantomData,
            effect_type: PhantomData,
            delegate,
            applier: Box::new(move |conversation| {
                applier(conversation) && required_checks(conversation)
            }),
        }
    }
}

impl<S, E, I> Operation<S, E> for ForwardingInference<S, E, I> where
    S: MachineSession,
    E: InferenceEffect + MaybeSend + std::marker::Sync,
    I: Inference<S,E>,
{
    fn name(&self) -> &'static str {
        self.delegate.name()
    }

}

#[async_trait]
impl<S, E, I> Inference<S, E> for ForwardingInference<S, E, I> where
    S: MachineSession,
    E: InferenceEffect + MaybeSend + std::marker::Sync,
    I: Inference<S,E>,
{

    fn applies(&self, conversation: &Conversation) -> bool {
        (self.applier)(conversation)
    }

    async fn infer(
        &self,
        session: &S,
        conversation: &Conversation,
        input: InferenceInput,
        emit: &Emitter,
    ) -> Result<OperationResult<E>> {
        let result = self.delegate.infer(session, conversation, input, emit).await;
        if let Ok(OperationResult::NotApplicable) = result {
            info!("Inference returned not applicable");
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{runtime::Effect, session::Session};
    use oi_kit_agent::operation::trailing_error;
    use oi_kit_provider_types::conversation::message::{Message, MessageErrorKind};

    /// Stand-in for `InferenceRunner`. The trailing-error guard exercised
    /// here is supplied by [`required_checks`] via the constructor, not by
    /// the delegate, so this delegate deliberately does not carry it.
    struct GuardedDelegate;

    impl Operation<Session, Effect> for GuardedDelegate {
        fn name(&self) -> &'static str {
            "guarded"
        }
    }

    #[async_trait]
    impl Inference<Session, Effect> for GuardedDelegate {
        fn applies(&self, conversation: &Conversation) -> bool {
            trailing_error(conversation).is_none()
        }

        async fn infer(
            &self,
            _session: &Session,
            _conversation: &Conversation,
            _input: InferenceInput,
            _emit: &Emitter,
        ) -> Result<OperationResult<Effect>> {
            Ok(OperationResult::NotApplicable)
        }
    }

    #[test]
    fn a_trailing_error_stops_inference() {
        let forwarding = ForwardingInference::create(GuardedDelegate, |_| true);

        let errored = Conversation::new_unvalidated([
            Message::user().with_text("hello"),
            Message::assistant()
                .with_error(MessageErrorKind::ContextLengthExceeded, "context overflow"),
        ]);
        assert!(
            !forwarding.applies(&errored),
            "inference must not be re-entered after a trailing error"
        );

        let normal = Conversation::new_unvalidated([Message::user().with_text("hello")]);
        assert!(
            forwarding.applies(&normal),
            "a normal conversation should be unaffected"
        );
    }
}
