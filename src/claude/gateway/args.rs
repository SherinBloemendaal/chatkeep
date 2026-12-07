//! The command line of `chatkeep claude gateway`.

use clap::{Args, Subcommand, ValueEnum, ValueHint};

use super::store::Auth;
use crate::cli::WriteFlags;

#[derive(Args, Debug, Clone)]
pub struct GatewayArgs {
    #[command(subcommand)]
    pub action: Option<GatewayAction>,
}

#[derive(Subcommand, Debug, Clone)]
pub enum GatewayAction {
    /// Show the gateway's connectors, their sign-ins and tools. Alias: list.
    #[command(alias = "list")]
    Ls,
    /// Add a connector by its address. chatkeep asks the server once whether it needs a
    /// sign-in.
    Add(AddArgs),
    /// Give a connector another name. Its key stays.
    Rename(RenameArgs),
    /// Remove a connector and its sign-in.
    Remove(KeyArgs),
    /// Hand a connector's tools on again to the apps that use the gateway's address.
    On(KeyArgs),
    /// Stop handing a connector's tools on to the apps that use the gateway's address. Its
    /// sign-in is kept.
    Off(KeyArgs),
    /// Show a connector's tools, or switch some of them on or off.
    Tools(ToolsArgs),
    /// Sign in to a connector in the browser. Waits until the sign-in is done.
    SignIn(SignInArgs),
    /// Keep a key for a connector. The key is read from stdin, never from the command line.
    SetKey(KeyArgs),
    /// Remove the sign-in or key of a connector. The connector stays.
    SignOut(KeyArgs),
    /// Ask the connectors for their tools now.
    Refresh(RefreshArgs),
    /// Remove the entry Chatkeep that an older version of chatkeep put in the Claude app's
    /// settings. The gateway no longer starts from there: it answers at its address.
    Uninstall(WriteFlags),
    /// The gateway as one address on this computer, for Claude Code, Cursor and other MCP
    /// clients: show it, keep it answering in the background, or make a new one.
    Address(AddressArgs),
    /// Show which app used which tool at the gateway's address, when, and whether it
    /// worked: the newest first. log clear empties it.
    Log(LogArgs),
    /// Answer at the gateway's address until it is stopped: run as serve --http. The
    /// background service (address on) runs it for you.
    Serve(ServeArgs),
}

/// The most entries `log --last` shows: the log never holds more.
pub const LOG_MAX: u64 = 5000;

#[derive(Args, Debug, Clone)]
#[command(args_conflicts_with_subcommands = true)]
pub struct LogArgs {
    #[command(subcommand)]
    pub action: Option<LogAction>,
    /// How many entries to show, counted from the newest: 1 to 5000.
    #[arg(long, default_value_t = 50, value_name = "ROWS", value_parser = clap::value_parser!(u64).range(1..=LOG_MAX), value_hint = ValueHint::Other)]
    pub last: u64,
    /// Only the calls to this connector: its key, or its name.
    #[arg(long, value_name = "NAME_OR_KEY", value_hint = ValueHint::Other)]
    pub connector: Option<String>,
    /// Only what did not work, refused requests included.
    #[arg(long)]
    pub failed: bool,
}

#[derive(Subcommand, Debug, Clone)]
pub enum LogAction {
    /// Empty the log. No copy of it is kept.
    Clear(WriteFlags),
}

#[derive(Args, Debug, Clone)]
pub struct AddressArgs {
    #[command(subcommand)]
    pub action: Option<AddressAction>,
}

impl AddressArgs {
    pub fn action(&self) -> AddressAction {
        self.action.clone().unwrap_or(AddressAction::Show)
    }
}

#[derive(Subcommand, Debug, Clone)]
pub enum AddressAction {
    /// Show the address, and whether it answers in the background. The default.
    Show,
    /// Keep the address answering in the background, from login on. When it runs already,
    /// start it again, so this chatkeep takes over.
    On(WriteFlags),
    /// Stop answering in the background. The address is kept.
    Off(WriteFlags),
    /// Make a new address. The old one stops working.
    New(WriteFlags),
    /// Answer on another port.
    Port(PortArgs),
}

/// A port the user may pick.
fn port_parser() -> clap::builder::RangedI64ValueParser<u16> {
    clap::value_parser!(u16).range(i64::from(super::address::MIN_PORT)..=65535)
}

#[derive(Args, Debug, Clone)]
pub struct PortArgs {
    #[command(flatten)]
    pub flags: WriteFlags,
    /// The port on this computer, 1024 to 65535.
    #[arg(value_name = "PORT", value_parser = port_parser(), value_hint = ValueHint::Other)]
    pub port: u16,
}

#[derive(Args, Debug, Clone)]
pub struct ServeArgs {
    /// Serve at the gateway's address, on this computer only (127.0.0.1). Required: serve
    /// without it refuses, because an older Claude app entry starts serve that way.
    #[arg(long)]
    pub http: bool,
    /// The port for this run. Default: the one the address keeps.
    #[arg(long, requires = "http", value_name = "PORT", value_parser = port_parser(), value_hint = ValueHint::Other)]
    pub port: Option<u16>,
}

impl AddressAction {
    pub fn word(&self) -> &'static str {
        match self {
            Self::Show => "address show",
            Self::On(_) => "address on",
            Self::Off(_) => "address off",
            Self::New(_) => "address new",
            Self::Port(_) => "address port",
        }
    }

    fn write_flags(&self) -> Option<&WriteFlags> {
        match self {
            Self::On(flags) | Self::Off(flags) | Self::New(flags) => Some(flags),
            Self::Port(args) => Some(&args.flags),
            Self::Show => None,
        }
    }
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthArg {
    Oauth,
    Key,
    None,
}

impl AuthArg {
    pub fn auth(self) -> Auth {
        match self {
            Self::Oauth => Auth::Oauth,
            Self::Key => Auth::Key,
            Self::None => Auth::None,
        }
    }
}

#[derive(Args, Debug, Clone)]
pub struct AddArgs {
    #[command(flatten)]
    pub flags: WriteFlags,
    /// The name of the connector. Its tools are named after it.
    #[arg(long, value_name = "NAME", value_hint = ValueHint::Other)]
    pub name: String,
    /// Its address: https, or http on this computer only.
    #[arg(long, value_name = "URL", value_hint = ValueHint::Url)]
    pub url: String,
    /// How it signs in. Default: chatkeep asks the server.
    #[arg(long, value_enum, value_name = "KIND", value_hint = ValueHint::Other)]
    pub auth: Option<AuthArg>,
}

#[derive(Args, Debug, Clone)]
pub struct KeyArgs {
    #[command(flatten)]
    pub flags: WriteFlags,
    /// The connector: its key, or its name.
    #[arg(value_name = "KEY", value_hint = ValueHint::Other)]
    pub key: String,
}

#[derive(Args, Debug, Clone)]
pub struct RenameArgs {
    #[command(flatten)]
    pub flags: WriteFlags,
    /// The connector: its key, or its name.
    #[arg(value_name = "KEY", value_hint = ValueHint::Other)]
    pub key: String,
    /// The new name.
    #[arg(long, value_name = "NAME", value_hint = ValueHint::Other)]
    pub name: String,
}

#[derive(Args, Debug, Clone)]
pub struct ToolsArgs {
    #[command(flatten)]
    pub flags: WriteFlags,
    /// The connector: its key, or its name.
    #[arg(value_name = "KEY", value_hint = ValueHint::Other)]
    pub key: String,
    /// Switch these tools on, by their name on the server.
    #[arg(long, value_name = "TOOL", num_args = 1.., value_hint = ValueHint::Other)]
    pub on: Vec<String>,
    /// Switch these tools off.
    #[arg(long, value_name = "TOOL", num_args = 1.., value_hint = ValueHint::Other)]
    pub off: Vec<String>,
    /// Switch exactly these tools on and every other one off.
    #[arg(long, value_name = "TOOL", num_args = 0.., conflicts_with_all = ["on", "off", "all"], value_hint = ValueHint::Other)]
    pub only: Option<Vec<String>>,
    /// Switch every tool on.
    #[arg(long, conflicts_with_all = ["on", "off"])]
    pub all: bool,
}

impl ToolsArgs {
    pub fn changes(&self) -> bool {
        !self.on.is_empty() || !self.off.is_empty() || self.only.is_some() || self.all
    }
}

#[derive(Args, Debug, Clone)]
pub struct SignInArgs {
    #[command(flatten)]
    pub flags: WriteFlags,
    /// The connector: its key, or its name.
    #[arg(value_name = "KEY", value_hint = ValueHint::Other)]
    pub key: String,
    /// How long to wait for the sign-in in the browser, in seconds. Default: 420.
    #[arg(long, value_name = "SECONDS", value_parser = clap::value_parser!(u64).range(1..=3600), value_hint = ValueHint::Other)]
    pub wait: Option<u64>,
}

#[derive(Args, Debug, Clone)]
pub struct RefreshArgs {
    /// Only this connector. Default: every connector that can be used.
    #[arg(value_name = "KEY", value_hint = ValueHint::Other)]
    pub key: Option<String>,
}

impl GatewayAction {
    pub fn word(&self) -> &'static str {
        match self {
            Self::Ls => "ls",
            Self::Add(_) => "add",
            Self::Rename(_) => "rename",
            Self::Remove(_) => "remove",
            Self::On(_) => "on",
            Self::Off(_) => "off",
            Self::Tools(_) => "tools",
            Self::SignIn(_) => "sign-in",
            Self::SetKey(_) => "set-key",
            Self::SignOut(_) => "sign-out",
            Self::Refresh(_) => "refresh",
            Self::Uninstall(_) => "uninstall",
            Self::Address(args) => args.action().word(),
            Self::Log(LogArgs { action: None, .. }) => "log",
            Self::Log(LogArgs {
                action: Some(LogAction::Clear(_)),
                ..
            }) => "log clear",
            Self::Serve(_) => "serve",
        }
    }

    fn write_flags(&self) -> Option<&WriteFlags> {
        match self {
            Self::Add(args) => Some(&args.flags),
            Self::Rename(args) => Some(&args.flags),
            Self::Remove(args) | Self::On(args) | Self::Off(args) => Some(&args.flags),
            Self::SetKey(args) | Self::SignOut(args) => Some(&args.flags),
            Self::Tools(args) if args.changes() => Some(&args.flags),
            Self::SignIn(args) => Some(&args.flags),
            Self::Uninstall(flags) => Some(flags),
            Self::Address(args) => args.action.as_ref().and_then(AddressAction::write_flags),
            Self::Log(LogArgs {
                action: Some(LogAction::Clear(flags)),
                ..
            }) => Some(flags),
            Self::Ls | Self::Tools(_) | Self::Refresh(_) | Self::Log(_) | Self::Serve(_) => None,
        }
    }

    /// Dry run and yes, as the write actions take them.
    pub fn flags(&self) -> (bool, bool) {
        self.write_flags()
            .map_or((false, false), |flags| (flags.dry_run, flags.yes))
    }

    /// Whether it changes something and so takes `-n` or `-y`. `refresh` only renews the
    /// lists the server gave, like an index, and takes neither.
    pub fn is_write(&self) -> bool {
        self.write_flags().is_some()
    }

    /// The action as history keeps it. An address is never kept: it may hold a secret.
    pub fn history(&self) -> Vec<String> {
        let mut words: Vec<String> = self.word().split(' ').map(str::to_string).collect();
        match self {
            Self::Add(args) => words.extend(["--name".to_string(), args.name.clone()]),
            Self::Rename(args) => {
                words.extend([args.key.clone(), "--name".to_string(), args.name.clone()])
            }
            Self::Remove(args)
            | Self::On(args)
            | Self::Off(args)
            | Self::SetKey(args)
            | Self::SignOut(args) => words.push(args.key.clone()),
            Self::SignIn(args) => words.push(args.key.clone()),
            Self::Tools(args) => {
                words.push(args.key.clone());
                words.extend(
                    args.on
                        .iter()
                        .flat_map(|tool| ["--on".to_string(), tool.clone()]),
                );
                words.extend(
                    args.off
                        .iter()
                        .flat_map(|tool| ["--off".to_string(), tool.clone()]),
                );
                if let Some(only) = &args.only {
                    words.push("--only".to_string());
                    words.extend(only.iter().cloned());
                }
                if args.all {
                    words.push("--all".to_string());
                }
            }
            Self::Refresh(args) => words.extend(args.key.clone()),
            Self::Address(AddressArgs {
                action: Some(AddressAction::Port(args)),
            }) => words.push(args.port.to_string()),
            Self::Ls | Self::Uninstall(_) | Self::Address(_) | Self::Log(_) | Self::Serve(_) => {}
        }
        words
    }
}

impl GatewayArgs {
    pub fn action(&self) -> GatewayAction {
        self.action.clone().unwrap_or(GatewayAction::Ls)
    }
}
