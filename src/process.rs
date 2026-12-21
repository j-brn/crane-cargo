//! Running an external program, reading its output, or replacing this process with it.

use std::io::{self, Write};
use std::process::{Command, Output, Stdio};

use anyhow::{Context, Result, bail};

/// Runs `command` and returns its standard output.
///
/// # Errors
///
/// Fails when the program cannot start or exits unsuccessfully; the message
/// carries its standard error.
pub(crate) fn stdout(command: &mut Command) -> Result<Vec<u8>> {
    finish(output(command)?, command)
}

/// Runs `command` and returns its output whatever the exit status.
///
/// # Errors
///
/// Fails when the program cannot start.
pub(crate) fn output(command: &mut Command) -> Result<Output> {
    command
        .output()
        .with_context(|| format!("cannot run {}", program(command)))
}

/// Runs `command` with its standard error passed through to the terminal and
/// returns its standard output.
///
/// # Errors
///
/// Fails when the program cannot start or exits unsuccessfully.
pub(crate) fn stdout_live(command: &mut Command) -> Result<Vec<u8>> {
    stdout(command.stderr(Stdio::inherit()))
}

/// Flushes standard output and replaces this process with `command`.
///
/// # Errors
///
/// Returns only when standard output cannot be flushed or the program cannot
/// start, and then with that error.
pub(crate) fn replace(command: &mut Command) -> Result<()> {
    use std::os::unix::process::CommandExt;

    io::stdout()
        .flush()
        .context("cannot write standard output")?;

    Err(command.exec()).with_context(|| format!("cannot run {}", program(command)))
}

/// Output bytes as trimmed text.
pub(crate) fn text(output: &[u8]) -> String {
    String::from_utf8_lossy(output).trim().to_owned()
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

fn finish(output: Output, command: &Command) -> Result<Vec<u8>> {
    if !output.status.success() {
        let message = text(&output.stderr);
        let separator = if message.is_empty() { "" } else { ": " };

        bail!(
            "{} failed ({}){separator}{message}",
            program(command),
            output.status
        );
    }

    Ok(output.stdout)
}

fn program(command: &Command) -> String {
    command.get_program().to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::process::Command;

    use super::{printable, replace, stdout, text};

    const REPLACED_CHILD: &str = "CRANE_CARGO_TEST_REPLACED_CHILD";

    #[test]
    fn control_characters_are_escaped() {
        assert_eq!(printable("a\u{1b}[31m\nb\tc"), "a\\u{1b}[31m\\nb\\tc");
        assert_eq!(printable("plain é"), "plain é");
    }

    #[test]
    fn text_is_trimmed() {
        assert_eq!(text(b" a b\n"), "a b");
    }

    #[test]
    fn failure_without_stderr_has_no_dangling_separator() {
        let message = stdout(&mut Command::new("false"))
            .expect_err("false fails")
            .to_string();

        assert!(message.ends_with(')'), "{message}");
    }

    #[test]
    fn failure_message_carries_stderr() {
        let message = stdout(Command::new("sh").args(["-c", "echo boom >&2; exit 3"]))
            .expect_err("fails")
            .to_string();

        assert!(message.ends_with("): boom"), "{message}");
    }

    #[test]
    fn stdout_is_flushed_before_the_process_is_replaced() {
        if env::var_os(REPLACED_CHILD).is_some() {
            print!("before ");
            let error = replace(Command::new("echo").arg("after"))
                .expect_err("replace returns only an error");
            panic!("{error}");
        }

        let output = Command::new(env::current_exe().expect("the test binary"))
            .args([
                "--exact",
                "process::tests::stdout_is_flushed_before_the_process_is_replaced",
                "--nocapture",
            ])
            .env(REPLACED_CHILD, "1")
            .output()
            .expect("the test binary runs");
        let stdout = String::from_utf8_lossy(&output.stdout);

        assert!(output.status.success(), "{output:?}");
        assert!(stdout.ends_with("before after\n"), "{stdout:?}");
    }

    #[test]
    fn a_program_that_cannot_start_is_named() {
        let message = replace(&mut Command::new("/nonexistent/program"))
            .expect_err("the program is missing")
            .to_string();

        assert_eq!(message, "cannot run /nonexistent/program");
    }
}
