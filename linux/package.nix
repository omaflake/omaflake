# SPDX-License-Identifier: AGPL-3.0-or-later
# omaflake's Linux app (crates/omaflake-gui, binary `omaflake`) with the CLI `omaf` it starts the core service with
# (plan B119, docs/linux.md). iced draws with wgpu (Vulkan, else OpenGL) and winit opens its window on Wayland or X11
# – all of them load their libraries at run time, so the wrapper puts them on LD_LIBRARY_PATH. The VMs' clipboard
# (`omaf bridge`, plan B126) uses wl-clipboard or xclip: the wrappers of both programs append them to PATH (one the
# user has comes first). MIDI (`omaf bridge --midi`, plan B161) loads libasound.so.2 at run time (dlopen, no link
# dependency): the wrappers of both programs put alsa-lib on LD_LIBRARY_PATH.
{ lib, rustPlatform, cmake, makeWrapper, wayland, libxkbcommon, vulkan-loader, libGL, libx11, libxcursor, libxi
, libxrandr, libxcb, fontconfig, wl-clipboard, xclip, alsa-lib }:

let
  runtimeLibs = [ wayland libxkbcommon vulkan-loader libGL libx11 libxcursor libxi libxrandr libxcb fontconfig alsa-lib ];
  cargo = builtins.fromTOML (builtins.readFile ../Cargo.toml);
in
rustPlatform.buildRustPackage {
  pname = "omaflake-gui";
  version = cargo.workspace.package.version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../rustfmt.toml
      ../crates
      ../brand/png
      ../brand/svg
      ../brand/tokens.toml
      ./omaflake.desktop
      # The image flake: omaf's default when no flake is set, as Contents/Resources/nix in the Mac app (plan B131)
      (lib.fileset.difference ../nix (lib.fileset.unions [
        (lib.fileset.maybeMissing ../nix/local)
        (lib.fileset.maybeMissing ../nix/agent/target)
      ]))
    ];
  };
  cargoLock.lockFile = ../Cargo.lock;

  cargoBuildFlags = [ "-p" "omaflake-gui" "-p" "omaflake" ];
  # The tests run with `cargo test` in development (some need a data folder, Nix or QEMU)
  doCheck = false;

  # cmake builds aws-lc (authors' signatures); there is no CMake project here to configure
  nativeBuildInputs = [ cmake makeWrapper ];
  dontUseCmakeConfigure = true;
  # AWS-LC as its crate brings it, the version the tests run with, not the one of nixpkgs, which its hook asks for
  preBuild = ''
    export AWS_LC_SYS_USE_SYSTEM=0
  '';

  postInstall = ''
    install -Dm644 linux/omaflake.desktop $out/share/applications/omaflake.desktop
    for size in 16 32 64 128 256 512; do
      install -Dm644 brand/png/icon/omaflake-icon-$size.png $out/share/icons/hicolor/''${size}x''${size}/apps/omaflake.png
    done
    install -Dm644 brand/svg/omaflake-icon.svg $out/share/icons/hicolor/scalable/apps/omaflake.svg
    # The licences of what others made and is in the two programs; the Doctor page opens this file
    install -Dm644 crates/omaflake-gui/licenses.txt -t $out/share/doc/omaflake
    mkdir -p $out/share/omaflake && cp -r nix $out/share/omaflake/nix
    wrapProgram $out/bin/omaflake --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath runtimeLibs} \
      --suffix PATH : ${lib.makeBinPath [ wl-clipboard xclip ]}
    # omaf runs the bridge too (omaf start from a terminal): the same clipboard tools (plan B129) and alsa-lib for MIDI
    wrapProgram $out/bin/omaf --suffix PATH : ${lib.makeBinPath [ wl-clipboard xclip ]} \
      --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath [ alsa-lib ]}
  '';

  meta = {
    description = "Clean, disposable NixOS VMs – omaflake's Linux app and CLI";
    homepage = "https://omaflake.dev";
    license = lib.licenses.agpl3Plus;
    mainProgram = "omaflake";
    platforms = [ "aarch64-linux" "x86_64-linux" ];
  };
}
