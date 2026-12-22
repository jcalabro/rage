{
  description = "rage - a chess engine";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { self, nixpkgs, rust-overlay }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
    in
    {
      devShells = forAllSystems (system:
        let
          pkgs = import nixpkgs {
            inherit system;
            overlays = [ rust-overlay.overlays.default ];
          };
          rust = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
          miri = pkgs.rust-bin.selectLatestNightlyWith (t: t.minimal.override {
            extensions = [ "miri" "rust-src" ];
          });
          python = pkgs.python314;
          common = [ python pkgs.uv pkgs.just pkgs.mold-unwrapped pkgs.git pkgs.curl pkgs.zstd ];
          env = {
            PYTHONDONTWRITEBYTECODE = "1";
            UV_PYTHON = "${python}/bin/python3";
            UV_PYTHON_PREFERENCE = "only-system";
            UV_PYTHON_DOWNLOADS = "never";
          };
        in
        {
          default = pkgs.mkShellNoCC ({
            packages = common ++ [ rust pkgs.cargo-mutants pkgs.ruff pkgs.ty pkgs.binutils ];
            RUST_SRC_PATH = "${rust}/lib/rustlib/src/rust/library";
            RAGE_SHELL = "default";
          } // env);
          miri = pkgs.mkShellNoCC ({
            packages = common ++ [ miri ];
            RAGE_SHELL = "miri";
          } // env);
          # Emulated processors, to check that each release build knows where it can run.
          release = pkgs.mkShellNoCC ({
            packages = common ++ [ rust pkgs.binutils pkgs.qemu-user ];
            RAGE_SHELL = "release";
          } // env);
          # A C compiler, only for building reference tools such as Fathom.
          reference = pkgs.mkShell ({
            packages = common ++ [ rust ];
            RAGE_SHELL = "reference";
          } // env);
        });
    };
}
