//! Event and Command definitions
//!
//! UI emits Commands, core processes them and may emit Events.
//! This enables message-driven architecture without shared mutable state.

use std::path::PathBuf;

/// Commands that can be issued to the application
#[derive(Debug, Clone)]
pub enum Command {
    // Workspace commands
    /// Open a workspace at the given path
    OpenWorkspace(PathBuf),
    /// Refresh file index
    RefreshFiles,

    // Navigation commands
    /// Cycle focus between panels
    CycleFocus,
    /// Move selection up in current panel
    MoveUp,
    /// Move selection down in current panel
    MoveDown,
    /// Move cursor left (editor)
    MoveLeft,
    /// Move cursor right (editor)
    MoveRight,
    /// Confirm selection / open file
    Confirm,

    // Editor commands
    /// Insert character
    InsertChar(char),
    /// Delete character before cursor (backspace)
    Backspace,
    /// Delete character at cursor
    Delete,
    /// Save current document
    Save,

    // Terminal commands
    /// Toggle terminal visibility
    ToggleTerminal,
    /// Run command in terminal
    RunCommand(String),
    /// Kill running process
    KillProcess,
    /// Send input to terminal
    TerminalInput(String),

    // Patch commands
    /// Apply a unified diff patch
    ApplyDiff(String),
    /// Apply structured JSON edit
    ApplyJsonEdit(String),

    // Application commands
    /// Quit the application
    Quit,
}

/// Events emitted by core after processing commands
#[derive(Debug, Clone)]
pub enum Event {
    /// Workspace was opened successfully
    WorkspaceOpened,
    /// File was opened successfully
    FileOpened(PathBuf),
    /// File was saved successfully
    FileSaved(PathBuf),
    /// Files index was refreshed
    FilesRefreshed,
    /// Error occurred
    Error(String),
    /// Status message to display
    StatusMessage(String),
    /// Patch was applied successfully
    PatchApplied { files_changed: usize },
    /// Patch application failed
    PatchFailed(String),
    /// Terminal output received
    TerminalOutput(String),
    /// Process started
    ProcessStarted,
    /// Process ended
    ProcessEnded { exit_code: Option<i32> },
    /// Application should quit
    ShouldQuit,
}
