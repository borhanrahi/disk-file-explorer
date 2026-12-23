//! In-app terminal sessions behind a pseudo console.
//!
//! The shell runs attached to a real pseudo terminal (ConPTY on Windows), so
//! interactive programs behave as they do in Windows Terminal. The reading
//! half is separate from the controlling half so it can block on a background
//! task while the UI keeps writing.

use std::io::{Read, Write};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

/// Which shell a terminal starts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shell {
    Cmd,
    PowerShell,
}

impl Shell {
    pub fn label(self) -> &'static str {
        match self {
            Shell::Cmd => "Command Prompt",
            Shell::PowerShell => "PowerShell",
        }
    }

    fn program(self) -> &'static str {
        if cfg!(windows) {
            match self {
                Shell::Cmd => "cmd.exe",
                Shell::PowerShell => "powershell.exe",
            }
        } else {
            "/bin/sh"
        }
    }

    fn arguments(self) -> &'static [&'static str] {
        if cfg!(windows) && self == Shell::PowerShell {
            &["-NoLogo", "-NoExit"]
        } else {
            &[]
        }
    }
}

/// The reading half of a session: blocks until the shell prints something.
pub struct TerminalReader {
    reader: Box<dyn Read + Send>,
}

impl TerminalReader {
    pub fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.reader.read(buffer)
    }
}

/// The controlling half: typed input, resizing and the child process.
pub struct Terminal {
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
}

impl Terminal {
    /// Start `shell` in `cwd` on a pseudo console of `cols` x `rows`.
    pub fn spawn(
        shell: Shell,
        cwd: &str,
        cols: u16,
        rows: u16,
    ) -> Result<(Self, TerminalReader), String> {
        let pty = native_pty_system();
        let pair = pty
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| format!("Could not open a terminal: {error}"))?;
        let mut command = CommandBuilder::new(shell.program());
        command.args(shell.arguments());
        if std::path::Path::new(cwd).is_dir() {
            command.cwd(cwd);
        }
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| format!("Could not start {}: {error}", shell.label()))?;
        drop(pair.slave);
        let reader = pair
            .master
            .try_clone_reader()
            .map_err(|error| format!("Could not read the terminal: {error}"))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|error| format!("Could not write to the terminal: {error}"))?;
        Ok((
            Self {
                writer,
                master: pair.master,
                child,
            },
            TerminalReader { reader },
        ))
    }

    pub fn write(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.writer.write_all(bytes)?;
        self.writer.flush()
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
    }

    pub fn kill(&mut self) {
        let _ = self.child.kill();
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // Killing the child closes the pseudo console, which wakes a reader
        // blocked on the output.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn a_shell_echoes_what_is_typed() {
        let cwd = std::env::temp_dir();
        let (mut terminal, mut reader) =
            Terminal::spawn(Shell::Cmd, &cwd.to_string_lossy(), 80, 24).unwrap();
        // Reads block until the shell writes, so they run on their own thread
        // and the test waits with a timeout instead of hanging on a read.
        let (sender, receiver) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        if sender.send(buffer[..read].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        terminal.write(b"echo dfe-terminal-marker\r\n").unwrap();
        let mut seen = String::new();
        let mut answered = 0usize;
        while seen.matches("dfe-terminal-marker").count() < 2 {
            match receiver.recv_timeout(Duration::from_secs(20)) {
                Ok(bytes) => {
                    seen.push_str(&String::from_utf8_lossy(&bytes));
                    // The console asks for the cursor position before it
                    // draws; a terminal has to answer or the shell waits.
                    let requests = seen.matches("\u{1b}[6n").count();
                    while answered < requests {
                        terminal.write(b"\x1b[1;1R").unwrap();
                        answered += 1;
                    }
                }
                Err(_) => break,
            }
        }
        terminal.kill();
        assert!(
            seen.matches("dfe-terminal-marker").count() >= 2,
            "the shell echoed the command and ran it: {seen:?}"
        );
    }
}
