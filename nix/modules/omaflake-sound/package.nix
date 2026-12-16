# SPDX-License-Identifier: AGPL-3.0-or-later
# omaflake Sound (plan B209): the CoreAudio plug-in OmaflakeSound.driver for macOS guests and omaflake-sound-default.
# The bundle is signed ad hoc in the guest when it is installed (nix-darwin activation, darwin-guest.nix): the
# linker's ad hoc signature covers the binary only, coreaudiod loaded a bundle sealed with codesign (checked with SIP
# on, 2026-12-16).
{ lib, stdenv }:

stdenv.mkDerivation {
  pname = "omaflake-sound";
  version = "0.1.0";
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [ ./OmaflakeSound.c ./omaflake-sound-default.c ./Info.plist ];
  };
  buildPhase = ''
    runHook preBuild
    $CC -O2 -Wall -Wextra -bundle -framework CoreAudio -framework CoreFoundation -o OmaflakeSound OmaflakeSound.c
    $CC -O2 -Wall -Wextra -framework CoreAudio -framework CoreFoundation -o omaflake-sound-default omaflake-sound-default.c
    runHook postBuild
  '';
  installPhase = ''
    runHook preInstall
    mkdir -p "$out/Library/Audio/Plug-Ins/HAL/OmaflakeSound.driver/Contents/MacOS" "$out/bin"
    cp Info.plist "$out/Library/Audio/Plug-Ins/HAL/OmaflakeSound.driver/Contents/"
    cp OmaflakeSound "$out/Library/Audio/Plug-Ins/HAL/OmaflakeSound.driver/Contents/MacOS/"
    cp omaflake-sound-default "$out/bin/"
    runHook postInstall
  '';
  meta = {
    description = "omaflake Sound: a macOS guest's sound to the Mac over vsock, past the VM's sound device";
    license = lib.licenses.agpl3Plus;
    platforms = lib.platforms.darwin;
  };
}
