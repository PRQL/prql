mod bad_error_messages;
// These run the `prqlc` binary, which only works with the `cli` feature on a
// non-wasm target.
#[cfg(all(not(target_family = "wasm"), feature = "cli"))]
mod cli;
mod dbs;
mod error_messages;
mod queries;
mod sql;
