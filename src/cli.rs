use std::path::PathBuf;

use bytesize::ByteSize;
use clap::{
    builder::{styling::AnsiColor, Styles},
    crate_authors, crate_description, crate_name, crate_version, ArgAction, Parser, ValueEnum,
    ValueHint,
};
use clap_complete::engine::ArgValueCompleter;
use regex::Regex;
use shellexpand::tilde;
use tabled::{settings::Style, Table};
use whoami::username;

use crate::completer::complete_host;

/// The user's ssh config. It may be missing, unlike a file named with --config.
const DEFAULT_CONFIG: &str = "~/.ssh/config";

#[allow(clippy::upper_case_acronyms)]
#[derive(Clone, Debug, Eq, PartialEq, ValueEnum)]
pub enum TableStyle {
    Empty,
    Blank,
    ASCII,
    PSQL,
    Markdown,
    Modern,
    Sharp,
    Extended,
    Dots,
    RST,
    Rounded,
    ASCIIRounded,
    ModernRounded,
}

impl TableStyle {
    pub fn stylize<'a>(&self, table: &'a mut Table) -> &'a mut Table {
        match self {
            Self::Empty => table.with(Style::empty()),
            Self::Blank => table.with(Style::blank()),
            Self::ASCII => table.with(Style::ascii()),
            Self::PSQL => table.with(Style::psql()),
            Self::Markdown => table.with(Style::markdown()),
            Self::Modern => table.with(Style::modern()),
            Self::Sharp => table.with(Style::sharp()),
            Self::Extended => table.with(Style::extended()),
            Self::Dots => table.with(Style::dots()),
            Self::RST => table.with(Style::re_structured_text()),
            Self::Rounded => table.with(Style::rounded()),
            Self::ASCIIRounded => table.with(Style::ascii_rounded()),
            Self::ModernRounded => table.with(Style::modern_rounded()),
        }
    }
}

// Define options struct
#[derive(Debug, Parser)]
#[command(name = crate_name!())]
#[command(version = crate_version!())]
#[command(about = crate_description!())]
#[command(long_about = crate_description!())]
#[command(author = crate_authors!())]
#[command(styles = get_styles())]
pub struct Options {
    /// [user@]host[:port]
    #[arg(
        value_parser = parse_target,
        value_hint = ValueHint::Hostname,
        group = "main_action",
        add = ArgValueCompleter::new(complete_host)
    )]
    pub target: Target,

    /// Read the ssh config file FILE for options
    ///
    /// Per endpoint (target and each ProxyJump hop), sshping resolves:
    /// user/host/port and the first IdentityFile from matching Host config.
    ///
    /// Identity precedence per endpoint:
    /// Host IdentityFile > --identity > default SSH key discovery.
    ///
    /// NOTE: Some options (for example BindAddress) are not supported
    #[arg(
        short = 'f',
        long,
        value_name = "FILE",
        default_value = DEFAULT_CONFIG,
        value_parser = parse_config_path,
        value_hint = ValueHint::FilePath
    )]
    pub config: Option<PathBuf>,

    /// Output format
    ///
    /// NOTE: JSON format will not be written to a file. Redirect the
    /// output to a file if needed
    #[arg(
        short = 'o',
        long,
        value_enum,
        value_name = "FORMAT",
        default_value_t = Format::Table,
        value_hint = ValueHint::Other
    )]
    pub format: Format,

    /// Use identity FILE, i.e., ssh private key file
    ///
    /// Typically ~/.ssh/id_<algo> where <algo> is ed25519, ecdsa, rsa, etc.
    ///
    /// This is used per endpoint only when no Host-specific IdentityFile
    /// exists.
    #[arg(
        short,
        long,
        value_name = "FILE",
        value_parser = parse_local_path,
        value_hint = ValueHint::FilePath
    )]
    pub identity: Option<PathBuf>,

    /// Use password PWD for authentication (not recommended)
    ///
    /// WARNING: Password authentication is not recommended for security reasons
    ///
    /// Please use public key authentication instead where possible
    #[arg(short, long, value_name = "PWD", value_hint = ValueHint::Other)]
    pub password: Option<String>,

    /// Use SSH agent for authentication
    ///
    /// Whether to try keys loaded in ssh-agent first, before all other methods.
    #[arg(
        short = 'A',
        long,
        default_missing_value = "true",
        num_args = 0..=1,
        default_value_t = true
    )]
    pub agent: bool,

    /// Time limit for ssh connection in seconds
    ///
    /// Timeout for all the ssh operations including authentication
    #[arg(
        short = 'T',
        long,
        value_name = "SECONDS",
        default_value_t = 10.0,
        value_parser = parse_seconds,
        allow_negative_numbers = true,
        value_hint = ValueHint::Other
    )]
    pub ssh_timeout: f64,

    /// Run TEST
    ///
    /// Echo test: sends a large number of characters to the remote server
    /// and measures the latency
    ///
    /// Speed test: sends/receives a large file over SFTP
    /// and measures the throughput
    #[arg(
        short,
        long,
        value_enum,
        value_name = "TEST",
        default_value_t = Test::Both,
        value_hint = ValueHint::Other
    )]
    pub run_tests: Test,

    /// Follow the latency on the screen until you quit
    ///
    /// Shows a chart of the latency over time, and its distribution so far.
    /// Press s for a speed test, p to pause, r to start over, and q to quit,
    /// which prints the results as usual
    #[arg(short, long, conflicts_with_all = ["run_tests", "char_count", "echo_timeout"])]
    pub watch: bool,

    /// Number of characters to echo [default: 1000, or as many as fit in 15
    /// seconds]
    ///
    /// The default has no time limit with --legacy
    #[arg(
        short,
        long,
        value_name = "COUNT",
        value_parser = parse_count,
        value_hint = ValueHint::Other
    )]
    pub char_count: Option<usize>,

    /// Use CMD for echo command
    ///
    /// Should capture all following input and discard them safely
    ///
    /// NOTE: This command should not exit immediately
    #[arg(
        short,
        long,
        value_name = "CMD",
        default_value = "cat",
        value_hint = ValueHint::CommandString
    )]
    pub echo_cmd: String,

    /// Time limit for echo test in seconds
    ///
    /// Early termination of the echo test if exceeding this time limit
    #[arg(
        short = 't',
        long,
        value_name = "SECONDS",
        value_parser = parse_seconds,
        allow_negative_numbers = true,
        value_hint = ValueHint::Other
    )]
    pub echo_timeout: Option<f64>,

    /// File SIZE for speed test
    ///
    /// Not recommended to use very small sizes for accurate results
    ///
    /// Examples of possible value: 1.5K(B), 3Mi(B), 0.1Ki(B), 500(B)
    #[arg(
        short,
        long,
        default_value = "8.0MB",
        value_parser = parse_file_size,
        value_hint = ValueHint::Other
    )]
    pub size: u64,

    /// Chunk SIZE for splitting file in speed test
    ///
    /// Each request carries one chunk. Larger values are cut to 32KiB, the
    /// most that every SFTP server takes, and smaller ones cost throughput
    ///
    /// Examples of possible value: 1.5K(B), 3Mi(B), 0.1Ki(B), 500(B)
    #[arg(
        short = 'u',
        long,
        default_value = "32KiB",
        value_parser = parse_file_size,
        value_hint = ValueHint::Other
    )]
    pub chunk_size: u64,

    /// Remote FILE path for speed tests
    ///
    /// The file will be created on the remote server for the speed test
    ///
    /// NOTE: This file will not be deleted after the test,
    /// so it is recommended to be in /tmp
    #[arg(
        short = 'z',
        long,
        value_name = "FILE",
        default_value = "/tmp/sshping-test.tmp",
        value_hint = ValueHint::FilePath
    )]
    pub remote_file: PathBuf,

    /// Table style for output [default: rounded, or ascii with --legacy]
    ///
    /// See https://github.com/zhiburt/tabled?tab=readme-ov-file#styles
    /// for examples
    #[arg(
        short = 'b',
        long,
        value_enum,
        value_name = "STYLE",
        value_hint = ValueHint::Other
    )]
    pub table_style: Option<TableStyle>,

    /// Specify delimiters to use (or None for not using) in big numbers
    ///
    /// Used to separate digits in big numbers for better readability
    ///
    /// This option only matters for exact numbers, see --raw
    ///
    /// Examples of possible value: ",", " ", "_", None
    // The full path keeps clap from reading this Option as "may be left out".
    #[arg(
        short,
        long,
        default_value = ",",
        value_parser = parse_delimiter,
        value_hint = ValueHint::Other
    )]
    pub delimiter: std::option::Option<char>,

    /// Show exact numbers of nanoseconds and bytes in the table
    #[arg(long, conflicts_with = "human_readable")]
    pub raw: bool,

    /// Use human-friendly units, which is the default except with --legacy
    ///
    /// Examples: 1.5 MB/s, 1s 259ms
    #[arg(short = 'H', long)]
    pub human_readable: bool,

    /// Print the results as sshping 0.5 did
    ///
    /// For scripts that rely on the table or the JSON output of that version.
    /// Defaults to exact numbers and an ascii table, as it did
    #[arg(long)]
    pub legacy: bool,

    /// Wait for keyboard input before exiting
    #[arg(short, long)]
    pub key_wait: bool,

    /// Show verbose output, use multiple for more noise
    ///
    /// -v: Show warnings
    ///
    /// -vv: Show info messages
    ///
    /// -vvv: Show debug messages
    ///
    /// -vvvv: Show trace messages
    #[arg(short, long, action = ArgAction::Count)]
    pub verbose: u8,
}

impl Options {
    pub fn echo_count(&self) -> usize {
        self.char_count.unwrap_or(1000)
    }

    /// How long the echo test may take, in seconds. Whoever asks for a number
    /// of echoes gets them all, unless they set a limit as well.
    pub fn echo_limit(&self) -> Option<f64> {
        let default = self.char_count.is_none() && !self.legacy;
        self.echo_timeout.or_else(|| default.then_some(15.0))
    }
}

#[derive(Clone, Debug, Eq, PartialEq, ValueEnum)]
pub enum Test {
    /// Run echo test
    Echo,
    /// Run speed test
    Speed,
    /// Run both echo and speed tests
    Both,
}

#[derive(Clone, Debug)]
pub struct Target {
    pub user: String,
    pub host: String,
    pub port: u16,
}

#[derive(Clone, Debug, Eq, PartialEq, ValueEnum)]
pub enum Format {
    /// Table in console
    Table,
    /// JSON format
    Json,
}

fn parse_target(s: &str) -> Result<Target, String> {
    let pat = Regex::new(r"^(?:([a-zA-Z0-9_.-]+)@)?([a-zA-Z0-9_.-]+)(?::(\d+))?$").unwrap();
    if let Some(cap) = pat.captures(s) {
        let user = cap
            .get(1)
            .map_or_else(username, |m| Ok(m.as_str().to_string()))
            .map_err(|e| format!("Error: {e}"))?;
        let host = cap.get(2).unwrap().as_str().to_string();
        let port = cap.get(3).map_or(Ok(22), |m| {
            m.as_str()
                .parse()
                .map_err(|e| format!("Invalid port '{}': {e}", m.as_str()))
        })?;
        Ok(Target { user, host, port })
    } else {
        Err("Invalid target format. Must be [user@]host[:port]".to_string())
    }
}

fn parse_local_path(s: &str) -> Result<PathBuf, String> {
    match PathBuf::from(tilde(s).to_string()) {
        path if !path.exists() => Ok(path),
        path => path
            .canonicalize()
            .map_err(|e| format!("Failed to parse path '{}': {e}", path.display())),
    }
}

fn parse_config_path(s: &str) -> Result<PathBuf, String> {
    let path = parse_local_path(s)?;
    if s != DEFAULT_CONFIG && !path.exists() {
        return Err("no such file".to_string());
    }
    Ok(path)
}

fn parse_file_size(s: &str) -> Result<u64, String> {
    match s.parse::<ByteSize>() {
        Ok(ByteSize(0)) => Err("must be at least 1 byte".to_string()),
        Ok(ByteSize(size)) => Ok(size),
        Err(e) => Err(format!("Invalid file size '{s}': {e}")),
    }
}

fn parse_count(s: &str) -> Result<usize, String> {
    match s.parse() {
        Ok(0) => Err("must be at least 1".to_string()),
        Ok(count) => Ok(count),
        Err(_) => Err("not a whole number".to_string()),
    }
}

/// Longest time limit accepted, about 11 days. Anything up to this is safe to
/// turn into a `Duration` and to add to an `Instant`.
const MAX_SECONDS: f64 = 1e6;

fn parse_seconds(s: &str) -> Result<f64, String> {
    match s.parse::<f64>() {
        Ok(seconds) if seconds > 0.0 && seconds <= MAX_SECONDS => Ok(seconds),
        Ok(_) => Err(format!("must be more than 0 and at most {MAX_SECONDS}")),
        Err(_) => Err("not a number of seconds".to_string()),
    }
}

fn parse_delimiter(s: &str) -> Result<Option<char>, String> {
    if s.is_empty() || s.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    s.parse()
        .map(Some)
        .map_err(|_| "must be a single character, or None".to_string())
}

const fn get_styles() -> Styles {
    Styles::styled()
        .header(AnsiColor::Green.on_default().bold())
        .usage(AnsiColor::Green.on_default().bold())
        .literal(AnsiColor::Cyan.on_default().bold())
        .placeholder(AnsiColor::Blue.on_default())
        .error(AnsiColor::Red.on_default().bold())
        .valid(AnsiColor::Green.on_default().bold())
        .invalid(AnsiColor::Yellow.on_default().bold())
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::{
        parse_config_path, parse_count, parse_delimiter, parse_file_size, parse_local_path,
        parse_seconds, parse_target, Options,
    };

    #[test]
    fn parse_target_rejects_out_of_range_port() {
        let result = parse_target("user@localhost:70000");
        assert!(result.is_err());
    }

    #[test]
    fn parse_config_path_only_excuses_the_default() {
        assert!(parse_config_path("/tmp/sshping-path-does-not-exist").is_err());
        // Whether or not it exists where the tests run.
        assert!(parse_config_path(super::DEFAULT_CONFIG).is_ok());
    }

    #[test]
    fn parse_file_size_rejects_invalid_input() {
        let result = parse_file_size("not-a-size");
        assert!(result.is_err());
    }

    #[test]
    fn parse_file_size_rejects_zero() {
        assert!(parse_file_size("0").is_err());
        assert_eq!(parse_file_size("1.5KB"), Ok(1500));
    }

    #[test]
    fn only_the_default_echo_test_has_a_limit() {
        let limit = |args: &str| {
            let args = ["sshping", "host"]
                .into_iter()
                .chain(args.split_whitespace());
            Options::parse_from(args).echo_limit()
        };
        assert_eq!(limit(""), Some(15.0));
        assert_eq!(limit("-c 1000"), None);
        assert_eq!(limit("-c 1000 -t 3"), Some(3.0));
        assert_eq!(limit("--legacy"), None);
    }

    #[test]
    fn parse_count_rejects_zero() {
        assert!(parse_count("0").is_err());
        assert_eq!(parse_count("1"), Ok(1));
    }

    #[test]
    fn parse_seconds_rejects_what_a_duration_cannot_hold() {
        for seconds in ["0", "-1", "NaN", "inf", "1e19", "soon"] {
            assert!(parse_seconds(seconds).is_err(), "{seconds}");
        }
        assert_eq!(parse_seconds("0.5"), Ok(0.5));
    }

    #[test]
    fn parse_delimiter_accepts_one_character_or_none() {
        assert_eq!(parse_delimiter("_"), Ok(Some('_')));
        assert_eq!(parse_delimiter("None"), Ok(None));
        assert_eq!(parse_delimiter("none"), Ok(None));
        assert_eq!(parse_delimiter(""), Ok(None));
        assert!(parse_delimiter("ab").is_err());
    }

    #[test]
    fn parse_local_path_allows_non_existing_path() {
        let result = parse_local_path("/tmp/sshping-path-does-not-exist");
        assert!(result.is_ok());
    }
}
