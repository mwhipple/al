//! Estimate token counts for text and conversations without a tokenizer.
//!
//! The responsibility of this module is estimation: turning text into an
//! approximate token count. The only exact figure available elsewhere -
//! provider-reported usage - describes the *previous* request, so it lags any
//! conversation that has since grown. Estimating locally keeps a count
//! independent of a request having been made.
//!
//! The estimate is deliberately coarse. It is intended to be compared against a
//! threshold rather than treated as an exact figure, so the cost of being wrong
//! is a decision firing slightly early or slightly late rather than incorrectly.
//!
//! A tokenizer would remove a systematic error rather than merely reduce it.
//! The ratio assumed here is a single constant, but the real ratio varies with
//! language, with script, and with the kind of content counted - prose, code,
//! and JSON each tokenize differently. The error is therefore biased by what is
//! being measured, not scattered around it.
//!
//! No tokenizer is used, for reasons that are properties of the current
//! dependency graph rather than preferences. No crate in the graph implements
//! [TokenEstimator]; the trait is only ever consumed as a trait object, so a
//! tokenizer-backed estimator would have to be written here before any caller
//! could use it. The `Provider` abstraction exposes no tokenization - the
//! tokenization that does exist in this crate is a private inherent method on
//! the llama.cpp generator, unreachable through `Arc<dyn Provider>`. And a
//! tokenizer means a dependency and a model artifact, in service of a figure
//! that is only ever compared against a threshold.
//!
//! Compaction is a prospective use of this module: it needs to know how large a
//! conversation is relative to the window allocated for the run. That use is
//! implemented elsewhere and references this module, so the direction is one
//! way - compaction relies on estimation, and estimation does not reference
//! compaction.

use async_trait::async_trait;
use oi_kit_context_management::TokenEstimator;
use oi_kit_providers::conversation::message::Message;

/// Characters per token assumed by the estimate.
///
/// Four is the usual rule of thumb for English prose against a byte-pair
/// encoding. It is close enough for a threshold comparison, which is the only
/// use this figure has.
const CHARS_PER_TOKEN: usize = 4;

/// Estimate token counts from character counts.
///
/// This is the lowest-effort strategy that satisfies [TokenEstimator]: no
/// tokenizer, no model load, and no dependency on a prior request. It is
/// reached through `Arc<dyn TokenEstimator>`, so a tokenizer-backed
/// implementation - or one selected from configuration - can replace it without
/// any caller changing.
pub struct CharacterTokenEstimator;

#[async_trait]
impl TokenEstimator for CharacterTokenEstimator {
    async fn count_chat_tokens(&self, system: &str, messages: &[Message]) -> usize {
        let chars = system.chars().count()
            + messages
                .iter()
                .map(|message| message.as_concat_text().chars().count())
                .sum::<usize>();
        estimate(chars)
    }

    async fn count_text_tokens(&self, text: &str) -> usize {
        estimate(text.chars().count())
    }
}

/// Convert a character count into an estimated token count.
///
/// Rounding up keeps a non-empty conversation from being estimated as empty,
/// which would otherwise read as well under any threshold.
fn estimate(chars: usize) -> usize {
    chars.div_ceil(CHARS_PER_TOKEN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn empty_text_is_estimated_as_empty_and_any_text_as_at_least_one_token() {
        let estimator = CharacterTokenEstimator;

        assert_eq!(estimator.count_text_tokens("").await, 0);
        assert_eq!(
            estimator.count_text_tokens("a").await,
            1,
            "a non-empty conversation must not be estimated as empty"
        );
    }

    #[tokio::test]
    async fn chat_tokens_cover_the_system_prompt_and_every_message() {
        let estimator = CharacterTokenEstimator;
        let messages = [
            Message::user().with_text("first"),
            Message::assistant().with_text("second"),
        ];

        let without_system = estimator.count_chat_tokens("", &messages).await;
        let with_system = estimator.count_chat_tokens("system", &messages).await;

        assert!(
            with_system > without_system,
            "the system prompt is part of the request and must be counted"
        );
        assert_eq!(
            with_system,
            estimator
                .count_text_tokens(&format!("system{}", messages.iter().map(|m| m.as_concat_text()).collect::<String>()))
                .await,
            "the estimate should cover the whole chat, not only part of it"
        );
    }
}
