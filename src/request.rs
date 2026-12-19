//! The request a call sends to `plan`.

use serde::{Serialize, Serializer};

use crate::working_tree::Commit;

/// The cargo action a call asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Subcommand {
    Test,
    Build,
    Clippy,
    Doc,
    LlvmCov,
    Tarpaulin,
}

impl Subcommand {
    /// The name used on the command line and in the request.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Test => "test",
            Self::Build => "build",
            Self::Clippy => "clippy",
            Self::Doc => "doc",
            Self::LlvmCov => "llvm-cov",
            Self::Tarpaulin => "tarpaulin",
        }
    }
}

impl Serialize for Subcommand {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

/// The workspace base of a revision: the revision and its locked flake reference.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Base {
    pub(crate) flake: String,
    #[serde(skip)]
    pub(crate) revision: Commit,
}

/// What one call asks `plan` for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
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
    use super::{Request, Subcommand, is_name};

    #[test]
    fn names_are_words() {
        assert!(is_name("dev"));
        assert!(is_name("my-profile_2"));
        assert!(!is_name(""));
        assert!(!is_name("a/b"));
        assert!(!is_name(".."));
        assert!(!is_name("a b"));
    }

    #[test]
    fn subcommands_serialise_as_their_names() {
        for (subcommand, name) in [
            (Subcommand::Test, "test"),
            (Subcommand::Build, "build"),
            (Subcommand::Clippy, "clippy"),
            (Subcommand::Doc, "doc"),
            (Subcommand::LlvmCov, "llvm-cov"),
            (Subcommand::Tarpaulin, "tarpaulin"),
        ] {
            let request = Request {
                subcommand,
                profile: "dev".into(),
                cargo_args: Vec::new(),
                doctest_args: None,
                base: None,
            };
            let json = serde_json::to_value(&request).expect("a request serialises");

            assert_eq!(json["subcommand"], name);
            assert_eq!(subcommand.name(), name);
        }
    }
}
