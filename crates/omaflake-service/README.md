# omaflake-service

[omaflake](https://omaflake.dev) – clean, disposable NixOS and macOS VMs on Apple silicon and Linux, declared in Nix ("recipes"), started from a menu bar app or the command line `omaf`.

omaflake's service, `omaf serve`: every method of the JSON-RPC API ([docs/api.md](https://omaflake.dev/api/)), the
jobs, the page models every interface draws, and the socket they talk to it over. The VMs and images themselves are
[`omaflake-vm`](https://crates.io/crates/omaflake-vm)'s.

**Internal to omaflake** – no promise of a stable API; it changes with omaflake. To talk to omaflake from a program
of your own, use [`omaflake-client`](https://crates.io/crates/omaflake-client).

Licence: AGPL-3.0-or-later. Source and issues: <https://github.com/omaflake/omaflake>. All of omaflake's crates are released together, with omaflake's version.
