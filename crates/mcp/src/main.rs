//! `astrae-mcp`: Model Context Protocol server for Astrae Engine over stdio.

use std::io::{BufRead, Write};

use anyhow::{Context, Result, ensure};
use astrae_mcp::Server;

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let mut server = match args.next() {
        None => Server::new(),
        Some(arg) if arg == "--music-root" => {
            let path = args
                .next()
                .context("--music-root requires an existing output directory")?;
            ensure!(args.next().is_none(), "Specify one music root");
            Server::music(std::path::Path::new(&path))?
        }
        Some(arg) if arg == "--editor-project" => {
            let path = args
                .next()
                .context("--editor-project requires a project path")?;
            ensure!(args.next().is_none(), "Specify one editor project");
            Server::editor(std::path::Path::new(&path))?
        }
        _ => anyhow::bail!("Usage: astrae-mcp [--editor-project PROJECT | --music-root DIRECTORY]"),
    };
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(response) = server.handle_line(&line) {
            writeln!(stdout, "{response}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}
