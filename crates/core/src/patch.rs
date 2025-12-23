//! Patch handling for AI-assisted coding
//!
//! Supports both unified diff and structured JSON edits.
//! Implements transaction-based editing with validation and rollback.

use crate::document::Document;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use thiserror::Error;

/// Errors that can occur during patch application
#[derive(Debug, Error)]
pub enum PatchError {
    #[error("File not found: {0}")]
    FileNotFound(PathBuf),

    #[error("Base revision mismatch: expected {expected}, got {actual}")]
    RevisionMismatch { expected: u64, actual: u64 },

    #[error("Context mismatch at line {line}: expected '{expected}', got '{actual}'")]
    ContextMismatch {
        line: usize,
        expected: String,
        actual: String,
    },

    #[error("Invalid hunk: {0}")]
    InvalidHunk(String),

    #[error("Parse error: {0}")]
    ParseError(String),

    #[error("Line out of range: {0}")]
    LineOutOfRange(usize),
}

/// A patch represents changes to be applied
#[derive(Debug, Clone)]
pub enum Patch {
    /// Unified diff format
    UnifiedDiff(UnifiedDiff),
    /// Structured JSON edit
    JsonEdit(JsonEdit),
}

/// Unified diff representation
#[derive(Debug, Clone)]
pub struct UnifiedDiff {
    pub file_path: PathBuf,
    pub hunks: Vec<DiffHunk>,
}

/// A single hunk in a diff
#[derive(Debug, Clone)]
pub struct DiffHunk {
    /// Original file start line (1-indexed)
    pub old_start: usize,
    /// Original file line count
    pub old_count: usize,
    /// New file start line (1-indexed)
    pub new_start: usize,
    /// New file line count
    pub new_count: usize,
    /// Lines in the hunk (with +/-/space prefix)
    pub lines: Vec<DiffLine>,
}

/// A line in a diff hunk
#[derive(Debug, Clone)]
pub enum DiffLine {
    Context(String),
    Add(String),
    Remove(String),
}

/// Structured JSON edit format
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonEdit {
    pub file: PathBuf,
    #[serde(default)]
    pub base_rev: Option<u64>,
    pub edits: Vec<EditOperation>,
}

/// A single edit operation
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditOperation {
    /// Range as [start_line, start_col, end_line, end_col] (0-indexed)
    pub range: [usize; 4],
    /// Text to insert
    pub text: String,
}

/// An edit transaction for atomic application
#[derive(Debug)]
pub struct EditTransaction {
    pub target_file: PathBuf,
    pub base_rev: Option<u64>,
    pub patch: Patch,
    pub preview: TransactionPreview,
}

/// Preview of what the transaction will do
#[derive(Debug, Clone)]
pub struct TransactionPreview {
    pub lines_added: usize,
    pub lines_removed: usize,
    pub affected_range: (usize, usize),
}

impl Patch {
    /// Parse unified diff from string
    pub fn parse_unified_diff(input: &str) -> Result<Self, PatchError> {
        let diff = UnifiedDiff::parse(input)?;
        Ok(Patch::UnifiedDiff(diff))
    }

    /// Parse JSON edit from string
    pub fn parse_json_edit(input: &str) -> Result<Self, PatchError> {
        let edit: JsonEdit = serde_json::from_str(input)
            .map_err(|e| PatchError::ParseError(e.to_string()))?;
        Ok(Patch::JsonEdit(edit))
    }

    /// Get target file path
    pub fn target_file(&self) -> &PathBuf {
        match self {
            Patch::UnifiedDiff(diff) => &diff.file_path,
            Patch::JsonEdit(edit) => &edit.file,
        }
    }
}

impl UnifiedDiff {
    /// Parse unified diff format
    pub fn parse(input: &str) -> Result<Self, PatchError> {
        let lines: Vec<&str> = input.lines().collect();
        let mut file_path = PathBuf::new();
        let mut hunks = Vec::new();
        let mut i = 0;

        while i < lines.len() {
            let line = lines[i];

            // Parse file header
            if line.starts_with("--- ") {
                // Skip --- line, parse +++ line
                i += 1;
                if i < lines.len() && lines[i].starts_with("+++ ") {
                    let path_str = lines[i].strip_prefix("+++ ").unwrap_or("");
                    // Remove a/ or b/ prefix if present
                    let path_str = path_str
                        .strip_prefix("b/")
                        .or_else(|| path_str.strip_prefix("a/"))
                        .unwrap_or(path_str);
                    // Remove timestamp if present
                    let path_str = path_str.split('\t').next().unwrap_or(path_str);
                    file_path = PathBuf::from(path_str.trim());
                }
                i += 1;
                continue;
            }

            // Parse hunk header
            if line.starts_with("@@ ") {
                let hunk = Self::parse_hunk(&lines, &mut i)?;
                hunks.push(hunk);
                continue;
            }

            i += 1;
        }

        if file_path.as_os_str().is_empty() {
            return Err(PatchError::ParseError("No file path found in diff".into()));
        }

        Ok(Self { file_path, hunks })
    }

    fn parse_hunk(lines: &[&str], i: &mut usize) -> Result<DiffHunk, PatchError> {
        let header = lines[*i];

        // Parse @@ -old_start,old_count +new_start,new_count @@
        let parts: Vec<&str> = header.split_whitespace().collect();
        if parts.len() < 4 {
            return Err(PatchError::InvalidHunk(header.to_string()));
        }

        let old_range = parts[1].strip_prefix('-').unwrap_or(parts[1]);
        let new_range = parts[2].strip_prefix('+').unwrap_or(parts[2]);

        let (old_start, old_count) = Self::parse_range(old_range)?;
        let (new_start, new_count) = Self::parse_range(new_range)?;

        *i += 1;

        let mut diff_lines = Vec::new();
        while *i < lines.len() {
            let line = lines[*i];

            if line.starts_with("@@ ") || line.starts_with("--- ") || line.starts_with("+++ ") {
                break;
            }

            if line.starts_with('+') {
                diff_lines.push(DiffLine::Add(line[1..].to_string()));
            } else if line.starts_with('-') {
                diff_lines.push(DiffLine::Remove(line[1..].to_string()));
            } else if line.starts_with(' ') || line.is_empty() {
                let content = if line.is_empty() { "" } else { &line[1..] };
                diff_lines.push(DiffLine::Context(content.to_string()));
            }

            *i += 1;
        }

        Ok(DiffHunk {
            old_start,
            old_count,
            new_start,
            new_count,
            lines: diff_lines,
        })
    }

    fn parse_range(range: &str) -> Result<(usize, usize), PatchError> {
        let parts: Vec<&str> = range.split(',').collect();
        let start: usize = parts[0]
            .parse()
            .map_err(|_| PatchError::ParseError(format!("Invalid range: {}", range)))?;
        let count: usize = if parts.len() > 1 {
            parts[1]
                .parse()
                .map_err(|_| PatchError::ParseError(format!("Invalid range: {}", range)))?
        } else {
            1
        };
        Ok((start, count))
    }
}

/// Apply patch to document with validation
pub fn apply_patch(doc: &mut Document, patch: &Patch) -> Result<TransactionPreview, PatchError> {
    // Create snapshot for potential rollback
    let snapshot = doc.snapshot();

    // Validate and apply
    let result = match patch {
        Patch::UnifiedDiff(diff) => apply_unified_diff(doc, diff),
        Patch::JsonEdit(edit) => apply_json_edit(doc, edit),
    };

    // Rollback on error
    if result.is_err() {
        doc.restore(snapshot);
    }

    result
}

fn apply_unified_diff(doc: &mut Document, diff: &UnifiedDiff) -> Result<TransactionPreview, PatchError> {
    let mut lines: Vec<String> = doc.rope()
        .lines()
        .map(|l| l.to_string().trim_end_matches('\n').to_string())
        .collect();

    let mut lines_added = 0;
    let mut lines_removed = 0;
    let mut offset: i64 = 0;
    let mut min_line = usize::MAX;
    let mut max_line = 0;

    for hunk in &diff.hunks {
        let start_line = ((hunk.old_start as i64 - 1 + offset) as usize).max(0);
        min_line = min_line.min(start_line);

        // Validate context lines
        let mut old_line_idx = start_line;
        for diff_line in &hunk.lines {
            match diff_line {
                DiffLine::Context(expected) | DiffLine::Remove(expected) => {
                    if old_line_idx >= lines.len() {
                        return Err(PatchError::LineOutOfRange(old_line_idx + 1));
                    }
                    let actual = &lines[old_line_idx];
                    if actual.trim() != expected.trim() {
                        return Err(PatchError::ContextMismatch {
                            line: old_line_idx + 1,
                            expected: expected.clone(),
                            actual: actual.clone(),
                        });
                    }
                    old_line_idx += 1;
                }
                DiffLine::Add(_) => {}
            }
        }

        // Apply changes
        let mut new_lines: Vec<String> = Vec::new();
        let mut remove_count = 0;

        for diff_line in &hunk.lines {
            match diff_line {
                DiffLine::Context(s) => {
                    new_lines.push(s.clone());
                }
                DiffLine::Add(s) => {
                    new_lines.push(s.clone());
                    lines_added += 1;
                }
                DiffLine::Remove(_) => {
                    remove_count += 1;
                    lines_removed += 1;
                }
            }
        }

        // Replace lines
        let end_line = (start_line + hunk.old_count).min(lines.len());
        max_line = max_line.max(end_line);
        lines.splice(start_line..end_line, new_lines.clone());

        offset += (new_lines.len() as i64) - (remove_count as i64);
    }

    // Reconstruct text
    let new_text = lines.join("\n");
    doc.set_text(&new_text);

    Ok(TransactionPreview {
        lines_added,
        lines_removed,
        affected_range: (min_line, max_line),
    })
}

fn apply_json_edit(doc: &mut Document, edit: &JsonEdit) -> Result<TransactionPreview, PatchError> {
    // Validate base revision if specified
    if let Some(expected_rev) = edit.base_rev {
        let actual_rev = doc.revision();
        if expected_rev != actual_rev {
            return Err(PatchError::RevisionMismatch {
                expected: expected_rev,
                actual: actual_rev,
            });
        }
    }

    let mut lines_added = 0;
    let mut lines_removed = 0;
    let mut min_line = usize::MAX;
    let mut max_line = 0;

    // Apply edits in reverse order to maintain positions
    let mut edits = edit.edits.clone();
    edits.sort_by(|a, b| {
        let a_pos = (a.range[0], a.range[1]);
        let b_pos = (b.range[0], b.range[1]);
        b_pos.cmp(&a_pos) // Reverse order
    });

    for op in edits {
        let [start_line, start_col, end_line, end_col] = op.range;

        if start_line >= doc.line_count() {
            return Err(PatchError::LineOutOfRange(start_line));
        }

        min_line = min_line.min(start_line);
        max_line = max_line.max(end_line);

        // Calculate char indices
        let start_char = doc.rope().line_to_char(start_line) + start_col;
        let end_char = doc.rope().line_to_char(end_line.min(doc.line_count() - 1)) + end_col;

        // Count line changes
        let old_text = doc.rope().slice(start_char..end_char.min(doc.rope().len_chars())).to_string();
        let old_lines = old_text.lines().count();
        let new_lines = op.text.lines().count();

        if new_lines > old_lines {
            lines_added += new_lines - old_lines;
        } else {
            lines_removed += old_lines - new_lines;
        }

        // Apply edit
        let mut text = doc.text();
        let start_byte = text.char_indices().nth(start_char).map(|(i, _)| i).unwrap_or(text.len());
        let end_byte = text.char_indices().nth(end_char).map(|(i, _)| i).unwrap_or(text.len());
        text.replace_range(start_byte..end_byte, &op.text);
        doc.set_text(&text);
    }

    Ok(TransactionPreview {
        lines_added,
        lines_removed,
        affected_range: (min_line, max_line),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_unified_diff() {
        let diff = r#"--- a/src/main.rs
+++ b/src/main.rs
@@ -1,3 +1,4 @@
 fn main() {
+    println!("Hello");
     println!("World");
 }
"#;
        let patch = Patch::parse_unified_diff(diff).unwrap();
        if let Patch::UnifiedDiff(diff) = patch {
            assert_eq!(diff.file_path, PathBuf::from("src/main.rs"));
            assert_eq!(diff.hunks.len(), 1);
        }
    }

    #[test]
    fn test_parse_json_edit() {
        let json = r#"{
            "file": "src/main.rs",
            "base_rev": 0,
            "edits": [
                { "range": [1, 0, 1, 0], "text": "    println!(\"Hello\");\n" }
            ]
        }"#;
        let patch = Patch::parse_json_edit(json).unwrap();
        if let Patch::JsonEdit(edit) = patch {
            assert_eq!(edit.file, PathBuf::from("src/main.rs"));
            assert_eq!(edit.edits.len(), 1);
        }
    }
}
