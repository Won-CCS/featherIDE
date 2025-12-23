//! FeatherIDE - Ultra-lightweight IDE for AI-assisted coding
//!
//! Usage: feather [directory]
//!
//! If no directory is specified, opens the current directory.

use anyhow::Result;
use crossterm::{
    event::{DisableMouseCapture, EnableMouseCapture},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use feather_ui::App;
use ratatui::prelude::*;
use std::io::{self, stdout};
use std::path::PathBuf;

fn main() -> Result<()> {
    // Parse command line arguments
    let args: Vec<String> = std::env::args().collect();
    let workspace_path = if args.len() > 1 {
        PathBuf::from(&args[1])
    } else {
        std::env::current_dir()?
    };

    // Canonicalize path and strip Windows extended path prefix
    let workspace_path = workspace_path.canonicalize()?;
    let workspace_path = strip_extended_path_prefix(workspace_path);

    // Setup terminal
    enable_raw_mode()?;
    let mut stdout = stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    // Create and run app
    let result = run_app(&mut terminal, workspace_path);

    // Restore terminal
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    // Handle result
    if let Err(e) = result {
        eprintln!("Error: {}", e);
        std::process::exit(1);
    }

    Ok(())
}

/// Strip Windows extended path prefix (\\?\) which cmd.exe doesn't support
fn strip_extended_path_prefix(path: PathBuf) -> PathBuf {
    let path_str = path.to_string_lossy();
    if path_str.starts_with(r"\\?\") {
        PathBuf::from(&path_str[4..])
    } else {
        path
    }
}

fn run_app(terminal: &mut Terminal<CrosstermBackend<io::Stdout>>, workspace_path: PathBuf) -> Result<()> {
    let mut app = App::new();

    // Open workspace
    app.open_workspace(workspace_path)?;

    // Main loop
    loop {
        // Update terminal size before rendering
        let size = terminal.size()?;
        let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
        app.update_terminal_size(area);

        // Render
        terminal.draw(|frame| {
            app.render(frame);
        })?;

        // Handle events
        app.handle_events()?;

        // Check quit
        if app.should_quit() {
            break;
        }
    }

    Ok(())
}
