use std::cell::RefCell;
use std::error::Error;
use std::rc::Rc;

use ghostty::{BuildInfo, Callbacks, PlainTextOptions, Terminal, TerminalOptions};

fn main() -> Result<(), Box<dyn Error>> {
    let build = BuildInfo::query()?;
    println!(
        "libghostty-vt build: simd={} kitty_graphics={} tmux_control_mode={} optimize={:?}",
        build.simd, build.kitty_graphics, build.tmux_control_mode, build.optimize
    );

    let bell_count = Rc::new(RefCell::new(0usize));
    let pty_writes = Rc::new(RefCell::new(Vec::<u8>::new()));
    let title = Rc::new(RefCell::new(String::new()));

    let mut terminal = Terminal::with_callbacks(
        TerminalOptions {
            cols: 80,
            rows: 24,
            max_scrollback: 0,
        },
        Callbacks::new()
            .on_bell({
                let bell_count = Rc::clone(&bell_count);
                move || *bell_count.borrow_mut() += 1
            })
            .on_write_pty({
                let pty_writes = Rc::clone(&pty_writes);
                move |bytes| pty_writes.borrow_mut().extend_from_slice(bytes)
            })
            .on_title_changed({
                let title = Rc::clone(&title);
                move |next| {
                    let mut title = title.borrow_mut();
                    title.clear();
                    title.push_str(next);
                }
            }),
    )?;

    terminal.write_str("Line 1: Hello from Rust!\r\n");
    terminal.write_str("Line 2: \x1b[1mBold\x1b[0m and \x1b[4mUnderline\x1b[0m\r\n");
    terminal.write_str("\x07");
    terminal.write_str("\x1b]2;rust-libghosty\x1b\\");
    terminal.write_str("\x1b[?7$p");

    let formatted = terminal.plain_text(PlainTextOptions::default())?;
    let size = terminal.size()?;

    println!("terminal size: {}x{}", size.cols, size.rows);
    println!("bells observed: {}", *bell_count.borrow());
    println!("title callback: {}", title.borrow().as_str());
    println!(
        "pty response bytes: {}",
        String::from_utf8_lossy(&pty_writes.borrow())
    );
    println!("formatted output:\n{formatted}");

    Ok(())
}
