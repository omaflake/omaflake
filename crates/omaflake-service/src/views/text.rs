// SPDX-License-Identifier: AGPL-3.0-or-later
//! Texts of the views (docs/api.md §10.2) – `Text` and `Arg` live in omaflake-core (plan B192); `tf!` builds one here.

/// `Text::fmt` with arguments of any type that becomes an `Arg`
macro_rules! tf {
    ($key:expr $(, $arg:expr)* $(,)?) => {
        ::omaflake_core::text::Text::fmt($key, vec![$(::omaflake_core::text::Arg::from($arg)),*])
    };
}
pub(crate) use tf;
