//! What a call prints, and text made safe to print to a terminal.

use std::cell::Cell;
use std::env;
use std::io::{self, IsTerminal, Write};

use anstyle::{AnsiColor, Reset, Style};
use anstyle_parse::{Params, Parser, Perform};

const VERB: Style = AnsiColor::BrightGreen.on_default().bold();
const STATUS_VERB: Style = AnsiColor::BrightCyan.on_default().bold();
const ERASE_LINE: &str = "\r\u{1b}[K";
const STATUS_LIMIT: usize = 60;

thread_local! {
    static VERBOSE: Cell<bool> = const { Cell::new(false) };
    static STATUS: Cell<Status> = const { Cell::new(Status::Allowed) };
}

/// The state of the temporary status line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    /// Nothing is printed yet.
    Allowed,
    /// The status line is the only thing printed.
    Visible,
    /// Something else is printed.
    Over,
}

/// Sets whether the call prints the whole output, as `-v` asks.
pub(crate) fn set_verbose(verbose: bool) {
    VERBOSE.set(verbose);
}

/// Whether the call prints the whole output.
pub(crate) fn verbose() -> bool {
    VERBOSE.get()
}

/// Prints `text` to standard output, with its control characters escaped.
pub(crate) fn print(text: &str) {
    end_status();
    write(io::stdout(), &format!("{}\n", printable(text)));
}

/// Prints `text` to standard error. Colors stay when it is a terminal; other
/// control characters and sequences are removed.
pub(crate) fn line(text: &str) {
    end_status();
    write(anstream::stderr(), &format!("{}\n", only_colors(text)));
}

/// Prints a note when the call prints the whole output.
pub(crate) fn note(text: &str) {
    if verbose() {
        line(&format!("note: {}", printable(text)));
    }
}

/// Prints a warning.
pub(crate) fn warning(text: &str) {
    line(&format!("warning: {}", printable(text)));
}

/// Prints the error that ends the call.
pub(crate) fn error(error: &anyhow::Error) {
    line(&format!("Error: {error:?}"));
}

/// Prints `text` after `verb`, as cargo prints what it does.
pub(crate) fn announce(verb: &str, text: &str) {
    line(&format!("{VERB}{verb:>12}{VERB:#} {}", printable(text)));
}

/// Says that the call waits for another process that builds `name`.
pub(crate) fn waiting_for_build(name: &str) {
    announce("Blocking", &format!("waiting for another build of {name}"));
}

/// Shows what the call does in a temporary line, as long as nothing else is
/// printed. It is written only to a terminal, and never with `-v`.
pub(crate) fn status(verb: &str, text: &str) {
    if STATUS.get() == Status::Over || verbose() || !takes_status() {
        return;
    }

    let text: String = printable(text).chars().take(STATUS_LIMIT).collect();

    write(io::stderr(), ERASE_LINE);
    write(
        anstream::stderr(),
        &format!("{STATUS_VERB}{verb:>12}{STATUS_VERB:#} {text}"),
    );
    STATUS.set(Status::Visible);
}

/// Removes the temporary line.
pub(crate) fn clear_status() {
    if STATUS.get() == Status::Visible {
        write(io::stderr(), ERASE_LINE);
        STATUS.set(Status::Allowed);
    }
}

// The reader may be gone, as in `2>&1 | head`; the call goes on without it.
fn write(mut stream: impl Write, text: &str) {
    let _ = stream.write_all(text.as_bytes());
}

fn end_status() {
    clear_status();
    STATUS.set(Status::Over);
}

fn takes_status() -> bool {
    io::stderr().is_terminal() && env::var_os("TERM").is_some_and(|term| term != "dumb")
}

/// Text with its control characters escaped, safe to print to a terminal.
pub(crate) fn printable(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() {
                c.escape_default().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// `text` without control characters, except for line breaks, tabs and the
/// escape sequences that set colors. A sequence ends at the latest with its
/// line, and a line that sets a color ends with a reset.
fn only_colors(text: &str) -> String {
    let lines: Vec<String> = text.split('\n').map(ColoredLine::read).collect();

    lines.join("\n")
}

/// What is kept of one line.
#[derive(Default)]
struct ColoredLine {
    text: String,
    has_color: bool,
}

impl ColoredLine {
    fn read(line: &str) -> String {
        let mut kept = Self::default();
        let mut parser: Parser = Parser::default();

        for byte in line.bytes() {
            parser.advance(&mut kept, byte);
        }

        if kept.has_color {
            kept.text.push_str(&Reset.to_string());
        }

        kept.text
    }
}

impl Perform for ColoredLine {
    fn print(&mut self, c: char) {
        if !c.is_control() {
            self.text.push(c);
        }
    }

    fn execute(&mut self, byte: u8) {
        if byte == b'\t' {
            self.text.push('\t');
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: u8) {
        if action != b'm' || ignore || !intermediates.is_empty() {
            return;
        }

        let params: Vec<String> = params
            .iter()
            .map(|parts| {
                let parts: Vec<String> = parts.iter().map(u16::to_string).collect();

                parts.join(":")
            })
            .collect();

        self.text.push_str(&format!("\u{1b}[{}m", params.join(";")));
        self.has_color = true;
    }
}

#[cfg(test)]
mod tests {
    use super::{only_colors, printable};

    #[test]
    fn control_characters_are_escaped() {
        assert_eq!(printable("a\u{1b}[31m\nb\tc"), "a\\u{1b}[31m\\nb\\tc");
        assert_eq!(printable("plain é"), "plain é");
    }

    #[test]
    fn only_colors_and_white_space_stay_in_a_line() {
        for (text, kept) in [
            (
                "\u{1b}[1;31merror\u{1b}[0m: é\n\tx",
                "\u{1b}[1;31merror\u{1b}[0m: é\u{1b}[0m\n\tx",
            ),
            (
                "\u{1b}[4:3;38:2:1:2:3ma",
                "\u{1b}[4:3;38:2:1:2:3ma\u{1b}[0m",
            ),
            ("\u{1b}[>4;1ma\u{1b}[?4mb\u{1b}[1 mc", "abc"),
            ("\u{1b}[2K\u{1b}[1Aa\u{8}b\u{9b}c", "abc"),
            ("\u{1b}]8;;http://x\u{1b}\\a\u{1b}]0;t\u{7}b", "ab"),
            ("a\u{1b}[31", "a"),
            ("a\u{1b}", "a"),
        ] {
            assert_eq!(only_colors(text), kept, "{text:?}");
        }
    }

    #[test]
    fn an_unterminated_sequence_ends_with_its_line() {
        for start in ["\u{1b}]0;x", "\u{1b}P", "\u{1b}[31", "\u{1b}"] {
            assert_eq!(
                only_colors(&format!("a{start}\ncrane-cargo guard: y")),
                "a\ncrane-cargo guard: y",
                "{start:?}"
            );
        }
    }
}
