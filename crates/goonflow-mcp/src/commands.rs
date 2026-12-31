//! The tool list, and the read/write split (#134).
//!
//! The names come from `tauri::generate_handler!` — see `build.rs` — so a command that exists in
//! the app is in this list, and a command that does not exist cannot be listed here. Whether a
//! command reads or writes is the one part a person has to say, and `build.rs` fails the build
//! when the app has a command this table has not classified.

use crate::pointer::Pointer;
use std::sync::OnceLock;

const GENERATED: &str = include_str!(concat!(env!("OUT_DIR"), "/commands.txt"));

/// The folder the app roots its own data in, read out of `app_dirs.rs` at build time. This is
/// where the pointer file lives, and it is not repeated here by hand.
pub const DATA_DIR: &str = env!("GOONFLOW_APP_DATA_DIR");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Read,
    Write,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Read => "read",
            Kind::Write => "write",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub name: String,
    pub kind: Kind,
}

fn parsed() -> &'static [Command] {
    static PARSED: OnceLock<Vec<Command>> = OnceLock::new();
    PARSED.get_or_init(|| {
        GENERATED
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                let (name, kind) = line
                    .split_once('\t')
                    .unwrap_or_else(|| panic!("generated command line `{line}` carries no kind"));
                let kind = match kind {
                    "read" => Kind::Read,
                    "write" => Kind::Write,
                    other => panic!("generated command `{name}` has kind `{other}`"),
                };
                Command {
                    name: name.to_string(),
                    kind,
                }
            })
            .collect()
    })
}

/// Every command the app has, in name order.
pub fn all() -> &'static [Command] {
    parsed()
}

pub fn find(name: &str) -> Option<&'static Command> {
    all().iter().find(|c| c.name == name)
}

/// The commands the running app will answer right now.
///
/// `None` means the pointer file could not be read, which is the app saying nothing about the
/// allow-list: the plan's default is that everything is enabled, so that is what gets listed, and
/// each `tools/call` then answers with the named reason it could not run. Listing nothing would
/// be the empty answer this protocol is written against.
pub fn listed(pointer: Option<&Pointer>) -> Vec<&'static Command> {
    all()
        .iter()
        .filter(|c| match pointer {
            Some(p) => p.permits(&c.name),
            None => true,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generated_list_is_the_apps_own_handler_list() {
        let count: usize = env!("GOONFLOW_COMMAND_COUNT")
            .parse()
            .expect("build.rs writes the count it found");
        assert!(
            count >= 90,
            "the app had 95 commands at the time of writing; {count} means the macro was \
             misread, not that commands went away"
        );
        assert_eq!(all().len(), count, "the list is the macro");
        let mut names: Vec<&str> = all().iter().map(|c| c.name.as_str()).collect();
        names.dedup();
        assert_eq!(names.len(), count, "no command is listed twice");
        assert!(
            all().windows(2).all(|w| w[0].name <= w[1].name),
            "the list is sorted, so a diff of tools/list is readable"
        );
        assert!(
            all().iter().all(|c| c.name.is_ascii()
                && c.name
                    .chars()
                    .all(|ch| ch == '_' || ch.is_ascii_alphanumeric())),
            "every name is a legal MCP tool name"
        );
    }

    #[test]
    fn the_apps_own_commands_are_in_the_list_and_both_kinds_are_used() {
        for name in [
            "app_status",
            "search_items",
            "clip_url",
            "nuke_vault",
            "get_mcp_settings",
        ] {
            assert!(find(name).is_some(), "{name} is not in the list");
        }
        assert_eq!(find("search_items").unwrap().kind, Kind::Read);
        assert_eq!(find("clip_url").unwrap().kind, Kind::Write);
        assert_eq!(find("app_status").unwrap().kind, Kind::Read);
        assert_eq!(find("nuke_vault").unwrap().kind, Kind::Write);
        assert!(all().iter().any(|c| c.kind == Kind::Read));
        assert!(all().iter().any(|c| c.kind == Kind::Write));
    }

    #[test]
    fn a_switched_off_command_is_not_listed_but_still_a_command() {
        let body =
            r#"{"version":1,"port":45123,"token":"t","allow":"all","deny":["nuke_vault"],"pid":9}"#;
        let parsed = crate::pointer::parse(body, "mcp.json").expect("harness parses a pointer");
        let names: Vec<&str> = listed(Some(&parsed))
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert!(
            !names.contains(&"nuke_vault"),
            "a denied command is still shown"
        );
        assert!(names.contains(&"search_items"));
        assert_eq!(names.len(), all().len() - 1);

        // Refused, not unknown: the app has the command and said no.
        assert!(find("nuke_vault").is_some());

        // No pointer is no opinion: everything is listed, because all-on is the default.
        assert_eq!(listed(None).len(), all().len());
    }

    #[test]
    fn an_explicit_allow_list_is_the_only_thing_listed() {
        let body = r#"{"version":1,"port":45123,"token":"t","allow":["search_items","get_item"],"deny":[],"pid":9}"#;
        let parsed = crate::pointer::parse(body, "mcp.json").expect("harness parses a pointer");
        let names: Vec<&str> = listed(Some(&parsed))
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(names, vec!["get_item", "search_items"]);
    }

    #[test]
    fn the_data_folder_is_a_folder_name_and_not_the_apps_name() {
        // #61: a folder named after the app is a marker that survives a decoy title and a renamed
        // exe. The build script reads the folder's name out of `app_dirs.rs`, so this checks the
        // name that arrived is a folder and not the identifier.
        assert!(!DATA_DIR.is_empty(), "the app names its data folder");
        assert!(
            !DATA_DIR.contains('/') && !DATA_DIR.contains('\\'),
            "{DATA_DIR} is a folder name, not a path"
        );
        let low = DATA_DIR.to_ascii_lowercase();
        for telltale in ["goonflow", "goon", "the goon flow", "dev."] {
            assert!(
                !low.contains(telltale),
                "{DATA_DIR} names the app, which is what #61 ruled against"
            );
        }
    }
}
