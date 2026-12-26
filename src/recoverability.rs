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
//! signature. The predicate carries the whole policy, so the wrapper is
//! omitted.
//!
//! This module supplies the mechanism only. There is no default policy: the
//! classification of any particular kind (including
//! [MessageErrorKind::ContextLengthExceeded]) belongs to the instance
//! configuration supplied at the point of wiring. The configuration is intended
//! to be adjusted programmatically and deliberately has no configuration-file,
//! CLI, or TOML/YAML surface.

use oi_kit_provider_types::conversation::message::MessageErrorKind;

/// A recoverability policy: whether an encountered error kind may be recovered
/// from by continuing the session.
///
/// A recoverable error leaves the session free to continue, while an
/// unrecoverable one should end the run. The negation is stated by the caller
/// at the point where it decides to end the run, so there is one decision and
/// one name for it.
pub type Recoverability = Box<dyn Fn(&MessageErrorKind) -> bool + Send + Sync>;

#[cfg(test)]
mod tests {
    use super::*;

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
}
