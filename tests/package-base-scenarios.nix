# Flake checks for the package base, the workspace base of `build` and `run`.
{
  pkgs,
  workspaceWith,
  runsOn,
  commandOf,
}:
let
  inherit (pkgs) lib;

  packageBaseOf =
    workspace:
    workspace.bases {
      subcommand = "build";
      profile = "dev";
    };
  defaultWorkspace = workspaceWith { };
  packageBase = packageBaseOf defaultWorkspace;

  buildOn =
    {
      name,
      edit,
      base ? packageBase,
      args ? { },
    }:
    builtins.head (runsOn {
      inherit
        name
        edit
        base
        args
        ;
      extra.subcommand = "build";
    });

  editMain = "echo '// edited' >> crates/app/src/main.rs";

  compilesOnlyApp =
    run:
    run.overrideAttrs (old: {
      postBuild = (old.postBuild or "") + ''
        compiled=$(${lib.getExe pkgs.jq} -r \
          'select(.reason == "compiler-artifact" and (.fresh | not)) | .target.name' \
          "$cargoBuildLog")
        if [ "$compiled" != app ]; then
          echo "expected to compile only app, but compiled: $compiled" >&2
          exit 1
        fi
      '';
    });

  stamped.overrides.package.REVISION = "changed";
  stampedWorkspace = workspaceWith stamped;
  remapped.commonArgs.doRemapPathPrefix = true;
  packageCommand =
    args:
    commandOf (
      packageBaseOf (workspaceWith {
        defaultArgs.package = args;
      })
    );
  otherBuild = workspaceWith {
    commonArgs.cargoBuildCommand = "cargoWithProfile build --keep-going";
    defaultArgs.package = [
      "-p"
      "app"
    ];
  };

  assertions =
    assert lib.assertMsg (packageBase.outputs == [ "out" ]) "the package base has a second output";
    assert lib.assertMsg (
      stampedWorkspace.checks.package.drvPath != defaultWorkspace.checks.package.drvPath
      && (packageBaseOf stampedWorkspace).drvPath == packageBase.drvPath
    ) "overrides.package reaches the package base";
    assert lib.assertMsg (
      (buildOn {
        name = "package-base-stamp";
        edit = editMain;
        args = stamped;
      }).cargoArtifacts.drvPath == packageBase.drvPath
    ) "a changed stamp in overrides.package rejects the package base";
    assert lib.assertMsg (
      let
        overridden = workspaceWith {
          overrides.packageBase = {
            REVISION = "changed";
            buildPhaseCargoCommand = "echo mine";
          };
        };
      in
      overridden.checks.package.drvPath == defaultWorkspace.checks.package.drvPath
      && (packageBaseOf overridden).REVISION == "changed"
      && lib.hasInfix "echo mine" (commandOf (packageBaseOf overridden))
    ) "overrides.packageBase does not reach the package base alone";
    assert lib.assertMsg (lib.hasInfix "cargoWithProfile build --keep-going --locked -p app" (
      commandOf (packageBaseOf otherBuild)
    )) "the package base does not run the build command of the package run";
    assert lib.assertMsg (lib.hasInfix "cargoWithProfile build --locked --workspace --bins" (
      commandOf packageBase
    )) "the package base does not build the binaries alone";
    assert lib.assertMsg (lib.all (args: !lib.hasInfix "--bins" (packageCommand args)) [
      [
        "--workspace"
        "--lib"
      ]
      [ "--bin=app" ]
    ]) "the package base widens a target selection";
    assert lib.assertMsg (lib.hasInfix "-p my--lib --bins" (packageCommand [
      "-p"
      "my--lib"
    ])) "a package name counts as a target selection";
    assert lib.assertMsg (
      packageBase.CARGO_BUILD_INCREMENTAL == "true"
    ) "the package base does not build incrementally in dev";
    assert lib.assertMsg (
      let
        base = packageBaseOf (workspaceWith remapped);
      in
      base.doRemapPathPrefix
      && (buildOn {
        inherit base;
        name = "package-base-remapped";
        edit = editMain;
        args = remapped;
      }).doRemapPathPrefix
      && !packageBase.doRemapPathPrefix
    ) "the package base does not remap paths as the dev package run does";
    assert lib.assertMsg (
      !(builtins.tryEval
        (packageBaseOf (workspaceWith {
          defaultArgs.packageBase = [ ];
        })).drvPath
      ).success
    ) "defaultArgs.packageBase is accepted";
    pkgs.runCommand "package-base-assertions" { } ''touch "$out"'';
in
{
  /**
    The dev package run of the edited fixture on the package base `packageBase`.
  */
  inherit buildOn;

  /**
    The flake checks.
  */
  checks = {
    package-base-assertions = assertions;

    package-base-reused = compilesOnlyApp (buildOn {
      name = "package-base-reused";
      edit = editMain;
    });
  };
}
