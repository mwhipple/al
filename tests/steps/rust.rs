//! Steps specifying behaviour of the Rust code under specification.

use cucumber::{given, then, when};
use oi_kit_context_management::TokenEstimator;
use oi_kit_providers::conversation::message::Message;

use al::token_estimator::CharacterTokenEstimator;

use crate::World;

#[given("an empty text")]
async fn an_empty_text(w: &mut World) {
    w.text = Some(String::new());
}

#[given(expr = "the text {string}")]
async fn the_text(w: &mut World, text: String) {
    w.text = Some(text);
}

#[when("the text is estimated")]
async fn the_text_is_estimated(w: &mut World) {
    let text = w.text.take().expect("a text should have been given first");

    w.text_estimate = Some(CharacterTokenEstimator.count_text_tokens(&text).await);
}

#[then(expr = "the estimate is {int} tokens")]
async fn the_estimate_is(w: &mut World, count: usize) {
    assert_eq!(
        w.text_estimate,
        Some(count),
        "the estimate should be exactly {count} tokens"
    );
}

#[then(expr = "the estimate is at least {int} token")]
async fn the_estimate_is_at_least(w: &mut World, count: usize) {
    let estimate = w.text_estimate.expect("the text should have been estimated first");

    assert!(
        estimate >= count,
        "a non-empty text must not be estimated as empty, got {estimate}"
    );
}

#[given(expr = "a conversation containing {string} and {string}")]
async fn a_conversation(w: &mut World, first: String, second: String) {
    w.messages = vec![
        Message::user().with_text(first),
        Message::assistant().with_text(second),
    ];
}

#[when("it is estimated without a system prompt")]
async fn estimated_without_a_system_prompt(w: &mut World) {
    w.chat_estimate_without_system =
        Some(CharacterTokenEstimator.count_chat_tokens("", &w.messages).await);
}

#[when(expr = "it is estimated with the system prompt {string}")]
async fn estimated_with_a_system_prompt(w: &mut World, system: String) {
    w.chat_estimate_with_system =
        Some(CharacterTokenEstimator.count_chat_tokens(&system, &w.messages).await);
}

#[then("the estimate including the system prompt is larger")]
async fn the_estimate_including_the_system_prompt_is_larger(w: &mut World) {
    let without = w
        .chat_estimate_without_system
        .expect("the conversation should have been estimated without a system prompt");
    let with = w
        .chat_estimate_with_system
        .expect("the conversation should have been estimated with a system prompt");

    assert!(
        with > without,
        "the system prompt is part of the request and must be counted"
    );
}
