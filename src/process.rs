//! Running an external program and reading its output.

use std::process::{Command, Output, Stdio};

use anyhow::{Context, Result, bail};

/// Runs `command` and returns its standard output.
///
/// # Errors
///
/// Fails when the program cannot start or exits unsuccessfully; the message
/// carries its standard error.
pub(crate) fn stdout(command: &mut Command) -> Result<Vec<u8>> {
    let output = command
        .output()
        .with_context(|| format!("cannot run {}", program(command)))?;

    finish(command, output)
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

/// Output bytes as trimmed text.
pub(crate) fn text(output: &[u8]) -> String {
    String::from_utf8_lossy(output).trim().to_owned()
}

fn finish(command: &Command, output: Output) -> Result<Vec<u8>> {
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
    use std::process::Command;

    use super::{stdout, text};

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
}
