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
    "doc"
    "llvmCov"
    "tarpaulin"
    "audit"
    "deny"
    "taploFmt"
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
    doc = [ "--workspace" ];
    llvmCov = [ "--workspace" ];
    tarpaulin = [ "--workspace" ];
    audit = [
      "--ignore"
      "yanked"
    ];
    deny = [ ];
    taploFmt = [ ];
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
    "cargoDocExtraArgs"
    "cargoLlvmCovExtraArgs"
    "cargoLlvmCovCommand"
    "cargoTarpaulinExtraArgs"
    "cargoAuditExtraArgs"
    "cargoDenyExtraArgs"
    "taploExtraArgs"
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

  perBuilder = {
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
    doc = cargoArgs: {
      cargoExtraArgs = locked;
      cargoDocExtraArgs =
        let
          withoutNoDeps = lib.remove "--no-deps";
          given = withoutNoDeps cargoArgs;
        in
        "--no-deps ${lib.escapeShellArgs (if given == [ ] then withoutNoDeps defaults.doc else given)}";
    };
    llvmCov =
      cargoArgs:
      let
        commands = [
          "test"
          "nextest"
        ];
        split =
          args:
          let
            led = args != [ ] && lib.elem (builtins.head args) commands;
          in
          {
            command = if led then builtins.head args else builtins.head commands;
            rest = if led then builtins.tail args else args;
          };
        given = split (if cargoArgs == [ ] then defaults.llvmCov else cargoArgs);
      in
      {
        cargoExtraArgs = locked;
        cargoLlvmCovCommand = given.command;
        cargoLlvmCovExtraArgs = "--no-report ${
          lib.escapeShellArgs (if given.rest == [ ] then (split defaults.llvmCov).rest else given.rest)
        }";
      };
    tarpaulin = cargoArgs: {
      cargoExtraArgs = locked;
      cargoTarpaulinExtraArgs = "--skip-clean --out xml --out html --output-dir $out ${cargoArgsOr "tarpaulin" cargoArgs}";
    };
  };

  sourceChecks = {
    fmt.cargoExtraArgs = lib.escapeShellArgs defaults.fmt;
    audit.cargoAuditExtraArgs = lib.escapeShellArgs defaults.audit;
    deny = {
      cargoExtraArgs = "";
      cargoDenyExtraArgs = lib.escapeShellArgs defaults.deny;
      cargoDenyChecks = "bans licenses sources";
    };
    taploFmt.taploExtraArgs = lib.escapeShellArgs defaults.taploFmt;
  };
in
{
  /**
    The crane attributes of `builder` for a profile and call-time cargo arguments,
    with `overrides.${builder}` merged last. An empty `cargoArgs` selects the
    builder's default arguments; deps and testBuild always use their defaults.
    A leading `test` or `nextest` in the llvmCov arguments, or in its default
    arguments, is dropped; `nextest` selects `cargo llvm-cov nextest`
    over `cargo llvm-cov test`. The default arguments apply when nothing else remains.
    The doc builder always passes `--no-deps` and drops it from the arguments,
    before it decides whether the default arguments apply.
  */
  craneArgs =
    builder:
    { profile, cargoArgs }:
    perBuilder.${builder} cargoArgs
    // {
      CARGO_PROFILE = craneProfile (checkedProfile profile);
    }
    // builderOverrides builder;

  /**
    The crane attributes of `check`, one of the checks that read only the source:
    fmt, audit, deny or taploFmt. None gets `--locked` or
    `commonArgs.cargoExtraArgs`, since these tools take no cargo build arguments.
  */
  sourceCheckArgs = check: sourceChecks.${check} // builderOverrides check;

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
