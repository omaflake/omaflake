---
title: File schemas
nav_order: 5.5
permalink: /schema/
---

# File schemas

Every JSON file omaflake writes names its JSON Schema (draft 2020-12) in `$schema` – what the file is and its version:

```json
{
  "$schema": "https://omaflake.dev/schema/image/v1.json",
  "kind": "nixos",
  "system": "aarch64-linux"
}
```

Each type counts its versions on its own. omaflake brings an older file up to date when it reads it, refuses a newer
one, and never removes a published version from this site. Editors use the URL to check and complete the files.

| Type | File | Schema |
|---|---|---|
| `image` | `image.json` in an image package | [v5](image/v5.json) (fields), [v4](image/v4.json) |
| `instance` | `instance.json` in a VM package | [v1](instance/v1.json), [v2](instance/v2.json) – volumes (plan B187) |
| `settings` | `~/.omaflake/config.json` | [v8](settings/v8.json) (credentials, locales, profiles, help switch; v7 the volumes in the Finder, v8 `allowUnverifiedAuthors`) |
| `installed` | `<data>/recipes/.installed.json` | [v1](installed/v1.json) |
| `macos-vm` | `config.json` of a macOS VM folder | [v1](macos-vm/v1.json) |
| `base` | `omaflake-base.json` in a macOS base folder – the credential of its guest user, whether it knows omaflake's own key | [v3](base/v3.json) (unchained), [v2](base/v2.json) (ownKey, version) |
| `manifest` | `manifest.json` of an exported package | [v1](manifest/v1.json) |
| `catalog` | `catalog.json` of a source | [v4](catalog/v4.json) (recipes v2, modules, key bindings, looks; plan B142), [v5](catalog/v5.json) (modules v2, key bindings v2; plan B147), [v6](catalog/v6.json) (authors' signatures; plan B211) |
| `recipe` | `recipe.toml` of a recipe (TOML, checked as data) | [v2](recipe/v2.json) (data only, plan B142) |
| `module` | `module.toml` of a module (TOML, checked as data; plan B142) | [v1](module/v1.json), [v2](module/v2.json) (modes, after, does; plan B147), [v3](module/v3.json) (files; plan B198), [v4](module/v4.json) (fields, setup; plan B206), [v5](module/v5.json) (github-runners; plan B212) |
| `keymap` | `keymap.toml` of a key binding set (TOML, checked as data; plan B142) | [v1](keymap/v1.json), [v2](keymap/v2.json) (key lists, `{ key, after }`; plan B147) |
| `look` | `look.toml` of a look (TOML, checked as data; plan B140, B141) | [v1](look/v1.json) |
| `installed-parts` | `<data>/looks/`, `<data>/modules/`, `<data>/keymaps/` `.installed.json` – what was installed from sources | [v1](installed-parts/v1.json) |
| `authors` | `<data>/authors.json` – the key of each author's first valid signature (plan B211) | [v1](authors/v1.json) |
| `networks` | `<data>/networks.json` – the networks between VMs, their members and tunnels (spec §11.12, plan B224) | [v1](networks/v1.json), [v2](networks/v2.json) |
| `setup` | `setup.json` in a VM's folder – the values of its modules' fields and whether the VM has them (plan B206) | [v1](setup/v1.json), [v2](setup/v2.json) (github-runners rows; plan B212) |
| `github` | `~/.omaflake/github.json` – who is signed in with omaflake's GitHub App and where it is installed (plan B212) | [v1](github/v1.json) |
| `volumes` | `<data>/volumes.json` – the volumes the user made: folders VMs share (plan B187) | [v1](volumes/v1.json), [v2](volumes/v2.json) – vaults (plan B188) |
| `tokens` | `$XDG_CONFIG_HOME/omaflake/tokens.json` – passwords and tokens on Linux without a keyring, and which are in one | [v2](tokens/v2.json) (`keyring`), [v1](tokens/v1.json) |

The schemas live in the repository's [docs/schema/](https://github.com/omaflake/omaflake/tree/main/docs/schema); how
omaflake reads and migrates the files is in the [design]({{ '/spec/' | relative_url }}), §5.1.
