//! The in-app terminal: a real shell behind a pseudo console, drawn in our
//! style. Output is kept as coloured lines; the shell's own cursor movements
//! are approximated, so full-screen programs are not supported yet.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use gpui::{
    ClickEvent, Context, Div, HighlightStyle, ParentElement, Stateful, StatefulInteractiveElement,
    Styled, StyledText, Task, div, prelude::*, px, rgb, rgba,
};

use crate::app::{AppPage, ExplorerApp};
use crate::icons;
use crate::{theme, ui};
use dfe_vfs::terminal::{Shell, Terminal, TerminalReader};

/// How many output lines the scrollback keeps in memory.
const MAX_LINES: usize = 2000;
/// How many of them the page draws.
const DRAWN_LINES: usize = 300;
/// The pseudo console the shell starts with.
const COLS: u16 = 120;
const ROWS: u16 = 30;

/// One colour run inside a line.
#[derive(Clone)]
struct Span {
    text: String,
    /// 0 is the terminal's default foreground.
    color: u32,
}

/// The line the shell is still writing to.
#[derive(Default)]
struct OpenLine {
    bytes: Vec<u8>,
    colors: Vec<u32>,
    cursor: usize,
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

pub(crate) struct TerminalState {
    shell: Shell,
    cwd: String,
    session: Option<Terminal>,
    task: Option<Task<()>>,
    /// Bumped on every restart so an old reader stops feeding the view.
    generation: u64,
    lines: VecDeque<Vec<Span>>,
    open: OpenLine,
    parse: Parse,
    escape: Vec<u8>,
    input: String,
    history: Vec<String>,
    history_at: Option<usize>,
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
            lines: VecDeque::new(),
            open: OpenLine::default(),
            parse: Parse::Ground,
            escape: Vec::new(),
            input: String::new(),
            history: Vec::new(),
            history_at: None,
            error: None,
        }
    }
}

impl ExplorerApp {
    /// Open the terminal page for the folder being browsed.
    pub(crate) fn open_terminal_tab(&mut self, cx: &mut Context<Self>) {
        let shell = self.terminal.shell;
        self.open_terminal_with(shell, cx);
    }

    /// Open the terminal page with `shell`, in the folder being browsed.
    pub(crate) fn open_terminal_with(&mut self, shell: Shell, cx: &mut Context<Self>) {
        let cwd = self.current_path();
        self.set_page(AppPage::Terminal, cx);
        if self.terminal.session.is_none()
            || self.terminal.cwd != cwd
            || self.terminal.shell != shell
        {
            self.start_terminal(shell, cwd, cx);
        } else {
            cx.notify();
        }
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
        self.terminal.input.clear();
        self.terminal.history_at = None;
        self.terminal.open = OpenLine::default();
        self.terminal.parse = Parse::Ground;
        self.terminal.lines.clear();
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

    /// Read the pseudo console forever, appending what arrives.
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
                        this.terminal_feed(&bytes, cx);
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

    /// Keys on the terminal page go to the shell, never to the file list.
    pub(crate) fn terminal_key(
        &mut self,
        key: &str,
        typed: Option<&str>,
        mod_key: bool,
        cx: &mut Context<Self>,
    ) {
        if mod_key && key.eq_ignore_ascii_case("c") {
            self.terminal_send(b"\x03", cx);
            self.terminal.input.clear();
            return;
        }
        if mod_key && key.eq_ignore_ascii_case("l") {
            self.terminal.lines.clear();
            self.terminal.open = OpenLine::default();
            cx.notify();
            return;
        }
        match key {
            "enter" => self.terminal_submit(cx),
            "backspace" => {
                self.terminal.input.pop();
                cx.notify();
            }
            "up" => self.terminal_history(-1, cx),
            "down" => self.terminal_history(1, cx),
            "escape" => {
                self.terminal.input.clear();
                cx.notify();
            }
            _ => {
                if !mod_key {
                    if let Some(text) = typed {
                        self.terminal.input.push_str(text);
                        cx.notify();
                    }
                }
            }
        }
    }

    fn terminal_submit(&mut self, cx: &mut Context<Self>) {
        let command = std::mem::take(&mut self.terminal.input);
        if !command.trim().is_empty() {
            self.terminal.history.push(command.clone());
        }
        self.terminal.history_at = None;
        let mut line = command;
        line.push('\r');
        self.terminal_send(line.as_bytes(), cx);
    }

    fn terminal_history(&mut self, step: i32, cx: &mut Context<Self>) {
        let len = self.terminal.history.len();
        if len == 0 {
            return;
        }
        let last = len - 1;
        let next = match self.terminal.history_at {
            None => (step < 0).then_some(last),
            Some(at) => {
                let moved = at as i32 + step;
                if moved < 0 {
                    Some(0)
                } else if moved as usize > last {
                    None
                } else {
                    Some(moved as usize)
                }
            }
        };
        self.terminal.history_at = next;
        self.terminal.input = next
            .map(|at| self.terminal.history[at].clone())
            .unwrap_or_default();
        cx.notify();
    }

    // ------------------------------------------------------------ ANSI feed

    fn terminal_push(&mut self, byte: u8) {
        let open = &mut self.terminal.open;
        if open.cursor < open.bytes.len() {
            open.bytes[open.cursor] = byte;
            open.colors[open.cursor] = open.color;
        } else {
            open.bytes.push(byte);
            open.colors.push(open.color);
        }
        open.cursor += 1;
    }

    fn terminal_commit_line(&mut self) {
        let open = std::mem::take(&mut self.terminal.open);
        let spans = spans_of(&open.bytes, &open.colors);
        self.terminal.lines.push_back(spans);
        while self.terminal.lines.len() > MAX_LINES {
            self.terminal.lines.pop_front();
        }
    }

    fn terminal_feed(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        for &byte in bytes {
            match self.terminal.parse {
                Parse::Ground => match byte {
                    b'\r' => self.terminal.open.cursor = 0,
                    b'\n' => self.terminal_commit_line(),
                    b'\x08' => {
                        self.terminal.open.cursor = self.terminal.open.cursor.saturating_sub(1);
                    }
                    b'\t' => {
                        for _ in 0..4 {
                            self.terminal_push(b' ');
                        }
                    }
                    0x1b => {
                        self.terminal.parse = Parse::Escape;
                        self.terminal.escape.clear();
                    }
                    0..=0x1f => {}
                    _ => self.terminal_push(byte),
                },
                Parse::Escape => match byte {
                    b'[' => {
                        self.terminal.parse = Parse::Csi;
                        self.terminal.escape.clear();
                    }
                    b']' => {
                        self.terminal.parse = Parse::Osc;
                        self.terminal.escape.clear();
                    }
                    _ => self.terminal.parse = Parse::Ground,
                },
                Parse::Csi => {
                    if (0x40..=0x7e).contains(&byte) {
                        self.terminal_apply_csi(byte, cx);
                        self.terminal.parse = Parse::Ground;
                    } else if self.terminal.escape.len() < 64 {
                        self.terminal.escape.push(byte);
                    } else {
                        self.terminal.parse = Parse::Ground;
                    }
                }
                Parse::Osc => {
                    if byte == 0x07 {
                        self.terminal.parse = Parse::Ground;
                    } else if byte == 0x1b {
                        self.terminal.parse = Parse::OscEscape;
                    }
                }
                Parse::OscEscape => {
                    self.terminal.parse = if byte == b'\\' {
                        Parse::Ground
                    } else {
                        Parse::Osc
                    };
                }
            }
        }
    }

    fn terminal_apply_csi(&mut self, last: u8, cx: &mut Context<Self>) {
        let params = String::from_utf8_lossy(&self.terminal.escape).into_owned();
        match last {
            b'm' => self.terminal_apply_sgr(&params),
            // The pseudo console asks the terminal where the cursor is and
            // what it supports before it draws the prompt; a real terminal
            // answers, and so do we.
            b'n' if params.trim() == "6" => {
                let row = (self.terminal.lines.len() + 1).min(999);
                let column = (self.terminal.open.cursor + 1).min(999);
                self.terminal_send(format!("\x1b[{row};{column}R").as_bytes(), cx);
            }
            b'c' => self.terminal_send(b"\x1b[?1;0c", cx),
            b'K' => {
                let cursor = self.terminal.open.cursor;
                self.terminal.open.bytes.truncate(cursor);
                self.terminal.open.colors.truncate(cursor);
            }
            b'J' if matches!(params.trim(), "2" | "3") => {
                self.terminal.lines.clear();
            }
            _ => {}
        }
    }

    fn terminal_apply_sgr(&mut self, params: &str) {
        let codes: Vec<u32> = params
            .split(';')
            .filter_map(|part| part.parse().ok())
            .collect();
        let codes = if codes.is_empty() { vec![0] } else { codes };
        let mut index = 0;
        while index < codes.len() {
            let code = codes[index];
            match code {
                0 => self.terminal.open.color = 0,
                30..=37 => self.terminal.open.color = ansi_color(code - 30),
                90..=97 => self.terminal.open.color = ansi_color(code - 90 + 8),
                39 => self.terminal.open.color = 0,
                38 => match codes.get(index + 1) {
                    Some(5) => {
                        if let Some(value) = codes.get(index + 2) {
                            self.terminal.open.color = ansi_256(*value);
                            index += 2;
                        }
                    }
                    Some(2) => {
                        if let (Some(r), Some(g), Some(b)) = (
                            codes.get(index + 2),
                            codes.get(index + 3),
                            codes.get(index + 4),
                        ) {
                            self.terminal.open.color = (r << 16) | (g << 8) | b;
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

    // -------------------------------------------------------------- the page

    pub(crate) fn terminal_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let shell = self.terminal.shell;
        let cwd = self.terminal.cwd.clone();
        let error = self.terminal.error.clone();
        let input = self.terminal.input.clone();
        let lines: Vec<Vec<Span>> = self
            .terminal
            .lines
            .iter()
            .skip(self.terminal.lines.len().saturating_sub(DRAWN_LINES))
            .cloned()
            .collect();
        let open = spans_of(&self.terminal.open.bytes, &self.terminal.open.colors);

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
            .text_color(rgb(theme::text_soft()));
        for line in &lines {
            output = output.child(styled_line(line));
        }
        if !open.is_empty() {
            output = output.child(styled_line(&open));
        }
        if let Some(error) = error {
            output = output.child(div().mt_2().text_color(rgb(theme::rose())).child(error));
        }

        let command = div()
            .h(px(34.))
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .border_t_1()
            .border_color(rgba(theme::border_soft()))
            .font_family(theme::MONO_FONT)
            .text_size(px(theme::FONT_META))
            .child(div().text_color(rgb(theme::accent())).child("\u{276f}"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(theme::text()))
                    .child(input),
            )
            .child(div().w(px(7.)).h(px(15.)).bg(rgb(theme::accent())))
            .child(
                div()
                    .text_size(px(theme::FONT_TINY))
                    .text_color(rgb(theme::faint()))
                    .child("Enter runs \u{b7} Ctrl+C interrupts"),
            );

        div()
            .id("terminal-page")
            .size_full()
            .flex()
            .flex_col()
            .child(self.terminal_header(cwd, shell, cx))
            .child(output)
            .child(command)
    }

    fn terminal_header(&mut self, cwd: String, shell: Shell, cx: &mut Context<Self>) -> Div {
        let mut header = div()
            .h(px(theme::HEADER_H))
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .border_b_1()
            .border_color(rgba(theme::border_soft()))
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
        header
            .child(
                ui::icon_button("terminal-clear", icons::TRASH_2, false).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.terminal.lines.clear();
                        this.terminal.open = OpenLine::default();
                        cx.notify();
                    },
                )),
            )
            .child(
                ui::icon_button("terminal-restart", icons::ROTATE_CW, false).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        let cwd = this.terminal.cwd.clone();
                        let shell = this.terminal.shell;
                        this.start_terminal(shell, cwd, cx);
                    },
                )),
            )
            .child(
                ui::icon_button("terminal-close", icons::X, false).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.set_page(AppPage::Explorer, cx);
                    },
                )),
            )
    }
}

/// Colour runs of a half-written line.
fn spans_of(bytes: &[u8], colors: &[u32]) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    let mut start = 0usize;
    let mut color = colors.first().copied().unwrap_or(0);
    for index in 1..=bytes.len() {
        let next = colors.get(index).copied().unwrap_or(color);
        if index == bytes.len() || next != color {
            if index > start {
                spans.push(Span {
                    text: String::from_utf8_lossy(&bytes[start..index]).into_owned(),
                    color,
                });
            }
            start = index;
            color = next;
        }
    }
    spans
}

fn styled_line(line: &[Span]) -> Div {
    let mut text = String::new();
    let mut highlights = Vec::new();
    for span in line {
        let start = text.len();
        text.push_str(&span.text);
        if span.color != 0 && text.len() > start {
            highlights.push((start..text.len(), HighlightStyle::from(rgb(span.color))));
        }
    }
    div()
        .w_full()
        .min_h(px(15.))
        .child(StyledText::new(text).with_highlights(highlights))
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
