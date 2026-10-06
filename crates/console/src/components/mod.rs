//! Topcoat UI components copied into this crate.
//!
//! `topcoat ui add` vendors each file from the built-in registry so the console
//! can restyle them. The module list matches [`components.toml`](../../components.toml).
//! `sheet` is included because the vendored sidebar imports it.

// Registry sources are kept as published. Unused pieces stay so a later page
// can call them, and the generated `Props` derive trips lints we do not
// rewrite the files to silence.
#![allow(
    dead_code,
    unreachable_pub,
    clippy::pedantic,
    clippy::nursery,
    clippy::same_name_method,
    clippy::too_many_lines
)]

pub mod alert;
pub mod badge;
pub mod breadcrumb;
pub mod button;
pub mod card;
pub mod checkbox;
pub mod dialog;
pub mod field;
pub mod input;
pub mod label;
pub mod select;
pub mod separator;
pub mod sheet;
pub mod sidebar;
pub mod skeleton;
pub mod table;
pub mod textarea;
