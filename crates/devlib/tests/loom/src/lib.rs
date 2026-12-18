//! The loom model of the shared lease table. Built only with `--cfg loom`.
#![cfg(loom)]

#[allow(
    dead_code,
    unreachable_pub,
    reason = "the model uses the shared table only"
)]
#[path = "../../../src/lease/mod.rs"]
pub mod lease;

#[cfg(test)]
mod model;
