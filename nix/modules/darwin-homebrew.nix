# SPDX-License-Identifier: AGPL-3.0-or-later
# Homebrew in macOS guests (plan BM31): what nix-homebrew leaves out, for every module that brings it, whatever its
# catalog. Homebrew creates <prefix>/libexec itself, as the user, before a formula's post-install step – but
# nix-homebrew makes the prefix root's (0755) and does not create that folder, so the step failed with "Permission
# denied" and `brew install` with it. Made right after nix-homebrew's own folders, with their owner and mode, and before
# nix-darwin installs formulae. Goes once nix-homebrew creates the folder.
{ config, lib, options, ... }:

let
  cfg = config.nix-homebrew;
  prefixes = lib.filter (p: p.enable) (builtins.attrValues cfg.prefixes);
in
{
  # nix-homebrew's options are there only when a module of the recipe imports it
  config = lib.optionalAttrs (options ? nix-homebrew) {
    system.activationScripts.setup-homebrew.text = lib.mkIf cfg.enable (lib.mkAfter (lib.concatMapStrings (p: ''
      /usr/bin/install -d -o ${lib.escapeShellArg cfg.user} -g ${lib.escapeShellArg cfg.group} -m 0775 ${lib.escapeShellArg "${p.prefix}/libexec"}
    '') prefixes));
  };
}
