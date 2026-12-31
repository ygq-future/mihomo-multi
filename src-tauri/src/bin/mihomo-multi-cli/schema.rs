use crate::args::Cli;
use crate::format::print_json;
use crate::help::{Lang, localize_command};
use clap::{Arg, ArgAction, Command, CommandFactory};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliSchema {
    pub schema_version: u32,
    pub name: String,
    pub version: String,
    pub language: String,
    pub about: String,
    pub global_args: Vec<ArgSchema>,
    pub commands: Vec<CommandSchema>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandSchema {
    pub name: String,
    pub path: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    pub about: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub after_help: String,
    #[serde(skip_serializing_if = "is_false")]
    pub args_conflicts_with_subcommands: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<ArgSchema>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subcommands: Vec<Self>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArgSchema {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub short: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long: Option<String>,
    pub positional: bool,
    pub required: bool,
    pub takes_value: bool,
    pub action: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub value_names: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub possible_values: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub default_values: Vec<String>,
    pub help: String,
    #[serde(skip_serializing_if = "is_false")]
    pub global: bool,
}

const fn is_false(b: &bool) -> bool {
    !*b
}

fn format_arg_action(action: &ArgAction) -> &'static str {
    match action {
        ArgAction::Set => "set",
        ArgAction::Append => "append",
        ArgAction::SetTrue => "flag_true",
        ArgAction::SetFalse => "flag_false",
        ArgAction::Count => "count",
        ArgAction::Help => "help",
        ArgAction::HelpShort => "help_short",
        ArgAction::HelpLong => "help_long",
        ArgAction::Version => "version",
        _ => "other",
    }
}

fn build_arg_schema(arg: &Arg) -> ArgSchema {
    let action = arg.get_action();
    let takes_value = action.takes_values();
    let value_names = arg
        .get_value_names()
        .map(|names| names.iter().map(ToString::to_string).collect())
        .unwrap_or_default();
    let possible_values = arg
        .get_possible_values()
        .into_iter()
        .filter(|v| !v.is_hide_set())
        .map(|v| v.get_name().to_string())
        .collect();
    let default_values = arg
        .get_default_values()
        .iter()
        .map(|v| v.to_string_lossy().into_owned())
        .collect();

    ArgSchema {
        id: arg.get_id().to_string(),
        short: arg.get_short().map(|c| format!("-{c}")),
        long: arg.get_long().map(|l| format!("--{l}")),
        positional: arg.is_positional(),
        required: arg.is_required_set(),
        takes_value,
        action: format_arg_action(action).to_string(),
        value_names,
        possible_values,
        default_values,
        help: arg
            .get_help()
            .or_else(|| arg.get_long_help())
            .map(|h| h.to_string().trim().to_string())
            .unwrap_or_default(),
        global: arg.is_global_set(),
    }
}

fn should_skip_arg(arg: &Arg) -> bool {
    arg.is_hide_set() || matches!(arg.get_id().as_str(), "help" | "version")
}

fn build_command_schema(cmd: &Command, prefix: &str) -> CommandSchema {
    let name = cmd.get_name().to_string();
    let path = if prefix.is_empty() {
        name.clone()
    } else {
        format!("{prefix} {name}")
    };
    let aliases: Vec<String> = cmd.get_visible_aliases().map(ToString::to_string).collect();
    let about = cmd
        .get_about()
        .or_else(|| cmd.get_long_about())
        .map(|s| s.to_string().trim().to_string())
        .unwrap_or_default();
    let after_help = cmd
        .get_after_help()
        .map(|s| s.to_string().trim().to_string())
        .unwrap_or_default();
    let args = cmd
        .get_arguments()
        .filter(|arg| !should_skip_arg(arg) && !arg.is_global_set())
        .map(build_arg_schema)
        .collect();
    let subcommands = cmd
        .get_subcommands()
        .filter(|sub| !sub.is_hide_set() && sub.get_name() != "help")
        .map(|sub| build_command_schema(sub, &path))
        .collect();

    CommandSchema {
        name,
        path,
        aliases,
        about,
        after_help,
        args_conflicts_with_subcommands: cmd.is_args_conflicts_with_subcommands_set(),
        args,
        subcommands,
    }
}

/// Builds the full self-describing CLI schema dynamically from the real `clap::Command` tree.
pub fn build_cli_schema(lang: Lang) -> CliSchema {
    let cmd = localize_command(Cli::command(), lang);
    let global_args = cmd
        .get_arguments()
        .filter(|arg| !should_skip_arg(arg) && arg.is_global_set())
        .map(build_arg_schema)
        .collect();
    let commands = cmd
        .get_subcommands()
        .filter(|sub| !sub.is_hide_set() && sub.get_name() != "help")
        .map(|sub| build_command_schema(sub, ""))
        .collect();

    CliSchema {
        schema_version: 1,
        name: "mm".to_string(),
        version: cmd.get_version().unwrap_or(env!("CARGO_PKG_VERSION")).to_string(),
        language: lang.code().to_string(),
        about: cmd
            .get_about()
            .map(|s| s.to_string().trim().to_string())
            .unwrap_or_default(),
        global_args,
        commands,
    }
}

pub fn handle_schema_command(lang: Lang) -> Result<(), String> {
    let schema = build_cli_schema(lang);
    let value = serde_json::to_value(&schema).map_err(|e| format!("failed to serialize CLI schema: {e}"))?;
    print_json(&value);
    Ok(())
}
