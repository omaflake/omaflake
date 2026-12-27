// SPDX-License-Identifier: AGPL-3.0-or-later
//! `omaf` – build, create, start and reset recipe VMs (spec §6.2); with `omaf serve` the JSON-RPC interface of the core
//! (docs/api.md). Port of Sources/omaf (swift-argument-parser): the same commands, options, output and exit
//! codes – 0 on success, 1 for an error ("Error: …" on stderr), 64 for a usage error, a command's own code where Swift
//! threw `ExitCode` (doctor, sources check, sudo).

mod cli;
mod commands;
mod tty;
mod util;

use std::ffi::OsString;

use kernoid_runtime::cli::{self as arguments, Stop};

use crate::cli::Cli;
use crate::util::{EX_USAGE, Failure};

fn main() {
    let cli = match read(std::env::args_os().skip(1)) {
        Ok(cli) => cli,
        Err(stop) => {
            stop.print();
            std::process::exit(stop.code.into())
        }
    };
    if !matches!(cli.command, cli::Command::Serve { .. } | cli::Command::Ui { .. }) {
        // Output into a closed pipe (`omaf list | head`) ends the process quietly, as it did in Swift; the server
        // keeps Rust's default and sees the error instead – and so does `omaf ui`, which writes to no pipe but to the
        // service's socket: a service that ends must not end it (it connects again)
        // SAFETY: setting a signal's disposition to the default
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    }
    // Settings that cannot be read count as none: say so, or every list is silently empty
    if let Some(problem) = omaflake_vm::paths::Settings::problem(&omaflake_vm::Paths::standard()) {
        eprintln!("Warning: {problem}");
    }
    let code = match commands::run(cli.command) {
        Ok(()) => 0,
        Err(Failure::Error(e)) => {
            eprintln!("Error: {e}");
            1
        }
        Err(Failure::Usage { message, command }) => {
            eprintln!("Error: {message}");
            eprintln!("{}", usage_of(&command));
            eprintln!("  See 'omaf {} --help' for more information.", command.join(" "));
            EX_USAGE
        }
        Err(Failure::Exit(code)) => code,
    };
    std::process::exit(code);
}

fn read(args: impl IntoIterator<Item = impl Into<OsString>>) -> Result<Cli, Stop> {
    let cli = arguments::read::<Cli>("omaf", omaflake_vm::VERSION, args, |_| None).map_err(answer)?;
    // The list's flags belong to `omaf recipes` alone: before an action they would be dropped without a word
    if let cli::Command::Recipes { args: cli::Recipes { command: Some(_), list } } = &cli.command
        && list.any()
    {
        let text = format!(
            "error: the options of the list go behind the action: 'omaf recipes list --all'\n\n{}\n",
            usage_of(&["recipes"])
        );
        return Err(Stop { text, code: EX_USAGE as u8 });
    }
    Ok(cli)
}

/// How omaf ends when there is no command to run: a group without its subcommand shows its help, like
/// swift-argument-parser (exit 0), an error in the arguments is a usage error (64).
fn answer(stop: Stop) -> Stop {
    if stop.code != 0 && !stop.text.starts_with("error: ") {
        return Stop { code: 0, ..stop };
    }
    stop.with_usage_code(EX_USAGE as u8)
}

/// "Usage: omaf <command…> …" of a subcommand
fn usage_of(path: &[&str]) -> String {
    let help = arguments::read::<Cli>("omaf", omaflake_vm::VERSION, path.iter().chain(&["--help"]), |_| None);
    let text = help.err().map(|stop| stop.text).unwrap_or_default();
    text.lines().find(|line| line.starts_with("Usage: ")).unwrap_or_default().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, Stop> {
        read(args)
    }

    /// The interface as it was with clap until 0.9.7, with what is meant to differ since (docs/plan.md, B227)
    #[test]
    fn command_line_stays_as_it_is() {
        if std::env::var_os("UPDATE_TESTDATA").is_some() {
            let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata");
            std::fs::write(folder.join("command-line.txt"), arguments::program::<Cli>("omaf").outline()).unwrap();
            let cases = std::fs::read_to_string(folder.join("command-line-cases.txt")).unwrap();
            let read = cases.lines().map(|line| {
                let words = line.split('\t').next().unwrap_or_default();
                let args: Vec<&str> =
                    words.split(' ').filter(|a| !a.is_empty()).map(|a| if a == "''" { "" } else { a }).collect();
                match parse(&args) {
                    _ if line.starts_with('#') => format!("{line}\n"),
                    Ok(cli) => format!("{words}\t{cli:?}\n"),
                    Err(stop) => format!("{words}\texit {}\n", stop.code),
                }
            });
            std::fs::write(folder.join("command-line-cases.txt"), read.collect::<String>()).unwrap();
        }
        let differences = arguments::differences_with::<Cli>(
            "omaf",
            include_str!("../testdata/command-line.txt"),
            include_str!("../testdata/command-line-cases.txt"),
            read,
        );
        assert!(differences.is_empty(), "{}", differences.join("\n"));
    }

    #[test]
    fn default_subcommands_take_their_flags() {
        let Cli { command: cli::Command::Recipes { args: r } } = parse(&["recipes", "--all", "--long"]).unwrap() else {
            panic!()
        };
        assert!(r.command.is_none() && r.list.all && r.list.long && !r.list.check);
        let Cli { command: cli::Command::Recipes { args: r } } = parse(&["flavors", "versions", "dev"]).unwrap() else {
            panic!()
        };
        assert!(
            matches!(r.command, Some(cli::RecipesCommand::Versions { args: v }) if v.recipe.as_deref() == Some("dev"))
        );
        let stop = parse(&["recipes", "--all", "versions"]).unwrap_err();
        assert!(stop.code == 64 && stop.text.contains("Usage: omaf recipes [OPTIONS] [COMMAND]"), "{}", stop.text);
        assert!(matches!(parse(&["sources"]).unwrap().command, cli::Command::Sources(None)));
        assert!(matches!(parse(&["images", "rm", "x"]).unwrap().command, cli::Command::Images(_)));
        assert!(matches!(parse(&["external"]).unwrap().command, cli::Command::External(_)));
    }

    #[test]
    fn inversions_and_hidden_flavor() {
        let Cli { command: cli::Command::New { args: n } } =
            parse(&["new", "a", "-f", "dev", "--no-share", "--ephemeral", "--no-ephemeral", "--cpus", "2"]).unwrap()
        else {
            panic!()
        };
        assert_eq!(n.flavor.as_deref(), Some("dev"));
        assert_eq!(n.recipe, None);
        assert_eq!(cli::inverted(n.share, n.no_share), Some(false));
        assert_eq!(cli::inverted(n.ephemeral, n.no_ephemeral), Some(false));
        assert_eq!(cli::inverted(n.audio, n.no_audio), None);
        assert_eq!(n.cpus, Some(2));
        let Cli { command: cli::Command::Set { args: s } } = parse(&["set", "a", "--no-audio", "--audio"]).unwrap()
        else {
            panic!()
        };
        assert_eq!(cli::inverted(s.audio, s.no_audio), Some(true));
    }

    #[test]
    fn defaults_and_short_options() {
        let Cli { command: cli::Command::Stop { args: s } } = parse(&["stop", "a"]).unwrap() else { panic!() };
        assert_eq!(s.timeout, 60.0);
        let Cli { command: cli::Command::Start { args: s } } =
            parse(&["start", "a", "--window", "--gl", "es"]).unwrap()
        else {
            panic!()
        };
        assert!(s.window && s.gl == "es" && !s.wait && !s.recovery);
        let Cli { command: cli::Command::Start { args: s } } = parse(&["start", "a", "--recovery"]).unwrap() else {
            panic!()
        };
        assert!(s.recovery && !s.window, "the window is the backend's");
        assert!(parse(&["start", "a", "--recovery", "--headless"]).is_err());
        assert!(parse(&["start", "a", "--recovery", "--wait"]).is_err());
        let Cli { command: cli::Command::Log { args: l } } = parse(&["log", "a", "-n", "5", "-f"]).unwrap() else {
            panic!()
        };
        assert!(l.lines == 5 && l.follow && !l.qemu);
        let Cli { command: cli::Command::Wait { args: w } } = parse(&["wait", "a"]).unwrap() else { panic!() };
        assert_eq!(w.timeout, 300.0);
        let Cli { command: cli::Command::MacOs(cli::MacOsCommand::Install { args: m }) } =
            parse(&["macos", "install", "--no-first-boot"]).unwrap()
        else {
            panic!()
        };
        assert!(m.cpus == 4 && m.memory == 8 && m.disk == 80 && m.no_first_boot);
    }

    #[test]
    fn ssh_passes_the_command_through() {
        let Cli { command: cli::Command::Ssh { args: s } } = parse(&["ssh", "a", "--", "ls", "-la"]).unwrap() else {
            panic!()
        };
        assert_eq!(s.command, ["ls", "-la"]);
        let Cli { command: cli::Command::Ssh { args: s } } = parse(&["ssh", "a", "uname", "-a"]).unwrap() else {
            panic!()
        };
        assert_eq!(s.command, ["uname", "-a"]);
    }

    #[test]
    fn new_from_an_image() {
        let Cli { command: cli::Command::New { args: n } } = parse(&["new", "a", "--image", "research-1"]).unwrap()
        else {
            panic!()
        };
        assert_eq!((n.image.as_deref(), n.recipe.as_deref()), (Some("research-1"), None));
        assert!(parse(&["new", "a", "--image", "x", "-r", "dev"]).is_err(), "an image or a recipe, not both");
    }

    #[test]
    fn call_and_serve() {
        let Cli { command: cli::Command::Call { args: c } } = parse(&["call", "vm.list", "{}"]).unwrap() else {
            panic!()
        };
        assert_eq!((c.method.as_str(), c.params.as_deref()), ("vm.list", Some("{}")));
        assert!(matches!(
            parse(&["serve"]).unwrap().command,
            cli::Command::Serve { args: cli::Serve { socket: None, .. } }
        ));
        let Cli { command: cli::Command::Serve { args: s } } =
            parse(&["serve", "--socket", "--idle-exit", "300"]).unwrap()
        else {
            panic!()
        };
        assert!(matches!(s.socket, Some(None)) && s.idle_exit == Some(300));
        let Cli { command: cli::Command::Serve { args: s } } = parse(&["serve", "--socket=/tmp/x.sock"]).unwrap()
        else {
            panic!()
        };
        assert_eq!(s.socket, Some(Some("/tmp/x.sock".into())));
        assert!(parse(&["serve", "--idle-exit", "3"]).is_err());
        let Cli { command: cli::Command::Call { args: c } } = parse(&["call", "--socket", "jobs.list"]).unwrap() else {
            panic!()
        };
        assert_eq!((c.socket, c.method.as_str()), (Some(None), "jobs.list"));
        assert!(matches!(
            parse(&["service", "status", "--json"]).unwrap().command,
            cli::Command::Service(cli::ServiceCommand::Status { json: true })
        ));
    }

    #[test]
    fn usage_errors() {
        let stop = parse(&["stop"]).unwrap_err();
        assert!(stop.code == 64 && stop.text.contains("required arguments were not provided"), "{}", stop.text);
        let stop = parse(&["bogus"]).unwrap_err();
        assert!(stop.code == 64 && stop.text.contains("unrecognized subcommand 'bogus'"), "{}", stop.text);
        let stop = parse(&["macos"]).unwrap_err();
        assert!(stop.code == 0 && stop.text.contains("Usage: omaf macos <COMMAND>"), "{}", stop.text);
        assert!(usage_of(&["sources", "add"]).starts_with("Usage: omaf sources add"));
        assert!(usage_of(&["new"]).starts_with("Usage: omaf new"));
    }
}
