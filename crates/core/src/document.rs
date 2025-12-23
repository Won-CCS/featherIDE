//! Document management
//!
//! Handles file content with ropey for efficient large file handling.

use anyhow::{Context, Result};
use ropey::Rope;
use std::path::PathBuf;

/// Unique identifier for a document
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DocumentId(u64);

impl DocumentId {
    /// Create a new document ID
    pub fn new(id: u64) -> Self {
        Self(id)
    }

    /// Get the inner ID value
    pub fn inner(&self) -> u64 {
        self.0
    }
}

/// A document represents an open file
#[derive(Debug)]
pub struct Document {
    /// Unique identifier
    pub id: DocumentId,
    /// File path
    pub path: PathBuf,
    /// Text content using Rope for efficient editing
    text: Rope,
    /// Whether the document has unsaved changes
    dirty: bool,
    /// Revision number for AI patch base verification
    rev: u64,
    /// Cursor position (line, column)
    cursor: (usize, usize),
    /// Scroll offset (line)
    scroll_offset: usize,
    /// Selection anchor (line, column) - None if no selection
    selection_anchor: Option<(usize, usize)>,
}

impl Document {
    /// Create a new document from file path
    pub fn open(id: DocumentId, path: PathBuf) -> Result<Self> {
        let content = std::fs::read_to_string(&path)
            .with_context(|| format!("Failed to read file: {}", path.display()))?;

        Ok(Self {
            id,
            path,
            text: Rope::from_str(&content),
            dirty: false,
            rev: 0,
            cursor: (0, 0),
            scroll_offset: 0,
            selection_anchor: None,
        })
    }

    /// Create a new empty document
    pub fn new_empty(id: DocumentId, path: PathBuf) -> Self {
        Self {
            id,
            path,
            text: Rope::new(),
            dirty: true,
            rev: 0,
            cursor: (0, 0),
            scroll_offset: 0,
            selection_anchor: None,
        }
    }

    /// Get the text content as a string
    pub fn text(&self) -> String {
        self.text.to_string()
    }

    /// Get the rope directly for efficient access
    pub fn rope(&self) -> &Rope {
        &self.text
    }

    /// Get line count
    pub fn line_count(&self) -> usize {
        self.text.len_lines()
    }

    /// Get a specific line
    pub fn line(&self, idx: usize) -> Option<String> {
        if idx < self.text.len_lines() {
            Some(self.text.line(idx).to_string())
        } else {
            None
        }
    }

    /// Check if document has unsaved changes
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Get current revision
    pub fn revision(&self) -> u64 {
        self.rev
    }

    /// Get cursor position (line, column)
    pub fn cursor(&self) -> (usize, usize) {
        self.cursor
    }

    /// Set cursor position
    pub fn set_cursor(&mut self, line: usize, col: usize) {
        let line = line.min(self.line_count().saturating_sub(1));
        let line_len = self.line(line).map(|l| l.trim_end().len()).unwrap_or(0);
        let col = col.min(line_len);
        self.cursor = (line, col);
    }

    /// Get scroll offset
    pub fn scroll_offset(&self) -> usize {
        self.scroll_offset
    }

    /// Set scroll offset
    pub fn set_scroll_offset(&mut self, offset: usize) {
        self.scroll_offset = offset.min(self.line_count().saturating_sub(1));
    }

    /// Scroll up by given lines
    pub fn scroll_up(&mut self, lines: usize) {
        self.scroll_offset = self.scroll_offset.saturating_sub(lines);
    }

    /// Scroll down by given lines
    pub fn scroll_down(&mut self, lines: usize) {
        let max = self.line_count().saturating_sub(1);
        self.scroll_offset = (self.scroll_offset + lines).min(max);
    }

    /// Get selection anchor
    pub fn selection_anchor(&self) -> Option<(usize, usize)> {
        self.selection_anchor
    }

    /// Start selection at current cursor position
    pub fn start_selection(&mut self) {
        self.selection_anchor = Some(self.cursor);
    }

    /// Clear selection
    pub fn clear_selection(&mut self) {
        self.selection_anchor = None;
    }

    /// Get selection range as (start, end) positions, both inclusive
    /// Returns None if no selection
    pub fn selection_range(&self) -> Option<((usize, usize), (usize, usize))> {
        self.selection_anchor.map(|anchor| {
            if anchor.0 < self.cursor.0 || (anchor.0 == self.cursor.0 && anchor.1 <= self.cursor.1) {
                (anchor, self.cursor)
            } else {
                (self.cursor, anchor)
            }
        })
    }

    /// Check if position is within selection
    pub fn is_selected(&self, line: usize, col: usize) -> bool {
        if let Some((start, end)) = self.selection_range() {
            if line < start.0 || line > end.0 {
                return false;
            }
            if line == start.0 && line == end.0 {
                return col >= start.1 && col < end.1;
            }
            if line == start.0 {
                return col >= start.1;
            }
            if line == end.0 {
                return col < end.1;
            }
            true
        } else {
            false
        }
    }

    /// Select all text
    pub fn select_all(&mut self) {
        self.selection_anchor = Some((0, 0));
        let last_line = self.line_count().saturating_sub(1);
        let last_col = self.line(last_line).map(|l| l.trim_end_matches('\n').len()).unwrap_or(0);
        self.cursor = (last_line, last_col);
    }

    /// Get selected text
    pub fn selected_text(&self) -> Option<String> {
        self.selection_range().map(|(start, end)| {
            let start_idx = self.pos_to_char_idx(start.0, start.1);
            let end_idx = self.pos_to_char_idx(end.0, end.1);
            self.text.slice(start_idx..end_idx).to_string()
        })
    }

    /// Delete selected text and return it
    pub fn delete_selection(&mut self) -> Option<String> {
        if let Some((start, end)) = self.selection_range() {
            let start_idx = self.pos_to_char_idx(start.0, start.1);
            let end_idx = self.pos_to_char_idx(end.0, end.1);
            let deleted = self.text.slice(start_idx..end_idx).to_string();
            self.text.remove(start_idx..end_idx);
            self.cursor = start;
            self.selection_anchor = None;
            self.dirty = true;
            self.rev += 1;
            Some(deleted)
        } else {
            None
        }
    }

    /// Insert text at cursor (replaces selection if any)
    pub fn insert_text(&mut self, text: &str) {
        // Delete selection first if any
        self.delete_selection();

        let char_idx = self.cursor_to_char_idx();
        self.text.insert(char_idx, text);
        self.dirty = true;
        self.rev += 1;

        // Move cursor to end of inserted text
        for c in text.chars() {
            if c == '\n' {
                self.cursor.0 += 1;
                self.cursor.1 = 0;
            } else {
                self.cursor.1 += 1;
            }
        }
    }

    /// Helper: convert (line, col) to char index
    fn pos_to_char_idx(&self, line: usize, col: usize) -> usize {
        let line_start = self.text.line_to_char(line.min(self.line_count().saturating_sub(1)));
        line_start + col
    }

    /// Move cursor up
    pub fn move_cursor_up(&mut self) {
        if self.cursor.0 > 0 {
            self.cursor.0 -= 1;
            self.clamp_cursor_col();
        }
    }

    /// Move cursor down
    pub fn move_cursor_down(&mut self) {
        if self.cursor.0 < self.line_count().saturating_sub(1) {
            self.cursor.0 += 1;
            self.clamp_cursor_col();
        }
    }

    /// Move cursor left
    pub fn move_cursor_left(&mut self) {
        if self.cursor.1 > 0 {
            self.cursor.1 -= 1;
        } else if self.cursor.0 > 0 {
            self.cursor.0 -= 1;
            self.cursor.1 = self.current_line_len();
        }
    }

    /// Move cursor right
    pub fn move_cursor_right(&mut self) {
        let line_len = self.current_line_len();
        if self.cursor.1 < line_len {
            self.cursor.1 += 1;
        } else if self.cursor.0 < self.line_count().saturating_sub(1) {
            self.cursor.0 += 1;
            self.cursor.1 = 0;
        }
    }

    /// Insert character at cursor
    pub fn insert_char(&mut self, c: char) {
        let char_idx = self.cursor_to_char_idx();
        self.text.insert_char(char_idx, c);
        self.dirty = true;
        self.rev += 1;

        if c == '\n' {
            self.cursor.0 += 1;
            self.cursor.1 = 0;
        } else {
            self.cursor.1 += 1;
        }
    }

    /// Delete character before cursor (backspace)
    pub fn delete_char_before(&mut self) {
        if self.cursor.1 > 0 {
            let char_idx = self.cursor_to_char_idx();
            self.text.remove(char_idx - 1..char_idx);
            self.cursor.1 -= 1;
            self.dirty = true;
            self.rev += 1;
        } else if self.cursor.0 > 0 {
            // Join with previous line
            let char_idx = self.cursor_to_char_idx();
            let prev_line_len = self.line(self.cursor.0 - 1)
                .map(|l| l.trim_end_matches('\n').len())
                .unwrap_or(0);
            self.text.remove(char_idx - 1..char_idx);
            self.cursor.0 -= 1;
            self.cursor.1 = prev_line_len;
            self.dirty = true;
            self.rev += 1;
        }
    }

    /// Delete character at cursor (delete key)
    pub fn delete_char_at(&mut self) {
        let char_idx = self.cursor_to_char_idx();
        if char_idx < self.text.len_chars() {
            self.text.remove(char_idx..char_idx + 1);
            self.dirty = true;
            self.rev += 1;
        }
    }

    /// Save document to file
    pub fn save(&mut self) -> Result<()> {
        std::fs::write(&self.path, self.text.to_string())
            .with_context(|| format!("Failed to save file: {}", self.path.display()))?;
        self.dirty = false;
        Ok(())
    }

    /// Replace entire text content (for patch application)
    pub fn set_text(&mut self, text: &str) {
        self.text = Rope::from_str(text);
        self.dirty = true;
        self.rev += 1;
        self.clamp_cursor();
    }

    /// Get snapshot of current text for rollback
    pub fn snapshot(&self) -> DocumentSnapshot {
        DocumentSnapshot {
            text: self.text.clone(),
            rev: self.rev,
            cursor: self.cursor,
        }
    }

    /// Restore from snapshot
    pub fn restore(&mut self, snapshot: DocumentSnapshot) {
        self.text = snapshot.text;
        self.rev = snapshot.rev;
        self.cursor = snapshot.cursor;
    }

    // Private helpers

    fn cursor_to_char_idx(&self) -> usize {
        let line_start = self.text.line_to_char(self.cursor.0);
        line_start + self.cursor.1
    }

    fn current_line_len(&self) -> usize {
        self.line(self.cursor.0)
            .map(|l| l.trim_end_matches('\n').len())
            .unwrap_or(0)
    }

    fn clamp_cursor_col(&mut self) {
        let line_len = self.current_line_len();
        self.cursor.1 = self.cursor.1.min(line_len);
    }

    fn clamp_cursor(&mut self) {
        let max_line = self.line_count().saturating_sub(1);
        self.cursor.0 = self.cursor.0.min(max_line);
        self.clamp_cursor_col();
    }
}

/// Snapshot of document state for rollback
#[derive(Debug, Clone)]
pub struct DocumentSnapshot {
    text: Rope,
    rev: u64,
    cursor: (usize, usize),
}
