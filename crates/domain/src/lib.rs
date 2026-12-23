//! Pure Akra state and rules. It has no application, adapter, or runtime dependency (plan 50).
//! The inner `domain` module keeps the `crate::domain::...` paths and the libtest names that it had in the root.
#![deny(dead_code)]

pub mod domain;
