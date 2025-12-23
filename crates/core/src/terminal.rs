//! Terminal session with PTY support
//!
//! Full screen buffer terminal emulation for interactive CLI support.

use anyhow::Result;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use unicode_width::UnicodeWidthChar;

const DEFAULT_COLS: usize = 80;
const DEFAULT_ROWS: usize = 24;
const MAX_SCROLLBACK: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalStatus {
    NotStarted,
    Running,
    Exited(Option<u32>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TerminalSessionId(u64);

impl TerminalSessionId {
    pub fn new(id: u64) -> Self {
        Self(id)
    }
}

/// Messages to send to the PTY thread
enum PtyCommand {
    Write(Vec<u8>),
    Resize(u16, u16),
    Kill,
}

/// Terminal color
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum TermColor {
    #[default]
    Default,
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    BrightBlack,
    BrightRed,
    BrightGreen,
    BrightYellow,
    BrightBlue,
    BrightMagenta,
    BrightCyan,
    BrightWhite,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

/// Cell style attributes
#[derive(Clone, Copy, Debug, Default)]
pub struct CellStyle {
    pub fg: TermColor,
    pub bg: TermColor,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub reverse: bool,
}

/// A single cell in the screen buffer
#[derive(Clone, Debug)]
struct Cell {
    ch: char,
    style: CellStyle,
}

impl Default for Cell {
    fn default() -> Self {
        Self { ch: ' ', style: CellStyle::default() }
    }
}

/// Screen buffer for terminal emulation
struct ScreenBuffer {
    cells: Vec<Vec<Cell>>,
    rows: usize,
    cols: usize,
}

impl ScreenBuffer {
    fn new(rows: usize, cols: usize) -> Self {
        let cells = vec![vec![Cell::default(); cols]; rows];
        Self { cells, rows, cols }
    }

    fn resize(&mut self, rows: usize, cols: usize) -> Vec<Vec<Cell>> {
        let old_rows = self.rows;
        let mut overflow = Vec::new();

        // If shrinking rows, save overflow lines
        if rows < old_rows {
            for _ in 0..(old_rows - rows) {
                if !self.cells.is_empty() {
                    overflow.push(self.cells.remove(0));
                }
            }
        }

        self.rows = rows;
        self.cols = cols;

        // Resize existing rows to new column count
        for row in &mut self.cells {
            row.resize(cols, Cell::default());
        }

        // Add new empty rows if needed
        while self.cells.len() < rows {
            self.cells.push(vec![Cell::default(); cols]);
        }

        overflow
    }

    fn clear(&mut self) {
        for row in &mut self.cells {
            for cell in row {
                cell.ch = ' ';
            }
        }
    }

    fn clear_row(&mut self, row: usize) {
        if row < self.rows {
            for cell in &mut self.cells[row] {
                cell.ch = ' ';
            }
        }
    }

    fn clear_from_cursor(&mut self, row: usize, col: usize) {
        if row < self.rows {
            for c in col..self.cols {
                if c < self.cells[row].len() {
                    self.cells[row][c].ch = ' ';
                }
            }
        }
    }

    fn clear_to_cursor(&mut self, row: usize, col: usize) {
        if row < self.rows {
            for c in 0..=col.min(self.cols - 1) {
                self.cells[row][c].ch = ' ';
            }
        }
    }

    fn clear_below(&mut self, row: usize) {
        for r in row..self.rows {
            self.clear_row(r);
        }
    }

    fn clear_above(&mut self, row: usize) {
        for r in 0..=row.min(self.rows - 1) {
            self.clear_row(r);
        }
    }

    fn set_char(&mut self, row: usize, col: usize, ch: char) {
        if row < self.rows && col < self.cols {
            self.cells[row][col].ch = ch;
        }
    }

    fn set_cell(&mut self, row: usize, col: usize, ch: char, style: CellStyle) {
        if row < self.rows && col < self.cols {
            self.cells[row][col].ch = ch;
            self.cells[row][col].style = style;
        }
    }

    fn get_cell(&self, row: usize, col: usize) -> Option<&Cell> {
        if row < self.rows && col < self.cols {
            Some(&self.cells[row][col])
        } else {
            None
        }
    }

    fn get_line(&self, row: usize) -> String {
        if row < self.rows {
            self.cells[row].iter().map(|c| c.ch).collect::<String>().trim_end().to_string()
        } else {
            String::new()
        }
    }

    fn scroll_up(&mut self, n: usize) {
        for _ in 0..n {
            self.cells.remove(0);
            self.cells.push(vec![Cell::default(); self.cols]);
        }
    }
}

pub struct TerminalSession {
    pub id: TerminalSessionId,
    pub status: TerminalStatus,

    // Screen state
    screen: ScreenBuffer,
    alt_screen: Option<ScreenBuffer>,
    cursor_row: usize,
    cursor_col: usize,
    saved_cursor: Option<(usize, usize)>,

    // Current style for new characters
    current_style: CellStyle,

    // Scrollback buffer (with style information)
    scrollback: VecDeque<Vec<(char, CellStyle)>>,
    scroll_offset: usize,

    // Parser state
    parse_state: ParseState,
    esc_buffer: String,

    // UTF-8 decoder state
    utf8_buffer: Vec<u8>,

    // PTY communication
    cmd_tx: Option<Sender<PtyCommand>>,
    output_rx: Option<Receiver<Vec<u8>>>,
    exit_rx: Option<Receiver<Option<u32>>>,
}

#[derive(Debug, Clone, PartialEq)]
enum ParseState {
    Normal,
    Escape,
    Csi,
    Osc,
}

impl TerminalSession {
    pub fn new(id: TerminalSessionId) -> Self {
        Self {
            id,
            status: TerminalStatus::NotStarted,
            screen: ScreenBuffer::new(DEFAULT_ROWS, DEFAULT_COLS),
            alt_screen: None,
            cursor_row: 0,
            cursor_col: 0,
            saved_cursor: None,
            current_style: CellStyle::default(),
            scrollback: VecDeque::with_capacity(MAX_SCROLLBACK),
            scroll_offset: 0,
            parse_state: ParseState::Normal,
            esc_buffer: String::new(),
            utf8_buffer: Vec::with_capacity(4),
            cmd_tx: None,
            output_rx: None,
            exit_rx: None,
        }
    }

    pub fn start(&mut self, working_dir: &Path, cols: u16, rows: u16) -> Result<()> {
        let cols = cols.max(20) as usize;
        let rows = rows.max(5) as usize;
        let working_dir = working_dir.to_path_buf();

        self.screen.resize(rows, cols);
        self.cursor_row = 0;
        self.cursor_col = 0;

        // Create channels
        let (cmd_tx, cmd_rx) = mpsc::channel::<PtyCommand>();
        let (output_tx, output_rx) = mpsc::channel::<Vec<u8>>();
        let (exit_tx, exit_rx) = mpsc::channel::<Option<u32>>();

        // Spawn PTY in a separate thread
        let pty_cols = cols as u16;
        let pty_rows = rows as u16;
        thread::spawn(move || {
            if let Err(e) = run_pty_thread(working_dir, pty_cols, pty_rows, cmd_rx, output_tx, exit_tx) {
                eprintln!("PTY thread error: {}", e);
            }
        });

        self.cmd_tx = Some(cmd_tx);
        self.output_rx = Some(output_rx);
        self.exit_rx = Some(exit_rx);
        self.status = TerminalStatus::Running;

        Ok(())
    }

    pub fn send_key(&mut self, key: &[u8]) -> Result<()> {
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(PtyCommand::Write(key.to_vec()));
        }
        Ok(())
    }

    pub fn poll_output(&mut self) {
        // Collect output data first
        let mut data_chunks: Vec<Vec<u8>> = Vec::new();
        let mut output_disconnected = false;

        if let Some(ref rx) = self.output_rx {
            loop {
                match rx.try_recv() {
                    Ok(data) => data_chunks.push(data),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        output_disconnected = true;
                        break;
                    }
                }
            }
        }

        // Process collected data
        for data in data_chunks {
            self.process_output(&data);
        }

        if output_disconnected {
            self.output_rx = None;
        }

        // Check for exit status
        let mut exit_code = None;
        if let Some(ref rx) = self.exit_rx {
            if let Ok(code) = rx.try_recv() {
                exit_code = Some(code);
            }
        }

        if let Some(code) = exit_code {
            self.status = TerminalStatus::Exited(code);
            self.exit_rx = None;
            self.cmd_tx = None;
        }
    }

    fn process_output(&mut self, data: &[u8]) {
        for &byte in data {
            self.process_byte(byte);
        }
    }

    fn process_byte(&mut self, byte: u8) {
        match self.parse_state {
            ParseState::Normal => self.process_normal(byte),
            ParseState::Escape => self.process_escape(byte),
            ParseState::Csi => self.process_csi(byte),
            ParseState::Osc => self.process_osc(byte),
        }
    }

    fn process_normal(&mut self, byte: u8) {
        // Check if we're in the middle of a UTF-8 sequence
        if !self.utf8_buffer.is_empty() {
            if (byte & 0xC0) == 0x80 {
                // Continuation byte
                self.utf8_buffer.push(byte);
                // Check if we have a complete sequence
                if let Ok(s) = std::str::from_utf8(&self.utf8_buffer) {
                    if let Some(ch) = s.chars().next() {
                        self.put_char(ch);
                        self.utf8_buffer.clear();
                    }
                } else if self.utf8_buffer.len() >= 4 {
                    // Invalid sequence, discard
                    self.utf8_buffer.clear();
                }
                return;
            } else {
                // Not a continuation byte, discard incomplete sequence
                self.utf8_buffer.clear();
            }
        }

        match byte {
            0x1b => {
                self.parse_state = ParseState::Escape;
                self.esc_buffer.clear();
            }
            0x07 => {} // Bell - ignore
            0x08 => {
                // Backspace
                if self.cursor_col > 0 {
                    self.cursor_col -= 1;
                }
            }
            0x09 => {
                // Tab - move to next tab stop (every 8 columns)
                self.cursor_col = ((self.cursor_col / 8) + 1) * 8;
                if self.cursor_col >= self.screen.cols {
                    self.cursor_col = self.screen.cols - 1;
                }
            }
            0x0a => {
                // Line feed
                self.line_feed();
            }
            0x0d => {
                // Carriage return
                self.cursor_col = 0;
            }
            0x00..=0x1f => {} // Other control chars - ignore
            0x20..=0x7f => {
                // ASCII printable character
                self.put_char(byte as char);
            }
            0xC0..=0xDF => {
                // Start of 2-byte UTF-8 sequence
                self.utf8_buffer.push(byte);
            }
            0xE0..=0xEF => {
                // Start of 3-byte UTF-8 sequence
                self.utf8_buffer.push(byte);
            }
            0xF0..=0xF7 => {
                // Start of 4-byte UTF-8 sequence
                self.utf8_buffer.push(byte);
            }
            _ => {
                // Invalid UTF-8 lead byte, ignore
            }
        }
    }

    fn process_escape(&mut self, byte: u8) {
        match byte {
            b'[' => {
                self.parse_state = ParseState::Csi;
                self.esc_buffer.clear();
            }
            b']' => {
                self.parse_state = ParseState::Osc;
                self.esc_buffer.clear();
            }
            b'7' => {
                // Save cursor
                self.saved_cursor = Some((self.cursor_row, self.cursor_col));
                self.parse_state = ParseState::Normal;
            }
            b'8' => {
                // Restore cursor
                if let Some((row, col)) = self.saved_cursor {
                    self.cursor_row = row;
                    self.cursor_col = col;
                }
                self.parse_state = ParseState::Normal;
            }
            b'M' => {
                // Reverse index (scroll down)
                if self.cursor_row == 0 {
                    // Insert line at top
                    self.screen.cells.pop();
                    self.screen.cells.insert(0, vec![Cell::default(); self.screen.cols]);
                } else {
                    self.cursor_row -= 1;
                }
                self.parse_state = ParseState::Normal;
            }
            b'c' => {
                // Reset terminal
                self.screen.clear();
                self.cursor_row = 0;
                self.cursor_col = 0;
                self.parse_state = ParseState::Normal;
            }
            _ => {
                // Unknown escape sequence
                self.parse_state = ParseState::Normal;
            }
        }
    }

    fn process_csi(&mut self, byte: u8) {
        if byte >= 0x40 && byte <= 0x7e {
            // Final byte - execute command
            let cmd = byte as char;
            let params = std::mem::take(&mut self.esc_buffer);
            self.execute_csi(cmd, &params);
            self.parse_state = ParseState::Normal;
        } else {
            // Parameter or intermediate byte
            self.esc_buffer.push(byte as char);
        }
    }

    fn process_osc(&mut self, byte: u8) {
        if byte == 0x07 || (byte == 0x5c && self.esc_buffer.ends_with('\x1b')) {
            // BEL or ST terminates OSC
            self.parse_state = ParseState::Normal;
            self.esc_buffer.clear();
        } else {
            self.esc_buffer.push(byte as char);
        }
    }

    fn execute_csi(&mut self, cmd: char, params: &str) {
        let parts: Vec<&str> = params.split(';').collect();

        // Handle private sequences
        if params.starts_with('?') {
            self.execute_private_csi(cmd, &params[1..]);
            return;
        }

        match cmd {
            'A' => {
                // Cursor up
                let n = parts.first().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                self.cursor_row = self.cursor_row.saturating_sub(n);
            }
            'B' => {
                // Cursor down
                let n = parts.first().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                self.cursor_row = (self.cursor_row + n).min(self.screen.rows - 1);
            }
            'C' => {
                // Cursor forward
                let n = parts.first().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                self.cursor_col = (self.cursor_col + n).min(self.screen.cols - 1);
            }
            'D' => {
                // Cursor back
                let n = parts.first().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                self.cursor_col = self.cursor_col.saturating_sub(n);
            }
            'E' => {
                // Cursor next line
                let n = parts.first().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                self.cursor_row = (self.cursor_row + n).min(self.screen.rows - 1);
                self.cursor_col = 0;
            }
            'F' => {
                // Cursor previous line
                let n = parts.first().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                self.cursor_row = self.cursor_row.saturating_sub(n);
                self.cursor_col = 0;
            }
            'G' => {
                // Cursor horizontal absolute
                let col = parts.first().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                self.cursor_col = (col - 1).min(self.screen.cols - 1);
            }
            'H' | 'f' => {
                // Cursor position
                let row = parts.first().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                let col = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                self.cursor_row = (row - 1).min(self.screen.rows - 1);
                self.cursor_col = (col - 1).min(self.screen.cols - 1);
            }
            'J' => {
                // Erase in display
                let mode = parts.first().and_then(|s| s.parse().ok()).unwrap_or(0);
                match mode {
                    0 => {
                        // Clear from cursor to end
                        self.screen.clear_from_cursor(self.cursor_row, self.cursor_col);
                        self.screen.clear_below(self.cursor_row + 1);
                    }
                    1 => {
                        // Clear from start to cursor
                        self.screen.clear_above(self.cursor_row.saturating_sub(1));
                        self.screen.clear_to_cursor(self.cursor_row, self.cursor_col);
                    }
                    2 | 3 => {
                        // Clear entire screen
                        self.screen.clear();
                    }
                    _ => {}
                }
            }
            'K' => {
                // Erase in line
                let mode = parts.first().and_then(|s| s.parse().ok()).unwrap_or(0);
                match mode {
                    0 => self.screen.clear_from_cursor(self.cursor_row, self.cursor_col),
                    1 => self.screen.clear_to_cursor(self.cursor_row, self.cursor_col),
                    2 => self.screen.clear_row(self.cursor_row),
                    _ => {}
                }
            }
            'L' => {
                // Insert lines
                let n = parts.first().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                for _ in 0..n {
                    if self.cursor_row < self.screen.rows {
                        self.screen.cells.pop();
                        self.screen.cells.insert(self.cursor_row, vec![Cell::default(); self.screen.cols]);
                    }
                }
            }
            'M' => {
                // Delete lines
                let n = parts.first().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                for _ in 0..n {
                    if self.cursor_row < self.screen.rows {
                        self.screen.cells.remove(self.cursor_row);
                        self.screen.cells.push(vec![Cell::default(); self.screen.cols]);
                    }
                }
            }
            'P' => {
                // Delete characters
                let n = parts.first().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                if self.cursor_row < self.screen.rows {
                    for _ in 0..n {
                        if self.cursor_col < self.screen.cells[self.cursor_row].len() {
                            self.screen.cells[self.cursor_row].remove(self.cursor_col);
                            self.screen.cells[self.cursor_row].push(Cell::default());
                        }
                    }
                }
            }
            '@' => {
                // Insert characters
                let n = parts.first().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                if self.cursor_row < self.screen.rows {
                    for _ in 0..n {
                        if self.cursor_col < self.screen.cols {
                            self.screen.cells[self.cursor_row].insert(self.cursor_col, Cell::default());
                            self.screen.cells[self.cursor_row].truncate(self.screen.cols);
                        }
                    }
                }
            }
            'S' => {
                // Scroll up
                let n = parts.first().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                self.screen.scroll_up(n);
            }
            'T' => {
                // Scroll down
                let n = parts.first().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                for _ in 0..n {
                    self.screen.cells.pop();
                    self.screen.cells.insert(0, vec![Cell::default(); self.screen.cols]);
                }
            }
            'd' => {
                // Vertical position absolute
                let row = parts.first().and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
                self.cursor_row = (row - 1).min(self.screen.rows - 1);
            }
            'm' => {
                // SGR - Select Graphic Rendition (colors, styles)
                self.parse_sgr(params);
            }
            'n' => {
                // Device status report
                if params == "6" {
                    // Report cursor position
                    if let Some(ref tx) = self.cmd_tx {
                        let response = format!("\x1b[{};{}R", self.cursor_row + 1, self.cursor_col + 1);
                        let _ = tx.send(PtyCommand::Write(response.into_bytes()));
                    }
                }
            }
            'r' => {
                // Set scrolling region (ignored for now)
            }
            's' => {
                // Save cursor position
                self.saved_cursor = Some((self.cursor_row, self.cursor_col));
            }
            'u' => {
                // Restore cursor position
                if let Some((row, col)) = self.saved_cursor {
                    self.cursor_row = row;
                    self.cursor_col = col;
                }
            }
            _ => {
                // Unknown command - ignore
            }
        }
    }

    fn execute_private_csi(&mut self, cmd: char, params: &str) {
        let nums: Vec<usize> = params.split(';')
            .filter_map(|s| s.parse().ok())
            .collect();

        for num in nums.iter().copied().chain(if nums.is_empty() { Some(0) } else { None }) {
            match (num, cmd) {
                (1049, 'h') => {
                    // Enable alternate screen buffer
                    let alt = ScreenBuffer::new(self.screen.rows, self.screen.cols);
                    self.alt_screen = Some(std::mem::replace(&mut self.screen, alt));
                    self.cursor_row = 0;
                    self.cursor_col = 0;
                }
                (1049, 'l') => {
                    // Disable alternate screen buffer
                    if let Some(main) = self.alt_screen.take() {
                        self.screen = main;
                    }
                }
                (47, 'h') | (1047, 'h') => {
                    // Alternate screen (without clearing)
                    if self.alt_screen.is_none() {
                        let alt = ScreenBuffer::new(self.screen.rows, self.screen.cols);
                        self.alt_screen = Some(std::mem::replace(&mut self.screen, alt));
                    }
                }
                (47, 'l') | (1047, 'l') => {
                    // Main screen
                    if let Some(main) = self.alt_screen.take() {
                        self.screen = main;
                    }
                }
                (25, 'h') | (25, 'l') => {
                    // Show/hide cursor - ignored for rendering
                }
                (7, 'h') | (7, 'l') => {
                    // Auto-wrap mode - we always wrap
                }
                _ => {}
            }
        }
    }

    fn parse_sgr(&mut self, params: &str) {
        if params.is_empty() {
            self.current_style = CellStyle::default();
            return;
        }

        let mut nums: Vec<u8> = params.split(';')
            .filter_map(|s| s.parse().ok())
            .collect();

        if nums.is_empty() {
            nums.push(0);
        }

        let mut i = 0;
        while i < nums.len() {
            match nums[i] {
                0 => self.current_style = CellStyle::default(),
                1 => self.current_style.bold = true,
                2 => self.current_style.dim = true,
                3 => self.current_style.italic = true,
                4 => self.current_style.underline = true,
                7 => self.current_style.reverse = true,
                22 => {
                    self.current_style.bold = false;
                    self.current_style.dim = false;
                }
                23 => self.current_style.italic = false,
                24 => self.current_style.underline = false,
                27 => self.current_style.reverse = false,
                // Foreground colors
                30 => self.current_style.fg = TermColor::Black,
                31 => self.current_style.fg = TermColor::Red,
                32 => self.current_style.fg = TermColor::Green,
                33 => self.current_style.fg = TermColor::Yellow,
                34 => self.current_style.fg = TermColor::Blue,
                35 => self.current_style.fg = TermColor::Magenta,
                36 => self.current_style.fg = TermColor::Cyan,
                37 => self.current_style.fg = TermColor::White,
                38 => {
                    // Extended foreground color
                    if i + 2 < nums.len() && nums[i + 1] == 5 {
                        self.current_style.fg = TermColor::Indexed(nums[i + 2]);
                        i += 2;
                    } else if i + 4 < nums.len() && nums[i + 1] == 2 {
                        self.current_style.fg = TermColor::Rgb(nums[i + 2], nums[i + 3], nums[i + 4]);
                        i += 4;
                    }
                }
                39 => self.current_style.fg = TermColor::Default,
                // Background colors
                40 => self.current_style.bg = TermColor::Black,
                41 => self.current_style.bg = TermColor::Red,
                42 => self.current_style.bg = TermColor::Green,
                43 => self.current_style.bg = TermColor::Yellow,
                44 => self.current_style.bg = TermColor::Blue,
                45 => self.current_style.bg = TermColor::Magenta,
                46 => self.current_style.bg = TermColor::Cyan,
                47 => self.current_style.bg = TermColor::White,
                48 => {
                    // Extended background color
                    if i + 2 < nums.len() && nums[i + 1] == 5 {
                        self.current_style.bg = TermColor::Indexed(nums[i + 2]);
                        i += 2;
                    } else if i + 4 < nums.len() && nums[i + 1] == 2 {
                        self.current_style.bg = TermColor::Rgb(nums[i + 2], nums[i + 3], nums[i + 4]);
                        i += 4;
                    }
                }
                49 => self.current_style.bg = TermColor::Default,
                // Bright foreground colors
                90 => self.current_style.fg = TermColor::BrightBlack,
                91 => self.current_style.fg = TermColor::BrightRed,
                92 => self.current_style.fg = TermColor::BrightGreen,
                93 => self.current_style.fg = TermColor::BrightYellow,
                94 => self.current_style.fg = TermColor::BrightBlue,
                95 => self.current_style.fg = TermColor::BrightMagenta,
                96 => self.current_style.fg = TermColor::BrightCyan,
                97 => self.current_style.fg = TermColor::BrightWhite,
                // Bright background colors
                100 => self.current_style.bg = TermColor::BrightBlack,
                101 => self.current_style.bg = TermColor::BrightRed,
                102 => self.current_style.bg = TermColor::BrightGreen,
                103 => self.current_style.bg = TermColor::BrightYellow,
                104 => self.current_style.bg = TermColor::BrightBlue,
                105 => self.current_style.bg = TermColor::BrightMagenta,
                106 => self.current_style.bg = TermColor::BrightCyan,
                107 => self.current_style.bg = TermColor::BrightWhite,
                _ => {}
            }
            i += 1;
        }
    }

    fn put_char(&mut self, ch: char) {
        let char_width = ch.width().unwrap_or(1);

        // Check if we need to wrap
        if self.cursor_col + char_width > self.screen.cols {
            // Wrap to next line
            self.cursor_col = 0;
            self.line_feed();
        }

        self.screen.set_cell(self.cursor_row, self.cursor_col, ch, self.current_style);

        // For wide characters, fill the next cell with a zero-width placeholder
        // This placeholder will be skipped during rendering
        if char_width == 2 && self.cursor_col + 1 < self.screen.cols {
            self.screen.set_cell(self.cursor_row, self.cursor_col + 1, '\0', self.current_style);
        }

        self.cursor_col += char_width;
    }

    fn line_feed(&mut self) {
        if self.cursor_row >= self.screen.rows - 1 {
            // At bottom - scroll up, save first line to scrollback with styles
            let styled_line: Vec<(char, CellStyle)> = (0..self.screen.cols)
                .filter_map(|col| self.screen.get_cell(0, col).map(|c| (c.ch, c.style)))
                .collect();

            // Only save non-empty lines
            if styled_line.iter().any(|(ch, _)| *ch != ' ') {
                self.scrollback.push_back(styled_line);
                while self.scrollback.len() > MAX_SCROLLBACK {
                    self.scrollback.pop_front();
                }
            }
            self.screen.scroll_up(1);
        } else {
            self.cursor_row += 1;
        }
    }

    // Public interface for rendering

    pub fn get_visible_lines(&self) -> Vec<String> {
        let mut lines = Vec::with_capacity(self.screen.rows);
        for row in 0..self.screen.rows {
            lines.push(self.screen.get_line(row));
        }
        lines
    }

    /// Get styled cells for each visible line
    pub fn get_styled_cells(&self) -> Vec<Vec<(char, CellStyle)>> {
        let mut lines = Vec::with_capacity(self.screen.rows);
        for row in 0..self.screen.rows {
            let mut line = Vec::with_capacity(self.screen.cols);
            for col in 0..self.screen.cols {
                if let Some(cell) = self.screen.get_cell(row, col) {
                    line.push((cell.ch, cell.style));
                }
            }
            lines.push(line);
        }
        lines
    }

    pub fn cursor_position(&self) -> (usize, usize) {
        (self.cursor_row, self.cursor_col)
    }

    pub fn screen_size(&self) -> (usize, usize) {
        (self.screen.rows, self.screen.cols)
    }

    pub fn scroll_offset(&self) -> usize {
        self.scroll_offset
    }

    pub fn scroll_up(&mut self, n: usize) {
        let max = self.scrollback.len();
        self.scroll_offset = (self.scroll_offset + n).min(max);
    }

    pub fn scroll_down(&mut self, n: usize) {
        self.scroll_offset = self.scroll_offset.saturating_sub(n);
    }

    pub fn scrollback_lines(&self) -> Vec<&Vec<(char, CellStyle)>> {
        self.scrollback.iter().collect()
    }

    pub fn scrollback_count(&self) -> usize {
        self.scrollback.len()
    }

    pub fn is_running(&self) -> bool {
        self.status == TerminalStatus::Running
    }

    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<()> {
        let cols = cols.max(20) as usize;
        let rows = rows.max(5) as usize;

        // Skip if size hasn't changed
        if cols == self.screen.cols && rows == self.screen.rows {
            return Ok(());
        }

        // Clear scrollback on resize to avoid display issues
        // (scrollback lines may have different widths)
        self.scrollback.clear();

        // Resize screen buffer
        let _ = self.screen.resize(rows, cols);

        if let Some(ref mut alt) = self.alt_screen {
            let _ = alt.resize(rows, cols);
        }

        // Adjust cursor if out of bounds
        self.cursor_row = self.cursor_row.min(rows.saturating_sub(1));
        self.cursor_col = self.cursor_col.min(cols.saturating_sub(1));

        // Reset scroll offset
        self.scroll_offset = 0;

        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(PtyCommand::Resize(cols as u16, rows as u16));
        }
        Ok(())
    }

    pub fn clear_screen(&mut self) {
        self.screen.clear();
        self.cursor_row = 0;
        self.cursor_col = 0;
    }

    pub fn kill(&mut self) {
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(PtyCommand::Kill);
        }
        self.cmd_tx = None;
        self.status = TerminalStatus::Exited(None);
    }

    // Legacy compatibility methods
    // Legacy compatibility - returns plain text lines from scrollback
    pub fn output_vec(&self) -> Vec<String> {
        self.scrollback.iter()
            .map(|line| line.iter().map(|(ch, _)| ch).collect::<String>())
            .collect()
    }

    pub fn current_line(&self) -> String {
        self.screen.get_line(self.cursor_row)
    }

    pub fn cursor_pos(&self) -> usize {
        self.cursor_col
    }

    pub fn debug_info(&self) -> String {
        format!(
            "row:{} col:{} screen:{}x{}",
            self.cursor_row, self.cursor_col,
            self.screen.cols, self.screen.rows
        )
    }
}

impl Default for TerminalSession {
    fn default() -> Self {
        Self::new(TerminalSessionId::new(0))
    }
}

/// Run PTY in a dedicated thread
fn run_pty_thread(
    working_dir: PathBuf,
    cols: u16,
    rows: u16,
    cmd_rx: Receiver<PtyCommand>,
    output_tx: Sender<Vec<u8>>,
    exit_tx: Sender<Option<u32>>,
) -> Result<()> {
    let pty_system = native_pty_system();

    let pair = pty_system.openpty(PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    })?;

    #[cfg(windows)]
    let cmd = {
        let shell = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string());
        let mut cmd = CommandBuilder::new(&shell);
        cmd.cwd(&working_dir);
        cmd
    };

    #[cfg(not(windows))]
    let cmd = {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string());
        let mut cmd = CommandBuilder::new(&shell);
        cmd.cwd(&working_dir);
        cmd
    };

    let mut child = pair.slave.spawn_command(cmd)?;
    drop(pair.slave);

    let master = pair.master;
    let mut reader = master.try_clone_reader()?;
    let mut writer = master.take_writer()?;

    // Reader thread
    let output_tx_clone = output_tx.clone();
    let reader_handle = thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if output_tx_clone.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    // Command processing loop
    loop {
        match cmd_rx.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(PtyCommand::Write(data)) => {
                let _ = writer.write_all(&data);
                let _ = writer.flush();
            }
            Ok(PtyCommand::Resize(cols, rows)) => {
                let _ = master.resize(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                });
            }
            Ok(PtyCommand::Kill) => {
                let _ = child.kill();
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Ok(Some(status)) = child.try_wait() {
                    let code = status.exit_code();
                    let _ = exit_tx.send(Some(code));
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break;
            }
        }
    }

    drop(writer);
    let _ = reader_handle.join();

    Ok(())
}
