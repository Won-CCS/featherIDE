//! Explorer view component with collapsible tree structure

use feather_core::Workspace;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem},
    Frame,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub struct ExplorerView;

/// Tree node representing a file or folder
#[derive(Debug)]
struct TreeNode {
    name: String,
    full_path: PathBuf,
    is_dir: bool,
    children: BTreeMap<String, TreeNode>,
}

impl TreeNode {
    fn new_dir(name: String, full_path: PathBuf) -> Self {
        Self {
            name,
            full_path,
            is_dir: true,
            children: BTreeMap::new(),
        }
    }

    fn new_file(name: String, full_path: PathBuf) -> Self {
        Self {
            name,
            full_path,
            is_dir: false,
            children: BTreeMap::new(),
        }
    }
}

/// A visible tree entry for display
#[derive(Clone)]
pub struct TreeEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub depth: usize,
    pub is_last: Vec<bool>,
    pub is_expanded: bool,
    pub has_children: bool,
}

impl ExplorerView {
    pub fn render(frame: &mut Frame, area: Rect, workspace: &Workspace, is_focused: bool) {
        let entries = Self::build_visible_entries(workspace);
        Self::render_with_entries(frame, area, workspace, is_focused, &entries);
    }

    /// Render with pre-built entries (for caching)
    pub fn render_with_entries(
        frame: &mut Frame,
        area: Rect,
        workspace: &Workspace,
        is_focused: bool,
        entries: &[TreeEntry],
    ) {
        let border_style = if is_focused {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default().fg(Color::DarkGray)
        };

        let root_name = workspace.root()
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("workspace");

        let block = Block::default()
            .title(format!("  {} ", root_name))
            .borders(Borders::ALL)
            .border_style(border_style);

        let inner_area = block.inner(area);
        frame.render_widget(block, area);

        let selected = workspace.explorer_selected();
        let visible_height = inner_area.height as usize;

        let (start, _) = calculate_visible_range(selected, entries.len(), visible_height);

        // Create list items
        let items: Vec<ListItem> = entries
            .iter()
            .enumerate()
            .skip(start)
            .take(visible_height)
            .map(|(idx, entry)| {
                let is_selected = idx == selected;

                // Build tree prefix
                let mut prefix = String::new();
                for (i, &is_last) in entry.is_last.iter().enumerate() {
                    if i == entry.is_last.len() - 1 {
                        prefix.push_str(if is_last { "└── " } else { "├── " });
                    } else {
                        prefix.push_str(if is_last { "    " } else { "│   " });
                    }
                }

                // Expand/collapse indicator and icon
                let (indicator, icon) = if entry.is_dir {
                    if entry.has_children {
                        if entry.is_expanded {
                            ("▼ ", "")
                        } else {
                            ("▶ ", "")
                        }
                    } else {
                        ("  ", "")
                    }
                } else {
                    ("", get_file_icon(&entry.path))
                };

                let text = format!("{}{}{} {}", prefix, indicator, icon, entry.name);

                let style = if is_selected {
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Cyan)
                        .add_modifier(Modifier::BOLD)
                } else if entry.is_dir {
                    Style::default().fg(Color::Blue).add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };

                ListItem::new(Line::from(Span::styled(text, style)))
            })
            .collect();

        let list = List::new(items);
        frame.render_widget(list, inner_area);
    }

    /// Build visible tree entries (respecting folder expansion state)
    pub fn build_visible_entries(workspace: &Workspace) -> Vec<TreeEntry> {
        let tree = Self::build_tree(workspace);
        let mut entries = Vec::new();
        Self::flatten_visible(&tree, workspace, &mut entries, 0, &[]);
        entries
    }

    fn build_tree(workspace: &Workspace) -> TreeNode {
        let root = workspace.root();
        let root_name = root.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("root")
            .to_string();

        let mut tree = TreeNode::new_dir(root_name, root.to_path_buf());

        for file_path in workspace.files() {
            if let Ok(relative) = file_path.strip_prefix(root) {
                Self::insert_path(&mut tree, relative, file_path.clone(), root);
            }
        }

        tree
    }

    fn insert_path(node: &mut TreeNode, relative: &Path, full_path: PathBuf, root: &Path) {
        let components: Vec<_> = relative.components().collect();

        if components.is_empty() {
            return;
        }

        let mut current = node;

        for (i, component) in components.iter().enumerate() {
            let name = component.as_os_str().to_string_lossy().to_string();
            let is_last = i == components.len() - 1;

            if is_last {
                current.children.insert(
                    name.clone(),
                    TreeNode::new_file(name, full_path.clone()),
                );
            } else {
                // Build full path for this directory
                let dir_path: PathBuf = root.join(
                    components[..=i].iter()
                        .map(|c| c.as_os_str())
                        .collect::<PathBuf>()
                );

                current = current.children
                    .entry(name.clone())
                    .or_insert_with(|| TreeNode::new_dir(name, dir_path));
            }
        }
    }

    fn flatten_visible(
        node: &TreeNode,
        workspace: &Workspace,
        entries: &mut Vec<TreeEntry>,
        depth: usize,
        is_last_stack: &[bool],
    ) {
        // Sort children: directories first, then files
        let children: Vec<_> = node.children.values().collect();
        let mut dirs: Vec<_> = children.iter().filter(|c| c.is_dir).collect();
        let mut files: Vec<_> = children.iter().filter(|c| !c.is_dir).collect();

        dirs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

        let sorted: Vec<_> = dirs.into_iter().chain(files.into_iter()).collect();
        let total = sorted.len();

        for (i, child) in sorted.iter().enumerate() {
            let is_last = i == total - 1;
            let mut new_stack = is_last_stack.to_vec();
            new_stack.push(is_last);

            let is_expanded = workspace.is_folder_expanded(&child.full_path);
            let has_children = !child.children.is_empty();

            entries.push(TreeEntry {
                name: child.name.clone(),
                path: child.full_path.clone(),
                is_dir: child.is_dir,
                depth: depth + 1,
                is_last: new_stack.clone(),
                is_expanded,
                has_children,
            });

            // Recurse only if folder is expanded
            if child.is_dir && is_expanded {
                Self::flatten_visible(child, workspace, entries, depth + 1, &new_stack);
            }
        }
    }
}

fn calculate_visible_range(selected: usize, total: usize, height: usize) -> (usize, usize) {
    if total <= height {
        return (0, total);
    }

    let half = height / 2;
    let start = if selected <= half {
        0
    } else if selected >= total - half {
        total - height
    } else {
        selected - half
    };

    let end = (start + height).min(total);
    (start, end)
}

fn get_file_icon(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");

    match ext.to_lowercase().as_str() {
        "rs" => "",
        "toml" => "",
        "md" => "",
        "json" => "",
        "js" | "jsx" => "",
        "ts" | "tsx" => "",
        "py" => "",
        "go" => "",
        "html" => "",
        "css" | "scss" | "sass" => "",
        "yaml" | "yml" => "",
        "sh" | "bash" | "zsh" => "",
        "txt" => "",
        "lock" => "",
        "gitignore" => "",
        _ => "",
    }
}
