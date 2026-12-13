//! The rules about what may live where in this repository, checked.
//!
//! There is nothing to use here. The rules are in `tests/`: `boundaries.rs` reads the other
//! crates' manifests and sources and fails, saying where and why, when one of them holds
//! what its place does not allow; `seams.rs` keeps the table of seams in
//! `docs/architecture.md` and the seams marked in the core's code the same. `cargo test --workspace` runs it with everything
//! else, so a change that crosses a boundary does not pass.
//!
//! What the rules are for is in `docs/architecture.md`.
