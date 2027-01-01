// The `tr!` macro must be known to the other modules, so this one is first.
#[macro_use]
pub mod lang;
pub mod app;
pub mod assoc;
pub mod blocks;
pub mod board;
pub mod changes;
pub mod cmake;
pub mod code;
pub mod debug;
mod debug_ui;
pub mod dialogs;
pub mod editor;
pub mod fixes;
pub mod git;
pub mod git_ui;
pub mod highlight;
pub mod history;
pub mod icons;
pub mod idf;
pub mod import;
pub mod instance;
pub mod launcher;
pub mod lsp;
pub mod memory;
pub mod mi;
pub mod monitor;
pub mod naming;
pub mod navigate;
pub mod new_item;
pub mod partitions;
pub mod probe;
pub mod project;
pub mod recent;
pub mod registers;
pub mod settings;
mod settings_pages;
pub mod shortcuts;
pub mod size;
pub mod snippets;
pub mod structure;
pub mod style;
pub mod symbols;
pub mod terminal;
pub mod ui;

/// The version of the program, also used by `scripts/build-appimage.sh`.
pub const VERSION: &str = include_str!("../version.txt").trim_ascii();
