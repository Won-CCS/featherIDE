//! Editor view component

use feather_core::Document;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
    Frame,
};

pub struct EditorView;

impl EditorView {
    pub fn render(frame: &mut Frame, area: Rect, document: Option<&Document>, is_focused: bool) {
        let border_style = if is_focused {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default().fg(Color::DarkGray)
        };

        let title = match document {
            Some(doc) => {
                let name = doc.path.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("untitled");
                let dirty = if doc.is_dirty() { " [+]" } else { "" };
                format!(" {} {} ", name, dirty)
            }
            None => " Editor ".to_string(),
        };

        let block = Block::default()
            .title(title)
            .borders(Borders::ALL)
            .border_style(border_style);

        let inner_area = block.inner(area);
        frame.render_widget(block, area);

        match document {
            Some(doc) => {
                Self::render_document(frame, inner_area, doc, is_focused);
            }
            None => {
                Self::render_empty(frame, inner_area);
            }
        }
    }

    fn render_document(frame: &mut Frame, area: Rect, doc: &Document, is_focused: bool) {
        let visible_height = area.height as usize;
        let visible_width = area.width as usize;
        let (cursor_line, cursor_col) = doc.cursor();
        let has_selection = doc.selection_anchor().is_some();

        // Calculate line number width
        let total_lines = doc.line_count();
        let line_num_width = total_lines.to_string().len().max(3);

        // Calculate scroll offset to keep cursor visible
        let scroll_offset = calculate_scroll_offset(cursor_line, doc.scroll_offset(), visible_height);

        // Build lines
        let mut lines: Vec<Line> = Vec::new();

        for i in 0..visible_height {
            let line_idx = scroll_offset + i;

            if line_idx >= total_lines {
                // Empty line with tilde
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{:>width$} ", "~", width = line_num_width),
                        Style::default().fg(Color::DarkGray),
                    ),
                ]));
                continue;
            }

            let line_content = doc.line(line_idx).unwrap_or_default();
            let line_content = line_content.trim_end_matches('\n');

            // Line number
            let line_num = Span::styled(
                format!("{:>width$} ", line_idx + 1, width = line_num_width),
                Style::default().fg(Color::DarkGray),
            );

            // Line content with cursor and selection
            let content_width = visible_width.saturating_sub(line_num_width + 1);

            let mut spans = vec![line_num];
            let chars: Vec<char> = line_content.chars().collect();

            // Render character by character for selection support
            let mut current_text = String::new();
            let mut current_selected = false;

            for (col, &ch) in chars.iter().enumerate().take(content_width) {
                let is_cursor = is_focused && line_idx == cursor_line && col == cursor_col;
                let is_selected = has_selection && doc.is_selected(line_idx, col);

                if is_cursor {
                    // Flush previous text
                    if !current_text.is_empty() {
                        let style = if current_selected {
                            Style::default().bg(Color::Blue).fg(Color::White)
                        } else {
                            Style::default()
                        };
                        spans.push(Span::styled(std::mem::take(&mut current_text), style));
                    }
                    // Render cursor
                    spans.push(Span::styled(
                        ch.to_string(),
                        Style::default()
                            .fg(Color::Black)
                            .bg(Color::White)
                            .add_modifier(Modifier::BOLD),
                    ));
                    current_selected = is_selected;
                } else if is_selected != current_selected {
                    // Selection state changed, flush
                    if !current_text.is_empty() {
                        let style = if current_selected {
                            Style::default().bg(Color::Blue).fg(Color::White)
                        } else {
                            Style::default()
                        };
                        spans.push(Span::styled(std::mem::take(&mut current_text), style));
                    }
                    current_selected = is_selected;
                    current_text.push(ch);
                } else {
                    current_text.push(ch);
                }
            }

            // Flush remaining text
            if !current_text.is_empty() {
                let style = if current_selected {
                    Style::default().bg(Color::Blue).fg(Color::White)
                } else {
                    Style::default()
                };
                spans.push(Span::styled(current_text, style));
            }

            // Cursor at end of line
            if is_focused && line_idx == cursor_line && cursor_col >= chars.len() {
                spans.push(Span::styled(
                    " ",
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ));
            }

            lines.push(Line::from(spans));
        }

        let paragraph = Paragraph::new(lines);
        frame.render_widget(paragraph, area);
    }

    fn render_empty(frame: &mut Frame, area: Rect) {
        let text = vec![
            Line::from(""),
            Line::from(Span::styled(
                "No file open",
                Style::default().fg(Color::DarkGray),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "Select a file from Explorer",
                Style::default().fg(Color::DarkGray),
            )),
        ];

        let paragraph = Paragraph::new(text)
            .alignment(ratatui::layout::Alignment::Center);

        frame.render_widget(paragraph, area);
    }
}

fn calculate_scroll_offset(cursor_line: usize, current_offset: usize, visible_height: usize) -> usize {
    let margin = 3; // Keep cursor this many lines from edge

    if cursor_line < current_offset + margin {
        // Cursor above visible area
        cursor_line.saturating_sub(margin)
    } else if cursor_line >= current_offset + visible_height - margin {
        // Cursor below visible area
        cursor_line.saturating_sub(visible_height - margin - 1)
    } else {
        current_offset
    }
}

fn truncate_string(s: &str, max_width: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_width {
        s.to_string()
    } else {
        chars[..max_width].iter().collect()
    }
}
