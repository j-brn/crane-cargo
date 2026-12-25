//! Which lines of the builds of one `nix build` are shown, and when.

use std::collections::BTreeSet;

use super::event::{Event, Reason};
use super::failure::BuildFailure;
use crate::cargo_output::{self, BuildLog};
use crate::derivation::Derivation;

/// Something to show to the user.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Shown {
    /// A line of cargo.
    Line(String),
    /// The build with this name starts.
    Building(String),
    /// Another process builds the output with this name.
    Waiting(String),
    /// The build with this name ended without a cargo command in its log.
    NoCargoOutput(String),
}

#[derive(Debug)]
struct Build {
    derivation: Derivation,
    id: Option<u64>,
    log: BuildLog,
    held: Vec<String>,
    printed: bool,
    stopped: bool,
    had_its_turn: bool,
}

/// The builds of one `nix build`. The cargo output of the first run that is
/// built is shown at once; that of the others is held until it is their turn.
#[derive(Debug)]
pub(super) struct Builds {
    /// The runs, in their order, then every other build.
    builds: Vec<Build>,
    runs: usize,
    live: Option<usize>,
    messages: Vec<String>,
    failed: Vec<Derivation>,
    needs_messages: bool,
    announced: BTreeSet<String>,
}

impl Build {
    fn new(derivation: Derivation) -> Self {
        Self {
            derivation,
            id: None,
            log: BuildLog::default(),
            held: Vec::new(),
            printed: false,
            stopped: false,
            had_its_turn: false,
        }
    }

    fn waits_for_its_turn(&self) -> bool {
        self.id.is_some() && !self.had_its_turn && (!self.stopped || self.log.finished())
    }

    fn is_over(&self) -> bool {
        self.stopped && self.log.finished()
    }
}

impl Builds {
    /// The builds of `runs`, before nix has started one. Of every other build,
    /// as that of a base, only the lines that announce a compilation are shown,
    /// each of them once.
    pub(super) fn new(runs: &[Derivation]) -> Self {
        Self {
            builds: runs.iter().cloned().map(Build::new).collect(),
            runs: runs.len(),
            live: None,
            messages: Vec::new(),
            failed: Vec::new(),
            needs_messages: false,
            announced: BTreeSet::new(),
        }
    }

    /// Reads one line of nix's standard error and returns what to show now.
    pub(super) fn read(&mut self, line: &str) -> Vec<Shown> {
        match Event::of(line) {
            Event::Started { id, derivation } => vec![self.start(id, derivation)],
            Event::LogLine { id, line } => self.log_line(id, &line).into_iter().collect(),
            Event::Stopped { id } => self.stop(id),
            Event::Waiting { name } => vec![Shown::Waiting(name)],
            Event::Error { text, failed } => {
                self.messages.push(text);

                match failed.map(|failed| (failed.reason, failed.derivation)) {
                    Some((Reason::ExitCode, derivation)) => self.failed.push(derivation),
                    Some((Reason::Dependency, _)) => {}
                    Some((Reason::Other, derivation)) => {
                        self.failed.push(derivation);
                        self.needs_messages = true;
                    }
                    None => self.needs_messages = true,
                }

                Vec::new()
            }
            Event::Message { text } => {
                self.messages.push(text);

                Vec::new()
            }
            Event::Other => Vec::new(),
        }
    }

    fn start(&mut self, id: u64, derivation: Derivation) -> Shown {
        let name = derivation.name().to_owned();
        let index = self
            .builds
            .iter()
            .position(|build| build.derivation == derivation)
            .unwrap_or_else(|| {
                self.builds.push(Build::new(derivation));

                self.builds.len() - 1
            });
        let is_first = self
            .live
            .is_none_or(|live| index < live && !self.builds[live].printed);

        self.builds[index].id = Some(id);

        if index < self.runs && is_first {
            self.live = Some(index);
        }

        Shown::Building(name)
    }

    fn index_of(&self, id: u64) -> Option<usize> {
        self.builds.iter().position(|build| build.id == Some(id))
    }

    fn log_line(&mut self, id: u64, line: &str) -> Option<Shown> {
        let index = self.index_of(id)?;
        let build = &mut self.builds[index];
        let line = build.log.read(line)?.to_owned();

        if self.live == Some(index) {
            build.printed = true;

            return Some(Shown::Line(line));
        }

        if index >= self.runs && cargo_output::compiles(&line) {
            return self
                .announced
                .insert(line.clone())
                .then_some(Shown::Line(line));
        }

        build.held.push(line);

        None
    }

    fn stop(&mut self, id: u64) -> Vec<Shown> {
        let Some(index) = self.index_of(id) else {
            return Vec::new();
        };

        self.builds[index].stopped = true;

        if self.live == Some(index) && self.builds[index].is_over() {
            self.builds[index].had_its_turn = true;
            self.next_turn()
        } else {
            Vec::new()
        }
    }

    fn next_turn(&mut self) -> Vec<Shown> {
        let mut shown = Vec::new();

        loop {
            self.live = self.builds[..self.runs]
                .iter()
                .position(Build::waits_for_its_turn);

            let Some(index) = self.live else {
                return shown;
            };
            let build = &mut self.builds[index];

            build.printed |= !build.held.is_empty();
            shown.extend(build.held.drain(..).map(Shown::Line));

            if !build.is_over() {
                return shown;
            }

            build.had_its_turn = true;
        }
    }

    /// What is left to show after nix succeeded, and the runs that nix did not
    /// build.
    pub(super) fn succeeded(self) -> (Vec<Shown>, Vec<Derivation>) {
        let mut shown = Vec::new();
        let mut not_built = Vec::new();

        for build in self.builds.into_iter().take(self.runs) {
            if build.id.is_none() {
                not_built.push(build.derivation);
                continue;
            }

            shown.extend(build.held.into_iter().map(Shown::Line));

            if !build.log.started() {
                shown.push(Shown::NoCargoOutput(build.derivation.name().to_owned()));
            }
        }

        (shown, not_built)
    }

    /// What explains the failure after nix failed: the held lines of the failed
    /// builds, and the messages of nix unless those lines are enough. The other
    /// builds are left out, as cargo runs nothing after a failure either.
    pub(super) fn failed(self) -> BuildFailure {
        let is_explained = |failed: &Derivation| {
            self.builds
                .iter()
                .any(|build| build.derivation == *failed && build.log.explains_failure())
        };
        let explained_by_cargo =
            !self.needs_messages && !self.failed.is_empty() && self.failed.iter().all(is_explained);
        let mut lines: Vec<String> = self
            .builds
            .iter()
            .filter(|build| self.failed.contains(&build.derivation))
            .flat_map(|build| build.held.iter().chain(build.log.table()).cloned())
            .collect();

        if !explained_by_cargo {
            lines.extend(self.messages);
        }

        BuildFailure {
            lines,
            explained_by_cargo,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Builds, Shown};
    use crate::derivation::Derivation;

    const CARGO: &str = "+++ command cargo test";
    const INSTALL: &str = "Running phase: installPhase";

    fn nextest() -> Derivation {
        Derivation::repeating('a', "nextest")
    }

    fn doctest() -> Derivation {
        Derivation::repeating('b', "doctest")
    }

    fn runs() -> Builds {
        Builds::new(&[nextest(), doctest()])
    }

    fn start(id: u64, derivation: &Derivation) -> String {
        format!(
            "@nix {}",
            json!({"action": "start", "id": id, "level": 3, "parent": 0, "type": 105,
                   "text": format!("building '{}'", derivation.as_str()),
                   "fields": [derivation.as_str(), "", 1, 1]})
        )
    }

    fn log(id: u64, line: &str) -> String {
        format!(
            "@nix {}",
            json!({"action": "result", "id": id, "type": 101, "fields": [line]})
        )
    }

    fn stop(id: u64) -> String {
        format!("@nix {}", json!({"action": "stop", "id": id}))
    }

    fn failure(derivation: &Derivation, reason: &str) -> String {
        let message = format!(
            "\u{1b}[31;1merror:\u{1b}[0m Cannot build '\u{1b}[35;1m{}\u{1b}[0m'.\n       Reason: {reason}.",
            derivation.as_str()
        );

        format!(
            "@nix {}",
            json!({"action": "msg", "level": 0, "msg": message})
        )
    }

    fn feed(builds: &mut Builds, lines: &[String]) -> Vec<String> {
        lines
            .iter()
            .flat_map(|line| builds.read(line))
            .filter_map(|shown| match shown {
                Shown::Line(line) => Some(line),
                Shown::Building(_) | Shown::Waiting(_) | Shown::NoCargoOutput(_) => None,
            })
            .collect()
    }

    #[test]
    fn the_second_run_is_shown_when_the_first_has_ended() {
        let mut builds = runs();

        assert_eq!(
            feed(
                &mut builds,
                &[
                    start(2, &doctest()),
                    start(1, &nextest()),
                    log(2, CARGO),
                    log(2, "doc 1"),
                    log(1, CARGO),
                    log(1, "next 1"),
                    log(2, "doc 2"),
                    log(1, "next 2"),
                ]
            ),
            ["next 1", "next 2"]
        );
        assert_eq!(
            feed(&mut builds, &[log(1, INSTALL), stop(1)]),
            ["doc 1", "doc 2"]
        );
        assert_eq!(
            feed(
                &mut builds,
                &[log(2, "doc 3"), log(2, INSTALL), stop(2), stop(9)]
            ),
            ["doc 3"]
        );
        assert_eq!(builds.succeeded(), (Vec::new(), Vec::new()));
    }

    #[test]
    fn a_compile_error_needs_no_message_of_nix() {
        let mut builds = runs();

        feed(
            &mut builds,
            &[
                start(1, &nextest()),
                start(2, &doctest()),
                log(1, CARGO),
                log(2, CARGO),
                log(2, "held"),
                log(1, "\u{1b}[1m\u{1b}[91merror\u{1b}[0m: could not compile"),
                stop(1),
                stop(2),
                failure(&nextest(), "builder failed with exit code 101"),
            ],
        );

        let failure = builds.failed();

        assert!(failure.explained_by_cargo);
        assert!(failure.lines.is_empty(), "{:?}", failure.lines);
    }

    #[test]
    fn the_held_lines_of_a_failed_run_are_kept() {
        let mut builds = runs();

        feed(
            &mut builds,
            &[
                start(1, &nextest()),
                start(2, &doctest()),
                log(1, CARGO),
                log(2, CARGO),
                log(2, "error: doctest failed"),
                stop(2),
                stop(1),
                failure(&doctest(), "builder failed with exit code 101"),
            ],
        );

        let failure = builds.failed();

        assert!(failure.explained_by_cargo);
        assert_eq!(failure.lines, ["error: doctest failed"]);
    }

    #[test]
    fn a_guard_failure_after_an_error_line_needs_the_message_of_nix() {
        let mut builds = runs();

        feed(
            &mut builds,
            &[
                start(1, &nextest()),
                log(1, CARGO),
                log(1, "error: printed by a test"),
                log(1, "crane-cargo guard: the guard found 1 problems"),
                stop(1),
                failure(&nextest(), "builder failed with exit code 1"),
            ],
        );

        let failure = builds.failed();

        assert!(!failure.explained_by_cargo);
        assert_eq!(failure.lines.len(), 1, "{:?}", failure.lines);
    }

    #[test]
    fn a_builder_killed_by_a_signal_needs_the_message_of_nix() {
        let mut builds = runs();

        feed(
            &mut builds,
            &[
                start(1, &nextest()),
                log(1, CARGO),
                log(1, "error: printed by a test"),
                stop(1),
                failure(&nextest(), "builder failed due to signal 9 (Killed)"),
            ],
        );

        let failure = builds.failed();

        assert!(!failure.explained_by_cargo);
        assert_eq!(failure.lines.len(), 1, "{:?}", failure.lines);
    }

    #[test]
    fn the_held_lines_of_a_passed_run_are_dropped_when_another_fails() {
        let mut builds = runs();
        let shown = feed(
            &mut builds,
            &[
                start(1, &nextest()),
                start(2, &doctest()),
                log(1, CARGO),
                log(2, CARGO),
                log(2, "doctest passed"),
                log(2, INSTALL),
                stop(2),
                log(1, "error: test failed"),
                stop(1),
                failure(&nextest(), "builder failed with exit code 100"),
            ],
        );
        let failure = builds.failed();

        assert_eq!(shown, ["error: test failed"]);
        assert!(failure.explained_by_cargo);
        assert!(failure.lines.is_empty(), "{:?}", failure.lines);
    }

    #[test]
    fn an_error_without_a_derivation_needs_the_message_of_nix() {
        let mut builds = runs();

        feed(
            &mut builds,
            &[
                "cannot connect to the daemon".to_owned(),
                start(1, &nextest()),
                log(1, CARGO),
                log(1, "error: x"),
                failure(&nextest(), "builder failed with exit code 1"),
                format!(
                    "@nix {}",
                    json!({"action": "msg", "level": 0, "msg": "error: x"})
                ),
            ],
        );

        let failure = builds.failed();

        assert!(!failure.explained_by_cargo);
        assert_eq!(failure.lines.len(), 3, "{:?}", failure.lines);
    }

    #[test]
    fn a_wait_and_a_start_are_shown() {
        let mut builds = runs();
        let wait = format!(
            "@nix {}",
            json!({"action": "start", "id": 3, "level": 1, "type": 111,
                   "text": format!("waiting for lock on '/nix/store/{}-nextest'", "a".repeat(32))})
        );

        assert_eq!(builds.read(&wait), [Shown::Waiting("nextest".into())]);
        assert_eq!(
            builds.read(&start(1, &nextest())),
            [Shown::Building("nextest".into())]
        );
    }

    #[test]
    fn a_run_without_a_cargo_command_and_one_that_was_not_built_are_named() {
        let mut builds = runs();

        feed(
            &mut builds,
            &[start(1, &nextest()), log(1, "hello"), stop(1)],
        );

        assert_eq!(
            builds.succeeded(),
            (
                vec![Shown::NoCargoOutput("nextest".into())],
                vec![doctest()]
            )
        );
    }

    #[test]
    fn a_base_shows_only_compilations_and_keeps_the_rest_for_a_failure() {
        let dependencies = Derivation::repeating('c', "deps");
        let mut builds = Builds::new(&[]);

        assert_eq!(
            feed(
                &mut builds,
                &[
                    start(1, &dependencies),
                    log(1, CARGO),
                    log(1, "   Compiling x v0.1.0"),
                    log(1, "   Compiling x v0.1.0"),
                    log(1, "error: could not compile `x`"),
                    stop(1),
                    failure(&dependencies, "builder failed with exit code 101"),
                    failure(&nextest(), "1 dependency failed"),
                ]
            ),
            ["   Compiling x v0.1.0"]
        );

        let failure = builds.failed();

        assert!(failure.explained_by_cargo);
        assert_eq!(failure.lines, ["error: could not compile `x`"]);
    }
}
