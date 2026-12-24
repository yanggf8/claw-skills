//! fin-watch: the weekly-review checklist of `~/b/finance-engineering` as a
//! weekly digest, plus a one-shot alert when a written threshold is crossed.
//! Facts only; it never says buy, sell or rebalance.

pub mod alert;
pub mod checks;
pub mod config;
pub mod overview;
pub mod render;
pub mod run;
