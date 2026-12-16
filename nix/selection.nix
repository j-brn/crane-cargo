# Cargo arguments and the profile, turned into the crane attributes of each builder.
{
  lib,
  commonArgs,
  defaultArgs,
  overrides,
}:
let
  builders = [
    "deps"
    "package"
    "clippy"
    "fmt"
    "testBuild"
    "nextest"
    "doctest"
  ];

  withKnownKeys =
    option: attrs:
    let
      unknown = lib.subtractLists builders (lib.attrNames attrs);
    in
    lib.throwIf (unknown != [ ])
      "crane-cargo: unknown key ${lib.concatStringsSep ", " unknown} in ${option}; expected one of ${lib.concatStringsSep ", " builders}"
      attrs;

  defaults = {
    deps = [ "--workspace" ];
    package = [ "--workspace" ];
    clippy = [
      "--workspace"
      "--all-targets"
      "--"
      "-D"
      "warnings"
    ];
    fmt = [ ];
    testBuild = [ "--workspace" ];
    nextest = [ "--workspace" ];
    doctest = [ "--workspace" ];
  }
  // withKnownKeys "defaultArgs" defaultArgs;

  checkedOverrides = withKnownKeys "overrides" overrides;

  argumentAttrs = [
    "CARGO_PROFILE"
    "cargoExtraArgs"
    "cargoBuildExtraArgs"
    "cargoCheckExtraArgs"
    "cargoClippyExtraArgs"
    "cargoNextestExtraArgs"
    "cargoNextestPartitionsExtraArgs"
    "cargoNextestArchiveExtraArgs"
    "cargoTestExtraArgs"
  ];

  commonExtraArgs = commonArgs.cargoExtraArgs or "";

  locked = lib.concatStringsSep " " (
    [ "--locked" ]
    ++ lib.optional (commonArgs ? cargoExtraArgs) (
      lib.throwIf (lib.hasInfix "--locked" commonExtraArgs)
        "crane-cargo: commonArgs.cargoExtraArgs may not contain --locked; crane-cargo always adds it"
        commonExtraArgs
    )
  );

  checkedProfile =
    profile:
    lib.throwIfNot (
      builtins.match "[A-Za-z0-9_-]+" profile != null
    ) "crane-cargo: profile ${builtins.toJSON profile} must match [A-Za-z0-9_-]+" profile;

  # crane passes no profile flag for an empty CARGO_PROFILE, so each cargo command
  # picks its own default for dev, as native cargo does (the test profile for tests).
  craneProfile = profile: if profile == "dev" then "" else profile;

  builderOverrides =
    builder:
    let
      attrs = checkedOverrides.${builder} or { };
      forbidden = lib.intersectLists argumentAttrs (lib.attrNames attrs);
    in
    lib.throwIf (forbidden != [ ])
      "crane-cargo: overrides.${builder} may not set ${lib.concatStringsSep ", " forbidden}; use defaultArgs.${builder} or commonArgs.cargoExtraArgs"
      attrs;

  cargoArgsOr =
    builder: cargoArgs:
    lib.escapeShellArgs (if cargoArgs == [ ] then defaults.${builder} else cargoArgs);

  builderArgs = {
    deps = _: {
      cargoExtraArgs = "${locked} ${lib.escapeShellArgs defaults.deps}";
    };
    package = cargoArgs: {
      cargoExtraArgs = locked;
      cargoBuildExtraArgs = cargoArgsOr "package" cargoArgs;
    };
    clippy = cargoArgs: {
      cargoExtraArgs = locked;
      cargoClippyExtraArgs = cargoArgsOr "clippy" cargoArgs;
    };
    testBuild = _: {
      cargoExtraArgs = locked;
      cargoNextestExtraArgs = "--no-run ${cargoArgsOr "testBuild" [ ]}";
    };
    nextest = cargoArgs: {
      cargoExtraArgs = locked;
      cargoNextestExtraArgs = cargoArgsOr "nextest" cargoArgs;
    };
    doctest = cargoArgs: {
      cargoExtraArgs = locked;
      cargoTestExtraArgs = cargoArgsOr "doctest" cargoArgs;
    };
  };
in
{
  /**
    The crane attributes of `builder` for a profile and call-time cargo arguments,
    with `overrides.${builder}` merged last. An empty `cargoArgs` selects the
    builder's default arguments; deps and testBuild always use their defaults.
  */
  craneArgs =
    builder:
    { profile, cargoArgs }:
    builderArgs.${builder} cargoArgs
    // {
      CARGO_PROFILE = craneProfile (checkedProfile profile);
    }
    // builderOverrides builder;

  /**
    The crane attributes of the fmt check. fmt gets neither `--locked` nor
    `commonArgs.cargoExtraArgs`, since cargo fmt accepts neither.
  */
  fmtArgs = {
    cargoExtraArgs = lib.escapeShellArgs defaults.fmt;
  }
  // builderOverrides "fmt";

  /**
    The directory under the target directory where cargo puts the output of `profile`.
  */
  profileDir =
    profile:
    {
      dev = "debug";
      test = "debug";
      release = "release";
      bench = "release";
    }
    .${checkedProfile profile} or profile;
}
