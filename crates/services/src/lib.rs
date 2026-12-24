//! The application services: the use cases and their order (plan 50).
//! It knows the ports, the platform, and the domain. It does not know the outbound adapters, the composition, or
//! the inbound adapters. The module paths and the libtest names are the same as before the split.
#![deny(dead_code)]

pub mod application;

use akra_domain::domain;
use akra_platform::{configuration, diagnostics, panic_observation};
#[cfg(any(test, feature = "test-support"))]
pub mod test_utils {
    pub use akra_platform::test_utils::*;
    pub use akra_ports::test_utils::vault_binding;

    pub mod instant_replay;
}
