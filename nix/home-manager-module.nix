# The Home Manager module, `programs.termfiles`: termfiles installed, its
# config and layouts linked into `~/.config/termfiles` from Nix (checked when
# built, by the flake's `lib`), and, if asked, termfiles as the desktop's file
# chooser through xdg-desktop-portal-termfilechooser. Nothing is written
# that an option does not ask for.
#
# The flake hands it its own outputs (`self`), for the package and `lib`.
self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (lib) mkEnableOption mkIf mkOption types;

  cfg = config.programs.termfiles;
  chooser = cfg.fileChooser;
  tf = self.lib;
  tomlType = (pkgs.formats.toml { }).type;

  # A layout given as attributes is made into a file; one given as a file
  # (from `termfiles.lib.mkLayout`, or written by hand) is checked as it is.
  layoutFile =
    name: layout:
    let
      args = {
        inherit pkgs;
        inherit (cfg) package;
        name = "termfiles-layout-${name}.toml";
      };
    in
    if builtins.isAttrs layout && !(lib.isDerivation layout) then
      tf.mkLayout (args // { inherit layout; })
    else
      tf.checkLayout (args // { file = layout; });

  configFile =
    if cfg.configFile != null then
      tf.checkConfig {
        inherit pkgs;
        inherit (cfg) package;
        file = cfg.configFile;
      }
    else
      tf.mkConfig {
        inherit pkgs;
        inherit (cfg) package settings;
      };
in
{
  options.programs.termfiles = {
    enable = mkEnableOption "termfiles, a file manager with a terminal built into it";

    package = mkOption {
      type = types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "termfiles.packages.\${system}.default";
      description = "The termfiles package, which also checks the files made.";
    };

    settings = mkOption {
      type = tomlType;
      default = { };
      example = lib.literalExpression ''
        {
          files.vim-keys = true;
          layouts.default.start = "work";
          keymap = [
            { keys = "ctrl-q"; action = "workspace::ClosePanel"; context = "Workspace"; }
          ];
        }
      '';
      description = ''
        `~/.config/termfiles/config.toml`, its sections as attributes (see
        the README's Configuration). It is checked when built, keymap rows
        and all. Left empty (and with no `configFile`), no config file is
        written.
      '';
    };

    configFile = mkOption {
      type = types.nullOr types.path;
      default = null;
      example = lib.literalExpression "./termfiles/config.toml";
      description = ''
        A config file to link as `~/.config/termfiles/config.toml` instead
        of one made from `settings`: written by hand, or made with
        `termfiles.lib.mkConfig`. It is checked when built.
      '';
    };

    layouts = mkOption {
      type = types.attrsOf (types.either types.path tomlType);
      default = { };
      example = lib.literalExpression ''
        {
          work = {
            version = 1;
            root.tabs = [ { files.dir = "~/src"; } ];
          };
          side = ./layouts/side.toml;
        }
      '';
      description = ''
        Layouts to link as `~/.config/termfiles/layouts/<name>.toml`, each
        as the file's TOML would have it, or a file (written by hand, or
        made with `termfiles.lib.mkLayout`). Each is checked when built.
        A layout linked here is read-only: saving over it from termfiles
        fails, and saving under another name is what is left.
      '';
    };

    fileChooser = {
      enable = mkEnableOption ''
        termfiles as the desktop's file chooser, for apps that ask the
        desktop portal for a file (a browser's Open or Save dialog), through
        xdg-desktop-portal-termfilechooser
      '';

      portalPackage = mkOption {
        type = types.package;
        default = pkgs.xdg-desktop-portal-termfilechooser;
        defaultText = lib.literalExpression "pkgs.xdg-desktop-portal-termfilechooser";
        description = "The termfilechooser portal.";
      };

      settings = mkOption {
        type =
          with types;
          attrsOf (oneOf [
            str
            int
            bool
          ]);
        default = { };
        example = {
          default_dir = "$HOME/Downloads";
          open_mode = "last";
        };
        description = ''
          More of the portal's `[filechooser]` config, laid over the `cmd`
          that runs termfiles, `default_dir = "$HOME"` and
          `create_help_file = 0`, which saving needs. See
          xdg-desktop-portal-termfilechooser(5). It is linked as
          `~/.config/xdg-desktop-portal-termfilechooser/config`.
        '';
      };

      desktops = mkOption {
        type = types.listOf types.str;
        default = [ "common" ];
        example = [ "gnome" ];
        description = ''
          The `xdg.portal.config` entries to choose termfilechooser for file
          choosing in: `common` is `portals.conf`, any other name is that
          desktop's `<name>-portals.conf`.

          A desktop's own `<name>-portals.conf` (from its package, among
          `xdg.portal.configPackages`) is read ahead of `portals.conf`, so
          on such a desktop name it here; the entry written then takes the
          place of the desktop's own file, so whatever that one chose for
          the other portals has to be set in it too:
          `xdg.portal.config.<name>.default = [ "gnome" "gtk" ];`, say.
        '';
      };
    };

    fileManager.enable = mkEnableOption ''
      termfiles as the desktop's file manager: it answers
      `org.freedesktop.FileManager1` on the session bus, which "Reveal in
      file manager" and the portal's OpenDirectory call, from a D-Bus
      service file under `~/.local/share`, read ahead of Dolphin's or
      Nautilus's. It also names termfiles for `inode/directory` in
      `xdg.mimeApps`, which applies once `xdg.mimeApps.enable` is set
    '';
  };

  config = mkIf cfg.enable (
    lib.mkMerge [
      {
        assertions = [
          {
            assertion = cfg.configFile == null || cfg.settings == { };
            message = "programs.termfiles: set `settings` or `configFile`, not both.";
          }
        ];

        # The package brings its `.desktop` file and icon with it.
        home.packages = [ cfg.package ];

        xdg.configFile =
          lib.optionalAttrs (cfg.configFile != null || cfg.settings != { }) {
            "termfiles/config.toml".source = configFile;
          }
          // lib.mapAttrs' (
            name: layout: lib.nameValuePair "termfiles/layouts/${name}.toml" { source = layoutFile name layout; }
          ) cfg.layouts;
      }
      (mkIf chooser.enable {
        xdg.portal = {
          enable = true;
          extraPortals = [ chooser.portalPackage ];
          config = lib.genAttrs chooser.desktops (_: {
            "org.freedesktop.impl.portal.FileChooser" = [ "termfilechooser" ];
          });
        };
        xdg.configFile."xdg-desktop-portal-termfilechooser/config" = {
          text = lib.generators.toINI { } {
            filechooser = {
              cmd = "${cfg.package}/share/termfiles/termfilechooser-wrapper.sh";
              default_dir = "$HOME";
              # Off, or the portal puts a file of its own at the name to
              # save as: termfiles says the name is taken, and saving as
              # another fails and leaves that file behind.
              create_help_file = 0;
            }
            // chooser.settings;
          };
          # The portal reads its config only as it starts, and runs for as long
          # as the desktop session: left alone, it goes on running the termfiles
          # it started with, which refuses the settings newer ones have. One
          # not running reads this when it is next called. Run by NixOS at
          # boot, this has no XDG_RUNTIME_DIR, and may have no session yet.
          onChange = ''
            XDG_RUNTIME_DIR="''${XDG_RUNTIME_DIR:-/run/user/$(id -u)}" \
              ${config.systemd.user.systemctlPath} --user try-restart \
              xdg-desktop-portal-termfilechooser.service || true
          '';
        };
      })
      (mkIf cfg.fileManager.enable {
        # D-Bus starts it when called, and it ends when not (`termfiles
        # file-manager serve`).
        xdg.dataFile."dbus-1/services/org.freedesktop.FileManager1.service".text = ''
          [D-BUS Service]
          Name=org.freedesktop.FileManager1
          Exec=${cfg.package}/bin/termfiles file-manager serve
        '';
        xdg.mimeApps.defaultApplications."inode/directory" = [ "termfiles.desktop" ];
      })
    ]
  );
}
