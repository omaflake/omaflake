# SPDX-License-Identifier: AGPL-3.0-or-later
# Unfree packages modules need (plan B215), on NixOS and macOS guests alike: each module adds the names of its unfree
# packages to `omaflake.unfree` (`lib.getName`, e.g. "vscode"), and one predicate allows exactly those. A module's own
# `nixpkgs.config.allowUnfreePredicate` does not work beside another one: nixpkgs.config is merged with
# recursiveUpdate, so the last predicate silently replaces the others and the first module's package is refused.
# A module that needs this option needs an omaflake whose image flake has it (0.9.5 and later).
{ config, lib, ... }:

{
  options.omaflake.unfree = lib.mkOption {
    type = lib.types.listOf lib.types.str;
    default = [ ];
    example = [ "vscode" "vscode-with-extensions" ];
    description = "Names (lib.getName) of the unfree packages modules need – merged from every module, allowed by one predicate.";
  };

  config = lib.mkIf (config.omaflake.unfree != [ ]) {
    nixpkgs.config.allowUnfreePredicate = pkg: builtins.elem (lib.getName pkg) config.omaflake.unfree;
  };
}
