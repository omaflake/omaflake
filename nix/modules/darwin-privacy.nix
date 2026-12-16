# SPDX-License-Identifier: AGPL-3.0-or-later
# Microphone and camera for apps in unchained macOS guests (plan B210). With AMFI out of the way
# (`amfi_get_out_of_my_way=1`, the unchained images of B190) every process carries the platform-binary flag, and tccd
# lets only Apple-signed platform binaries ask: every other app – ad hoc or Developer ID – is denied the microphone and
# the camera without a prompt ("CS_PLATFORM_BINARY set but not AppleSigned; prompt policy is Deny", checked in a
# macOS 27.2.1 guest). System Integrity Protection is off there too, so root may write the user's TCC database: this
# daemon allows the apps named here (bundle IDs), at boot and whenever /Applications changes. In a guest with SIP on it
# does nothing – there the apps ask as usual.
# The rows: service, client (bundle ID), client_type 0, auth_value 2 (allowed), auth_reason 3 (as a user's choice),
# auth_version 1, and the app's designated requirement when the app is there (`codesign -d -r-` → `csreq -b`), else
# none – tccd honours such a row and adds the app's requirement at its first use. Checked in an unchained macOS 27.2.1
# guest with an ad hoc signed probe app: denied without the row ("prompt policy is Deny"), allowed with it after
# tccd's restart, with and without a requirement.
{ config, lib, pkgs, settings, ... }:

let
  cfg = config.omaflake.privacy;
  user = settings.macUser;
  # omaflake's own programs that need them: "omaflake Test" of the catalog's lab module (org.omaflake.test)
  own = [ "org.omaflake.test" ];
  microphone = lib.unique (own ++ cfg.microphone);
  camera = lib.unique (own ++ cfg.camera);
  tccPath = "Library/Application Support/com.apple.TCC/TCC.db";
  homeDb = "/Users/${user}/${tccPath}";
  script = pkgs.writeText "omaflake-privacy.sh" ''
    set -u
    exec >> /var/log/omaflake-privacy.log 2>&1
    /usr/sbin/nvram boot-args 2>/dev/null | /usr/bin/grep -q amfi_get_out_of_my_way=1 || exit 0
    /usr/bin/csrutil status 2>/dev/null | /usr/bin/grep -q disabled || exit 0
    # The user's database: macOS 27 keeps it in a protected container of the user's
    # (/private/var/containers/Data/ProtectedSystem/<id>/Data/Library/…, found from tccd's open files in a 27.2.1
    # guest), older versions in the home folder; it is there from the first login
    dbs() {
      for f in ${lib.escapeShellArg homeDb} /private/var/containers/Data/ProtectedSystem/*/Data/${lib.escapeShellArg tccPath}; do
        [ -f "$f" ] && [ "$(/usr/bin/stat -f %Su "$f")" = ${lib.escapeShellArg user} ] && printf '%s\n' "$f"
      done
    }
    n=0
    while [ -z "$(dbs)" ] && [ "$n" -lt 60 ]; do n=$((n + 1)); /bin/sleep 5; done
    [ -n "$(dbs)" ] || { echo "$(/bin/date '+%F %T') no TCC database yet"; exit 0; }
    # The app's folder for a bundle ID: /Applications (one level and its folders), else none
    app_of() {
      for a in /Applications/*.app /Applications/*/*.app; do
        [ -f "$a/Contents/Info.plist" ] || continue
        id=$(/usr/bin/plutil -extract CFBundleIdentifier raw -o - "$a/Contents/Info.plist" 2>/dev/null) || continue
        [ "$id" = "$1" ] && { printf '%s\n' "$a"; return 0; }
      done
      return 1
    }
    /bin/rm -f /tmp/omaflake-privacy.changed
    allow() { # service, bundle ID
      req=NULL
      if app=$(app_of "$2"); then
        # An ad hoc signed app shows its implicit requirement (its cdhash) as a comment
        dr=$(/usr/bin/codesign -d -r- "$app" 2>/dev/null | /usr/bin/sed -n 's/^# *designated => //p; s/^designated => //p')
        if [ -n "$dr" ] && printf '%s' "$dr" | /usr/bin/csreq -r- -b /tmp/omaflake-privacy.csreq 2>/dev/null; then
          req="X'$(/usr/bin/xxd -p /tmp/omaflake-privacy.csreq | /usr/bin/tr -d '\n')'"
        fi
      fi
      dbs | while IFS= read -r db; do
        # Kept as it is when it is allowed already: without a requirement tccd adds the app's at its first use
        have=$(/usr/bin/sqlite3 "$db" "SELECT auth_value FROM access WHERE service = '$1' AND client = '$2' AND client_type = 0;" 2>/dev/null)
        [ "$have" = 2 ] && continue
        if /usr/bin/sqlite3 "$db" "INSERT OR REPLACE INTO access (service, client, client_type, auth_value, auth_reason, auth_version, csreq, flags) VALUES ('$1', '$2', 0, 2, 3, 1, $req, 0);"; then
          echo "$(/bin/date '+%F %T') $1: $2 allowed''${app:+ ($app)}"
          : > /tmp/omaflake-privacy.changed
        fi
      done
    }
    ${lib.concatMapStrings (id: "allow kTCCServiceMicrophone ${lib.escapeShellArg id}\n") microphone}
    ${lib.concatMapStrings (id: "allow kTCCServiceCamera ${lib.escapeShellArg id}\n") camera}
    # The user's tccd reads the database again when it starts (a TERM alone does not restart it; launchd does)
    if [ -e /tmp/omaflake-privacy.changed ]; then
      /bin/launchctl kickstart -k "gui/$(/usr/bin/id -u ${lib.escapeShellArg user})/com.apple.tccd"
    fi
    exit 0
  '';
in
{
  options.omaflake.privacy = {
    microphone = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [ "com.microsoft.teams2" ];
      description = "Bundle IDs of apps that get the microphone without asking in unchained macOS guests (plan B210)";
    };
    camera = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [ "com.microsoft.teams2" ];
      description = "Bundle IDs of apps that get the camera without asking in unchained macOS guests (plan B210)";
    };
  };

  config.launchd.daemons.omaflake-privacy.serviceConfig = {
    ProgramArguments = [ "/bin/sh" "-c" "/bin/wait4path /nix/store && exec /bin/sh ${script}" ];
    RunAtLoad = true;
    WatchPaths = [ "/Applications" ];
  };
}
