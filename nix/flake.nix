# SPDX-License-Identifier: AGPL-3.0-or-later
{
  description = "omaflake – builds VM images from recipes (recipes, modules and key bindings come from catalogs)";

  # Use this flake as a `path:` reference (omaflake does that automatically for this folder):
  #   nix build 'path:$PWD#images.aarch64-linux."omaflake.nixos.neovim-minimal"' --override-input omaflake-catalog path:<catalog>
  # A `path:` flake sees every file in this folder, including the git-ignored local/ folder with
  # your personal settings. A plain `.#…` (git) reference would silently ignore local/.

  inputs = {
    # The person-specific values (user, keys, locale, …): neutral defaults in guest/; omaflake replaces this input with
    # ~/.omaflake/guest when it builds (guest/README.md). Your local/settings.nix overrides single values on top.
    omaflake-guest = { url = "path:./guest"; flake = false; };
    # The recipes to build with their modules and key bindings, as a catalog lays them out (recipes/, modules/,
    # keymaps/; spec §11.3, plan B142): omaflake replaces this input with what its sources have – installed and local –
    # when it evaluates or builds. The default is empty, so the flake evaluates on its own (nix flake check).
    omaflake-catalog = { url = "path:./no-catalog"; flake = false; };
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # Only Mesa for the NixOS guests, held at 26.2.4 (plan B225): with Mesa 26.3.2 and 26.3.3 the desktop stays black in
    # the VM's window with 3D (virgl on omaflake's QEMU). Pinned by revision, so `nix flake update` leaves it; goes once a
    # Mesa in nixpkgs draws again.
    nixpkgs-mesa.url = "github:NixOS/nixpkgs/55bfb4d7437bd4e09ab7cba58a43bd68eb310044";
    home-manager = {
      url = "github:nix-community/home-manager";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    nix-darwin = {
      url = "github:nix-darwin/nix-darwin/master";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    # Homebrew itself, declaratively (macOS recipes that want `brew`, e.g. macos/research)
    nix-homebrew.url = "github:zhaofengli/nix-homebrew";
    # omaflake itself, for recipes that bring it (`pkgs.omaflake`: the Linux app and `omaf`, e.g. nixos/lab). In a
    # checkout omaflake replaces it with the checkout (`--override-input omaflake <checkout>`), so a lab gets the code
    # as it is on disk; fetched only when a recipe uses `pkgs.omaflake` (plan B123).
    omaflake = {
      url = "github:omaflake/omaflake";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { nixpkgs, nixpkgs-mesa, home-manager, nix-darwin, nix-homebrew, omaflake, omaflake-guest, omaflake-catalog, ... }:
    let
      inherit (nixpkgs) lib;

      # Developer extras: local/ (git-ignored, yours) – optional; the person-specific values come from omaflake-guest
      localDir = ./local;
      hasLocal = builtins.pathExists (localDir + "/settings.nix");
      optionalLocal = name: lib.optional (builtins.pathExists (localDir + "/${name}")) (localDir + "/${name}");

      # Every *.pub file in local/keys/ may log in as the guest user (public keys are not secrets)
      keysDir = localDir + "/keys";
      authorizedKeyFiles =
        if builtins.pathExists keysDir then
          map (f: keysDir + "/${f}")
            (builtins.filter (lib.hasSuffix ".pub") (builtins.attrNames (builtins.readDir keysDir)))
        else [ ];

      # omaflake's values (or the neutral defaults), then local/settings.nix on top
      guest = builtins.fromJSON (builtins.readFile "${omaflake-guest}/settings.json");
      ownSettings = guest // lib.optionalAttrs hasLocal (import (localDir + "/settings.nix"));
      settings = ownSettings // {
        # omaflake leaves "email" out of guest/settings.json when it has none (plan B124: a fresh data folder failed to
        # build with "attribute 'email' missing")
        email = ownSettings.email or null;
        # The look chosen for the build (modules/look.nix); null: none, every program its own colours
        look = ownSettings.look or null;
        # The macOS guest user is fixed by the base (omaflake passes it); default: same as `user`
        macUser = if (ownSettings.macUser or null) != null then ownSettings.macUser else ownSettings.user;
        authorizedKeys = guest.authorizedKeys or [ ];
        inherit authorizedKeyFiles;
      };

      # Recipes are data (recipe.toml, schema recipe/v2, plan B142): a platform, the modules in it, the key binding
      # sets, what a VM from it needs and how it runs. Modules are Nix (modules/<author>/<platform>/<name>/: module.toml
      # and default.nix), key binding sets data (keymaps/<author>/<name>/keymap.toml). Which version of a module or set
      # is used, omaflake decides when it stages a build (one tree per recipe, recipes.json); here a reference
      # "<author>/<name>" is the one in the recipe's tree.
      readToml = f: builtins.fromTOML (builtins.readFile f);
      kinds = [ "nixos" "macos" ];
      # What a recipe of each platform can be built for (plan B114, Platform.swift); recipe.toml lists its own
      kindSystems = { nixos = [ "aarch64-linux" "x86_64-linux" ]; macos = [ "aarch64-darwin" ]; };
      recipeSchema = "https://omaflake.dev/schema/recipe/v2.json";
      # module/v3 (plan B198) adds `[[files]]`, which omaflake reads before a build; module/v4 (plan B206) `[[fields]]` and
      # `[setup]`: a build field's value reaches the module as `omaflake.fields.<name>` (below), the others omaflake hands
      # to a running VM
      moduleSchemas = map (v: "https://omaflake.dev/schema/module/v${toString v}.json") [ 2 3 4 5 ];
      keymapSchema = "https://omaflake.dev/schema/keymap/v2.json";
      validName = what: s: lib.assertMsg (builtins.match "[a-z0-9][a-z0-9-]*" s != null)
        "${what} \"${s}\" – use lowercase letters, digits and -";
      dirsIn = dir: if builtins.pathExists dir
        then builtins.attrNames (lib.filterAttrs (_: t: t == "directory") (builtins.readDir dir)) else [ ];
      # A reference "author/name" or { id = "author/name"; version | min | max } → "author/name"
      refOf = r: if builtins.isString r then r else r.id;
      splitRef = r: let p = lib.splitString "/" r; in
        assert lib.assertMsg (builtins.length p == 2) "\"${r}\" is no reference – write <author>/<name>";
        { author = builtins.elemAt p 0; name = builtins.elemAt p 1; };
      # What catalogs call data is checked here once more (looks, key binding sets, keys): lib/validate.nix
      validate = import ./lib/validate.nix { inherit lib; };
      keyLib = import ./lib/keys.nix { inherit lib validate; };

      # One recipe: its tree (catalog-shaped), …/recipes/<author>/<kind>/<name>/, and the ID it is known by
      recipeEntry = id: tree: author: kind: name:
        let
          folder = tree + "/recipes/${author}/${kind}/${name}";
          d = readToml (folder + "/recipe.toml");
          where = "${author}/${kind}/${name}";
          systems = d.systems or [ ];
          refs = map refOf (d.modules or [ ]);
          # A module of the recipe: its folder in the tree and its module.toml
          moduleOf = ref:
            let r = splitRef ref; dir = tree + "/modules/${r.author}/${kind}/${r.name}"; in
            assert lib.assertMsg (builtins.pathExists (dir + "/module.toml"))
              "${where}: the module ${ref} (${kind}) is not here – install it, or add the source that has it";
            let m = readToml (dir + "/module.toml"); in
            assert lib.assertMsg (builtins.elem (m."$schema" or "") moduleSchemas)
              "${ref}: module.toml needs \"$schema\" = \"${lib.concatStringsSep "\" or \"" moduleSchemas}\"";
            { inherit ref dir; actions = m.actions or { }; modes = m.modes or { }; fields = m.fields or [ ]; };
          modules = map moduleOf refs;
          # Keys: each module's defaults, then the recipe's key binding sets in order (a later set wins). A set is data
          # from a source: all of it is checked (lib/validate.nix), and an entry – a key ("Ctrl+g"), several keys, or a
          # table with `key` and/or `after` (keymap/v2) – gives an action nothing but those two, so no set changes what
          # an action does
          sets = map (k:
            let r = splitRef (refOf k); f = tree + "/keymaps/${r.author}/${r.name}/keymap.toml"; in
            assert lib.assertMsg (builtins.pathExists f) "${where}: the key bindings ${refOf k} are not here";
            let m = readToml f; in
            assert lib.assertMsg ((m."$schema" or "") == keymapSchema) "${refOf k}: keymap.toml needs \"$schema\" = \"${keymapSchema}\"";
            let keys = validate.keymap (refOf k) (m.keys or { }); in
            { name = refOf k; keys = builtins.deepSeq keys keys; }) (d.keymaps or [ ]);
          bindings = lib.listToAttrs (map (m: lib.nameValuePair m.ref
            (validate.bindings { inherit where sets; inherit (m) ref actions modes; })) modules);
          keys = lib.mapAttrs (_: lib.mapAttrs (_: b: b.key)) bindings;
        in
        assert validName "recipe author" author && validName "recipe name" name;
        assert lib.assertMsg ((d.author or author) == author)
          "${where}: author = \"${d.author or ""}\" in recipe.toml, but the folder says ${author}";
        assert lib.assertMsg ((d."$schema" or "") == recipeSchema)
          "${where}: recipe.toml needs \"$schema\" = \"${recipeSchema}\" (it has ${d."$schema" or "none"})";
        assert lib.assertMsg ((d.platform or "") == kind) "${where}: platform = \"${d.platform or ""}\", but the folder says ${kind}";
        assert lib.assertMsg (builtins.isList systems && systems != [ ] && lib.all (s: builtins.elem s kindSystems.${kind}) systems)
          "${where}: systems in recipe.toml must list some of ${lib.concatStringsSep ", " kindSystems.${kind}}";
        {
          inherit id systems modules keys bindings;
          recipe = { inherit name author kind; modules = refs; };
          # What omaflake reads (`lib.recipeDefaults`): the VM's values flat, as before recipe v2
          defaults = { user = if kind == "macos" then settings.macUser else settings.user; }
            // builtins.removeAttrs d [ "author" "$schema" "requirements" "vm" "modules" "keymaps" "look" "locales" ]
            // (d.requirements or { }) // (d.vm or { })
            // { inherit author kind name systems; modules = refs; keymaps = map refOf (d.keymaps or [ ]); }
            // lib.optionalAttrs (d ? look) { look = refOf d.look; }
            // lib.optionalAttrs (d ? locales) { inherit (d) locales; };
        };
      # Staged by omaflake: recipes.json names each recipe – ID "<author>.<kind>.<name>@<content hash>" → its tree
      # ({ tree; recipe = "<author>/<kind>/<name>"; }), every recipe in a tree of its own with the modules and key
      # bindings it uses. Without it (a catalog checkout, e.g. for `nix flake check`): the input is the one tree, IDs
      # without a hash.
      stagedMap = omaflake-catalog + "/recipes.json";
      recipeEntries =
        if builtins.pathExists stagedMap then
          lib.mapAttrsToList (id: e:
            let p = lib.splitString "/" e.recipe; in
            assert lib.assertMsg (builtins.length p == 3 && builtins.elem (builtins.elemAt p 1) kinds) "recipes.json: ${id} → ${e.recipe}";
            recipeEntry id (omaflake-catalog + "/${e.tree}") (builtins.elemAt p 0) (builtins.elemAt p 1) (builtins.elemAt p 2))
            (lib.importJSON stagedMap)
        else
          let root = omaflake-catalog + "/recipes"; in
          lib.concatMap (author: lib.concatMap (kind: lib.concatMap (name:
            lib.optional (builtins.pathExists (root + "/${author}/${kind}/${name}/recipe.toml"))
              (recipeEntry "${author}.${kind}.${name}" omaflake-catalog author kind name))
            (dirsIn (root + "/${author}/${kind}"))) kinds) (dirsIn root);
      recipes = lib.listToAttrs (map (e: lib.nameValuePair e.id e) recipeEntries);
      recipeDefaults = lib.mapAttrs (_: e: e.defaults) recipes;
      recipesOfKind = kind: builtins.attrNames (lib.filterAttrs (_: d: d.kind == kind) recipeDefaults);
      # The recipes of a kind that can be built for `system`
      recipesFor = kind: system: builtins.filter (id: builtins.elem system recipeDefaults.${id}.systems) (recipesOfKind kind);
      macRecipes = recipesFor "macos" "aarch64-darwin";

      # A recipe's modules, each with its `omaflake` argument: its keys (the recipe's), its bindings (each action with
      # its key, modes, `after` and `does` after the recipe's key binding sets – to write a program's configuration),
      # its modes, every module's keys, whether the recipe has another module (`has "author/name"` – for what it
      # enhances), the key notations (lib/keys.nix)
      recipeModules = id:
        let e = recipes.${id}; in
        map (m:
          let
            f = import (m.dir + "/default.nix");
            # Its build fields (module/v4, plan B206): the value chosen for the image (guest/settings.json `fields`),
            # else the field's default, else null – data, never code; a file of the build is the module's own
            # requireFile, a secret is never a build field
            given = (ownSettings.fields or { }).${m.ref} or { };
            buildFields = builtins.filter (x: (x.when or "") == "build" && (x.type or "") != "file") m.fields;
            fields = lib.listToAttrs (map (x: lib.nameValuePair x.name (given.${x.name} or x.default or null)) buildFields);
            arg = {
              id = m.ref;
              keys = e.keys.${m.ref};
              bindings = e.bindings.${m.ref};
              inherit (m) modes;
              allKeys = e.keys;
              has = ref: builtins.elem ref e.recipe.modules;
              inherit keyLib fields;
              inherit (e) recipe;
            };
          in
          {
            _file = m.dir + "/default.nix";
            imports = [ (lib.setFunctionArgs (args: f (args // { omaflake = arg; })) (builtins.removeAttrs (lib.functionArgs f) [ "omaflake" ])) ];
          }) e.modules;

      homeManager = [
        home-manager.nixosModules.home-manager
        {
          home-manager.useGlobalPkgs = true;
          home-manager.useUserPackages = true;
          home-manager.backupFileExtension = "bak";
          home-manager.extraSpecialArgs = { inherit settings; };
          home-manager.users.${settings.user}.imports = [ ./home ] ++ optionalLocal "home.nix";
        }
      ];

      # pkgs.omaflake for modules: the root flake's Linux package (app `omaflake`, CLI `omaf`; plan B123) – the input is
      # only fetched when a module uses it
      omaflakeOverlay = final: _: {
        omaflake = omaflake.packages.${final.stdenv.hostPlatform.system}.omaflake-gui;
      };

      # A recipe VM for one system = the platform (guest hardware – also the root flake's nixosModules.vm-guest –,
      # user, locale, the look, home-manager) + the recipe's modules + your local extras
      mkVm = system: id: nixpkgs.lib.nixosSystem {
        specialArgs = { inherit settings; inherit (recipes.${id}) recipe; };
        modules = [
          ./modules/vm-guest.nix
          ./modules/base.nix
          ./modules/look.nix
          ./modules/platform.nix
          ./modules/unfree.nix
          { nixpkgs.hostPlatform = system; nixpkgs.overlays = [ omaflakeOverlay ]; }
          { hardware.graphics.package = lib.mkOverride 900 nixpkgs-mesa.legacyPackages.${system}.mesa; } # plan B225 (before nixpkgs' mkDefault)
        ] ++ recipeModules id ++ optionalLocal "nixos.nix" ++ homeManager;
      };

      # Per system the VMs of the recipes that can be built for it
      vms = lib.genAttrs kindSystems.nixos (system: lib.genAttrs (recipesFor "nixos" system) (mkVm system));

      # UEFI qcow2 per recipe (nixpkgs variant "qemu-efi", labels nixos/ESP).
      # Size "auto" keeps the image small; the CLI applies disk_gb from recipe.toml to the overlay.
      imageOf = vm: vm.config.system.build.images.qemu-efi;

      # Evaluated only (`nix flake check`): looks, key binding sets and keys are checked before they reach a guest's
      # configuration (lib/validate-tests.nix), and every look and key binding set of the catalog this flake is
      # evaluated with – a catalog checkout has looks/ and keymaps/ – and every recipe's keys pass those checks
      dataChecks = system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          failed = import ./lib/validate-tests.nix { inherit lib pkgs; }
            ++ import ./lib/darwin-tests.nix { inherit lib nix-darwin nix-homebrew; };
          looks = import ./looks { inherit pkgs lib; };
          partsIn = dir: file: lib.concatMap (author: map (name: { ref = "${author}/${name}"; file = dir + "/${author}/${name}/${file}"; })
            (builtins.filter (name: builtins.pathExists (dir + "/${author}/${name}/${file}")) (dirsIn (dir + "/${author}")))) (dirsIn dir);
          catalogLooks = map (p:
            let l = looks.get (readToml p.file); in
            [ (looks.nameOf (readToml p.file)) l.wezterm l.zellij.kdl l.nvim.lua l.emacs.elisp l.macos ]
            ++ lib.optionals (l.desktop != null) [ l.desktop.border l.desktop.gtk.name l.desktop.prompt l.desktop.split ])
            (partsIn (omaflake-catalog + "/looks") "look.toml");
          catalogKeymaps = map (p: validate.keymap p.ref ((readToml p.file).keys or { })) (partsIn (omaflake-catalog + "/keymaps") "keymap.toml");
          recipeKeys = lib.mapAttrs (_: e: e.keys) recipes;
        in
        assert lib.assertMsg (failed == [ ]) "tests in lib/ failed: ${lib.concatStringsSep ", " failed}";
        builtins.deepSeq [ catalogLooks catalogKeymaps recipeKeys ] (pkgs.runCommand "omaflake-data-checks" { } "touch $out");
    in
    {
      checks = lib.genAttrs (lib.unique (lib.concatLists (builtins.attrValues kindSystems))) (system: { data = dataChecks system; });

      nixosConfigurations = lib.concatMapAttrs (system: lib.mapAttrs' (f: vm: lib.nameValuePair "vm-${system}-${f}" vm)) vms;

      # What omaflake expects: images.<system>.<recipe> and lib.recipeDefaults
      images = lib.mapAttrs (_: lib.mapAttrs (_: imageOf)) vms;
      lib = { inherit recipeDefaults; };

      # nix build path:$PWD#packages.<system>.<recipe>-image (same as images.<system>.<recipe>)
      packages = lib.mapAttrs (_: lib.mapAttrs' (f: vm: lib.nameValuePair "${f}-image" (imageOf vm))) vms;

      # omaflake's own Linux builder, run as the user by a LaunchAgent – no nix-darwin, nothing in /etc (plan B160):
      # `run-builder` of nixpkgs' darwin.linux-builder, first the default from the binary cache, then with omaflake's
      # settings (hosts/builder-vm.nix) – itself a Linux build, done by the first one
      linuxBuilders.aarch64-darwin =
        let builder = nixpkgs.legacyPackages.aarch64-darwin.darwin.linux-builder; in
        {
          bootstrap = builder.passthru.run-builder;
          omaflake = (builder.override { modules = [ ./hosts/builder-vm.nix ]; }).passthru.run-builder;
        };

      darwinConfigurations =
        # nix-darwin host with a Linux builder for the images (docs/linux-builder.md)
        {
          linux-builder = nix-darwin.lib.darwinSystem {
            modules = [ ./hosts/linux-builder.nix ] ++ optionalLocal "darwin.nix";
          };
          # First stage on a fresh Mac: nix-darwin with the default builder from the binary cache – a changed builder
          # is itself a Linux build and needs a running builder (docs/linux-builder.md, "Two-stage setup")
          linux-builder-bootstrap = nix-darwin.lib.darwinSystem {
            modules = [ ./hosts/linux-builder.nix ({ lib, ... }: { nix.linux-builder.config = lib.mkForce { }; }) ]
              ++ optionalLocal "darwin.nix";
          };
        }
        # macOS guests: the platform (darwin-guest, the look) + the recipe's modules, activated on a clone of the base
        # (spec §6.5, M9)
        // lib.genAttrs macRecipes (id: nix-darwin.lib.darwinSystem {
          specialArgs = { inherit settings nix-homebrew; inherit (recipes.${id}) recipe; };
          modules = [ ./modules/darwin-guest.nix ./modules/look.nix ./modules/darwin-platform.nix ./modules/darwin-homebrew.nix ./modules/unfree.nix ]
            ++ recipeModules id
            ++ optionalLocal "darwin-guest.nix";
        });
    };
}
