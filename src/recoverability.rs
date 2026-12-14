//! Decide whether an encountered error should end the run.
//!
//! Some provider errors cannot be recovered from by continuing the session,
//! and letting the session continue only produces long loops. This module
//! provides the single place where that decision is made.
//!
//! Recoverability is modeled as a *predicate* over [MessageErrorKind] rather
//! than a match over specific variants. [MessageErrorKind::ContextLengthExceeded]
//! is therefore a configuration of the predicate rather than a specialized
//! case, and new error kinds can be classified without touching the handler.
//!
//! The configuration is intended to be adjusted programmatically (see
//! [Recoverability::new] and [Recoverability::also_unrecoverable]). It
//! deliberately has no configuration-file, CLI, or TOML/YAML surface.

use oi_kit_provider_types::conversation::message::MessageErrorKind;

/// Decide whether an encountered error kind is recoverable.
///
/// A recoverable error leaves the session free to continue, while an
/// unrecoverable one should end the run.
pub struct Recoverability {
    is_recoverable: Box<dyn Fn(&MessageErrorKind) -> bool + Send + Sync>,
}

impl Default for Recoverability {
    /// Only `ContextLengthExceeded` ends the run; every other kind may continue.
    fn default() -> Self {
        Self::new(|kind| !matches!(kind, MessageErrorKind::ContextLengthExceeded))
    }
}

impl Recoverability {
    /// Decide recoverability using `is_recoverable`.
    ///
    /// This replaces any existing configuration, so the decision can be
    /// adjusted programmatically at the point of wiring.
    pub fn new(
        is_recoverable: impl Fn(&MessageErrorKind) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            is_recoverable: Box::new(is_recoverable),
        }
    }

    /// Treat every kind in `kinds` as unrecoverable, in addition to whatever
    /// the current configuration already treats as unrecoverable.
    pub fn also_unrecoverable(self, kinds: Vec<MessageErrorKind>) -> Self {
        let previous = self.is_recoverable;
        Self {
            is_recoverable: Box::new(move |kind| !kinds.contains(kind) && previous(kind)),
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
    fn default_marks_context_length_exceeded_unrecoverable() {
        let recoverability = Recoverability::default();
        assert!(
            recoverability.is_unrecoverable(&MessageErrorKind::ContextLengthExceeded),
            "ContextLengthExceeded should end the run by default"
        );
    }

    #[test]
    fn default_marks_other_kinds_recoverable() {
        let recoverability = Recoverability::default();
        for kind in [
            MessageErrorKind::Authentication,
            MessageErrorKind::CreditsExhausted,
            MessageErrorKind::ResourceExhausted,
            MessageErrorKind::Other,
        ] {
            assert!(
                recoverability.is_recoverable(&kind),
                "{kind:?} should be recoverable by default"
            );
        }
    }

    #[test]
    fn supplied_predicate_changes_the_outcome() {
        let recoverability = Recoverability::new(|_| true);
        assert!(
            recoverability.is_recoverable(&MessageErrorKind::ContextLengthExceeded),
            "a supplied predicate should be able to make the default case recoverable"
        );

        let recoverability = Recoverability::new(|_| false);
        assert!(
            recoverability.is_unrecoverable(&MessageErrorKind::Other),
            "a supplied predicate should be able to make every kind unrecoverable"
        );
    }

    #[test]
    fn extension_adds_unrecoverable_kinds() {
        let recoverability = Recoverability::default()
            .also_unrecoverable(vec![MessageErrorKind::CreditsExhausted]);
        assert!(
            recoverability.is_unrecoverable(&MessageErrorKind::CreditsExhausted),
            "an extended kind should be unrecoverable"
        );
        assert!(
            recoverability.is_recoverable(&MessageErrorKind::Authentication),
            "kinds outside the extension should stay recoverable"
        );
        assert!(
            recoverability.is_unrecoverable(&MessageErrorKind::ContextLengthExceeded),
            "the default configuration should be preserved by an extension"
        );
    }
}
