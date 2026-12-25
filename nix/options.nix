# The arguments of mkRustWorkspace as module options, for the reference page of the book.
{ lib, ... }:
let
  inherit (lib) mkOption types literalExpression;
  defaults = import ./workspace-defaults.nix;
in
{
  /**
    The arguments of `mkRustWorkspace`, declared for the documentation only;
    `mkRustWorkspace` itself takes a plain argument set and does not read them.
  */
  options = {
    craneLib = mkOption {
      # A named type, since an attribute set type would render a default of { }.
      type = lib.mkOptionType {
        name = "craneLib";
        description = "crane library";
        check = builtins.isAttrs;
      };
      description = ''
        The caller's crane library, carrying the project's toolchain.
        The `crane-cargo` command itself builds with the library's own crane on the same nixpkgs.
      '';
    };

    src = mkOption {
      type = types.path;
      description = "The source of the builds.";
    };

    testSrc = mkOption {
      type = types.path;
      defaultText = literalExpression "src";
      description = "The source of the test build, the nextest and doctest runs and the coverage runs.";
    };

    sourceRoot = mkOption {
      type = types.str;
      default = defaults.sourceRoot;
      example = "rust";
      description = ''
        Where the root of `src` and `testSrc` lies in the repository, relative to its root; empty for the repository root.
        The command uses it to find the untracked files the build may read.
      '';
    };

    commonArgs = mkOption {
      type = types.attrsOf types.raw;
      default = defaults.commonArgs;
      description = ''
        Crane attributes for every builder.
        Its `cargoExtraArgs` is a shell fragment that follows `--locked` in the cargo builds; it may not contain `--locked`.
      '';
    };

    checkArgs = mkOption {
      type = types.attrsOf types.raw;
      default = defaults.checkArgs;
      example = literalExpression ''{ RUST_LOG = "debug"; }'';
      description = "Crane attributes for the nextest, doctest, llvmCov and tarpaulin runs only, merged over `commonArgs`.";
    };

    defaultArgs = mkOption {
      type = types.attrsOf (types.listOf types.str);
      default = defaults.defaultArgs;
      example = literalExpression ''{ nextest = [ "--workspace" "--no-fail-fast" ]; }'';
      description = ''
        Per builder, the cargo arguments used when a call gives none.
        `deps` and `testBuild` always use theirs.
        The package base, which `build` and `run` start from, takes those of `package`, so `packageBase` is not a key here.
        The keys are the builder names `deps`, `package`, `clippy`, `check`, `fmt`, `testBuild`, `nextest`, `doctest`, `doc`, `llvmCov`, `tarpaulin`, `audit`, `deny` and `taploFmt`; any other key is an error.
        Keep the selection flags of `testBuild` and `nextest` equal, or the nextest check compiles the tests again.
        `crane-cargo test -p x` builds the tests of the whole workspace, so with a `testBuild` that builds less, that call compiles what its base left out.

        Built-in defaults:

        - `clippy`: `--workspace --all-targets -- -D warnings`
        - `audit`: `--ignore yanked`
        - `fmt`, `deny`, `taploFmt`: none
        - every other builder: `--workspace`
      '';
    };

    overrides = mkOption {
      type = types.attrsOf (types.attrsOf types.raw);
      default = defaults.overrides;
      example = literalExpression ''
        {
          llvmCov.LLVM_COV = lib.getExe' pkgs.rustc.llvmPackages.llvm "llvm-cov";
        }
      '';
      description = ''
        Per builder, crane attributes merged last; an entry replaces the attribute of the same name.
        The keys are the builder names of `defaultArgs` and `packageBase`, the workspace base of `build` and `run`.
        `packageBase` does not take over the entries of `package` or `testBuild`.
        Repeat there what affects compilation, such as `RUSTFLAGS`, a build input or a `buildPhaseCargoCommand`, or `build` compiles the members again or its base fails to build.
        The base of `build` and `run` ignores a `buildPhaseCargoCommand` from `commonArgs`.
        A `cargoBuildCommand` that selects no targets also has to accept `--bins`, or the base of `build` and `run` fails to build.
        The entries may not set `CARGO_PROFILE` or the attributes that carry cargo arguments, such as `cargoExtraArgs`.
      '';
    };

    checkProfile = mkOption {
      type = types.strMatching (import ./profile-name-pattern.nix);
      default = defaults.checkProfile;
      example = "release";
      description = ''
        The cargo profile of the deps, clippy, testBuild, nextest and doctest checks and of the doc, llvmCov and tarpaulin optional checks.
        The package check always builds in release.
      '';
    };

    incremental = mkOption {
      type = types.bool;
      default = defaults.incremental;
      description = ''
        Compiles the workspace crates incrementally, so a run on a workspace base reuses the compiler's incremental state of the base and a small edit does not recompile its crate from scratch.
        It applies to the dev profile only; the dependency base is unaffected.
        In the dev profile it replaces a `CARGO_BUILD_INCREMENTAL` set through `commonArgs`, and `overrides.<builder>` still has the last word.
        The cost is larger workspace bases.
      '';
    };

    advisory-db = mkOption {
      type = types.nullOr types.path;
      default = defaults.advisory-db;
      example = literalExpression "inputs.advisory-db";
      description = "The RustSec advisory database the audit check reads; only that check needs it.";
    };
  };
}
