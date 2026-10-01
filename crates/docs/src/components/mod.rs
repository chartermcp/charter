//! Topcoat UI components copied into this crate.
//!
//! `topcoat ui add` vendors each file from the built-in registry so the docs
//! site can restyle them. The module list matches [`components.toml`](../../components.toml).
//! Components not listed there are local and shared by the docs pages.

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

pub mod accordion;
pub mod alert;
pub mod badge;
pub mod breadcrumb;
pub mod button;
pub mod card;
pub mod checkbox;
pub mod code;
pub mod conditional_field_set;
pub mod dialog;
pub mod field;
pub mod field_row;
pub mod form_section;
pub mod input;
pub mod label;
pub mod pair_tabs;
pub mod select;
pub mod separator;
pub mod sheet;
pub mod sidebar;
pub mod skeleton;
pub mod spinner;
pub mod switch;
pub mod table;
pub mod tabs;
pub mod textarea;
