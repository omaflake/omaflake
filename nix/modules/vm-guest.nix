# SPDX-License-Identifier: AGPL-3.0-or-later
# Hardware abstraction for QEMU guests (UEFI, virtio; the system set by the image flake: aarch64 with HVF on a Mac, the
# host's architecture with KVM or TCG on a Linux host – plan B124)
# Replaces a machine-specific hardware-configuration.nix for images.
{ config, lib, pkgs, ... }:

let
  omaflakeAgent = pkgs.callPackage ../agent/package.nix { };
  # omaflake's loading screen, a Plymouth script theme (plymouth/: the script, and the images and layout
  # omaflake/brand's generate.py writes, copied by its copy.py)
  plymouthTheme = pkgs.runCommand "plymouth-theme-omaflake" { } ''
    dir=$out/share/plymouth/themes/omaflake
    mkdir -p $dir
    cp ${./plymouth}/*.png $dir/
    cat ${./plymouth/layout.script} ${./plymouth/omaflake.script} > $dir/omaflake.script
    cat > $dir/omaflake.plymouth <<EOF
    [Plymouth Theme]
    Name=omaflake
    Description=omaflake's loading screen
    ModuleName=script

    [script]
    ImageDir=$dir
    ScriptFile=$dir/omaflake.script
    EOF
  '';
in
{
  options.vm.shareFolder.enable = lib.mkOption {
    type = lib.types.bool;
    default = true;
    description = "Mount omaflake's volumes (one virtio-9p device each) at /Volumes/<tag>.";
  };

  options.vm.bootSplash.enable = lib.mkOption {
    type = lib.types.bool;
    default = true;
    description = "omaflake's loading screen while the guest boots (Plymouth) instead of a black window until the desktop.";
  };

  config = {
    nixpkgs.hostPlatform = lib.mkDefault "aarch64-linux";

    boot.loader.systemd-boot.enable = true;
    # No boot menu wait (plan B155): it cost five seconds of a black window at every start; a key held at boot still
    # shows it (systemd-boot), for an older generation
    boot.loader.timeout = lib.mkDefault 0;
    boot.loader.efi.canTouchEfiVariables = lib.mkDefault false;
    boot.initrd.availableKernelModules = [ "virtio_pci" "virtio_blk" "virtio_scsi" "xhci_pci" "usbhid" ];
    boot.growPartition = true;
    # Kernel and boot messages on the serial port too (omaflake writes it to serial.log; systemd starts a login there
    # for the last console): aarch64's firmware names its PL011 to the kernel (ACPI SPCR), x86_64's COM1 must be named
    boot.kernelParams = lib.mkMerge [
      (lib.mkIf pkgs.stdenv.hostPlatform.isx86_64 [ "console=tty0" "console=ttyS0,115200" ])
      # The loading screen (below): quiet, so no kernel or systemd lines are drawn over it. Plymouth draws only text
      # ("details") as soon as a serial console is active – ours is – unless told to ignore them (plymouth's
      # ply-device-manager.c, create_devices_from_terminals)
      (lib.mkIf config.vm.bootSplash.enable [
        "quiet"
        "splash"
        "plymouth.ignore-serial-consoles"
        "rd.udev.log_level=3"
        "udev.log_priority=3"
        "rd.systemd.show_status=auto"
      ])
    ];

    # File systems by label – labels must match the image build (see spec, M1)
    fileSystems."/" = lib.mkDefault {
      device = "/dev/disk/by-label/nixos";
      fsType = "ext4";
      autoResize = true;
    };
    fileSystems."/boot" = lib.mkDefault {
      device = "/dev/disk/by-label/ESP";
      fsType = "vfat";
      options = [ "umask=077" ];
    };

    # Names in omaflake's networks (plan B179): the switch answers mDNS for "<vm>.<network>.local"; glibc asks over
    # mDNS through nss-mdns (macOS guests do it by themselves)
    services.avahi = {
      enable = lib.mkDefault true;
      nssmdns4 = lib.mkDefault true;
    };
    # mdns4_minimal resolves only "<host>.local" (two labels, nss-mdns util.c `label_count(name) == 2`); the full
    # module after DNS takes any name in .local that /etc/mdns.allow allows
    system.nssDatabases.hosts = lib.mkAfter [ "mdns4" ];
    environment.etc."mdns.allow".text = ''
      .local.
      .local
    '';

    # Tunnels and services between VMs (plan B224): TCP from omaflake's networks between VMs (10.231.0.0/16) and from the
    # host through QEMU's user network (10.0.2.2 – a tunnel from this computer arrives there) is let in – the agent's
    # relays listen on any port a tunnel asks for, and every VM of a network reaches the services the others offer
    # there (spec §11.12). Nothing else gets in: the VM's NAT lets nothing in from outside omaflake.
    networking.firewall = lib.mkMerge [
      (lib.mkIf config.networking.nftables.enable {
        extraInputRules = "ip saddr { 10.231.0.0/16, 10.0.2.2 } meta l4proto tcp accept";
      })
      (lib.mkIf (!config.networking.nftables.enable) {
        extraCommands = ''
          iptables -I nixos-fw 1 -p tcp -s 10.231.0.0/16 -j nixos-fw-accept
          iptables -I nixos-fw 1 -p tcp -s 10.0.2.2 -j nixos-fw-accept
        '';
      })
    ];

    # Upgrading a running VM in place (plan B178): omaflake copies the newer image's system in over SSH and switches to
    # it – these two commands, and only these, without a password for wheel (its user could do it with one anyway)
    security.sudo.extraRules = [{
      groups = [ "wheel" ];
      commands = map (command: { inherit command; options = [ "NOPASSWD" ]; }) [
        "/run/current-system/sw/bin/nix-env -p /nix/var/nix/profiles/system --set /nix/store/*"
        "/nix/var/nix/profiles/system/bin/switch-to-configuration switch"
      ];
    }];

    # Guest integration
    services.qemuGuest.enable = true;
    services.spice-vdagentd.enable = true;

    # The omaflake agent (spec §11.9): hello and status, the clipboard and the Mac's camera over the one virtio-serial
    # port org.omaflake.agent – omaflake knows the VM is up without SSH. udev starts it when the port appears (no port –
    # another hypervisor – no agent). Runs as root for what it will do later (host name, shutdown), without
    # capabilities; group "users" so the sessions' clipboard part may use its socket in /run/omaflake-agent.
    systemd.services.omaflake-agent = {
      description = "omaflake agent – talks to omaflake on the Mac";
      unitConfig.ConditionPathExists = "/dev/virtio-ports/org.omaflake.agent";
      serviceConfig = {
        ExecStart = lib.getExe omaflakeAgent;
        Group = "users";
        RuntimeDirectory = "omaflake-agent";
        RuntimeDirectoryMode = "0750";
        Restart = "always";
        RestartSec = 3;
        CapabilityBoundingSet = "";
        NoNewPrivileges = true;
        ProtectSystem = "strict";
        ProtectHome = true;
        PrivateTmp = true;
        ProtectKernelTunables = true;
        ProtectKernelModules = true;
        ProtectControlGroups = true;
        RestrictAddressFamilies = [ "AF_UNIX" "AF_NETLINK" "AF_INET" "AF_INET6" ];
        RestrictNamespaces = true;
        LockPersonality = true;
        MemoryDenyWriteExecute = true;
        SystemCallArchitectures = "native";
      };
    };

    # omaflake agent: started by udev when its port appears
    services.udev.extraRules = ''
      KERNEL=="vport*", ATTR{name}=="org.omaflake.agent", TAG+="systemd", ENV{SYSTEMD_WANTS}+="omaflake-agent.service"
    '';

    # Clipboard with the Mac (text, PNG): the agent's session part in the user's Wayland session, talking to the
    # system agent (plan B106; replaces clipboard-agent.py). Inactive without the port or a Wayland compositor. It also
    # runs the diagnosis checks that need the user's desktop: clipboard, sound, microphone, share (plan B162).
    systemd.user.services.omaflake-agent-session = {
      description = "Clipboard with the Mac (omaflake agent, session part)";
      wantedBy = [ "default.target" ];
      unitConfig.ConditionPathExists = "/dev/virtio-ports/org.omaflake.agent";
      # pw-play/pw-record: the diagnosis' sound and microphone checks run here, in the user's session (plan B162)
      path = [ pkgs.wl-clipboard pkgs.coreutils pkgs.pipewire ];
      # Wait for the compositor's socket, then run; restart if the session or the agent goes away
      script = ''
        until wl=$(ls "$XDG_RUNTIME_DIR" 2>/dev/null | grep -m1 '^wayland-[0-9]*$'); do sleep 2; done
        export WAYLAND_DISPLAY="$wl"
        exec ${lib.getExe omaflakeAgent} session
      '';
      serviceConfig = { Restart = "always"; RestartSec = 3; };
    };

    # The Mac's camera as /dev/video42 "Mac Camera" (v4l2loopback), fed by the agent – only while an application reads
    # it (the Mac camera is on only then); the agent replaces camera-agent.py (plan B106)
    boot.extraModulePackages = [ config.boot.kernelPackages.v4l2loopback ];
    # snd-seq – MIDI with the Mac (plan B161): the agent is an ALSA sequencer client ("omaflake", one port per Mac
    # endpoint); the sequencer core is loaded at boot, since the agent's ProtectKernelModules keeps it from loading it
    # on demand. UMP (MIDI 2.0) needs the kernel's SND_SEQ_UMP (Linux 6.5+): OPEN whether nixpkgs' kernel config has
    # it; without it the agent converts to MIDI 1.0 events.
    boot.kernelModules = [ "v4l2loopback" "snd-seq" ] ++ lib.optionals config.vm.shareFolder.enable [ "9p" "9pnet_virtio" ];
    boot.extraModprobeConfig = ''
      options v4l2loopback devices=1 video_nr=42 card_label="Mac Camera" exclusive_caps=1 max_openers=10
    '';
    # mpv's default GPU API tries Vulkan first; under virgl that ends in an empty window (camera, videos) –
    # OpenGL works. libmpv reads /etc/mpv (plan B39).
    environment.etc."mpv/mpv.conf".text = ''
      gpu-api=opengl
    '';
    # The loading screen (plan B155): omaflake's own Plymouth theme from the kernel's start until the desktop – the
    # graphics driver in the initrd, so it shows that early; quiet, so no kernel or systemd lines are drawn over it
    # (they stay in the journal; the serial log has fewer kernel lines then). QEMU shows its first frame before that.
    boot.plymouth = lib.mkIf config.vm.bootSplash.enable {
      enable = true;
      theme = "omaflake";
      themePackages = [ plymouthTheme ];
    };
    boot.initrd.kernelModules = lib.mkIf config.vm.bootSplash.enable [ "virtio_gpu" ];
    boot.consoleLogLevel = lib.mkIf config.vm.bootSplash.enable 3;
    boot.initrd.verbose = lib.mkIf config.vm.bootSplash.enable false;

    # Volumes (plan B187): folders of the host, one virtio-9p device each; its tag is the name the user gave the volume
    # in this VM, mounted at /Volumes/<tag> – the same path as in macOS guests, so a path is the same in every VM that
    # has the volume. Whatever devices this start has: none, one or several; the VM boots without them.
    systemd.services.omaflake-volumes = lib.mkIf config.vm.shareFolder.enable {
      description = "Mount omaflake's volumes at /Volumes/<name>";
      wantedBy = [ "multi-user.target" ];
      after = [ "systemd-modules-load.service" "local-fs.target" ];
      before = [ "omaflake-agent.service" ];
      path = [ pkgs.coreutils pkgs.util-linux ];
      serviceConfig = { Type = "oneshot"; RemainAfterExit = true; };
      script = ''
        for f in /sys/bus/virtio/drivers/9pnet_virtio/virtio*/mount_tag; do
          [ -e "$f" ] || continue
          tag=$(tr -d '\000' < "$f")
          case "$tag" in ""|.*|*/*) continue ;; esac
          mkdir -p "/Volumes/$tag"
          mountpoint -q "/Volumes/$tag" && continue
          mount -t 9p -o trans=virtio,version=9p2000.L "$tag" "/Volumes/$tag" || echo "could not mount $tag"
        done
      '';
    };
  };
}
