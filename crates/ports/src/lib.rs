//! The contracts between the application services and the adapters: traits, requests, and responses (plan 50).
//! It knows the domain and the platform, and no outer layer. The module paths and the libtest names are the
//! same as before the split.
//!
//! Another crate cannot construct or deserialize the evidence that a person confirmed an action (plan 50 §6.2).
//! Boundary tests, not the compiler, restrict who issues it. Each rejected example has a control that compiles,
//! so that the example fails for the restricted type only.
//!
//! `VaultUserConfirmation` comes only from a live grant of `VaultGrantLedger`:
//!
//! ```
//! use akra_domain::domain::issue_work::IssueReference;
//! use akra_ports::application::port::vault_unlock_grant::VaultUserConfirmation;
//! fn forge(issue: IssueReference, session_id: u64) -> Option<VaultUserConfirmation> {
//!     None
//! }
//! ```
//!
//! ```compile_fail
//! use akra_domain::domain::issue_work::IssueReference;
//! use akra_ports::application::port::vault_unlock_grant::VaultUserConfirmation;
//! fn forge(issue: IssueReference, session_id: u64) -> Option<VaultUserConfirmation> {
//!     Some(VaultUserConfirmation { issue, session_id })
//! }
//! ```
//!
//! ```
//! use akra_domain::domain::issue_work::IssueReference;
//! let read = serde_json::from_str::<IssueReference>;
//! ```
//!
//! ```compile_fail
//! use akra_ports::application::port::vault_unlock_grant::VaultUserConfirmation;
//! let read = serde_json::from_str::<VaultUserConfirmation>;
//! ```
//!
//! `VerifiedHumanConfirmation` comes only from the reply of the broker:
//!
//! ```
//! use akra_ports::application::port::inbound::stored_command_port::issue_confirmation::{
//!     IssueConfirmationTarget, VerifiedHumanConfirmation,
//! };
//! fn forge(target: IssueConfirmationTarget, confirmation_ref: String) -> Option<VerifiedHumanConfirmation> {
//!     None
//! }
//! ```
//!
//! ```compile_fail
//! use akra_ports::application::port::inbound::stored_command_port::issue_confirmation::{
//!     IssueConfirmationTarget, VerifiedHumanConfirmation,
//! };
//! fn forge(target: IssueConfirmationTarget, confirmation_ref: String) -> Option<VerifiedHumanConfirmation> {
//!     Some(VerifiedHumanConfirmation { target, confirmation_ref })
//! }
//! ```
//!
//! ```
//! use akra_ports::application::port::inbound::stored_command_port::issue_confirmation::IssueConfirmationTarget;
//! let read = serde_json::from_str::<IssueConfirmationTarget>;
//! ```
//!
//! ```compile_fail
//! use akra_ports::application::port::inbound::stored_command_port::issue_confirmation::VerifiedHumanConfirmation;
//! let read = serde_json::from_str::<VerifiedHumanConfirmation>;
//! ```
#![deny(dead_code)]

pub mod application;
/// Fixtures of the ports for the tests of other crates.
#[cfg(any(test, feature = "test-support"))]
pub mod test_utils {
    pub mod project_context;
    pub mod vault_binding;
}

use akra_domain::domain;
use akra_platform::configuration;
