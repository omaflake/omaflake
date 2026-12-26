# omaflake-core

[omaflake](https://omaflake.dev) – clean, disposable NixOS and macOS VMs on Apple silicon and Linux, declared in Nix ("recipes"), started from a menu bar app or the command line `omaf`.

omaflake's core: what the rest of omaflake shares and what needs no file, network, database or process –

- the API's types ([docs/api.md](https://omaflake.dev/api/)), the page models every interface draws, errors and texts
  with their translation keys;
- the domain: recipes, modules and their fields, looks, key bindings, locales, profiles and catalogs (read from text,
  checked, put together), a VM's configuration, QEMU's arguments, the protocol of the agent in the guests, file formats
  and their migrations.

Reading the files, fetching, building and running is [`omaflake-vm`](https://crates.io/crates/omaflake-vm).

To talk to omaflake from a program of your own, use [`omaflake-client`](https://crates.io/crates/omaflake-client),
which passes these types on.

Licence: AGPL-3.0-or-later. Source and issues: <https://github.com/omaflake/omaflake>. All of omaflake's crates are released together, with omaflake's version.
