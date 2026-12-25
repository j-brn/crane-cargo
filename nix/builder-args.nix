# Cargo arguments and the profile, turned into the crane attributes of each builder.
{
  lib,
  commonArgs,
  defaultArgs,
  overrides,
  incremental,
}:
let
  builders = [
    "deps"
    "package"
    "packageBase"
    "clippy"
    "check"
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
    option: known: attrs:
    let
      unknown = lib.subtractLists known (lib.attrNames attrs);
    in
    lib.throwIf (unknown != [ ])
      "crane-cargo: unknown key ${lib.concatStringsSep ", " unknown} in ${option}; expected one of ${lib.concatStringsSep ", " known}"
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
    check = [ "--workspace" ];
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
  // withKnownKeys "defaultArgs" (lib.remove "packageBase" builders) defaultArgs;

  checkedOverrides = withKnownKeys "overrides" builders overrides;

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

  profileNamePattern = import ./profile-name-pattern.nix;

  checkedProfile =
    profile:
    lib.throwIfNot (
      builtins.match profileNamePattern profile != null
    ) "crane-cargo: profile ${builtins.toJSON profile} must match ${profileNamePattern}" profile;

  isDev = profile: profile == "dev";

  # crane passes no profile flag for an empty CARGO_PROFILE, so each cargo command
  # picks its own default for dev, as native cargo does (the test profile for tests).
  craneProfile = profile: if isDev profile then "" else profile;

  # The dependency base holds registry crates only, which do not use incremental state,
  # and the coverage runs, check and doc inherit no workspace base.
  incrementalBuilders = [
    "package"
    "packageBase"
    "clippy"
    "testBuild"
    "nextest"
    "doctest"
  ];

  incrementalAttrs =
    builder: profile:
    lib.optionalAttrs (incremental && isDev profile && lib.elem builder incrementalBuilders) {
      CARGO_BUILD_INCREMENTAL = "true";
    };

  # A dev binary keeps its debug info, so the install skips the reference removals and the strip.
  devPackageAttrs =
    builder: profile:
    lib.optionalAttrs (builder == "package" && isDev profile) {
      doNotRemoveReferencesToVendorDir = true;
      doNotRemoveReferencesToRustToolchain = true;
      dontStrip = true;
    };

  # The package base remaps as the dev package does, since remapping changes the rustflags and so the build.
  # crane's remap hook falls back to dontStrip, so a workspace that sets only dontStrip remaps.
  devRemapAttrs =
    builder: profile:
    lib.optionalAttrs (isDev profile && (builder == "package" || builder == "packageBase")) {
      doRemapPathPrefix = lib.findFirst (value: value != null) false [
        (commonArgs.doRemapPathPrefix or null)
        (commonArgs.dontStrip or null)
      ];
    };

  builderOverrides =
    builder:
    let
      attrs = checkedOverrides.${builder} or { };
      forbidden = lib.intersectLists argumentAttrs (lib.attrNames attrs);
    in
    lib.throwIf (forbidden != [ ])
      "crane-cargo: overrides.${builder} may not set ${lib.concatStringsSep ", " forbidden}; use defaultArgs or commonArgs.cargoExtraArgs"
      attrs;

  cargoArgsOr =
    builder: cargoArgs:
    lib.escapeShellArgs (if cargoArgs == [ ] then defaults.${builder} else cargoArgs);

  llvmCovRoutingTable = import ./llvm-cov-routing-table.nix { inherit lib; };

  routeLlvmCov =
    let
      route =
        routed: args:
        let
          token = builtins.head args;
          name =
            if lib.hasPrefix "--" token then
              builtins.head (lib.splitString "=" token)
            else if lib.hasPrefix "-" token then
              builtins.substring 0 2 token
            else
              token;
          flag =
            llvmCovRoutingTable.${name} or {
              takesValue = false;
              to = [ "test" ];
            };
          width = if flag.takesValue && name == token then 2 else 1;
          add = to: tokens: routed // lib.genAttrs to (step: routed.${step} ++ tokens);
        in
        if args == [ ] then
          routed
        else if token == "--" then
          add [ "test" ] args
        else
          route (add flag.to (lib.take width args)) (lib.drop width args);
    in
    route {
      test = [ ];
      lcov = [ ];
      html = [ ];
      summary = [ ];
    };

  llvmCovArgs =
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
      routed = routeLlvmCov (if given.rest == [ ] then (split defaults.llvmCov).rest else given.rest);
    in
    {
      inherit (given) command;
    }
    // lib.mapAttrs (_: args: [ "--remap-path-prefix" ] ++ args) routed;

  perBuilder = {
    deps = _: {
      cargoExtraArgs = "${locked} ${lib.escapeShellArgs defaults.deps}";
    };
    package = cargoArgs: {
      cargoExtraArgs = locked;
      cargoBuildExtraArgs = cargoArgsOr "package" cargoArgs;
    };
    packageBase = _: perBuilder.package [ ];
    clippy = cargoArgs: {
      cargoExtraArgs = locked;
      cargoClippyExtraArgs = cargoArgsOr "clippy" cargoArgs;
    };
    check = cargoArgs: {
      cargoExtraArgs = locked;
      cargoCheckExtraArgs = cargoArgsOr "check" cargoArgs;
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
        args = llvmCovArgs cargoArgs;
      in
      {
        cargoExtraArgs = locked;
        cargoLlvmCovCommand = args.command;
        cargoLlvmCovExtraArgs = "--no-report ${lib.escapeShellArgs args.test}";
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
    builder's default arguments; deps and testBuild always use their defaults,
    and packageBase uses those of package.
    A leading `test` or `nextest` in the llvmCov arguments, or in its default
    arguments, is dropped; `nextest` selects `cargo llvm-cov nextest`
    over `cargo llvm-cov test`. The default arguments apply when nothing else remains.
    The llvmCov test step gets `--no-report` and `--remap-path-prefix` and leaves
    out the flags that only the reports read; see `llvmCovReportArgs`.
    The doc builder always passes `--no-deps` and drops it from the arguments,
    before it decides whether the default arguments apply.
    With `incremental` set, the dev profile builds the builders in `incrementalBuilders`
    incrementally.
    The dev profile of the package builder keeps debug info and references to the
    toolchain and vendored sources in the binary, which makes it about three times larger.
  */
  craneArgs =
    builder:
    { profile, cargoArgs }:
    perBuilder.${builder} cargoArgs
    // {
      CARGO_PROFILE = craneProfile (checkedProfile profile);
    }
    // incrementalAttrs builder profile
    // devPackageAttrs builder profile
    // devRemapAttrs builder profile
    // builderOverrides builder;

  /**
    The crane attributes of `check`, one of the checks that read only the source:
    fmt, audit, deny or taploFmt. None gets `--locked` or
    `commonArgs.cargoExtraArgs`, since these tools take no cargo build arguments.
  */
  sourceCheckArgs = check: sourceChecks.${check} // builderOverrides check;

  /**
    The shell words of the three cargo-llvm-cov report steps, `lcov`, `html` and
    `summary`, for the same call-time cargo arguments as `craneArgs "llvmCov"`,
    and `reportWord`, the word that starts all three steps. It is `report`, or
    `--no-run` when the arguments carry `--exclude` or `--exclude-from-report`,
    which `report` rejects.
    Each step gets `--remap-path-prefix` and the package selection of the run
    (`--workspace`, `--all`, `-p`, `--package`, `--exclude`), together with the
    report flags that apply to it. The `--fail-under-*`, `--fail-uncovered-*` and
    `--show-missing-lines` flags reach the summary step only, and arguments after
    a literal `--` reach none of them.
  */
  llvmCovReportArgs =
    cargoArgs:
    let
      inherit (llvmCovArgs cargoArgs) lcov html summary;
      refused = lib.attrNames (lib.filterAttrs (_: flag: flag.refusedByReport) llvmCovRoutingTable);
      refuses = token: lib.elem (builtins.head (lib.splitString "=" token)) refused;
    in
    lib.mapAttrs (_: lib.escapeShellArgs) { inherit lcov html summary; }
    // {
      reportWord = if lib.any refuses (lcov ++ html ++ summary) then "--no-run" else "report";
    };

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
