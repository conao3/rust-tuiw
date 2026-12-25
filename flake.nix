{
  description = "Rust development environment";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    flake-parts.url = "github:hercules-ci/flake-parts";
    treefmt-nix = {
      url = "github:numtide/treefmt-nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = inputs @ {flake-parts, ...}:
    flake-parts.lib.mkFlake {inherit inputs;} {
      systems = ["x86_64-linux" "aarch64-darwin"];

      imports = [
        inputs.treefmt-nix.flakeModule
      ];

      perSystem = {
        pkgs,
        system,
        ...
      }: let
        overlay = final: prev: let
          rustc = prev.rustc;
          cargo = prev.cargo;
          rust-analyzer = prev.rust-analyzer;
          clippy = prev.clippy;
          rustfmt = prev.rustfmt;
        in {
          inherit rustc cargo rust-analyzer clippy rustfmt;
        };
        pkgs = import inputs.nixpkgs {
          inherit system;
          overlays = [overlay];
        };
      in {
        packages.default = pkgs.rustPlatform.buildRustPackage {
          pname = "tuiw";
          version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).package.version;
          src = ./.;
          cargoLock = {
            lockFile = ./Cargo.lock;
          };
          nativeBuildInputs = [pkgs.makeWrapper];
          nativeCheckInputs = [pkgs.tmux];
          # A tmux on the user's PATH takes precedence, so that the client matches a running server.
          postInstall = ''
            wrapProgram $out/bin/tuiw --suffix PATH : ${pkgs.lib.makeBinPath [pkgs.tmux]}
          '';
          meta = {
            description = "TUI applications wrapper with tmux for headless operation";
            homepage = "https://github.com/conao3/rust-tuiw";
            license = pkgs.lib.licenses.asl20;
            mainProgram = "tuiw";
          };
        };

        devShells.default = pkgs.mkShell {
          packages = with pkgs; [
            rustc
            cargo
            rust-analyzer
            clippy
            rustfmt
            cargo-watch
            cargo-edit
            tmux
          ];
        };

        treefmt = {
          projectRootFile = "flake.nix";
          programs = {
            rustfmt.enable = true;
            alejandra.enable = true;
          };
        };
      };
    };
}
