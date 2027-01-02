//! Shared production Git isolation lives with the native Git verification adapter.

pub use akra_verification_native::git_command::{
    command, command_for_program, command_with_program, is_git_program,
};

/// The executable fixture policy of the unit tests. A crate selects it with its own `cfg(test)`; the feature
/// only adds this module and never changes the functions above.
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
