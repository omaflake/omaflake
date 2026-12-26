// SPDX-License-Identifier: AGPL-3.0-or-later
//! Module fields in a form (plan B206): the build page's `build` fields, the New VM form's `create` and `always`
//! fields, a VM's settings (`always`). Each field is kept by the UI under "field:<module>:<name>" and lands in the
//! action's params at `fields.<module>.<name>` (the module as "author/name" – no dot in it). A secret is never a field's
//! value: the placeholder says whether one is typed or kept.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::Ctx;
use super::text::tf;
use omaflake_core::module_fields::{field_of, value_key};
use omaflake_core::text::Text;
use omaflake_core::types::{FieldType, ModuleFieldDto};
use omaflake_core::views::common::*;

/// What a secret field knows besides what was typed: one is kept for the VM, or its command took one before
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SecretState {
    pub kept: bool,
    pub taken: bool,
}

/// A field as a form shows it. `typed`: the form's value (None: not touched); `current`: what the VM or image has
/// (None: the default). Returns the field and its value now (None: empty) – checked, an error on the field.
pub(crate) fn field(
    ctx: &Ctx,
    module: &str,
    f: &ModuleFieldDto,
    typed: Option<&Value>,
    current: Option<&Value>,
    secret: SecretState,
) -> (Field, Option<Value>) {
    let language = ctx.language.as_deref();
    let key = value_key(module, &f.name);
    let core = field_of(f);
    let (value, error) = match typed {
        Some(v) => match core.check(v) {
            Ok(v) => (v, None),
            Err(e) => (None, Some(Text::verbatim(e))),
        },
        None => (current.cloned(), None),
    };
    let label = Text::verbatim(f.title_in(language));
    let shown = value.clone().or_else(|| f.default.clone());
    let mut field = match f.kind {
        FieldType::Text => Field::new(&key, FieldKind::Text, label, shown.clone().unwrap_or(json!(""))),
        FieldType::Secret => Field::new(&key, FieldKind::Secret, label, json!("")),
        FieldType::Number => {
            let n = shown.clone().unwrap_or(json!(f.min.unwrap_or(0)));
            let mut x = Field::new(&key, FieldKind::Number, label, n);
            x.min = f.min;
            x.max = f.max;
            x.step = Some(f.step.unwrap_or(1));
            x
        }
        FieldType::Switch => Field::new(&key, FieldKind::Toggle, label, shown.clone().unwrap_or(json!(false))),
        FieldType::Choice => {
            let mut x = Field::new(&key, FieldKind::Choice, label, shown.clone().unwrap_or(json!("")));
            if !f.required || shown.is_none() {
                x.choices.push(Choice::new(json!(""), Text::new("None")));
            }
            x.choices.extend(f.options.iter().map(|o| Choice::new(json!(o), Text::verbatim(o))));
            x
        }
        FieldType::File => {
            let mut x = Field::new(&key, FieldKind::Path, label, shown.clone().unwrap_or(Value::Null));
            x.ask = Some(
                Ask::new(&key, AskKind::File, Text::new("Choose …"))
                    .prompt(Text::verbatim(f.title_in(language)))
                    .button("Choose"),
            );
            x.placeholder =
                Some(if f.accept.is_empty() { Text::new("No file") } else { tf!("No file (%@)", f.accept.join(", ")) });
            x
        }
        // Drawn by `runner_fields` – a row per organisation; here only what it holds, for a caller that asks
        FieldType::GithubRunners => Field::new(&key, FieldKind::Info, label, json!(Text::new("Runners on GitHub"))),
    };
    field = field.value_param(&key).param(&format!("fields.{module}.{}", f.name));
    if f.kind == FieldType::Secret {
        field.placeholder = Some(if value.is_some() {
            Text::new("•••••••• (typed)")
        } else if secret.kept {
            Text::new("Kept – leave it empty to keep it")
        } else if secret.taken {
            Text::new("Only needed to set it up again")
        } else if f.required {
            Text::new("Needed")
        } else {
            Text::new("Optional")
        });
    } else if f.kind == FieldType::Text {
        // The module's example, else whether it is needed
        field.placeholder = Some(match f.placeholder_in(language) {
            Some(example) => Text::verbatim(example),
            None if f.required => Text::new("Needed"),
            None => Text::new("Optional"),
        });
    }
    let help = f.help_in(language).map(Text::verbatim);
    // A path field's `help` is its button to empty it (the UIs' rule)
    field.help = if f.kind == FieldType::File { (!f.required).then(|| Text::new("Remove")) } else { help };
    field.error = error;
    (field, value)
}

/// The values of a module's fields from a form: by field, checked (the errors are on the fields)
pub(crate) fn typed_of<'a>(values: &'a BTreeMap<String, Value>, module: &str, name: &str) -> Option<&'a Value> {
    values.get(&value_key(module, name))
}

/// A `github-runners` field (plan B212) as a form shows it: per organisation of the GitHub sign-in – and any the VM has
/// that the sign-in no longer lists – the number of runners (0: none) and, where there is more than "Default", the
/// runner group. Without a sign-in a line that says where to sign in. Each value is kept by the UI under
/// "field:<module>:<name>:<org>:count" or ":group". Returns the fields, the rows now (None: none) and what is wrong.
pub(crate) fn runner_fields(
    ctx: &Ctx,
    module: &str,
    f: &ModuleFieldDto,
    typed: &BTreeMap<String, Value>,
    current: Option<&Value>,
) -> (Vec<Field>, Option<Value>, Option<Text>) {
    use omaflake_core::types::GithubRunnerRow;
    let language = ctx.language.as_deref();
    let key = value_key(module, &f.name);
    let title = f.title_in(language);
    let had: Vec<GithubRunnerRow> =
        current.and_then(|v| omaflake_core::module_fields::runner_rows(v).ok()).unwrap_or_default();
    let gh = &ctx.github;
    if gh.login.is_none() && had.is_empty() {
        let note = if gh.available {
            Text::new("Sign in to GitHub first – Settings → GitHub – to choose the organisations for runners.")
        } else {
            Text::new("This omaflake cannot sign in to GitHub yet – use the fields for a registration token.")
        };
        let mut x = Field::new(&key, FieldKind::Info, Text::verbatim(title), json!(note));
        x.help = f.help_in(language).map(Text::verbatim);
        let problem = (f.required).then(|| tf!("%@ needs a value", title));
        return (vec![x], None, problem);
    }
    let mut orgs: Vec<(String, Vec<String>)> = gh.orgs.iter().map(|o| (o.login.clone(), o.groups.clone())).collect();
    for r in &had {
        if !orgs.iter().any(|(o, _)| o.eq_ignore_ascii_case(&r.org)) {
            orgs.push((r.org.clone(), vec!["Default".into()]));
        }
    }
    let mut fields = Vec::new();
    let mut rows = Vec::new();
    let mut problem = None;
    for (org, groups) in &orgs {
        let before = had.iter().find(|r| r.org.eq_ignore_ascii_case(org));
        let count_key = format!("{key}:{org}:count");
        let group_key = format!("{key}:{org}:group");
        let count = match typed.get(&count_key) {
            Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
            Some(Value::String(s)) => s.trim().parse().unwrap_or(0),
            _ => before.map(|r| r.count).unwrap_or(0),
        }
        .clamp(0, omaflake_core::github::MAX_RUNNERS);
        let group = match typed.get(&group_key).and_then(Value::as_str) {
            Some(g) => Some(g.to_string()).filter(|g| !g.is_empty() && g != "Default"),
            None => before.and_then(|r| r.group.clone()),
        };
        let mut n = Field::new(&count_key, FieldKind::Number, tf!("%@ – runners in %@", title, org), json!(count))
            .range(0, omaflake_core::github::MAX_RUNNERS, 1)
            .value_param(&count_key);
        if !gh.orgs.iter().any(|o| o.login.eq_ignore_ascii_case(org)) {
            n.help = Some(Text::new("omaflake's GitHub App is no longer installed there – its runners can only go"));
        } else if fields.is_empty() {
            n.help = f.help_in(language).map(Text::verbatim);
        }
        fields.push(n);
        let mut choices: Vec<String> = groups.clone();
        if let Some(g) = &group
            && !choices.contains(g)
        {
            choices.push(g.clone());
        }
        if choices.len() > 1 {
            let mut g = Field::new(
                &group_key,
                FieldKind::Choice,
                tf!("%@ – runner group in %@", title, org),
                json!(group.clone().unwrap_or_else(|| "Default".into())),
            )
            .value_param(&group_key)
            .help(Text::new("Which repositories may use the runners – set on GitHub (the organisation → Settings → Actions → Runner groups)"));
            g.choices = choices.iter().map(|c| Choice::new(json!(c), Text::verbatim(c))).collect();
            g = g.enabled_if(count > 0, None);
            fields.push(g);
        }
        if count > 0 {
            rows.push(GithubRunnerRow { org: org.clone(), group, count });
        }
    }
    if rows.is_empty() && f.required {
        problem = Some(tf!("%@ needs a value", title));
    }
    let value = (!rows.is_empty()).then(|| serde_json::to_value(rows).unwrap_or(Value::Null));
    (fields, value, problem)
}
