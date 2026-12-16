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
    pkgs.runCommand "plan-assertions" { } ''touch "$out"'';
in
lib.mapAttrs' (name: lib.nameValuePair "fixture-${name}") checks
// {
  fixture-artifacts = pkgs.runCommand "fixture-artifacts" { } ''
    test -e ${checks.testBuild}/target.tar.zst
    test ! -e ${checks.nextest}/target.tar.zst
    touch "$out"
  '';
  plan-assertions = assertions;
}
