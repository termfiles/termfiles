{
  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs/nixpkgs-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    crane.url = "github:ipetkov/crane";
  };

  outputs = {
    nixpkgs,
    flake-utils,
    rust-overlay,
    crane,
    ...
  }:
    flake-utils.lib.eachDefaultSystem (
      system: let
        pkgs = import nixpkgs {
          inherit system;
          overlays = [rust-overlay.overlays.default];
        };
        lib = pkgs.lib;

        custom-rust-bin = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
        craneLib = (crane.mkLib pkgs).overrideToolchain custom-rust-bin;

        # libghostty-vt-sys builds the vendored Ghostty sources with Zig, and the
        # pinned Ghostty commit requires exactly v0.15.2 (`pkgs.zig` has since
        # moved to 0.16, whose std.Build API the sources do not accept yet).
        zig = pkgs.zig_0_15;

        # gpui links xcb/xkbcommon and needs a GL/EGL + wayland stack at runtime.
        # libghostty-vt compiles vendored Ghostty sources with Zig (see build.rs).
        gpuiLibs = with pkgs; [
          libxkbcommon
          libxcb
          libxcb-util
          libxcb-wm
          xcbutilcursor
          xcbutilimage
          xcbutilrenderutil
          xcbutilerrors
          xorgproto
        ];
        runtimeLibs = with pkgs; [
          libGL
          vulkan-loader
          wayland
        ];

        root = ./.;
        src = lib.fileset.toSource {
          inherit root;
          fileset = lib.fileset.unions [
            (craneLib.fileset.commonCargoSources root)
          ];
        };

        # Mounts an archive as a folder, writably (`crates/termfiles/src/
        # archives/mounter.rs`): its path is built in, so termfiles finds it
        # without it being on PATH.
        archivemount = "${pkgs.archivemount}/bin/archivemount";

        # Makes an archive of files (`crates/termfiles/src/panels/
        # compress/mod.rs`), in whatever format libarchive writes: built in too.
        bsdtar = "${pkgs.libarchive}/bin/bsdtar";

        # The programs the tests run, built in so that they run the same
        # everywhere, rather than whatever the system has in /bin
        # (`crates/termfiles/src/test_programs.rs` and
        # `crates/termfiles-terminal/tests/programs/mod.rs`). bash with
        # readline: a Nix dev shell's own is built without it.
        testPrograms = {
          TERMFILES_TEST_SH = "${pkgs.bash}/bin/sh";
          TERMFILES_TEST_CAT = "${pkgs.coreutils}/bin/cat";
          TERMFILES_TEST_SLEEP = "${pkgs.coreutils}/bin/sleep";
          TERMFILES_TEST_BASH = "${pkgs.bashInteractive}/bin/bash";
          TERMFILES_TEST_ZSH = "${pkgs.zsh}/bin/zsh";
          TERMFILES_TEST_FISH = "${pkgs.fish}/bin/fish";
          TERMFILES_TEST_NU = "${pkgs.nushell}/bin/nu";
        };

        commonArgs = testPrograms // {
          inherit src;
          strictDeps = true;
          buildInputs = gpuiLibs ++ runtimeLibs;
          nativeBuildInputs = [zig];
          ZIG = "${zig}/bin/zig";
          TERMFILES_ARCHIVEMOUNT = archivemount;
          TERMFILES_BSDTAR = bsdtar;
        };
        cargoArtifacts = craneLib.buildDepsOnly (commonArgs
          // {
            pname = "deps";
            version = "0.0.0";
          });
        individualCrateArgs =
          commonArgs
          // {
            inherit cargoArtifacts;
          };

        buildCrate = crate: let
          path = root + "/crates/${crate}";
        in
          craneLib.buildPackage (individualCrateArgs
            // {
              inherit src;
              inherit (craneLib.crateNameFromCargoToml {src = path;}) pname version;
              cargoExtraArgs = "-p ${crate}";
            });
      in {
        devShells.default = pkgs.mkShell (testPrograms // {
          packages =
            [custom-rust-bin zig]
            ++ gpuiLibs
            ++ runtimeLibs
            # gpui-pre 0.3.8 reaches fontconfig through `yeslogic-fontconfig-sys`,
            # whose build script probes with pkg-config; the crates.io `gpui`
            # 0.2.2 did not.
            ++ [pkgs.pkg-config pkgs.fontconfig];

          ZIG = "${zig}/bin/zig";
          TERMFILES_ARCHIVEMOUNT = archivemount;
          TERMFILES_BSDTAR = bsdtar;

          shellHook = ''
            export LD_LIBRARY_PATH="${lib.makeLibraryPath runtimeLibs}:''${LD_LIBRARY_PATH:-}"
          '';
        });

        packages = rec {
           default = termfiles;
           termfiles = buildCrate "termfiles";
        };
      }
    );
}
