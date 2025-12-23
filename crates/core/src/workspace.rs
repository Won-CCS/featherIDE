//! Workspace management
//!
//! Handles the root directory and file index.

use crate::document::{Document, DocumentId};
use anyhow::{Context, Result};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Directories to exclude from scanning
const EXCLUDED_DIRS: &[&str] = &[".git", "target", "node_modules", ".vscode", "__pycache__"];

/// A workspace represents an open project directory
#[derive(Debug)]
pub struct Workspace {
    /// Root directory path
    root: PathBuf,
    /// Index of all files in the workspace
    files_index: Vec<PathBuf>,
    /// Currently open documents
    documents: HashMap<DocumentId, Document>,
    /// Currently active document ID
    open_doc: Option<DocumentId>,
    /// Next document ID
    next_doc_id: u64,
    /// Selected index in explorer
    explorer_selected: usize,
    /// Expanded folders in explorer
    expanded_folders: HashSet<PathBuf>,
    /// Version number for cache invalidation (increments on structural changes)
    tree_version: u64,
}

impl Workspace {
    /// Open a workspace at the given root directory
    pub fn open(root: PathBuf) -> Result<Self> {
        if !root.is_dir() {
            anyhow::bail!("Not a directory: {}", root.display());
        }

        let mut workspace = Self {
            root: root.clone(),
            files_index: Vec::new(),
            documents: HashMap::new(),
            open_doc: None,
            next_doc_id: 1,
            explorer_selected: 0,
            expanded_folders: HashSet::new(),
            tree_version: 0,
        };

        workspace.scan_files()?;
        Ok(workspace)
    }

    /// Get root directory
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Change the workspace root directory
    pub fn change_root(&mut self, new_root: PathBuf) -> Result<()> {
        if !new_root.is_dir() {
            anyhow::bail!("Not a directory: {}", new_root.display());
        }

        self.root = new_root;
        self.files_index.clear();
        self.explorer_selected = 0;
        self.expanded_folders.clear();
        self.tree_version += 1;
        self.scan_files()?;
        Ok(())
    }

    /// Get tab completions for a partial path
    pub fn complete_path(partial: &str) -> Vec<String> {
        let path = PathBuf::from(partial);

        // Determine the directory to search and the prefix to match
        let (search_dir, prefix) = if partial.ends_with('\\') || partial.ends_with('/') {
            (path.clone(), String::new())
        } else if let Some(parent) = path.parent() {
            let file_name = path.file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            (parent.to_path_buf(), file_name)
        } else {
            (PathBuf::from("."), partial.to_string())
        };

        let mut completions = Vec::new();

        if let Ok(entries) = std::fs::read_dir(&search_dir) {
            for entry in entries.flatten() {
                let entry_name = entry.file_name().to_string_lossy().to_string();
                if entry_name.to_lowercase().starts_with(&prefix.to_lowercase()) {
                    let full_path = entry.path();
                    if full_path.is_dir() {
                        let mut path_str = full_path.to_string_lossy().to_string();
                        if !path_str.ends_with('\\') {
                            path_str.push('\\');
                        }
                        completions.push(path_str);
                    }
                }
            }
        }

        completions.sort();
        completions
    }

    /// Get file index
    pub fn files(&self) -> &[PathBuf] {
        &self.files_index
    }

    /// Get tree version for cache invalidation
    pub fn tree_version(&self) -> u64 {
        self.tree_version
    }

    /// Rescan files in workspace
    pub fn scan_files(&mut self) -> Result<()> {
        self.files_index.clear();
        self.scan_dir(&self.root.clone())?;
        self.files_index.sort();
        self.tree_version += 1;
        Ok(())
    }

    /// Get currently open document
    pub fn current_document(&self) -> Option<&Document> {
        self.open_doc.and_then(|id| self.documents.get(&id))
    }

    /// Get mutable reference to currently open document
    pub fn current_document_mut(&mut self) -> Option<&mut Document> {
        self.open_doc.and_then(|id| self.documents.get_mut(&id))
    }

    /// Open a file as document
    pub fn open_file(&mut self, path: &Path) -> Result<DocumentId> {
        // Check if already open
        for (id, doc) in &self.documents {
            if doc.path == path {
                self.open_doc = Some(*id);
                return Ok(*id);
            }
        }

        // Open new document
        let id = DocumentId::new(self.next_doc_id);
        self.next_doc_id += 1;

        let doc = Document::open(id, path.to_path_buf())?;
        self.documents.insert(id, doc);
        self.open_doc = Some(id);

        Ok(id)
    }

    /// Open file at explorer selected index
    pub fn open_selected_file(&mut self) -> Result<Option<DocumentId>> {
        if let Some(path) = self.files_index.get(self.explorer_selected).cloned() {
            if path.is_file() {
                return self.open_file(&path).map(Some);
            }
        }
        Ok(None)
    }

    /// Get document by ID
    pub fn document(&self, id: DocumentId) -> Option<&Document> {
        self.documents.get(&id)
    }

    /// Get mutable document by ID
    pub fn document_mut(&mut self, id: DocumentId) -> Option<&mut Document> {
        self.documents.get_mut(&id)
    }

    /// Save current document
    pub fn save_current(&mut self) -> Result<()> {
        if let Some(id) = self.open_doc {
            if let Some(doc) = self.documents.get_mut(&id) {
                doc.save()?;
            }
        }
        Ok(())
    }

    /// Get explorer selected index
    pub fn explorer_selected(&self) -> usize {
        self.explorer_selected
    }

    /// Set explorer selected index
    pub fn set_explorer_selected(&mut self, idx: usize) {
        self.explorer_selected = idx;
    }

    /// Move explorer selection up
    pub fn explorer_up(&mut self) {
        if self.explorer_selected > 0 {
            self.explorer_selected -= 1;
        }
    }

    /// Move explorer selection down
    pub fn explorer_down(&mut self) {
        if self.explorer_selected < self.files_index.len().saturating_sub(1) {
            self.explorer_selected += 1;
        }
    }

    /// Check if a folder is expanded
    pub fn is_folder_expanded(&self, path: &Path) -> bool {
        self.expanded_folders.contains(path)
    }

    /// Toggle folder expansion
    pub fn toggle_folder(&mut self, path: &Path) {
        if self.expanded_folders.contains(path) {
            self.expanded_folders.remove(path);
        } else {
            self.expanded_folders.insert(path.to_path_buf());
        }
        self.tree_version += 1;
    }

    /// Expand a folder
    pub fn expand_folder(&mut self, path: &Path) {
        if self.expanded_folders.insert(path.to_path_buf()) {
            self.tree_version += 1;
        }
    }

    /// Collapse a folder
    pub fn collapse_folder(&mut self, path: &Path) {
        if self.expanded_folders.remove(path) {
            self.tree_version += 1;
        }
    }

    /// Get relative path for display
    pub fn relative_path(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_path_buf()
    }

    // Private helpers

    fn scan_dir(&mut self, dir: &Path) -> Result<()> {
        let entries = std::fs::read_dir(dir)
            .with_context(|| format!("Failed to read directory: {}", dir.display()))?;

        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let file_name = entry.file_name();
            let file_name_str = file_name.to_string_lossy();

            // Skip hidden files (except .gitignore etc)
            if file_name_str.starts_with('.') && !file_name_str.starts_with(".git") {
                continue;
            }

            // Skip excluded directories
            if path.is_dir() {
                if EXCLUDED_DIRS.iter().any(|&ex| file_name_str == ex) {
                    continue;
                }
                self.scan_dir(&path)?;
            } else {
                self.files_index.push(path);
            }
        }

        Ok(())
    }
}
