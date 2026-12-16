//! Cores no terminal sem lixo: só emite ANSI quando a saída é um terminal que suporta cores.

use std::fmt::Display;
use std::sync::atomic::{AtomicBool, Ordering};

static ON: AtomicBool = AtomicBool::new(true);

pub fn init() {
    use std::io::IsTerminal;
    #[allow(unused_mut)]
    let mut on = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    #[cfg(windows)]
    {
        // ativa o modo VT do console do Windows; se não der, fica sem cores
        on = on && crossterm::ansi_support::supports_ansi();
    }
    ON.store(on, Ordering::Relaxed);
}

pub trait Stylize: Display + Sized {
    fn paint(self, code: &str) -> String {
        if ON.load(Ordering::Relaxed) {
            format!("\x1b[{code}m{self}\x1b[0m")
        } else {
            self.to_string()
        }
    }
    fn bold(self) -> String {
        self.paint("1")
    }
    fn cyan(self) -> String {
        self.paint("96")
    }
    fn dark_grey(self) -> String {
        self.paint("90")
    }
    fn green(self) -> String {
        self.paint("92")
    }
    fn red(self) -> String {
        self.paint("91")
    }
    fn yellow(self) -> String {
        self.paint("93")
    }
    fn magenta(self) -> String {
        self.paint("95")
    }
    fn white(self) -> String {
        self.paint("97")
    }
}

impl<T: Display> Stylize for T {}
