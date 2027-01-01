# SPDX-License-Identifier: AGPL-3.0-or-later
# Tests of modules/darwin-homebrew.nix – evaluated only (flake output `checks`, `nix flake check`), on every system.
# → the names of the tests that failed (none: all passed).
{ lib, nix-darwin, nix-homebrew }:

let
  textOf = modules: (nix-darwin.lib.darwinSystem {
    modules = [ ../modules/darwin-homebrew.nix { nixpkgs.hostPlatform = "aarch64-darwin"; system.stateVersion = 6; } ] ++ modules;
  }).config.system.activationScripts.homebrew.text;
  homebrew = settings: [
    nix-homebrew.darwinModules.nix-homebrew
    { system.primaryUser = "someone"; nix-homebrew = { enable = true; user = "someone"; } // settings; }
  ];

  folder = prefix: "/usr/bin/install -d -o someone -g admin -m 0775 ${prefix}/libexec\n";
  has = lib.hasInfix;
  # `a` comes before `b`, each once
  before = a: b: text:
    let parts = lib.splitString a text; in
    builtins.length parts == 2 && !(has b (builtins.head parts)) && builtins.length (lib.splitString b (lib.last parts)) == 2;

  plain = textOf (homebrew { });
  rosetta = textOf (homebrew { enableRosetta = true; });
  bundle = textOf (homebrew { } ++ [{ homebrew = { enable = true; brews = [ "git" ]; }; }]);
  tests = {
    "homebrew: libexec after nix-homebrew's own folders" = before "-setup-homebrew\n" (folder "/opt/homebrew") plain;
    "homebrew: only the enabled prefixes" = !(has (folder "/usr/local") plain);
    "homebrew: every enabled prefix" = has (folder "/opt/homebrew") rosetta && has (folder "/usr/local") rosetta;
    "homebrew: libexec before formulae are installed" = before (folder "/opt/homebrew") "brew bundle --file" bundle;
    "homebrew: nothing without nix-homebrew" = !(has "libexec" (textOf [ ]));
    "homebrew: nothing when it is off" = !(has "libexec" (textOf (homebrew { enable = false; })));
  };
in
builtins.attrNames (lib.filterAttrs (_: passed: !passed) tests)
