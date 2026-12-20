//! What a call does once its runs are built, and where the reports go.

use crate::request::Subcommand;

const DOC_DIR: &str = "doc";
const DOC_SOURCE: &str = "share/doc";
const LLVM_COV_DIR: &str = "llvm-cov";
const LLVM_COV_SUMMARY: &str = "summary.txt";
const TARPAULIN_DIR: &str = "tarpaulin";

/// What a call does with its runs once they are built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AfterRun {
    /// Report a cached pass instead of running again.
    CachedPass,
    /// Copy the binaries into the profile directory of the target directory.
    Binaries,
    /// Copy the binaries as `Binaries` does, then start the program.
    Program,
    /// Replace `to` in the target directory with a copy of `from` in the
    /// output, or of the whole output when `from` is `None`, and print the
    /// file `print` of the copy if there is one.
    Directory {
        from: Option<&'static str>,
        to: &'static str,
        print: Option<&'static str>,
    },
}

impl AfterRun {
    /// What the call does once the runs of `subcommand` are built.
    pub(crate) fn of(subcommand: Subcommand) -> Self {
        match subcommand {
            Subcommand::Test | Subcommand::Clippy | Subcommand::Check => Self::CachedPass,
            Subcommand::Build => Self::Binaries,
            Subcommand::Run => Self::Program,
            Subcommand::Doc => Self::Directory {
                from: Some(DOC_SOURCE),
                to: DOC_DIR,
                print: None,
            },
            Subcommand::LlvmCov => Self::Directory {
                from: None,
                to: LLVM_COV_DIR,
                print: Some(LLVM_COV_SUMMARY),
            },
            Subcommand::Tarpaulin => Self::Directory {
                from: None,
                to: TARPAULIN_DIR,
                print: None,
            },
        }
    }
}

/// The directory in the target directory that `llvm-cov` fills, with its reports.
pub(crate) fn llvm_cov_reports() -> String {
    format!("{LLVM_COV_DIR}: lcov.info, html/ and {LLVM_COV_SUMMARY}")
}

/// The directory in the target directory that `tarpaulin` fills, with its reports.
pub(crate) fn tarpaulin_reports() -> String {
    format!("{TARPAULIN_DIR}: cobertura.xml and tarpaulin-report.html")
}

#[cfg(test)]
mod tests {
    use super::{AfterRun, llvm_cov_reports, tarpaulin_reports};
    use crate::request::Subcommand;

    #[test]
    fn each_subcommand_knows_what_follows_its_run() {
        assert_eq!(AfterRun::of(Subcommand::Test), AfterRun::CachedPass);
        assert_eq!(AfterRun::of(Subcommand::Build), AfterRun::Binaries);
        assert_eq!(AfterRun::of(Subcommand::Run), AfterRun::Program);
        assert_eq!(
            AfterRun::of(Subcommand::Doc),
            AfterRun::Directory {
                from: Some("share/doc"),
                to: "doc",
                print: None
            }
        );
        assert_eq!(AfterRun::of(Subcommand::Clippy), AfterRun::CachedPass);
        assert_eq!(AfterRun::of(Subcommand::Check), AfterRun::CachedPass);
        assert_eq!(
            AfterRun::of(Subcommand::LlvmCov),
            AfterRun::Directory {
                from: None,
                to: "llvm-cov",
                print: Some("summary.txt")
            }
        );
        assert_eq!(
            AfterRun::of(Subcommand::Tarpaulin),
            AfterRun::Directory {
                from: None,
                to: "tarpaulin",
                print: None
            }
        );
    }

    #[test]
    fn reports_name_the_directories_and_files() {
        assert_eq!(
            llvm_cov_reports(),
            "llvm-cov: lcov.info, html/ and summary.txt"
        );
        assert_eq!(
            tarpaulin_reports(),
            "tarpaulin: cobertura.xml and tarpaulin-report.html"
        );
    }
}
