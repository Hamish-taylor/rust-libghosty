use std::env;
use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use anyhow::{Context, Result};
use eframe::egui::{self, Align2, Color32, FontId, Key, RichText, Stroke, Vec2};
use eframe::{App, Frame, NativeOptions};
use ghostty::{
    Callbacks, CursorShape, KeyEncoder, KeyInput, MODS_ALT, MODS_CTRL, MODS_SHIFT, MODS_SUPER,
    RenderCell, RenderSnapshot, Rgb, Terminal, TerminalOptions,
};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};

const FONT_SIZE: f32 = 16.0;
const CONTENT_PADDING_X: f32 = 8.0;
const CONTENT_PADDING_Y: f32 = 6.0;

fn main() -> Result<()> {
    let native_options = NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(Vec2::new(980.0, 620.0))
            .with_title("Ghostty VT GUI Demo"),
        ..Default::default()
    };

    let terminal_app = TerminalApp::new()?;
    eframe::run_native(
        "Ghostty VT GUI Demo",
        native_options,
        Box::new(move |_cc| Ok(Box::new(terminal_app))),
    )
    .map_err(|error| anyhow::anyhow!(error.to_string()))
}

struct TerminalApp {
    terminal: Terminal,
    key_encoder: KeyEncoder,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    output_rx: Receiver<Vec<u8>>,
    screen: RenderSnapshot,
    status: String,
    cols: u16,
    rows: u16,
    last_title: String,
}

impl TerminalApp {
    fn new() -> Result<Self> {
        let cols = 100u16;
        let rows = 32u16;
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("failed to create PTY")?;

        let shell = env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_owned());
        let mut command = CommandBuilder::new(shell);
        command.arg("-l");
        command.env("TERM", "xterm-256color");

        let child = pair
            .slave
            .spawn_command(command)
            .context("failed to spawn shell")?;

        let mut reader = pair
            .master
            .try_clone_reader()
            .context("failed to clone PTY reader")?;
        let writer = pair
            .master
            .take_writer()
            .context("failed to take PTY writer")?;

        let (output_tx, output_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(read) => {
                        if output_tx.send(buffer[..read].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });

        let terminal = Terminal::with_callbacks(
            TerminalOptions {
                cols,
                rows,
                max_scrollback: 10_000,
            },
            Callbacks::new(),
        )?;
        let screen = terminal.render_snapshot()?;

        Ok(Self {
            terminal,
            key_encoder: KeyEncoder::new()?,
            master: pair.master,
            writer,
            child,
            output_rx,
            screen,
            status: String::new(),
            cols,
            rows,
            last_title: String::new(),
        })
    }

    fn refresh_screen(&mut self) {
        match self.terminal.render_snapshot() {
            Ok(snapshot) => {
                self.screen = snapshot;
                self.status.clear();
            }
            Err(error) => self.status = format!("render error: {error}"),
        }

        match self.terminal.title() {
            Ok(Some(title)) => self.last_title = title,
            Ok(None) => self.last_title.clear(),
            Err(error) => self.status = format!("title error: {error}"),
        }
    }

    fn drain_output(&mut self) {
        let mut dirty = false;
        while let Ok(chunk) = self.output_rx.try_recv() {
            self.terminal.write(&chunk);
            dirty = true;
        }
        if dirty {
            self.refresh_screen();
        }
    }

    fn resize_if_needed(&mut self, size: Vec2, cell_size: Vec2) {
        let usable_width = (size.x - CONTENT_PADDING_X * 2.0).max(cell_size.x);
        let usable_height = (size.y - CONTENT_PADDING_Y * 2.0).max(cell_size.y);
        let cols = (usable_width / cell_size.x).floor().max(1.0) as u16;
        let rows = (usable_height / cell_size.y).floor().max(1.0) as u16;
        if cols == self.cols && rows == self.rows {
            return;
        }

        if let Err(error) = self.terminal.resize(cols, rows, Default::default()) {
            self.status = format!("terminal resize failed: {error}");
            return;
        }
        if let Err(error) = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        }) {
            self.status = format!("pty resize failed: {error}");
            return;
        }

        self.cols = cols;
        self.rows = rows;
        self.refresh_screen();
    }

    fn write_pty(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }

        if let Err(error) = self
            .writer
            .write_all(bytes)
            .and_then(|_| self.writer.flush())
        {
            self.status = format!("write failed: {error}");
        }
    }

    fn handle_key_event(
        &mut self,
        key: Key,
        pressed: bool,
        repeat: bool,
        modifiers: egui::Modifiers,
    ) {
        if !pressed {
            return;
        }

        let Some(ghostty_key) = map_key(key) else {
            return;
        };

        let action = if repeat {
            ghostty::KeyAction::GHOSTTY_KEY_ACTION_REPEAT
        } else {
            ghostty::KeyAction::GHOSTTY_KEY_ACTION_PRESS
        };

        let input = KeyInput {
            action,
            key: ghostty_key,
            mods: ghostty_modifiers(modifiers),
            text: None,
            composing: false,
            unshifted_codepoint: None,
        };

        match self.key_encoder.encode_for_terminal(&self.terminal, input) {
            Ok(bytes) => self.write_pty(&bytes),
            Err(error) => self.status = format!("key encoding failed: {error}"),
        }
    }

    fn handle_text_event(&mut self, text: &str) {
        if text.is_empty() || text.chars().all(char::is_control) {
            return;
        }
        self.write_pty(text.as_bytes());
    }
}

impl App for TerminalApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut Frame) {
        self.drain_output();

        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(11, 14, 18);
        visuals.override_text_color = Some(Color32::from_rgb(225, 232, 238));
        visuals.extreme_bg_color = Color32::from_rgb(17, 22, 28);
        visuals.faint_bg_color = Color32::from_rgb(17, 22, 28);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(17, 22, 28);
        visuals.widgets.active.bg_fill = Color32::from_rgb(17, 22, 28);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(17, 22, 28);
        ctx.set_visuals(visuals);

        let title = if self.last_title.is_empty() {
            "Ghostty VT GUI Demo".to_owned()
        } else {
            format!("{} - Ghostty VT GUI Demo", self.last_title)
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));

        let events = ctx.input(|input| input.events.clone());
        for event in events {
            match event {
                egui::Event::Text(text) => self.handle_text_event(&text),
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    modifiers,
                    ..
                } => self.handle_key_event(key, pressed, repeat, modifiers),
                _ => {}
            }
        }

        egui::TopBottomPanel::top("header")
            .resizable(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Ghostty VT PTY Demo")
                            .monospace()
                            .color(Color32::from_rgb(129, 225, 161)),
                    );
                    ui.separator();
                    ui.label(format!("{}x{}", self.cols, self.rows));
                    if !self.status.is_empty() {
                        ui.separator();
                        ui.label(
                            RichText::new(&self.status)
                                .monospace()
                                .color(Color32::from_rgb(255, 181, 107)),
                        );
                    }
                });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            let cell_size = measure_cell_size(ctx);
            self.resize_if_needed(ui.available_size(), cell_size);
            let blink_on = (ctx.input(|input| input.time) * 2.0) as i64 % 2 == 0;
            let (viewport_rect, _) =
                ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
            ui.painter()
                .rect_filled(viewport_rect, 0.0, color32(self.screen.background));
            paint_screen(ui, viewport_rect, &self.screen, cell_size);
            paint_cursor(ui, viewport_rect, &self.screen, cell_size, blink_on);
        });

        ctx.request_repaint_after(Duration::from_millis(16));
    }
}

impl Drop for TerminalApp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn map_key(key: Key) -> Option<ghostty::Key> {
    Some(match key {
        Key::ArrowDown => ghostty::Key::GHOSTTY_KEY_ARROW_DOWN,
        Key::ArrowLeft => ghostty::Key::GHOSTTY_KEY_ARROW_LEFT,
        Key::ArrowRight => ghostty::Key::GHOSTTY_KEY_ARROW_RIGHT,
        Key::ArrowUp => ghostty::Key::GHOSTTY_KEY_ARROW_UP,
        Key::Backspace => ghostty::Key::GHOSTTY_KEY_BACKSPACE,
        Key::Delete => ghostty::Key::GHOSTTY_KEY_DELETE,
        Key::End => ghostty::Key::GHOSTTY_KEY_END,
        Key::Enter => ghostty::Key::GHOSTTY_KEY_ENTER,
        Key::Escape => ghostty::Key::GHOSTTY_KEY_ESCAPE,
        Key::Home => ghostty::Key::GHOSTTY_KEY_HOME,
        Key::Insert => ghostty::Key::GHOSTTY_KEY_INSERT,
        Key::PageDown => ghostty::Key::GHOSTTY_KEY_PAGE_DOWN,
        Key::PageUp => ghostty::Key::GHOSTTY_KEY_PAGE_UP,
        Key::Tab => ghostty::Key::GHOSTTY_KEY_TAB,
        Key::Space => ghostty::Key::GHOSTTY_KEY_SPACE,
        Key::A => ghostty::Key::GHOSTTY_KEY_A,
        Key::B => ghostty::Key::GHOSTTY_KEY_B,
        Key::C => ghostty::Key::GHOSTTY_KEY_C,
        Key::D => ghostty::Key::GHOSTTY_KEY_D,
        Key::E => ghostty::Key::GHOSTTY_KEY_E,
        Key::F => ghostty::Key::GHOSTTY_KEY_F,
        Key::G => ghostty::Key::GHOSTTY_KEY_G,
        Key::H => ghostty::Key::GHOSTTY_KEY_H,
        Key::I => ghostty::Key::GHOSTTY_KEY_I,
        Key::J => ghostty::Key::GHOSTTY_KEY_J,
        Key::K => ghostty::Key::GHOSTTY_KEY_K,
        Key::L => ghostty::Key::GHOSTTY_KEY_L,
        Key::M => ghostty::Key::GHOSTTY_KEY_M,
        Key::N => ghostty::Key::GHOSTTY_KEY_N,
        Key::O => ghostty::Key::GHOSTTY_KEY_O,
        Key::P => ghostty::Key::GHOSTTY_KEY_P,
        Key::Q => ghostty::Key::GHOSTTY_KEY_Q,
        Key::R => ghostty::Key::GHOSTTY_KEY_R,
        Key::S => ghostty::Key::GHOSTTY_KEY_S,
        Key::T => ghostty::Key::GHOSTTY_KEY_T,
        Key::U => ghostty::Key::GHOSTTY_KEY_U,
        Key::V => ghostty::Key::GHOSTTY_KEY_V,
        Key::W => ghostty::Key::GHOSTTY_KEY_W,
        Key::X => ghostty::Key::GHOSTTY_KEY_X,
        Key::Y => ghostty::Key::GHOSTTY_KEY_Y,
        Key::Z => ghostty::Key::GHOSTTY_KEY_Z,
        Key::Num0 => ghostty::Key::GHOSTTY_KEY_DIGIT_0,
        Key::Num1 => ghostty::Key::GHOSTTY_KEY_DIGIT_1,
        Key::Num2 => ghostty::Key::GHOSTTY_KEY_DIGIT_2,
        Key::Num3 => ghostty::Key::GHOSTTY_KEY_DIGIT_3,
        Key::Num4 => ghostty::Key::GHOSTTY_KEY_DIGIT_4,
        Key::Num5 => ghostty::Key::GHOSTTY_KEY_DIGIT_5,
        Key::Num6 => ghostty::Key::GHOSTTY_KEY_DIGIT_6,
        Key::Num7 => ghostty::Key::GHOSTTY_KEY_DIGIT_7,
        Key::Num8 => ghostty::Key::GHOSTTY_KEY_DIGIT_8,
        Key::Num9 => ghostty::Key::GHOSTTY_KEY_DIGIT_9,
        _ => return None,
    })
}

fn ghostty_modifiers(modifiers: egui::Modifiers) -> ghostty::Mods {
    let mut value = 0;
    if modifiers.shift {
        value |= MODS_SHIFT;
    }
    if modifiers.ctrl {
        value |= MODS_CTRL;
    }
    if modifiers.alt {
        value |= MODS_ALT;
    }
    if modifiers.command {
        value |= MODS_SUPER;
    }
    value
}

fn paint_cursor(
    ui: &egui::Ui,
    viewport_rect: egui::Rect,
    screen: &RenderSnapshot,
    cell_size: Vec2,
    blink_on: bool,
) {
    let Some(cursor) = screen.cursor else {
        return;
    };
    if cursor.blinking && !blink_on {
        return;
    }

    if screen.cols == 0 || screen.rows == 0 {
        return;
    }

    let x = usize::from(cursor.x).min(screen.cols.saturating_sub(1) as usize);
    let y = usize::from(cursor.y).min(screen.rows.saturating_sub(1) as usize);
    let rect = cell_rect(viewport_rect, x, y, cell_size);
    let cursor_color = color32(cursor.color.unwrap_or(screen.foreground));

    match cursor.shape {
        CursorShape::Bar => {
            let bar = egui::Rect::from_min_size(
                rect.min + egui::vec2(0.0, 1.0),
                Vec2::new(2.0, (rect.height() - 2.0).max(1.0)),
            );
            ui.painter().rect_filled(bar, 0.0, cursor_color);
        }
        CursorShape::Underline => {
            let underline = egui::Rect::from_min_size(
                egui::pos2(rect.min.x, rect.max.y - 2.0),
                Vec2::new(rect.width(), 2.0),
            );
            ui.painter().rect_filled(underline, 0.0, cursor_color);
        }
        CursorShape::HollowBlock => {
            ui.painter().rect_stroke(
                rect.shrink(0.5),
                0.0,
                Stroke::new(1.0, cursor_color),
                egui::StrokeKind::Inside,
            );
        }
        CursorShape::Block => {
            ui.painter().rect_filled(
                rect,
                0.0,
                Color32::from_rgba_unmultiplied(
                    cursor_color.r(),
                    cursor_color.g(),
                    cursor_color.b(),
                    96,
                ),
            );
        }
    }
}

fn brighten(color: Color32) -> Color32 {
    Color32::from_rgb(
        color.r().saturating_add(24),
        color.g().saturating_add(24),
        color.b().saturating_add(24),
    )
}

fn measure_cell_size(ctx: &egui::Context) -> Vec2 {
    let font_id = FontId::monospace(FONT_SIZE);
    ctx.fonts_mut(|fonts| {
        let galley = fonts.layout_no_wrap("W".to_owned(), font_id.clone(), Color32::WHITE);
        let width = galley.size().x.max(1.0);
        let height = fonts.row_height(&font_id).max(1.0);
        Vec2::new(width, height)
    })
}

fn paint_screen(
    ui: &egui::Ui,
    viewport_rect: egui::Rect,
    screen: &RenderSnapshot,
    cell_size: Vec2,
) {
    let font_id = FontId::monospace(FONT_SIZE);
    for (row_index, line) in screen.lines.iter().enumerate().take(screen.rows as usize) {
        for (col_index, cell) in line.iter().enumerate().take(screen.cols as usize) {
            let rect = cell_rect(viewport_rect, col_index, row_index, cell_size);
            paint_cell(ui, rect, &font_id, screen, cell);
        }
    }
}

fn paint_cell(
    ui: &egui::Ui,
    rect: egui::Rect,
    font_id: &FontId,
    screen: &RenderSnapshot,
    cell: &RenderCell,
) {
    let (fg, bg) = resolved_colors(screen, cell);
    if bg != color32(screen.background) {
        ui.painter().rect_filled(rect, 0.0, bg);
    }

    if !cell.text.is_empty() && !cell.invisible {
        let text_color = if cell.faint { dim(fg) } else { fg };
        let text_color = if cell.bold {
            brighten(text_color)
        } else {
            text_color
        };
        ui.painter().text(
            rect.min,
            Align2::LEFT_TOP,
            &cell.text,
            font_id.clone(),
            text_color,
        );

        if cell.underline {
            let y = rect.max.y - 2.0;
            ui.painter().line_segment(
                [egui::pos2(rect.min.x, y), egui::pos2(rect.max.x, y)],
                Stroke::new(1.0, text_color),
            );
        }
        if cell.strikethrough {
            let y = rect.center().y;
            ui.painter().line_segment(
                [egui::pos2(rect.min.x, y), egui::pos2(rect.max.x, y)],
                Stroke::new(1.0, text_color),
            );
        }
        if cell.overline {
            let y = rect.min.y + 1.0;
            ui.painter().line_segment(
                [egui::pos2(rect.min.x, y), egui::pos2(rect.max.x, y)],
                Stroke::new(1.0, text_color),
            );
        }
    }
}

fn resolved_colors(screen: &RenderSnapshot, cell: &RenderCell) -> (Color32, Color32) {
    let default_fg = color32(screen.foreground);
    let default_bg = color32(screen.background);
    let mut fg = color32(cell.fg);
    let mut bg = cell.bg.map(color32).unwrap_or(default_bg);
    if cell.inverse {
        std::mem::swap(&mut fg, &mut bg);
    }
    if cell.bg.is_none() && !cell.inverse {
        bg = default_bg;
    }
    if cell.text.is_empty() && cell.bg.is_none() {
        fg = default_fg;
    }
    (fg, bg)
}

fn color32(color: Rgb) -> Color32 {
    Color32::from_rgb(color.r, color.g, color.b)
}

fn dim(color: Color32) -> Color32 {
    Color32::from_rgb(color.r() / 2, color.g() / 2, color.b() / 2)
}

fn cell_rect(viewport_rect: egui::Rect, x: usize, y: usize, cell_size: Vec2) -> egui::Rect {
    egui::Rect::from_min_size(
        viewport_rect.min
            + egui::vec2(
                CONTENT_PADDING_X + x as f32 * cell_size.x,
                CONTENT_PADDING_Y + y as f32 * cell_size.y,
            ),
        cell_size,
    )
}
