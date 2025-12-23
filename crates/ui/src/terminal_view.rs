//! Terminal view component - Full screen buffer rendering with colors

use feather_core::{CellStyle, TermColor, TerminalSession, TerminalStatus};
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
    Frame,
};

pub struct TerminalView;

impl TerminalView {
    pub fn render(frame: &mut Frame, area: Rect, session: &TerminalSession, is_focused: bool) {
        Self::render_with_info(frame, area, session, is_focused, false, None);
    }

    pub fn render_with_debug(
        frame: &mut Frame,
        area: Rect,
        session: &TerminalSession,
        is_focused: bool,
        show_debug: bool,
    ) {
        Self::render_with_info(frame, area, session, is_focused, show_debug, None);
    }

    /// Render with optional terminal number info (current, total)
    pub fn render_with_info(
        frame: &mut Frame,
        area: Rect,
        session: &TerminalSession,
        is_focused: bool,
        show_debug: bool,
        terminal_info: Option<(usize, usize)>, // (current, total)
    ) {
        let border_style = if is_focused {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default().fg(Color::DarkGray)
        };

        // Build title with optional terminal number
        let status_text = match (&session.status, terminal_info) {
            (TerminalStatus::NotStarted, Some((cur, total))) => {
                format!(" Terminal {}/{} [Ctrl+T to start] ", cur, total)
            }
            (TerminalStatus::NotStarted, None) => " Terminal [Ctrl+T to start] ".to_string(),
            (TerminalStatus::Running, Some((cur, total))) => {
                format!(" Terminal {}/{} ", cur, total)
            }
            (TerminalStatus::Running, None) => " Terminal ".to_string(),
            (TerminalStatus::Exited(_), Some((cur, total))) => {
                format!(" Terminal {}/{} [Exited] ", cur, total)
            }
            (TerminalStatus::Exited(_), None) => " Terminal [Exited] ".to_string(),
        };

        let block = Block::default()
            .title(status_text)
            .borders(Borders::ALL)
            .border_style(border_style);

        let inner_area = block.inner(area);
        frame.render_widget(block, area);

        let visible_height = inner_area.height as usize;
        let visible_width = inner_area.width as usize;

        if visible_height == 0 || visible_width == 0 {
            return;
        }

        let (cursor_row, cursor_col) = session.cursor_position();
        let scroll_offset = session.scroll_offset();

        let mut lines: Vec<Line> = Vec::new();

        // Debug info line
        if show_debug {
            let debug_info = session.debug_info();
            lines.push(Line::from(Span::styled(
                debug_info,
                Style::default().fg(Color::Magenta),
            )));
        }

        // Get scrollback and screen data
        let scrollback = session.scrollback_lines();
        let scrollback_len = scrollback.len();
        let styled_cells = session.get_styled_cells();
        let screen_rows = styled_cells.len();
        let available_height = visible_height - if show_debug { 1 } else { 0 };

        // Virtual content: scrollback + screen buffer
        // scroll_offset = 0 means we're at the bottom (showing current screen)
        // scroll_offset > 0 means we've scrolled up into history

        if scroll_offset > 0 {
            // Scrolled view - blend scrollback and screen buffer
            // Virtual content: [scrollback] + [screen]
            // scroll_offset = N means we've scrolled up N lines from the bottom
            //
            // When scroll_offset = 1: show scrollback[last] at top, then screen[0..available_height-1]
            // When scroll_offset = available_height: show scrollback[last-available_height+1..last], then screen[0]
            // When scroll_offset > scrollback_len: show only scrollback

            // How many lines from scrollback to show at top
            let scrollback_lines_to_show = scroll_offset.min(available_height).min(scrollback_len);
            // Starting index in scrollback
            let scrollback_start = scrollback_len.saturating_sub(scroll_offset);
            // How many screen lines to show after scrollback
            let screen_lines_to_show = available_height.saturating_sub(scrollback_lines_to_show);

            // Render scrollback portion
            for i in 0..scrollback_lines_to_show {
                let idx = scrollback_start + i;
                if idx < scrollback_len {
                    let line = Self::render_styled_line(scrollback[idx], visible_width);
                    lines.push(line);
                }
            }

            // Render screen portion (from top of screen buffer)
            for row_idx in 0..screen_lines_to_show {
                if row_idx < screen_rows {
                    let line = Self::render_styled_line(&styled_cells[row_idx], visible_width);
                    lines.push(line);
                }
            }
        } else {
            // Show current screen buffer with styled cells
            // Align content to bottom: if cursor is above available_height, add empty lines at top
            let content_rows = (cursor_row + 1).min(screen_rows);
            let empty_lines_at_top = if content_rows < available_height {
                available_height - content_rows
            } else {
                0
            };

            // Add empty lines at top to push content to bottom
            for _ in 0..empty_lines_at_top {
                lines.push(Line::from(""));
            }

            for (row_idx, row_cells) in styled_cells.iter().enumerate().take(content_rows.min(available_height)) {
                let mut spans: Vec<Span> = Vec::new();
                let mut current_text = String::new();
                let mut current_style: Option<CellStyle> = None;

                for (col_idx, (ch, cell_style)) in row_cells.iter().enumerate().take(visible_width) {
                    // Skip wide-char placeholder
                    if *ch == '\0' {
                        continue;
                    }

                    // Check for cursor position
                    if is_focused && session.is_running() && row_idx == cursor_row && col_idx == cursor_col {
                        // Flush current span
                        if !current_text.is_empty() {
                            if let Some(style) = current_style {
                                spans.push(Span::styled(
                                    std::mem::take(&mut current_text),
                                    Self::convert_style(&style),
                                ));
                            }
                        }
                        // Add cursor character
                        spans.push(Span::styled(
                            if *ch == ' ' { " ".to_string() } else { ch.to_string() },
                            Style::default().fg(Color::Black).bg(Color::White),
                        ));
                        current_style = None;
                        continue;
                    }

                    // Group characters with same style
                    if current_style.is_none() || !Self::styles_equal(&current_style.unwrap(), cell_style) {
                        // Flush previous span
                        if !current_text.is_empty() {
                            if let Some(style) = current_style {
                                spans.push(Span::styled(
                                    std::mem::take(&mut current_text),
                                    Self::convert_style(&style),
                                ));
                            }
                        }
                        current_style = Some(*cell_style);
                    }
                    current_text.push(*ch);
                }

                // Flush remaining text
                if !current_text.is_empty() {
                    if let Some(style) = current_style {
                        spans.push(Span::styled(current_text, Self::convert_style(&style)));
                    } else {
                        spans.push(Span::raw(current_text));
                    }
                }

                // Handle cursor at end of line
                if is_focused && session.is_running() && row_idx == cursor_row && cursor_col >= row_cells.len().min(visible_width) {
                    spans.push(Span::styled(
                        " ",
                        Style::default().fg(Color::Black).bg(Color::White),
                    ));
                }

                lines.push(Line::from(spans));
            }
        }

        let paragraph = Paragraph::new(lines);
        frame.render_widget(paragraph, inner_area);
    }

    fn convert_style(cell_style: &CellStyle) -> Style {
        let mut style = Style::default();

        // Foreground color
        style = style.fg(Self::convert_color(&cell_style.fg));

        // Background color
        if cell_style.bg != TermColor::Default {
            style = style.bg(Self::convert_color(&cell_style.bg));
        }

        // Modifiers
        if cell_style.bold {
            style = style.add_modifier(Modifier::BOLD);
        }
        if cell_style.dim {
            style = style.add_modifier(Modifier::DIM);
        }
        if cell_style.italic {
            style = style.add_modifier(Modifier::ITALIC);
        }
        if cell_style.underline {
            style = style.add_modifier(Modifier::UNDERLINED);
        }
        if cell_style.reverse {
            style = style.add_modifier(Modifier::REVERSED);
        }

        style
    }

    fn convert_color(term_color: &TermColor) -> Color {
        match term_color {
            TermColor::Default => Color::White,
            TermColor::Black => Color::Black,
            TermColor::Red => Color::Red,
            TermColor::Green => Color::Green,
            TermColor::Yellow => Color::Yellow,
            TermColor::Blue => Color::Blue,
            TermColor::Magenta => Color::Magenta,
            TermColor::Cyan => Color::Cyan,
            TermColor::White => Color::White,
            TermColor::BrightBlack => Color::DarkGray,
            TermColor::BrightRed => Color::LightRed,
            TermColor::BrightGreen => Color::LightGreen,
            TermColor::BrightYellow => Color::LightYellow,
            TermColor::BrightBlue => Color::LightBlue,
            TermColor::BrightMagenta => Color::LightMagenta,
            TermColor::BrightCyan => Color::LightCyan,
            TermColor::BrightWhite => Color::White,
            TermColor::Indexed(idx) => Color::Indexed(*idx),
            TermColor::Rgb(r, g, b) => Color::Rgb(*r, *g, *b),
        }
    }

    fn styles_equal(a: &CellStyle, b: &CellStyle) -> bool {
        a.fg == b.fg && a.bg == b.bg && a.bold == b.bold && a.dim == b.dim
            && a.italic == b.italic && a.underline == b.underline && a.reverse == b.reverse
    }

    fn render_row_cells(
        row_cells: &[(char, CellStyle)],
        visible_width: usize,
        is_focused: bool,
        is_running: bool,
        row_idx: usize,
        cursor_row: usize,
        cursor_col: usize,
    ) -> Line<'static> {
        let mut spans: Vec<Span> = Vec::new();
        let mut current_text = String::new();
        let mut current_style: Option<CellStyle> = None;

        for (col_idx, (ch, cell_style)) in row_cells.iter().enumerate().take(visible_width) {
            // Check for cursor position
            if is_focused && is_running && row_idx == cursor_row && col_idx == cursor_col {
                // Flush current span
                if !current_text.is_empty() {
                    if let Some(style) = current_style {
                        spans.push(Span::styled(
                            std::mem::take(&mut current_text),
                            Self::convert_style(&style),
                        ));
                    }
                }
                // Add cursor character
                spans.push(Span::styled(
                    ch.to_string(),
                    Style::default().fg(Color::Black).bg(Color::White),
                ));
                current_style = None;
                continue;
            }

            // Group characters with same style
            if current_style.is_none() || !Self::styles_equal(&current_style.unwrap(), cell_style) {
                // Flush previous span
                if !current_text.is_empty() {
                    if let Some(style) = current_style {
                        spans.push(Span::styled(
                            std::mem::take(&mut current_text),
                            Self::convert_style(&style),
                        ));
                    }
                }
                current_style = Some(*cell_style);
            }
            current_text.push(*ch);
        }

        // Flush remaining text
        if !current_text.is_empty() {
            if let Some(style) = current_style {
                spans.push(Span::styled(current_text, Self::convert_style(&style)));
            } else {
                spans.push(Span::raw(current_text));
            }
        }

        // Handle cursor at end of line
        if is_focused && is_running && row_idx == cursor_row && cursor_col >= row_cells.len().min(visible_width) {
            spans.push(Span::styled(
                " ",
                Style::default().fg(Color::Black).bg(Color::White),
            ));
        }

        Line::from(spans)
    }

    fn render_styled_line(cells: &[(char, CellStyle)], max_width: usize) -> Line<'static> {
        let mut spans: Vec<Span> = Vec::new();
        let mut current_text = String::new();
        let mut current_style: Option<CellStyle> = None;

        for (ch, cell_style) in cells.iter().take(max_width) {
            // Skip wide-char placeholder
            if *ch == '\0' {
                continue;
            }

            if current_style.is_none() || !Self::styles_equal(&current_style.unwrap(), cell_style) {
                if !current_text.is_empty() {
                    if let Some(style) = current_style {
                        spans.push(Span::styled(
                            std::mem::take(&mut current_text),
                            Self::convert_style(&style),
                        ));
                    }
                }
                current_style = Some(*cell_style);
            }
            current_text.push(*ch);
        }

        // Flush remaining text
        if !current_text.is_empty() {
            if let Some(style) = current_style {
                spans.push(Span::styled(current_text, Self::convert_style(&style)));
            } else {
                spans.push(Span::raw(current_text));
            }
        }

        Line::from(spans)
    }
}
