# The guard of a run whose workspace base was built from another source.
{
  lib,
  pkgs,
  guard,
}:
let
  hook = import ./guard-hook.nix { inherit pkgs guard; };

  messageFormat = "--message-format json-render-diagnostics";
  toMessages = ''>"${hook.messages}"'';

  # Each builder's cargo command gets cargo's JSON messages into the messages file;
  # crane's build command already writes them to $cargoBuildLog.
  capture = {
    nextest = args: {
      cargoExtraArgs = "${args.cargoExtraArgs} --cargo-message-format json-render-diagnostics";
      cargoNextestExtraArgs = "${args.cargoNextestExtraArgs} ${toMessages}";
      partitions = 1;
      withLlvmCov = false;
    };
    doctest = args: {
      cargoExtraArgs = "${args.cargoExtraArgs} ${messageFormat}";
      cargoTestExtraArgs = ''${args.cargoTestExtraArgs} | tee "${hook.messages}" | sed '/^{"reason":/d' '';
    };
    clippy = args: {
      cargoExtraArgs = "${args.cargoExtraArgs} ${messageFormat}";
      cargoClippyExtraArgs = "${args.cargoClippyExtraArgs} ${toMessages}";
    };
    package = _: { };
  };

  /**
    Fails evaluation unless `drv` carries the guard hook and the guard output.
  */
  checkGuard =
    drv:
    lib.throwIfNot
      (lib.elem "guard" (drv.outputs or [ ]) && lib.elem hook (drv.nativeBuildInputs or [ ]))
      "crane-cargo: the run ${drv.name} inherits a workspace base but lacks the guard hook or the guard output"
      drv;
in
{
  /**
    Builds a run with `build` from crane arguments `args` on a base whose
    source is `source`. When that source differs from the run's, the run gets
    the guard: its hook, an empty second output `guard` that only a passing
    verify creates, and the capture of cargo's messages for `builder`.
    A guarded run is not looked up in binary caches.
  */
  guard =
    { builder, source }:
    build: args:
    if source == null || "${source}" == "${args.src}" then
      build args
    else
      checkGuard (
        build (
          args
          // {
            nativeBuildInputs = (args.nativeBuildInputs or [ ]) ++ [ hook ];
            outputs = lib.unique ((args.outputs or [ "out" ]) ++ [ "guard" ]);
            craneCargoBaseSource = source;
            allowSubstitutes = args.allowSubstitutes or false;
          }
          // capture.${builder} args
        )
      );

  inherit checkGuard;
}
