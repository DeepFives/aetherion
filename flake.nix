{
  description = "Aetherion: generative space-water ambient synthesizer (Rust + macroquad + cpal)";

  inputs = {
    nixpkgs.url = "https://flakehub.com/f/NixOS/nixpkgs/0.1"; # unstable Nixpkgs
    fenix = {
      url = "https://flakehub.com/f/nix-community/fenix/0.1";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { self, ... }@inputs:

    let
      supportedSystems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];

      forEachSupportedSystem =
        f:
        inputs.nixpkgs.lib.genAttrs supportedSystems (
          system:
          f {
            inherit system;
            pkgs = import inputs.nixpkgs {
              inherit system;
              overlays = [
                inputs.self.overlays.default
              ];
            };
          }
        );

      # Native graphics/audio libraries required by macroquad and cpal on Linux
      # (spec section 5). miniquad dlopen()s the X11 family at runtime, so they
      # must also be reachable through LD_LIBRARY_PATH (see shellHook).
      nativeLibs =
        pkgs:
        with pkgs;
        inputs.nixpkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [
          alsa-lib
          libjack2
          libGL
          libxkbcommon
          wayland
          libx11
          libxi
          libxcursor
          libxrandr # dlopen'd by miniquad alongside libx11
        ];
    in
    {
      overlays.default = final: prev: {
        rustToolchain =
          with inputs.fenix.packages.${prev.stdenv.hostPlatform.system};
          combine (
            with stable;
            [
              clippy
              rustc
              cargo
              rustfmt
              rust-src
            ]
          );
      };

      packages = forEachSupportedSystem (
        { pkgs, system }:
        {
          default = pkgs.rustPlatform.buildRustPackage {
            pname = "aetherion";
            version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).package.version;
            src = ./.;

            cargoLock.lockFile = ./Cargo.lock;

            # pkg-config is needed to locate native libs at build time
            nativeBuildInputs = [ pkgs.pkg-config ];

            # Graphics and audio libraries (Linux-only; noop on Darwin via nativeLibs guard)
            buildInputs = nativeLibs pkgs;
          };
        }
      );

      devShells = forEachSupportedSystem (
        { pkgs, system }:
        {
          default = pkgs.mkShell {
            packages =
              with pkgs;
              [
                rustToolchain
                pkg-config
                cargo-deny
                cargo-edit
                cargo-watch
                rust-analyzer
                self.formatter.${system}
              ]
              ++ nativeLibs pkgs;

            env = {
              # Required by rust-analyzer
              RUST_SRC_PATH = "${pkgs.rustToolchain}/lib/rustlib/src/rust/library";
            };

            shellHook = ''
              export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath (nativeLibs pkgs)}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
            '';
          };
        }
      );

      formatter = forEachSupportedSystem ({ pkgs, ... }: pkgs.nixfmt-tree);
    };
}
