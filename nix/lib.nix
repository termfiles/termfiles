# The flake's `lib`: termfiles' config and layout files made from Nix, each
# checked when it is built, by the termfiles it is for (`termfiles config
# check`, `termfiles layout check`), so a mistake fails the build rather than
# the next start. Each makes a file in the store and nothing more: where it
# goes, and whether it is used, is the caller's (the Home Manager module
# links them into `~/.config/termfiles`).
#
# The flake hands it its own outputs (`self`), for the package to default to.
self:
let
  defaultPackage = pkgs: self.packages.${pkgs.stdenv.hostPlatform.system}.default;

  # `file`, checked by `termfiles <what> check`, as a store file of its own.
  checked =
    {
      pkgs,
      what,
      name,
      file,
      package,
    }:
    pkgs.runCommand name { } ''
      ${package}/bin/termfiles ${what} check ${file}
      cp ${file} $out
    '';

  toml = pkgs: name: value: (pkgs.formats.toml { }).generate name value;
in
{
  # A `config.toml` from `settings`, its sections as attributes:
  #
  #   termfiles.lib.mkConfig {
  #     inherit pkgs;
  #     settings = {
  #       files.vim-keys = true;
  #       layouts.default.start = "work";
  #       keymap = [ { keys = "ctrl-q"; action = "workspace::ClosePanel"; context = "Workspace"; } ];
  #     };
  #   }
  mkConfig =
    {
      pkgs,
      settings,
      name ? "termfiles-config.toml",
      package ? defaultPackage pkgs,
    }:
    checked {
      inherit pkgs name package;
      what = "config";
      file = toml pkgs "${name}-unchecked" settings;
    };

  # A layout file from `layout`, as the file's TOML would have it:
  #
  #   termfiles.lib.mkLayout {
  #     inherit pkgs;
  #     layout = {
  #       version = 1;
  #       root.tabs = [ { files.dir = "~"; } ];
  #     };
  #   }
  mkLayout =
    {
      pkgs,
      layout,
      name ? "termfiles-layout.toml",
      package ? defaultPackage pkgs,
    }:
    checked {
      inherit pkgs name package;
      what = "layout";
      file = toml pkgs "${name}-unchecked" layout;
    };

  # A config file written by hand (`./config.toml`), checked the same way.
  checkConfig =
    {
      pkgs,
      file,
      name ? "termfiles-config.toml",
      package ? defaultPackage pkgs,
    }:
    checked {
      inherit pkgs name file package;
      what = "config";
    };

  # A layout file written by hand, checked the same way.
  checkLayout =
    {
      pkgs,
      file,
      name ? "termfiles-layout.toml",
      package ? defaultPackage pkgs,
    }:
    checked {
      inherit pkgs name file package;
      what = "layout";
    };
}
