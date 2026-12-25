//! Which lines of a build log are cargo's.

use anstream::adapter::strip_str;
use crane_cargo_members::GUARD_REPORT_PREFIX;

const PHASE: &str = "Running phase: ";
const INSTALL_PHASE: &str = "Running phase: installPhase";
const INSTALL_FROM_LOG: &str = "searching for bins/libs to install from cargo build log";
const COMPILING: [&str; 2] = ["   Compiling ", "    Checking "];
const DOCUMENTING: &str = " Documenting ";

/// The part of a build log a line belongs to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Part {
    /// The output of the builder itself.
    #[default]
    Builder,
    /// The output of a cargo command.
    Cargo,
    /// The coverage table, which the call prints itself when the run passed.
    CoverageTable,
}

impl Part {
    /// The part that follows the line that announces `cargo <args>`.
    fn after_command(args: &str) -> Self {
        let mut words = args.split_whitespace();

        if args.ends_with("--version") {
            return Self::Builder;
        }

        let writes_table = words.next() == Some("llvm-cov")
            && !words.any(|word| ["--no-report", "--lcov", "--html"].contains(&word));

        if writes_table {
            Self::CoverageTable
        } else {
            Self::Cargo
        }
    }
}

/// A build log read line by line.
#[derive(Debug, Default)]
pub(crate) struct BuildLog {
    part: Part,
    started: bool,
    error: bool,
    finished: bool,
    guard_followed: bool,
    table: Vec<String>,
}

impl BuildLog {
    /// Reads the next line and returns what to print of it when it is
    /// cargo's, with its colors. The coverage table is kept back.
    pub(crate) fn read<'a>(&mut self, line: &'a str) -> Option<&'a str> {
        let line = after_carriage_return(line);
        let plain = strip_str(line).to_string();

        if let Some(args) = cargo_args(&plain) {
            self.part = Part::after_command(args);
            self.started |= self.part != Part::Builder;
            self.error = false;

            return None;
        }

        if ends_cargo_output(&plain) {
            self.part = Part::Builder;
            self.guard_followed |= self.started && plain.starts_with(GUARD_REPORT_PREFIX);
            self.finished |= plain.starts_with(INSTALL_PHASE);
            self.table.clear();

            return None;
        }

        match self.part {
            Part::Builder => None,
            Part::Cargo => {
                self.error |= plain.starts_with("error");

                Some(line)
            }
            Part::CoverageTable => {
                self.error |= plain.starts_with("error");
                self.table.push(line.to_owned());

                None
            }
        }
    }

    /// Whether a cargo command has started.
    pub(crate) fn started(&self) -> bool {
        self.started
    }

    /// Whether the build got to its install phase, so cargo passed.
    pub(crate) fn finished(&self) -> bool {
        self.finished
    }

    /// Whether the log stops inside cargo's output and after an error of
    /// cargo, so that this output says why the build failed. It never does once
    /// a line of the guard followed a cargo command.
    pub(crate) fn explains_failure(&self) -> bool {
        self.part != Part::Builder && self.error && !self.guard_followed
    }

    /// The lines of a coverage table that no other output followed.
    pub(crate) fn table(&self) -> &[String] {
        &self.table
    }
}

/// Cargo's lines of a stored log, without those that announce work, which cargo
/// does not repeat either. `None` when the build stopped before its install
/// phase or the log holds no cargo command.
pub(crate) fn lines_to_replay(stored: &str) -> Option<Vec<&str>> {
    let mut log = BuildLog::default();
    let lines = stored
        .lines()
        .filter_map(|line| log.read(line))
        .filter(|line| !compiles(line) && !strip_str(line).to_string().starts_with(DOCUMENTING))
        .collect();

    (log.started() && log.finished()).then_some(lines)
}

/// Whether `line` is the one cargo prints when it starts to compile or check a
/// crate.
pub(crate) fn compiles(line: &str) -> bool {
    let plain = strip_str(line).to_string();

    COMPILING.iter().any(|start| plain.starts_with(start))
}

fn after_carriage_return(line: &str) -> &str {
    let line = line.trim_end_matches('\r');

    line.rsplit_once('\r').map_or(line, |(_, last)| last)
}

fn cargo_args(plain: &str) -> Option<&str> {
    plain
        .strip_prefix('+')?
        .trim_start_matches('+')
        .strip_prefix(" command cargo ")
}

fn ends_cargo_output(plain: &str) -> bool {
    let ends_slow_phase = plain
        .split_once("Phase completed in ")
        .is_some_and(|(name, _)| name.chars().all(|c| c.is_ascii_alphanumeric()));

    ends_slow_phase
        || [PHASE, GUARD_REPORT_PREFIX, INSTALL_FROM_LOG]
            .iter()
            .any(|start| plain.starts_with(start))
}

#[cfg(test)]
mod tests {
    use super::{BuildLog, compiles, lines_to_replay};

    const PACKAGE: &str = "\
Running phase: buildPhase
crane-cargo guard: stamped 1 packages
+++ command cargo --version
cargo 1.99.0 (5f94df478 2026-08-27)
+++ command cargo build --message-format json-render-diagnostics --locked --workspace
\u{1b}[1m\u{1b}[92m   Compiling\u{1b}[0m app v0.1.0 (/build/source/workspace/crates/app)
\u{1b}[1m\u{1b}[92m    Finished\u{1b}[0m `dev` profile [unoptimized + debuginfo] target(s) in 2.20s
crane-cargo guard: checked 5 local units, 3 fresh
searching for bins/libs to install from cargo build log at cargoBuildLogyRhv.json
installing /build/source/workspace/target/debug/app in postBuildInstallFromCargoBuildLogOutTempsSC/bin
searching for bins/libs complete
Running phase: installPhase
@nix { \"action\": \"setPhase\", \"phase\": \"installPhase\" }
actually installing contents of postBuildInstallFromCargoBuildLogOutTempsSC to /nix/store/x
";
    const NEXTEST: &str = "\
Running phase: buildPhase
+++ command cargo --version
cargo 1.99.0 (5f94df478 2026-08-27)
+++ command cargo nextest --version
cargo-nextest 0.9.151
release: 0.9.151
Running phase: checkPhase
+++ command cargo nextest run --locked --workspace
   Compiling app v0.1.0 (/build/source/workspace/crates/app)
     Summary [   0.029s] 8 tests run: 8 passed, 0 skipped
crane-cargo guard: checked 10 local units, 7 fresh
Running phase: installPhase
";
    const DEPENDENCIES: &str = "\
Running phase: buildPhase
+++ command cargo --version
cargo 1.99.0 (5f94df478 2026-08-27)
+++ command cargo check --locked --all-targets
    Checking dummy v0.1.0 (/build/source)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.20s
+++++ command cargo build --locked
   Compiling dummy v0.1.0 (/build/source)
buildPhase completed in 12 minutes 26 seconds
not cargo's
Running phase: installPhase
compressing\r  2.46%\rdone
";
    const LLVM_COV: &str = "\
Running phase: buildPhase
+++ command cargo llvm-cov --version
cargo-llvm-cov 0.8.4
+++ command cargo llvm-cov test --locked --no-report --remap-path-prefix -p leaf
test tests::increments ... ok
+++++ command cargo llvm-cov report --remap-path-prefix -p leaf --lcov --output-path /nix/store/x/lcov.info
    Finished report saved to /nix/store/x/lcov.info
+++++ command cargo llvm-cov report --remap-path-prefix -p leaf --fail-under-lines 100
Filename  Regions
TOTAL     12
";

    fn cargo_lines(text: &str) -> (Vec<&str>, BuildLog) {
        let mut log = BuildLog::default();
        let lines = text.lines().filter_map(|line| log.read(line)).collect();

        (lines, log)
    }

    #[test]
    fn a_package_run_shows_cargo_with_its_colors() {
        let (lines, log) = cargo_lines(PACKAGE);

        assert_eq!(
            lines,
            [
                "\u{1b}[1m\u{1b}[92m   Compiling\u{1b}[0m app v0.1.0 (/build/source/workspace/crates/app)",
                "\u{1b}[1m\u{1b}[92m    Finished\u{1b}[0m `dev` profile [unoptimized + debuginfo] target(s) in 2.20s",
            ]
        );
        assert!(log.started() && log.finished());
    }

    #[test]
    fn a_guarded_nextest_run_shows_neither_versions_nor_the_guard() {
        assert_eq!(
            cargo_lines(NEXTEST).0,
            [
                "   Compiling app v0.1.0 (/build/source/workspace/crates/app)",
                "     Summary [   0.029s] 8 tests run: 8 passed, 0 skipped",
            ]
        );
    }

    #[test]
    fn a_nested_shell_and_a_slow_phase_are_recognized() {
        assert_eq!(
            cargo_lines(DEPENDENCIES).0,
            [
                "    Checking dummy v0.1.0 (/build/source)",
                "    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.20s",
                "   Compiling dummy v0.1.0 (/build/source)",
            ]
        );
    }

    #[test]
    fn a_colored_marker_starts_and_ends_the_output() {
        let (lines, _) = cargo_lines(
            "\u{1b}[0m+ command cargo check\n\u{1b}[31merror\u{1b}[0m: x\n\u{1b}[0mRunning phase: installPhase\nx",
        );

        assert_eq!(lines, ["\u{1b}[31merror\u{1b}[0m: x"]);
    }

    #[test]
    fn only_the_text_after_the_last_carriage_return_counts() {
        let (lines, _) =
            cargo_lines("bar 0/1\r+++ command cargo test\n0/1\r1/1\rdone\nplain\r\r\nlast");

        assert_eq!(lines, ["done", "plain", "last"]);
    }

    #[test]
    fn the_coverage_table_is_kept_until_the_phase_ends() {
        let (lines, mut log) = cargo_lines(LLVM_COV);

        assert_eq!(
            lines,
            [
                "test tests::increments ... ok",
                "    Finished report saved to /nix/store/x/lcov.info",
            ]
        );
        assert_eq!(log.table(), ["Filename  Regions", "TOTAL     12"]);
        assert!(!log.explains_failure());

        log.read("Running phase: checkPhase");

        assert!(log.table().is_empty());
    }

    #[test]
    fn an_error_explains_a_failure_only_at_the_end_of_cargos_output() {
        for (text, explains) in [
            (
                "+++ command cargo test\n\u{1b}[1m\u{1b}[91merror\u{1b}[0m: x\nwarning: y",
                true,
            ),
            (
                "+++ command cargo test\nerror: x\ncrane-cargo guard: y",
                false,
            ),
            (
                "+++ command cargo test\nerror: x\n+++ command cargo doc\ny",
                false,
            ),
            (
                "+++ command cargo build\ncrane-cargo guard: checked\n+++ command cargo test\nerror: x",
                false,
            ),
            (
                "crane-cargo guard: stamped\n+++ command cargo test\nerror: x",
                true,
            ),
            ("+++ command cargo test\nthe hook failed", false),
            ("error: x", false),
        ] {
            assert_eq!(cargo_lines(text).1.explains_failure(), explains, "{text:?}");
        }
    }

    #[test]
    fn a_replayed_log_leaves_out_the_lines_that_announce_work() {
        assert_eq!(
            lines_to_replay(NEXTEST),
            Some(vec![
                "     Summary [   0.029s] 8 tests run: 8 passed, 0 skipped"
            ])
        );
        assert_eq!(
            lines_to_replay(
                "+++ command cargo doc\n Documenting x v0.1.0\n   Generated y\nRunning phase: installPhase"
            ),
            Some(vec!["   Generated y"])
        );
    }

    #[test]
    fn a_log_that_stopped_early_or_holds_no_cargo_command_is_not_replayed() {
        assert_eq!(lines_to_replay("+++ command cargo test\nerror: x"), None);
        assert_eq!(lines_to_replay("Running phase: installPhase"), None);
        assert_eq!(lines_to_replay(""), None);
    }

    #[test]
    fn only_cargos_own_form_announces_a_compilation() {
        assert!(compiles(
            "\u{1b}[1m\u{1b}[92m   Compiling\u{1b}[0m x v0.1.0"
        ));
        assert!(compiles("    Checking x v0.1.0"));
        assert!(!compiles("Compiling x"));
        assert!(!compiles("    Finished `dev` profile"));
    }
}
