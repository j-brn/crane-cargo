//! The lines the guard writes to the build log.

/// The start of every line of the guard.
pub(crate) const REPORT_PREFIX: &str = "crane-cargo guard: ";

/// Prints `text` as a line of the guard, without control characters other than line breaks and
/// tabs.
pub(crate) fn report(text: &str) {
    eprintln!("{REPORT_PREFIX}{}", without_controls(text));
}

// A carriage return in a file name could otherwise hide the prefix that the command looks for.
fn without_controls(text: &str) -> String {
    text.replace(|c: char| c.is_control() && !matches!(c, '\n' | '\t'), "")
}

#[cfg(test)]
mod tests {
    use super::without_controls;

    #[test]
    fn only_line_breaks_and_tabs_stay_of_the_control_characters() {
        for (text, kept) in [
            ("a\rb", "ab"),
            ("a\r\nb", "a\nb"),
            ("a\u{1b}[2Kb", "a[2Kb"),
            ("a\0\u{7}\u{8}\u{b}\u{c}\u{7f}\u{85}\u{9b}b", "ab"),
            ("é: a\n\tb", "é: a\n\tb"),
        ] {
            assert_eq!(without_controls(text), kept, "{text:?}");
        }
    }
}
