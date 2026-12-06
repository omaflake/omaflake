// SPDX-License-Identifier: AGPL-3.0-or-later
//! Module fields in a form (plan B206): the build page's `build` fields, the New VM form's `create` and `always`
//! fields, a VM's settings (`always`). Each field is kept by the UI under "field:<module>:<name>" and lands in the
//! action's params at `fields.<module>.<name>` (the module as "author/name" – no dot in it). A secret is never a field's
//! value: the placeholder says whether one is typed or kept.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::Ctx;
use super::text::tf;
use crate::module_fields::{field_of, value_key};
use omaflake_sdk::text::Text;
use omaflake_sdk::types::{FieldType, ModuleFieldDto};
use omaflake_sdk::views::common::*;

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
