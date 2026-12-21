# Attributes that a run carries by its guard and by its profile.
{
  lib,
  dev,
  release,
  guarded,
}:
let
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
) "only the dev package run sets doRemapPathPrefix, to keep the source remapping off";
true
