//! The request a call sends to `plan`.

use serde::Serialize;

/// The cargo action a call asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Subcommand {
    Test,
    Build,
    Clippy,
}

impl Subcommand {
    /// The name used on the command line and in the request.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Test => "test",
            Self::Build => "build",
            Self::Clippy => "clippy",
        }
    }

    /// Whether a finished run is reported as a cached pass instead of running again.
    pub(crate) fn reports_cached_pass(self) -> bool {
        match self {
            Self::Test | Self::Clippy => true,
            Self::Build => false,
        }
    }
}

/// The workspace base of a revision: the revision and its locked flake reference.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Base {
    pub(crate) flake: String,
    #[serde(skip)]
    pub(crate) revision: String,
}

/// What one call asks `plan` for.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Request {
    pub(crate) subcommand: Subcommand,
    pub(crate) profile: String,
    #[serde(rename = "cargoArgs")]
    pub(crate) cargo_args: Vec<String>,
    #[serde(rename = "doctestArgs")]
    pub(crate) doctest_args: Option<Vec<String>>,
    pub(crate) base: Option<Base>,
}

/// Whether `text` is a non-empty run of letters, digits, `-` and `_`.
pub(crate) fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(test)]
mod tests {
    use super::is_name;

    #[test]
    fn names_are_words() {
        assert!(is_name("dev"));
        assert!(is_name("my-profile_2"));
        assert!(!is_name(""));
        assert!(!is_name("a/b"));
        assert!(!is_name(".."));
        assert!(!is_name("a b"));
    }
}
