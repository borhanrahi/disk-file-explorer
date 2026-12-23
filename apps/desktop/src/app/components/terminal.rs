//! The in-app terminal: a real shell behind a pseudo console, drawn in our
//! style. Output goes through a small VT screen - cursor addressing, colours,
//! scrolling and scrollback - so prompts and line editors land where the shell
//! puts them. Full-screen applications are not supported yet.

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::{Arc, Mutex};

use gpui::{
    ClickEvent, ClipboardItem, Context, Div, HighlightStyle, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Stateful, StatefulInteractiveElement, Styled,
    StyledText, Task, TextRun, Window, div, font, hsla, prelude::*, px, rgb, rgb_to_hsla, rgba,
};
use unicode_width::UnicodeWidthChar;

use crate::app::ExplorerApp;
use crate::icons;
use crate::{theme, ui};
use dfe_vfs::terminal::{Shell, Terminal, TerminalReader};

/// How many output lines the scrollback keeps in memory.
const MAX_LINES: usize = 2000;
/// How many of them the modal considers drawing.
const DRAWN_LINES: usize = 300;
/// The pseudo console the shell starts with.
const COLS: u16 = 120;
const ROWS: u16 = 30;
const TAB_WIDTH: usize = 8;
/// Height of one drawn line, in pixels.
const LINE_H: f32 = 15.;
/// The second cell of a double-width character draws nothing of its own.
const CONTINUATION: char = '\0';

/// One character cell on the screen.
#[derive(Clone, Copy)]
struct Cell {
    ch: char,
    /// 0 is the terminal's default foreground.
    color: u32,
}

impl Cell {
    const BLANK: Self = Self { ch: ' ', color: 0 };

    fn is_blank(&self) -> bool {
        self.ch == ' '
    }
}

/// One colour run inside a line.
#[derive(Clone)]
struct Span {
    text: String,
    /// 0 is the terminal's default foreground.
    color: u32,
}

#[derive(Clone, Copy, PartialEq)]
enum Parse {
    Ground,
    Escape,
    Csi,
    Osc,
    OscEscape,
}

/// A text selection over the drawn rows: anchor and head are (line, char)
/// pairs in the same coordinates the view draws, and the text is resolved
/// when the selection changes so copy needs no access to the screen.
#[derive(Clone)]
struct Selection {
    anchor: (usize, usize),
    head: (usize, usize),
    text: String,
}

impl Selection {
    fn ordered(&self) -> ((usize, usize), (usize, usize)) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }
}

pub(crate) struct TerminalState {
    shell: Shell,
    cwd: String,
    session: Option<Terminal>,
    task: Option<Task<()>>,
    /// Bumped on every restart so an old reader stops feeding the view.
    generation: u64,
    /// The terminal modal is showing.
    open: bool,
    /// The modal is collapsed to its title bar; the shell keeps running.
    minimized: bool,
    /// Lines that scrolled off the top of the screen.
    scrollback: VecDeque<Vec<Cell>>,
    /// The visible screen, exactly `ROWS` rows of `COLS` cells.
    screen: Vec<Vec<Cell>>,
    cursor_row: usize,
    cursor_col: usize,
    /// A character filled the last column; the next one wraps first.
    wrap_pending: bool,
    /// Where `ESC[s` / `ESC 7` parked the cursor.
    saved: Option<(usize, usize, u32)>,
    /// The colour new cells are written with.
    color: u32,
    /// Bytes of a UTF-8 character split across reads.
    pending: Vec<u8>,
    parse: Parse,
    escape: Vec<u8>,
    /// Answers the console asked for (cursor position, device attributes).
    replies: Vec<u8>,
    /// The mouse selection over the drawn rows.
    selection: Option<Selection>,
    /// The left button is held after starting a selection.
    selecting: bool,
    error: Option<String>,
}

impl TerminalState {
    pub(crate) fn new() -> Self {
        Self {
            shell: Shell::Cmd,
            cwd: String::new(),
            session: None,
            task: None,
            generation: 0,
            open: false,
            minimized: false,
            scrollback: VecDeque::new(),
            screen: blank_screen(),
            cursor_row: 0,
            cursor_col: 0,
            wrap_pending: false,
            saved: None,
            color: 0,
            pending: Vec::new(),
            parse: Parse::Ground,
            escape: Vec::new(),
            replies: Vec::new(),
            selection: None,
            selecting: false,
            error: None,
        }
    }

    /// The modal is on screen.
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// Keys go to the terminal while it is open and not collapsed.
    pub(crate) fn owns_keys(&self) -> bool {
        self.open && !self.minimized
    }

    /// Empty the screen, the scrollback and the cursor.
    fn clear(&mut self) {
        self.scrollback.clear();
        self.screen = blank_screen();
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.wrap_pending = false;
        self.saved = None;
        self.color = 0;
    }

    /// Take the answers owed to the console since the last call.
    fn take_replies(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.replies)
    }

    // ------------------------------------------------------------ VT screen

    fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            match self.parse {
                Parse::Ground => self.ground(byte),
                Parse::Escape => match byte {
                    b'[' => {
                        self.parse = Parse::Csi;
                        self.escape.clear();
                    }
                    b']' => {
                        self.parse = Parse::Osc;
                        self.escape.clear();
                    }
                    b'7' => {
                        self.save_cursor();
                        self.parse = Parse::Ground;
                    }
                    b'8' => {
                        self.restore_cursor();
                        self.parse = Parse::Ground;
                    }
                    // ESC D indexes down, ESC M indexes up, ESC E goes to the
                    // start of the next line.
                    b'D' => {
                        self.line_feed();
                        self.parse = Parse::Ground;
                    }
                    b'M' => {
                        self.reverse_index();
                        self.parse = Parse::Ground;
                    }
                    b'E' => {
                        self.cursor_col = 0;
                        self.line_feed();
                        self.parse = Parse::Ground;
                    }
                    _ => self.parse = Parse::Ground,
                },
                Parse::Csi => {
                    if (0x40..=0x7e).contains(&byte) {
                        self.apply_csi(byte);
                        self.parse = Parse::Ground;
                    } else if self.escape.len() < 64 {
                        self.escape.push(byte);
                    } else {
                        self.parse = Parse::Ground;
                    }
                }
                Parse::Osc => {
                    if byte == 0x07 {
                        self.parse = Parse::Ground;
                    } else if byte == 0x1b {
                        self.parse = Parse::OscEscape;
                    }
                }
                Parse::OscEscape => {
                    self.parse = if byte == b'\\' {
                        Parse::Ground
                    } else {
                        Parse::Osc
                    };
                }
            }
        }
    }

    fn ground(&mut self, byte: u8) {
        match byte {
            b'\r' => {
                self.cursor_col = 0;
                self.wrap_pending = false;
            }
            b'\n' => self.line_feed(),
            b'\x08' => {
                if self.wrap_pending {
                    self.wrap_pending = false;
                } else {
                    self.cursor_col = self.cursor_col.saturating_sub(1);
                }
            }
            b'\t' => {
                let next = (self.cursor_col / TAB_WIDTH + 1) * TAB_WIDTH;
                self.cursor_col = next.min(COLS as usize - 1);
                self.wrap_pending = false;
            }
            0x1b => {
                self.parse = Parse::Escape;
                self.escape.clear();
            }
            0..=0x1f => {}
            _ => self.text(byte),
        }
    }

    /// Text arrives byte by byte; a character may be split across reads.
    fn text(&mut self, byte: u8) {
        self.pending.push(byte);
        loop {
            let pending = std::mem::take(&mut self.pending);
            match std::str::from_utf8(&pending) {
                Ok(text) => {
                    let text = text.to_owned();
                    for ch in text.chars() {
                        self.put(ch);
                    }
                    break;
                }
                Err(error) if error.error_len().is_none() => {
                    self.pending = pending;
                    break;
                }
                Err(error) => {
                    let valid = error.valid_up_to();
                    let text = String::from_utf8_lossy(&pending[..valid]).into_owned();
                    for ch in text.chars() {
                        self.put(ch);
                    }
                    self.put('\u{FFFD}');
                    let skip = valid + error.error_len().unwrap_or(pending.len() - valid);
                    self.pending = pending[skip..].to_vec();
                }
            }
        }
    }

    fn put(&mut self, ch: char) {
        if ch.is_control() {
            return;
        }
        let width = ch.width().unwrap_or(1).clamp(1, 2);
        if self.wrap_pending || self.cursor_col + width > COLS as usize {
            self.cursor_col = 0;
            self.line_feed();
        }
        let row = self.cursor_row;
        let col = self.cursor_col;
        let color = self.color;
        self.screen[row][col] = Cell { ch, color };
        for offset in 1..width {
            self.screen[row][col + offset] = Cell {
                ch: CONTINUATION,
                color,
            };
        }
        let next = col + width;
        if next >= COLS as usize {
            self.cursor_col = COLS as usize - 1;
            self.wrap_pending = true;
        } else {
            self.cursor_col = next;
        }
    }

    fn line_feed(&mut self) {
        self.wrap_pending = false;
        if self.cursor_row + 1 >= ROWS as usize {
            self.scroll();
        } else {
            self.cursor_row += 1;
        }
    }

    fn reverse_index(&mut self) {
        self.wrap_pending = false;
        if self.cursor_row == 0 {
            self.screen.pop();
            self.screen.insert(0, blank_row());
        } else {
            self.cursor_row -= 1;
        }
    }

    /// Scroll one row off the top of the screen into the scrollback.
    fn scroll(&mut self) {
        let top = self.screen.remove(0);
        self.scrollback.push_back(top);
        while self.scrollback.len() > MAX_LINES {
            self.scrollback.pop_front();
        }
        self.screen.push(blank_row());
    }

    fn move_to(&mut self, row: usize, col: usize) {
        self.cursor_row = row.min(ROWS as usize - 1);
        self.cursor_col = col.min(COLS as usize - 1);
        self.wrap_pending = false;
    }

    fn save_cursor(&mut self) {
        self.saved = Some((self.cursor_row, self.cursor_col, self.color));
    }

    fn restore_cursor(&mut self) {
        if let Some((row, col, color)) = self.saved {
            self.cursor_row = row.min(ROWS as usize - 1);
            self.cursor_col = col.min(COLS as usize - 1);
            self.color = color;
            self.wrap_pending = false;
        }
    }

    fn apply_csi(&mut self, last: u8) {
        let params = String::from_utf8_lossy(&self.escape).into_owned();
        let private = params.starts_with('?');
        let numbers: Vec<usize> = params
            .trim_start_matches('?')
            .split(';')
            .map(|part| part.parse().unwrap_or(0))
            .collect();
        let arg = |index: usize, default: usize| -> usize {
            numbers
                .get(index)
                .copied()
                .filter(|value| *value > 0)
                .unwrap_or(default)
        };
        match last {
            b'm' => self.apply_sgr(&params),
            // The pseudo console asks the terminal where the cursor is and
            // what it supports before it draws the prompt; a real terminal
            // answers, and so do we.
            b'n' if numbers.first() == Some(&6) => {
                let reply = format!(
                    "\x1b[{}{};{}R",
                    if private { "?" } else { "" },
                    self.cursor_row + 1,
                    self.cursor_col + 1
                );
                self.replies.extend_from_slice(reply.as_bytes());
            }
            b'c' => self.replies.extend_from_slice(b"\x1b[?1;0c"),
            b'H' | b'f' => self.move_to(arg(0, 1) - 1, arg(1, 1) - 1),
            b'A' => self.move_to(self.cursor_row.saturating_sub(arg(0, 1)), self.cursor_col),
            b'B' => self.move_to(self.cursor_row + arg(0, 1), self.cursor_col),
            b'C' => self.move_to(self.cursor_row, self.cursor_col + arg(0, 1)),
            b'D' => self.move_to(
                self.cursor_row,
                self.cursor_col.saturating_sub(arg(0, 1)),
            ),
            b'E' => self.move_to(self.cursor_row + arg(0, 1), 0),
            b'F' => self.move_to(self.cursor_row.saturating_sub(arg(0, 1)), 0),
            b'G' => self.move_to(self.cursor_row, arg(0, 1) - 1),
            b'd' => self.move_to(arg(0, 1) - 1, self.cursor_col),
            b's' => self.save_cursor(),
            b'u' => self.restore_cursor(),
            b'K' => {
                let row = self.cursor_row;
                let col = self.cursor_col;
                match numbers.first().copied().unwrap_or(0) {
                    1 => self.screen[row][..=col].fill(Cell::BLANK),
                    2 => self.screen[row] = blank_row(),
                    _ => self.screen[row][col..].fill(Cell::BLANK),
                }
                self.wrap_pending = false;
            }
            b'J' => {
                let row = self.cursor_row;
                let col = self.cursor_col;
                match numbers.first().copied().unwrap_or(0) {
                    1 => {
                        for line in &mut self.screen[..row] {
                            *line = blank_row();
                        }
                        self.screen[row][..=col].fill(Cell::BLANK);
                    }
                    2 | 3 => {
                        for line in &mut self.screen {
                            *line = blank_row();
                        }
                    }
                    _ => {
                        self.screen[row][col..].fill(Cell::BLANK);
                        for line in &mut self.screen[row + 1..] {
                            *line = blank_row();
                        }
                    }
                }
                self.wrap_pending = false;
            }
            b'X' => {
                let count = arg(0, 1).min(COLS as usize - self.cursor_col);
                let row = self.cursor_row;
                let col = self.cursor_col;
                self.screen[row][col..col + count].fill(Cell::BLANK);
            }
            b'P' => {
                let count = arg(0, 1).min(COLS as usize - self.cursor_col);
                let row = self.cursor_row;
                let col = self.cursor_col;
                let line = &mut self.screen[row];
                line.drain(col..col + count);
                line.extend(vec![Cell::BLANK; count]);
            }
            b'@' => {
                let count = arg(0, 1).min(COLS as usize - self.cursor_col);
                let row = self.cursor_row;
                let col = self.cursor_col;
                let line = &mut self.screen[row];
                for _ in 0..count {
                    line.insert(col, Cell::BLANK);
                }
                line.truncate(COLS as usize);
            }
            _ => {}
        }
    }

    fn apply_sgr(&mut self, params: &str) {
        let codes: Vec<u32> = params
            .split(';')
            .filter_map(|part| part.parse().ok())
            .collect();
        let codes = if codes.is_empty() { vec![0] } else { codes };
        let mut index = 0;
        while index < codes.len() {
            let code = codes[index];
            match code {
                0 => self.color = 0,
                30..=37 => self.color = ansi_color(code - 30),
                90..=97 => self.color = ansi_color(code - 90 + 8),
                39 => self.color = 0,
                38 => match codes.get(index + 1) {
                    Some(5) => {
                        if let Some(value) = codes.get(index + 2) {
                            self.color = ansi_256(*value);
                            index += 2;
                        }
                    }
                    Some(2) => {
                        if let (Some(r), Some(g), Some(b)) = (
                            codes.get(index + 2),
                            codes.get(index + 3),
                            codes.get(index + 4),
                        ) {
                            self.color = (r << 16) | (g << 8) | b;
                            index += 4;
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
            index += 1;
        }
    }

    /// The last screen row with anything on it, so trailing blanks stay out
    /// of the layout.
    fn last_row(&self) -> usize {
        let mut last = self.cursor_row;
        for (index, row) in self.screen.iter().enumerate() {
            if row.iter().any(|cell| !cell.is_blank()) {
                last = last.max(index);
            }
        }
        last.min(ROWS as usize - 1)
    }
}

impl ExplorerApp {
    /// Open the terminal modal for the folder being browsed.
    pub(crate) fn open_terminal_tab(&mut self, cx: &mut Context<Self>) {
        let shell = self.terminal.shell;
        self.open_terminal_with(shell, cx);
    }

    /// Open the terminal modal with `shell`, in the folder being browsed.
    pub(crate) fn open_terminal_with(&mut self, shell: Shell, cx: &mut Context<Self>) {
        let cwd = self.current_path();
        self.terminal.open = true;
        self.terminal.minimized = false;
        if self.terminal.session.is_none()
            || self.terminal.cwd != cwd
            || self.terminal.shell != shell
        {
            self.start_terminal(shell, cwd, cx);
        } else {
            cx.notify();
        }
    }

    /// Bring the terminal back from the dock.
    fn restore_terminal(&mut self, cx: &mut Context<Self>) {
        self.terminal.minimized = false;
        cx.notify();
    }

    /// Collapse the terminal to its title bar; the shell keeps running.
    fn minimize_terminal(&mut self, cx: &mut Context<Self>) {
        self.terminal.minimized = true;
        cx.notify();
    }

    /// Hide the terminal and end its shell.
    fn close_terminal(&mut self, cx: &mut Context<Self>) {
        self.terminal.open = false;
        self.terminal.minimized = false;
        self.terminal.generation = self.terminal.generation.wrapping_add(1);
        // Dropping the session kills the shell; dropping the task stops its
        // reader from feeding the view.
        self.terminal.session = None;
        self.terminal.task = None;
        self.terminal.error = None;
        self.terminal.pending.clear();
        self.terminal.parse = Parse::Ground;
        self.terminal.clear();
        cx.notify();
    }

    /// (Re)start the shell, dropping the old session and its reader.
    fn start_terminal(&mut self, shell: Shell, cwd: String, cx: &mut Context<Self>) {
        self.terminal.generation = self.terminal.generation.wrapping_add(1);
        let generation = self.terminal.generation;
        // Dropping the session kills the old shell; dropping the task stops
        // its reader from feeding lines into the new view.
        self.terminal.session = None;
        self.terminal.task = None;
        self.terminal.shell = shell;
        self.terminal.cwd = cwd.clone();
        self.terminal.error = None;
        self.terminal.pending.clear();
        self.terminal.parse = Parse::Ground;
        self.terminal.clear();
        match Terminal::spawn(shell, &cwd, COLS, ROWS) {
            Ok((session, reader)) => {
                let task = self.spawn_terminal_reader(reader, generation, cx);
                self.terminal.session = Some(session);
                self.terminal.task = Some(task);
            }
            Err(error) => self.terminal.error = Some(error),
        }
        cx.notify();
    }

    /// Read the pseudo console forever, feeding what arrives.
    fn spawn_terminal_reader(
        &mut self,
        reader: TerminalReader,
        generation: u64,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let reader = Arc::new(Mutex::new(reader));
        cx.spawn(async move |this, cx| {
            loop {
                let reader = reader.clone();
                let bytes = cx
                    .background_spawn(async move {
                        // The lock is held on this worker thread only, never
                        // across an await, so the future stays Send.
                        let mut guard = reader.lock().ok()?;
                        let mut buffer = vec![0u8; 8192];
                        match guard.read(&mut buffer) {
                            Ok(0) => None,
                            Ok(read) => Some(buffer[..read].to_vec()),
                            Err(_) => None,
                        }
                    })
                    .await;
                let Some(bytes) = bytes else { break };
                let alive = this
                    .update(cx, |this, cx| {
                        if this.terminal.generation != generation {
                            return false;
                        }
                        this.terminal.feed(&bytes);
                        let replies = this.terminal.take_replies();
                        if !replies.is_empty() {
                            this.terminal_send(&replies, cx);
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
            }
        })
    }

    fn terminal_send(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if let Some(session) = self.terminal.session.as_mut() {
            if let Err(error) = session.write(bytes) {
                self.terminal.error = Some(format!("Could not write to the shell: {error}"));
            }
        }
        cx.notify();
    }

    /// Put the selected text on the clipboard; false when nothing is selected.
    fn copy_terminal_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(selection) = self.terminal.selection.take() else {
            return false;
        };
        if selection.text.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(selection.text));
        cx.notify();
        true
    }

    /// Type the clipboard into the shell, as if it were pasted.
    fn paste_into_terminal(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        // The shell expects Enter as CR, whatever line endings were copied.
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        self.terminal_send(text.as_bytes(), cx);
    }

    /// Keys on the terminal modal go straight to the shell: it echoes what is
    /// typed and edits it at its own prompt, like a real terminal.
    pub(crate) fn terminal_key(
        &mut self,
        key: &str,
        typed: Option<&str>,
        mod_key: bool,
        cx: &mut Context<Self>,
    ) {
        if mod_key && key.eq_ignore_ascii_case("c") {
            // A selection wins over the interrupt, like in Windows Terminal.
            if !self.copy_terminal_selection(cx) {
                self.terminal_send(b"\x03", cx);
            }
            return;
        }
        if mod_key && key.eq_ignore_ascii_case("v") {
            self.paste_into_terminal(cx);
            return;
        }
        if mod_key && key.eq_ignore_ascii_case("l") {
            self.terminal.clear();
            cx.notify();
            return;
        }
        let bytes: &[u8] = match key {
            "enter" => b"\r",
            "backspace" => b"\x7f",
            "tab" => b"\t",
            "escape" => b"\x1b",
            "up" => b"\x1b[A",
            "down" => b"\x1b[B",
            "right" => b"\x1b[C",
            "left" => b"\x1b[D",
            "home" => b"\x1b[H",
            "end" => b"\x1b[F",
            "delete" => b"\x1b[3~",
            _ => {
                if !mod_key {
                    if let Some(text) = typed {
                        self.terminal_send(text.as_bytes(), cx);
                    }
                }
                return;
            }
        };
        self.terminal_send(bytes, cx);
    }

    // -------------------------------------------------------------- the modal

    pub(crate) fn terminal_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let shell = self.terminal.shell;
        let cwd = self.terminal.cwd.clone();
        let minimized = self.terminal.minimized;
        let header = self.terminal_header(cwd, shell, minimized, cx);

        if minimized {
            return div()
                .id("terminal-dock")
                .absolute()
                .right(px(16.))
                .bottom(px(16.))
                .w(px(430.))
                .rounded(px(theme::RADIUS_LG))
                .border_1()
                .border_color(rgba(theme::border_strong()))
                .bg(rgb(theme::popover()))
                .shadow_lg()
                .overflow_hidden()
                .child(header);
        }

        let error = self.terminal.error.clone();
        let panel_width = (self.window_width - 96.).max(420.).min(1120.);
        let panel_height = ((self.window_height - 140.).max(260.)).min(700.);
        // The rows that fit between the header and the bottom of the panel;
        // the newest ones win, like a terminal scrolled to the bottom.
        let visible_rows = (((panel_height - theme::HEADER_H - 24.) / LINE_H) as usize).max(4);

        let mut all_rows: Vec<&[Cell]> = self
            .terminal
            .scrollback
            .iter()
            .skip(self.terminal.scrollback.len().saturating_sub(DRAWN_LINES))
            .map(|row| row.as_slice())
            .collect();
        let last = self.terminal.last_row();
        all_rows.extend(self.terminal.screen[..=last].iter().map(|row| row.as_slice()));
        let start = all_rows.len().saturating_sub(visible_rows);
        let drawn = &all_rows[start..];

        let cursor_row = self.terminal.cursor_row;
        let cursor_col = self.terminal.cursor_col;
        let wrap_pending = self.terminal.wrap_pending;

        let mut lines: Vec<Vec<Span>> = Vec::with_capacity(drawn.len());
        let mut char_map: Vec<Vec<u16>> = Vec::with_capacity(drawn.len());
        let mut cursors: Vec<Option<usize>> = Vec::with_capacity(drawn.len());
        for (index, cells) in drawn.iter().enumerate() {
            let mut map = Vec::with_capacity(cells.len());
            let mut chars = 0u16;
            for cell in *cells {
                map.push(chars);
                if cell.ch != CONTINUATION {
                    chars += 1;
                }
            }
            let row = start + index;
            let cursor = (row == cursor_row).then(|| {
                let mut column = map.get(cursor_col).copied().unwrap_or(chars) as usize;
                // A pending wrap parks the cursor after the last character.
                if wrap_pending {
                    column += 1;
                }
                column
            });
            lines.push(spans_of(cells));
            char_map.push(map);
            cursors.push(cursor);
        }

        let geometry = GridGeometry {
            left: (self.window_width - panel_width) / 2. + 12.,
            top: (self.window_height - panel_height) / 2. + theme::HEADER_H + 12.,
            cell_width: mono_cell_width(window),
            line_height: LINE_H,
            start,
            lines: drawn.len(),
        };

        let selection = self.terminal.selection.as_ref();
        let mut output = div()
            .id("terminal-output")
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .p_3()
            .flex()
            .flex_col()
            .font_family(theme::MONO_FONT)
            .text_size(px(theme::FONT_META))
            .line_height(px(LINE_H))
            .text_color(rgb(theme::text_soft()));
        for (index, line) in lines.iter().enumerate() {
            let chars = line.iter().map(|span| span.text.chars().count()).sum();
            let selected = selection_range(selection, start + index, chars);
            output = output.child(styled_line(line, cursors[index], selected));
        }
        if let Some(error) = error {
            output = output.child(div().mt_2().text_color(rgb(theme::rose())).child(error));
        }

        // The listeners snapshot what the selection needs to resolve text.
        let snapshot = Arc::new((lines.clone(), char_map));

        div()
            .id("terminal-scrim")
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(theme::scrim()))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.minimize_terminal(cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener({
                    let snapshot = snapshot.clone();
                    move |this, event: &MouseDownEvent, _, cx| {
                        let x = f32::from(event.position.x);
                        let y = f32::from(event.position.y);
                        if !geometry.contains(x, y) {
                            return;
                        }
                        let point = geometry.point(x, y, &snapshot.1);
                        this.terminal.selection = Some(Selection {
                            anchor: point,
                            head: point,
                            text: String::new(),
                        });
                        this.terminal.selecting = true;
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener({
                let snapshot = snapshot.clone();
                move |this, event: &MouseMoveEvent, _, cx| {
                    if !this.terminal.selecting {
                        return;
                    }
                    let point = geometry.point(
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                        &snapshot.1,
                    );
                    if let Some(selection) = &mut this.terminal.selection {
                        selection.head = point;
                        selection.text =
                            selected_text(&snapshot.0, selection.anchor, selection.head, start);
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if !this.terminal.selecting {
                        return;
                    }
                    this.terminal.selecting = false;
                    // A plain click leaves no selection behind.
                    if this
                        .terminal
                        .selection
                        .as_ref()
                        .is_some_and(|selection| selection.anchor == selection.head)
                    {
                        this.terminal.selection = None;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if !geometry.contains(
                        f32::from(event.position.x),
                        f32::from(event.position.y),
                    ) {
                        return;
                    }
                    // Right-click copies a selection, otherwise pastes.
                    if !this.copy_terminal_selection(cx) {
                        this.paste_into_terminal(cx);
                    }
                }),
            )
            .child(
                div()
                    .id("terminal-panel")
                    .w(px(panel_width))
                    .h(px(panel_height))
                    .rounded(px(theme::RADIUS_XL))
                    .border_1()
                    .border_color(rgba(theme::border_strong()))
                    .bg(rgb(theme::popover()))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.stop_propagation()))
                    .child(header)
                    .child(output),
            )
    }

    fn terminal_header(
        &mut self,
        cwd: String,
        shell: Shell,
        minimized: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut header = div()
            .h(px(theme::HEADER_H))
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .when(!minimized, |header| {
                header
                    .border_b_1()
                    .border_color(rgba(theme::border_soft()))
            })
            .child(icons::icon(icons::TERMINAL, 15., theme::accent()))
            .child(
                div()
                    .text_size(px(theme::FONT_UI))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::text()))
                    .child("Terminal"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::faint()))
                    .child(cwd),
            );
        if !minimized {
            for option in [Shell::Cmd, Shell::PowerShell] {
                let active = option == shell;
                header = header.child(
                    div()
                        .id(("terminal-shell", option as usize))
                        .h(px(24.))
                        .px_2()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_size(px(theme::FONT_TINY))
                        .when(active, |button| {
                            button
                                .bg(rgba(theme::accent_wash()))
                                .text_color(rgb(theme::accent()))
                        })
                        .when(!active, |button| {
                            button
                                .text_color(rgb(theme::muted()))
                                .hover(|style| style.bg(rgba(theme::hover())))
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let cwd = this.terminal.cwd.clone();
                            this.start_terminal(option, cwd, cx);
                        }))
                        .child(option.label()),
                );
            }
            header = header.child(
                ui::icon_button("terminal-restart", icons::ROTATE_CW, false).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        let cwd = this.terminal.cwd.clone();
                        let shell = this.terminal.shell;
                        this.start_terminal(shell, cwd, cx);
                    }),
                ),
            );
        }
        header
            .child(
                ui::icon_button(
                    "terminal-minimize",
                    if minimized {
                        icons::CHEVRON_UP
                    } else {
                        icons::CHEVRON_DOWN
                    },
                    false,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if minimized {
                        this.restore_terminal(cx);
                    } else {
                        this.minimize_terminal(cx);
                    }
                })),
            )
            .child(
                ui::icon_button("terminal-close", icons::X, false).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.close_terminal(cx);
                    },
                )),
            )
    }
}

fn blank_row() -> Vec<Cell> {
    vec![Cell::BLANK; COLS as usize]
}

fn blank_screen() -> Vec<Vec<Cell>> {
    (0..ROWS).map(|_| blank_row()).collect()
}

/// The colour runs of one screen row, without its trailing blanks.
fn spans_of(cells: &[Cell]) -> Vec<Span> {
    let end = cells
        .iter()
        .rposition(|cell| !cell.is_blank())
        .map_or(0, |index| index + 1);
    let mut spans: Vec<Span> = Vec::new();
    for cell in &cells[..end] {
        // A wide character's second cell draws nothing of its own.
        if cell.ch == CONTINUATION {
            continue;
        }
        match spans.last_mut() {
            Some(span) if span.color == cell.color => span.text.push(cell.ch),
            _ => spans.push(Span {
                text: cell.ch.to_string(),
                color: cell.color,
            }),
        }
    }
    spans
}

fn styled_line(line: &[Span], cursor: Option<usize>, selection: Option<Range<usize>>) -> Div {
    // One entry per drawn character, so colour, cursor and selection can be
    // merged into sorted, non-overlapping highlight runs.
    struct Char {
        start: usize,
        end: usize,
        color: u32,
    }
    let mut text = String::new();
    let mut chars: Vec<Char> = Vec::new();
    for span in line {
        for ch in span.text.chars() {
            let start = text.len();
            text.push(ch);
            chars.push(Char {
                start,
                end: text.len(),
                color: span.color,
            });
        }
    }
    if cursor == Some(chars.len()) {
        // Past the end: a space so the block has something to sit on.
        let start = text.len();
        text.push(' ');
        chars.push(Char {
            start,
            end: text.len(),
            color: 0,
        });
    }
    let mut highlights = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let color = chars[index].color;
        let is_cursor = cursor == Some(index);
        let is_selected = selection
            .as_ref()
            .is_some_and(|range| range.contains(&index));
        let start = chars[index].start;
        let mut end = chars[index].end;
        index += 1;
        while index < chars.len() {
            let same = chars[index].color == color
                && (cursor == Some(index)) == is_cursor
                && selection
                    .as_ref()
                    .is_some_and(|range| range.contains(&index))
                    == is_selected;
            if !same {
                break;
            }
            end = chars[index].end;
            index += 1;
        }
        if !is_cursor && !is_selected && color == 0 {
            continue;
        }
        let mut style = HighlightStyle::default();
        if color != 0 {
            style.color = Some(rgb_to_hsla(rgb(color)));
        }
        if is_selected {
            style.background_color = Some(rgb_to_hsla(rgba(theme::accent_wash())));
        }
        if is_cursor {
            style.color = Some(rgb_to_hsla(rgb(theme::bg())));
            style.background_color = Some(rgb_to_hsla(rgb(theme::accent())));
        }
        highlights.push((start..end, style));
    }
    div()
        .w_full()
        .flex_none()
        .min_h(px(LINE_H))
        .whitespace_nowrap()
        .child(StyledText::new(text).with_highlights(highlights))
}

/// The selected character range on one line, for highlighting.
fn selection_range(
    selection: Option<&Selection>,
    line: usize,
    chars: usize,
) -> Option<Range<usize>> {
    let selection = selection?;
    let (from, to) = selection.ordered();
    if from == to || line < from.0 || line > to.0 {
        return None;
    }
    let begin = if line == from.0 { from.1 } else { 0 }.min(chars);
    let end = if line == to.0 { to.1 } else { chars }.min(chars);
    (begin < end).then_some(begin..end)
}

/// The text between two selection points, one clipboard line per row.
fn selected_text(
    lines: &[Vec<Span>],
    anchor: (usize, usize),
    head: (usize, usize),
    start: usize,
) -> String {
    let (from, to) = if anchor <= head {
        (anchor, head)
    } else {
        (head, anchor)
    };
    if from == to {
        return String::new();
    }
    let mut parts: Vec<String> = Vec::new();
    for line in from.0..=to.0 {
        let text: String = lines
            .get(line.wrapping_sub(start))
            .map(|spans| spans.iter().map(|span| span.text.as_str()).collect())
            .unwrap_or_default();
        let chars: Vec<char> = text.chars().collect();
        let begin = if line == from.0 { from.1 } else { 0 }.min(chars.len());
        let end = if line == to.0 { to.1 } else { chars.len() }.min(chars.len());
        if begin < end {
            let part: String = chars[begin..end].iter().collect();
            parts.push(part.trim_end().to_string());
        } else if line != to.0 {
            parts.push(String::new());
        }
    }
    parts.join("\r\n")
}

/// Where the drawn terminal text sits in the window, in logical pixels.
#[derive(Clone, Copy)]
struct GridGeometry {
    left: f32,
    top: f32,
    cell_width: f32,
    line_height: f32,
    /// Index of the first drawn row in the full screen history.
    start: usize,
    /// How many rows are drawn.
    lines: usize,
}

impl GridGeometry {
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left
            && y >= self.top
            && y <= self.top + self.lines as f32 * self.line_height
    }

    /// The (line, character) under a window position, clamped to the grid.
    fn point(&self, x: f32, y: f32, char_map: &[Vec<u16>]) -> (usize, usize) {
        let line = (((y - self.top) / self.line_height).floor().max(0.) as usize)
            .min(self.lines.saturating_sub(1));
        let cell = (((x - self.left) / self.cell_width).floor().max(0.) as usize)
            .min(COLS as usize - 1);
        let column = char_map
            .get(line)
            .and_then(|map| map.get(cell))
            .copied()
            .unwrap_or(cell as u16) as usize;
        (self.start + line, column)
    }
}

/// The advance width of one character of the terminal font.
fn mono_cell_width(window: &mut Window) -> f32 {
    let sample = "00000000";
    let run = TextRun {
        len: sample.len(),
        font: font(theme::MONO_FONT),
        color: hsla(0., 0., 0., 1.),
        ..TextRun::default()
    };
    let shaped = window
        .text_system()
        .shape_line(sample.into(), px(theme::FONT_META), &[run]);
    f32::from(shaped.width()) / sample.len() as f32
}

/// The classic 16-colour terminal palette, tuned for the dark workspace.
fn ansi_color(index: u32) -> u32 {
    const PALETTE: [u32; 16] = [
        0x3b3b46, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xdcdfe4, 0x5c6370,
        0xff7b86, 0xb4e88f, 0xf0d27a, 0x7cc0ff, 0xdb8df0, 0x6fd3de, 0xffffff,
    ];
    PALETTE.get(index as usize).copied().unwrap_or(0xdcdfe4)
}

fn ansi_256(value: u32) -> u32 {
    match value {
        0..=15 => ansi_color(value),
        16..=231 => {
            let steps = [0u32, 95, 135, 175, 215, 255];
            let value = value - 16;
            let r = steps[(value / 36) as usize % 6];
            let g = steps[(value / 6) as usize % 6];
            let b = steps[value as usize % 6];
            (r << 16) | (g << 8) | b
        }
        _ => {
            let grey = 8 + value.saturating_sub(232).min(23) * 10;
            (grey << 16) | (grey << 8) | grey
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row_text(state: &TerminalState, row: usize) -> String {
        spans_of(&state.screen[row])
            .iter()
            .map(|span| span.text.as_str())
            .collect()
    }

    /// cmd.exe writes the copyright line without a line break, then jumps to
    /// row 4 with ESC[4;1H and draws the prompt there. Ignoring that jump is
    /// what glued the prompt to the copyright line.
    #[test]
    fn the_prompt_lands_where_cmd_positions_it() {
        let mut terminal = TerminalState::new();
        terminal.feed(b"Microsoft Windows [Version 10.0.26300.10251]\r\n");
        terminal.feed(b"(c) Microsoft Corporation. All rights reserved.");
        terminal.feed(b"\x1b[4;1HC:\\Users\\PC>");
        assert_eq!(
            row_text(&terminal, 0),
            "Microsoft Windows [Version 10.0.26300.10251]"
        );
        assert_eq!(
            row_text(&terminal, 1),
            "(c) Microsoft Corporation. All rights reserved."
        );
        assert_eq!(row_text(&terminal, 2), "");
        assert_eq!(row_text(&terminal, 3), "C:\\Users\\PC>");
        assert_eq!(terminal.cursor_row, 3);
        assert_eq!(terminal.cursor_col, 12);
    }

    #[test]
    fn the_position_query_is_answered() {
        let mut terminal = TerminalState::new();
        terminal.feed(b"\x1b[3;7H\x1b[6n");
        assert_eq!(terminal.take_replies(), b"\x1b[3;7R");
    }

    #[test]
    fn carriage_return_redraws_the_line() {
        let mut terminal = TerminalState::new();
        terminal.feed(b"progress 10%\rprogress 100%");
        assert_eq!(row_text(&terminal, 0), "progress 100%");
    }

    #[test]
    fn long_lines_wrap_at_the_console_width() {
        let mut terminal = TerminalState::new();
        let line = vec![b'a'; COLS as usize + 5];
        terminal.feed(&line);
        assert_eq!(row_text(&terminal, 0).len(), COLS as usize);
        assert_eq!(row_text(&terminal, 1), "aaaaa");
    }

    #[test]
    fn past_the_last_row_the_screen_scrolls() {
        let mut terminal = TerminalState::new();
        for _ in 0..ROWS as usize {
            terminal.feed(b"\r\nx");
        }
        assert!(!terminal.scrollback.is_empty());
    }

    #[test]
    fn a_utf8_character_split_across_reads_survives() {
        let mut terminal = TerminalState::new();
        let bytes = "é".as_bytes();
        terminal.feed(&bytes[..1]);
        terminal.feed(&bytes[1..]);
        assert_eq!(row_text(&terminal, 0), "é");
    }

    fn two_lines() -> Vec<Vec<Span>> {
        vec![
            vec![Span {
                text: "hello world".to_string(),
                color: 0,
            }],
            vec![Span {
                text: "second line".to_string(),
                color: 0,
            }],
        ]
    }

    #[test]
    fn selection_text_spans_lines() {
        assert_eq!(
            selected_text(&two_lines(), (0, 6), (1, 6), 0),
            "world\r\nsecond"
        );
    }

    #[test]
    fn a_click_selects_nothing() {
        assert_eq!(selected_text(&two_lines(), (0, 3), (0, 3), 0), "");
    }

    #[test]
    fn selection_highlights_are_per_line() {
        let selection = Selection {
            anchor: (0, 2),
            head: (2, 3),
            text: String::new(),
        };
        assert_eq!(
            selection_range(Some(&selection), 0, 10),
            Some(2..10)
        );
        assert_eq!(selection_range(Some(&selection), 1, 10), Some(0..10));
        assert_eq!(selection_range(Some(&selection), 2, 10), Some(0..3));
        assert_eq!(selection_range(Some(&selection), 3, 10), None);
    }
}
