// SPDX-License-Identifier: AGPL-3.0-or-later
//! The icon vocabulary of the views (docs/api.md §10.3) drawn with Lucide (ISC and MIT, see NOTICE): each name a glyph
//! of the font in assets/lucide, the one of Lucide 1.71.0. A newer font may give an icon another code point: Lucide's
//! name stands beside each. An unknown name is drawn as nothing (the UI shows the label instead).

use iced::widget::{Text, text};
use iced::{Color, Font};

/// The Lucide font's family name (its bytes are loaded at start, `FONT_BYTES`)
pub const FONT: Font = Font::with_name("lucide");
pub const FONT_BYTES: &[u8] = include_bytes!("../assets/lucide/lucide.ttf");

/// The glyph of a vocabulary name (and the UI's own: `chevron-*`, `info`, `check`, `dot`)
pub fn glyph(name: &str) -> Option<char> {
    Some(match name {
        "vm" => '\u{e11d}',                     // monitor
        "image" => '\u{e129}',                  // package
        "recipe" => '\u{e05f}',                 // book-open
        "activity" => '\u{e087}',               // clock
        "look" => '\u{e1dd}',                   // palette
        "module" => '\u{e4fa}',                 // blocks
        "gauge" => '\u{e1bf}',                  // gauge
        "network" => '\u{e125}',                // network
        "volume" => '\u{e0ed}',                 // hard-drive
        "copy" => '\u{e09e}',                   // copy
        "edit" => '\u{e1f9}',                   // pencil
        "license" => '\u{e212}',                // scale
        "update" => '\u{e07b}',                 // circle-arrow-up
        "nixos" => '\u{e165}',                  // snowflake
        "macos" => '\u{e34e}',                  // apple
        "start-window" => '\u{e485}',           // monitor-play
        "start-headless" => '\u{e20a}',         // square-terminal
        "stop" => '\u{e167}',                   // square
        "terminal" => '\u{e181}',               // terminal
        "folder" => '\u{e0d7}',                 // folder
        "export" => '\u{e19e}',                 // upload
        "import" => '\u{e0b2}',                 // download
        "external" => '\u{e0ed}',               // hard-drive
        "hide" => '\u{e0bb}',                   // eye-off
        "upgrade" | "upgradable" => '\u{e07b}', // circle-arrow-up
        "reset" => '\u{e148}',                  // rotate-ccw
        "trash" => '\u{e18e}',                  // trash-2
        "build" => '\u{e0ec}',                  // hammer
        "new-vm" => '\u{e081}',                 // circle-plus
        "create" => '\u{e13d}',                 // plus
        "cancel" => '\u{e1b2}',                 // x
        "install" => '\u{e4e5}',                // hard-drive-download
        "refresh" => '\u{e145}',                // refresh-cw
        "download" => '\u{e0b2}',               // download
        "pause" => '\u{e12e}',                  // pause
        "apply" => '\u{e06c}',                  // check
        "clean" => '\u{e1d3}',                  // brush
        "guide" => '\u{e3f1}',                  // book-marked
        "log" => '\u{e45f}',                    // scroll-text
        "doctor" => '\u{e2f1}',                 // stethoscope
        "diagnose" => '\u{e36e}',               // heart-pulse
        "settings" => '\u{e154}',               // settings
        "key" => '\u{e4a3}',                    // key-round
        "workshop" => '\u{e1b1}',               // wrench
        "studio" => '\u{e529}',                 // layers
        "source" => '\u{e0f7}',                 // inbox
        "minus" => '\u{e07e}',                  // circle-minus
        "keyboard" => '\u{e284}',               // keyboard
        "help" => '\u{e082}',                   // circle-question-mark
        "globe" => '\u{e0e8}',                  // globe
        "quit" => '\u{e140}',                   // power
        "up" => '\u{e070}',                     // chevron-up
        "add" => '\u{e13d}',                    // plus
        "clipboard" => '\u{e085}',              // clipboard
        "sound" => '\u{e1ab}',                  // volume-2
        "microphone" => '\u{e118}',             // mic
        "camera" => '\u{e064}',                 // camera
        "midi" => '\u{e561}',                   // piano
        "ephemeral" => '\u{e412}',              // sparkles
        "network-isolated" => '\u{e1ff}',       // shield-check
        "network-none" => '\u{e1af}',           // wifi-off
        "outdated" => '\u{e145}',               // refresh-cw
        "lab" => '\u{e0d5}',                    // flask-conical
        "arch" => '\u{e0a9}',                   // cpu
        "official" => '\u{e241}',               // badge-check
        "verified" => '\u{e226}',               // circle-check
        "lock" => '\u{e10b}',                   // lock
        "unlock" => '\u{e10c}',                 // lock-open
        "lock-warning" => '\u{e1fe}',           // shield-alert
        "unchained" => '\u{e10c}',              // lock-open
        // Lucide dropped brand logos; a repository is a branch
        "github" => '\u{e0e2}',          // git-branch
        "url" => '\u{e0e8}',             // globe
        "warning" => '\u{e193}',         // triangle-alert
        "ok" | "finished" => '\u{e226}', // circle-check
        "filter" => '\u{e0dc}',          // funnel
        "search" => '\u{e151}',          // search
        "failed" => '\u{e084}',          // circle-x
        "cancelled" => '\u{e051}',       // ban
        // The UI's own
        "chevron-left" => '\u{e06e}',  // chevron-left
        "chevron-right" => '\u{e06f}', // chevron-right
        "chevron-down" => '\u{e06d}',  // chevron-down
        "info" => '\u{e0f9}',          // info
        "check" => '\u{e06c}',         // check
        "play" => '\u{e13c}',          // play
        "window" => '\u{e426}',        // app-window
        _ => return None,
    })
}

/// An icon as text in the Lucide font; an unknown name is an empty text
pub fn icon<'a>(name: &str, size: f32, color: Color) -> Text<'a> {
    text(glyph(name).map(String::from).unwrap_or_default()).font(FONT).size(size).color(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every name of api.md §10.3's list has a glyph
    #[test]
    fn the_whole_vocabulary_is_mapped() {
        let documented = "vm image recipe activity nixos macos start-window start-headless stop terminal folder export \
            import external hide upgrade reset trash build new-vm create cancel install refresh download pause apply \
            clean guide log doctor settings quit up add clipboard sound microphone camera ephemeral network-isolated \
            network-none upgradable outdated lab arch official verified lock lock-warning unchained github url warning ok filter finished \
            failed cancelled";
        for name in documented.split_whitespace() {
            assert!(glyph(name).is_some(), "{name}");
        }
        assert_eq!(glyph("no-such-icon"), None);
        assert_ne!(glyph("stop"), glyph("start-window"));
    }

    /// The glyph's number in the font (its cmap table, format 12), 0 if it has none
    fn in_font(c: char) -> u32 {
        let u16_at = |at: usize| u16::from_be_bytes([FONT_BYTES[at], FONT_BYTES[at + 1]]) as usize;
        let u32_at = |at: usize| u32::from_be_bytes(FONT_BYTES[at..at + 4].try_into().expect("four bytes"));
        let cmap = (0..u16_at(4))
            .map(|i| 12 + 16 * i)
            .find(|&t| &FONT_BYTES[t..t + 4] == b"cmap")
            .map(|t| u32_at(t + 8) as usize)
            .expect("a cmap table");
        let table = (0..u16_at(cmap + 2))
            .map(|i| cmap + u32_at(cmap + 4 + 8 * i + 4) as usize)
            .find(|&t| u16_at(t) == 12)
            .expect("a table of format 12");
        (0..u32_at(table + 12) as usize)
            .map(|i| table + 16 + 12 * i)
            .find(|&g| (u32_at(g)..=u32_at(g + 4)).contains(&(c as u32)))
            .map_or(0, |g| u32_at(g + 8) + c as u32 - u32_at(g))
    }

    /// Every glyph named here is in the bundled font
    #[test]
    fn the_font_has_every_glyph() {
        let source = include_str!("icons.rs");
        let names = source.lines().filter(|l| l.contains(" => '\\u{")).flat_map(|l| {
            let names = l.split(" => ").next().expect("the names");
            names.split('|').map(|n| n.trim().trim_matches('"').to_string()).collect::<Vec<_>>()
        });
        let mut seen = 0;
        for name in names {
            let c = glyph(&name).unwrap_or_else(|| panic!("{name}"));
            assert_ne!(in_font(c), 0, "{name}");
            seen += 1;
        }
        assert!(seen > 80, "{seen}");
        assert_eq!(in_font('\u{f8ff}'), 0, "a code point Lucide does not use");
    }

    /// The icons the golden page models use are all known
    #[test]
    fn the_golden_models_use_known_icons() {
        for (file, json) in crate::pages::tests::golden_files() {
            let mut names = Vec::new();
            collect_icons(&json, &mut names);
            for n in names {
                assert!(glyph(&n).is_some(), "{file}: {n}");
            }
        }
    }

    fn collect_icons(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::Object(m) => {
                for (k, v) in m {
                    if k == "icon"
                        && let Some(s) = v.as_str()
                    {
                        out.push(s.to_string());
                    }
                    collect_icons(v, out);
                }
            }
            serde_json::Value::Array(a) => a.iter().for_each(|v| collect_icons(v, out)),
            _ => {}
        }
    }
}
