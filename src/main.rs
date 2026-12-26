// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]
//! SigmaOS-aptitude — CLI for aptitude-style package marking.

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use std::str::FromStr;

use sigmaos_aptitude::{Action, Mark, MarkSet};

fn state_path() -> PathBuf {
    if let Ok(p) = env::var("SIGMAOS_APTITUDE_MARKS") {
        return PathBuf::from(p);
    }
    let base = env::var("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|_| env::var("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(|_| PathBuf::from("/tmp"));
    base.join("sigmaos/aptitude.marks")
}

fn installed_packages() -> Vec<String> {
    match std::process::Command::new("dpkg-query")
        .args(["-W", "-f=${Package}\n"])
        .output()
    {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

const USAGE: &str = "usage: sigmaos-aptitude [--json] [--dry-run] <command>\n\
         commands:\n\
         \x20 mark <install|remove|purge|keep|hold> <pkg>...\n\
         \x20 unmark <pkg>...\n\
         \x20 list\n\
         \x20 resolve [--installed <file>]\n\
         \x20 --version, -V | --help, -h";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn json_esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn main() -> ExitCode {
    let raw_args: Vec<String> = env::args().skip(1).collect();
    if raw_args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if raw_args.iter().any(|a| a == "-V" || a == "--version") {
        println!("sigmaos-aptitude {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    let json = raw_args.iter().any(|a| a == "--json");
    let dry_run = raw_args.iter().any(|a| a == "--dry-run");
    let args: Vec<String> = raw_args
        .into_iter()
        .filter(|a| a != "--json" && a != "--dry-run")
        .collect();
    if args.is_empty() {
        usage();
    }

    let path = state_path();
    let mut marks = match MarkSet::load(&path) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("sigmaos-aptitude: cannot load {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };

    match args[0].as_str() {
        "mark" => {
            if args.len() < 3 {
                usage();
            }
            let mark = match Mark::from_str(&args[1]) {
                Ok(m) => m,
                Err(()) => {
                    eprintln!("sigmaos-aptitude: unknown mark {:?}", args[1]);
                    return ExitCode::FAILURE;
                }
            };
            let mut failed = false;
            for pkg in &args[2..] {
                if let Err(e) = marks.mark(pkg, mark) {
                    eprintln!("sigmaos-aptitude: {e}");
                    failed = true;
                }
            }
            if failed {
                return ExitCode::FAILURE;
            }
        }
        "unmark" => {
            if args.len() < 2 {
                usage();
            }
            let drop: std::collections::BTreeSet<&str> =
                args[1..].iter().map(String::as_str).collect();
            let kept: Vec<(String, Mark)> = marks
                .iter()
                .filter(|(p, _)| !drop.contains(p))
                .map(|(p, m)| (p.to_string(), m))
                .collect();
            marks = MarkSet::new();
            for (p, m) in kept {
                let _ = marks.mark(&p, m);
            }
        }
        "list" => {
            if json {
                let items: Vec<String> = marks
                    .iter()
                    .map(|(pkg, mark)| {
                        format!("{{\"package\":\"{}\",\"mark\":\"{mark}\"}}", json_esc(pkg))
                    })
                    .collect();
                println!("{{\"marks\":[{}]}}", items.join(","));
            } else {
                for (pkg, mark) in marks.iter() {
                    println!("{mark}\t{pkg}");
                }
            }
            return ExitCode::SUCCESS;
        }
        "resolve" => {
            let installed: Vec<String> = match args.iter().position(|a| a == "--installed") {
                Some(i) if i + 1 < args.len() => std::fs::read_to_string(&args[i + 1])
                    .map(|t| t.lines().map(str::to_string).collect())
                    .unwrap_or_default(),
                _ => installed_packages(),
            };
            let installed_refs: Vec<&str> = installed.iter().map(String::as_str).collect();
            let mut actions: Vec<_> = marks.resolve(&installed_refs);
            actions.sort_by(|a, b| a.0.cmp(&b.0));
            if json {
                let items: Vec<String> = actions
                    .iter()
                    .map(|(pkg, action)| {
                        let verb = match action {
                            Action::Install => "install",
                            Action::Remove => "remove",
                            Action::Purge => "purge",
                            Action::Keep => "keep",
                        };
                        format!(
                            "{{\"package\":\"{}\",\"action\":\"{verb}\"}}",
                            json_esc(pkg)
                        )
                    })
                    .collect();
                println!("{{\"actions\":[{}]}}", items.join(","));
            } else {
                for (pkg, action) in actions {
                    let verb = match action {
                        Action::Install => "install",
                        Action::Remove => "remove",
                        Action::Purge => "purge",
                        Action::Keep => "keep",
                    };
                    println!("{verb}\t{pkg}");
                }
            }
            return ExitCode::SUCCESS;
        }
        _ => usage(),
    }

    if dry_run {
        if json {
            println!("{{\"dry_run\":true,\"saved\":false}}");
        } else {
            println!("dry-run: mark state validated (not saved)");
        }
        return ExitCode::SUCCESS;
    }

    if let Err(e) = marks.save(&path) {
        eprintln!("sigmaos-aptitude: cannot save {}: {e}", path.display());
        return ExitCode::FAILURE;
    }
    if json {
        println!("{{\"dry_run\":false,\"saved\":true}}");
    }
    ExitCode::SUCCESS
}
