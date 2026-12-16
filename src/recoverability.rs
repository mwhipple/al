//! Decide whether an encountered error should end the run.
//!
//! Some provider errors cannot be recovered from by continuing the session,
//! and letting the session continue only produces long loops. This module
//! provides the single place where that decision is made.
//!
//! Recoverability is modeled as a *predicate* over [MessageErrorKind] rather
//! than a match over specific variants, so no error kind is special-cased
//! here and new error kinds can be classified without touching the handler.
//!
//! This module supplies the mechanism only. There is no default policy: the
//! classification of any particular kind (including
//! [MessageErrorKind::ContextLengthExceeded]) belongs to the instance
//! configuration supplied at construction (see [Recoverability::new]). The
//! configuration is intended to be adjusted programmatically and deliberately
//! has no configuration-file, CLI, or TOML/YAML surface.

use oi_kit_provider_types::conversation::message::MessageErrorKind;

/// Decide whether an encountered error kind is recoverable.
///
/// A recoverable error leaves the session free to continue, while an
/// unrecoverable one should end the run.
pub struct Recoverability {
    is_recoverable: Box<dyn Fn(&MessageErrorKind) -> bool + Send + Sync>,
}

impl Recoverability {
    /// Decide recoverability using `is_recoverable`.
    ///
    /// This is the only means of construction, so the whole policy is present
    /// during construction and can be adjusted programmatically at the point
    /// of wiring.
    pub fn new(
        is_recoverable: impl Fn(&MessageErrorKind) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            is_recoverable: Box::new(is_recoverable),
        }
    }

    /// Whether `kind` may be recovered from by continuing.
    pub fn is_recoverable(&self, kind: &MessageErrorKind) -> bool {
        (self.is_recoverable)(kind)
    }

    /// Whether `kind` should end the run.
    pub fn is_unrecoverable(&self, kind: &MessageErrorKind) -> bool {
        !self.is_recoverable(kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supplied_predicate_changes_the_outcome() {
        let recoverability = Recoverability::new(|_| true);
        assert!(
            recoverability.is_recoverable(&MessageErrorKind::ContextLengthExceeded),
            "a supplied predicate should be able to make the overflow recoverable"
        );

        let recoverability = Recoverability::new(|_| false);
        assert!(
            recoverability.is_unrecoverable(&MessageErrorKind::Other),
            "a supplied predicate should be able to make every kind unrecoverable"
        );
    }
}
