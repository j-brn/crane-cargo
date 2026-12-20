# The llvm-cov routing table: each flag names the cargo-llvm-cov steps that read it.
# The table is Nix because defaultArgs.llvmCov reaches the check without passing
# through the command.
{ lib }:
let
  reports = [
    "lcov"
    "html"
    "summary"
  ];
  everywhere = [ "test" ] ++ reports;
  flag = takesValue: to: {
    inherit takesValue to;
    refusedByReport = false;
  };
  refused = f: f // { refusedByReport = true; };
  thresholds = [
    "--fail-under-functions"
    "--fail-under-lines"
    "--fail-under-file-lines"
    "--fail-under-regions"
    "--fail-uncovered-lines"
    "--fail-uncovered-regions"
    "--fail-uncovered-functions"
  ];
  testValues = [
    "--bin"
    "--example"
    "--test"
    "--bench"
    "--exclude-from-test"
    "-F"
    "--features"
    "-j"
    "--jobs"
    "--color"
    "--build-jobs"
    "--cargo-message-format"
    "-R"
    "--run-ignored"
    "--partition"
    "--platform-filter"
    "-E"
    "--filterset"
    "--filter-expr"
    "--test-threads"
    "--retries"
    "--flaky-result"
    "--max-fail"
    "--debugger"
    "--tracer"
    "--no-tests"
    "--stress-count"
    "--stress-duration"
    "--failure-output"
    "--success-output"
    "--status-level"
    "--final-status-level"
    "--show-progress"
    "--max-progress-running"
    "--message-format-version"
    "--archive-file"
    "--archive-format"
    "--extract-to"
    "--cargo-metadata"
    "--workspace-remap"
    "--binaries-metadata"
    "--target-dir-remap"
    "--build-dir-remap"
    "--config-file"
    "--user-config-file"
    "--tool-config-file"
    "-P"
  ];
in
{
  "--workspace" = flag false everywhere;
  "--all" = flag false everywhere;
  "-p" = flag true everywhere;
  "--package" = flag true everywhere;
  "--exclude" = refused (flag true everywhere);
  "--doctests" = flag false everywhere;
  "--dep-coverage" = flag true everywhere;
  "--ignore-filename-regex" = flag true reports;
  "--exclude-from-report" = refused (flag true reports);
  "--no-default-ignore-filename-regex" = flag false reports;
  "--include-build-script" = flag false reports;
  "--failure-mode" = flag true reports;
  "--show-instantiations" = flag false [ "html" ];
  "--skip-functions" = flag false [ "lcov" ];
  "--show-missing-lines" = flag false [ "summary" ];
  "--include-ffi" = flag false [ "test" ];
  # Every step already gets it, and cargo-llvm-cov fails on a second one.
  "--remap-path-prefix" = flag false [ ];
}
// lib.genAttrs thresholds (_: flag true [ "summary" ])
// lib.genAttrs testValues (_: flag true [ "test" ])
