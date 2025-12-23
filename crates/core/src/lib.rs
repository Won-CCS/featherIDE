//! FeatherIDE Core - UI independent logic
//!
//! This crate contains all business logic for the IDE,
//! following the principle of separating core from UI.

pub mod document;
pub mod event;
pub mod patch;
pub mod state;
pub mod terminal;
pub mod workspace;

pub use document::{Document, DocumentId};
pub use event::{Command, Event};
pub use patch::{EditTransaction, Patch, PatchError};
pub use state::{AppState, PanelFocus, WorkspaceState};
pub use terminal::{CellStyle, TermColor, TerminalSession, TerminalSessionId, TerminalStatus};
pub use workspace::Workspace;
