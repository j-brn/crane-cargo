//! The request a call sends to `plan`.

use serde::{Serialize, Serializer};

use crate::derivation::Derivation;
use crate::working_tree::Commit;

/// The cargo action a call asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Subcommand {
    Test,
    Build,
    Clippy,
    Check,
    Doc,
    LlvmCov,
    Tarpaulin,
    Run,
}

impl Subcommand {
    /// The name used on the command line and in the request.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Test => "test",
            Self::Build => "build",
            Self::Clippy => "clippy",
            Self::Check => "check",
            Self::Doc => "doc",
            Self::LlvmCov => "llvm-cov",
            Self::Tarpaulin => "tarpaulin",
            Self::Run => "run",
        }
    }

    /// The subcommand Nix plans the call as: `run` builds as `build` does.
    pub(crate) fn planned(self) -> Self {
        match self {
            Self::Run => Self::Build,
            Self::Test
            | Self::Build
            | Self::Clippy
            | Self::Check
            | Self::Doc
            | Self::LlvmCov
            | Self::Tarpaulin => self,
        }
    }
}

impl Serialize for Subcommand {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

/// The workspace base of a revision: the revision, its locked flake reference,
/// the name under `workspaces` when the flake's entry there gives the base and,
/// when known, the derivation path proposed as that base.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Base {
    pub(crate) flake: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) workspace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) proposed: Option<Derivation>,
    #[serde(skip)]
    pub(crate) revision: Commit,
}

/// What one call asks `plan` for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Request {
    subcommand: Subcommand,
    pub(crate) profile: String,
    #[serde(rename = "cargoArgs")]
    pub(crate) cargo_args: Vec<String>,
    #[serde(rename = "doctestArgs")]
    pub(crate) doctest_args: Option<Vec<String>>,
    pub(crate) base: Option<Base>,
}

impl Request {
    /// A request without a base for `subcommand` as Nix plans it.
    pub(crate) fn new(
        subcommand: Subcommand,
        profile: String,
        cargo_args: Vec<String>,
        doctest_args: Option<Vec<String>>,
    ) -> Self {
        Self {
            subcommand: subcommand.planned(),
            profile,
            cargo_args,
            doctest_args,
            base: None,
        }
    }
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
    use serde_json::json;

    use super::{Base, Request, Subcommand, is_name};
    use crate::working_tree::Commit;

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
    fn a_base_names_its_workspace_only_when_it_has_one() {
        let base = |workspace: Option<&str>| {
            serde_json::to_value(Base {
                flake: "git+file:///r?rev=1".into(),
                workspace: workspace.map(Into::into),
                proposed: None,
                revision: Commit::repeating('1'),
            })
            .expect("a base serialises")
        };

        assert_eq!(base(None), json!({"flake": "git+file:///r?rev=1"}));
        assert_eq!(
            base(Some("services/api")),
            json!({"flake": "git+file:///r?rev=1", "workspace": "services/api"})
        );
    }

    #[test]
    fn requests_carry_the_planned_subcommand_by_its_name() {
        for (subcommand, name, planned) in [
            (Subcommand::Test, "test", "test"),
            (Subcommand::Build, "build", "build"),
            (Subcommand::Clippy, "clippy", "clippy"),
            (Subcommand::Check, "check", "check"),
            (Subcommand::Doc, "doc", "doc"),
            (Subcommand::LlvmCov, "llvm-cov", "llvm-cov"),
            (Subcommand::Tarpaulin, "tarpaulin", "tarpaulin"),
            (Subcommand::Run, "run", "build"),
        ] {
            let request = Request::new(subcommand, "dev".into(), Vec::new(), None);
            let json = serde_json::to_value(&request).expect("a request serialises");

            assert_eq!(json["subcommand"], planned);
            assert_eq!(subcommand.name(), name);
        }
    }
}
