use std::error::Error as StdError;
use std::ffi::c_void;
use std::fmt;
use std::marker::PhantomData;
use std::mem::{MaybeUninit, size_of};
use std::ptr;
use std::rc::Rc;
use std::slice;

pub use ghostty_sys as sys;
pub use sys::{GhosttyKey as Key, GhosttyKeyAction as KeyAction, GhosttyMods as Mods};

pub type Result<T> = std::result::Result<T, Error>;

pub const MODS_SHIFT: Mods = sys::GHOSTTY_MODS_SHIFT as Mods;
pub const MODS_CTRL: Mods = sys::GHOSTTY_MODS_CTRL as Mods;
pub const MODS_ALT: Mods = sys::GHOSTTY_MODS_ALT as Mods;
pub const MODS_SUPER: Mods = sys::GHOSTTY_MODS_SUPER as Mods;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    OutOfMemory,
    InvalidValue,
    OutOfSpace,
    Unknown(i32),
}

impl Error {
    fn from_result(result: sys::GhosttyResult) -> Result<()> {
        match result as i32 {
            0 => Ok(()),
            -1 => Err(Self::OutOfMemory),
            -2 => Err(Self::InvalidValue),
            -3 => Err(Self::OutOfSpace),
            other => Err(Self::Unknown(other)),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfMemory => f.write_str("Ghostty ran out of memory"),
            Self::InvalidValue => f.write_str("Ghostty rejected an invalid value"),
            Self::OutOfSpace => f.write_str("Ghostty needs a larger buffer"),
            Self::Unknown(code) => write!(f, "Ghostty returned an unknown error code: {code}"),
        }
    }
}

impl StdError for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptimizeMode {
    Debug,
    ReleaseSafe,
    ReleaseSmall,
    ReleaseFast,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildInfo {
    pub simd: bool,
    pub kitty_graphics: bool,
    pub tmux_control_mode: bool,
    pub optimize: OptimizeMode,
}

impl BuildInfo {
    pub fn query() -> Result<Self> {
        let simd = query_build_flag(sys::GhosttyBuildInfo::GHOSTTY_BUILD_INFO_SIMD)?;
        let kitty_graphics =
            query_build_flag(sys::GhosttyBuildInfo::GHOSTTY_BUILD_INFO_KITTY_GRAPHICS)?;
        let tmux_control_mode =
            query_build_flag(sys::GhosttyBuildInfo::GHOSTTY_BUILD_INFO_TMUX_CONTROL_MODE)?;
        let optimize = {
            let mut optimize = MaybeUninit::<sys::GhosttyOptimizeMode>::uninit();
            Error::from_result(unsafe {
                sys::ghostty_build_info(
                    sys::GhosttyBuildInfo::GHOSTTY_BUILD_INFO_OPTIMIZE,
                    optimize.as_mut_ptr().cast(),
                )
            })?;
            match unsafe { optimize.assume_init() } {
                sys::GhosttyOptimizeMode::GHOSTTY_OPTIMIZE_DEBUG => OptimizeMode::Debug,
                sys::GhosttyOptimizeMode::GHOSTTY_OPTIMIZE_RELEASE_SAFE => {
                    OptimizeMode::ReleaseSafe
                }
                sys::GhosttyOptimizeMode::GHOSTTY_OPTIMIZE_RELEASE_SMALL => {
                    OptimizeMode::ReleaseSmall
                }
                sys::GhosttyOptimizeMode::GHOSTTY_OPTIMIZE_RELEASE_FAST => {
                    OptimizeMode::ReleaseFast
                }
            }
        };

        Ok(Self {
            simd,
            kitty_graphics,
            tmux_control_mode,
            optimize,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalOptions {
    pub cols: u16,
    pub rows: u16,
    pub max_scrollback: usize,
}

impl Default for TerminalOptions {
    fn default() -> Self {
        Self {
            cols: 80,
            rows: 24,
            max_scrollback: 1_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ResizeOptions {
    pub cell_width_px: u32,
    pub cell_height_px: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalSize {
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorState {
    pub x: u16,
    pub y: u16,
    pub visible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    fn from_raw(raw: sys::GhosttyColorRgb) -> Self {
        Self {
            r: raw.r,
            g: raw.g,
            b: raw.b,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Bar,
    Block,
    Underline,
    HollowBlock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderCursor {
    pub x: u16,
    pub y: u16,
    pub blinking: bool,
    pub wide_tail: bool,
    pub shape: CursorShape,
    pub color: Option<Rgb>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderCell {
    pub text: String,
    pub fg: Rgb,
    pub bg: Option<Rgb>,
    pub bold: bool,
    pub italic: bool,
    pub faint: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub overline: bool,
    pub inverse: bool,
    pub invisible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderSnapshot {
    pub cols: u16,
    pub rows: u16,
    pub background: Rgb,
    pub foreground: Rgb,
    pub cursor: Option<RenderCursor>,
    pub lines: Vec<Vec<RenderCell>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlainTextOptions {
    pub trim: bool,
    pub unwrap: bool,
}

impl Default for PlainTextOptions {
    fn default() -> Self {
        Self {
            trim: true,
            unwrap: false,
        }
    }
}

type WritePtyCallback = Box<dyn FnMut(&[u8]) + 'static>;
type BellCallback = Box<dyn FnMut() + 'static>;
type TitleChangedCallback = Box<dyn FnMut(&str) + 'static>;

#[derive(Default)]
pub struct Callbacks {
    write_pty: Option<WritePtyCallback>,
    bell: Option<BellCallback>,
    title_changed: Option<TitleChangedCallback>,
}

impl Callbacks {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_write_pty<F>(mut self, callback: F) -> Self
    where
        F: FnMut(&[u8]) + 'static,
    {
        self.write_pty = Some(Box::new(callback));
        self
    }

    pub fn on_bell<F>(mut self, callback: F) -> Self
    where
        F: FnMut() + 'static,
    {
        self.bell = Some(Box::new(callback));
        self
    }

    pub fn on_title_changed<F>(mut self, callback: F) -> Self
    where
        F: FnMut(&str) + 'static,
    {
        self.title_changed = Some(Box::new(callback));
        self
    }
}

#[derive(Default)]
struct CallbackState {
    write_pty: Option<WritePtyCallback>,
    bell: Option<BellCallback>,
    title_changed: Option<TitleChangedCallback>,
}

impl From<Callbacks> for CallbackState {
    fn from(value: Callbacks) -> Self {
        Self {
            write_pty: value.write_pty,
            bell: value.bell,
            title_changed: value.title_changed,
        }
    }
}

pub struct Terminal {
    raw: sys::GhosttyTerminal_ptr,
    callback_state: Box<CallbackState>,
    _not_send_or_sync: PhantomData<Rc<()>>,
}

#[derive(Debug, Clone, Copy)]
pub struct KeyInput<'a> {
    pub action: KeyAction,
    pub key: Key,
    pub mods: Mods,
    pub text: Option<&'a str>,
    pub composing: bool,
    pub unshifted_codepoint: Option<u32>,
}

impl<'a> KeyInput<'a> {
    pub fn press(key: Key) -> Self {
        Self {
            action: KeyAction::GHOSTTY_KEY_ACTION_PRESS,
            key,
            mods: 0,
            text: None,
            composing: false,
            unshifted_codepoint: None,
        }
    }

    pub fn repeat(key: Key) -> Self {
        Self {
            action: KeyAction::GHOSTTY_KEY_ACTION_REPEAT,
            ..Self::press(key)
        }
    }

    pub fn with_mods(mut self, mods: Mods) -> Self {
        self.mods = mods;
        self
    }

    pub fn with_text(mut self, text: &'a str) -> Self {
        self.text = Some(text);
        self
    }

    pub fn with_unshifted_codepoint(mut self, codepoint: u32) -> Self {
        self.unshifted_codepoint = Some(codepoint);
        self
    }
}

pub struct KeyEncoder {
    raw: sys::GhosttyKeyEncoder_ptr,
    _not_send_or_sync: PhantomData<Rc<()>>,
}

impl KeyEncoder {
    pub fn new() -> Result<Self> {
        let mut raw = ptr::null_mut();
        Error::from_result(unsafe { sys::ghostty_key_encoder_new(ptr::null(), &mut raw) })?;
        Ok(Self {
            raw,
            _not_send_or_sync: PhantomData,
        })
    }

    pub fn encode_for_terminal(
        &mut self,
        terminal: &Terminal,
        input: KeyInput<'_>,
    ) -> Result<Vec<u8>> {
        unsafe { sys::ghostty_key_encoder_setopt_from_terminal(self.raw, terminal.raw) };

        let mut event = ptr::null_mut();
        Error::from_result(unsafe { sys::ghostty_key_event_new(ptr::null(), &mut event) })?;
        let event = KeyEventHandle { raw: event };

        unsafe {
            sys::ghostty_key_event_set_action(event.raw, input.action);
            sys::ghostty_key_event_set_key(event.raw, input.key);
            sys::ghostty_key_event_set_mods(event.raw, input.mods);
            sys::ghostty_key_event_set_composing(event.raw, input.composing);
        }
        if let Some(text) = input.text {
            unsafe {
                sys::ghostty_key_event_set_utf8(event.raw, text.as_ptr().cast(), text.len());
            }
        }
        if let Some(codepoint) = input.unshifted_codepoint {
            unsafe { sys::ghostty_key_event_set_unshifted_codepoint(event.raw, codepoint) };
        }

        let mut required = 0usize;
        let first = unsafe {
            sys::ghostty_key_encoder_encode(self.raw, event.raw, ptr::null_mut(), 0, &mut required)
        };
        if first == sys::GhosttyResult::GHOSTTY_SUCCESS {
            return Ok(Vec::new());
        }
        if first != sys::GhosttyResult::GHOSTTY_OUT_OF_SPACE {
            Error::from_result(first)?;
            return Ok(Vec::new());
        }

        let mut buffer = vec![0u8; required];
        let mut written = 0usize;
        Error::from_result(unsafe {
            sys::ghostty_key_encoder_encode(
                self.raw,
                event.raw,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut written,
            )
        })?;
        buffer.truncate(written);
        Ok(buffer)
    }
}

impl Drop for KeyEncoder {
    fn drop(&mut self) {
        unsafe { sys::ghostty_key_encoder_free(self.raw) }
    }
}

impl Terminal {
    pub fn new(options: TerminalOptions) -> Result<Self> {
        Self::with_callbacks(options, Callbacks::default())
    }

    pub fn with_callbacks(options: TerminalOptions, callbacks: Callbacks) -> Result<Self> {
        let mut raw = ptr::null_mut();
        Error::from_result(unsafe {
            sys::ghostty_terminal_new(
                ptr::null(),
                &mut raw,
                sys::GhosttyTerminalOptions {
                    cols: options.cols,
                    rows: options.rows,
                    max_scrollback: options.max_scrollback,
                },
            )
        })?;

        let mut terminal = Self {
            raw,
            callback_state: Box::new(callbacks.into()),
            _not_send_or_sync: PhantomData,
        };
        terminal.install_callbacks()?;
        Ok(terminal)
    }

    pub fn size(&self) -> Result<TerminalSize> {
        Ok(TerminalSize {
            cols: self.get_copy(sys::GhosttyTerminalData::GHOSTTY_TERMINAL_DATA_COLS)?,
            rows: self.get_copy(sys::GhosttyTerminalData::GHOSTTY_TERMINAL_DATA_ROWS)?,
        })
    }

    pub fn cursor_state(&self) -> Result<CursorState> {
        Ok(CursorState {
            x: self.get_copy(sys::GhosttyTerminalData::GHOSTTY_TERMINAL_DATA_CURSOR_X)?,
            y: self.get_copy(sys::GhosttyTerminalData::GHOSTTY_TERMINAL_DATA_CURSOR_Y)?,
            visible: self
                .get_copy(sys::GhosttyTerminalData::GHOSTTY_TERMINAL_DATA_CURSOR_VISIBLE)?,
        })
    }

    pub fn resize(&mut self, cols: u16, rows: u16, options: ResizeOptions) -> Result<()> {
        Error::from_result(unsafe {
            sys::ghostty_terminal_resize(
                self.raw,
                cols,
                rows,
                options.cell_width_px,
                options.cell_height_px,
            )
        })
    }

    pub fn write(&mut self, data: &[u8]) {
        unsafe { sys::ghostty_terminal_vt_write(self.raw, data.as_ptr(), data.len()) }
    }

    pub fn write_str(&mut self, data: &str) {
        self.write(data.as_bytes());
    }

    pub fn reset(&mut self) {
        unsafe { sys::ghostty_terminal_reset(self.raw) }
    }

    pub fn title(&self) -> Result<Option<String>> {
        self.get_optional_string(sys::GhosttyTerminalData::GHOSTTY_TERMINAL_DATA_TITLE)
    }

    pub fn pwd(&self) -> Result<Option<String>> {
        self.get_optional_string(sys::GhosttyTerminalData::GHOSTTY_TERMINAL_DATA_PWD)
    }

    pub fn plain_text(&self, options: PlainTextOptions) -> Result<String> {
        self.formatted_text(
            options,
            sys::GhosttyFormatterFormat::GHOSTTY_FORMATTER_FORMAT_PLAIN,
        )
    }

    pub fn vt_text(&self, options: PlainTextOptions) -> Result<String> {
        self.formatted_text(
            options,
            sys::GhosttyFormatterFormat::GHOSTTY_FORMATTER_FORMAT_VT,
        )
    }

    pub fn render_snapshot(&self) -> Result<RenderSnapshot> {
        let render_state = RenderState::new()?;
        Error::from_result(unsafe {
            sys::ghostty_render_state_update(render_state.raw, self.raw)
        })?;

        let cols =
            render_state.get_copy(sys::GhosttyRenderStateData::GHOSTTY_RENDER_STATE_DATA_COLS)?;
        let rows =
            render_state.get_copy(sys::GhosttyRenderStateData::GHOSTTY_RENDER_STATE_DATA_ROWS)?;

        let mut raw_colors = sys::GhosttyRenderStateColors {
            size: size_of::<sys::GhosttyRenderStateColors>(),
            ..Default::default()
        };
        Error::from_result(unsafe {
            sys::ghostty_render_state_colors_get(render_state.raw, &mut raw_colors)
        })?;

        let cursor = if render_state.get_copy::<bool>(
            sys::GhosttyRenderStateData::GHOSTTY_RENDER_STATE_DATA_CURSOR_VISIBLE,
        )? && render_state.get_copy::<bool>(
            sys::GhosttyRenderStateData::GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_HAS_VALUE,
        )? {
            Some(RenderCursor {
                x: render_state.get_copy(
                    sys::GhosttyRenderStateData::GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_X,
                )?,
                y: render_state.get_copy(
                    sys::GhosttyRenderStateData::GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_Y,
                )?,
                blinking: render_state.get_copy(
                    sys::GhosttyRenderStateData::GHOSTTY_RENDER_STATE_DATA_CURSOR_BLINKING,
                )?,
                wide_tail: render_state.get_copy(
                    sys::GhosttyRenderStateData::GHOSTTY_RENDER_STATE_DATA_CURSOR_VIEWPORT_WIDE_TAIL,
                )?,
                shape: match render_state.get_copy(
                    sys::GhosttyRenderStateData::GHOSTTY_RENDER_STATE_DATA_CURSOR_VISUAL_STYLE,
                )? {
                    sys::GhosttyRenderStateCursorVisualStyle::GHOSTTY_RENDER_STATE_CURSOR_VISUAL_STYLE_BAR => CursorShape::Bar,
                    sys::GhosttyRenderStateCursorVisualStyle::GHOSTTY_RENDER_STATE_CURSOR_VISUAL_STYLE_BLOCK => CursorShape::Block,
                    sys::GhosttyRenderStateCursorVisualStyle::GHOSTTY_RENDER_STATE_CURSOR_VISUAL_STYLE_UNDERLINE => CursorShape::Underline,
                    sys::GhosttyRenderStateCursorVisualStyle::GHOSTTY_RENDER_STATE_CURSOR_VISUAL_STYLE_BLOCK_HOLLOW => CursorShape::HollowBlock,
                },
                color: raw_colors
                    .cursor_has_value
                    .then_some(Rgb::from_raw(raw_colors.cursor)),
            })
        } else {
            None
        };

        let mut row_iterator = RenderStateRowIterator::new()?;
        Error::from_result(unsafe {
            sys::ghostty_render_state_get(
                render_state.raw,
                sys::GhosttyRenderStateData::GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR,
                (&mut row_iterator.raw as *mut sys::GhosttyRenderStateRowIterator_ptr).cast(),
            )
        })?;

        let mut row_cells = RenderStateRowCells::new()?;
        let mut lines = Vec::with_capacity(rows as usize);
        while unsafe { sys::ghostty_render_state_row_iterator_next(row_iterator.raw) } {
            Error::from_result(unsafe {
                sys::ghostty_render_state_row_get(
                    row_iterator.raw,
                    sys::GhosttyRenderStateRowData::GHOSTTY_RENDER_STATE_ROW_DATA_CELLS,
                    (&mut row_cells.raw as *mut sys::GhosttyRenderStateRowCells_ptr).cast(),
                )
            })?;

            let mut line = Vec::with_capacity(cols as usize);
            while unsafe { sys::ghostty_render_state_row_cells_next(row_cells.raw) } {
                let grapheme_len = row_cells.get_copy::<u32>(
                    sys::GhosttyRenderStateRowCellsData::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_LEN,
                )?;
                let mut style = sys::GhosttyStyle {
                    size: size_of::<sys::GhosttyStyle>(),
                    ..Default::default()
                };
                Error::from_result(unsafe {
                    sys::ghostty_render_state_row_cells_get(
                        row_cells.raw,
                        sys::GhosttyRenderStateRowCellsData::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE,
                        (&mut style as *mut sys::GhosttyStyle).cast(),
                    )
                })?;

                let mut text = String::new();
                if grapheme_len > 0 {
                    let mut graphemes = vec![0u32; grapheme_len as usize];
                    Error::from_result(unsafe {
                        sys::ghostty_render_state_row_cells_get(
                            row_cells.raw,
                            sys::GhosttyRenderStateRowCellsData::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF,
                            graphemes.as_mut_ptr().cast(),
                        )
                    })?;
                    for grapheme in graphemes {
                        text.push(char::from_u32(grapheme).unwrap_or(char::REPLACEMENT_CHARACTER));
                    }
                }

                let fg = row_cells
                    .try_get_copy::<sys::GhosttyColorRgb>(
                        sys::GhosttyRenderStateRowCellsData::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR,
                    )?
                    .map(Rgb::from_raw)
                    .unwrap_or_else(|| Rgb::from_raw(raw_colors.foreground));
                let bg = row_cells
                    .try_get_copy::<sys::GhosttyColorRgb>(
                        sys::GhosttyRenderStateRowCellsData::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR,
                    )?
                    .map(Rgb::from_raw);

                line.push(RenderCell {
                    text,
                    fg,
                    bg,
                    bold: style.bold,
                    italic: style.italic,
                    faint: style.faint,
                    underline: style.underline != 0,
                    strikethrough: style.strikethrough,
                    overline: style.overline,
                    inverse: style.inverse,
                    invisible: style.invisible,
                });
            }

            while line.len() < cols as usize {
                line.push(RenderCell {
                    text: String::new(),
                    fg: Rgb::from_raw(raw_colors.foreground),
                    bg: None,
                    bold: false,
                    italic: false,
                    faint: false,
                    underline: false,
                    strikethrough: false,
                    overline: false,
                    inverse: false,
                    invisible: false,
                });
            }

            lines.push(line);
        }

        while lines.len() < rows as usize {
            lines.push(
                (0..cols)
                    .map(|_| RenderCell {
                        text: String::new(),
                        fg: Rgb::from_raw(raw_colors.foreground),
                        bg: None,
                        bold: false,
                        italic: false,
                        faint: false,
                        underline: false,
                        strikethrough: false,
                        overline: false,
                        inverse: false,
                        invisible: false,
                    })
                    .collect(),
            );
        }

        Ok(RenderSnapshot {
            cols,
            rows,
            background: Rgb::from_raw(raw_colors.background),
            foreground: Rgb::from_raw(raw_colors.foreground),
            cursor,
            lines,
        })
    }

    fn install_callbacks(&mut self) -> Result<()> {
        let userdata = self.callback_state.as_mut() as *mut CallbackState as *const c_void;
        self.set_option(
            sys::GhosttyTerminalOption::GHOSTTY_TERMINAL_OPT_USERDATA,
            userdata,
        )?;

        self.set_callback(
            sys::GhosttyTerminalOption::GHOSTTY_TERMINAL_OPT_WRITE_PTY,
            self.callback_state
                .write_pty
                .as_ref()
                .map(|_| write_pty_trampoline as *const c_void),
        )?;
        self.set_callback(
            sys::GhosttyTerminalOption::GHOSTTY_TERMINAL_OPT_BELL,
            self.callback_state
                .bell
                .as_ref()
                .map(|_| bell_trampoline as *const c_void),
        )?;
        self.set_callback(
            sys::GhosttyTerminalOption::GHOSTTY_TERMINAL_OPT_TITLE_CHANGED,
            self.callback_state
                .title_changed
                .as_ref()
                .map(|_| title_changed_trampoline as *const c_void),
        )?;

        Ok(())
    }

    fn set_callback(
        &self,
        option: sys::GhosttyTerminalOption,
        callback: Option<*const c_void>,
    ) -> Result<()> {
        self.set_option(option, callback.unwrap_or(ptr::null()))
    }

    fn set_option(&self, option: sys::GhosttyTerminalOption, value: *const c_void) -> Result<()> {
        Error::from_result(unsafe { sys::ghostty_terminal_set(self.raw, option, value) })
    }

    fn get_copy<T: Copy>(&self, data: sys::GhosttyTerminalData) -> Result<T> {
        let mut value = MaybeUninit::<T>::uninit();
        Error::from_result(unsafe {
            sys::ghostty_terminal_get(self.raw, data, value.as_mut_ptr().cast())
        })?;
        Ok(unsafe { value.assume_init() })
    }

    fn get_optional_string(&self, data: sys::GhosttyTerminalData) -> Result<Option<String>> {
        let raw: sys::GhosttyString = self.get_copy(data)?;
        Ok(optional_string_from_raw(raw))
    }

    fn formatted_text(
        &self,
        options: PlainTextOptions,
        format: sys::GhosttyFormatterFormat,
    ) -> Result<String> {
        let formatter = Formatter::new(self.raw, options, format)?;
        let mut ptr = ptr::null_mut();
        let mut len = 0usize;
        Error::from_result(unsafe {
            sys::ghostty_formatter_format_alloc(formatter.raw, ptr::null(), &mut ptr, &mut len)
        })?;
        let output = owned_string_from_raw(ptr, len);
        unsafe { sys::ghostty_free(ptr::null(), ptr, len) };
        Ok(output)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        unsafe { sys::ghostty_terminal_free(self.raw) }
    }
}

struct KeyEventHandle {
    raw: sys::GhosttyKeyEvent_ptr,
}

impl Drop for KeyEventHandle {
    fn drop(&mut self) {
        unsafe { sys::ghostty_key_event_free(self.raw) }
    }
}

struct Formatter {
    raw: sys::GhosttyFormatter_ptr,
}

struct RenderState {
    raw: sys::GhosttyRenderState_ptr,
}

impl RenderState {
    fn new() -> Result<Self> {
        let mut raw = ptr::null_mut();
        Error::from_result(unsafe { sys::ghostty_render_state_new(ptr::null(), &mut raw) })?;
        Ok(Self { raw })
    }

    fn get_copy<T: Copy>(&self, data: sys::GhosttyRenderStateData) -> Result<T> {
        let mut value = MaybeUninit::<T>::uninit();
        Error::from_result(unsafe {
            sys::ghostty_render_state_get(self.raw, data, value.as_mut_ptr().cast())
        })?;
        Ok(unsafe { value.assume_init() })
    }
}

impl Drop for RenderState {
    fn drop(&mut self) {
        unsafe { sys::ghostty_render_state_free(self.raw) }
    }
}

struct RenderStateRowIterator {
    raw: sys::GhosttyRenderStateRowIterator_ptr,
}

impl RenderStateRowIterator {
    fn new() -> Result<Self> {
        let mut raw = ptr::null_mut();
        Error::from_result(unsafe {
            sys::ghostty_render_state_row_iterator_new(ptr::null(), &mut raw)
        })?;
        Ok(Self { raw })
    }
}

impl Drop for RenderStateRowIterator {
    fn drop(&mut self) {
        unsafe { sys::ghostty_render_state_row_iterator_free(self.raw) }
    }
}

struct RenderStateRowCells {
    raw: sys::GhosttyRenderStateRowCells_ptr,
}

impl RenderStateRowCells {
    fn new() -> Result<Self> {
        let mut raw = ptr::null_mut();
        Error::from_result(unsafe {
            sys::ghostty_render_state_row_cells_new(ptr::null(), &mut raw)
        })?;
        Ok(Self { raw })
    }

    fn get_copy<T: Copy>(&self, data: sys::GhosttyRenderStateRowCellsData) -> Result<T> {
        let mut value = MaybeUninit::<T>::uninit();
        Error::from_result(unsafe {
            sys::ghostty_render_state_row_cells_get(self.raw, data, value.as_mut_ptr().cast())
        })?;
        Ok(unsafe { value.assume_init() })
    }

    fn try_get_copy<T: Copy>(
        &self,
        data: sys::GhosttyRenderStateRowCellsData,
    ) -> Result<Option<T>> {
        let mut value = MaybeUninit::<T>::uninit();
        let result = unsafe {
            sys::ghostty_render_state_row_cells_get(self.raw, data, value.as_mut_ptr().cast())
        };
        match result {
            sys::GhosttyResult::GHOSTTY_SUCCESS => Ok(Some(unsafe { value.assume_init() })),
            sys::GhosttyResult::GHOSTTY_INVALID_VALUE => Ok(None),
            other => {
                Error::from_result(other)?;
                Ok(None)
            }
        }
    }
}

impl Drop for RenderStateRowCells {
    fn drop(&mut self) {
        unsafe { sys::ghostty_render_state_row_cells_free(self.raw) }
    }
}

impl Formatter {
    fn new(
        terminal: sys::GhosttyTerminal_ptr,
        options: PlainTextOptions,
        format: sys::GhosttyFormatterFormat,
    ) -> Result<Self> {
        let mut raw = ptr::null_mut();
        let formatter_options = sys::GhosttyFormatterTerminalOptions {
            size: size_of::<sys::GhosttyFormatterTerminalOptions>(),
            emit: format,
            unwrap: options.unwrap,
            trim: options.trim,
            ..Default::default()
        };
        Error::from_result(unsafe {
            sys::ghostty_formatter_terminal_new(ptr::null(), &mut raw, terminal, formatter_options)
        })?;
        Ok(Self { raw })
    }
}

impl Drop for Formatter {
    fn drop(&mut self) {
        unsafe { sys::ghostty_formatter_free(self.raw) }
    }
}

fn query_build_flag(info: sys::GhosttyBuildInfo) -> Result<bool> {
    let mut value = false;
    Error::from_result(unsafe { sys::ghostty_build_info(info, (&mut value as *mut bool).cast()) })?;
    Ok(value)
}

fn optional_string_from_raw(raw: sys::GhosttyString) -> Option<String> {
    if raw.ptr.is_null() || raw.len == 0 {
        return None;
    }

    Some(owned_string_from_raw(raw.ptr.cast_mut(), raw.len))
}

fn owned_string_from_raw(ptr: *mut u8, len: usize) -> String {
    if ptr.is_null() || len == 0 {
        return String::new();
    }

    let bytes = unsafe { slice::from_raw_parts(ptr.cast_const(), len) };
    String::from_utf8_lossy(bytes).into_owned()
}

unsafe fn callback_state<'a>(userdata: *mut c_void) -> Option<&'a mut CallbackState> {
    if userdata.is_null() {
        None
    } else {
        Some(unsafe { &mut *userdata.cast::<CallbackState>() })
    }
}

unsafe extern "C" fn write_pty_trampoline(
    _terminal: sys::GhosttyTerminal_ptr,
    userdata: *mut c_void,
    data: *const u8,
    len: usize,
) {
    let Some(state) = (unsafe { callback_state(userdata) }) else {
        return;
    };
    let Some(callback) = state.write_pty.as_mut() else {
        return;
    };
    let bytes = unsafe { slice::from_raw_parts(data, len) };
    callback(bytes);
}

unsafe extern "C" fn bell_trampoline(_terminal: sys::GhosttyTerminal_ptr, userdata: *mut c_void) {
    let Some(state) = (unsafe { callback_state(userdata) }) else {
        return;
    };
    let Some(callback) = state.bell.as_mut() else {
        return;
    };
    callback();
}

unsafe extern "C" fn title_changed_trampoline(
    terminal: sys::GhosttyTerminal_ptr,
    userdata: *mut c_void,
) {
    let Some(state) = (unsafe { callback_state(userdata) }) else {
        return;
    };
    let Some(callback) = state.title_changed.as_mut() else {
        return;
    };

    let mut title = MaybeUninit::<sys::GhosttyString>::uninit();
    let result = unsafe {
        sys::ghostty_terminal_get(
            terminal,
            sys::GhosttyTerminalData::GHOSTTY_TERMINAL_DATA_TITLE,
            title.as_mut_ptr().cast(),
        )
    };
    if result != sys::GhosttyResult::GHOSTTY_SUCCESS {
        return;
    }

    let title = optional_string_from_raw(unsafe { title.assume_init() }).unwrap_or_default();
    callback(&title);
}
