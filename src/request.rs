//! The request a call sends to `plan`.

use serde::Serialize;

/// The cargo action a call asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Subcommand {
    Test,
    Build,
    Clippy,
    Doc,
    LlvmCov,
    Tarpaulin,
}

/// The directory in the target directory that `llvm-cov` fills, with its reports.
pub(crate) const LLVM_COV_REPORTS: &str = "llvm-cov: lcov.info, html/ and summary.txt";

/// The directory in the target directory that `tarpaulin` fills, with its reports.
pub(crate) const TARPAULIN_REPORTS: &str = "tarpaulin: cobertura.xml and tarpaulin-report.html";

/// What a call does with its runs once they are built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AfterRun {
    /// Report a cached pass instead of running again.
    CachedPass,
    /// Copy the binaries into the profile directory of the target directory.
    Binaries,
    /// Replace `to` in the target directory with a copy of `from` in the
    /// output, or of the whole output when `from` is `None`, and print the
    /// file `print` of the copy if there is one.
    Directory {
        from: Option<&'static str>,
        to: &'static str,
        print: Option<&'static str>,
    },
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

    /// What the call does once its runs are built.
    pub(crate) fn after_run(self) -> AfterRun {
        match self {
            Self::Test | Self::Clippy => AfterRun::CachedPass,
            Self::Build => AfterRun::Binaries,
            Self::Doc => AfterRun::Directory {
                from: Some("share/doc"),
                to: "doc",
                print: None,
            },
            Self::LlvmCov => AfterRun::Directory {
                from: None,
                to: "llvm-cov",
                print: Some("summary.txt"),
            },
            Self::Tarpaulin => AfterRun::Directory {
                from: None,
                to: "tarpaulin",
                print: None,
            },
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
    use super::{AfterRun, Request, Subcommand, is_name};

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

    #[test]
    fn each_subcommand_knows_what_follows_its_run() {
        assert_eq!(Subcommand::Test.after_run(), AfterRun::CachedPass);
        assert_eq!(Subcommand::Build.after_run(), AfterRun::Binaries);
        assert_eq!(
            Subcommand::Doc.after_run(),
            AfterRun::Directory {
                from: Some("share/doc"),
                to: "doc",
                print: None
            }
        );
        assert_eq!(
            Subcommand::Tarpaulin.after_run(),
            AfterRun::Directory {
                from: None,
                to: "tarpaulin",
                print: None
            }
        );
    }
}
