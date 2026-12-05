//! `charter import` — put a configuration file, an Excel workbook, or a CSV
//! file into the registry.
//!
//! `config` applies a hand-written registry file. `excel` and `csv` infer
//! resources and fields from a spreadsheet instead, and with `--data` also
//! queue the file's rows for loading.
//!
//! All three report what they would import and write nothing until `--apply`
//! says to.

mod command;

mod config_error;
mod infer;
mod json;
mod load;

#[allow(clippy::wildcard_imports)] // re-export the leaf module
pub(crate) use command::*;
