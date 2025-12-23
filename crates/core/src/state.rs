//! Application state machine
//!
//! Uses Rust's type system to prevent invalid states.
//! When in NoWorkspace state, editing/terminal operations are impossible.

use crate::workspace::Workspace;

/// Application state - enforces valid state transitions at compile time
#[derive(Debug)]
pub enum AppState {
    /// No workspace is open. Only OpenWorkspace command is valid.
    NoWorkspace,
    /// A workspace is open. All operations are available.
    WorkspaceOpen(WorkspaceState),
}

/// State when a workspace is open
#[derive(Debug)]
pub struct WorkspaceState {
    /// The currently open workspace
    pub workspace: Workspace,
    /// Currently focused panel
    pub focus: PanelFocus,
    /// Whether terminal panel is visible
    pub terminal_visible: bool,
    /// Status message to display
    pub status_message: Option<String>,
}

/// Which panel currently has focus
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PanelFocus {
    #[default]
    Explorer,
    Editor,
    Terminal,
}

impl AppState {
    /// Create initial state with no workspace
    pub fn new() -> Self {
        AppState::NoWorkspace
    }

    /// Check if a workspace is open
    pub fn has_workspace(&self) -> bool {
        matches!(self, AppState::WorkspaceOpen(_))
    }

    /// Get workspace state if open, None otherwise
    pub fn workspace_state(&self) -> Option<&WorkspaceState> {
        match self {
            AppState::NoWorkspace => None,
            AppState::WorkspaceOpen(state) => Some(state),
        }
    }

    /// Get mutable workspace state if open, None otherwise
    pub fn workspace_state_mut(&mut self) -> Option<&mut WorkspaceState> {
        match self {
            AppState::NoWorkspace => None,
            AppState::WorkspaceOpen(state) => Some(state),
        }
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceState {
    /// Create new workspace state
    pub fn new(workspace: Workspace) -> Self {
        Self {
            workspace,
            focus: PanelFocus::Explorer,
            terminal_visible: false,
            status_message: None,
        }
    }

    /// Set status message
    pub fn set_status(&mut self, message: impl Into<String>) {
        self.status_message = Some(message.into());
    }

    /// Clear status message
    pub fn clear_status(&mut self) {
        self.status_message = None;
    }

    /// Cycle focus to next panel
    pub fn cycle_focus(&mut self) {
        self.focus = match self.focus {
            PanelFocus::Explorer => PanelFocus::Editor,
            PanelFocus::Editor => {
                if self.terminal_visible {
                    PanelFocus::Terminal
                } else {
                    PanelFocus::Explorer
                }
            }
            PanelFocus::Terminal => PanelFocus::Explorer,
        };
    }
}
