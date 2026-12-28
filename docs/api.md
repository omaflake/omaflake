---
title: Core API
nav_order: 5
permalink: /api/
---

# omaflake core API (v1)

omaflake's logic lives in one **Rust core**: the service (`crates/omaflake-service`) on the engine
(`crates/omaflake-vm`). Every user interface talks to it through the
interface described here: the macOS app (SwiftUI; menu bar, window or both – plan B119), the Linux app (native Rust
with iced, plan B119, issue #4, [docs/linux.md](linux.md)), a terminal interface (`omaf ui`, macOS and Linux, plan B121), scripts and tests. The CLI `omaf` is built on the same core. Rust programs use the crate
[omaflake-client](https://crates.io/crates/omaflake-client): the client (`omaflake_client::client::Client`), the API's types,
the page models, texts and design tokens. No UI holds logic of its own beyond presentation: what a VM, an
image or a recipe is, what may be done with it and what happens then is decided in the core.

```
SwiftUI app (macOS) ─┐                                   ┌─ omaf-runner (Swift, Virtualization.framework, macOS guests)
Linux UI, TUI     ───┼─ JSON-RPC 2.0 ─ omaf serve --socket ─ omaflake-service + -vm ─┼─ qemu-system-*, qemu-img, nix, ssh
CLI (omaf build …) ──┤  (Unix socket, NDJSON;            └─ ~/.omaflake (data folder, spec §5)
scripts, tests    ───┘   one service per user)
CLI omaf (other commands) ───────────────────────── omaflake-vm (linked)
```

The core reads every state from the data folder (spec §5): VMs started by the CLI show up in a UI and the other way
round, and a UI that quits leaves running VMs alone.

## 1. Transport

The server runs in one of two ways, with the same messages:

- **The core service** (plan B120): **`omaf serve --socket`**, one per user and data folder, on a **Unix socket**.
  Every interface – the macOS app, the Linux app, the TUI, `omaf build`, `omaf call --socket` – connects to it, so
  they share **one server**: one build queue, one job list, the events for everyone. Each connection is a session of
  its own (`initialize`, `events.subscribe`, its language); jobs, the data-folder watcher and the caches are shared,
  and an event goes to every connection subscribed to its topic (a list with translated texts – `recipes.changed` – in
  each connection's language).
- **A private server**: a UI starts **`omaf serve`** as a child process and talks to it over **stdin/stdout** – for
  tests, and as the fallback of a UI that cannot reach the service.

Lines: one JSON object per line (UTF-8, `\n`-terminated, no newline inside an object – NDJSON). The server's
stderr carries its own diagnostics only.

**The socket.** `<data folder>/run/omaf.sock`; when that path is longer than a Unix socket takes (103 bytes on
macOS, 107 on Linux), `$TMPDIR/omaflake-<hash>.sock` (macOS) or `$XDG_RUNTIME_DIR/omaflake-<hash>.sock` (Linux), and
when that is too long or unset `/tmp/omaflake-<uid>-<hash>.sock` – `<hash>`: the first 16 hex digits of the SHA-256
of the data folder's path, so two data folders (`VM_HOME`) never share a service. `omaf serve --socket=<path>` takes
another. The socket is mode 0600, and a connection of another user is closed at once (peer credentials). A lock file
next to it (`<socket>.lock`, flock) refuses a second service; a socket file without a service behind it is replaced.

**Starting it.** `omaf service install` makes it a user agent (macOS: launchd `~/Library/LaunchAgents/
app.omaflake.serve.plist`, started at login and again after a crash, diagnostics in `~/Library/Logs/omaflake/
service.log`; Linux: systemd `~/.config/systemd/user/omaflake.service`, `Restart=on-failure`). A client that finds no
service starts it on demand: `omaf service start` – the installed agent (`launchctl kickstart`, `systemctl --user
start`) unless `VM_HOME` is set (the agent serves the standard data folder), else `omaf serve --socket --idle-exit
300` in a session of its own (setsid, diagnostics in `<data folder>/logs/service.log`) – and waits up to 10 s for
the socket to answer. The macOS app runs the bundled `omaf service start --json` (it prints `{socket, version,
started}`) and connects; when that fails, it starts a private `omaf serve` instead – at every (re)connect, in that
order.

**Its end.** The service ends: after `service.restart` once no job waits or runs; after the data folder moved
(its socket moved with it; once the move job ended); with `--idle-exit <secs>` when no client has been connected and
no job has run for that long. Connected clients see their connection close and connect again (starting the service
anew). A client's `shutdown` ends only its own session.

**Updating.** `initialize` answers with the server's `omafVersion`. A client whose omaf is **newer** than the
service's asks it to restart: `service.restart`, which ends the service once no job waits or runs; the next start
(the agent, or the client) runs the new omaf. `omaf service start` does this once per call, and only when the restart
brings the newer omaf (no agent installed, or the agent runs this omaf – after an update in place of the app; an agent
of another omaf is left alone: run `omaf service install` again). A client older than the service uses it as it is
(API versions are additive, §2).

The rest holds for both:
- Messages follow **JSON-RPC 2.0**: requests (`id`, `method`, `params`), responses (`result` or `error`) and
  notifications (no `id`) from the server – the events (§6). The client sends no notifications.
- Requests run **concurrently**: the server answers each one when it is done, so responses may arrive in another
  order than the requests (match them by `id`). A slow request (stopping a VM) never blocks a fast one (listing).
- A private server ends when stdin closes or after `shutdown`. Long work it still runs (jobs, §5) is cancelled then;
  VMs keep running (they live in their own session). The service's jobs outlive the client that started them.
- `omaf call <method> [<params as JSON>]` runs a single request without a session and prints the result – for
  scripts and tests. It initializes itself and sends no events; a method that starts a job waits for it and prints
  the ended job (its `state` tells whether it finished). `omaf call --socket[=<path>] …` sends it to the service
  instead (started on demand) and follows a job the same way – Ctrl-C cancels it.
- The same dispatcher is a Rust API (`omaflake_service`), so a Rust UI (the Linux app, iced) can link it in-process with exactly
  these methods and JSON shapes: `Server::new(paths, notify)` (`notify: Fn(method, params)` receives the events, from
  the server's threads – it must not block on the server), then `server.handle(request)` (a JSON-RPC object in, the
  response out) or `server.call(method, params)` (the result or an `RpcError`); `server.connect(notify)` adds a
  connection with its own session to the same state. `serve_stdio()`, `service::serve_socket(options)` and
  `call_once(method, params)` are what `omaf serve`, `omaf serve --socket` and `omaf call` run; `client::Client` is a
  blocking client of the socket.
- JSON-RPC batches (arrays) are not supported (`-32600`).

## 2. Session

The first request is `initialize`; anything before it is refused with `-32002`.

```json
→ {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"client":"omaflake-macos","clientVersion":"0.8.1","apiVersion":1,"language":"de","updateFeed":"https://…/feed.json"}}
← {"jsonrpc":"2.0","id":1,"result":{"apiVersion":1,"omafVersion":"0.8.1","host":{"system":"aarch64-darwin","os":"macOS 27.0.1"},"dataFolder":"/Users/…/.omaflake","configFile":"/Users/…/.omaflake/config.json"}}
```

- `apiVersion` is an integer. Within a version, changes are **additive only** (new methods, new optional params, new
  result fields, new events, new enum values that clients show as "unknown"); clients ignore what they do not know.
  Anything else is a new version; the server then serves the older one for at least one minor release.
- `language` (optional): the UI's language (`"en"`, `"de"`, …) – recipe descriptions in that language where a recipe
  has one.
- `updateFeed` (optional): the app's update feed URL (its Info.plist `OMUpdateFeedURL`) – `updates.check` asks it
  (`OMAFLAKE_UPDATE_FEED` in the environment takes precedence).
- An `apiVersion` the server does not serve is refused with `-32602`. `initialize` migrates older data folder layouts
  (plan B108) before anything else reads them.
- `events.subscribe` `{topics: [...]}` starts the events (§6); without it the server sends none.
- `shutdown` → `null`, then this session ends: a private server exits; the service closes this connection and goes
  on for its other clients and its jobs.
- `service.restart` → `{jobs}`: the service ends once no job waits or runs (`jobs`: how many it waits for; 0 – at
  once). For updates (§1) and `omaf service stop`. A private server only notes it.
- **Which core this is (plan B165):** `initialize`'s result also has `core: {executable, size, modified}` – the running
  `omaf`'s resolved path, its size in bytes and its modification time (ISO 8601). A UI that brings its own `omaf` (the
  app's `Contents/MacOS/omaf`) compares them with its own; when they differ it calls `service.restart` and connects
  again once that service has ended (it starts its own then), telling the user while jobs keep the old one ("An older
  omaflake core finishes 1 job, then this one takes over"). VMs keep running: their runners are their own processes,
  and the new service takes them over as after any restart. The CLI does the same when it talks to the service
  (`omaf ui`, `omaf status`, `omaf call --socket`, `omaf build`, `omaf service start`): a service of another core whose
  version is not newer than the CLI's is asked to restart (only when the restart brings this omaf – no agent, or the
  agent runs it), the CLI waits up to 60 s for its jobs ("an older omaflake core is still running … it finishes N
  job(s)"), then starts its own – or, while the jobs take longer, uses the old one until they are done. A newer
  service is left alone (an old `omaf` must not take an update back); `omaf call --socket=<path>` only warns. `modified`
  has milliseconds, so equal cores compare equal after the round trip.

## 3. Errors

Standard JSON-RPC codes for protocol errors (`-32700` parse error, `-32600` invalid request, `-32601` unknown method,
`-32602` invalid params, `-32002` not initialized). Everything the core refuses or fails at is `-32000` with a
message for people and a stable code for programs:

```json
{"code":-32000,"message":"research is running – shut it down first",
 "data":{"kind":"vm-running","text":{"key":"%@ is running – shut it down first",
         "text":"research is running – shut it down first","args":["research"]}}}
```

`data.kind` (kebab-case) lets a UI react; the `message` is English. `data.text` (plan B125) is the message as a
**text** (§10.2): its key is the core's format string (`vm_err!("{} is running – shut it down first", name)` – each
`{…}` becomes `%@`, `%` becomes `%%`), its args the values filled in, as strings (or a text of its own: a message with
a prefix is `"%@%@"` with the prefix and the inner text; an OS error's key is the OS's text, e.g. "No such file or
directory"). A UI shows it in its language like any view text – the macOS app, `omaf ui` and the Linux app do – and
falls back to `message`. An error without a key (a message built at run time) has no `data.text`; one without kind and
key leaves `data` out. The same text is in a failed job's `errorText` (next to `error`, §5) and in a page that cannot
be built (`model.error.text`, §10.1). Protocol errors (`-32xxx` other than `-32000`) are for developers and stay
English. Some methods add fields to `data` next to `kind`: `networkVolume: true` (`vms.useExternal`),
`replacesConfiguration: true` (`builder.apply` without `force`). A panic inside the core is `internal` – the server
keeps serving. Kinds are added
as the core grows; a client treats an unknown kind as a plain error. Defined so far: `not-found`, `exists`,
`vm-running`, `vm-stopped`, `in-use`, `mac-limit`, `unsupported-system`, `unreadable-file`, `newer-file`,
`cancelled`, `prerequisite`, `network`, `auth`, `internal`.

## 4. Types

All fields camelCase; optional fields are left out when unset. Times are ISO 8601 in UTC (`2026-10-23T09:41:00Z`),
sizes in bytes, paths absolute.

### 4.1 Vm

```json
{
  "name": "research",
  "recipe": "omaflake.nixos.dev@velvet-tiger-orbit",
  "image": "omaflake.nixos.dev@velvet-tiger-orbit-…",
  "kind": "nixos",                      // nixos | macos
  "system": "aarch64-linux",
  "status": "running",                  // stopped | running
  "busy": false,                        // an action on it is in progress in this server
  "cpus": 4, "memoryGB": 8, "diskGB": 64, "diskGBNow": 64,   // diskGBNow: the disk it has now (plan B205)
  "network": "shared",                  // shared | isolated | none
  "share": true, "sharePath": "/…",     // share: it has volumes; sharePath: its first volume's folder
  "volumes": [{"volume": "projects", "mount": "projects", "named": false, "folder": "/…"}],  // plan B187
  "ephemeral": false,
  "sshPort": 2201,                      // NixOS only
  "user": "alex",                       // guest user (SSH)
  "audio": true, "microphone": false, "clipboard": true, "camera": false, "midi": false,
  "displays": 1,                        // NixOS: monitors, each in a window of its own (plan B171); macOS: 1
  "display": "gpu",                     // none | window | gpu (how a plain start shows it)
  "created": "2026-10-20T08:00:00Z",
  "identity": "amber",                  // its omaflake ID words (spec §11.11), as many as idLengths.vm
  "omaflakeId": "vm:research:amber-lake-…", // the whole ID (all twelve words); UIs shorten it to idLengths.vm
  "label": "research",                  // as the UI shows it
  "address": "192.168.64.5",            // macOS guests while running: NAT address
  "agent": { … },                       // what the omaflake agent last reported (spec §11.9; agent.json), while running
  "accelerator": "kvm",                 // NixOS while running: hvf | kvm | tcg (Linux without /dev/kvm: emulated, slow)
  "location": "/Volumes/…",             // the package's place when it runs from elsewhere (plan B108)
  "latestImage": "…",                   // the newest image of its recipe's line
  "upgradable": true,
  "modules": [{"module": "omaflake.macos.github-runner", "reference": "omaflake/github-runner",   // plan B206
               "title": "GitHub Actions runner",
               "applied": "2026-12-05T10:00:00Z",     // missing: not handed to the VM yet (or not since a reset)
               "pending": false,                      // values not handed over yet: at once while it runs, else at its next start
               "missing": [],                         // required fields without a value – the row shows "not set up yet"
               "values": {"url": "https://github.com/acme"},   // its plain values – never a secret
               "secrets": ["token"],                  // secrets kept in the Keychain – names only
               "fields": [ModuleField, …]}]           // the module's create and always fields (§4.3)
}
```

### 4.2 Image

`name`, `recipe`, `source` (the recipe source's id, when known), `kind`, `system`, `revision`, `storePath`,
`created`, `line`, `path`, `sizeBytes`, `label` (its omaflake ID as short as it can be), `omaflakeId` (the whole ID),
`instances` (VM names using it), `current` (it is the newest of its line), `outdated` (its recipe evaluates to
something else now, plan B73/B82 – left out while that is not known: the check runs `nix eval` in the background, and
a recipe version that is gone has nothing to compare with; it is checked again right after the guest settings change),
`look` (the guest look it was built with, plan B135 – left out for an image from before looks), `fields` (its
modules' build values, `{<author>/<name>: {<field>: value}}`, plan B206 – left out when none). `sizeBytes` (allocated blocks, so it walks the image's
files) is only in `images.get`, not in the lists.

### 4.3 Recipe

The recipe's `recipe.toml` values (`kind`, `systems`, `cpus`, `memoryGB`, `diskGB`, `network`, `share`, `ephemeral`,
`user`, `name`, `author`, `audio`, `microphone`, `clipboard`, `camera`, `midi`, `description` – in the session's language when
the recipe has it –, `lab`, `display`, `tags`, `license`, `homepage`) plus:
`id`, `base`, `qualified` (`omaflake/nixos/dev`), `displayName`, `label`, `runsHere`, `source` (source id),
`line`, `distinction` (what tells it apart from a recipe of the same author/kind/name, plan B110), `folder`,
`installed` (`{source, version, installed}` for downloaded ones), `image` (its line's current image), `outdated`
(the recipe changed since that image was built, plan B73/B82), `versions` (its line's versions, newest first),
`parts?` (what it is made of, plan B142 – left out when its recipe.toml cannot be read): `{modules: [{reference (with
the versions it allows, "omaflake/neovim ≥ 1.0.0"), title?, version?, provides}] (title and version: the module here,
none when it is not here in an allowed version), look?, lookId? (the installed look when it is here), keymaps,
bindings: [{module, action, title, titleDe?, keys (each does it), context ("desktop" or a module), modes? (the module's
modes it works in), after? (the mode afterwards), does? (the program's own command), own? (the program's key, shown
only), from? (the key binding set that gave the key or `after`)}] (plan B147), issues: [{kind: missingModule|missingKeymap {reference, have?} (they block a build) | needs {module,
capability} | incompatible {capability, modules} | keysOverlap {first, second} | keyRule {binding}}], unfree,
requirements: {cpus, memory_gb, disk_gb}, locales: {rtl?, languages?}, files?: [{module, name, title, storePath, present,
found?, from, url?}] (plan B198: files its modules need – in the Nix Store, `found` on this computer and added at the
build's start, or missing: `images.build` then fails with `prerequisite` and the build page offers `files.add`),
fields?: [{module, reference, title, command?, fields: [ModuleField]}] (plan B206: what its modules ask – a
**ModuleField** is `{name, type (text | secret | file | choice | number | switch), when (build | create | always),
title, titleDe?, help?, helpDe?, placeholder?, placeholderDe?, required?, default?, options?, min?, max?, step?,
accept?, keep?}` (`placeholder`: a text's example in the empty field, else "Needed" or "Optional"): `build` values are
built into the image and part of its identity (`images.build fields`; never a secret), `create` values are asked when
the VM is created and handed to it at its first start, `always` values too, and they can change later (`vms.settings`);
`command` is the module's `[setup]` command that gets them)}`. `cpus`, `memoryGB`, `diskGB` are the
recipe's `[requirements]`, `network`, `share`, … its `[vm]`. `lab` is a boolean here (false when unset).

**Version** – `id`, `source`, `added` (left out for the recipe a local folder has now), `newest` (the line's
newest), `live` (in a local folder source, edited in place), `images` (built from it), `label` (its omaflake ID as
short as it can be).

`RecipeSettings` (what `vms.create` takes): the runtime values of a recipe – `kind`, `cpus`, `memoryGB`, `diskGB`,
`network`, `share`, `ephemeral`, `user`, `audio`, `microphone`, `clipboard`, `camera`, `midi`, `display`, `displays?`
(NixOS, 1 to 4; another number or a macOS VM: `unsupported-system`).

### 4.4 Others

- **Source** – `id`, `kind` (`github` | `url` | `folder`), `location`, `branch`, `displayName`, `enabled`,
  `private`, `official`, `hasToken` (a private repository's token is in the system keychain – read without its secret,
  so no keychain prompt; false for public sources).
- **CatalogRecipe** – an entry of a source's `catalog.json` (spec §11.3: `id`, `author`, `kind`, `name`,
  `description` in the session's language, `tags`, `license`, `lab`, `systems`, `modules`, `look?`, `keymaps` – as
  references with the versions they allow –, `homepage`, `version`, `files: [{path, size, sha256}]`) plus `source` and
  `runsHere`.
- **Prerequisite** – `item` (`host`, `kvm`, `nix`, `flakes`, `shell` (Nix in the user's login shells – optional, plan B160), `linuxBuilder`, `qemu`, `flake`, `sshKey` (omaflake's own key, plan B160),
  `nixDarwin` (no longer checked since plan B160),
  `credential` (at least one credential – the default; images and macOS bases are made with it, plan B139), `look` (at
  least one installed look – the default, plan B141; its action `looks.installRecommended`), `git`,
  `cli`, `builderRunning`, `flakeEval`, `nixSpace`, `ipsw`, `macBase` (plan B166: `ok` when the default credential has a
  ready base – also when only other credentials have one, its detail then adds "none for the default credential …";
  the build page checks its chosen credential itself; `missing` without any ready base; `limited` for an unfinished
  one or a user that differs from the recipes' macUser), `macSpace`; a Linux host checks `host`, `kvm`,
  `nix`, `flakes`, `qemu`, `flake`, `sshKey`, `credential`, `look`, `git`, `cli`, then `flakeEval`, `nixSpace` – no macOS preflight, plan B124), `status` (`ok` | `limited` | `missing`),
  `title` (English; UIs translate by `item`), `required`, `detail`, `hint`, `install` (a command), `settablePath`,
  `freeBytes`, `neededBytes`, `usedBytes` (nixSpace: what the Nix Store holds where it is a volume of its own, plan B149), `baseUser`, `expectedUser`. `git` and `cli` (the `omaf` command on the user's PATH) are
  optional (`required` false, not counted in `issues`).
- **MacOSRelease** – `version`, `build`, `url`, `bytes`.
- **Unreadable** – a file this omaflake cannot read (too old, too new, damaged; plan B114): `name` (the VM, image or
  recipe it belongs to – the list it comes in tells which), `reason`.
- **Job** – §5.

## 5. Jobs

Work that takes minutes runs as a **job** in the server: image builds, the macOS base, the IPSW download, the Linux
builder tasks, imports and exports, moving the data folder. The method returns at once with the job; its progress
comes as events, and `jobs.*` ask and steer.

```json
{
  "id": "j7",
  "kind": "build",          // build | macos-install | ipsw-download | builder-install-nix | builder-mount-nix | builder-setup
                            // | builder-apply | builder-clean-up | nix-clean-up | cli-install | import | export | data-move
                            // | recipe-install | look-install | module-install
                            // | builder-uninstall-nix | builder-trust | qemu-install | setup (plan B160) | diagnostics (B162)
                            // | file-add (B198) | vm-setup (B206: a VM's module values handed over) | github-sign-in (B212)
  "title": "Build dev",
  "recipe": "omaflake.nixos.dev@…",    // build, recipe-install
  "guestKind": "nixos",
  "state": "running",       // queued | checking | running | finished | failed | cancelled
  "progress": {"step": 3, "total": 5, "title": "Copying the image", "done": 0, "of": 0, "fraction": 0.62},
                            // builds: steps from the log; downloads: step/total 0, done/of in bytes
  "started": "…", "finished": "…",
  "lastOutput": "…",        // when it last wrote a line (a time)
  "cancellable": true,      // jobs.cancel would do something now
  "logLines": 412,          // lines so far (jobs.log reads them)
  "lastLine": "…",          // the newest line – what the job does now (plan B160)
  "hiddenLines": 37,        // routine lines left out of the log (still in logFile)
  "logFile": "/…/logs/image-build-….log",  // every line of the job, also the routine ones
  "result": { … },          // when finished – per kind, below
  "error": "…",             // when failed
  "errorText": {…}          // the error as a text when it has a key (§3)
}
```

Every job has a `logFile`: builds `logs/image-build-<recipe>.log`, the others `logs/<kind>[-<name>].log` (the data
move writes `data-move.log` next to config.json, as `logs/` moves along). Downloads (`ipsw-download`, the download of
`macos-install`) count `done`/`of` in bytes with `step`/`total` 0.

| Kind | `result` |
|---|---|
| `build` | `{image, removed: [image]}` – older images of its line removed (plan B52) |
| `recipe-install` | `{installed: [recipe id]}` – empty: it was up to date |
| `import` | `{kind: "vm"|"image"|"recipe", names, notes}` – names: the VM's or image's name, the recipe ids |
| `export` | `{path}` – the package written |
| `data-move` | `{dataFolder}` |
| `ipsw-download` | `{file, version}` |
| `macos-install` | `{base, existing, ready}` |
| `builder-install-nix`, `builder-mount-nix`, `builder-uninstall-nix`, `builder-trust`, `builder-setup`, `builder-apply`, `builder-clean-up`, `builder-check`, `builder-repair`, `vm-upgrade`, `nix-clean-up`, `qemu-install`, `setup` | `{message}` – what it did, in English |
| `diagnostics` | `{checks: [{id, status, detail}], file}` – a VM's diagnosis (plan B162); `file` its log, `<data>/logs/diagnostics-<vm>-<time>.log` (a new one per run) |
| `cli-install` | `{link, installed, message}` – the link, whether it is there now (install) or was removed; `message` in English |

- **Builds** queue: one build per guest kind at a time, NixOS and macOS side by side (plan B60). Right before it
  starts, a build runs the Doctor's checks for its guest kind and fails with the first blocker (`checking` state).
  A finished build prunes older images of its line (current + one before + those in use, plan B52).
- `jobs.cancel` takes a waiting job out of the queue or stops a running one (its subprocesses end, a macOS build VM
  is forced off, a half-built image is deleted). Running imports, exports, recipe installs, the data move and the
  Linux builder tasks cannot be stopped (`cancellable: false`); `macos-install` stops only during its download (OPEN:
  the installer has no cancellation yet).
- `images.build` for a recipe with a waiting or running build returns that job; a new build of a recipe replaces the
  recipe's ended build in the list. `recipes.install` likewise returns a running install of the same recipe.
- The log keeps the newest 5000 lines (`jobs.log` starts at the oldest kept); a build's full log is its `logFile`.
- Jobs live as long as the server: in the service they outlive the client that started them, and every client sees
  them. A private server that restarts loses them (their log files stay).

## 6. Events

`events.subscribe {"topics": ["vms", "images", "recipes", "jobs", "doctor", "messages"]}`. The server watches the data
folder (every 2 s while subscribed, and right after its own actions) and sends a topic's **whole list** when it
changed – a UI replaces what it shows. A newly subscribed topic gets its list at once (`jobs`: a `jobs.changed` per
job); `events.subscribe` replaces the subscription, unknown topics are left out, `[]` stops the events. Subscribing to
`doctor` runs the checks once. Update checks run only when a client asks (`updates.check`).

| Event | Params | When |
|---|---|---|
| `vms.changed` | `{vms: [Vm], unreadable: [Unreadable]}` | a VM came, went, started, stopped, changed |
| `vm.ended` | `{name, requested}` | a running VM is off; `requested` = it was stopped through this server (in the service: by any client) |
| `vm.ready` | `{name, via}` | after a start through this server: the agent reported in (`agent`) or SSH answers (`ssh`) |
| `images.changed` | `{images: [Image], unreadable: [Unreadable]}` | images built, imported, removed |
| `recipes.changed` | `{recipes: [Recipe], …}` (as `recipes.list`) | recipes installed or removed, a source or the flake changed on disk, freshness re-evaluated |
| `jobs.changed` | `{job: Job}` | a job's state or progress changed |
| `job.log` | `{id, lines: [string]}` | new log lines of a job |
| `doctor.changed` | as `doctor.check` | the checks ran (after actions, before builds) |
| `message` | `{text, level}` | something the user should read that a client cannot tell from the other events or its own answers (`info` | `warning` | `error`; English): older recipe versions pruned by `settings.set`, a recipe list that cannot be read (once per new error), a macOS VM created but not started (`vms.create` beyond the limit) |
| `view.changed` | `{page, params, model}` | a page this connection subscribed with `views.subscribe` looks different now (§10) – sent without a topic, only to that connection |

A client that does not use the views (§10) words the rest itself, in its language: the end of a job (`jobs.changed`
with an ended `state`, its `result` or `error`), `vm.ended` and `vm.ready` come without a `message`. With the views,
all of these – and the `message`s, with a key – are lines of the activity page (§10.6), worded by the core.

## 7. Methods

Params and results in short; the types are those of §4.

### Session and settings

| Method | Params | Result |
|---|---|---|
| `initialize` | `client, clientVersion, apiVersion, language?, updateFeed?` | `apiVersion, omafVersion, host: {system, os}, dataFolder, configFile, core?: {executable, size, modified}` (§2, plan B165) |
| `events.subscribe` | `topics` | `null` |
| `shutdown` | – | `null` – ends this session (§2) |
| `service.restart` | – | `{jobs}` – the service ends once no job waits or runs (§1, §2) |
| `settings.get` | – | `{settings, guestDefaults, choices: {timeZones, locales, keyboards: [{code, locale}], looks: [{name, title}]}, isDefaultDataFolder}` – `settings`: config.json's values with their defaults applied (`developerMode, checkForUpdates, notifications, keepRecipeVersions, help, volumesInFinder, volumesFolder?, volumesName?, volumesFolderInUse, hostKeyboard?, defaultCredential?, defaultLook?, defaultLocale?, flake?, qemu?, nix?, runner?, flakeInUse?, dataFolder`); `choices.looks`: the installed looks (`name` is the look's id, plan B141); `hostKeyboard`: this computer's own keyboard (plan B141; unset: as the system says) – preset for new locales and the guest's keyboard without a locale; `guestDefaults`: this computer's values (what an image without a locale gets) |
| `settings.set` | any of `developerMode, checkForUpdates, notifications, keepRecipeVersions, allowUnverifiedAuthors, help, volumesInFinder, volumesFolder, volumesName, hostKeyboard, defaultCredential, flake, qemu, nix, runner` (`null` or `""` = back to the default; keys not given stay; `hostKeyboard` takes a keyboard of `choices.keyboards` – the guest's language, time zone and keyboards are a locale's (`locales.*`), the default look is set with `looks.setDefault` (plan B141); `defaultCredential` takes a credential's id – there is always a default while there are credentials, plan B139) | `settings` – turning `keepRecipeVersions` off prunes older recipe versions; `volumesInFinder` (macOS, plan B200, default on): a folder `volumes.localized` with a link to each volume, omaflake's icon and a Finder sidebar entry, kept in step by the core service – in `volumesFolder` (a folder; default the data folder) with a link `volumes` next to it, named in the Finder `volumesName` (default "omaflake volumes", in German "omaflake Platten"); `volumesFolderInUse`: where it is now. Off, omaflake's links, the entry and the folder go again (the user's own files in it stay) |
| `looks.list` | `fetch?` | `{looks, offered, unreadable, fetched}` (plan B141) – `looks`: the looks here `[{id, reference, author, name, title, description, tags, appearance?, plain, swatches?, source, sourceName, official, installed, update, isDefault, broken?, images}]` (installed from a source, or a local folder source's, used as it is there; `broken`: installed but it cannot be read – why –, the rest is its source's entry and `update` is set, plan B156); `offered`: what the sources' catalogs offer besides (`fetch: true` – or the first call – looks into them) |
| `looks.install` | `id, source` | Job `look-install` – downloads a look (its files checked against the catalog's SHA-256 and its content hash; its author's signature kept beside it, plan B211) into `<data>/looks/<author>.<name>/`; the first one becomes the default |
| `authors.list` | – | `{authors: [{author, fingerprint, key, seen?, shipped}]}` (plan B211) – first the keys that ship with omaflake (`shipped`, no `seen`: only that key counts for its author, `authors.forget` refuses it), then the key of each other author's first valid signature; recipes and parts signed with it carry `signature: {fingerprint, known: true}` in `recipes.list`, `looks.list` and `modules.list` (and their offered entries), signed with another key `known: false`; without a valid signature there is no `signature` |
| `authors.forget` | `author` | `null` – drops an author's keys (after they changed their key): the next valid signature's key becomes theirs |
| `github.status` | – | `{available, login?, orgs: [{login, groups}], checked?, pending?: {userCode, verificationUri, expires}, installUrl}` (plan B212) – the sign-in with omaflake's GitHub App: `available` false while this omaflake has no app (its client ID); `orgs` the organisations the app is installed in with their runner groups ("Default" first); `pending` while a sign-in waits for its code. Read from `~/.omaflake/github.json` – no Keychain, no network |
| `github.login` | – | Job (`github-sign-in`) → `result: {message}` – starts GitHub's device flow (`pending` in `github.status` and the settings page at once) and waits until the code is typed at `verificationUri`, then keeps the user access token and its refresh token in the Keychain / Secret Service (account `github-app`) and reads the user and the app's organisations. `in-use` while another sign-in waits; cancelling the job ends it |
| `github.refresh` | – | `github.status`'s answer – the organisations and runner groups read again |
| `github.logout` | – | `github.status`'s answer, with `note?` as in `credentials.remove` – the tokens and github.json go (the app stays authorised on GitHub until the user revokes it there) |
| `looks.installAll` | `items: [{id, source}]` | `[Job]` – job `look-install` per source: the looks the Looks tab offers ("Install All") |
| `looks.installRecommended` | – | Job `look-install` – omaflake's own look and Catppuccin from the official catalog (the Doctor's action) |
| `looks.remove` | `id` | `null` – refused while images are built with it (`in-use`); another one becomes the default |
| `looks.setDefault` | `id` | `null` – the look new images get unless the build chooses another |
| `credentials.list` | – | `[{id, name, user?, fullName?, email?, hasPassword, isDefault}]` (plan B137; a password never leaves the keychain/keyring) |
| `credentials.add` | `name, user, password, fullName?, email?` | `{credential, note?}` – every credential has a user and a password (plan B138, B139); the first one becomes the default; `note` says when the password went to a file (no keyring) |
| `credentials.update` | `id`, any of `name, user, fullName, email, password` (`""` clears a value; a password can be changed, not removed) | `{credential, note?}` – while images use it only `name` and `password` may change, while a macOS base uses it only `name` (`in-use` otherwise) |
| `credentials.remove` | `id` | `null` – its password goes too (`prerequisite` while the keychain/keyring is locked, or holds it and cannot be reached: nothing is removed); `{note}` when no password was found but the keychain/keyring could not be asked – one kept there is still there; refused while images or a macOS base use it (`in-use`); another one becomes the default |
| `credentials.forgetKeyring` | – | `{forgotten}` (how many) – Linux, when the keyring is gone for good: forgets which passwords and tokens – of credentials, sources, modules and GitHub – `tokens.json` notes in it; what is in the keyring stays there. An error while the keyring can be reached |
| `credentials.copyPassword` | `id` | `null` – asks the owner first (macOS: Touch ID or the login password, LocalAuthentication), copies the password to the clipboard and clears it after 90 s; refused when not confirmed (plan B138) |
| `locales.list` | – | `[{id, name, locale, timeZone, keyboards, isDefault, images}]` (plan B141) – where a guest lives: one language and region, one time zone, one to three keyboards (the first the default); kept in config.json, never in a catalog |
| `locales.add` | `name, locale, timeZone, keyboards` | `{id}` – the first one becomes the default; names are unique (any case, `exists`); one to three keyboards, none twice |
| `locales.update` | `id`, any of `name, locale, timeZone, keyboards` | `{id}` – while images are built with it only `name` may change (`in-use`) |
| `locales.remove` | `id` | `null` – refused while images are built with it (`in-use`); another one becomes the default |
| `locales.setDefault` | `id` | `null` – the locale new images get unless the build chooses another |
| `profiles.list` | – | `[{id, name, cpus, memoryGB, isDefault}]` (plan B142) – how big a new VM is; kept in config.json |
| `profiles.add` | `name, cpus?, memoryGB?` | `{id}` – the first one becomes the default; names are unique (any case) |
| `profiles.update` | `id`, any of `name, cpus, memoryGB` | `{id}` – VMs created with it keep their size |
| `profiles.remove` | `id` | `null` – another one becomes the default |
| `profiles.setDefault` | `id` | `null` – the profile new VMs get unless another is chosen |
| `networks.list` | – | `[{name, subnet, switchAddress, running, members: [{vm, address, mac, connected, rxBytes, txBytes}]}]` (plan B170, spec §11.12) – the networks between VMs; `running`: its switch runs; `connected`, bytes: the member's card on the running switch |
| `networks.create` | `name` | `{name, subnet}` – lowercase letters, digits, dashes (1–24); the first free `10.231.<n>.0/24` |
| `networks.remove` | `name` | `null` – its members lose that card at their next start; a running switch ends |
| `networks.join` | `network, vm` | `{address, now}` – the VM's fixed address in it (kept while it stays); a running NixOS VM gets its card at once (`now`, plan B179), any other from its next start; at most 4 networks per VM. `networks.leave` unplugs a running NixOS VM's card at once too |
| `networks.leave` | `network, vm` | `null` – from the VM's next start |
| `tunnels.list` | – | `[{id, from, to, port, toPort, on, state, auto, container?, network?}]` (plan B224, spec §11.12) – the tunnels: `to`'s port `toPort` on the localhost of `from` (a VM, or `"mac"` – this computer) at `port`; made by hand (`t<n>`) or automatic from a Docker VM's published ports (`auto:<docker vm>:<port>:<member>`, `auto`, `container`); `state`: `open`, `off`, `conflict` (an earlier tunnel has that port there) or `noNetwork` (the two VMs share none); `network`: the one it goes through |
| `tunnels.add` | `from, to, port, toPort?` | the tunnel (as in `tunnels.list`, without `state`) – `toPort` defaults to `port`; `from` a VM in a network with `to`, or `"mac"`; `exists` when `from` has that port already; counts at once, also while the VMs run |
| `tunnels.remove` | `id` | `null` – one made by hand; an automatic one is switched off instead (`tunnels.set`) |
| `tunnels.set` | `id, on` | `null` – switches a tunnel on or off, automatic ones too (kept as `off` in networks.json) |
| `modules.list` | `fetch?` | `{parts, offered, unreadable, fetched}` (plan B142) – `parts`: the modules and key binding sets here `[{id, reference, kind: module|keymap, platform?, title, description, version, tags, provides, needs, enhances, keys (a module's actions → default key; a set's "<module> <action>" → key), unfree, source, sourceName, official, installed, update, broken? (installed but it cannot be read – why; the rest is its source's entry, `update` set, plan B156), changed? (installed but its files are not what was installed – changed by hand or mixed up by an install; `update` set when a source offers it, to install it again), recipes (the recipes here made of it)}]`; `offered`: what the catalogs offer besides (`fetch: true` – or the first call – looks into them) |
| `modules.install` | `id, source` | Job `module-install` – a module (`<author>.<platform>.<name>`) or key binding set (`<author>.keymap.<name>`), every file checked against the catalog's SHA-256 |
| `modules.installAll` | `items: [{id, source}]` | Job `module-install` – the modules and key binding sets the Modules tab offers, one after the other; one that fails does not keep the others out |
| `modules.remove` | `id` | `null` – recipes made of it cannot be built until it is back |
| `bases.list` | – | `[{name, path, osBuild?, user?, ready, newest, created?, sizeBytes?, credential?, credentialName?, ownKey, version?, inUse, unchained?}]` – the macOS bases (`bases/mac-base-*`, and their unchained copies `bases/mac-unchained-*` with `unchained: true`, plan B184; plan B138), with the credential of their user (plan B139); `newest`: the newest ready base of its credential (plan B166); `ownKey`: it knows omaflake's own SSH key; `version`: the macOS version when known at creation; `inUse`: an active job uses it (an image build, or a new base replacing it) |
| `bases.remove` | `name` | `null` – deletes the base; refused while a macOS base is installed or a macOS image is built (older; `macos.removeBase` refuses only while a job uses that base) |
| `bases.assign` | `name, credential` | `null` – writes the credential (ID or name) into a base created before bases kept theirs (`omaflake-base.json`, plan B139); its user must be the base's |
| `dataFolder.move` | `target` | Job `data-move` (all VMs must be stopped) |
| `updates.check` | – | `{state: "noFeed"|"upToDate"|"available"|"off", release?: {version, url, sha256?, notes?, page?}}` – a feed that cannot be read is an error (`network`) |

### VMs

| Method | Params | Result |
|---|---|---|
| `vms.list` | – | `{vms: [Vm], unreadable}` |
| `vms.get` | `name` | `Vm` |
| `vms.create` | `name, image, settings: RecipeSettings, sharePath?, volumes?: [{volume, as?, create?, path?}], start?, fields?: {<module>: {<field>: value}}` | `Vm` – from exactly that image (plan B100); `fields` (plan B206): its modules' create and always values, checked as `vms.settings` checks them – a required one missing is refused; `volumes` (plan B187): its volumes – `create` makes a new one first (in `path` or `share/<volume>`), `as` the name in the VM; without `volumes` the recipe's own one when it shares a folder (in `sharePath`); `start` starts it after creating (a macOS VM beyond the limit is created, not started, with a `message`) |
| `vms.start` | `name, display?: "auto"|"none"|"window"|"gpu", gl?: "on"|"es", recovery?` | `Vm` – `auto` (default): the UI's start – a window, with 3D where QEMU can; refused beyond the macOS limit (`mac-limit`); `recovery`: a macOS VM into macOS Recovery (`omaf start --recovery`; `unsupported-system` for a NixOS VM) |
| `vms.stop` | `name, timeout? (s, 60)` | `{result}` – `alreadyStopped`, `powerdown`, `quit`, `forcedOff`, `killed`; anything but `powerdown`/`alreadyStopped` is an activity line ("… forced off – the clean shutdown did not take") |
| `vms.reset` / `vms.remove` | `name` | `null` – refused while running; `vms.remove` with `{note}`, and `prerequisite` for its modules' secrets, as `credentials.remove` |
| `vms.upgrade` | `name, image?, keep?` | `Vm` – to its line's newest image unless `image` is named; refused while running (a fresh disk from the image). `keep: true` (plan B178): Job (`vm-upgrade`) → `result: {message}` – the running VM gets the image's system in place (built if needed, `nix copy` over SSH, switched to: NixOS `switch-to-configuration switch`, macOS `activate`), keeps its disk and files; the VM's `systemImage` (instance.json) names it. Needs an image from 0.8.0 on in a NixOS VM (its sudo rule) |
| `vms.setup` | `name, module?` (its reference or id), `all?` | Job (`vm-setup`) → `result: {message}` (plan B206): hands the running VM its modules' values – those not handed over yet (`pending`), or every module's with `all`, `module` only that one's. For each module the guest's `[setup]` command (module/v4) runs as `<command> --omaflake-setup` over SSH, after waiting until it is on the PATH, with the VM's name in `OMAFLAKE_VM` and the host's short name in `OMAFLAKE_HOST` (a NixOS guest's host name is its recipe's, the same in every VM of an image) and one JSON object on standard input: every create and always field in its type (text, number, switch, choice as given; a file field as the path the file was copied to in the guest; a `github-runners` field (module/v5, plan B212) as a list of `{org, group, count, token}` with a registration token minted on the host just before, and – for an organisation whose runners went or became fewer – `remove_token` (a row of `count: 0` when none stay); a missing optional value `null`). Removing a VM deregisters its runners on GitHub from the host (`vms.remove`). No value reaches a log, the activity or an event. `vm-stopped` when the VM does not answer over SSH; refused at once while a required value is missing. After `vms.start` it runs by itself when values are pending (an ephemeral VM: every start) and none is missing |
| `vms.settings` | `name, fields?: {<module>: {<field>: value}}, clear?: {<module>: [<field>]}, apply?` (default true) | `Vm`, or with `apply` on a running VM with new values the `vm-setup` job (plan B206) – stores a VM's always values (create values are given only to `vms.create`; a field that is not an always field is refused): each checked against its field; a plain value in the VM's `setup.json`, a secret in the Keychain or Secret Service (account `vm-field:<omaflake ID>:<module>:<field>`) – or, without `keep`, only until it is handed over. `clear` removes values. With `apply` and the VM running, the new values are handed over at once; else at its next start. `vms.remove` deletes the kept secrets; `vms.reset` and an upgrade keep the values and hand them over again |
| `vms.set` | `name, audio?, microphone?, clipboard?, camera?, midi?, cpus?, memoryGb?, diskGb?, displays?` | `{vm, takesEffectAtNextStart}` – ports of other VMs are tunnels since plan B224 (`tunnels.*`); `diskGb` (plan B164, B205) the size the disk gets at the VM's next start – also while it runs; until then it may go back down to the disk it has now (`Vm.diskGBNow`; smaller than that or above 4096 `unsupported-system`). At the start a NixOS VM's overlay grows (`qemu-img resize`, the guest's file system takes it at boot); a macOS VM's disk.img grows on the Mac – the partition table written anew without the fallback recovery behind the system container, then `diskutil apfs resizeContainer` on the image attached without mounting (also for a disk an older omaflake made larger whose guest could not take it); `cpus`/`memoryGb` (plan B164) only while stopped (`vm-running`), 1 to this computer's cores and 2 GB to its memory less 2 GB (`unsupported-system` beyond); `displays` (plan B171) NixOS only, 1 to 4, while stopped |
| `vms.ssh` | `name, command?: [string]` | `{argv, shellLine}` – what to run in a terminal |
| `vms.agent` | `name, wait? (s)` | the agent's report (spec §11.9; agent.json) or `null` – `wait`: up to that long for a report that says the agent is up |
| `vms.log` | `name, lines? (200), qemu?` | `{lines: [string]}` – NixOS: the serial console (`qemu`: QEMU's own log); macOS: the runner's log |
| `vms.wait` | `name, timeout? (s, 300)` | `{via}` – blocks until SSH or the agent answers; `vm-stopped` when it does not run |
| `vms.share` | `name` | `{path}` – the folder of its first volume, created if it is a default one |
| `volumes.list` | – | `[{name, folder, custom, vms: [{vm, mount}], vault, unlocked}]` (plan B187, spec §11.13) – `mount`: the VM sees it at `/Volumes/<mount>`; `vault`: an encrypted volume (plan B188), its files at its folder only while `unlocked` |
| `volumes.create` | `name, path?, vault?, password?` | `{name, folder}` – lowercase letters, digits, dashes (1–31); `path` an existing folder, else `share/<name>` is made. `vault: true` with `password` (no `path`): an encrypted container in `vaults/`, unlocked at once; the password is kept nowhere |
| `volumes.unlock` | `name, password` | `null` – a vault's files at its folder; `auth` for a wrong password (plan B188) |
| `volumes.lock` | `name` | `null` – a vault's files away again; `vm-running` while a running VM has it. `vms.stop` locks the vaults no running VM has any more |
| `volumes.remove` | `name` | `null` – out of its VMs and forgotten; the folder stays |
| `volumes.attach` | `volume, vm, as?` | `{now: false}` – from the VM's next start; `as` the name in the VM (default the folder's); at most 8 per VM, no name twice in a VM |
| `volumes.detach` | `volume, vm` | `null` – from the VM's next start |
| `volumes.rename` | `volume, vm, as?` | `null` – the name in the VM; empty or missing: the folder's |
| `volumes.reveal` | `name` | `{path}` – its folder, made if it is a default one |
| `diagnostics.run` | `name` | Job `diagnostics` → `result: {checks, file}` – the running VM's diagnosis (plan B162; page `diagnostics`, §10.5); one per VM at a time (a second call answers the running job); `vm-stopped` when the VM does not run |
| `diagnostics.confirm` | `name, check, ok` | the `diagnostics` page's model – a check waiting for the user (`confirm`: sound, microphone) becomes `pass` or `fail`, logged and kept |
| `diagnostics.copy` | `name` | `{copied}` – the VM's newest diagnosis log on this computer's clipboard (macOS: pbcopy; Linux: the bridge's clipboard backend, else wl-copy or xclip) |
| `vms.nextName` | `recipe` | `{name}` – the first free VM name for it (`dev`, `dev-2`, …) |
| `vms.forget` | `name` | `null` – stop listing a VM that runs from elsewhere (its package stays) |
| `vms.useExternal` | `path, confirmNetwork?` | `Vm` – a VM package that runs from where it is; `{networkVolume: true}` in the error data when it is on a network volume and `confirmNetwork` was not set |
| `vms.limits` | – | `{macMax, macRunning: [name]}` |

### Images

| Method | Params | Result |
|---|---|---|
| `images.list` | – | `{images: [Image], unreadable}` – an Image's `moduleFields` (plan B206): what its modules ask when a VM is made of it (`[{module, reference, title, command?, fields: [ModuleField]}]`) – its recipe's while that version is here, else what the image kept at its build (`image.json` `moduleFields`), else the newest version of its line here |
| `images.get` | `name` | `Image` with `sizeBytes` |
| `images.unchain` | `name, noTools?` | Job `build` (under the image's recipe, in the macOS builds' queue) → `result: {image, removed: []}` – the unchained copy of a macOS image (plan B184): a second image with `unchained: true`, the same system, System Integrity Protection off, omaflake Tools with the camera extension (`noTools`: without). Its log says what the user is to do in the VM's window, as for `macos.unchainBase`. The image needs its credential here (`prerequisite` without) |
| `images.build` | `recipe, credential?, look?, locale?, base?, unchained?, keepFailed?, window?, fields?` | Job `build` – `fields` (plan B206): the modules' build values `{<module>: {<field>: value}}` (a field's default when left out; a secret is refused), built into the image (`settings.json` → the module's `omaflake.fields`) and part of its key; `credential`: a credential's id, left out (or `""`) the default – without any credential `prerequisite`; `look`: an installed look (id, `<author>/<name>`, name or title), left out (or `""`) the default (plan B137, B141) – its data goes to the image flake (`settings.look`); without any look the Doctor blocks the build; left out, the recipe's suggested look when it is installed (plan B142);
`locale`: a locale's id or name, left out (or `""`) the default – without any locale the image gets this computer's
values (plan B141). A recipe whose modules or key binding sets are not here is refused (`prerequisite`, plan B142). A macOS recipe is built on the newest base of the chosen credential (plan B166; without one: `prerequisite` "No macOS base for the credential …") with the base's user and the credential's stored password – nothing is asked (plan B139); when the credential has no base but a base without a credential exists, that one is taken and refused (`prerequisite`, assign a credential); `base`: the base folder, default as said; `keepFailed`: keep a failed build folder; `window`: the build VM in a window (`omaf-runner run --window`), NixOS builds ignore it) |
| `images.remove` | `name` | `null` – refused while VMs use it (`in-use`) |

### Recipes and sources

| Method | Params | Result |
|---|---|---|
| `recipes.list` | `all?` | `{recipes: [Recipe], lines: {line: [Version]}, idLengths: {recipe, image, vm}, qemuGL, unreadable, labHidden}` – lab recipes only in developer mode or with `all` |
| `recipes.available` | – | fetches the enabled remote sources' catalogs: `{offered: [CatalogRecipe], updates: [{id, recipe: CatalogRecipe}], suggested: [CatalogRecipe], errors: {sourceId: message}}` |
| `recipes.install` | `id, source` | Job `recipe-install` – the recipe and what it is made of that is not here: its modules, key binding sets and look, each from the first source that has it in a version the recipe allows (the official catalog last, plan B142) |
| `recipes.installParts` | `id` | Job `recipe-install` – what a recipe here is made of and is missing (the build page's "Install Missing Parts") |
| `recipes.save` | `name, platform, description?, modules: ["<author>/<name>"], look?, keymaps?, requirements: {cpus, memory_gb, disk_gb}, vm: {display, network, share, ephemeral}, previous?` | `{base}` – a recipe of your own, written into My Recipes (`<data>/my-recipes/recipes/my/<platform>/<name>/recipe.toml`, recipe v2), which becomes the first source; `previous` ("my.nixos.work"): the recipe edited – renamed, its old folder goes |
| `recipes.delete` | `base` | `null` – deletes one of your own recipes ("my.<platform>.<name>"); images built from it stay |
| `keymaps.save` | `name, title?, description?, keys: {"<author>/<name>": {"<action>": key \| [keys] \| {key?, after?}}}, previous?` | `{reference}` ("my/<name>") – a key binding set of your own, written into My Recipes' folder (`keymaps/my/<name>/keymap.toml`, keymap v2; plan B147), which becomes the first source; `previous`: the set edited – renamed, its old folder goes |
| `looks.save` | `name, look, previous?` | `{reference: "my/<name>"}` (plan B150) – writes `looks/my/<name>/look.toml` (v1) in My Recipes' folder from `look` (its data as the look studio puts it together: title, description, appearance, tags, plain, colors, terminal, desktop, neovim, emacs, macos); `previous` renames |
| `looks.delete` | `name` | – one of yours |
| `keymaps.delete` | `name` | `null` – deletes one of your own key binding sets; recipes that name it get each module's own keys |
| `recipes.installSuggested` | – | `[Job]` |
| `recipes.remove` | `id` | `null` |
| `recipes.removeLine` | `line` | `{removed: [id], kept: [id]}` – kept: images use them, or they live in a local folder |
| `recipes.pruneVersions` | – | `{removed: [id]}` |
| `sources.list` | – | `[Source]` |
| `sources.add` | `input, private?, token?, branch?, first?` | `{source, note}` – checked before it is kept (`exists` when it is a source already); a private repository needs `token`, which goes to the system keychain, never into a file |
| `catalog.init` | `folder, author, name?, from?` | `{source, note}` (plan B216) – a catalog of one's own: the official catalog's template (`template/` with its `tools/catalog.py`, `capabilities.toml`, `tags.toml`; `from` another catalog's `owner/repo[@branch]` or a checkout) copied into `folder` (absolute, new or empty – `exists` otherwise) with `author` in it, then added as the first source (as `sources.add {input: folder, first: true}`) |
| `sources.remove` | `id` | `null` (its token leaves the keychain; `prerequisite` while that is locked, or holds it and cannot be reached: nothing is removed) or `{note}`, as `credentials.remove` |
| `sources.setEnabled` | `id, enabled` | `[Source]` |
| `sources.move` | `id, up` | `[Source]` |
| `sources.check` | – | `{results: {sourceId: {ok, note}}}` |

### Packages (spec §11.10)

| Method | Params | Result |
|---|---|---|
| `packages.inspect` | `path, expect?: "vm"|"image"|"recipe", external?` | `{kind, valid, reason?, conflict?: {vmName, suggestedName}|{image}, networkVolume}` – `reason` a text (§10.2; today the core's English message, no key); what an open panel checks before it closes, and what an import would ask about (`suggestedName`: the first free name to import a VM under) |
| `packages.import` | `path, name?, replace?` | Job `import` → `result: {kind, names, notes}` (§5) |
| `packages.export` | `kind: "vm"|"image"|"recipe", name, folder, withImage?` | Job `export` → `result: {path}` (`withImage` unset: as `Transfer::carries_image` decides) |

### Doctor, macOS base, Linux builder

| Method | Params | Result |
|---|---|---|
| `doctor.check` | – | `{prerequisites, nixosPreflight, macosPreflight, latestRelease?, buildBlockers: {nixos, macos}, startBlockers: {nixos, macos}, issues, requirementsMissing, hasMacBase, macBaseUser?, builderSystemIsOmaflakes, cli?, checked}` – blockers are Prerequisites; `builderSystemIsOmaflakes`: this Mac's nix-darwin system comes from omaflake's image flake (else `builder.apply` needs `force`); `cli: {link, target?, installed, blocked, onPath, admin}`: the `omaf` command's link (where Install puts it, this omaflake's `omaf` it points to – absent when the core does not run as `omaf` –, omaflake's link is there, a file that is not omaflake's is in the way, the link's folder is on the login PATH, Install asks for an administrator); a build runs these checks right before it starts, `vms.start` refuses a start blocker of the last check (`prerequisite`) |
| `doctor.setPath` | `item: "nix"|"qemu"|"flake", path` | as `doctor.check` |
| `macos.downloadIpsw` | – | Job `ipsw-download` → `result: {file, version}` (cancel pauses; it continues from there) |
| `macos.removeBase` | `name` | `null` – removes a base (its folder, plan B166); refused while an image build uses it (`in-use`) |
| `macos.unchainBase` | `name, noTools?` | Job `macos-install` → `result: {base, existing, ready}` – the unchained copy of a ready base (plan B184): `bases/mac-unchained-<…>`, System Integrity Protection off, with omaflake Tools and omaflake's camera extension (`noTools`: without). The job starts the copy in a window twice and its log says what the user is to do there: `csrutil disable` in macOS Recovery, the approval of the camera extension. The base it is copied from is `inUse` meanwhile. `images.build` with `unchained: true` builds from the credential's newest unchained base (none: `prerequisite`); an image from one has `unchained: true`, is never its recipe's current image and is left by the retention |
| `macos.installBase` | `credential?, ipsw?, replace?, cpus?, memoryGb?, diskGb?, window?, noFirstBoot?` | Job `macos-install` → `result: {base, existing, ready}` – one base per macOS build and credential (plan B166): `mac-base-<build>` for the first, `mac-base-<build>-<credential>` for others; `replace`: a base to supersede – the new one is made first, the old one removed after it is ready; `cpus`, `memoryGb`, `diskGb`: the installation's size (4, 8, 80), `window`: the first boot in a window, `noFirstBoot`: stop after the clone (`ready: false`) – what `omaf macos install` passes – the guest user, full name and password from the credential (ID or name; default: the default credential), recorded in the base (plan B139); `user, fullName, password` directly still work (API version 1) |
| `doctor.installCli` / `doctor.uninstallCli` | – | Job `cli-install` → `result: {link, installed, message}` – the `omaf` command (plan B122): a symlink to this omaflake's `omaf` (inside omaflake.app the bundled `Contents/MacOS/omaf`, else the running executable or the `omaf` next to it). macOS: `/usr/local/bin/omaf` through the administrator dialog (a dismissed dialog cancels the job); Linux: `~/.local/bin/omaf`, no root. Install replaces a link or an older `omaf` there and refuses another file (`exists`); Uninstall removes only omaflake's link (`not-found` otherwise); one at a time (`in-use`) |
| `builder.installNix` / `builder.mountNix` / `builder.uninstallNix` / `builder.trust` | – | Job → `result: {message}` – the only steps that ask for an administrator (the system's own dialog; their output streams into the job): Nix with `--no-modify-profile --enable-flakes` and the user among `trusted-users`; mount the Nix Store; remove a half-done install (`/nix/nix-installer uninstall`); add the user to `trusted-users` for a Nix omaflake did not install (plan B160). A dismissed dialog cancels the job |
| `builder.setup` / `builder.apply` (`force?`) / `builder.cleanUp` | – | Job → `result: {message}` – omaflake's own Linux builder, as the user: set up (key, nixpkgs' builder from the binary cache, LaunchAgent, then omaflake's builder – docs/linux-builder.md), built again with its settings, unused data removed. With nix-darwin's builder (Nix has one of its own) apply and clean up keep their administrator steps, and `builder.apply` on a nix-darwin system that is not omaflake's needs `force` (error data `replacesConfiguration`) |
| `builder.check` / `builder.repair` | – | Job (`builder-check`, `builder-repair`) → `result: {message}` (plan B175): does the Linux builder accept this Mac's builds – a tiny Linux build whose input the Mac just built (unsigned), through the Nix daemon as the user; fails when the builder refuses it. Repair gives the builder a new disk (omaflake's own as the user; nix-darwin's through the administrator dialog) and checks again. A refusal seen in an image build is noted (`<data>/builder/refused`); the Doctor's `builderRunning` then checks again and reports detail `refuses this Mac's builds` |
| `setup.welcome` | `guests` ("nixos", "macos", "both"), `recommended`, `lab`, `user?`, `fullName?`, `password?` | `Jobs` (plan B144) – the first start's answers: a credential while there is none (user, full name, password), developer mode, then Set Up for NixOS, the catalog's suggested recipes of the chosen kinds and the macOS base for the credential; a job that cannot start now is a warning message. The page `welcome` (a credential form) asks for them |
| `qemu.install` | `upgrade?` | Job → `result: {message}` – omaflake's QEMU with `nix profile add` (`upgrade`: the installed one removed first), its output in the job |
| `setup.nixos` | – | Job `setup` → `result: {message}` – everything NixOS guests need, one step after the other (`progress`: step of 6 with the step's title): Nix, Nix in the shell, omaflake's SSH key, QEMU, a look, the Linux builder; done steps are skipped; on a Mac without a hypervisor the builder is skipped and the message says so |
| `shell.add` / `shell.remove` | – | as `doctor.check` – omaflake's marked block that loads Nix in ~/.zshrc (and ~/.bash_profile for bash users) |
| `doctor.createSshKey` | – | as `doctor.check` – creates omaflake's own SSH key (`<data>/ssh/id_ed25519`, no passphrase) |
| *(every setup job)* | | one at a time (`in-use`) |
| `files.add` | `module` (id or reference), `name?` (the module's first file), `path?` (default: found where the module looks) | Job (`file-add`) → `result: {message}` (plan B198): a file a module needs (module.toml `[[files]]`) – a `.xip` or `.zip` is unpacked, a folder or app taken as it is – added to the Nix Store (`nix-store --add-fixed`) and checked to land at the path its hash names; another content is refused (`prerequisite`) and taken out of the store again. One at a time (`in-use`) |
| `nix.cleanUp` | – | Job (`nix-clean-up`) → `result: {message}` (plan B149): `nix-collect-garbage` as the user – removes what nothing uses from the Nix Store; profiles' generations stay; not while a build runs (`in-use`). The Doctor offers it at `nixSpace` ("Clean Up …", with a question) |

### Views (§10)

| Method | Params | Result |
|---|---|---|
| `views.get` | `page, params?` | the page's model |
| `views.subscribe` | `pages: [{page, params?}]` | `null` – replaces the subscription; each page comes at once as `view.changed`, then whenever its model changes; `[]` stops them |
| `activity.clear` | – | `null` – empties the activity list |
| `recipes.installAll` | `items: [{id, source}]` | `[Job]` – installs each recipe, with what it is made of ("Install All" of the Recipes tab) |
| `recipes.installUpdates` | – | `[Job]` – installs every newer version the sources have of downloaded recipes ("Update All") |

### Jobs

| Method | Params | Result |
|---|---|---|
| `jobs.list` | – | `[Job]` |
| `jobs.log` | `id, from?` | `{lines, next}` |
| `jobs.cancel` | `id` | `Job` |
| `jobs.dismiss` | `id` | `null` – an ended job leaves the list (`in-use` while it runs) |

## 8. Secrets

Passwords (`images.build`, `macos.installBase`) and tokens (`sources.add`) travel only over the pipe between the UI
and its own `omaf serve`, or over the service's socket (mode 0600, this user's connections only, §1). The server never logs params of these methods, keeps a password only until it is used and
stores tokens only in the system keychain (macOS Keychain; Linux: OPEN).

## 9. Status

API v1 is new with the Rust core (plan B117). The method tables are the contract; the Rust types in
`crates/omaflake-core/src/types.rs` (`omaflake-client` on crates.io passes them on) are its implementation, and their JSON Schema is OPEN (to be generated from
those types and published under `schema/api/`).

**Contract tests.** `crates/omaflake-service/testdata/api/*.json` holds a representative value of every result, event
and error (and the params `initialize` and `vms.create` get): the Rust tests (`contract`) write them from the
types (`OMAF_UPDATE_GOLDEN=1 cargo test -p omaflake-service contract` after a deliberate change, otherwise they
compare), and the Swift tests (`APIContractTests`) decode each with the app's types – strictly, a required field is
never defaulted. The page models of §10 are in `testdata/api/views/` (every page from one fixture context, the
`view.changed` event and the params of `views.get`/`views.subscribe`); the interfaces decode against them. `CoreEndToEndTests` starts the real `omaf serve` (`OMAF_BIN=target/debug/omaf swift test`) on a
fresh data folder and decodes every read method and the events.

## 10. Views – what each page shows

The interfaces – the SwiftUI app (macOS), the iced app (Linux) and the terminal interface `omaf ui` (ratatui, macOS
and Linux) – share not widgets but **what each page shows** (plan B121): the core builds a *page model* with the rows,
their labels, lamps and badges, the actions with whether they can be done now and why not, the questions they ask,
filters, sorting and form fields with their defaults and what is wrong with them. A UI draws it with the design tokens
(B119), sends the actions it names and keeps only what is its own: which tab and page are open, which rows are
expanded, the filter it asked with, what the user is typing, whether the activity was seen, launch at login, its
language. The model is the app's presentation as of B117, its types are in `crates/omaflake-core/src/views/` (one module
per page; the Rust types there are the contract, the JSON below their shape), the core builds them in
`crates/omaflake-service/src/views/`.

### 10.1 Getting and following pages

```json
→ {"jsonrpc":"2.0","id":5,"method":"views.get","params":{"page":"vms","params":{"filter":{"status":true}}}}
← {"jsonrpc":"2.0","id":5,"result":{"title":{"key":"Virtual Machines","text":"Virtual Machines"},"count":1,"of":2,…}}
→ {"jsonrpc":"2.0","id":6,"method":"views.subscribe","params":{"pages":[{"page":"home"},{"page":"vms","params":{"filter":{"status":true}}}]}}
← {"jsonrpc":"2.0","method":"view.changed","params":{"page":"vms","params":{"filter":{"status":true}},"model":{…}}}
```

- `views.get {page, params}` builds a page now. Unknown pages are `-32602`; a VM, image or image for a new VM that is
  not there is `not-found`.
- `views.subscribe {pages}` replaces **this connection's** subscribed pages (a page with other params is another page –
  a UI that changes a filter subscribes again). With the service (§1) every connection subscribes its own pages and
  gets `view.changed` only for them, built in its language (`initialize`); `views.get` works on any connection. Each
  page new in the subscription comes at once as `view.changed {page, params, model}` (one that stays subscribed with the
  same params is not sent again for it), then again whenever its model
  differs from the one sent last: the watcher rebuilds subscribed pages at every look at the data folder (2 s), after
  actions, when a job changes and when the activity list grows (at most every 0.3 s). The whole model comes each
  time – a UI replaces what it shows. A page that cannot be built comes as `model: {"error": {message, kind, text}}`
  (`text` as in §3, null without a key).
  Subscribing to `doctor` or `macBase` runs the Doctor's checks once if they never ran.
- Typical: a UI subscribes to `home`, `activity` and the page it shows (with its params); the build page's log comes
  with the `jobs` topic (`job.log`) or `jobs.log`.
  `omaf ui` (crate `omaflake-tui`) does exactly this and is the reference client of the page models: every page is drawn
  from its model only.

Pages and their params:

| Page | Params | What |
|---|---|---|
| `home` | – | the header's buttons (Doctor with its issue count, Settings, data folder, Quit), the tabs with their badges and `group`, and `groups: [{id, title, icon, attention}]` (plan B147) – `run` (vms, images, activity), `workshop` (recipes – "Build Images" –, recipeStudio, keymapStudio), `catalog` (recipeCatalog, modules, looks, keymaps, sources), `profiles` (credentials, locales, profiles – "Performance") |
| `vms` | `filter?` | the VMs tab (§10.5) |
| `vm` | `name` | one VM: `{row}` as in `vms` (a TUI's detail screen) |
| `images` | `filter?` | the Images tab: build jobs on top, then every image |
| `image` | `name` | one image: `{row}`, with its size |
| `recipes` | `filter?` | the Recipes tab: one row per line, updates, offers, the first start's suggestion |
| `newVm` | `image, values?` | the New VM form for exactly that image (plan B100) |
| `build` | `recipe` | the Build Image page of one recipe |
| `doctor` | – | versions and updates, the checks in three sections with their actions |
| `diagnostics` | `name` | a running VM's diagnosis (plan B162): its checks with status, detail, hint and actions, the run's log |
| `credentials` | – | the credentials, each with its usage and Copy Password (plan B137, B138) |
| `looks` | – | the Looks tab: the looks here with their colours, usage and the default, what the sources offer besides (plan B141) |
| `modules` | – | the Modules tab: modules and key binding sets here with the recipes made of them, what the sources offer (plan B142; the looks' shape) |
| `locales`, `locale` | `id?, values?` | the locales and one locale's form (plan B141; the credentials' shapes) |
| `profiles`, `profile` | `id?, values?` | the profiles and one profile's form (plan B142; the credentials' shapes) |
| `recipeStudio` | `id?, values?` | a recipe of your own put together from the catalog's modules – searched with suggestions, narrowed by chips, five a page (plan B148) –, a look and key bindings (plan B147; before it `recipeEditor`, plan B142) |
| `credential` | `id?` | one credential's form: new, or to edit (only the name while images use it) |
| `vmSettings` | `name` | a VM's settings (plan B206): every always field of its modules, grouped by module, in the credentials' shape; Save sends `vms.settings` |
| `baseCredential` | `name` | the same form for a macOS base from before bases kept their credential: which one its user has (plan B139) |
| `recipeCatalog` | `filter?` | the recipes the sources offer (plan B147): the shape of `recipes` with `rows` empty – `offered`, the sources' `errors`, the lab hint, Install All; `recipes` itself ("Build Images") has the recipes here, their updates and the first start's suggestion |
| `keymaps` | – | the key binding sets here and offered (plan B147), in the shape of `modules` (which has the modules only); each row opens it in the key binding studio, "New Key Bindings …" in the head |
| `sources` | `values?` | the recipe sources (plan B147; before it a section of `settings`): `{title, sources: {title, rows, add, addAction, footer}}` |
| `keymapStudio` | `id?, values?` | a key binding set of your own (plan B147, B148): `{title, id?, intro, about (name, title, description, platform, base), modules: [{reference, title, on, action}] (the platform's modules with keys – those the set covers on; `values.modules`), search, hints, cards: [{reference, title, count, changed, conflicts, open, groups: [{title, start, way, open, rows: [{action, title, caps, after?, backToStart, changed, conflict?, does?, own, edit?, reset?}]}]}], changed, editor?, actions}`. Rows only show; `edit` opens the **key editor** (`values.edit = "<module>:<action>"`): `{module, action, title, context, way, keys (the draft, `values.draft`, as written), caps, remove (per key), text (`values.draftText`, "Ctrl+g / Left" – for a UI that cannot record or put keys together), modifiers and keyGroups ([{value, label}] – a key is put together as `Super+Ctrl+Alt+Shift+<key>`, labels as the host's keyboard), sequences, after? (`values.draftAfter`; stay first, then the start mode), conflicts, ownCaps, does?, default, cancel, apply}` – apply, default and cancel set the values and clear `edit`, `draft`, `draftText`, `draftAfter`. Values `key:<module>:<action>` (a list or "h / Left"), `after:<module>:<action>`; Save (`keymaps.save`) gets only what differs from the modules' own keys, for the modules the set covers |
| `lookStudio` | `id?, values?` | a look of your own (plan B150): `{title, id?, intro, about (name, title, description, appearance, tags, base, plain), sections: [{id (colors, terminal, desktop, editors, macos), title, help, fields}], preview?: {background, surface, selection, text, subtext, muted, accent, urgent, normal, bright, border, inactiveBorder, clock}, hints (contrast below 4.5 for text, 3 for secondary text and the accent), actions}`; colours are fields of kind `color`, values `color.<name>`, `normal.<i>`, `bright.<i>`, `border.<0-1>`, `inactive_border`, `clock`, `prompt.<ok\|error\|directory>`, `neovim`/`emacs` ("<theme>:<variant>", "" = from the colours), `macos.<accent\|icons\|folders\|wallpaper>`; what the studio does not show of the look it starts from is kept; Save is `looks.save` |
| `keys` | `recipe` \| `image` \| `vm` \| `draft` \| `module` (+ `platform`) | a recipe's keys (`module`: one module's own keys, plan B148) – of an image or a VM through its recipe – by module and by the mode of its program (plan B147): `{title, subtitle, intro, notes, modules: [{reference, title, groups: [{mode?, title, start, way: [{caps, mode}], rows: [{action, keys, caps, title, after?, backToStart, switches, does?, from?, own}]}]}], keymaps, search}`; `caps` are a key's chords as key caps, named as the host's keyboard: Ctrl, Opt, Shift, Cmd on a Mac (a guest's Super is ⌘), Ctrl, Alt, Shift, Super elsewhere – a UI draws each cap as a box, never with "+" (plan B148). Rows of recipes, images and VMs whose recipe has keys open it with `ui.show` (action `keys`, icon `keyboard`); the macOS app shows it in a window of its own |
| `macBase` | `values?` | Create macOS Base |
| `settings` | `values?` | recipe sources (with the new source's form), general switches, guest values, data folder |
| `activity` | – | what happened in this server, newest first |
| `import` | `path, expect?, external?` | a step, not a screen (§10.4) |

### 10.2 Texts

Everything a user reads is a **text**: `{key, text, args}`.

```json
{"key": "Upgrade “%@” to %@?", "text": "Upgrade “research” to omaflake.nixos.dev@mint-river-cloud?",
 "args": ["research", "omaflake.nixos.dev@mint-river-cloud"]}
{"text": "/Volumes/Disk/research.omaflake-vm"}
```

- `key` is the **English source string of the macOS app** (`String(localized:)`, `LocalizedStringKey`) with `%@` for
  a text, a time or a size and `%lld` for a whole number – so the app's `de.lproj/Localizable.strings` translates
  them as they are (`"Reset “%@”?" = "„%@“ zurücksetzen?"`). The Rust interfaces (`omaf ui`, the Linux app) use the same table, generated into the crate
  `omaflake-i18n` by `scripts/translations.py` (`--check` in CI; a test fails when it is stale). A key a UI has no
  translation for is its own English format (fill in the args); a translation whose placeholders do not fit the args
  gives way to the English key, then to `text`.
- `text` is the English result. A UI without translations shows `text`.
- No `key`: data shown as it is – a name, a path, a version, an English message of the core (§3).
- `args`, in order: a number (`%lld`), a string (data, not translated), `{"date": "<ISO 8601>"}` and `{"bytes": n}`
  (formatted by the UI in its language – `text` has `2026-10-21 10:00 UTC`, `12.3 GB`), a text of its own (`{key,
  text, args}` – translated first, then filled in: "Open the Doctor first: %@" with the blockers' titles,
  `"%@ · %@ · %@"` for parts joined by " · "), or `{"param": "target"}` – the value the UI asked for that param
  (a confirmation naming the folder just chosen).
- B117's OPEN about core texts is closed: every page, action, question and activity line has a key, and so has every
  error made with `vm_err!` (§3, plan B125) – an activity line or a build page that shows an error carries it as a text
  arg. Every key has German (`de.lproj`); a test (`translated` in `omaflake-service`) fails for a view key – from the golden files of
  both hosts and the pages built for a Mac and a Linux host – or an error key without it. Still English only: the
  details of the Doctor's checks (paths, versions), the `job.log` lines, values inside a message (an OS's or a tool's
  output) and the CLI `omaf` (docs/cli.md).

### 10.3 Building blocks

**Action** – something the user can do:

```json
{"id": "remove", "label": {"key": "Remove …", "text": "Remove …"}, "icon": "trash",
 "method": "vms.remove", "params": {"name": "research"},
 "enabled": false, "reason": {"key": "Shut the VM down first", "text": "Shut the VM down first"},
 "destructive": true,
 "confirm": {"title": {"key": "Remove “%@”?", …}, "text": {…}, "button": {"key": "Remove", …}, "destructive": true}}
```

| Field | |
|---|---|
| `id` | stable within its list (`start`, `startHeadless`, `stop`, `terminal`, `export`, …) |
| `label`, `icon` | what the button says / shows; icon-only UIs use `label` (or `help`) as the tooltip |
| `shortLabel` | what a narrow header or toolbar writes ("Doctor" for "Doctor – requirements and preflight", "Data Folder"); absent: `label` |
| `primary` | the default action of its row or page – what Enter, a double click or a click on a build row does, drawn as the prominent button; at most one per row (`actions`) or page. A row without one has no default (Enter opens its details) |
| `method`, `params` | what to send: a core method (§7) or a `ui.*` verb (§10.4) |
| `enabled`, `reason` | greyed out, and why (the first reason that applies) |
| `help` | tooltip while enabled |
| `destructive` | drawn red |
| `on` | a switch: its state now – the action sets the other one (`params` hold the new value) |
| `busy` | its work runs: a spinner instead of / next to the button |
| `badge` | a count on it (the Doctor's issues) |
| `ask` | values to ask first, each put into `params` at its `param` (a dotted path, e.g. `params.path`) – see Ask |
| `confirm` | the question to ask before sending – every UI asks the same |
| `then` | what to do with the answer: `reveal` (show `result.path` in the file manager), `terminal` (run `result.shellLine` – `result.argv` – in a terminal; a TUI suspends itself), `back` (leave the page) |

Order: ask the `ask` values, then `confirm` (its title may name an asked value), then send. A UI shows a refusal where
it likes (a toast, a status line) – the activity list has it already (§10.6).

**Confirm** – `{title, text, button, destructive, input?}`; `button` answers (Cancel is the UI's own);
`input: {param, default}` is a text edited in the question (the name to import a VM under), put into `params` at
`param`.

**Ask** – `{param, kind, label, prompt?, button?, default?, accept?, multiple?, repeat?, check?}`; `kind`: `text`,
`password` (a secret: never shown, never sent to `views.get`), `folder`, `file`, `path` (a file or a folder – an app
bundle counts as one; plan B198), `package` (an omaflake package;
`accept`: `vm`, `image`, `recipe` – a recipe may also be a plain folder; `ipsw` for a file). `prompt`/`button`: the
open panel's message and button. `multiple`: several may be chosen – the action is done once per value. `repeat`: a
password asked twice, sent only when both agree. `check: {method, params, param}`: before the panel closes, call
`method` with `params` and the chosen value at `param` (`packages.inspect`); `valid: false` refuses it with its
`reason` (a text, §10.2). A TUI asks folders and files as a path with completion.

**Lamp** – `{state: on|off|attention|working, help}`: green on/active/built, grey off, orange needs attention, cyan
pulsing something happens (plan B99). **Badge** – `{id, icon, help, tone, label?}` (`label`: a short text drawn instead
of or with the icon: "x86_64", "outdated"). **Tone** – `normal`, `accent` (cyan), `success`, `warning`, `danger`, `special` (purple: unchained, plan B184 – a client that does not know it shows it as `normal`)
(design tokens). **InfoLine** – `{label, value, note?, tone?, full?}`: "Label  value", `note` after the value in
`tone`, `full` the whole value where the UI shortens it. **Hint** – `{icon, text, tone, action?, help?, keys?}`: an empty list, a
filter that leaves nothing (with "Reset Filter"), an unreadable file, a source that failed; `keys` the keys it speaks of
as caps after its text; `help: true` – it only explains.

**Help** (plan B148) – a page's `intro` and `footer`, a field's `help` and a hint with `help: true` only explain: a UI
draws them only while the help switch (`home.help`) is on, each in a box of its own outside a list's box. Warnings,
errors and what is missing are never help.

**Browse** (plan B148, a list head's `browse` on the catalog tabs `recipeCatalog`, `modules`, `keymaps`, `looks`) –
`{search, placeholder, field, tags: [{id, label, count, on, action}], pages: {index, count, text, previous?, next?},
reset?}`: the search is `params.filter.search` (a UI sets it while typing and goes back to the first page; `field` is
the same as a field whose `set` is `ui.filter`), the chips `params.filter.tags` (rows with all of them; tags and, for
modules, capabilities; for looks light or dark), ten rows a page across those here and those offered
(`params.filter.page`, from 0; a page that is gone is the last one); every action is `ui.filter` with the whole new
filter. The recipe catalog's tag left the filter menu for the chips.

**List head** (flattened into `vms`, `images`, `recipes`, `activity`) – `title`, `count`, `of` (all rows, when the
filter leaves some out: "1/2"), `filter`, `actions` (the list's tools: import, refresh, clear), `empty` (a hint instead
of rows).

**Filter** – `{active, groups: [{id, label, kind: choice|toggle, value, options: [{value, label, icon?}]}]}`. The
group ids are the keys of `params.filter`: `status` (true/false/null – running, in use, with image), `kind`
(`nixos`/`macos`), `tag` (recipes), `recipe` (images), `otherSystems` (recipes for other architectures, plan B114).
The core applies them; a UI keeps the chosen values per tab and asks with them.

**Field** – `{id, kind, label, value, help?, placeholder?, choices?, min?, max?, step?, enabled, reason?, error?,
param?, valueParam?, set?, ask?}`; `kind`: `toggle`, `text`, `secret` (plan B206: typed hidden; `value` is always "" and the `placeholder` says
whether one is kept – the typed text goes back only in the action's params), `number`, `choice`, `path` (chosen with `ask`), `info`, `color` ("#rrggbb", the system's colour picker where there is one, plan B150)
(shown, not edited; `value` is a text). On a form page (`newVm`, `macBase`, the new source in `settings`) the UI keeps
what the user set under **`params.values.<valueParam>`** of that page and asks the page again with it (validation:
`error`, `enabled`); the page's action already holds the values it was built with, and `param` says where a field's
value lands in that action's `params` (a UI that sends before the page came back may put it there itself). A field
without `valueParam` is not kept (an `info` field, a Settings field). In Settings `set: {method, params, param}` stores
a change at once: send `method` with `params` and the new value at `param` (`null` = back to the default).

**Icons** are names a UI maps to its symbols (SF Symbols, Nerd Font glyphs or plain characters in a TUI): `vm`,
`image`, `recipe`, `activity`, `nixos`, `macos`, `start-window`, `start-headless`, `stop`, `terminal`, `folder`,
`export`, `import`, `external`, `hide`, `upgrade`, `reset`, `trash`, `build`, `new-vm`, `create`, `cancel`, `install`,
`refresh`, `download`, `pause`, `apply`, `clean`, `guide`, `log`, `doctor`, `diagnose`, `settings`, `key`, `quit`, `up`, `add`,
`clipboard`, `sound`, `microphone`, `camera`, `midi`, `ephemeral`, `network-isolated`, `network-none`, `network`, `upgradable`,
`outdated`, `lab`, `arch`, `official`, `verified`, `lock`, `lock-warning`, `unchained`, `github`, `url`, `warning`, `ok`, `filter`,
`finished`, `failed`, `cancelled`. An unknown name is drawn as nothing (or its `label`).

### 10.4 What a UI does itself (`ui.*`)

| Method | Params | |
|---|---|---|
| `ui.show` | `page, params` | open a page one level deeper (`build {recipe}`, `newVm {image}`, `doctor`, `macBase`, `settings`) – or `guide {file, title, url, path?}`: a guide of the docs, not a core page; `url` its page on omaflake.dev (`https://omaflake.dev/<permalink>/`), `path` the file omaflake.app bundles (macOS, only when the core runs from the app); a UI shows `path` itself or opens `url` |
| `ui.back` | – | leave the page |
| `ui.step` | `page, params` | get that page (only `import`) and run its `action` at once – asking its `confirm` first – or show its `reason`; with an `ask` of `multiple`, once per chosen value |
| `ui.filter` | `page, filter` | set the list's filter (`null`: reset) and ask for the page again |
| `ui.field` | `page, params, field, valueParam, value?, also?` | set `values.<valueParam>` of the form page `page` with `params` (field `field`; `ask` asks the value; `value: null` = back to the page's default) and ask that page again; `also: [{valueParam, value}]` sets more values of the page at once (plan B147) |
| `ui.reveal` | `path` | show in the file manager (a TUI prints the path) |
| `ui.open` | `path` or `url` | open with the system's default app (a log file, the data folder, a release page) |
| `ui.terminal` | `line` | run a command line in a terminal (the Doctor's install commands) |
| `ui.quit` | – | quit the interface (VMs keep running; `confirm` lists the running ones) |

### 10.5 The pages

Rows carry their details (what an expanded row shows) and the API object they come from (`vm`, `image`, `recipe`,
`job`, `version`, `source`, `prerequisite`) for anything else a UI wants to show. The examples are cut short; the whole
models are in `testdata/api/views/*.json`.

Every page has a `title`: the window's for `home` ("omaflake", data), the list's for the tabs, the header of every page
one level deeper (`doctor`, `settings`, `newVm`, `build`, `macBase`), the name for `vm` and `image`, the dialog's for
`import`. A UI draws it as it is and keeps no table of page titles.

**Host wording.** Texts that name the Mac, Finder, the Keychain or the menu window come in the variant for the host
the core runs on (`initialize`'s `host`): on macOS the app's English source strings as before, elsewhere host-neutral
keys – "Show Data Folder in Finder" / "Show Data Folder", "Show in Finder" / "Show in File Manager", "Share a Mac
folder with the VM" / "Share a folder with the VM", "Like this Mac – %@" / "Like this computer – %@", "Not for this
Mac – …" / "Not for this computer – …", "… in the Keychain" / "… in the keyring", the Doctor's intro, the notification
help, the data folder's note, the sources' footer. Both are keys; translations have both.

**home** – `title`, `actions` (doctor with `badge`, credentials (icon `key`, plan B137), locales (icon `globe`, plan B141), profiles (icon `gauge`, plan B142), settings, dataFolder, quit – with `shortLabel`s for a narrow header), `tabs: [{id, label, icon, badge?}]` (vms, images, recipes, modules – icon `module`, plan B142 –, looks – icon `look`, a warning dot without any look, plan B141 – and activity) with
`badge: {kind: count|working|failed|dot, count?, tone, help}` (running VMs; a build runs or failed; a recipe changed
since its image), `firstTab` (`recipes` while there is no VM – a UI opening for the first time starts there), `help`
(the help switch: `settings.set {help}` with `on` its state now, plan B148).

**vms** – list head (filter `status`: Running/Stopped, `kind`; tools: import, run from there), `rows`, `unreadable`.
A row (sorted by name):

```json
{"name": "research", "lamp": {"state": "on", "help": {"key": "Running", …}},
 "kind": {"id": "kind", "icon": "nixos", "help": {"key": "NixOS guest", …}, "tone": "normal"},
 "badges": [{"id": "external", "icon": "external", …}, {"id": "clipboard", …}, {"id": "sound", …}, {"id": "upgradable", "tone": "warning", …}],
 "subtitle": {"text": "dev (velvet) · 4 CPU · 8 GB · SSH 2201"},
 "actions": [{"id": "showShare", "method": "vms.share", "then": "reveal", …},
             {"id": "terminal", "method": "vms.ssh", "then": "terminal", …},
             {"id": "stop", "method": "vms.stop", "destructive": true, …}],
 "detail": {"switches": [{"id": "clipboard", "method": "vms.set", "on": true, …}, …],
            "switchesNote": {"key": "Changes take effect at the next start.", …},
            "fields": [{"id": "cpus", "kind": "number", "value": 4, "min": 1, "max": 10, "enabled": false, "reason": {"key": "Stop the VM to change it", …}, "set": {"method": "vms.set", "params": {"name": "research"}, "param": "cpus"}, …},
                       {"id": "memoryGb", "kind": "number", "value": 8, "min": 2, "max": 30, "set": {…, "param": "memoryGb"}, …}],
            "info": [{"label": {"key": "Image", …}, "value": {"text": "omaflake.nixos.dev@cedar-mango-lift"}, "note": {"key": "newer image available", …}, "tone": "warning", …}, …],
            "actions": [{"id": "export", …}, {"id": "forget", …}, {"id": "upgrade", …}, {"id": "reset", …}, {"id": "remove", …}]},
 "vm": {…}}
```

Row actions: busy – none (the lamp works); running – `showShare` (when it shares), `terminal`, `stop`; a start blocker
– the Doctor's warning (`ui.show doctor`, help "Open the Doctor first: …"); else `startHeadless` (`display: none`) and
`startWindow` (`display: auto`), disabled with the macOS limit's reason. Details: switches clipboard, sound,
microphone (turning it on turns sound on), camera (not for macOS guests), MIDI (every guest kind, plan B161); info Image, omaflake ID (as short as
`idLengths.vm`), Recipe, Resources, Network, SSH (the command line, or "address while running"), Share folder,
Ephemeral, Created, Runs from, Agent, Guest (load, memory, disk, addresses, users); actions export (asks a folder),
forget (runs from elsewhere), upgrade (to `latestImage`, with its question), reset, remove – all greyed out while it
runs ("Shut the VM down first") or is busy. A VM whose modules have always fields has Settings … (`ui.show vmSettings`);
while a required module value is missing the row has the badge `setup` (warning) and the info line Module says so
(plan B206).

**images** – list head (filter `status`: In use/Not in use, `kind`, `recipe`; tool: import), `jobs` (builds that wait,
run, failed or were cancelled: `{id, name, kind, state, title, count?, fraction?, actions: [cancel | dismiss], open,
job}` – `open` is the row's `primary`: a click opens the build page), `bases?` (on a Mac only, plan B138: `{title,
rows: [{name, lamp, subtitle ("macOS 26A434 · Work (alex) · date · size"), badges (newest, no-credential), actions:
[assign (only without a credential: `baseCredential`), reveal, remove]}], empty? (with create as its action), job?
(the base being created – IPSW download or install – as a `jobs` row whose `open` is the macOS base page), create
(the macOS base page; drawn only without `empty`, disabled while `job`), footer}`), `rows` (macOS before NixOS, by recipe name,
newest first: lamp green when a VM uses it, badge `outdated`, subtitle "recipe dev · <date> · 1 VM", actions reveal and
newVm (primary) – or the Doctor's warning (primary) –, details: info omaflake ID,
Recipe, Built, Recipe state, Status, Look (with a note when the settings ask for another look), Used by, Size, Source,
Disk image/System; actions export, remove – disabled while
VMs use it), `unreadable`. **image** – `{title, row}` with the size.

**looks** (plan B141) – list head (tool: refresh – `looks.list {fetch: true}`; `empty` without any look: "Install
Recommended"), `catalogsLoaded`, `loading`, `loadingText?`, `rows` (the looks here: `{id, name, lamp (on while images
are built with it), subtitle ("omaflake/catppuccin · dark · 2 images"), badges (default, official, update, folder),
swatches ("#RRGGBB" for a strip: background, surface, text, accent, urgent and six terminal colours; empty for a plain
look; absent on the modules page), actions (Make Default unless it is the default), detail: {info (About, Source, Used by), actions: [default,
update?, remove (disabled while images use it or for a local folder's)]}}`), `offeredTitle?`, `offered` (the same rows
with Install), `unreadable`, `footer`. The UI runs `refresh` once when the tab opens and the catalogs were not looked
into.

**recipes** – list head (filter `status`: With image/Without image, `kind`, `tag`, `otherSystems`; tools: refresh –
`recipes.available`, busy while it runs –, import and "New Recipe …" – `ui.show recipeStudio`), `catalogsLoaded` (else the UI runs `refresh` when the tab
opens, as the app did; the views never fetch), `loading` with `loadingText` ("Looking into the recipe sources …", next to
a spinner), `updates?` (`{title, all?, rows: [{id, name, kind, source,
action}], note}`; "Add Version"/"Add All" when older versions are kept), `suggestion?` (no recipe yet: "Start with the
official recipes?" with `recipes.installSuggested`), `rows` (one per line, named by its newest version; built ones
first, then by kind and name: lamp – working while it builds, off not built, attention changed since its image, on –,
`secondary` (author, distinction), badges lab and arch, `tags`, actions reveal and build – `ui.show build`; disabled
for another architecture, and disabled with `badge` (the Doctor's sign, reason "Open the Doctor first: …") while the
Doctor reports what building its kind needs (plan B145) –, details: description, info, `versions` (`{id, words,
state, actions: [export, remove], version}`; remove disabled for a folder's version or one images are built from) and
actions update, edit (one of yours) or copy ("Copy to My Recipes …", `ui.show recipeStudio {id}`), removeAll; since
plan B142 also the info lines modules, look, key bindings, needs at least, `notes` (hints: what is missing with
"Install Missing Parts" – `recipes.installParts` –, its look when not installed, warnings, unfree software) and `keys`
(info lines: an action's title, its key, its module and mode); the lamp is attention while parts are missing; build is
the row's primary), `offeredTitle` ("More recipes in your sources", while there are
offers) and `offered` (not installed: lamp off or working, badges official/lab/arch, install (primary), details with
the "not reviewed" warning for recipes not from omaflake/catalog), `unreadable`, `errors` (sources that failed),
`labHidden` with `labHint` (a hint with the way to Settings).

**newVm** – `{image, recipe, kind, subtitle, description?, lab, blockers?, sections: [{title?, fields}], warnings,
valid, actions: [cancel, create]}`. Params `{image, values?: {name, profile, cpus, memoryGB, diskGB, network, share,
sharePath, ephemeral, audio, microphone, clipboard, camera, midi, displays, start}}` (`displays`: NixOS, a number field
after the disk); with a profile (plan B142: the chosen one, else
the default; `""` = custom values) CPU cores and RAM are the profile's and those fields disabled; a field `profile`
(the profiles and "Custom values") comes first in the resources while there are profiles, and less than the recipe
needs adds a warning. Missing values are the recipe's (sound and clipboard on,
microphone and camera off where it says nothing), the name the next free one. Fields: name (errors: "A name is
needed", the name rule, "“%@” is here already"), ephemeral, CPU cores (1–10), RAM (1–48 GB), disk (10–500 GB step 10;
`info` "as the image" for macOS), sound, microphone (needs sound), clipboard, camera (NixOS), MIDI (every guest kind, plan B161), network (no `isolated`
for macOS), share, share folder (`path`, placeholder the default `share/<name>`), start afterwards. `warnings`: the
macOS limit ("… – the VM is created but not started."). `create` is `vms.create` with `{name, image, settings,
sharePath?, start}` and `then: back` (primary), disabled while a value is wrong. Every editable field has `valueParam`
= the key above (`cpus` → `params.values.cpus`, its `param` `settings.cpus`).

```json
{"id": "cpus", "kind": "number", "label": {"key": "CPU cores: %lld", "text": "CPU cores: 4", "args": [4]},
 "value": 4, "min": 1, "max": 10, "step": 1, "enabled": true, "param": "settings.cpus", "valueParam": "cpus"}
```

**build** – `{recipe, name, kind, badges, description?, state: idle|queued|checking|running|finished|failed|cancelled,
actions, fields?, blockers?, macBase?, notes?, status?, progress?, outcome?, newest?, log?, job?}`. `notes` (plan
B142): the recipe's (as its row's), and a locale the recipe is not made for (a warning); the look is preset with the
recipe's suggestion when it is installed. `build` is disabled while parts are missing ("Install what the recipe is made
of first"). `fields` (while no build
runs, plan B137): `credential` (the credentials), `look` (the looks) and `locale` ("This computer's values" as `""` without
any locale, else the locales), preset with the defaults; their values (`values.credential`, `values.look`,
`values.locale`) go into the build action's params. A macOS
recipe's `credential` is the newest base's, disabled (plan B139). Actions: `build` ("Build", or "Add to Queue" while
another build of the guest kind runs; never asks a password; disabled for another architecture, Doctor blockers, no
credential, a missing macOS base or one without a credential – then `macBase` names it with "Assign Credential …") – or `cancel` ("Cancel"/"Remove from Queue") while it waits or
runs. `progress: {step, title, count?, fraction, started, lastOutput, quietWarning, quietHelp}` – the UI counts the
running time and the quiet time itself (orange after `quietWarning` s). `outcome: {state, icon, tone, title, detail?,
action?}` ("Image ready" with "New VM …", "Build failed" with the error, "Build cancelled"). `log: {job, from, lines,
note?, file?, full?}` – the job's id and where its log is: `jobs.log {id: job, from}` reads what is kept (the newest
5000 lines, `from` the first of them), then `job.log` brings new lines; `lines` the count so far, `full` opens the
whole file. The build is the page's primary action (Cancel is not).

**Resources of a VM (plan B164):** `vms.set {name, cpus?, memoryGb?}` (with the existing switches) – cores and memory
from the next start, while the VM is stopped (`vm-running` otherwise), checked against what the host has; the VM's
details show them as fields (`detail.fields`: `cpus`, `memoryGb` – number fields whose `set` is `vms.set {name}` with
the value at `param`; enabled while stopped and not busy; `min`/`max` the limits above). A macOS VM's folder
(`config.json`: cpus, memoryMB) is written along – its runner reads it at start; QEMU takes the instance's values at
start. The disk: `diskGb`, a field also while the VM runs, `min` the disk it has now (plan B205).
CLI `omaf set <name> --cpus N --memory GB`. **Stop (plan B165 round-up):** `vms.stop` – a clean shutdown (macOS: SSH,
NixOS: ACPI/agent); when it cannot be asked (SSH refused) or the guest is still running after the timeout (60 s), the
VM is forced off, and the activity list says which ("forced off – the clean shutdown did not take"). macOS: when SSH
cannot ask (no address, refused, sudo without its password) the runner's own stop request (the power button) gets up
to 15 s first; then `omaf-runner kill`, last SIGKILL, and runner.log gets a line "omaflake: forced off … – why".
NixOS: ACPI powerdown over QMP, `quit` after the timeout, SIGKILL without QMP. **Build window:**
`images.build {…, window?}` – a macOS image's build VM in a window (to watch where it waits); the build page's field
`window` ("Show the build VM", a toggle, off by default, macOS recipes only; its value goes to the build action's
`window`), `omaf build --window`. A macOS build that waits 10 minutes for SSH in vain says where to look: with the
window, that it shows where it waits; without, to start the build again with "Show the build VM".

**diagnostics** – params `{name}`; a running VM's diagnosis (plan B162). `{title, subtitle, state: idle|running|
finished|failed, checked?, intro, checks: [{id, title, icon, status: pending|running|pass|fail|confirm|skipped, detail?,
hint?, actions}], actions, log?, file?}`. Checks in order: `agent`, `ssh` (macOS), `clipboard`, `share`, `network`,
`sound`, `microphone`, `camera`, `midi`, `disk` – a switch that is off makes its check `skipped` ("Clipboard is off for
this VM"). Item actions: sound/microphone with `confirm` – "Heard It" / "Not Heard" (`diagnostics.confirm {name, check,
ok}`); ssh `fail` on a macOS VM – "Add omaflake's Key …" (`ui.terminal` with an ssh line that appends omaflake's public
key to the guest's authorized_keys, with the user's own key). Page actions: `run` ("Run Again", primary when finished;
"Running …" busy while it runs), `copy` ("Copy Log", `diagnostics.copy {name}` – the core puts the log on this
computer's clipboard), `reveal` ("Show Log File", `ui.reveal file`). `log` as the build page's (`{job, from, lines,
…}`), `file` the log file (`<data>/logs/diagnostics-<vm>-<time>.log`). Subscribing runs a diagnosis once when the VM has
none since it started (as `doctor` runs its checks).
Methods: `diagnostics.run {name}` → Job `diagnostics` (`result: {checks: [{id, status, detail}], file}`; one per VM at a
time; `vm-stopped` when the VM is not running), `diagnostics.confirm {name, check, ok}` → page model,
`diagnostics.copy {name}` → `{copied: bool}`. The VMs tab's running rows get the action `diagnose` (icon `diagnose`,
"Diagnose …", `ui.show diagnostics {name}`). CLI: `omaf diagnose <name>` prints the checks and the log's path.

**doctor** – `{versions, update, intro, checking, checked?, actions: [check], sections: [{id: requirements|nixos|macos,
title, items}], issues}`. `versions`: one line "omaflake" – "App <clientVersion> · Core <version>" (the UI's version
from `initialize`, plan B138) – shown with `update` as one block. `update: {label, text, tone, busy,
actions}` from the last `updates.check` (Download …, Check Now). An item: `{item, status, title, detail?, hint?,
expandable, expanded, busy, task?, download?, actions, prerequisite}` – `detail` (paths and versions as found, or "%@
free, about %@ needed"), `hint` while not ok, `expanded` the sub-line's first state (open while there is a problem or
work runs; `busy` and `task` – the running job's newest line, `lastLine` – on every row a setup job works on, plan B160).
The page's `actions`: Set Up for NixOS … (`setup.nixos`, while something for NixOS guests is missing on a Mac; while it
runs "Setting up – step n of m"), Licenses (`ui.open` with the file of the licenses of what others made, where the app or
the Linux package brings it) and Check Again. Item actions as the app had them: Install … (Nix: `builder.installNix` with its question – Mount … (`builder.mountNix`) instead when Nix is installed
but its volume is not at /nix, plan B145; Remove … (`builder.uninstallNix`) after a half-done install; Nix in your
terminal: Add / Remove (`shell.add` / `shell.remove`); Linux builder: Set Up … (`builder.setup`) or Allow …
(`builder.trust`); SSH key: Create (`doctor.createSshKey`); QEMU: Install … / Update … (`qemu.install`); others:
`ui.terminal` with the install command), Clean Up and Apply Settings … (`builder.apply`; with nix-darwin's builder
`force` and "Replace and Apply" when this Mac's nix-darwin system is not omaflake's), Guide, Set Path … (asks a file
or folder, `doctor.setPath`), Download / Continue Download / Pause (the IPSW, with `download: {done, of, text}`),
Create … / Show … (`ui.show macBase`), the `omaf` command's Install … / Uninstall … (`doctor.installCli` /
`doctor.uninstallCli`, their questions name the link, its target and the administrator on macOS; Install disabled while
a file that is not omaflake's is in the way, the hint then says so – or how to add the link's folder to the PATH).
Linux builder tasks run one at a time: the others say which runs.

**macBase** – `{title, intro, base?, bases, ipsw: {label, text, download?, actions}, fields: [credential], installing,
actions: [newCredential?, create], log?}`; `bases` (plan B166): every base, `[{name, build, version, credential,
user, created, ownKey (bool: it knows omaflake's own SSH key, B160), hint?, actions: [recreate ("Create Again …",
`macos.installBase {credential, ipsw?, replace: name}` with a confirm), remove ("Remove …", `macos.removeBase
{name}`, destructive confirm; disabled while an image build uses it)]}]`, newest first; `hint` for a base without
omaflake's key ("Made before omaflake's own SSH key – its builds need your key in the ssh-agent. Create it again.").
Unchained copies (plan B184) are not listed here – they are made and removed in **images**' `bases`: a row of an
unchained base has the badge `unchained` (orange), a ready base with a credential and no copy yet the action
`unchain` ("Make Unchained Copy …", `macos.unchainBase {name}` with a confirm that names the two steps that are the
user's). A macOS image's row has the same action for the image itself (`images.unchain {name}`), while it is not
unchained and has no such copy. Unchained images and their VMs carry the same badge; **build** has the toggle `unchained` (param
`unchained`) once the chosen credential has an unchained base; a VM of an unchained image is never `upgradable`.
Row details: `build` the macOS build, `version` (absent when unknown – a base from a chosen IPSW file or from before
plan B166), `credential` the credential's **name** (its current one, else the recorded one; absent for a base without
one), `hint` a Hint object (also "Not installed completely …" and "No credential yet …"), `created` ISO 8601. Create
Again takes the base's credential (a base without one: the page's chosen credential) and the page's `values.ipsw`; it
is disabled while a base is created or the IPSW downloads, and while a job uses the base. The replaced base is deleted
only once the new one is ready; when it took a replaced base's place (same build and credential) the new base gets the
old name. `create`'s reason when disabled names the existing base ("<base> is this credential's base of macOS <build>
– Create Again replaces it"); the IPSW's build is known up front only for Apple's (from the Doctor's `ipsw` line).
A base per macOS build **and credential**: `create` is disabled only when the chosen credential already has a base of
the IPSW's build (its reason names it); the build page of a macOS recipe picks the newest base of its chosen
credential (`credential` is a field again, plan B139's lock lifted) and, when that credential has none, its `macBase`
note offers "Create Base for <credential> …" (`ui.show macBase {values: {credential}}`). params `{values?: {credential, ipsw}}` (defaults: the default credential,
Apple's IPSW). The IPSW is shown once, in `ipsw`: its actions "Choose IPSW …" and "Use Apple's" are `ui.field` on
`values.ipsw` of this page. `create` (primary) is `macos.installBase {credential, ipsw?}` – no password is asked: the
credential's (plan B139); without a credential it is disabled and `newCredential` opens the form. `log`: the latest base creation's job, as the build page's (`{job, from, lines, …}` – the job's real id).

**settings** – `{sources, general, guest, dataFolder}`. `sources: {title, rows, add, addAction, footer}` – rows `{id,
name, icon (folder|github|url), badges (official, private with or without token), subtitle, actions: [up, enabled
(a switch), remove], source}`; `add.fields`: input (with "Folder …"), private (only for a GitHub repository – the core
decides from `params.values.input`); `addAction` (primary) is `sources.add {input, private}` and asks the token for a
private one; the two fields keep their values under `values.input` and `values.private`. `newCatalog` (plan B216): a section `{title, fields, footer}` – catalogFolder (with "Folder …"), catalogAuthor, catalogName, kept under `values.<id>` – and `newCatalogAction`, `catalog.init {folder, author, name}`, disabled with its reason until there is a folder and a valid author name. `general.fields`: notifications, checkForUpdates, keepRecipeVersions, allowUnverifiedAuthors (plan B211: off – recipes without their author's signature carry the badge "unverified"), developerMode, volumesInFinder with volumesFolder (a path) and volumesName (text) while
it is on (macOS only, plan B200), keepRecipeVersions, developerMode
(toggles with `set`).
`guest` ("This Mac" / "This computer", plan B141) – `fields`: hostKeyboard (this computer's own keyboard; "As the Mac
says – …" / "As the system says – …" as `null`, then the keyboards). The defaults for new images are set in their own
pages: credentials, looks and locales; for new VMs: profiles. `dataFolder: {title, location, isDefault, moving,
actions: [default, move], note}` – both disabled while a VM runs. Launch at login and the UI's language are each UI's
own.

**credentials** (plan B137, B138) – `{title, intro, rows, add, footer}`: rows as the other lists `{id, name, lamp (on
while images use it), subtitle ("user · n images"), badges (default), usedBy (the images' names), actions:
[copyPassword], detail: {info (user, full name, e-mail, password, used by), actions: [edit (`ui.show credential {id}`), password
("Change Password …", asks it twice), default (`settings.set {defaultCredential}`), remove (destructive, confirm;
disabled while used)]}}`; `add` ("New Credential …", primary) opens `credential`; `footer` says where passwords are
kept.

**credential** (params `id?`) – `{title, id?, intro, fields: [name, user, fullName, email], locked?, actions: [cancel,
save | create]}`: each field's `help` says what it is for; while images use the credential `locked` says why and every
field but `name` is disabled with that `reason`. `create` (`credentials.add`) asks the password twice; both go back
(`then: back`).

**locales** (plan B141) – the shape of **credentials** (`{title, intro, rows, add, footer}`; UIs draw it with the same
view): rows `{id, name, lamp (on while images are built with it), subtitle ("de_DE · de + ru · Europe/Berlin · n
images"), badges (default), usedBy, actions: [default], detail: {info (language and region, time zone, keyboards, used
by), actions: [edit (`ui.show locale {id}`), default (`locales.setDefault`), remove (destructive, confirm; disabled while
used)]}}`; `add` ("New Locale …") opens `locale`; `intro` names this computer's keyboard.

**locale** (params `id?`, `values`) – the shape of **credential**: `fields: [name, locale, timeZone, keyboard,
keyboard2, keyboard3]` (choices; the second and third with "none" as `""`; a new one preset with this computer's
values), `locked?` while images are built with it (only `name` then), `actions: [cancel, save (`locales.update`) |
create (`locales.add`)]` – disabled with the field's error (no name, a name taken, a keyboard twice).

**profiles** (plan B142) – the shape of **credentials**: rows `{id, name, lamp (on: the default), subtitle ("2 CPU · 4
GB RAM"), badges (default), actions: [default], detail: {info (CPU cores, RAM), actions: [edit (`ui.show profile {id}`),
default (`profiles.setDefault`), remove (destructive, confirm)]}}`; `add` ("New Profile …") opens `profile`.

**profile** (params `id?`, `values`) – the shape of **credential**: `fields: [name, cpus (1–64), memoryGB (1–512)]`
(a new one 4 CPU, 8 GB), `actions: [cancel, save (`profiles.update`) | create (`profiles.add`)]`.

**networks** (plan B170, a tab of the Run group) – the shape of **credentials**: rows `{id, name, lamp (on: its switch
runs), subtitle ("10.231.1.0/24 · 2 VMs"), usedBy (the members), detail: {info (subnet, switch; for a Docker VM the
`DOCKER_HOST` line), items (plan B185: one per member `{id, name, icon (nixos, macos; vm when the VM is gone), lamp
(on: connected to the running switch, attention: running without it, off), subtitle (address and state, traffic),
badges, actions: [leave-<vm> "Take Out" (`networks.leave`)]}`), add (`{label "Add VM", icon, actions: [join-<vm>
(`networks.join`) per VM not in it], empty? (why there is none)}` – a button with a list, a choice runs at once),
actions: [remove (destructive, confirm)]}}`; `add` ("New Network …") opens `network`. `items` and `add` are
general parts of a credentials-shaped row's detail, left out when empty; the page `networkMember` stays for the API. Besides: `graph: {host (Text), networks: [{id, label, subnet, running}], vms: [{id, label, kind
(nixos, macos; unknown for a member whose VM is gone), running}], links: [{vm, to (a network's id, or "host"), kind
(network | nat), label (the address; for nat "NAT · internet" / "NAT · no internet"), active, bytes?}], flows:
[{network, from, to, bytes}]}` – UIs draw it as a picture (both apps: a line drawn from a VM to a network joins it, ×
on a connection takes the VM out) or a tree (`omaf ui`).

**network** (params `values`) – the shape of **credential**: `fields: [name]` (its error: empty, not a name, taken),
`actions: [cancel, create (`networks.create`)]`. **networkMember** (params `network`, `values`): `fields: [vm]` (the VMs
not in it, as choices), `actions: [cancel, join (`networks.join`)]`.

**modules** (plan B142) – the shape of **looks** (UIs draw it with the same view; rows without `swatches`): the modules
(NixOS, then macOS) and key binding sets here, then `offered`; subtitle "omaflake/hyprland · 1.0.0 · NixOS module · 1
recipe"; badges official, update, unfree; details: about, provides, needs, works with, keys, source, used by; actions
update (`modules.install`), remove (`modules.remove`, confirm naming the recipes made of it; disabled for a local
folder's). Offered rows install with `modules.install {id, source}`. List head: refresh – `modules.list {fetch: true}`;
installAll – `modules.installAll {items}` (the offered rows; confirm when one is not official). **looks** and
**recipes** have the same `installAll` (`looks.installAll`, `recipes.installAll`; the recipes as filtered).

**recipeStudio** (params `id?` – a recipe to edit when it is one of yours (My Recipes), else to copy –, `values`; plan
B147, before it the recipe editor of B142): `{title, id?, intro, about, catalog, recipe, dress, vm, titles, actions}`.
`about`: fields name, platform (nixos | macos), description. `catalog` (plan B148): `{title, count, search (a text
field, `values.search`), suggest, tags, rows, pages, empty?, reset?}` – the platform's modules here and offered that
match, those in the recipe too (`inside`), five a page (`values.page`, from 0; a page that is gone is the last one):
`pages: {index, count, text ("6–10 of 23"), previous?, next?}`; `suggest` while something is typed – up to six
`{reference, title, subtitle, inside, action?}`, the title's start first, the action adds it and clears the search;
`tags` every tag and capability as a chip `{id, label, count, on, action}` (several on: all of them; `values.tags`);
`reset` clears search and chips. `recipe`: `{title, rows, hints, empty?, keys?}` – its modules, what
is wrong (a module that needs a capability none provides, with the action that adds the one to add; exclusive
capabilities twice; keys that overlap or break the key rule; modules still to install), `keys` the keys page on the
draft (`keys {draft: {platform, modules, keymaps, name}}`). A row: `{reference, title, description, subtitle, badges,
tags, inside, details (InfoLines: about, provides, needs, works with, keys, tags, version, source), detailActions
(its keys window), action}` – the action is `ui.field` on `values.modules` with the whole new list (add or remove). `dress`: look;
`keymaps` (plan B153): `{title, help, rows: [{reference, title, subtitle, remove, up?, down?}], add, empty?}` – the
key binding sets as a list, a later one wins; every action is `ui.field` on `values.keymaps` with the whole new list; `vm`: cpus, memoryGB, diskGB, display, network, share, ephemeral. Actions: cancel, delete (one of
yours: `recipes.delete {base}`, confirm), save (`recipes.save`, `then: back`; disabled without a valid name or a
module). It is a tab of the workshop too (a new recipe).

**import** – `{title, path, name, kind, valid, reason?, action?, inspection}`: `action` is `packages.import` (a VM whose name
is taken: the question with `input: {param: "name", default: "<name>-2"}`; the same image: "Replace" with `replace`)
or, with `external`, `vms.useExternal` (on a network volume: "Run the VM over the network?").

### 10.6 Activity

`activity` – list head (tool: clear – `activity.clear`), `notifications` (the user wants system notifications,
Settings) and `entries` (newest first, at most 100):

```json
{"id": 2, "time": "2026-10-23T09:42:00Z", "level": "info", "text": {"key": "%@ is ready", "text": "research is ready", "args": ["research"]},
 "notification": {"title": {"key": "VM ready", …}, "body": {"key": "%@ is running and answers SSH.", …}}}
```

The core words what the app's `AppModel.message` said: an action done (`research deleted`, `research created (SSH port
2201)`, `Image … deleted`, `dev: 2 versions removed`, a source added with its note, …) or refused (`research: <error>`), a job that ended (image
ready, build failed or cancelled, downloads, the base, Linux builder tasks, installs, imports, exports, the data
folder), a VM that ended on its own or is ready, an update, and every `message`. `notification` is what a system
notification says, where the app posted one – the UI posts it when `notifications` is true and its window is not in
front. The list is the server's: with the service (§1) every connection sees the same activity, and it lives as long as
the service runs.

**Seen or not is the UI's** (the model has no unseen badge – every connection would need its own). An entry's `id` is
stable – it never changes and is never reused while the server runs, `activity.clear` included – and rises with each
new entry. A UI marks entries seen by remembering the highest `id` it has shown on its activity tab (or posted as a
notification); entries with a higher `id` are unseen (the tab's dot, the footer line, a TUI's status line). The ids
start again at 1 with a new server: when the newest `id` in the list is lower than the one remembered, the UI forgets
its mark.
