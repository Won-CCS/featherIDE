//! Main application UI and event loop

use crate::editor_view::EditorView;
use crate::explorer_view::{ExplorerView, TreeEntry};
use crate::terminal_view::TerminalView;
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent, MouseEventKind};
use feather_core::{
    AppState, PanelFocus, TerminalSession, TerminalSessionId, Workspace, WorkspaceState,
};
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
    Frame,
};
use std::path::PathBuf;
use std::time::Duration;

/// Main application struct
pub struct App {
    /// Application state
    state: AppState,
    /// Whether the app should quit
    should_quit: bool,
    /// Terminal sessions (PTY-based)
    terminals: Vec<TerminalSession>,
    /// Active terminal index
    active_terminal: usize,
    /// Next terminal ID
    next_terminal_id: u64,
    /// Patch input mode
    patch_input_mode: bool,
    /// Patch input buffer
    patch_input: String,
    /// Last terminal area size for resize detection
    last_terminal_size: (u16, u16),
    /// Debug mode for terminal
    terminal_debug: bool,
    /// Go to directory mode
    goto_mode: bool,
    /// Go to directory input buffer
    goto_input: String,
    /// Go to directory completions
    goto_completions: Vec<String>,
    /// Go to directory completion index
    goto_completion_idx: usize,
    /// New file/folder creation mode
    create_mode: Option<CreateMode>,
    /// Create input buffer
    create_input: String,
    /// Terminal height percentage (0-100)
    terminal_height_percent: u16,
    /// Explorer width percentage (0-100)
    explorer_width_percent: u16,
    /// Current total area for mouse position calculation
    current_area: Rect,
    /// Dragging state
    dragging: DragState,
    /// Editor area for mouse click handling
    editor_area: Rect,
    /// Editor scroll offset for mouse click calculation
    editor_scroll_offset: usize,
    /// Cached explorer tree entries
    explorer_cache: Vec<TreeEntry>,
    /// Version of cached explorer tree
    explorer_cache_version: u64,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum DragState {
    #[default]
    None,
    TerminalBorder,
    ExplorerBorder,
    EditorSelection,
}

#[derive(Clone, Copy, PartialEq)]
enum CreateMode {
    File,
    Folder,
}

impl App {
    /// Create new application
    pub fn new() -> Self {
        Self {
            state: AppState::new(),
            should_quit: false,
            terminals: Vec::new(),
            active_terminal: 0,
            next_terminal_id: 0,
            patch_input_mode: false,
            patch_input: String::new(),
            last_terminal_size: (80, 24),
            terminal_debug: false,
            goto_mode: false,
            goto_input: String::new(),
            goto_completions: Vec::new(),
            goto_completion_idx: 0,
            create_mode: None,
            create_input: String::new(),
            terminal_height_percent: 30,
            explorer_width_percent: 25,
            current_area: Rect::default(),
            dragging: DragState::None,
            editor_area: Rect::default(),
            editor_scroll_offset: 0,
            explorer_cache: Vec::new(),
            explorer_cache_version: u64::MAX, // Force initial rebuild
        }
    }

    /// Get active terminal (if any)
    fn active_terminal(&self) -> Option<&TerminalSession> {
        self.terminals.get(self.active_terminal)
    }

    /// Get cached explorer entries, rebuilding if needed
    fn get_explorer_entries(&mut self) -> &[TreeEntry] {
        if let Some(ws_state) = self.state.workspace_state() {
            let current_version = ws_state.workspace.tree_version();
            if self.explorer_cache_version != current_version {
                self.explorer_cache = ExplorerView::build_visible_entries(&ws_state.workspace);
                self.explorer_cache_version = current_version;
            }
        }
        &self.explorer_cache
    }

    /// Get active terminal mutably (if any)
    fn active_terminal_mut(&mut self) -> Option<&mut TerminalSession> {
        self.terminals.get_mut(self.active_terminal)
    }

    /// Create a new terminal
    fn create_terminal(&mut self, working_dir: &std::path::Path) -> Result<()> {
        let id = TerminalSessionId::new(self.next_terminal_id);
        self.next_terminal_id += 1;

        let mut session = TerminalSession::new(id);
        let (cols, rows) = self.last_terminal_size;
        session.start(working_dir, cols, rows)?;

        self.terminals.push(session);
        self.active_terminal = self.terminals.len() - 1;
        Ok(())
    }

    /// Kill current terminal
    fn kill_current_terminal(&mut self) {
        if let Some(terminal) = self.terminals.get_mut(self.active_terminal) {
            terminal.kill();
        }
        if !self.terminals.is_empty() {
            self.terminals.remove(self.active_terminal);
            if self.active_terminal >= self.terminals.len() && self.active_terminal > 0 {
                self.active_terminal -= 1;
            }
        }
    }

    /// Switch to next terminal
    fn next_terminal(&mut self) {
        if !self.terminals.is_empty() {
            self.active_terminal = (self.active_terminal + 1) % self.terminals.len();
        }
    }

    /// Switch to previous terminal
    fn prev_terminal(&mut self) {
        if !self.terminals.is_empty() {
            self.active_terminal = if self.active_terminal == 0 {
                self.terminals.len() - 1
            } else {
                self.active_terminal - 1
            };
        }
    }

    /// Open a workspace
    pub fn open_workspace(&mut self, path: PathBuf) -> Result<()> {
        let workspace = Workspace::open(path)?;
        self.state = AppState::WorkspaceOpen(WorkspaceState::new(workspace));
        Ok(())
    }

    /// Check if should quit
    pub fn should_quit(&self) -> bool {
        self.should_quit
    }

    /// Update terminal size based on area
    pub fn update_terminal_size(&mut self, area: Rect) {
        // Save current area for mouse position calculations
        self.current_area = area;

        // Calculate content area (minus status bar)
        let content_height = area.height.saturating_sub(1);

        // Calculate editor area for mouse click handling
        let ws_state = self.state.workspace_state();
        let terminal_visible = ws_state.map(|ws| ws.terminal_visible).unwrap_or(false);

        let editor_height = if terminal_visible {
            (content_height * (100 - self.terminal_height_percent) as u16) / 100
        } else {
            content_height
        };

        let explorer_width = (area.width * self.explorer_width_percent as u16) / 100;
        let editor_width = area.width - explorer_width;

        self.editor_area = Rect {
            x: area.x + explorer_width,
            y: area.y,
            width: editor_width,
            height: editor_height,
        };

        // Update editor scroll offset from document
        if let Some(ws) = self.state.workspace_state() {
            if let Some(doc) = ws.workspace.current_document() {
                self.editor_scroll_offset = doc.scroll_offset();
            }
        }

        // Calculate terminal area size based on current percentage
        let terminal_height = (content_height * self.terminal_height_percent as u16) / 100;
        let terminal_width = area.width.saturating_sub(2);
        let terminal_inner_height = terminal_height.saturating_sub(2);

        let new_size = (terminal_width, terminal_inner_height);
        if new_size != self.last_terminal_size && new_size.0 > 0 && new_size.1 > 0 {
            self.last_terminal_size = new_size;
            // Resize all terminals
            for terminal in &mut self.terminals {
                let _ = terminal.resize(new_size.0, new_size.1);
            }
        }
    }

    /// Handle input events
    pub fn handle_events(&mut self) -> Result<()> {
        // Update explorer cache if needed
        let _ = self.get_explorer_entries();

        // Check if terminal needs polling
        let terminal_visible = matches!(
            &self.state,
            AppState::WorkspaceOpen(ws) if ws.terminal_visible
        );
        let has_running_terminal = self.terminals.iter().any(|t| t.is_running());
        let terminal_active = terminal_visible && has_running_terminal;

        // Use shorter timeout when terminal is active for smoother output
        let timeout = if terminal_active { 8 } else { 16 };

        // Poll for input events
        if event::poll(Duration::from_millis(timeout))? {
            match event::read()? {
                Event::Key(key) => {
                    if key.kind == KeyEventKind::Press {
                        self.handle_key_event(key)?;
                    }
                }
                Event::Mouse(mouse) => {
                    self.handle_mouse_event(mouse)?;
                }
                _ => {}
            }
        }

        // Poll all terminal outputs after input handling
        if terminal_active {
            for terminal in &mut self.terminals {
                terminal.poll_output();
            }
        }

        Ok(())
    }

    fn handle_mouse_event(&mut self, mouse: MouseEvent) -> Result<()> {
        let ws_visible = matches!(&self.state, AppState::WorkspaceOpen(ws) if ws.terminal_visible);

        match mouse.kind {
            MouseEventKind::ScrollUp => {
                // Scroll based on mouse position, not focus
                let in_editor = mouse.column >= self.editor_area.x
                    && mouse.column < self.editor_area.x + self.editor_area.width
                    && mouse.row >= self.editor_area.y
                    && mouse.row < self.editor_area.y + self.editor_area.height;

                if in_editor {
                    if let Some(ws_state) = self.state.workspace_state_mut() {
                        if let Some(doc) = ws_state.workspace.current_document_mut() {
                            doc.scroll_up(3);
                        }
                    }
                } else if ws_visible {
                    // Assume terminal area if not in editor and terminal is visible
                    if let Some(terminal) = self.active_terminal_mut() {
                        terminal.scroll_up(3);
                    }
                }
            }
            MouseEventKind::ScrollDown => {
                let in_editor = mouse.column >= self.editor_area.x
                    && mouse.column < self.editor_area.x + self.editor_area.width
                    && mouse.row >= self.editor_area.y
                    && mouse.row < self.editor_area.y + self.editor_area.height;

                if in_editor {
                    if let Some(ws_state) = self.state.workspace_state_mut() {
                        if let Some(doc) = ws_state.workspace.current_document_mut() {
                            doc.scroll_down(3);
                        }
                    }
                } else if ws_visible {
                    if let Some(terminal) = self.active_terminal_mut() {
                        terminal.scroll_down(3);
                    }
                }
            }
            MouseEventKind::Down(_) => {
                // Check if clicking on a border
                let content_height = self.current_area.height.saturating_sub(1);

                if ws_visible {
                    // Terminal border (horizontal line between editor and terminal)
                    let terminal_top = self.current_area.y +
                        ((100 - self.terminal_height_percent) as u16 * content_height / 100);

                    if mouse.row >= terminal_top.saturating_sub(1) && mouse.row <= terminal_top + 1 {
                        self.dragging = DragState::TerminalBorder;
                        return Ok(());
                    }
                }

                // Explorer border (vertical line)
                let explorer_right = self.current_area.x +
                    (self.explorer_width_percent as u16 * self.current_area.width / 100);

                if mouse.column >= explorer_right.saturating_sub(1) && mouse.column <= explorer_right + 1 {
                    self.dragging = DragState::ExplorerBorder;
                    return Ok(());
                }

                // Check if clicking in editor area
                if mouse.column >= self.editor_area.x
                    && mouse.column < self.editor_area.x + self.editor_area.width
                    && mouse.row >= self.editor_area.y
                    && mouse.row < self.editor_area.y + self.editor_area.height
                {
                    // Start selection on click
                    self.handle_editor_click(mouse.column, mouse.row);
                    if let Some(ws_state) = self.state.workspace_state_mut() {
                        if let Some(doc) = ws_state.workspace.current_document_mut() {
                            doc.start_selection();
                        }
                    }
                    self.dragging = DragState::EditorSelection;
                }
            }
            MouseEventKind::Drag(_) => {
                match self.dragging {
                    DragState::TerminalBorder => {
                        let content_height = self.current_area.height.saturating_sub(1);
                        if content_height > 0 {
                            let relative_y = mouse.row.saturating_sub(self.current_area.y);
                            let new_percent = 100 - (relative_y * 100 / content_height);
                            self.terminal_height_percent = new_percent.clamp(10, 80);
                        }
                    }
                    DragState::ExplorerBorder => {
                        if self.current_area.width > 0 {
                            let relative_x = mouse.column.saturating_sub(self.current_area.x);
                            let new_percent = relative_x * 100 / self.current_area.width;
                            self.explorer_width_percent = new_percent.clamp(10, 50);
                        }
                    }
                    DragState::EditorSelection => {
                        // Update cursor position while dragging (selection anchor stays)
                        self.handle_editor_drag(mouse.column, mouse.row);
                    }
                    DragState::None => {}
                }
            }
            MouseEventKind::Up(_) => {
                if self.dragging == DragState::EditorSelection {
                    // Check if selection is empty (click without drag)
                    if let Some(ws_state) = self.state.workspace_state_mut() {
                        if let Some(doc) = ws_state.workspace.current_document_mut() {
                            if let Some((start, end)) = doc.selection_range() {
                                if start == end {
                                    doc.clear_selection();
                                }
                            }
                        }
                    }
                }
                self.dragging = DragState::None;
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_editor_drag(&mut self, mouse_col: u16, mouse_row: u16) {
        let ws_state = match self.state.workspace_state_mut() {
            Some(s) => s,
            None => return,
        };

        ws_state.focus = PanelFocus::Editor;

        let doc = match ws_state.workspace.current_document_mut() {
            Some(d) => d,
            None => return,
        };

        // Calculate inner area (minus border)
        let inner_x = self.editor_area.x + 1;
        let inner_y = self.editor_area.y + 1;

        if mouse_col < inner_x || mouse_row < inner_y {
            return;
        }

        let rel_col = (mouse_col - inner_x) as usize;
        let rel_row = (mouse_row - inner_y) as usize;

        // Calculate line number width
        let total_lines = doc.line_count();
        let line_num_width = total_lines.to_string().len().max(3) + 1;

        if rel_col < line_num_width {
            return;
        }
        let text_col = rel_col - line_num_width;

        // Calculate actual line from scroll offset
        let line = doc.scroll_offset() + rel_row;

        // Update cursor position (keeps selection anchor)
        doc.set_cursor(line, text_col);
    }

    fn handle_key_event(&mut self, key: KeyEvent) -> Result<()> {
        // Global shortcuts (always work, even when terminal is focused)
        match (key.modifiers, key.code) {
            (KeyModifiers::CONTROL, KeyCode::Char('q')) => {
                self.should_quit = true;
                return Ok(());
            }
            (KeyModifiers::CONTROL, KeyCode::Char('d')) => {
                self.terminal_debug = !self.terminal_debug;
                if let Some(ws_state) = self.state.workspace_state_mut() {
                    ws_state.set_status(if self.terminal_debug { "Terminal debug ON" } else { "Terminal debug OFF" });
                }
                return Ok(());
            }
            _ => {}
        }

        // Patch input mode
        if self.patch_input_mode {
            return self.handle_patch_input(key);
        }

        // Go to directory mode
        if self.goto_mode {
            return self.handle_goto_input(key);
        }

        // Create file/folder mode
        if self.create_mode.is_some() {
            return self.handle_create_input(key);
        }

        // Get current focus if workspace is open
        let focus = match &self.state {
            AppState::NoWorkspace => return Ok(()),
            AppState::WorkspaceOpen(ws) => ws.focus,
        };

        // If terminal has focus and active terminal is running, send keys directly to PTY
        let active_running = self.active_terminal().map(|t| t.is_running()).unwrap_or(false);
        if focus == PanelFocus::Terminal && active_running {
            return self.handle_terminal_key_pty(key);
        }

        // Handle workspace shortcuts
        match (key.modifiers, key.code) {
            // Save
            (KeyModifiers::CONTROL, KeyCode::Char('s')) => {
                if let Some(ws_state) = self.state.workspace_state_mut() {
                    if let Err(e) = ws_state.workspace.save_current() {
                        ws_state.set_status(format!("Save failed: {}", e));
                    } else {
                        ws_state.set_status("Saved");
                    }
                }
                return Ok(());
            }
            // Toggle terminal (show and focus, or hide)
            (KeyModifiers::CONTROL, KeyCode::Char('t')) => {
                if let Some(ws_state) = self.state.workspace_state_mut() {
                    if !ws_state.terminal_visible {
                        ws_state.terminal_visible = true;
                        ws_state.focus = PanelFocus::Terminal;
                    } else if ws_state.focus == PanelFocus::Terminal {
                        ws_state.terminal_visible = false;
                        ws_state.focus = PanelFocus::Editor;
                    } else {
                        ws_state.focus = PanelFocus::Terminal;
                    }
                }
                return Ok(());
            }
            // Start patch input
            (KeyModifiers::CONTROL, KeyCode::Char('p')) => {
                self.patch_input_mode = true;
                self.patch_input.clear();
                if let Some(ws_state) = self.state.workspace_state_mut() {
                    ws_state.set_status("Paste patch (Ctrl+Enter to apply, Esc to cancel)");
                }
                return Ok(());
            }
            // Go to directory
            (KeyModifiers::CONTROL, KeyCode::Char('g')) => {
                self.goto_mode = true;
                self.goto_input.clear();
                self.goto_completions.clear();
                self.goto_completion_idx = 0;
                // Start with current workspace root
                if let Some(ws_state) = self.state.workspace_state() {
                    self.goto_input = ws_state.workspace.root().to_string_lossy().to_string();
                    if !self.goto_input.ends_with('\\') {
                        self.goto_input.push('\\');
                    }
                }
                if let Some(ws_state) = self.state.workspace_state_mut() {
                    ws_state.set_status("Go to directory (Tab: complete, Enter: go, Esc: cancel)");
                }
                return Ok(());
            }
            // Shift+Tab to cycle focus backwards
            (KeyModifiers::SHIFT, KeyCode::BackTab) => {
                if let Some(ws_state) = self.state.workspace_state_mut() {
                    ws_state.cycle_focus();
                }
                return Ok(());
            }
            _ => {}
        }

        // Panel-specific handling
        match focus {
            PanelFocus::Explorer => self.handle_explorer_key(key),
            PanelFocus::Editor => self.handle_editor_key(key),
            PanelFocus::Terminal => self.handle_terminal_key_idle(key),
        }
    }

    fn handle_explorer_key(&mut self, key: KeyEvent) -> Result<()> {
        // Update cache and get entry info
        let _ = self.get_explorer_entries();
        let entry_count = self.explorer_cache.len();

        // Get selected entry info before mutable borrow
        let selected = self.state.workspace_state()
            .map(|ws| ws.workspace.explorer_selected())
            .unwrap_or(0);

        let selected_entry_info = self.explorer_cache.get(selected).map(|e| {
            (e.path.clone(), e.is_dir, e.is_expanded)
        });

        let ws_state = match self.state.workspace_state_mut() {
            Some(s) => s,
            None => return Ok(()),
        };

        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                if selected > 0 {
                    ws_state.workspace.set_explorer_selected(selected - 1);
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if selected + 1 < entry_count {
                    ws_state.workspace.set_explorer_selected(selected + 1);
                }
            }
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                if let Some((path, is_dir, _)) = selected_entry_info {
                    if is_dir {
                        ws_state.workspace.toggle_folder(&path);
                    } else {
                        match ws_state.workspace.open_file(&path) {
                            Ok(_) => ws_state.focus = PanelFocus::Editor,
                            Err(e) => ws_state.set_status(format!("Open failed: {}", e)),
                        }
                    }
                }
            }
            KeyCode::Left | KeyCode::Char('h') => {
                if let Some((path, is_dir, is_expanded)) = selected_entry_info {
                    if is_dir && is_expanded {
                        ws_state.workspace.collapse_folder(&path);
                    }
                }
            }
            KeyCode::Char('r') => {
                ws_state.workspace.set_explorer_selected(0);
                if let Err(e) = ws_state.workspace.scan_files() {
                    ws_state.set_status(format!("Refresh failed: {}", e));
                } else {
                    ws_state.set_status("Files refreshed");
                }
            }
            KeyCode::Char('g') => {
                self.goto_mode = true;
                self.goto_input.clear();
                self.goto_completions.clear();
                self.goto_completion_idx = 0;
                self.goto_input = ws_state.workspace.root().to_string_lossy().to_string();
                if !self.goto_input.ends_with('\\') {
                    self.goto_input.push('\\');
                }
                ws_state.set_status("Go to directory (Tab: complete, Enter: go, Esc: cancel)");
            }
            KeyCode::Char('f') => {
                self.create_mode = Some(CreateMode::File);
                self.create_input.clear();
                ws_state.set_status("New file name (Enter: create, Esc: cancel)");
            }
            KeyCode::Char('F') => {
                self.create_mode = Some(CreateMode::Folder);
                self.create_input.clear();
                ws_state.set_status("New folder name (Enter: create, Esc: cancel)");
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_editor_key(&mut self, key: KeyEvent) -> Result<()> {
        let ws_state = match self.state.workspace_state_mut() {
            Some(s) => s,
            None => return Ok(()),
        };

        if let Some(doc) = ws_state.workspace.current_document_mut() {
            match (key.modifiers, key.code) {
                // Select all
                (KeyModifiers::CONTROL, KeyCode::Char('a')) => {
                    doc.select_all();
                }
                // Copy
                (KeyModifiers::CONTROL, KeyCode::Char('c')) => {
                    if let Some(text) = doc.selected_text() {
                        let _ = cli_clipboard::set_contents(text);
                    }
                }
                // Cut
                (KeyModifiers::CONTROL, KeyCode::Char('x')) => {
                    if let Some(text) = doc.delete_selection() {
                        let _ = cli_clipboard::set_contents(text);
                    }
                }
                // Paste
                (KeyModifiers::CONTROL, KeyCode::Char('v')) => {
                    if let Ok(text) = cli_clipboard::get_contents() {
                        doc.insert_text(&text);
                    }
                }
                // Cursor movement clears selection
                (KeyModifiers::NONE, KeyCode::Up) => {
                    doc.clear_selection();
                    doc.move_cursor_up();
                }
                (KeyModifiers::NONE, KeyCode::Down) => {
                    doc.clear_selection();
                    doc.move_cursor_down();
                }
                (KeyModifiers::NONE, KeyCode::Left) => {
                    doc.clear_selection();
                    doc.move_cursor_left();
                }
                (KeyModifiers::NONE, KeyCode::Right) => {
                    doc.clear_selection();
                    doc.move_cursor_right();
                }
                // Backspace/Delete with selection deletes selection
                (KeyModifiers::NONE, KeyCode::Backspace) => {
                    if doc.selection_anchor().is_some() {
                        doc.delete_selection();
                    } else {
                        doc.delete_char_before();
                    }
                }
                (KeyModifiers::NONE, KeyCode::Delete) => {
                    if doc.selection_anchor().is_some() {
                        doc.delete_selection();
                    } else {
                        doc.delete_char_at();
                    }
                }
                // Enter replaces selection
                (KeyModifiers::NONE, KeyCode::Enter) => {
                    doc.delete_selection();
                    doc.insert_char('\n');
                }
                // Character input replaces selection
                (KeyModifiers::NONE, KeyCode::Char(c)) => {
                    doc.delete_selection();
                    doc.insert_char(c);
                }
                (KeyModifiers::SHIFT, KeyCode::Char(c)) => {
                    doc.delete_selection();
                    doc.insert_char(c);
                }
                // Home/End
                (KeyModifiers::NONE, KeyCode::Home) => {
                    doc.clear_selection();
                    let (line, _) = doc.cursor();
                    doc.set_cursor(line, 0);
                }
                (KeyModifiers::NONE, KeyCode::End) => {
                    doc.clear_selection();
                    let (line, _) = doc.cursor();
                    if let Some(line_text) = doc.line(line) {
                        doc.set_cursor(line, line_text.trim_end_matches('\n').len());
                    }
                }
                // Page Up/Down
                (KeyModifiers::NONE, KeyCode::PageUp) => {
                    doc.clear_selection();
                    doc.scroll_up(10);
                }
                (KeyModifiers::NONE, KeyCode::PageDown) => {
                    doc.clear_selection();
                    doc.scroll_down(10);
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Handle terminal key when PTY is running - send directly to shell
    fn handle_terminal_key_pty(&mut self, key: KeyEvent) -> Result<()> {
        // Escape or Shift+Tab exits terminal focus
        if key.code == KeyCode::Esc && key.modifiers == KeyModifiers::NONE {
            if let Some(ws_state) = self.state.workspace_state_mut() {
                ws_state.focus = PanelFocus::Explorer;
            }
            return Ok(());
        }
        if key.code == KeyCode::BackTab && key.modifiers == KeyModifiers::SHIFT {
            if let Some(ws_state) = self.state.workspace_state_mut() {
                ws_state.cycle_focus();
            }
            return Ok(());
        }

        // Convert key event to bytes for terminal
        let bytes: Option<Vec<u8>> = match (key.modifiers, key.code) {
            // Ctrl+C - send interrupt
            (KeyModifiers::CONTROL, KeyCode::Char('c')) => Some(vec![0x03]),
            // Ctrl+D - EOF
            (KeyModifiers::CONTROL, KeyCode::Char('d')) => Some(vec![0x04]),
            // Ctrl+L - clear screen
            (KeyModifiers::CONTROL, KeyCode::Char('l')) => {
                if let Some(terminal) = self.active_terminal_mut() {
                    terminal.clear_screen();
                }
                None
            }
            // Ctrl+N - new terminal
            (KeyModifiers::CONTROL, KeyCode::Char('n')) => {
                // Get working dir first to avoid borrow issues
                let working_dir = self.state.workspace_state()
                    .map(|ws| ws.workspace.root().to_path_buf());
                if let Some(dir) = working_dir {
                    let result = self.create_terminal(&dir);
                    let terminal_count = self.terminals.len();
                    if let Some(ws_state) = self.state.workspace_state_mut() {
                        match result {
                            Ok(()) => ws_state.set_status(format!("Terminal {} created", terminal_count)),
                            Err(e) => ws_state.set_status(format!("Failed to create terminal: {}", e)),
                        }
                    }
                }
                return Ok(());
            }
            // Ctrl+W - kill current terminal
            (KeyModifiers::CONTROL, KeyCode::Char('w')) => {
                self.kill_current_terminal();
                if let Some(ws_state) = self.state.workspace_state_mut() {
                    if self.terminals.is_empty() {
                        ws_state.set_status("All terminals closed");
                    } else {
                        ws_state.set_status(format!("Terminal closed. {} remaining", self.terminals.len()));
                    }
                }
                return Ok(());
            }
            // Ctrl+Right - next terminal
            (KeyModifiers::CONTROL, KeyCode::Right) => {
                self.next_terminal();
                if let Some(ws_state) = self.state.workspace_state_mut() {
                    ws_state.set_status(format!("Terminal {}/{}", self.active_terminal + 1, self.terminals.len()));
                }
                return Ok(());
            }
            // Ctrl+Left - previous terminal
            (KeyModifiers::CONTROL, KeyCode::Left) => {
                self.prev_terminal();
                if let Some(ws_state) = self.state.workspace_state_mut() {
                    ws_state.set_status(format!("Terminal {}/{}", self.active_terminal + 1, self.terminals.len()));
                }
                return Ok(());
            }
            // Tab - send to shell for completion
            (KeyModifiers::NONE, KeyCode::Tab) => Some(vec![b'\t']),
            // Regular characters
            (KeyModifiers::NONE, KeyCode::Char(c)) => Some(c.to_string().into_bytes()),
            (KeyModifiers::SHIFT, KeyCode::Char(c)) => Some(c.to_string().into_bytes()),
            // Enter
            (KeyModifiers::NONE, KeyCode::Enter) => Some(vec![b'\r']),
            // Backspace - send both codes for compatibility
            (KeyModifiers::NONE, KeyCode::Backspace) => Some(vec![0x7f]),
            // Arrow keys
            (KeyModifiers::NONE, KeyCode::Up) => Some(b"\x1b[A".to_vec()),
            (KeyModifiers::NONE, KeyCode::Down) => Some(b"\x1b[B".to_vec()),
            (KeyModifiers::NONE, KeyCode::Right) => Some(b"\x1b[C".to_vec()),
            (KeyModifiers::NONE, KeyCode::Left) => Some(b"\x1b[D".to_vec()),
            // Home/End
            (KeyModifiers::NONE, KeyCode::Home) => Some(b"\x1b[H".to_vec()),
            (KeyModifiers::NONE, KeyCode::End) => Some(b"\x1b[F".to_vec()),
            // Delete
            (KeyModifiers::NONE, KeyCode::Delete) => Some(b"\x1b[3~".to_vec()),
            // Page Up/Down for scrolling (local)
            (KeyModifiers::NONE, KeyCode::PageUp) => {
                if let Some(terminal) = self.active_terminal_mut() {
                    terminal.scroll_up(10);
                }
                None
            }
            (KeyModifiers::NONE, KeyCode::PageDown) => {
                if let Some(terminal) = self.active_terminal_mut() {
                    terminal.scroll_down(10);
                }
                None
            }
            _ => None,
        };

        if let Some(data) = bytes {
            if let Some(terminal) = self.active_terminal_mut() {
                terminal.send_key(&data)?;
            }
        }

        Ok(())
    }

    /// Handle terminal key when shell is not running
    fn handle_terminal_key_idle(&mut self, key: KeyEvent) -> Result<()> {
        match key.code {
            KeyCode::PageUp => {
                if let Some(terminal) = self.active_terminal_mut() {
                    terminal.scroll_up(10);
                }
            }
            KeyCode::PageDown => {
                if let Some(terminal) = self.active_terminal_mut() {
                    terminal.scroll_down(10);
                }
            }
            KeyCode::Up => {
                if let Some(terminal) = self.active_terminal_mut() {
                    terminal.scroll_up(1);
                }
            }
            KeyCode::Down => {
                if let Some(terminal) = self.active_terminal_mut() {
                    terminal.scroll_down(1);
                }
            }
            // Create new terminal on Enter
            KeyCode::Enter => {
                if let Some(ws_state) = self.state.workspace_state() {
                    let working_dir = ws_state.workspace.root().to_path_buf();
                    if let Err(e) = self.create_terminal(&working_dir) {
                        if let Some(ws_state) = self.state.workspace_state_mut() {
                            ws_state.set_status(format!("Failed to start shell: {}", e));
                        }
                    } else if let Some(ws_state) = self.state.workspace_state_mut() {
                        ws_state.set_status(format!("Terminal {} started", self.terminals.len()));
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_patch_input(&mut self, key: KeyEvent) -> Result<()> {
        match (key.modifiers, key.code) {
            (KeyModifiers::NONE, KeyCode::Esc) => {
                self.patch_input_mode = false;
                self.patch_input.clear();
                if let Some(ws_state) = self.state.workspace_state_mut() {
                    ws_state.clear_status();
                }
            }
            (KeyModifiers::CONTROL, KeyCode::Enter) => {
                self.apply_patch()?;
            }
            (KeyModifiers::NONE, KeyCode::Char(c)) => {
                self.patch_input.push(c);
            }
            (KeyModifiers::SHIFT, KeyCode::Char(c)) => {
                self.patch_input.push(c);
            }
            (KeyModifiers::NONE, KeyCode::Enter) => {
                self.patch_input.push('\n');
            }
            (KeyModifiers::NONE, KeyCode::Backspace) => {
                self.patch_input.pop();
            }
            _ => {}
        }
        Ok(())
    }

    fn apply_patch(&mut self) -> Result<()> {
        use feather_core::patch::{apply_patch, Patch};

        self.patch_input_mode = false;
        let patch_str = std::mem::take(&mut self.patch_input);

        let ws_state = match self.state.workspace_state_mut() {
            Some(s) => s,
            None => return Ok(()),
        };

        // Try to parse as unified diff first, then JSON
        let patch = if patch_str.contains("@@") || patch_str.starts_with("---") {
            Patch::parse_unified_diff(&patch_str)
        } else {
            Patch::parse_json_edit(&patch_str)
        };

        match patch {
            Ok(patch) => {
                let target = patch.target_file().clone();
                if let Err(e) = ws_state.workspace.open_file(&target) {
                    ws_state.set_status(format!("Failed to open file: {}", e));
                    return Ok(());
                }

                if let Some(doc) = ws_state.workspace.current_document_mut() {
                    match apply_patch(doc, &patch) {
                        Ok(preview) => {
                            ws_state.set_status(format!(
                                "Patch applied: +{} -{} lines",
                                preview.lines_added, preview.lines_removed
                            ));
                        }
                        Err(e) => {
                            ws_state.set_status(format!("Patch failed: {}", e));
                        }
                    }
                }
            }
            Err(e) => {
                ws_state.set_status(format!("Parse error: {}", e));
            }
        }

        Ok(())
    }

    fn handle_editor_click(&mut self, mouse_col: u16, mouse_row: u16) {
        let ws_state = match self.state.workspace_state_mut() {
            Some(s) => s,
            None => return,
        };

        // Focus editor on click
        ws_state.focus = PanelFocus::Editor;

        let doc = match ws_state.workspace.current_document_mut() {
            Some(d) => d,
            None => return,
        };

        // Calculate inner area (minus border)
        let inner_x = self.editor_area.x + 1;
        let inner_y = self.editor_area.y + 1;

        if mouse_col < inner_x || mouse_row < inner_y {
            return;
        }

        let rel_col = (mouse_col - inner_x) as usize;
        let rel_row = (mouse_row - inner_y) as usize;

        // Calculate line number width
        let total_lines = doc.line_count();
        let line_num_width = total_lines.to_string().len().max(3) + 1; // +1 for space

        // Subtract line number width
        if rel_col < line_num_width {
            return;
        }
        let text_col = rel_col - line_num_width;

        // Calculate actual line from scroll offset
        let line = self.editor_scroll_offset + rel_row;

        // Set cursor position
        doc.set_cursor(line, text_col);
    }

    fn handle_goto_input(&mut self, key: KeyEvent) -> Result<()> {
        match (key.modifiers, key.code) {
            (KeyModifiers::NONE, KeyCode::Esc) => {
                self.goto_mode = false;
                self.goto_input.clear();
                self.goto_completions.clear();
                if let Some(ws_state) = self.state.workspace_state_mut() {
                    ws_state.clear_status();
                }
            }
            (KeyModifiers::NONE, KeyCode::Enter) => {
                self.goto_mode = false;
                let path = PathBuf::from(&self.goto_input);
                if let Some(ws_state) = self.state.workspace_state_mut() {
                    if path.is_dir() {
                        match ws_state.workspace.change_root(path) {
                            Ok(()) => {
                                ws_state.set_status(format!("Changed to: {}", self.goto_input));
                            }
                            Err(e) => {
                                ws_state.set_status(format!("Error: {}", e));
                            }
                        }
                    } else {
                        ws_state.set_status("Not a valid directory");
                    }
                }
                self.goto_input.clear();
                self.goto_completions.clear();
            }
            (KeyModifiers::NONE, KeyCode::Tab) => {
                // Tab completion
                if self.goto_completions.is_empty() {
                    self.goto_completions = Workspace::complete_path(&self.goto_input);
                    self.goto_completion_idx = 0;
                } else {
                    // Cycle through completions
                    self.goto_completion_idx = (self.goto_completion_idx + 1) % self.goto_completions.len().max(1);
                }

                if let Some(completion) = self.goto_completions.get(self.goto_completion_idx) {
                    self.goto_input = completion.clone();
                    if let Some(ws_state) = self.state.workspace_state_mut() {
                        let count = self.goto_completions.len();
                        let idx = self.goto_completion_idx + 1;
                        ws_state.set_status(format!("({}/{}) Tab: next, Enter: go", idx, count));
                    }
                }
            }
            (KeyModifiers::NONE, KeyCode::Char(c)) => {
                self.goto_input.push(c);
                self.goto_completions.clear(); // Reset completions on input change
            }
            (KeyModifiers::SHIFT, KeyCode::Char(c)) => {
                self.goto_input.push(c);
                self.goto_completions.clear();
            }
            (KeyModifiers::NONE, KeyCode::Backspace) => {
                self.goto_input.pop();
                self.goto_completions.clear();
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_create_input(&mut self, key: KeyEvent) -> Result<()> {
        match (key.modifiers, key.code) {
            (KeyModifiers::NONE, KeyCode::Esc) => {
                self.create_mode = None;
                self.create_input.clear();
                if let Some(ws_state) = self.state.workspace_state_mut() {
                    ws_state.clear_status();
                }
            }
            (KeyModifiers::NONE, KeyCode::Enter) => {
                let mode = self.create_mode.take();
                let name = std::mem::take(&mut self.create_input);

                if name.is_empty() {
                    if let Some(ws_state) = self.state.workspace_state_mut() {
                        ws_state.set_status("Name cannot be empty");
                    }
                    return Ok(());
                }

                // Get parent dir from cache before mutable borrow
                let selected = self.state.workspace_state()
                    .map(|ws| ws.workspace.explorer_selected())
                    .unwrap_or(0);
                let root_dir = self.state.workspace_state()
                    .map(|ws| ws.workspace.root().to_path_buf());

                let parent_dir = if let Some(entry) = self.explorer_cache.get(selected) {
                    if entry.is_dir {
                        entry.path.clone()
                    } else {
                        entry.path.parent().map(|p| p.to_path_buf())
                            .or(root_dir.clone())
                            .unwrap_or_default()
                    }
                } else {
                    root_dir.clone().unwrap_or_default()
                };

                if let Some(ws_state) = self.state.workspace_state_mut() {

                    let new_path = parent_dir.join(&name);

                    match mode {
                        Some(CreateMode::File) => {
                            match std::fs::File::create(&new_path) {
                                Ok(_) => {
                                    ws_state.set_status(format!("Created: {}", name));
                                    // Refresh and expand parent folder
                                    ws_state.workspace.expand_folder(&parent_dir);
                                    let _ = ws_state.workspace.scan_files();
                                }
                                Err(e) => {
                                    ws_state.set_status(format!("Failed: {}", e));
                                }
                            }
                        }
                        Some(CreateMode::Folder) => {
                            match std::fs::create_dir(&new_path) {
                                Ok(_) => {
                                    ws_state.set_status(format!("Created folder: {}", name));
                                    // Refresh and expand parent folder
                                    ws_state.workspace.expand_folder(&parent_dir);
                                    let _ = ws_state.workspace.scan_files();
                                }
                                Err(e) => {
                                    ws_state.set_status(format!("Failed: {}", e));
                                }
                            }
                        }
                        None => {}
                    }
                }
            }
            (KeyModifiers::NONE, KeyCode::Char(c)) => {
                self.create_input.push(c);
            }
            (KeyModifiers::SHIFT, KeyCode::Char(c)) => {
                self.create_input.push(c);
            }
            (KeyModifiers::NONE, KeyCode::Backspace) => {
                self.create_input.pop();
            }
            _ => {}
        }
        Ok(())
    }

    /// Render the UI
    pub fn render(&self, frame: &mut Frame) {
        match &self.state {
            AppState::NoWorkspace => {
                self.render_no_workspace(frame);
            }
            AppState::WorkspaceOpen(ws_state) => {
                self.render_workspace(frame, ws_state);
            }
        }
    }

    fn render_no_workspace(&self, frame: &mut Frame) {
        let area = frame.area();
        let text = vec![
            Line::from(""),
            Line::from(Span::styled(
                "FeatherIDE",
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from("No workspace open"),
            Line::from(""),
            Line::from("Usage: feather <directory>"),
            Line::from(""),
            Line::from(Span::styled(
                "Ctrl+Q to quit",
                Style::default().fg(Color::DarkGray),
            )),
        ];

        let paragraph = Paragraph::new(text)
            .block(Block::default().borders(Borders::ALL))
            .alignment(ratatui::layout::Alignment::Center);

        frame.render_widget(paragraph, area);
    }

    fn render_workspace(&self, frame: &mut Frame, ws_state: &WorkspaceState) {
        let area = frame.area();

        // Main layout: content area + status bar
        let main_chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(3), Constraint::Length(1)])
            .split(area);

        let content_area = main_chunks[0];
        let status_area = main_chunks[1];

        let editor_percent = 100 - self.terminal_height_percent;
        let explorer_percent = self.explorer_width_percent;
        let editor_area_percent = 100 - explorer_percent;

        // Content layout depends on terminal visibility
        if ws_state.terminal_visible {
            let vertical = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Percentage(editor_percent),
                    Constraint::Percentage(self.terminal_height_percent),
                ])
                .split(content_area);

            let horizontal = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([
                    Constraint::Percentage(explorer_percent),
                    Constraint::Percentage(editor_area_percent),
                ])
                .split(vertical[0]);

            self.render_explorer(frame, horizontal[0], ws_state);
            self.render_editor(frame, horizontal[1], ws_state);
            self.render_terminal(frame, vertical[1], ws_state);
        } else {
            let horizontal = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([
                    Constraint::Percentage(explorer_percent),
                    Constraint::Percentage(editor_area_percent),
                ])
                .split(content_area);

            self.render_explorer(frame, horizontal[0], ws_state);
            self.render_editor(frame, horizontal[1], ws_state);
        }

        // Status bar
        self.render_status_bar(frame, status_area, ws_state);
    }

    fn render_explorer(&self, frame: &mut Frame, area: Rect, ws_state: &WorkspaceState) {
        let is_focused = ws_state.focus == PanelFocus::Explorer;
        ExplorerView::render_with_entries(frame, area, &ws_state.workspace, is_focused, &self.explorer_cache);
    }

    fn render_editor(&self, frame: &mut Frame, area: Rect, ws_state: &WorkspaceState) {
        let is_focused = ws_state.focus == PanelFocus::Editor;
        EditorView::render(frame, area, ws_state.workspace.current_document(), is_focused);
    }

    fn render_terminal(&self, frame: &mut Frame, area: Rect, ws_state: &WorkspaceState) {
        let is_focused = ws_state.focus == PanelFocus::Terminal;

        if let Some(terminal) = self.active_terminal() {
            // Show terminal number if multiple terminals
            let terminal_info = if self.terminals.len() > 1 {
                Some((self.active_terminal + 1, self.terminals.len()))
            } else {
                None
            };
            TerminalView::render_with_info(
                frame,
                area,
                terminal,
                is_focused,
                self.terminal_debug,
                terminal_info,
            );
        } else {
            // No terminal - show placeholder
            let border_style = if is_focused {
                Style::default().fg(Color::Cyan)
            } else {
                Style::default().fg(Color::DarkGray)
            };
            let block = Block::default()
                .title(" Terminal [Press Enter to start] ")
                .borders(Borders::ALL)
                .border_style(border_style);
            frame.render_widget(block, area);
        }
    }

    fn render_status_bar(&self, frame: &mut Frame, area: Rect, ws_state: &WorkspaceState) {
        // Special rendering for goto mode
        if self.goto_mode {
            let spans = vec![
                Span::styled(" Go to: ", Style::default().fg(Color::Cyan)),
                Span::styled(&self.goto_input, Style::default().fg(Color::White)),
                Span::styled("_", Style::default().fg(Color::White).bg(Color::White)),
                Span::styled(
                    " | Tab:complete Enter:go Esc:cancel",
                    Style::default().fg(Color::DarkGray),
                ),
            ];
            let paragraph = Paragraph::new(Line::from(spans))
                .style(Style::default().bg(Color::DarkGray).fg(Color::White));
            frame.render_widget(paragraph, area);
            return;
        }

        // Special rendering for create mode
        if let Some(mode) = &self.create_mode {
            let label = match mode {
                CreateMode::File => " New file: ",
                CreateMode::Folder => " New folder: ",
            };
            let spans = vec![
                Span::styled(label, Style::default().fg(Color::Green)),
                Span::styled(&self.create_input, Style::default().fg(Color::White)),
                Span::styled("_", Style::default().fg(Color::White).bg(Color::White)),
                Span::styled(
                    " | Enter:create Esc:cancel",
                    Style::default().fg(Color::DarkGray),
                ),
            ];
            let paragraph = Paragraph::new(Line::from(spans))
                .style(Style::default().bg(Color::DarkGray).fg(Color::White));
            frame.render_widget(paragraph, area);
            return;
        }

        let mut spans = vec![
            Span::styled(" ", Style::default()),
            Span::styled(
                match ws_state.focus {
                    PanelFocus::Explorer => "[Explorer]",
                    PanelFocus::Editor => "[Editor]",
                    PanelFocus::Terminal => "[Terminal]",
                },
                Style::default().fg(Color::Cyan),
            ),
        ];

        // Show dirty indicator
        if let Some(doc) = ws_state.workspace.current_document() {
            if doc.is_dirty() {
                spans.push(Span::styled(" [+]", Style::default().fg(Color::Yellow)));
            }
        }

        // Show status message
        if let Some(msg) = &ws_state.status_message {
            spans.push(Span::styled(
                format!(" | {}", msg),
                Style::default().fg(Color::White),
            ));
        }

        // Show help based on focus
        let help = if ws_state.focus == PanelFocus::Explorer {
            " | g:goto f:file F:folder r:refresh Ctrl+T:terminal"
        } else {
            " | Ctrl+S:save Ctrl+T:terminal Ctrl+Q:quit"
        };
        spans.push(Span::styled(help, Style::default().fg(Color::DarkGray)));

        let paragraph = Paragraph::new(Line::from(spans))
            .style(Style::default().bg(Color::DarkGray).fg(Color::White));

        frame.render_widget(paragraph, area);
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}
