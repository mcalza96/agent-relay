//! Common double for tests: a fake session driver with no harness behind it.
//!
//! The implementation lives in [`crate::ficticio::Ficticio`]; this module
//! keeps the historical name so existing callers (`relay-engine` tests)
//! do not churn. New code uses `ficticio::Ficticio` directly.

#![forbid(unsafe_code)]

pub use crate::ficticio::Ficticio as FalsoHarness;
