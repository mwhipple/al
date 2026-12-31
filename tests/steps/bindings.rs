//! Step definitions for the metaconstants a scenario binds its values to.
//!
//! A metaconstant stands in for a value whose particular value is not what the
//! scenario turns on. Naming the role keeps the spec from stating a number that
//! carries no meaning of its own, and binding it to a random value keeps
//! scenarios that reach shared state from colliding with one another.
//!
//! The bindings are rendered into a step's text by [`super::interpolate`], so
//! the gherkin refers to a metaconstant by name rather than by value.

use cucumber::given;
use uuid::Uuid;

use crate::World;

/// The largest number a metaconstant is drawn from.
///
/// Bounded rather than the whole range of a word, so that there is always room
/// to draw a number below one already bound, which the scenarios that turn on
/// the ordering of two values need.
const LIMIT: u32 = 1_000_000;

/// Bind a metaconstant to a random number.
#[given(expr = "the metaconstant {string} is assigned a random number")]
async fn the_metaconstant_is_assigned_a_random_number(w: &mut World, name: String) {
    let value = draw_distinctly(&w.bindings, LIMIT);
    w.bindings.insert(name, value.to_string());
}

/// Bind a metaconstant to a random number below one already bound.
///
/// Some scenarios turn on the ordering of two values rather than on either
/// value, so the second is drawn from below the first instead of independently.
#[given(expr = "the metaconstant {string} is assigned a random number below {word}")]
async fn the_metaconstant_is_assigned_a_random_number_below(
    w: &mut World,
    name: String,
    below: String,
) {
    let bound = super::interpolate_number(w, &below);
    assert!(bound > 1, "a number below {bound} leaves no room for another");

    let value = draw_distinctly(&w.bindings, bound - 1);
    w.bindings.insert(name, (value + 1).to_string());
}

/// Draw a number in `1..=limit` that no metaconstant in this scenario holds.
///
/// Two metaconstants in one scenario standing for the same value would put the
/// same issue on the board twice, which is not any scenario's intent.
fn draw_distinctly(bindings: &std::collections::HashMap<String, String>, limit: u32) -> u32 {
    let held = |value: u32| {
        bindings
            .values()
            .any(|bound| bound.parse::<u32>().is_ok_and(|bound| bound == value))
    };

    let mut value = draw(limit);
    while held(value) {
        value = draw(limit);
    }
    value
}

/// Draw a number in `1..=limit`.
///
/// The randomness comes from a UUIDv4, which is already a dependency and so
/// needs no generator of its own.
fn draw(limit: u32) -> u32 {
    (Uuid::new_v4().as_u128() as u32) % limit + 1
}
