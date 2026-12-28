# CLAUDE.md – project rules for Claude Code

## Context

omaflake: clean NixOS and macOS VMs on Mac and Linux (macOS hosts on Apple silicon: menu bar app and runner
`omaf-runner`, NixOS and macOS guests; Linux hosts with Nix or NixOS, x86_64 or aarch64: native app, NixOS guests;
CLI `omaf` and `omaf ui` on both). Free software under **AGPL-3.0-or-later** (SPDX header in every own source file; the recipes and modules in
`omaflake/catalog` stay MIT), GitHub organization `omaflake`, repository `omaflake`. A project of
falkOSS – Falcon Lake Open Source Software gUG (haftungsbeschränkt) i. G.
Design and milestones: **docs/spec.md**; findings and checklists: **docs/plan.md** – read before
any work and keep them up to date.

## Working rules

- **Language:** everything in this repository is English (code, comments, docs, UI, commits).
  Talk to the maintainer in German.
- **Licence header:** every new own source file (Swift, Rust, Nix, shell, Python) starts with
  <!-- REUSE-IgnoreStart -->`SPDX-License-Identifier: AGPL-3.0-or-later`<!-- REUSE-IgnoreEnd --> (after a shebang or `swift-tools-version` line); recipes, modules, key
  bindings and looks are MIT and live in `omaflake/catalog`.
- **Public from day one:** no personal data in tracked files – no names, initials, user names,
  home paths, SSH keys, hostnames. Personal settings belong in `nix/local/`.
- **Repositories:** app work happens only in this checkout (`omaflake/omaflake`). Recipes, modules, key bindings and
  looks live in `omaflake/catalog` (checked out next to this one as `../catalog`; its own CLAUDE.md) – this
  repository holds none (plan B107, B140, B142; the former `omaflake/recipes` was deleted on 2026-11-27). The website is a separate repo,
  `omaflake/website` (static GitHub Pages site), as `../website`.
- **Developing with the catalog:** the data folder's config.json has the local checkout `../catalog` as its source
  (`omaf sources add <path> --first`), not the remote omaflake/catalog – a recipe or module changed there is built as
  it is on disk. Change it in `../catalog`, run its `tools/catalog.py`, commit there.
- **`nix/local/` is personal:** each developer's user, keys and extras (git-ignored; template
  `nix/local.example/`). Claude may read and edit it when asked, but never copies anything from it
  into tracked files and never commits it. Use the image flake as `path:` (see nix/README.md).
- **Never delete (your own actions):** during development, don't delete files – move them to `_to_delete/` (repo)
  or `~/.omaflake/_to_delete/`. This is a rule for developers and agents, **not for the product**: when the user
  removes something in the app or the CLI (VM, image, reset, upgrade), omaflake deletes it for real (`Disposal`),
  with a clear confirmation in the app; the folders of volumes (the user's files) are never deleted.
- **Verified before claimed:** check Nix options (`nix eval`, nixpkgs/nix-darwin sources), QEMU
  parameters (`qemu-system-aarch64 -device help`) and Virtualization.framework API (SDK headers).
  Mark what can't be verified as `OPEN` in code/docs.
- **After every change:** `swift build` and `swift test`; `cargo fmt --all --check`, `cargo clippy --all-targets` and
  `cargo test` (the toolchain of `rust-toolchain.toml`); after a dependency change `scripts/check-age.py` (and
  `--dir=nix/agent`), `cargo deny check` and `scripts/licenses.py` (writes the licences the programs bring along, licenses.toml;
  also after a new toolchain); `reuse lint` (`nix run nixpkgs#reuse -- lint`) after adding files; after runner changes `scripts/sign-runner.sh`;
  after Nix changes `nix flake check`, `nix flake check "path:$PWD/nix"` and, with the recipes,
  `nix flake check "path:$PWD/nix" --override-input omaflake-catalog "path:$PWD/../catalog"`; after catalog changes
  `python3 tools/catalog.py --check` there. Commit only
  when green.
- **Small steps:** one milestone (spec §7) at a time; check the acceptance criterion explicitly and
  tick it in the docs. Findings get ids `B…` (NixOS/general) and `BM…` (macOS).
- **File versions:** a change to a file omaflake writes or reads (JSON, recipe.toml, catalog.json) gets a new schema
  version in `docs/schema/` and a migration step; older versions stay readable. Goal from 1.0.0 on: the minimum versions (`FileFormat`,
  `RecipeLibrary.recipeMinimum`, `RecipeCatalog.minimum`, the image flake) are raised only with a major release.
  **Before 1.0.0 backward compatibility does not matter** (the maintainer's decision, plan B141): a release may raise
  the minimum versions, drop old API params, formats and migrations without a transition – noted in the changelog.
- **Commits are signed off** (`git commit -s`, DCO – CI checks pull requests); no CLA.
- **Brand:** the artwork lives in `omaflake/brand` (`../brand`); `brand/`, `docs/assets/` and the Plymouth images here
  are copies its `copy.py` writes – never edit them here.
- **Changelog:** every user-visible change gets a line under `## [Unreleased]` in `CHANGELOG.md` (on omaflake.dev)
  in the same commit; a release turns that section into `## [x.y.z] – date`, and its text is the release's notes.
- **No secrets** in the repository (passwords, tokens, keys). Developer-local files (e.g. tokens for tooling)
  belong outside the checkout: in the workspace's `.local/developer/` next to it (as in every falkOSS project) or in
  `~/.omaflake/developer/`, which omaflake never touches.

## falkOSS starterpack

omaflake follows falkoss/starterpack (repositories, REUSE, DCO, CI calling its shared workflows pinned by commit,
actions pinned by commit, docs on omaflake.dev through Actions, Rust 2024 with a pinned toolchain, open ranges in
Cargo.toml with versions at least 14 days old in Cargo.lock, a reason for each package in `dependencies.toml`, `cargo
deny`). What is special here:

- **Not the `--rust-app` shape:** a Swift menu bar app and `omaf-runner` (Virtualization.framework) beside the Rust
  core; the API is JSON-RPC over a socket (`omaf serve`, docs/api.md), not REST/OpenAPI, and there is no web app.
- **Younger dependencies** only as `scripts/check-age.py` lists them: security fixes, and versions the code needs
  (with the date they are two weeks old – remove the entry then).
- **`rust-version` is 1.98**, below the pinned toolchain: the Nix packages build with nixpkgs' rustc. CI checks with it.
- **Catalog and recipes are MIT** (templates to copy; other sources build on them).
- **History before 2026-10-29 has no sign-offs**; it is public and stays as it is.
- **The changelog is `CHANGELOG.md`**; pages.yml makes the page omaflake.dev/changelog/ from it. No program reads it:
  the app's updates come from the release's `update.json`.

## Deviations from falkOSS practices

- `unsafe`: omaflake-vm, omaflake-service, omaflake, omaflake-gui and the guest agent call the system through libc, ALSA
  and LocalAuthentication (sockets, terminals, signals, video devices, MIDI, Touch ID). Their Cargo.toml says so, each
  `unsafe` has a SAFETY comment. The other crates forbid it.
- `macos-runner`: the release's job `app` puts the Developer ID certificate into a keychain and changes the user's list
  of keychains, which a Mac of our own would keep. It runs on GitHub's Mac. The other macOS jobs ask macos-runner.yml.

## Layout

```
Cargo.toml, crates/        Rust, every crate on crates.io with omaflake's version (plan B192): omaflake (the program
                           `omaf`: CLI and `omaf serve`, the JSON-RPC API: docs/api.md), omaflake-vm (the engine:
                           VMs, images, recipes, stores), omaflake-service (builds and serves the API), omaflake-core (no
                           files, network, database or processes: the API's types, page models, texts, errors, and
                           the domain – recipes, modules, looks, keys, catalogs as data, QEMU's arguments, the agent's
                           protocol; what reads their files is the omaflake-vm module of the same name),
                           omaflake-client (what every interface and others' tools use: the client, the session,
                           omaflake-core's types passed on; the design tokens in its module `brand`, generated from
                           brand/tokens.toml)
                           omaflake-tui (`omaf ui`: ratatui client of the page models, docs/api.md §10)
                           omaflake-gui (the Linux app, iced); omaflake-i18n (translations of omaf ui and the Linux app,
                           generated from App/Resources/de.lproj by scripts/translations.py); omaflake-macros
                           (vm_err!: an error's format string is its translation key, plan B125; a crate of its own –
                           proc-macro). Releasing: a tag v<version> on a commit of main that CI passed runs release.yml –
                           it checks nothing again, publishes the crates (Trusted Publishing) and drafts the release
                           with the app CI built
nix/agent/                 the guest agent (its own workspace; on crates.io as omaflake-agent)
Package.swift              OmaflakeKit (library), omaf-runner, OmaflakeApp, omaflake-camera, omaflake-tools, omaflake-volumes
Sources/OmaflakeKit/       Core/ + API/: client of `omaf serve` and the API's types; Runner/: agent protocol, macOS VM
                           bundle, sockets (for omaf-runner); Brand/: icons
Sources/omaf-runner/       macOS guests on Virtualization.framework (needs entitlement)
Sources/OmaflakeApp/       SwiftUI menu bar app – a client of `omaf serve`, presentation only
Sources/omaflake-camera/   for macOS guests: omaflake's camera extension (CoreMediaIO; reads the agent's frames, plan B184)
Sources/omaflake-tools/    "omaflake Tools.app", omaflake's app in a macOS guest: carries the extensions and asks macOS to
                           activate them; later what else needs an app in the guest
Sources/omaflake-volumes/  for unchained macOS guests: the FSKit module (omaflake-volumes.appex, fs type omaflakefs) that
                           shows volumes under Locations (plan B190; built by scripts/bundle-tools.sh with swiftc)
App/                       Info.plist, runner entitlements
scripts/                   bundle-app.sh, release-version.py (one version everywhere; the release's gate), bundle-tools.sh (omaflake Tools for macOS guests, into omaflake.app; ad hoc two builds, plan B184), sign-runner.sh, notarize.sh, check-age.py, licenses.py (kernoid's, copied as it is), translations.py, repair-linux-builder.sh, dev-app.sh (the development build with its own data folder ~/.omaflake-dev), miditest.swift (MIDI end to end, plan B161), bootprobe.sh, trim-target.sh (leftovers of interrupted builds)
qemu/                      QEMU build with virglrenderer + ANGLE, patches
nix/modules/vm-guest.nix   guest module (root flake output nixosModules.vm-guest)
docs/                      spec, plan, cli, api, app, recipes, linux, macos-base, linux-builder, contributing,
                           schema/ (JSON Schemas of every file omaflake reads and writes)
brand/                     design tokens (brand/tokens.toml → brand/tokens.py; also writes BrandAssets.swift) and copies
                           of the artwork from omaflake/brand (../brand, its copy.py) – never edit the copies here
nix/                       image flake: builds images from the recipes of the sources with their modules (input
                           omaflake-catalog), the platforms (NixOS, macOS), the omaflake agent, Linux builder host;
                           use as path:, shipped in the app
nix/local.example/         template for personal settings → nix/local/ (git-ignored)
```

## Next step

State and order: **docs/plan.md §8** (2026-12-06, release 0.9.2 – runners named `<vm>@<host>` or as the field says, fields from the image, the ⓘ as a popover; release 0.9.1 – module fields kept with the image, examples and help beside them, runner URLs from `<org>`; release 0.9.0 – module fields (B206), a larger macOS disk made on the Mac (B205), the review's fixes (B204); 2026-11-28, release 0.8.5: the image flake takes module/v3 – `xcode` builds (B202); release 0.8.4: the volumes in the Finder – `volumes.localized` in the data folder, "omaflake Platten" in the sidebar (B200), a removed volume stays removed (B199), the data folder moves with everything (B201); release 0.8.3: modules that need files nobody may pass on – Xcode (B198), the volumes session once per start (B189); release 0.8.2: the guest helpers without a client watching (B194), long pages scroll (B195), the Liquid Glass icon (B196), SSH waits that also ask a fresh process (B197); release 0.8.1 published – every crate on crates.io (B192), volumes mounted at /Volumes/<name> and under Locations in unchained VMs (B189, B190), background items named "omaflake" (BM25); OPEN: ports of other VMs in macOS VMs (B193); the camera in macOS VMs smooth with OBS (B183), omaflake Tools with its own camera extension and unchained copies of images and bases with Recovery without hands (B184), networks edited in the picture (B185), volumes: several shared folders per VM, shared between VMs (B187; vaults proposed, B188); 0.8.0 – a guided first start (B144), a larger disk (B164), upgrade in place (B178), names and live joins in networks (B179), ports of other VMs on localhost (B180), the graph edited by dragging (B181), the builder checked daily (B182), jiff (B167) and fewer dependencies (B177); 0.7.6 – a Linux builder that refuses the Mac's builds is recognized and repaired (B175), the camera in macOS VMs as H.264 and asked again after a stop (B173, B174); 0.7.5 – camera in macOS VMs through OBS (B169), networks between VMs and a Docker VM (B170), several displays for NixOS VMs (B171), the agent test that broke 0.7.4's image builds (B172); 0.7.4 – setup by one click without nix-darwin (B160), MIDI in macOS and NixOS guests (B161), the diagnosis (B162), a macOS base per credential (B166); 0.7.3 – B158 closed the OPEN items that need no Developer ID, only testing and M12 are left; 0.7.2 – parts too old to read can be updated, B156; 0.7.1: the loading screen of NixOS guests, B155; 0.7.0: key bindings with modes, the studios for recipes, key bindings and looks, the app in four groups, B146–B154): recipes as building blocks – platform, modules, look,
key bindings, requirements (B141, B142; modules and recipes in omaflake/catalog), locales, profiles, My Recipes; an image
is a recipe with a credential, a look and a locale (B137–B141), looks for the guests (B135, installable since 0.6.0), the Linux host checked on an x86_64 PC (0.4.0, B124–B131); next the OPEN items in docs/linux.md and plan §8; M12 (signing, notarization, helper, macOS camera extension, self-update) once the Developer ID is there. Development base `mac-base-26A434`; develop with the `lab` recipes
(developer mode in the app).
Workflow for macOS settings without a nix-darwin option: set them by hand in a clone, diff
`defaults export` / container plists against a snapshot, then declare them (plan BM22).
