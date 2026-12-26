// SPDX-License-Identifier: AGPL-3.0-or-later
//! Settings (`settings`): the recipe sources (spec §11.3, plan B107), the general switches, the guest values
//! (spec §11.1) and the data folder – the app's `SettingsView` and `RecipeSourcesSection`. What only one UI has (launch
//! at login, the UI's language) stays in that UI.

use serde_json::{Value, json};

use super::Ctx;
use super::text::tf;
use omaflake_core::models::RecipeSourceKind;
use omaflake_core::text::{Arg, Text};
use omaflake_core::types::{SettingsAnswer, SourceDto};
use omaflake_core::views::HostOs;
use omaflake_core::views::common::*;
use omaflake_vm::recipe_sources::RecipeRef;

// The page's model (plan B192: in omaflake-core); this file builds it
use omaflake_core::views::settings::*;

/// The input names a GitHub repository ("owner/repo", a github.com URL) – only those can be private
pub fn looks_like_github(input: &str) -> bool {
    let t = input.trim();
    if t.contains("github.com/") {
        return true;
    }
    if t.starts_with('/') || t.starts_with('~') || t.contains("://") {
        return false;
    }
    t.split('/').filter(|s| !s.is_empty()).count() == 2
}

fn source_row(ctx: &Ctx, s: &SourceDto, first: bool) -> SourceRow {
    let mut badges = Vec::new();
    if s.official {
        badges.push(Badge::new("official", "official", Text::new("Official recipes"), Tone::Accent));
    }
    if s.private {
        badges.push(if s.has_token {
            let help =
                ctx.on_host("Private – token in the Keychain", "Private – token stored (keyring or tokens.json)");
            Badge::new("private", "lock", Text::new(help), Tone::Normal)
        } else {
            let help = ctx.on_host("Private – no token in the Keychain", "Private – no token stored");
            Badge::new("private", "lock-warning", Text::new(help), Tone::Warning)
        });
    }
    let (icon, subtitle) = match s.kind {
        RecipeSourceKind::Folder => ("folder", "used as it is – changes count at once"),
        RecipeSourceKind::Github => ("github", "GitHub"),
        RecipeSourceKind::Url => ("url", "HTTPS"),
    };
    SourceRow {
        id: s.id.clone(),
        name: s.display_name.clone(),
        icon: icon.into(),
        badges,
        subtitle: Text::new(subtitle),
        actions: vec![
            Action::call("up", Text::new("Earlier"), Some("up"), "sources.move", json!({"id": s.id, "up": true}))
                .help(Text::new("Earlier: wins when two sources have the same recipe"))
                .enabled_if(!first, None),
            Action::call(
                "enabled",
                Text::new("Enabled"),
                None,
                "sources.setEnabled",
                json!({"id": s.id, "enabled": !s.enabled}),
            )
            .switch(s.enabled),
            Action::call(
                "remove",
                Text::new("Remove this source"),
                Some("trash"),
                "sources.remove",
                json!({"id": s.id}),
            )
            .destructive()
            .confirm(
                Confirm::new(
                    tf!("Remove the source “%@”?", &s.display_name),
                    Text::new(ctx.on_host(
                        "Recipes installed from it stay until you remove them; its token goes from the Keychain.",
                        "Recipes installed from it stay until you remove them; its token goes from the keyring or tokens.json.",
                    )),
                )
                .button("Remove")
                .destructive(),
            ),
        ],
        source: s.clone(),
    }
}

pub(crate) fn sources_page(ctx: &Ctx, p: &SettingsParams) -> SourcesPage {
    let rows = ctx.sources.iter().enumerate().map(|(i, s)| source_row(ctx, s, i == 0)).collect();
    let github = looks_like_github(&p.values.input);
    let private = github && p.values.private;
    let mut add_fields = vec![{
        let mut f = Field::new(
            "input",
            FieldKind::Text,
            Text::new("GitHub repository, HTTPS URL or folder"),
            json!(p.values.input),
        )
        .param("input")
        .value_param("input");
        f.ask = Some(
            Ask::new("input", AskKind::Folder, Text::new("Folder …"))
                .prompt(Text::new("Folder with recipes (recipes/<author>/<kind>/<name>/)"))
                .button("Use"),
        );
        f
    }];
    if github {
        add_fields.push(
            Field::new("private", FieldKind::Toggle, Text::new("Private repository"), json!(p.values.private))
                .param("private")
                .value_param("private"),
        );
    }
    let mut add = Action::call(
        "add",
        Text::new("Check and Add"),
        Some("add"),
        "sources.add",
        json!({"input": p.values.input, "private": private}),
    )
    .enabled_if(!p.values.input.trim().is_empty(), None)
    .primary();
    if private {
        let mut token = Ask::new(
            "token",
            AskKind::Password,
            Text::new("Fine-grained token (Contents: Read-only on this repository)"),
        );
        token.prompt = Some(Text::new(ctx.on_host(
            "The token is checked against the repository and kept in your Keychain – never in a file.",
            "The token is checked against the repository and kept in your keyring – without one (a server, an SSH session) unencrypted in a file only you can read.",
        )));
        add = add.ask(token);
    }
    let (new_catalog, new_catalog_action) = new_catalog(p);
    SourcesPage {
        title: Text::new("Recipe Sources"),
        sources: SourcesSection {
            title: Text::new("Recipe Sources"),
            rows,
            add: SettingsSection { title: Text::new("Recipe Sources"), fields: add_fields, footer: None },
            add_action: add,
            footer: Text::new(ctx.on_host(
                "omaflake ships no recipes; it reads them from these sources. Recipes from other sources than omaflake/catalog are not reviewed by the omaflake team – their Nix code runs on this Mac when you build them.",
                "omaflake ships no recipes; it reads them from these sources. Recipes from other sources than omaflake/catalog are not reviewed by the omaflake team – their Nix code runs on this computer when you build them.",
            )),
            new_catalog: Some(new_catalog),
            new_catalog_action: Some(new_catalog_action),
        },
    }
}

/// A catalog of one's own (plan B216): an empty folder, the author's name and the catalog's – `catalog.init` copies
/// the official catalog's template into it and adds it as the first source
fn new_catalog(p: &SettingsParams) -> (SettingsSection, Action) {
    let v = &p.values;
    let mut folder = Field::new("catalogFolder", FieldKind::Text, Text::new("Folder"), json!(v.catalog_folder))
        .param("catalogFolder")
        .value_param("catalogFolder")
        .help(Text::new("A new or empty folder – later a repository of its own, on GitHub or elsewhere"));
    folder.ask = Some(
        Ask::new("catalogFolder", AskKind::Folder, Text::new("Folder …"))
            .prompt(Text::new("An empty folder for the new catalog"))
            .button("Use"),
    );
    let author = v.catalog_author.trim();
    let valid = RecipeRef::valid_name(author) && author != "omaflake" && author != "my";
    let fields = vec![
        folder,
        Field::new("catalogAuthor", FieldKind::Text, Text::new("Author"), json!(v.catalog_author))
            .param("catalogAuthor")
            .value_param("catalogAuthor")
            .help(Text::new("Your name in the catalog: lowercase letters, digits and - (recipes/<author>/…)")),
        Field::new("catalogName", FieldKind::Text, Text::new("Name"), json!(v.catalog_name))
            .param("catalogName")
            .value_param("catalogName")
            .help(Text::new("As omaflake shows the catalog – empty: the author")),
    ];
    let reason = if v.catalog_folder.trim().is_empty() {
        Some(Text::new("Choose a folder"))
    } else if !valid {
        Some(Text::new("Enter your author name: lowercase letters, digits and -"))
    } else {
        None
    };
    let action = Action::call(
        "newCatalog",
        Text::new("Create Catalog"),
        Some("add"),
        "catalog.init",
        json!({"folder": v.catalog_folder.trim(), "author": author, "name": v.catalog_name.trim()}),
    )
    .enabled_if(reason.is_none(), reason);
    let section = SettingsSection {
        title: Text::new("New Catalog"),
        fields,
        footer: Some(Text::new(
            "Your own recipes, to share: omaflake copies the official catalog's template – an example recipe, the check, the signing workflow – into the folder and adds it as your first source. Its README says how to publish and sign it (omaf catalog keygen).",
        )),
    };
    (section, action)
}

pub(crate) fn page(ctx: &Ctx, answer: &SettingsAnswer) -> SettingsPage {
    let s = &answer.settings;
    let flag = |id: &str, label: &str, help: &str, value: bool| {
        Field::new(id, FieldKind::Toggle, Text::new(label), json!(value)).help(Text::new(help)).settings(id, json!({}))
    };
    let general = SettingsSection {
        title: Text::new("General"),
        fields: vec![
            flag("notifications", "Notifications", ctx.on_host(
                "Only while omaflake is not in front: VM ready, image built or failed, VM ended. macOS asks once whether omaflake may send them.",
                "Only while omaflake is not in front: VM ready, image built or failed, VM ended.",
            ), s.notifications),
            flag("checkForUpdates", "Check for updates", "Once a day – the only network access omaflake makes on its own.", s.check_for_updates),
            flag("keepRecipeVersions", "Keep older recipe versions", "When a newer version of a recipe comes (an update, an import, a change in a local folder after a build). Off: only the newest stays – and every version an image is built from, as long as the image is there.", s.keep_recipe_versions),
            flag("allowUnverifiedAuthors", "Allow unverified authors", "Off: a recipe whose author has not signed it carries a warning. On: no warning. Nothing else changes – such recipes are built and used as any other.", s.allow_unverified_authors),
            flag("developerMode", "Developer Mode", "Shows the lab recipes – omaflake's development recipes with test app and debug tools, and recipes others mark with lab = true.", s.developer_mode),
        ],
        footer: None,
    };
    // The volumes in the Mac's Finder (plan B200) – the Linux app has no such folder
    let mut general = general;
    if ctx.host == HostOs::Macos {
        let toggle = flag(
            "volumesInFinder",
            "Volumes in the Finder",
            "A folder with every volume, with omaflake's icon and in the Finder's sidebar – so you need not go into the hidden .omaflake folder.",
            s.volumes_in_finder,
        );
        let mut place = Field::new(
            "volumesFolder",
            FieldKind::Path,
            Text::new("Where"),
            json!(s.volumes_folder.clone().unwrap_or_default()),
        )
        .settings("volumesFolder", json!({}))
        .help(tf!("Now: %@ – in the data folder unless you choose another folder", &s.volumes_folder_in_use));
        place.placeholder = Some(Text::new("The data folder"));
        place.ask = Some(
            Ask::new("volumesFolder", AskKind::Folder, Text::new("Choose …"))
                .prompt(Text::new("The folder to keep the volumes' folder in"))
                .button("Use"),
        );
        let mut name = Field::new(
            "volumesName",
            FieldKind::Text,
            Text::new("Name in the Finder"),
            json!(s.volumes_name.clone().unwrap_or_default()),
        )
        .settings("volumesName", json!({}))
        .help(Text::new("Its name in the Finder and the sidebar; empty: omaflake volumes"));
        name.placeholder = Some(Text::new("omaflake volumes"));
        let at = general.fields.len().min(2);
        general.fields.insert(at, toggle);
        if s.volumes_in_finder {
            general.fields.insert(at + 1, place);
            general.fields.insert(at + 2, name);
        }
    }

    // This computer (plan B141): its keyboard – the physical one; language, region, time zone and the guests'
    // keyboards are a locale's
    let d = &answer.guest_defaults;
    let c = &answer.choices;
    let mut keyboards: Vec<Choice> = c
        .keyboards
        .iter()
        .map(|k| Choice::new(json!(k.code), Text::verbatim(format!("{} ({})", k.code, k.locale))))
        .collect();
    keyboards.sort_by(|a, b| a.label.text.cmp(&b.label.text));
    let mut host_keyboard =
        Field::new("hostKeyboard", FieldKind::Choice, Text::new("Keyboard"), json!(s.host_keyboard))
            .settings("hostKeyboard", json!({}))
            .help(Text::new("The keyboard this computer has – new locales start with it"));
    let like = ctx.on_host("As the Mac says – %@", "As the system says – %@");
    host_keyboard.choices = vec![Choice::new(Value::Null, tf!(like, d.keyboard.clone().unwrap_or_default()))];
    host_keyboard.choices.extend(keyboards);
    let guest = SettingsSection {
        title: Text::new(ctx.on_host("This Mac", "This computer")),
        fields: vec![host_keyboard],
        footer: Some(Text::new(
            "Language, region, time zone and the guests' keyboards are a locale's (Profiles → Locales); the default credential is set under Profiles → Credentials, the default look in Catalog → Looks. Images keep what they were built with – build one again to take a change.",
        )),
    };

    let moving = ctx.active_job(omaflake_core::types::JobKind::DataMove).is_some();
    let running = ctx.vms.iter().any(|v| v.status == omaflake_core::models::VmStatus::Running);
    let stop_first = Some(Text::new("Stop all VMs before moving the data folder."));
    let move_text = Text::new(
        "Images, instances and bases are moved there (renamed, not copied). The settings stay in ~/.omaflake.",
    );
    let data_folder = DataFolderSection {
        title: Text::new("Data Folder"),
        location: s.data_folder.clone(),
        is_default: answer.is_default_data_folder,
        moving,
        actions: vec![
            Action::call("default", Text::new("Default (~/.omaflake)"), None, "dataFolder.move", json!({"target": ctx.default_data_folder}))
                .confirm(Confirm::new(tf!("Move the data folder to %@?", &ctx.default_data_folder), move_text.clone()))
                .busy(moving)
                .enabled_if(!moving && !answer.is_default_data_folder, None)
                .enabled_if(!running, stop_first.clone()),
            Action::call("move", Text::new("Move …"), Some("folder"), "dataFolder.move", json!({}))
                .ask(
                    Ask::new("target", AskKind::Folder, Text::new("Move …"))
                        .prompt(Text::new("Empty folder for omaflake's images, instances and bases"))
                        .button("Use as Data Folder"),
                )
                .confirm(Confirm::new(Text::fmt("Move the data folder to %@?", vec![Arg::param("target")]), move_text))
                .enabled_if(!moving, None)
                .enabled_if(!running, stop_first),
        ],
        note: Text::new(ctx.on_host(
            "By default omaflake keeps everything in ~/.omaflake and needs no access to Documents or Desktop. A folder there asks for access once.",
            "By default omaflake keeps everything in ~/.omaflake.",
        )),
    };
    SettingsPage { title: Text::new("Settings"), general, guest, data_folder, github: github_section(ctx) }
}

/// Settings → GitHub (plan B212)
fn github_section(ctx: &Ctx) -> Option<omaflake_core::views::settings::GithubSection> {
    let gh = &ctx.github;
    if !gh.available && gh.login.is_none() {
        return None;
    }
    let job = ctx.active_job(omaflake_core::types::JobKind::GithubSignIn);
    let mut lines = Vec::new();
    let mut actions = Vec::new();
    let mut code = None;
    if let (Some(p), Some(j)) = (&gh.pending, job) {
        lines.push(tf!("Type this code at %@ – omaflake waits until you did", &p.verification_uri));
        code = Some(p.user_code.clone());
        actions.push(
            Action::call(
                "open",
                Text::new("Open GitHub"),
                Some("external"),
                "ui.open",
                json!({"url": p.verification_uri}),
            )
            .primary(),
        );
        actions.push(Action::call("cancel", Text::new("Cancel"), Some("cancel"), "jobs.cancel", json!({"id": j.id})));
    } else if let Some(login) = &gh.login {
        lines.push(tf!("Signed in as %@", login));
        if gh.orgs.is_empty() {
            lines.push(Text::new(
                "omaflake's GitHub App is installed in no organisation yet – install it where runners should go",
            ));
        } else {
            let names: Vec<&str> = gh.orgs.iter().map(|o| o.login.as_str()).collect();
            lines.push(tf!("Organisations: %@", names.join(", ")));
        }
        actions.push(Action::call(
            "install",
            Text::new("Install in more organisations …"),
            Some("external"),
            "ui.open",
            json!({"url": gh.install_url}),
        ));
        actions.push(Action::call("refresh", Text::new("Refresh"), Some("refresh"), "github.refresh", json!({})));
        actions.push(
            Action::call("signOut", Text::new("Sign out"), None, "github.logout", json!({})).confirm(
                Confirm::new(
                    Text::new("Sign out of GitHub?"),
                    Text::new("Runner VMs keep running and stay registered; omaflake can only register new runners after you sign in again."),
                )
                .button("Sign Out"),
            ),
        );
    } else {
        lines.push(Text::new("Not signed in"));
        actions.push(
            Action::call("signIn", Text::new("Sign in …"), Some("github"), "github.login", json!({}))
                .enabled_if(gh.available, Some(Text::new("This omaflake has no GitHub App yet")))
                .primary(),
        );
    }
    Some(omaflake_core::views::settings::GithubSection {
        title: Text::new("GitHub"),
        lines,
        code,
        actions,
        note: Text::new(
            "For self-hosted GitHub runners in VMs: omaflake's GitHub App may only manage your organisations' runners. omaflake makes each runner's one-hour token on this computer – your sign-in never goes into a VM. Which repositories may use the runners is set by runner groups on GitHub.",
        ),
    })
}

/// Choices with plain names (UIs may name them in their language: Foundation's locale names in the app)
pub(crate) fn choices(values: &[String], name: impl Fn(&str) -> String) -> Vec<Choice> {
    let mut c: Vec<Choice> = values.iter().map(|v| Choice::new(json!(v), Text::verbatim(name(v)))).collect();
    c.sort_by_key(|c| c.label.text.to_lowercase());
    c
}
