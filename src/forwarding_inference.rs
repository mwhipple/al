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
    },
};
use oi_kit_provider_types::{
    conversation::Conversation,
    maybe_send::MaybeSend,
};
use std::marker::PhantomData;

pub struct ForwardingInference<S: MachineSession, E: InferenceEffect, I: Inference<S, E>> {
    session_type: PhantomData<S>,
    effect_type: PhantomData<E>,

    /// The underlying inference implementation.
    delegate: I,
    applier: fn(&Conversation) -> bool,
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
            applier,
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
