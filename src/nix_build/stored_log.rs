//! Showing the build logs in the store.

use super::event::JSON_LINE;
use crate::cargo_output;
use crate::derivation::Derivation;
use crate::nix;
use crate::process;
use crate::terminal;

/// Shows the cargo output of `runs` from the build logs in the store, or with
/// `-v` the whole logs. Returns whether to name the result a cached pass: when
/// a run has no usable log, and always with `-v`.
pub(crate) fn replay(runs: &[Derivation]) -> bool {
    let mut cached_pass = terminal::verbose();

    for run in runs {
        let log = stored_log(run).unwrap_or_default();
        let lines = if terminal::verbose() {
            Some(whole_log(&log))
        } else {
            cargo_output::lines_to_replay(&log)
        };

        cached_pass |= lines.is_none();

        for line in lines.unwrap_or_default() {
            terminal::line(line);
        }
    }

    cached_pass
}

/// The lines of a stored log without those written for nix. Text after a
/// carriage return is a line of its own.
fn whole_log(stored: &str) -> Vec<&str> {
    stored
        .lines()
        .filter(|line| !line.starts_with(JSON_LINE))
        .flat_map(|line| {
            line.split('\r')
                .filter(move |part| line.is_empty() || !part.is_empty())
        })
        .collect()
}

fn stored_log(derivation: &Derivation) -> Option<String> {
    let log = process::stdout(nix::without_substituters("log").arg(derivation.as_str())).ok()?;

    Some(String::from_utf8_lossy(&log).into_owned())
}

#[cfg(test)]
mod tests {
    use super::whole_log;

    #[test]
    fn the_whole_log_keeps_every_line_but_those_for_nix() {
        assert_eq!(
            whole_log(
                "no cargo command\n\n@nix { \"action\": \"setPhase\" }\nbar 0/1\r\rbar 1/1\r\n\rlast"
            ),
            ["no cargo command", "", "bar 0/1", "bar 1/1", "last"]
        );
        assert!(whole_log("").is_empty());
    }
}
