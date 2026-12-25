# Pins how the arguments of an llvm-cov run reach its test step and its report steps.
{
  lib,
  runOf,
  defaultWorkspace,
  workspaceWith,
  has,
  commandOf,
  leaf,
}:
let
  # Each row pins the test step and the three report steps of one llvm-cov run.
  llvmCovCalls = [
    {
      failure = "the default llvm-cov arguments do not select the workspace in every step";
      cargoArgs = [ ];
      test = "--workspace";
      reports = "--workspace";
    }
    {
      failure = "-p leaf does not reach every llvm-cov step";
      cargoArgs = leaf;
      test = "-p leaf";
      reports = "-p leaf";
    }
    {
      failure = "an attached -pleaf does not reach every llvm-cov step";
      cargoArgs = [ "-pleaf" ];
      test = "-pleaf";
      reports = "-pleaf";
    }
    {
      failure = "--package=leaf does not reach every llvm-cov step";
      cargoArgs = [ "--package=leaf" ];
      test = "'--package=leaf'";
      reports = "'--package=leaf'";
    }
    {
      failure = "--all does not reach every llvm-cov step";
      cargoArgs = [ "--all" ];
      test = "--all";
      reports = "--all";
    }
    {
      failure = "a repeated -p does not reach every llvm-cov step";
      cargoArgs = leaf ++ [
        "-p"
        "app"
      ];
      test = "-p leaf -p app";
      reports = "-p leaf -p app";
    }
    {
      failure = "the value of a test-step flag is routed as a flag of its own";
      cargoArgs = leaf ++ [
        "--features"
        "--workspace"
      ];
      test = "-p leaf --features --workspace";
      reports = "-p leaf";
    }
    {
      failure = "--include-ffi reaches a report step";
      cargoArgs = leaf ++ [ "--include-ffi" ];
      test = "-p leaf --include-ffi";
      reports = "-p leaf";
    }
    {
      failure = "--workspace --exclude app does not reach every llvm-cov step";
      cargoArgs = [
        "--workspace"
        "--exclude"
        "app"
      ];
      test = "--workspace --exclude app";
      reports = "--workspace --exclude app";
      reportWord = "--no-run";
    }
    {
      failure = "--exclude-from-report=value does not select the --no-run reports";
      cargoArgs = leaf ++ [ "--exclude-from-report=app" ];
      test = "-p leaf";
      reports = "-p leaf '--exclude-from-report=app'";
      reportWord = "--no-run";
    }
    {
      failure = "--ignore-filename-regex with a separate value does not reach the reports only";
      cargoArgs = [
        "--ignore-filename-regex"
        "generated"
      ];
      test = "";
      reports = "--ignore-filename-regex generated";
    }
    {
      failure = "--ignore-filename-regex=value does not reach the reports only";
      cargoArgs = leaf ++ [ "--ignore-filename-regex=generated" ];
      test = "-p leaf";
      reports = "-p leaf '--ignore-filename-regex=generated'";
    }
    {
      failure = "--fail-under-lines does not reach the summary call only";
      cargoArgs = leaf ++ [
        "--fail-under-lines"
        "80"
      ];
      test = "-p leaf";
      reports = "-p leaf";
      summary = "-p leaf --fail-under-lines 80";
    }
    {
      failure = "a report flag after a literal -- leaves the test step";
      cargoArgs = leaf ++ [
        "--"
        "--fail-under-lines"
        "80"
      ];
      test = "-p leaf -- --fail-under-lines 80";
      reports = "-p leaf";
    }
    {
      failure = "a leading nextest with report flags does not split them";
      cargoArgs = [
        "nextest"
      ]
      ++ leaf
      ++ [
        "--fail-under-lines=80"
        "--skip-functions"
        "--show-instantiations"
      ];
      command = "nextest";
      test = "-p leaf";
      reports = "-p leaf";
      lcov = "-p leaf --skip-functions";
      html = "-p leaf --show-instantiations";
      summary = "-p leaf '--fail-under-lines=80'";
    }
    {
      failure = "a report flag in defaultArgs.llvmCov does not reach the reports of the check";
      run =
        (workspaceWith {
          defaultArgs.llvmCov = [
            "--workspace"
            "--ignore-filename-regex"
            "generated"
          ];
        }).optionalChecks.llvmCov;
      test = "--workspace";
      reports = "--workspace --ignore-filename-regex generated";
    }
    {
      failure = "a bare nextest gets no default arguments";
      cargoArgs = [ "nextest" ];
      command = "nextest";
      test = "--workspace";
      reports = "--workspace";
    }
    {
      failure = "a bare test gets no default arguments";
      cargoArgs = [ "test" ];
      test = "--workspace";
      reports = "--workspace";
    }
    {
      failure = "a leading test is not dropped from the llvm-cov arguments";
      cargoArgs = [ "test" ] ++ leaf;
      test = "-p leaf";
      reports = "-p leaf";
    }
    {
      failure = "a leading test in defaultArgs.llvmCov is not dropped";
      inherit
        (runOf (workspaceWith { defaultArgs.llvmCov = [ "test" ] ++ leaf; }) {
          subcommand = "llvm-cov";
        })
        run
        ;
      test = "-p leaf";
      reports = "-p leaf";
    }
    {
      failure = "a bare test does not win over a nextest in defaultArgs.llvmCov";
      inherit
        (runOf (workspaceWith { defaultArgs.llvmCov = [ "nextest" ] ++ leaf; }) {
          subcommand = "llvm-cov";
          cargoArgs = [ "test" ];
        })
        run
        ;
      test = "-p leaf";
      reports = "-p leaf";
    }
  ];
  llvmCovCallsHold = lib.all (
    row:
    let
      run =
        row.run or (runOf defaultWorkspace {
          subcommand = "llvm-cov";
          inherit (row) cargoArgs;
        }).run;
      words =
        args: lib.concatStringsSep " " ([ "--remap-path-prefix" ] ++ lib.optional (args != "") args);
      report = args: "cargoWithProfile llvm-cov ${row.reportWord or "report"} ${words args}";
    in
    lib.assertMsg (
      has "llvm-cov \"${row.command or "test"}\" --locked --no-report ${words row.test}\n" (commandOf run)
      && lib.all (line: has line run.postBuild) [
        ''${report (row.lcov or row.reports)} --lcov --output-path "$out/lcov.info"''
        ''${report (row.html or row.reports)} --html --output-dir "$out"''
        ''${report (row.summary or row.reports)} | tee "$out/summary.txt"''
      ]
    ) row.failure
  ) llvmCovCalls;
in
llvmCovCallsHold
