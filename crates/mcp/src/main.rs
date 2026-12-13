//! `astrae-mcp`: Model Context Protocol server for Astrae Engine over stdio.

use std::io::{BufRead, Write};

use anyhow::Result;
use astrae_mcp::Server;

fn main() -> Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    let mut server = Server::new();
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
