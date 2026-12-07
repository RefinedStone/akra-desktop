//! First slice of #2819. Expose the typed correlation/decision contract to the
//! future kernel owner; no arbitrary PR registration command is enabled here.
pub use crate::domain::pr_creation_offer::{
    CommandOutcome, CompletedCommand, DecisionResult, OfferDecision, OfferStatus,
    PrCreationObservation, PrCreationOffer, PrCreationOfferLedger, PrIdentity, PrPollEvidence,
    RegistrationIntent, WorktreeHead,
};
