{
  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs/nixpkgs-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    crane.url = "github:ipetkov/crane";
    # The Ghostty sources libghostty-vt-sys builds, at the commit its build
    # script pins (`GHOSTTY_COMMIT` in its build.rs; change both together).
    # A Nix build has no network for the script to fetch them with.
    ghostty = {
      url = "github:ghostty-org/ghostty/a887df42c56f6de86c0fe6da9c4eeca37931e083";
      flake = false;
    };
  };

  outputs = {
    self,
    nixpkgs,
    flake-utils,
    rust-overlay,
    crane,
    ghostty,
    ...
  }:
    # Config and layout files made from Nix, checked when built, and the
    # Home Manager module, `programs.termfiles` (see the README's Nix and
    # Home Manager section).
    {
      lib = import ./nix/lib.nix self;
      homeManagerModules.default = import ./nix/home-manager-module.nix self;
    }
    // flake-utils.lib.eachDefaultSystem (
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
            # The shell integration, built in (`crates/termfiles/core/src/shells.rs`).
            ./shell
            # The icon, built in for X11 (`crates/termfiles/src/app_icon.rs`),
            # and with the .desktop file installed below.
            ./assets
          ];
        };

        # Mounts an archive as a folder, writably (`crates/termfiles/core/src/
        # archives/mounter.rs`): its path is built in, so termfiles finds it
        # without it being on PATH.
        archivemount = "${pkgs.archivemount}/bin/archivemount";

        # Makes an archive of files (`crates/termfiles/core/src/
        # compress.rs`), in whatever format libarchive writes: built in too.
        bsdtar = "${pkgs.libarchive}/bin/bsdtar";

        # Play a preview's sounds and videos (`crates/panes/preview/core/src/
        # media`): built in too, unless the `media` feature is left out.
        ffmpeg = "${pkgs.ffmpeg-headless}/bin/ffmpeg";
        ffprobe = "${pkgs.ffmpeg-headless}/bin/ffprobe";

        # The programs the tests run, built in so that they run the same
        # everywhere, rather than whatever the system has in /bin
        # (`crates/termfiles/core/src/test_programs.rs` and
        # `crates/panes/terminal/core/tests/programs/mod.rs`). bash with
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

        # The Zig packages Ghostty's build reads, fetched ahead of it (zon2nix,
        # as Ghostty's own package does), for `zig build --system`.
        ghosttyZigDeps = pkgs.callPackage "${ghostty}/build.zig.zon.nix" {
          name = "ghostty-zig-packages";
          zig_0_15 = zig;
        };

        commonArgs = testPrograms // {
          # libghostty-vt-sys builds these, rather than fetching them.
          GHOSTTY_SOURCE_DIR = "${ghostty}";
          GHOSTTY_ZIG_SYSTEM_DIR = "${ghosttyZigDeps}";
          inherit src;
          strictDeps = true;
          # fontconfig is found by pkg-config (see the dev shell).
          buildInputs = gpuiLibs ++ runtimeLibs ++ [pkgs.fontconfig];
          nativeBuildInputs = [zig pkgs.pkg-config];
          ZIG = "${zig}/bin/zig";
          TERMFILES_ARCHIVEMOUNT = archivemount;
          TERMFILES_BSDTAR = bsdtar;
          TERMFILES_FFMPEG = ffmpeg;
          TERMFILES_FFPROBE = ffprobe;
        };
        # `features` are the Cargo features to build with, or null for the
        # default ones (`crates/termfiles/Cargo.toml`).
        buildCrate = crate: {features ? null}: let
          path = root + "/crates/${crate}";
          featureArgs =
            lib.optionalString (features != null)
            " --no-default-features --features ${lib.escapeShellArg (lib.concatStringsSep "," features)}";
          cargoArtifacts = craneLib.buildDepsOnly (commonArgs
            // {
              pname = "deps";
              version = "0.0.0";
            }
            # The features left out are not compiled here either.
            // lib.optionalAttrs (features != null) {
              cargoExtraArgs = "-p ${crate}${featureArgs}";
            });
        in
          craneLib.buildPackage (commonArgs
            // {
              inherit src cargoArtifacts;
              inherit (craneLib.crateNameFromCargoToml {src = path;}) pname version;
              cargoExtraArgs = "-p ${crate}${featureArgs}";
              # The tests are run in the dev shell (`cargo test`); some need
              # a pty and real programs, which the build sandbox may not give.
              doCheck = false;
              nativeBuildInputs = commonArgs.nativeBuildInputs ++ [pkgs.makeWrapper];
              # GL, Vulkan and Wayland are opened at run time (dlopen), so the
              # binary is not linked to them: they are put on its library path,
              # as the dev shell does.
              # The wrapper that makes termfiles the file chooser of
              # xdg-desktop-portal-termfilechooser, running this termfiles.
              # The .desktop file and its icon, by which a desktop lists
              # termfiles and finds the icon of its windows (by app id).
              postInstall = ''
                install -Dm644 assets/termfiles.desktop $out/share/applications/termfiles.desktop
                install -Dm644 assets/termfiles.svg $out/share/icons/hicolor/scalable/apps/termfiles.svg
                install -Dm755 shell/termfilechooser-wrapper.sh $out/share/termfiles/termfilechooser-wrapper.sh
                substituteInPlace $out/share/termfiles/termfilechooser-wrapper.sh \
                  --replace-fail '"''${TERMFILES:-termfiles}"' "\"\''${TERMFILES:-$out/bin/termfiles}\""
              '';
              postFixup = ''
                for bin in $out/bin/*; do
                  wrapProgram "$bin" --prefix LD_LIBRARY_PATH : "${lib.makeLibraryPath (runtimeLibs ++ [pkgs.libxkbcommon])}"
                done
              '';
            });
      in {
        devShells.default = pkgs.mkShell (testPrograms // {
          packages =
            [custom-rust-bin zig]
            ++ gpuiLibs
            ++ runtimeLibs
            # gpui-pre 0.3.9 reaches fontconfig through `yeslogic-fontconfig-sys`,
            # whose build script probes with pkg-config; the crates.io `gpui`
            # 0.2.2 did not.
            ++ [pkgs.pkg-config pkgs.fontconfig];

          ZIG = "${zig}/bin/zig";
          TERMFILES_ARCHIVEMOUNT = archivemount;
          TERMFILES_BSDTAR = bsdtar;
          TERMFILES_FFMPEG = ffmpeg;
          TERMFILES_FFPROBE = ffprobe;

          shellHook = ''
            export LD_LIBRARY_PATH="${lib.makeLibraryPath runtimeLibs}:''${LD_LIBRARY_PATH:-}"
          '';
        });

        packages = rec {
          default = termfiles;
          # With other features: `termfiles.override { features = ["pdf"]; }`.
          termfiles = lib.makeOverridable (buildCrate "termfiles") {};
        };
      }
    );
}
