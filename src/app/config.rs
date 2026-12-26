use std::env;
use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use time::UtcOffset;

use super::collect::Sources;
use crate::machines::Name;
use crate::session_view::SessionArgs;
use crate::summary_view::SummaryArgs;

/// Fix the TUI window because day charts allocate one column per day.
pub(crate) const ANALYSIS_WINDOW_DAYS: u16 = 30;

#[derive(Debug, Parser)]
#[command(
    name = "agent-walker",
    bin_name = "agent-walker",
    about = "Inspect local AI coding-agent usage",
    version,
    args_conflicts_with_subcommands = true,
    disable_help_subcommand = true
)]
pub struct Args {
    #[command(subcommand)]
    pub(crate) command: Option<Command>,

    /// Ignore the per-file parse cache and rescan everything.
    #[arg(long, global = true)]
    pub(crate) no_cache: bool,

    /// Render the shareable stats card to a PNG path and print the caption.
    #[arg(long, value_name = "PATH")]
    pub(crate) share: Option<PathBuf>,

    /// Export the summary and dated events as one JSON document (experimental).
    #[arg(long, conflicts_with_all = ["share", "render"])]
    pub(crate) json: bool,

    /// Analysis window in days (with --json only).
    #[arg(
        long,
        value_name = "N",
        default_value_t = ANALYSIS_WINDOW_DAYS,
        requires = "json",
        value_parser = clap::value_parser!(u16).range(1..)
    )]
    pub(crate) days: u16,

    /// Render the TUI of every provider tab as plain text at the given
    /// terminal width and exit.
    #[arg(
        long,
        hide = true,
        value_name = "WIDTH",
        num_args = 0..=1,
        default_missing_value = "140"
    )]
    pub(crate) render: Option<u16>,

    #[arg(short, long, global = true)]
    pub(crate) verbose: bool,
}

impl Args {
    /// Whether `-v` asked for debug logging; the binaries set up tracing from it.
    pub const fn verbose(&self) -> bool {
        self.verbose
    }
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Print the last 30 days' codename and numbers, and exit.
    Summary(SummaryArgs),
    /// Print how one session went, and exit.
    Session(SessionArgs),
    /// Print a README badge of the codename as Markdown, and exit.
    Badge,
    /// Count another machine of yours too, read over ssh.
    // Told only that `<NAME>` is missing, one does not know whose name.
    #[command(arg_required_else_help = true)]
    Add {
        /// What you type after `ssh`: `mac-mini` if `ssh mac-mini` gets you there.
        name: Name,
    },
    /// Stop counting a machine added with `add`.
    #[command(arg_required_else_help = true)]
    Remove {
        /// The name it was added by.
        name: Name,
    },
    /// Run by `add` on the other machine.
    #[command(hide = true)]
    Export {
        /// Seconds east of UTC where the days are cut.
        #[arg(long, allow_hyphen_values = true)]
        utc_offset: i32,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct Config {
    pub(super) sources: Option<Sources>,
    pub(super) use_cache: bool,
    pub(super) refresh_prices: bool,
    pub(super) local_offset: UtcOffset,
}

impl Config {
    pub(crate) const fn offset(&self) -> UtcOffset {
        self.local_offset
    }

    pub(super) fn from_args(args: &Args) -> Result<Self> {
        // The local offset must be resolved before any worker threads start.
        let local_offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
        Ok(Self {
            sources: if demo_enabled() {
                None
            } else {
                Some(Sources::resolve()?)
            },
            use_cache: !args.no_cache,
            // The badge only uses token volume and hours, so it needs no network fetch.
            refresh_prices: !matches!(args.command, Some(Command::Badge)),
            local_offset,
        })
    }

    #[cfg(test)]
    pub(crate) const fn demo() -> Self {
        Self {
            sources: None,
            use_cache: false,
            refresh_prices: false,
            local_offset: UtcOffset::UTC,
        }
    }
}

fn demo_enabled() -> bool {
    let Some(value) = env::var_os("AGENT_WALKER_DEMO") else {
        return false;
    };
    let Some(value) = value.to_str() else {
        return false;
    };
    value == "1"
        || value.eq_ignore_ascii_case("true")
        || value.eq_ignore_ascii_case("yes")
        || value.eq_ignore_ascii_case("on")
}

#[cfg(test)]
mod tests {
    use clap::error::ErrorKind;

    use super::*;

    #[test]
    fn days_requires_json() {
        let error = Args::try_parse_from(["agent-walker", "--days", "60"]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::MissingRequiredArgument);
        Args::try_parse_from(["agent-walker"]).expect("no flags should parse");
        let defaults = Args::try_parse_from(["agent-walker", "--json"]).unwrap();
        assert_eq!(defaults.days, ANALYSIS_WINDOW_DAYS);
        let custom = Args::try_parse_from(["agent-walker", "--json", "--days", "60"]).unwrap();
        assert_eq!(custom.days, 60);
        for invalid in ["0", "65536"] {
            Args::try_parse_from(["agent-walker", "--json", "--days", invalid])
                .expect_err("--days out of range should be rejected");
        }
    }

    #[test]
    fn add_without_a_name_says_which_name_it_wants() {
        let answer = Args::try_parse_from(["agent-walker", "add"]).unwrap_err();
        assert!(answer.to_string().contains("What you type after `ssh`"));
    }

    #[test]
    fn a_machine_is_added_by_name_and_asked_in_any_time_zone() {
        let parsed = Args::try_parse_from(["agent-walker", "add", "me@server"]).unwrap();
        assert!(
            matches!(parsed.command, Some(Command::Add { name }) if name.as_str() == "me@server")
        );
        for name in ["-oProxyCommand=x", "../server"] {
            Args::try_parse_from(["agent-walker", "add", name]).unwrap_err();
        }
        let west = ["agent-walker", "export", "--utc-offset", "-18000"];
        assert!(matches!(
            Args::try_parse_from(west).unwrap().command,
            Some(Command::Export {
                utc_offset: -18_000
            })
        ));
    }

    #[test]
    fn removed_flags_are_rejected() {
        for gone in ["--completions=bash", "--claude-dir=x"] {
            assert!(
                Args::try_parse_from(["agent-walker", gone]).is_err(),
                "{gone}"
            );
        }
    }

    #[test]
    fn summary_is_a_subcommand_with_its_own_json_flag() {
        let parsed = Args::try_parse_from(["agent-walker", "summary"]).unwrap();
        let Some(Command::Summary(summary)) = parsed.command else {
            panic!("summary did not parse as a subcommand");
        };
        assert!(!summary.json);

        let with_json = Args::try_parse_from(["agent-walker", "summary", "--json"]).unwrap();
        let Some(Command::Summary(json_summary)) = with_json.command else {
            panic!("summary --json did not parse as a subcommand");
        };
        assert!(json_summary.json);
        assert!(!with_json.json);

        assert!(
            Args::try_parse_from(["agent-walker"])
                .unwrap()
                .command
                .is_none()
        );
    }

    #[test]
    fn session_takes_an_id_and_its_own_json_flag() {
        let parsed = Args::try_parse_from(["agent-walker", "session", "abc", "--json"]).unwrap();
        let Some(Command::Session(session)) = parsed.command else {
            panic!("session did not parse as a subcommand");
        };
        assert_eq!(session.id, "abc");
        assert!(session.json);

        Args::try_parse_from(["agent-walker", "session"])
            .expect_err("session without an id should be rejected");
        Args::try_parse_from(["agent-walker", "--json", "session", "abc"])
            .expect_err("the top-level --json should not take a subcommand");
    }

    #[test]
    fn badge_is_a_subcommand_without_flags() {
        let parsed = Args::try_parse_from(["agent-walker", "badge"]).unwrap();
        assert!(matches!(parsed.command, Some(Command::Badge)));
        assert!(!parsed.json);

        let uncached = Args::try_parse_from(["agent-walker", "badge", "--no-cache"]).unwrap();
        assert!(matches!(uncached.command, Some(Command::Badge)));
        assert!(uncached.no_cache);

        for argv in [
            vec!["agent-walker", "badge", "--json"],
            vec!["agent-walker", "badge", "Lion"],
            vec!["agent-walker", "--json", "badge"],
            vec!["agent-walker", "--share=out.png", "badge"],
            vec!["agent-walker", "--render=80", "badge"],
        ] {
            assert!(Args::try_parse_from(&argv).is_err(), "{argv:?}");
        }
    }

    #[test]
    fn summary_stays_clear_of_the_export_flags() {
        for argv in [
            vec!["agent-walker", "--json", "summary"],
            vec!["agent-walker", "--share=out.png", "summary"],
            vec!["agent-walker", "--render=80", "summary"],
            vec!["agent-walker", "summary", "--days", "7"],
            vec!["agent-walker", "--json=summary"],
            vec!["agent-walker", "help"],
        ] {
            assert!(Args::try_parse_from(&argv).is_err(), "{argv:?}");
        }
    }

    #[test]
    fn cache_and_verbose_flags_reach_the_subcommand_after_its_name() {
        let args = Args::try_parse_from(["agent-walker", "summary", "--no-cache", "-v"]).unwrap();
        assert!(args.no_cache);
        assert!(args.verbose);
        // Clap's conflict covers global flags too, so they go after the subcommand.
        Args::try_parse_from(["agent-walker", "--no-cache", "summary"])
            .expect_err("a global flag before the subcommand should be rejected");
    }

    #[test]
    fn json_is_public_and_exclusive() {
        use clap::CommandFactory as _;

        let help = Args::command().render_long_help().to_string();
        assert!(help.contains("--json"));
        assert!(help.contains("--days <N>"));
        Args::try_parse_from(["agent-walker", "--snapshot"])
            .expect_err("--snapshot should be rejected");
        for flag in ["--render", "--share=out.png"] {
            Args::try_parse_from(["agent-walker", "--json", flag])
                .expect_err("--json should not combine with --render or --share");
        }
    }
}
