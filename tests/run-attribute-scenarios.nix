# Attributes that a run carries by its guard and by its profile.
{
  lib,
  devWith,
  release,
  guarded,
  unguarded,
  checkGuard,
  fails,
}:
let
  dev = devWith { };
  installAttrs = [
    "doNotRemoveReferencesToVendorDir"
    "doNotRemoveReferencesToRustToolchain"
    "dontStrip"
  ];
in
assert lib.assertMsg (
  guarded.allowSubstitutes == false
) "a guarded run must not be looked up in binary caches";
assert lib.assertMsg (!(dev ? allowSubstitutes)) "an unguarded run must stay open to binary caches";
assert lib.assertMsg (
  lib.all (attr: dev.${attr} == true) installAttrs && !lib.any (attr: release ? ${attr}) installAttrs
) "only the dev package run keeps references and debug info";
assert lib.assertMsg (
  dev.doRemapPathPrefix == false && !(release ? doRemapPathPrefix)
) "only the dev package run sets doRemapPathPrefix, and it stays off without a request to remap";
assert lib.assertMsg (
  (devWith { doRemapPathPrefix = true; }).doRemapPathPrefix == true
) "the dev package run remaps when commonArgs asks for it";
assert lib.assertMsg (
  (devWith { dontStrip = true; }).doRemapPathPrefix == true
) "the dev package run remaps when commonArgs sets only dontStrip";
assert lib.assertMsg (
  (devWith {
    doRemapPathPrefix = false;
    dontStrip = true;
  }).doRemapPathPrefix == false
) "the dev package run keeps remapping off when commonArgs says so";
assert lib.assertMsg (
  (devWith {
    doRemapPathPrefix = null;
    dontStrip = true;
  }).doRemapPathPrefix == true
) "the dev package run falls back to dontStrip when doRemapPathPrefix is null";
assert lib.assertMsg (
  (devWith { dontStrip = null; }).doRemapPathPrefix == false
) "the dev package run keeps remapping off when dontStrip is null";
assert lib.assertMsg (fails (checkGuard unguarded)
  .drvPath) "a run without the guard passes the guard assertion";
assert lib.assertMsg (
  (checkGuard guarded).drvPath == guarded.drvPath
) "a guarded run fails the guard assertion";
true
