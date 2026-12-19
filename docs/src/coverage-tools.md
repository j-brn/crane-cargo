# Coverage tools

cargo-llvm-cov needs `llvm-cov` and `llvm-profdata`. How to provide them depends on the toolchain.

## rust-overlay

Add the `llvm-tools` component:

```nix
craneLib = (crane.mkLib pkgs).overrideToolchain (
  p: p.rust-bin.stable.latest.minimal.override { extensions = [ "llvm-tools" ]; }
);
```

## fenix

```nix
craneLib = (crane.mkLib pkgs).overrideToolchain (
  p: fenix.packages.${p.stdenv.hostPlatform.system}.stable.withComponents [
    "cargo" "rustc" "rust-std" "llvm-tools"
  ]
);
```

## The rustc from nixpkgs

Point the tool at the LLVM that built rustc:

```nix
overrides.llvmCov = {
  LLVM_COV = lib.getExe' pkgs.rustc.llvmPackages.llvm "llvm-cov";
  LLVM_PROFDATA = lib.getExe' pkgs.rustc.llvmPackages.llvm "llvm-profdata";
};
```
