# omaflake-vm

[omaflake](https://omaflake.dev) – clean, disposable NixOS and macOS VMs on Apple silicon and Linux, declared in Nix ("recipes"), started from a menu bar app or the command line `omaf`.

omaflake's engine: VM control (QEMU, Apple's Virtualization.framework), image builds with Nix, recipes and their
sources, volumes and networks. The service every interface talks to is
[`omaflake-service`](https://crates.io/crates/omaflake-service).

**Internal to omaflake** – no promise of a stable API; it changes with omaflake. To talk to omaflake from a program
of your own, use [`omaflake-client`](https://crates.io/crates/omaflake-client).

Licence: AGPL-3.0-or-later. Source and issues: <https://github.com/omaflake/omaflake>. All of omaflake's crates are released together, with omaflake's version.
