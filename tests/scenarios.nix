# Flake checks that run the library on the fixture workspace.
{
  pkgs,
  self,
  nixpkgs,
  crane,
}:
let
  inherit (pkgs) lib;
  fixture = (import ./fixture/flake.nix).outputs {
    inherit nixpkgs crane;
    crane-cargo = self;
  };
  checks = fixture.checks.${pkgs.stdenv.hostPlatform.system};

  workspaceWith =
    extra: self.lib.mkRustWorkspace (lib.recursiveUpdate (fixture.lib.workspaceArgs pkgs) extra);
  defaultWorkspace = workspaceWith { };

  request = {
    subcommand = "test";
    profile = "dev";
    cargoArgs = [ ];
    doctestArgs = null;
    base = null;
  };

  commandOf = drv: (drv.buildPhase or "") + (drv.checkPhase or "");
  has = lib.hasInfix;
  fails = value: !(builtins.tryEval value).success;

  noCheck = workspaceWith { commonArgs.doCheck = false; };
  extraArgs = workspaceWith { commonArgs.cargoExtraArgs = "--features x"; };
  ownPostBuild = workspaceWith { commonArgs.postBuild = "echo mine"; };
  partitioned = workspaceWith { checkArgs.partitions = 2; };
  partitionedRun =
    builtins.head
      (partitioned.plan (
        request
        // {
          cargoArgs = [
            "-p"
            "leaf"
          ];
        }
      )).runs;
  releaseChecks = workspaceWith { checkProfile = "release"; };
  notIncremental = workspaceWith { incremental = false; };
  incrementalOf = drv: drv.CARGO_BUILD_INCREMENTAL or null;
  noFailFast = workspaceWith {
    defaultArgs.nextest = [
      "--workspace"
      "--no-fail-fast"
    ];
  };

  assertions =
    assert lib.assertMsg (
      (builtins.head (defaultWorkspace.plan request).runs).drvPath
      == defaultWorkspace.checks.nextest.drvPath
    ) "the default test request is not the nextest check";
    assert lib.assertMsg (
      (builtins.head (defaultWorkspace.plan (request // { subcommand = "clippy"; })).runs).drvPath
      == defaultWorkspace.checks.clippy.drvPath
    ) "the default clippy request is not the clippy check";
    assert lib.assertMsg (
      (builtins.head (releaseChecks.plan (request // { profile = "release"; })).runs).drvPath
      == releaseChecks.checks.nextest.drvPath
    ) "checkProfile release is not the plan of a release request";
    assert lib.assertMsg (lib.all
      (drv: drv.cargoArtifacts.drvPath == defaultWorkspace.checks.testBuild.drvPath)
      [
        defaultWorkspace.checks.nextest
        defaultWorkspace.checks.doctest
      ]
    ) "the nextest or doctest check does not inherit the test build";
    assert lib.assertMsg (lib.all (drv: incrementalOf drv == "true") [
      defaultWorkspace.checks.nextest
      defaultWorkspace.checks.testBuild
      defaultWorkspace.checks.clippy
      defaultWorkspace.checks.doctest
      (builtins.head (defaultWorkspace.plan request).runs)
      (builtins.head (defaultWorkspace.plan (request // { subcommand = "build"; })).runs)
      (defaultWorkspace.bases {
        subcommand = "test";
        profile = "dev";
      })
    ]) "a dev run, check or workspace base does not build incrementally";
    assert lib.assertMsg (lib.all (drv: incrementalOf drv == null) [
      defaultWorkspace.checks.package
      (builtins.head (defaultWorkspace.plan (request // { profile = "release"; })).runs)
      defaultWorkspace.checks.deps
      optional.doc
      optional.llvmCov
    ]) "a release run, the dependency base, doc or llvm-cov builds incrementally";
    assert lib.assertMsg (
      !onX86 || incrementalOf optional.tarpaulin == null
    ) "a tarpaulin run builds incrementally";
    assert lib.assertMsg (lib.all (drv: incrementalOf drv == null) [
      notIncremental.checks.nextest
      notIncremental.checks.testBuild
    ]) "incremental = false still builds a dev run incrementally";
    assert lib.assertMsg (
      incrementalOf
        (workspaceWith { overrides.nextest.CARGO_BUILD_INCREMENTAL = "false"; }).checks.nextest == "false"
    ) "overrides do not win over incremental";
    assert lib.assertMsg (fails
      (workspaceWith { checkProfile = "../x"; }).checks.nextest.drvPath
    ) "an unsafe checkProfile is accepted";
    assert lib.assertMsg (
      noCheck.checks.nextest.doCheck && noCheck.checks.doctest.doCheck
    ) "tests do not run when commonArgs.doCheck is false";
    assert lib.assertMsg (lib.all (drv: has "--locked --features x" (commandOf drv)) [
      extraArgs.checks.deps
      extraArgs.checks.clippy
      extraArgs.checks.nextest
    ]) "commonArgs.cargoExtraArgs does not follow --locked";
    assert lib.assertMsg (!has "--features" (commandOf extraArgs.checks.fmt)) "fmt gets cargoExtraArgs";
    assert lib.assertMsg (
      has "cargo nextest run" (commandOf partitionedRun)
      && !has "--archive-file" (commandOf partitionedRun)
      && has "--locked -p leaf" (commandOf partitionedRun)
    ) "a nextest run with cargo arguments is not plain";
    assert lib.assertMsg (
      !has "--no-fail-fast" (commandOf noFailFast.checks.testBuild)
      && has "--no-fail-fast" (commandOf noFailFast.checks.nextest)
    ) "defaultArgs.nextest reaches the test build";
    assert lib.assertMsg (fails
      (workspaceWith { defaultArgs.unknown = [ ]; }).checks.nextest.drvPath
    ) "an unknown defaultArgs key is accepted";
    assert lib.assertMsg (fails
      (workspaceWith { overrides.nextest.cargoNextestExtraArgs = "--x"; }).checks.nextest.drvPath
    ) "overrides may set cargoNextestExtraArgs";
    assert lib.assertMsg (fails
      (workspaceWith { commonArgs.cargoExtraArgs = "--locked"; }).checks.nextest.drvPath
    ) "commonArgs.cargoExtraArgs may contain --locked";
    assert lib.assertMsg (fails
      (builtins.head (defaultWorkspace.plan (request // { profile = "../x"; })).runs).drvPath
    ) "an unsafe profile is accepted";
    assert lib.assertMsg (fails
      (defaultWorkspace.plan (request // { subcommand = "bench"; })).runs
    ) "an unknown subcommand is accepted";
    assert lib.assertMsg (lib.all
      (
        subcommand:
        (defaultWorkspace.plan (request // { inherit subcommand; })).treeBase.drvPath
        == (defaultWorkspace.bases {
          inherit subcommand;
          profile = "dev";
        }).drvPath
      )
      [
        "test"
        "build"
        "clippy"
      ]
    ) "a subcommand with a workspace base does not offer its tree base";
    assert lib.assertMsg (lib.all
      (
        subcommand:
        let
          planned = defaultWorkspace.plan (request // { inherit subcommand; });
        in
        planned.treeBase == null && !planned.workspaceBase
      )
      [
        "check"
        "doc"
        "llvm-cov"
        "tarpaulin"
      ]
    ) "a subcommand without a workspace base offers a tree base";
    assert lib.assertMsg (
      !(defaultWorkspace.plan request).workspaceBase
    ) "a request without a base inherits a workspace base";
    pkgs.runCommand "plan-assertions" { } ''touch "$out"'';

  # The optional checks with the advisory database the audit check needs.
  emptyAdvisoryDb = pkgs.runCommand "empty-advisory-db" { } ''mkdir -p "$out/crates"'';
  optional = (workspaceWith { advisory-db = emptyAdvisoryDb; }).optionalChecks;
  onX86 = pkgs.stdenv.hostPlatform.system == "x86_64-linux";

  runOf =
    workspace: extra:
    let
      planned = workspace.plan (request // extra);
    in
    planned // { run = builtins.head planned.runs; };
  leaf = [
    "-p"
    "leaf"
  ];
  docLeaf = runOf extraArgs {
    subcommand = "doc";
    cargoArgs = leaf;
  };
  docDefaults = runOf (workspaceWith { defaultArgs.doc = leaf; }) {
    subcommand = "doc";
  };
  checkLeaf = runOf extraArgs {
    subcommand = "check";
    cargoArgs = leaf;
  };
  checkDefaults = runOf (workspaceWith { defaultArgs.check = leaf; }) {
    subcommand = "check";
  };
  checkBare = runOf defaultWorkspace { subcommand = "check"; };
  llvmCovLeaf = runOf defaultWorkspace {
    subcommand = "llvm-cov";
    cargoArgs = leaf;
  };
  llvmCovNextest = runOf defaultWorkspace {
    subcommand = "llvm-cov";
    cargoArgs = [ "nextest" ] ++ leaf;
  };
  docNoDeps = runOf defaultWorkspace {
    subcommand = "doc";
    cargoArgs = [ "--no-deps" ] ++ leaf;
  };
  llvmCovBareNextest = runOf defaultWorkspace {
    subcommand = "llvm-cov";
    cargoArgs = [ "nextest" ];
  };
  docBareNoDeps = runOf defaultWorkspace {
    subcommand = "doc";
    cargoArgs = [ "--no-deps" ];
  };
  llvmCovLeadingTest = runOf defaultWorkspace {
    subcommand = "llvm-cov";
    cargoArgs = [ "test" ] ++ leaf;
  };
  llvmCovBareTest = runOf defaultWorkspace {
    subcommand = "llvm-cov";
    cargoArgs = [ "test" ];
  };
  llvmCovTestDefaults = runOf (workspaceWith { defaultArgs.llvmCov = [ "test" ] ++ leaf; }) {
    subcommand = "llvm-cov";
  };
  llvmCovNextestDefaultsBareTest =
    runOf (workspaceWith { defaultArgs.llvmCov = [ "nextest" ] ++ leaf; })
      {
        subcommand = "llvm-cov";
        cargoArgs = [ "test" ];
      };
  tarpaulinLeaf = runOf defaultWorkspace {
    subcommand = "tarpaulin";
    cargoArgs = leaf;
  };
  otherSystem = if onX86 then "aarch64-linux" else pkgs.stdenv.hostPlatform.system;
  offX86 = self.lib.mkRustWorkspace (fixture.lib.workspaceArgs nixpkgs.legacyPackages.${otherSystem});
  extraPostBuild = workspaceWith { overrides.llvmCov.postBuild = "echo after-reports"; };
  hasInput =
    package: drv: lib.elem package.drvPath (map (input: input.drvPath or "") drv.nativeBuildInputs);

  llvmCovCallsHold = import ./llvm-cov-calls.nix {
    inherit
      lib
      runOf
      defaultWorkspace
      workspaceWith
      has
      commandOf
      leaf
      ;
  };

  optionalAssertions =
    assert llvmCovCallsHold;
    assert lib.assertMsg (
      has "cargoWithProfile doc --locked --features x --no-deps -p leaf" (commandOf docLeaf.run)
      && docLeaf.artifacts.drvPath == extraArgs.checks.deps.drvPath
    ) "a doc run does not get its arguments or the dependency base";
    assert lib.assertMsg (has "--no-deps -p leaf" (
      commandOf docDefaults.run
    )) "defaultArgs.doc drops --no-deps";
    assert lib.assertMsg (
      has "doc --locked --no-deps -p leaf" (commandOf docNoDeps.run)
      && !(has "--no-deps --no-deps" (commandOf docNoDeps.run))
    ) "a --no-deps in the doc arguments is passed twice";
    assert lib.assertMsg (
      has "cargoWithProfile check --locked --features x --workspace\n" extraArgs.checks.deps.postBuild
      && !has "--all-targets" extraArgs.checks.deps.postBuild
      && has "check --locked --workspace\necho mine" ownPostBuild.checks.deps.postBuild
    ) "the dependency base does not run check without --all-targets";
    assert lib.assertMsg (
      has "cargoWithProfile check --locked --features x -p leaf" (commandOf checkLeaf.run)
      && checkLeaf.artifacts.drvPath == extraArgs.checks.deps.drvPath
      && checkLeaf.run.cargoArtifacts.drvPath == extraArgs.checks.deps.drvPath
      && !checkLeaf.run.doInstallCargoArtifacts
      && incrementalOf checkLeaf.run == null
    ) "a `check` run does not get its arguments or the dependency base, or keeps its artifacts";
    assert lib.assertMsg (
      has "check --locked --workspace" (commandOf checkBare.run)
      && has "check --locked -p leaf" (commandOf checkDefaults.run)
    ) "a `check` run without arguments does not get the default arguments";
    assert lib.assertMsg (
      let
        checkRelease = runOf releaseChecks {
          subcommand = "check";
          profile = "release";
        };
      in
      checkRelease.artifacts.drvPath == releaseChecks.checks.deps.drvPath
      && checkRelease.run.CARGO_PROFILE == "release"
    ) "a release `check` run does not get the release dependency base and profile";
    assert lib.assertMsg (
      has ''llvm-cov "test" --locked --no-report --remap-path-prefix -p leaf'' (commandOf llvmCovLeaf.run)
      && !(hasInput pkgs.cargo-nextest llvmCovLeaf.run)
    ) "an llvm-cov run does not get its arguments";
    assert lib.assertMsg (
      has ''llvm-cov "nextest" --locked --no-report --remap-path-prefix -p leaf'' (
        commandOf llvmCovNextest.run
      )
      && hasInput pkgs.cargo-nextest llvmCovNextest.run
    ) "a leading nextest does not select cargo llvm-cov nextest";
    assert lib.assertMsg
      (has ''llvm-cov "nextest" --locked --no-report --remap-path-prefix --workspace'' (
        commandOf llvmCovBareNextest.run
      ))
      "a bare nextest gets no default arguments";
    assert lib.assertMsg (
      has "doc --locked --no-deps --workspace" (commandOf docBareNoDeps.run)
      && !(has "--no-deps --no-deps" (commandOf docBareNoDeps.run))
    ) "a bare --no-deps in the doc arguments does not get the default arguments";
    assert lib.assertMsg (
      has ''llvm-cov "test" --locked --no-report --remap-path-prefix -p leaf'' (
        commandOf llvmCovLeadingTest.run
      )
      && !(has "test test" (commandOf llvmCovLeadingTest.run))
    ) "a leading test is not dropped from the llvm-cov arguments";
    assert lib.assertMsg (has ''llvm-cov "test" --locked --no-report --remap-path-prefix --workspace'' (
      commandOf llvmCovBareTest.run
    )) "a bare test gets no default arguments";
    assert lib.assertMsg (has ''llvm-cov "test" --locked --no-report --remap-path-prefix -p leaf'' (
      commandOf llvmCovTestDefaults.run
    )) "a leading test in defaultArgs.llvmCov is not dropped";
    assert lib.assertMsg (has ''llvm-cov "test" --locked --no-report --remap-path-prefix -p leaf'' (
      commandOf llvmCovNextestDefaultsBareTest.run
    )) "a bare test does not win over a nextest in defaultArgs.llvmCov";
    assert lib.assertMsg (
      !onX86
      ||
        has "tarpaulin --locked --skip-clean --out xml --out html --output-dir $out -p leaf" (
          commandOf tarpaulinLeaf.run
        )
        && !tarpaulinLeaf.run.doInstallCargoArtifacts
        && tarpaulinLeaf.run.cargoArtifacts == null
    ) "a tarpaulin run does not get its arguments or inherits artifacts";
    assert lib.assertMsg (
      llvmCovLeaf.artifacts == null
      && tarpaulinLeaf.artifacts == null
      && llvmCovLeaf.run.cargoArtifacts == null
    ) "a coverage run inherits artifacts";
    assert lib.assertMsg (fails
      (runOf defaultWorkspace {
        subcommand = "llvm-cov";
        profile = "test";
        cargoArgs = [ "nextest" ];
      }).run.drvPath
    ) "llvm-cov nextest accepts a profile that nextest misreads";
    assert lib.assertMsg (
      has "llvm-cov report --remap-path-prefix --workspace --lcov" extraPostBuild.optionalChecks.llvmCov.postBuild
      && has "echo after-reports" extraPostBuild.optionalChecks.llvmCov.postBuild
    ) "overrides.llvmCov.postBuild keeps the reports and adds its own text";
    assert lib.assertMsg (fails defaultWorkspace.optionalChecks.audit.drvPath)
      "the audit check evaluates without an advisory database";
    assert lib.assertMsg (
      fails offX86.optionalChecks.tarpaulin.drvPath == (otherSystem != "x86_64-linux")
    ) "tarpaulin is offered off x86_64-linux";
    pkgs.runCommand "optional-assertions" { } ''touch "$out"'';

  # Runs on a workspace base built from the unedited fixture, over a copy of the
  # fixture with a shell edit applied in its workspace directory.
  fixtureArgs = fixture.lib.workspaceArgs pkgs;
  testBase = checks.testBuild;

  editedWorkspace =
    edit: args: workspaceWith (args // import ./fixture/edit-sources.nix pkgs edit fixtureArgs);

  runsOn =
    {
      name,
      edit,
      base ? testBase,
      args ? { },
      extra ? { },
    }:
    let
      planned = (editedWorkspace edit args).plan (request // { inherit base; } // extra);
    in
    lib.throwIfNot (planned.artifacts.drvPath == base.drvPath)
      "scenario ${name} does not inherit its base: ${toString planned.notes}"
      (
        lib.throwIfNot (lib.all (
          run: lib.elem "guard" run.outputs
        ) planned.runs) "scenario ${name} has a run without the guard" planned.runs
      );

  passes =
    name: run:
    pkgs.runCommand "guard-${name}" { } ''
      test -e ${run}
      test -f ${run.guard} && test ! -s ${run.guard}
      touch "$out"
    '';

  failsWith =
    name: run: pattern:
    pkgs.runCommand "guard-${name}" { } ''
      grep -E -- ${lib.escapeShellArg pattern} ${pkgs.testers.testBuildFailure run}/testBuildFailure.log
      touch "$out"
    '';

  failedTest = test: "FAIL .*${test}";

  setLine =
    file: from: to:
    "sed -i 's/${from}/${to}/' ${file}";
  main = "crates/app/src/main.rs";
  leafLib = "crates/leaf/src/lib.rs";
  generatedLib = "crates/generated/src/lib.rs";
  inherit (dataDeletion) dataList;

  addedTest = expected: ''
    cat >> ${leafLib} <<'EOF'

    #[test]
    fn added() {
        assert_eq!(increment(5), ${expected}, "the added test ran");
    }
    EOF
  '';
  onlyAdded.cargoArgs = [
    "--workspace"
    "-E"
    "test(added)"
  ];

  fixtureEdit = ''
    [ ! -d crates/app/fixtures ] || printf 'changed input\n' > crates/app/fixtures/input.txt
  '';
  buildScriptEdit =
    setLine "crates/generated/build.rs" "entries.sort();"
      ''entries.push("extra".to_owned()); entries.sort();'';
  dataDeletion = import ./fixture/data-deletion.nix;
  wordsEdit = "printf 'plum\\n' >> crates/app/words.txt";
  greetingEdit = "printf 'changed greeting\\n' > ../shared/greeting.txt";
  retarget = ''
    printf '%s\n' '//! Module reached through the retargeted symlink.' "" '/// Name of the file the symlink points to.' 'pub const NAME: &str = "other";' > crates/app/linked/other.rs
    ln -sfn ../linked/other.rs crates/app/src/linked.rs
  '';
  incrementEdit = setLine leafLib "value + 1" "value + 2";

  # Each edit with its consistent version, which passes, and the version a stale
  # base would pass, which must fail for the reason in `pattern`.
  edits = {
    leaf-new-test = {
      pass = addedTest "6";
      fail = addedTest "7";
      pattern = "the added test ran";
      extra = onlyAdded;
    };
    runtime-fixture = {
      pass = fixtureEdit + setLine main "runtime input" "changed input";
      fail = fixtureEdit;
      pattern = failedTest "runtime_fixture_is_readable";
    };
    build-script = {
      pass =
        buildScriptEdit + "\n" + setLine generatedLib dataList ''["alpha.txt", "beta.txt", "extra"]'';
      fail = buildScriptEdit;
      pattern = failedTest "lists_data_files";
    };
    rerun-dir-deletion = {
      pass = dataDeletion.consistent;
      fail = dataDeletion.deletion;
      pattern = failedTest "lists_data_files";
    };
    proc-macro-input = {
      pass = wordsEdit + "\n" + setLine main ''\["apple", "pear"\]'' ''["apple", "pear", "plum"]'';
      fail = wordsEdit;
      pattern = failedTest "words_come_from_the_macro";
    };
    include-outside-root = {
      pass = greetingEdit + "\n" + setLine main "hello from outside the workspace" "changed greeting";
      fail = greetingEdit;
      pattern = failedTest "greeting_comes_from_outside_the_workspace";
    };
    symlink-retarget = {
      pass = retarget + setLine main ''linked::NAME, "plain"'' ''linked::NAME, "other"'';
      fail = retarget;
      pattern = failedTest "linked_module_is_compiled";
    };
    deleted-source = {
      pass = "rm crates/leaf/src/extra.rs\nsed -i '/^pub mod extra;$/d' ${leafLib}";
      fail = "rm crates/leaf/src/extra.rs";
      pattern = "file not found for module `extra`";
    };
  };

  editScenarios = lib.concatMapAttrs (
    name:
    {
      pass,
      fail,
      pattern,
      extra ? { },
    }:
    {
      "guard-${name}" = passes name (
        builtins.head (runsOn {
          inherit name extra;
          edit = pass;
        })
      );
      "guard-${name}-fails" = failsWith "${name}-fails" (builtins.head (runsOn {
        name = "${name}-fails";
        inherit extra;
        edit = fail;
      })) pattern;
    }
  ) edits;

  doctestRuns =
    name: edit:
    runsOn {
      inherit name edit;
      extra.doctestArgs = [ ];
    };
  incrementTwo = lib.concatStringsSep "\n" [
    incrementEdit
    (setLine leafLib "increment(1), 2)" "increment(1), 3)")
    (setLine leafLib "increment(2), 3)" "increment(2), 4)")
  ];

  clippyBase = checks.clippy;
  clippyRun =
    name: edit:
    builtins.head (runsOn {
      inherit name edit;
      base = clippyBase;
      extra.subcommand = "clippy";
    });
  needlessReturn = ''
    cat >> ${leafLib} <<'EOF'

    /// Doubles `value`.
    pub fn doubled(value: u32) -> u32 {
        return value * 2;
    }
    EOF
  '';

  # The caller's postUnpack leaves the record step in another directory than cargo's.
  postUnpackElsewhere =
    let
      args.commonArgs.postUnpack = ''
        cd "$sourceRoot"
        sourceRoot=workspace
      '';
      base = (workspaceWith args).bases {
        subcommand = "test";
        profile = "dev";
      };
      inherit (edits.include-outside-root) pass fail pattern;
    in
    {
      pass = {
        name = "postunpack-directory";
        edit = pass;
        inherit args base;
      };
      fail = {
        name = "postunpack-directory-fails";
        edit = fail;
        inherit args base;
      };
      inherit pattern;
    };

  packageBaseScenarios = import ./package-base-scenarios.nix {
    inherit
      pkgs
      workspaceWith
      runsOn
      commandOf
      ;
  };
  buildRun = packageBaseScenarios.buildOn {
    name = "build";
    edit = incrementEdit;
  };

  retarredBase =
    pkgs.runCommand "fixture-retarred-base"
      {
        nativeBuildInputs = [ pkgs.zstd ];
        inherit (testBase) src cargoArtifacts;
      }
      ''
        mkdir target "$out"
        for archive in ${testBase.cargoArtifacts}/target.tar.zst ${testBase}/target.tar.zst; do
          zstd -d "$archive" --stdout | tar -x -C target
        done
        find target -exec touch {} +
        tar -c -C target . | zstd -o "$out/target.tar.zst"
      '';

  guardModule = import ../nix/guard.nix {
    inherit lib pkgs;
    inherit (self.packages.${pkgs.stdenv.hostPlatform.system}) guard;
  };
  testOn =
    workspace: base:
    workspace.plan (
      request
      // {
        inherit base;
        cargoArgs = [
          "-p"
          "leaf"
        ];
      }
    );
  onOtherDeps = testOn defaultWorkspace (
    extraArgs.bases {
      subcommand = "test";
      profile = "dev";
    }
  );
  onUnrecorded = testOn defaultWorkspace pkgs.hello;
  onNullSource = testOn defaultWorkspace (testBase // { src = null; });
  onFlakeWithoutBases = testOn defaultWorkspace {
    flake = builtins.unsafeDiscardStringContext "path:${nixpkgs.outPath}?narHash=${nixpkgs.narHash}";
  };
  onSameSource = testOn defaultWorkspace testBase;
  onEditedTree = testOn (editedWorkspace incrementEdit { }) testBase;
  onForeignOutPath = testOn (editedWorkspace incrementEdit { }) (
    testBase // { inherit (pkgs.hello) outPath; }
  );
  onOtherBuild = testOn defaultWorkspace (
    (workspaceWith { overrides.testBuild.postPatch = incrementEdit; }).bases {
      subcommand = "test";
      profile = "dev";
    }
  );
  depsPath = defaultWorkspace.checks.deps.drvPath;
  proposalScenariosHold = import ./proposal-scenarios.nix {
    inherit
      lib
      pkgs
      defaultWorkspace
      extraArgs
      ;
  };

  baseAssertions =
    assert proposalScenariosHold;
    assert lib.assertMsg (
      onOtherDeps.artifacts.drvPath == depsPath && onOtherDeps.notes != [ ] && !onOtherDeps.workspaceBase
    ) "a base on other dependencies is inherited";
    assert lib.assertMsg (
      onUnrecorded.artifacts.drvPath == depsPath
      && onUnrecorded.notes != [ ]
      && !onUnrecorded.workspaceBase
    ) "a base without its source and dependency base is inherited";
    assert lib.assertMsg (
      onNullSource.artifacts.drvPath == depsPath
      && onNullSource.notes != [ ]
      && !onNullSource.workspaceBase
    ) "a base whose source is null is inherited";
    assert lib.assertMsg (
      onFlakeWithoutBases.artifacts.drvPath == depsPath
      && onFlakeWithoutBases.notes != [ ]
      && !onFlakeWithoutBases.workspaceBase
    ) "a flake without crane-cargo bases yields a base";
    assert lib.assertMsg (
      onSameSource.artifacts.drvPath == testBase.drvPath
      && onSameSource.workspaceBase
      && !lib.elem "guard" (builtins.head onSameSource.runs).outputs
    ) "a run on a base of its own source is not plain";
    assert lib.assertMsg (
      onEditedTree.artifacts.drvPath == testBase.drvPath
      && onEditedTree.notes == [ ]
      && onEditedTree.workspaceBase
    ) "a base built the way the tree builds it, from another source, is inherited";
    assert lib.assertMsg (
      onForeignOutPath.workspaceBase
      && onForeignOutPath.artifacts.outPath == testBase.outPath
      && map (run: run.drvPath) onForeignOutPath.runs == map (run: run.drvPath) onEditedTree.runs
    ) "a base whose outPath differs from its derivation hands the run that outPath";
    assert lib.assertMsg (
      onOtherBuild.artifacts.drvPath == depsPath
      && onOtherBuild.notes != [ ]
      && !onOtherBuild.workspaceBase
    ) "a base not built the way the tree builds it is not inherited";
    assert lib.assertMsg (import ./run-attribute-scenarios.nix {
      inherit lib;
      devWith =
        commonArgs:
        (runOf (workspaceWith { inherit commonArgs; }) {
          subcommand = "build";
          profile = "dev";
        }).run;
      release =
        (runOf defaultWorkspace {
          subcommand = "build";
          profile = "release";
        }).run;
      guarded = buildRun;
    }) "run attributes";
    assert lib.assertMsg (fails (guardModule.checkGuard checks.nextest)
      .drvPath) "a run without the guard passes the guard assertion";
    assert lib.assertMsg (
      (guardModule.checkGuard buildRun).drvPath == buildRun.drvPath
    ) "a guarded run fails the guard assertion";
    pkgs.runCommand "base-assertions" { } ''touch "$out"'';
in
lib.mapAttrs' (name: lib.nameValuePair "fixture-${name}") checks
// editScenarios
// packageBaseScenarios.checks
// import ./unpack-bases-scenarios.nix {
  inherit pkgs crane checks;
  workspaceRun = buildRun;
}
// {
  fixture-artifacts = pkgs.runCommand "fixture-artifacts" { } ''
    test -e ${checks.testBuild}/target.tar.zst
    test ! -e ${checks.nextest}/target.tar.zst
    touch "$out"
  '';
  plan-assertions = assertions;
  base-assertions = baseAssertions;
  optional-assertions = optionalAssertions;

  fixture-audit = optional.audit;
  fixture-deny = optional.deny;
  fixture-taploFmt = optional.taploFmt;
  optional-outputs = pkgs.runCommand "optional-outputs" { } ''
    test -f ${optional.doc}/share/doc/leaf/index.html
    test -z "$(ls -A ${checkBare.run})"
    for coverage in ${optional.llvmCov} ${llvmCovNextest.run}; do
      test -f "$coverage/lcov.info" && test -f "$coverage/html/index.html"
      grep -q TOTAL "$coverage/summary.txt"
      grep -qx 'SF:crates/leaf/src/lib.rs' "$coverage/lcov.info"
      ! grep -q '^SF:/' "$coverage/lcov.info"
    done
    ${lib.optionalString onX86 ''
      test -f ${optional.tarpaulin}/cobertura.xml
      test -f ${optional.tarpaulin}/tarpaulin-report.html
      test ! -e ${optional.tarpaulin}/target.tar.zst
    ''}
    touch "$out"
  '';

  guard-doctest = passes "doctest" (builtins.elemAt (doctestRuns "doctest" incrementTwo) 1);
  guard-doctest-fails = failsWith "doctest-fails" (builtins.elemAt (doctestRuns "doctest-fails" (
    incrementEdit + "\n" + setLine leafLib "increment(2), 3)" "increment(2), 4)"
  )) 1) "src/lib.rs - increment";

  guard-clippy = passes "clippy" (clippyRun "clippy" incrementEdit);
  guard-clippy-fails =
    failsWith "clippy-fails" (clippyRun "clippy-fails" needlessReturn)
      "unneeded `return` statement";

  guard-build = pkgs.runCommand "guard-build" { } ''
    test -f ${buildRun.guard}
    ${buildRun}/bin/app | grep -F 'workspace 3 '
    touch "$out"
  '';

  guard-retarred-base-fails = failsWith "retarred-base-fails" (
    (builtins.head (runsOn {
      name = "retarred-base";
      edit = incrementEdit;
    })).overrideAttrs
      (_: {
        cargoArtifacts = retarredBase;
      })
  ) "crane-cargo guard: the inherited artifacts are not older than the stamped sources";

  # Sources aged back after stamp leave cargo reporting the changed package as fresh,
  # which only verify catches.
  guard-verify-fails = failsWith "verify-fails" (
    (builtins.head (runsOn {
      name = "verify-fails";
      edit = incrementEdit;
    })).overrideAttrs
      (_: {
        preCheck = "find crates/leaf -exec touch -h -d @1 {} +";
      })
  ) "reported fresh although";

  guard-postunpack-directory = passes "postunpack-directory" (
    builtins.head (runsOn postUnpackElsewhere.pass)
  );
  guard-postunpack-directory-fails = failsWith "postunpack-directory-fails" (builtins.head (
    runsOn postUnpackElsewhere.fail
  )) postUnpackElsewhere.pattern;
}
