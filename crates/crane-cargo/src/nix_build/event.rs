//! The lines `nix build --log-format internal-json` writes to standard error.

use anstream::adapter::strip_str;
use serde::Deserialize;
use serde_json::Value;

use crate::derivation::Derivation;

/// The start of a line that a builder or nix writes for a program to read.
pub(super) const JSON_LINE: &str = "@nix ";
const BUILD: u64 = 105;
const BUILD_WAITING: u64 = 111;
const BUILD_LOG_LINE: u64 = 101;
const ERROR: u64 = 0;
const WARNING: u64 = 1;

/// A build that nix reports as failed.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct FailedBuild {
    pub(super) derivation: Derivation,
    pub(super) reason: Reason,
}

/// Why nix reports a build as failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reason {
    /// The builder ended with an exit code.
    ExitCode,
    /// The build never started because one it needs failed.
    Dependency,
    /// Anything else, for example a signal.
    Other,
}

/// What one line says.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Event {
    /// A build starts.
    Started { id: u64, derivation: Derivation },
    /// A build writes a line to its log.
    LogLine { id: u64, line: String },
    /// An activity ends, whether it succeeded or not.
    Stopped { id: u64 },
    /// Another process builds the output with this name.
    Waiting { name: String },
    /// An error of nix, with the failed build when it names one.
    Error {
        text: String,
        failed: Option<FailedBuild>,
    },
    /// A warning of nix or a line that is not JSON.
    Message { text: String },
    /// Anything else.
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
enum Json {
    Start {
        id: u64,
        #[serde(rename = "type")]
        kind: u64,
        #[serde(default)]
        text: String,
        #[serde(default)]
        fields: Vec<Value>,
    },
    Result {
        id: u64,
        #[serde(rename = "type")]
        kind: u64,
        #[serde(default)]
        fields: Vec<Value>,
    },
    Stop {
        id: u64,
    },
    Msg {
        level: u64,
        msg: String,
    },
    #[serde(other)]
    Other,
}

impl Event {
    /// What `line` says.
    pub(super) fn of(line: &str) -> Self {
        let json = line
            .strip_prefix(JSON_LINE)
            .and_then(|json| serde_json::from_str(json).ok());

        match json {
            Some(Json::Start {
                id,
                kind: BUILD,
                fields,
                ..
            }) => first_text(&fields)
                .and_then(|path| Derivation::try_from(path).ok())
                .map_or(Self::Other, |derivation| Self::Started { id, derivation }),
            Some(Json::Start {
                kind: BUILD_WAITING,
                text,
                ..
            }) => Self::Waiting {
                name: awaited_name(&text),
            },
            Some(Json::Result {
                id,
                kind: BUILD_LOG_LINE,
                fields,
            }) => first_text(&fields).map_or(Self::Other, |line| Self::LogLine { id, line }),
            Some(Json::Stop { id }) => Self::Stopped { id },
            Some(Json::Msg { level: ERROR, msg }) => Self::Error {
                failed: FailedBuild::named_in(&msg),
                text: msg,
            },
            Some(Json::Msg {
                level: WARNING,
                msg,
            }) => Self::Message { text: msg },
            Some(Json::Start { .. } | Json::Result { .. } | Json::Msg { .. } | Json::Other) => {
                Self::Other
            }
            None => Self::Message {
                text: line.to_owned(),
            },
        }
    }
}

impl FailedBuild {
    // Only the first two lines are nix's own; the end of the build log follows.
    fn named_in(message: &str) -> Option<Self> {
        let plain = strip_str(message).to_string();
        let start: String = plain.lines().take(2).collect();
        let path = quoted(&start).find(|text| text.contains(".drv"))?;

        Some(Self {
            derivation: Derivation::try_from(path.trim_end_matches("^*").to_owned()).ok()?,
            reason: Reason::in_message(&start),
        })
    }
}

impl Reason {
    fn in_message(start: &str) -> Self {
        let holds = |text: &str| start.contains(text);

        if holds("builder failed with exit code") {
            return Self::ExitCode;
        }

        if holds("dependency failed") || holds("dependencies failed") {
            return Self::Dependency;
        }

        Self::Other
    }
}

fn first_text(fields: &[Value]) -> Option<String> {
    fields.first().and_then(Value::as_str).map(str::to_owned)
}

fn quoted(text: &str) -> impl Iterator<Item = &str> {
    text.split('\'').skip(1).step_by(2)
}

fn awaited_name(text: &str) -> String {
    let plain = strip_str(text).to_string();

    quoted(&plain)
        .next()
        .and_then(Derivation::name_in)
        .unwrap_or(&plain)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::{Event, FailedBuild, Reason};
    use crate::derivation::Derivation;

    #[test]
    fn a_wait_names_the_output_without_its_hash() {
        let line = r#"@nix {"action":"start","id":4,"level":1,"parent":0,"text":"waiting for lock on \u001b[35;1m'/nix/store/xj9cmz77kkv4c4d0hs82yh2zd63wi80l-fixture-nextest-0.1.0'\u001b[0m","type":111}"#;

        assert_eq!(
            Event::of(line),
            Event::Waiting {
                name: "fixture-nextest-0.1.0".into()
            }
        );
    }

    #[test]
    fn a_progress_result_is_no_log_line() {
        let line = r#"@nix {"action":"result","fields":[0,3,0,0],"id":7,"type":105}"#;

        assert_eq!(Event::of(line), Event::Other);
        assert_eq!(
            Event::of(r#"@nix {"action":"msg","level":3,"msg":"this derivation will be built:"}"#),
            Event::Other
        );
    }

    #[test]
    fn a_line_that_is_not_json_is_a_message() {
        assert_eq!(
            Event::of("warning: x"),
            Event::Message {
                text: "warning: x".into()
            }
        );
    }

    #[test]
    fn an_error_names_the_failed_build_and_its_reason() {
        let own = "\u{1b}[31;1merror:\u{1b}[0m Cannot build '\u{1b}[35;1m/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-x.drv\u{1b}[0m'.\n       Reason: \u{1b}[31;1mbuilder failed with exit code 101\u{1b}[0m.\n       Last 1 log lines:\n       > 1 dependency failed";
        let dependency = "error: Cannot build '/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-x.drv'.\n       Reason: 2 dependencies failed.";
        let signal = "error: Cannot build '/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-x.drv'.\n       Reason: builder failed due to signal 9 (Killed).\n       Last 1 log lines:\n       > builder failed with exit code 1";

        for (message, reason) in [
            (own, Reason::ExitCode),
            (dependency, Reason::Dependency),
            (signal, Reason::Other),
        ] {
            assert_eq!(
                FailedBuild::named_in(message),
                Some(FailedBuild {
                    derivation: Derivation::repeating('a', "x"),
                    reason,
                })
            );
        }

        assert_eq!(FailedBuild::named_in("error: cannot connect"), None);
    }
}
