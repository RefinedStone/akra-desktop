//! Plan 40's single-step decision policy. The caller supplies time and committed state.

pub mod model;
mod policy;

pub use policy::next_action;
pub use policy::verified_action;

#[cfg(test)]
mod tests;
