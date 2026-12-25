use std::{
    fmt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use log::{debug, error};
use russh::client::{self, DisconnectReason};
use russh_config::{parse, Config};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};

use crate::{
    auth::{authenticate_all, Prompter},
    cli::Options,
};

type Result<T> = std::result::Result<T, ClientError>;

pub struct SshHandler;

impl client::Handler for SshHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _server_public_key_or_cert: &russh::keys::PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        Ok(true)
    }

    async fn disconnected(
        &mut self,
        reason: DisconnectReason<Self::Error>,
    ) -> std::result::Result<(), Self::Error> {
        match reason {
            DisconnectReason::ReceivedDisconnect(info) => {
                error!("The server closed the connection: {}", info.message);
                Ok(())
            }
            DisconnectReason::Error(e) => Err(e),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    TargetHostConfig,
    ProxyHostConfig,
    CliIdentity,
    JumpSpec,
    TargetDefault,
    InheritedDefault,
    Fallback,
}

impl Source {
    const fn as_str(self) -> &'static str {
        match self {
            Self::TargetHostConfig => "target host config",
            Self::ProxyHostConfig => "proxy host config",
            Self::CliIdentity => "cli identity",
            Self::JumpSpec => "jump spec",
            Self::TargetDefault => "target/default",
            Self::InheritedDefault => "inherited/default",
            Self::Fallback => "fallback",
        }
    }
}

#[derive(Clone, Debug)]
pub struct AuthSpec {
    pub user: String,
    pub identity: Option<PathBuf>,
    pub use_agent: bool,
    pub user_source: Source,
    pub identity_source: Source,
}

#[derive(Clone, Debug)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
    pub auth: AuthSpec,
}

impl Endpoint {
    fn unreachable(&self, reason: &dyn fmt::Display) -> ClientError {
        ClientError::Connect {
            host: self.host.clone(),
            source: reason.to_string(),
        }
    }

    async fn authenticate(
        &self,
        mut session: client::Handle<SshHandler>,
        password: Option<&str>,
        timeout: f64,
        prompter: &mut Prompter,
    ) -> Result<client::Handle<SshHandler>> {
        debug!(
            "Credentials for {}@{}:{} => user source: {}, identity source: {}",
            self.auth.user,
            self.host,
            self.port,
            self.auth.user_source.as_str(),
            self.auth.identity_source.as_str()
        );
        authenticate_all(&mut session, self, password, timeout, prompter)
            .await
            .map_err(|e| ClientError::Auth(e.to_string()))?;
        Ok(session)
    }
}

#[derive(Clone, Debug)]
pub enum Route {
    Direct,
    /// Through the command in the section of the target, as looked up by the
    /// name that was asked for, not by its HostName.
    ProxyCommand(Box<Config>),
    ProxyJump(Vec<Endpoint>),
}

#[derive(Clone, Debug)]
pub struct ConnectionPlan {
    pub target: Endpoint,
    pub route: Route,
}

#[derive(Debug)]
pub enum ClientError {
    ConfigParse {
        context: &'static str,
        source: String,
    },
    InvalidProxyJump(String),
    Connect {
        host: String,
        source: String,
    },
    Timeout(String),
    Auth(String),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConfigParse { context, source } => {
                write!(f, "Failed to parse {context}: {source}")
            }
            Self::InvalidProxyJump(msg) => write!(f, "{msg}"),
            Self::Connect { host, source } => {
                write!(f, "Failed to connect to {host}: {source}")
            }
            Self::Timeout(host) => write!(f, "Connection timeout when connecting to {host}"),
            Self::Auth(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for ClientError {}

#[derive(Clone, Debug)]
struct JumpSpec {
    user: Option<String>,
    host: String,
    port: Option<u16>,
}

pub fn build_connection_plan(opts: &mut Options) -> Result<ConnectionPlan> {
    let cli_identity = opts.identity.clone();
    let mut proxy_jump = None;
    let mut proxy_command = None;
    let mut target_user_source = Source::TargetDefault;
    let mut target_identity_from_config = None;

    if let Some(ssh_config) = &opts.config
        && ssh_config.exists()
    {
        debug!("SSH Config: {:?}", ssh_config);
        let mut config =
            parse_ssh_config_path(ssh_config, opts.target.host.as_str()).map_err(|e| {
                ClientError::ConfigParse {
                    context: "configuration",
                    source: e.to_string(),
                }
            })?;
        if !config.host().is_empty() {
            opts.target.host = config.host().to_string();
        }
        if let Some(user) = &config.host_config.user {
            opts.target.user.clone_from(user);
            target_user_source = Source::TargetHostConfig;
        }
        if let Some(port) = config.host_config.port {
            opts.target.port = port;
        }
        target_identity_from_config = config
            .host_config
            .identity_file
            .as_ref()
            .and_then(|files| files.first().cloned());
        proxy_jump = config.host_config.proxy_jump.clone();
        if config.host_config.proxy_command.is_some() {
            // For %r and %p, which may also come from the command line
            config.host_config.user = Some(opts.target.user.clone());
            config.host_config.port = Some(opts.target.port);
            proxy_command = Some(Box::new(config));
        }
    }

    let target_identity = resolve_identity(
        target_identity_from_config,
        cli_identity.as_ref(),
        Source::TargetHostConfig,
    );
    let target = Endpoint {
        host: opts.target.host.clone(),
        port: opts.target.port,
        auth: AuthSpec {
            user: opts.target.user.clone(),
            identity: target_identity.0,
            use_agent: opts.agent,
            identity_source: target_identity.1,
            user_source: target_user_source,
        },
    };

    let route = build_route(
        proxy_jump.as_deref(),
        proxy_command,
        opts.config.as_deref(),
        &target.auth.user,
        cli_identity.as_ref(),
        opts.agent,
    )?;

    Ok(ConnectionPlan { target, route })
}

fn build_route(
    proxy_jump: Option<&str>,
    proxy_command: Option<Box<Config>>,
    ssh_config: Option<&Path>,
    default_user: &str,
    cli_identity: Option<&PathBuf>,
    use_agent: bool,
) -> Result<Route> {
    if let Some(proxy_jump) = proxy_jump {
        let hops = parse_proxy_jump(proxy_jump)?
            .into_iter()
            .map(|spec| {
                resolve_jump_endpoint(&spec, ssh_config, default_user, cli_identity, use_agent)
            })
            .collect::<Result<Vec<_>>>()?;
        return Ok(if hops.is_empty() {
            Route::Direct
        } else {
            Route::ProxyJump(hops)
        });
    }
    Ok(proxy_command.map_or(Route::Direct, Route::ProxyCommand))
}

/// How long each part of connecting took, without the time spent typing.
#[derive(Clone, Copy, Debug)]
pub struct ConnectTime {
    pub total: Duration,
    /// Everything up to the last jump host being ready.
    pub jump_hosts: Option<Duration>,
    /// How the port of the target was reached: tcp, proxy, or tunnel.
    pub route: &'static str,
    pub transport: Duration,
    pub key_exchange: Duration,
    pub auth: Duration,
}

pub struct Connection {
    pub session: client::Handle<SshHandler>,
    pub time: ConnectTime,
}

pub async fn connect_plan(
    plan: &ConnectionPlan,
    timeout: f64,
    password: Option<&str>,
    prompter: &mut Prompter,
) -> Result<Connection> {
    let start = Instant::now();
    let mut jump_hosts = None;
    let mut transport = match &plan.route {
        Route::ProxyCommand(config) => Transport::ProxyCommand(config),
        Route::Direct | Route::ProxyJump(_) => Transport::Direct,
    };
    if let Route::ProxyJump(hops) = &plan.route {
        for hop in hops {
            let hop = connect_hop(transport, hop, timeout, password, prompter).await?;
            transport = Transport::Jump(hop.session);
        }
        jump_hosts = Some(start.elapsed() - prompter.waited);
    }
    let target = connect_hop(transport, &plan.target, timeout, password, prompter).await?;
    Ok(Connection {
        session: target.session,
        time: ConnectTime {
            total: start.elapsed() - prompter.waited,
            jump_hosts,
            ..target.time
        },
    })
}

/// Connects and logs in to one host.
async fn connect_hop(
    transport: Transport<'_>,
    endpoint: &Endpoint,
    timeout: f64,
    password: Option<&str>,
    prompter: &mut Prompter,
) -> Result<Connection> {
    let limit = Duration::from_secs_f64(timeout);
    let route = transport.name();
    let status = |step: &str| {
        prompter
            .status
            .set_message(format!("{step} {}", endpoint.host))
    };
    status("connecting to");
    let start = Instant::now();
    let stream = tokio::time::timeout(limit, transport.reach(endpoint))
        .await
        .map_err(|_| ClientError::Timeout(endpoint.host.clone()))??;
    let reached = start.elapsed();

    status("exchanging keys with");
    let left = limit.saturating_sub(reached);
    let handshake = client::connect_stream(client_config(timeout), stream, SshHandler);
    let session = tokio::time::timeout(left, handshake)
        .await
        .map_err(|_| ClientError::Timeout(endpoint.host.clone()))?
        .map_err(|e| endpoint.unreachable(&e))?;
    let exchanged = start.elapsed();

    status("logging in to");
    let waited = prompter.waited;
    let session = endpoint
        .authenticate(session, password, timeout, prompter)
        .await?;
    let total = start.elapsed() - (prompter.waited - waited);
    Ok(Connection {
        session,
        time: ConnectTime {
            total,
            jump_hosts: None,
            route,
            transport: reached,
            key_exchange: exchanged - reached,
            auth: total - exchanged,
        },
    })
}

pub fn resolve_identity(
    host_config_identity: Option<PathBuf>,
    cli_identity: Option<&PathBuf>,
    host_config_source: Source,
) -> (Option<PathBuf>, Source) {
    host_config_identity.map_or_else(
        || {
            cli_identity.map_or((None, Source::Fallback), |identity| {
                (Some(identity.clone()), Source::CliIdentity)
            })
        },
        |identity| (Some(identity), host_config_source),
    )
}

pub fn resolve_user(
    host_config_user: Option<String>,
    inherited_user: &str,
    explicit_user: Option<&str>,
    host_config_source: Source,
    explicit_source: Source,
) -> (String, Source) {
    explicit_user.map_or_else(
        || {
            host_config_user.map_or_else(
                || (inherited_user.to_string(), Source::InheritedDefault),
                |user| (user, host_config_source),
            )
        },
        |user| (user.to_string(), explicit_source),
    )
}

fn resolve_jump_endpoint(
    spec: &JumpSpec,
    ssh_config: Option<&Path>,
    default_user: &str,
    cli_identity: Option<&PathBuf>,
    use_agent: bool,
) -> Result<Endpoint> {
    let mut host = spec.host.clone();
    let mut host_config_user = None;
    let mut port = 22;

    let host_config_identity = if let Some(ssh_config) = ssh_config
        && ssh_config.exists()
    {
        let config = parse_ssh_config_path(ssh_config, spec.host.as_str()).map_err(|e| {
            ClientError::ConfigParse {
                context: "jump host configuration",
                source: e.to_string(),
            }
        })?;
        if !config.host().is_empty() {
            host = config.host().to_string();
        }
        host_config_user = config.host_config.user.clone();
        port = config.port();

        config
            .host_config
            .identity_file
            .and_then(|files| files.first().cloned())
    } else {
        None
    };

    let (user, user_source) = resolve_user(
        host_config_user,
        default_user,
        spec.user.as_deref(),
        Source::ProxyHostConfig,
        Source::JumpSpec,
    );
    if let Some(spec_port) = spec.port {
        port = spec_port;
    }
    let (identity, identity_source) =
        resolve_identity(host_config_identity, cli_identity, Source::ProxyHostConfig);
    Ok(Endpoint {
        host,
        port,
        auth: AuthSpec {
            user,
            identity,
            use_agent,
            user_source,
            identity_source,
        },
    })
}

fn parse_proxy_jump(proxy_jump: &str) -> Result<Vec<JumpSpec>> {
    proxy_jump
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty() && !item.eq_ignore_ascii_case("none"))
        .map(|item| {
            let (user, host_port) = if let Some((user, host_port)) = item.rsplit_once('@') {
                if user.is_empty() {
                    return Err(ClientError::InvalidProxyJump(format!(
                        "Invalid ProxyJump user in target: {item}"
                    )));
                }
                (Some(user.to_string()), host_port)
            } else {
                (None, item)
            };
            let (host, port) = if host_port.starts_with('[') {
                let close = host_port.find(']').ok_or_else(|| {
                    ClientError::InvalidProxyJump(format!(
                        "Invalid bracketed ProxyJump host: {item}"
                    ))
                })?;
                let rest = &host_port[close + 1..];
                let port = if rest.is_empty() {
                    None
                } else if let Some(port_str) = rest.strip_prefix(':') {
                    Some(port_str.parse::<u16>().map_err(|e| {
                        ClientError::InvalidProxyJump(format!(
                            "Invalid ProxyJump port in {item}: {e}"
                        ))
                    })?)
                } else {
                    return Err(ClientError::InvalidProxyJump(format!(
                        "Invalid ProxyJump host/port format: {item}"
                    )));
                };
                (host_port[1..close].to_string(), port)
            } else if host_port.matches(':').count() > 1 {
                (host_port.to_string(), None)
            } else if let Some((host, port)) = host_port.rsplit_once(':') {
                let port = port.parse::<u16>().map_err(|e| {
                    ClientError::InvalidProxyJump(format!("Invalid ProxyJump port in {item}: {e}"))
                })?;
                (host.to_string(), Some(port))
            } else {
                (host_port.to_string(), None)
            };
            if host.is_empty() {
                return Err(ClientError::InvalidProxyJump(format!(
                    "Invalid ProxyJump host: {item}"
                )));
            }
            Ok(JumpSpec { user, host, port })
        })
        .collect()
}

/// How to get to the port of a host.
enum Transport<'a> {
    Direct,
    ProxyCommand(&'a Config),
    /// Through the host that this session is connected to.
    Jump(client::Handle<SshHandler>),
}

trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

impl Transport<'_> {
    const fn name(&self) -> &'static str {
        match self {
            Self::Direct => "tcp",
            Self::ProxyCommand(_) => "proxy",
            Self::Jump(_) => "tunnel",
        }
    }

    async fn reach(self, endpoint: &Endpoint) -> Result<Box<dyn Stream>> {
        Ok(match self {
            Self::Direct => Box::new(
                TcpStream::connect((endpoint.host.as_str(), endpoint.port))
                    .await
                    .map_err(|e| endpoint.unreachable(&e))?,
            ),
            Self::ProxyCommand(config) => Box::new(config.stream().await.map_err(|e| {
                endpoint.unreachable(&format!("Failed to run the ProxyCommand: {e}"))
            })?),
            Self::Jump(session) => Box::new(
                session
                    .channel_open_direct_tcpip(
                        endpoint.host.clone(),
                        endpoint.port.into(),
                        "127.0.0.1",
                        0,
                    )
                    .await
                    .map_err(|e| {
                        endpoint.unreachable(&format!("The jump host could not open a tunnel: {e}"))
                    })?
                    .into_stream(),
            ),
        })
    }
}

fn parse_ssh_config_path(
    path: &Path,
    host: &str,
) -> std::result::Result<Config, russh_config::Error> {
    let contents = expand_ssh_config(path, &mut Vec::new())?;
    parse_ssh_config(&contents, host)
}

fn expand_ssh_config(path: &Path, include_stack: &mut Vec<PathBuf>) -> std::io::Result<String> {
    let canonical_path = std::fs::canonicalize(path)?;
    if include_stack.contains(&canonical_path) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("cyclic SSH config Include: {}", path.display()),
        ));
    }

    include_stack.push(canonical_path);
    let contents = std::fs::read_to_string(path)?;
    let mut expanded = String::new();

    for line in contents.lines() {
        if let Some(value) = include_value(line) {
            let base = path.parent().unwrap_or_else(|| Path::new("."));
            for include in include_paths(value, base)? {
                expanded.push_str(&expand_ssh_config(&include, include_stack)?);
            }
        } else {
            expanded.push_str(line);
            expanded.push('\n');
        }
    }

    include_stack.pop();
    Ok(expanded)
}

fn include_value(line: &str) -> Option<&str> {
    let line = line.trim();
    let (keyword, value) = line
        .split_once(char::is_whitespace)
        .or_else(|| line.split_once('='))?;
    keyword
        .eq_ignore_ascii_case("include")
        .then_some(value.trim_start_matches([' ', '\t', '=']))
}

fn include_paths(value: &str, base: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    let mut token = String::new();
    let mut quote = false;
    let mut escaped = false;

    for character in value.chars() {
        if escaped {
            token.push(character);
            escaped = false;
        } else if character == '\\' && quote {
            escaped = true;
        } else if character == '"' {
            quote = !quote;
        } else if character == '#' && !quote {
            break;
        } else if character.is_whitespace() && !quote {
            if !token.is_empty() {
                paths.push(std::mem::take(&mut token));
            }
        } else {
            token.push(character);
        }
    }
    if !token.is_empty() {
        paths.push(token);
    }

    let mut matches = Vec::new();
    for path in paths {
        let expanded = shellexpand::full(&path).map_err(|error| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, error.to_string())
        })?;
        let mut pattern = PathBuf::from(expanded.as_ref());
        if !pattern.is_absolute() {
            pattern = base.join(pattern);
        }
        let pattern = pattern.to_string_lossy().into_owned();
        let paths = glob::glob(&pattern).map_err(|error| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, error.to_string())
        })?;
        let mut expanded_paths = Vec::new();
        for path in paths {
            expanded_paths.push(path?);
        }
        expanded_paths.sort();
        matches.extend(expanded_paths);
    }
    Ok(matches)
}

/// Temporary work-around for unsupported keywords parsing.
/// This will ignore any `Match` directives so it may not be ideal,
/// but may help some users if the content in `Match` doesn't affect the ssh.
fn parse_ssh_config(
    contents: &str,
    host: &str,
) -> std::result::Result<Config, russh_config::Error> {
    // russh-config doesn't recognize Match. Turn it into a nonmatching Host
    // section so its directives are isolated from real Host sections.
    let contents = contents
        .lines()
        .map(|line| {
            if line
                .split_whitespace()
                .next()
                .is_some_and(|keyword| keyword.eq_ignore_ascii_case("match"))
            {
                "Host !*"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    parse(&contents, host)
}

/// How much the server may send ahead. russh only tops this up once half of it
/// is used, so it takes twice OpenSSH's 2 MiB to keep as much under way.
const RECEIVE_WINDOW: u32 = 4 * 1024 * 1024;

/// How long OpenSSH's server waits for a login by default, and so how long
/// there is to type a password.
const LOGIN_GRACE: Duration = Duration::from_secs(120);

fn client_config(timeout: f64) -> Arc<client::Config> {
    let mut config = client::Config::default();
    // Only a backstop: the login and the tests limit each of their steps to
    // the timeout themselves, except for the time spent typing.
    config.inactivity_timeout = Some(Duration::from_secs_f64(timeout).max(LOGIN_GRACE));
    // Keeps a connection alive that waits, like a paused --watch.
    config.keepalive_interval = Some(LOGIN_GRACE / 4);
    config.window_size = RECEIVE_WINDOW;
    Arc::new(config)
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf, time::SystemTime};

    use clap::Parser;

    use super::{
        build_connection_plan, parse_proxy_jump, parse_ssh_config, parse_ssh_config_path,
        resolve_identity, resolve_user, Options, Route, Source,
    };

    #[test]
    fn match_sections_do_not_break_or_mutate_host_config() {
        let config = parse_ssh_config(
            "Match host * exec \"gpg-connect-agent UPDATESTARTUPTTY /bye\"\n\
             Host my-server\n\
             User alice\n\
             Match host *.internal\n\
             User bob\n\
             Host other-server\n\
             User other",
            "my-server",
        )
        .unwrap();

        assert_eq!(config.host_config.user.as_deref(), Some("alice"));
    }

    #[test]
    fn include_expands_relative_globs_in_lexical_order() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("sshping-include-{}-{unique}", std::process::id()));
        let fragments = directory.join("fragments");
        fs::create_dir_all(&fragments).unwrap();
        fs::write(
            fragments.join("10-host.conf"),
            "Match host * exec \"true\"\nHost sample\nUser included\n",
        )
        .unwrap();
        fs::write(fragments.join("20-host.conf"), "Host sample\nUser later\n").unwrap();
        fs::write(
            directory.join("config"),
            "Include fragments/*.conf\nHost sample\nUser fallback\n",
        )
        .unwrap();

        let config = parse_ssh_config_path(&directory.join("config"), "sample").unwrap();
        assert_eq!(config.host_config.user.as_deref(), Some("included"));

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn proxy_command_applies_to_an_alias() {
        let path = std::env::temp_dir().join(format!("sshping-proxy-{}", std::process::id()));
        fs::write(
            &path,
            "Host alias\nHostName 192.0.2.1\nProxyCommand nc %h %p\n",
        )
        .unwrap();
        let config = path.to_str().unwrap();
        let mut opts = Options::parse_from(["sshping", "-f", config, "alias:2200"]);
        let plan = build_connection_plan(&mut opts);
        fs::remove_file(&path).unwrap();

        let Route::ProxyCommand(config) = plan.unwrap().route else {
            panic!("ProxyCommand ignored");
        };
        assert_eq!((config.host(), config.port()), ("192.0.2.1", 2200));
    }

    #[test]
    fn identity_prefers_host_config_then_cli_then_fallback() {
        let host_cfg = PathBuf::from("/tmp/proxy_key");
        let cli = PathBuf::from("/tmp/cli_key");

        let (identity, source) =
            resolve_identity(Some(host_cfg.clone()), Some(&cli), Source::ProxyHostConfig);
        assert_eq!(identity, Some(host_cfg));
        assert_eq!(source, Source::ProxyHostConfig);

        let (identity, source) = resolve_identity(None, Some(&cli), Source::ProxyHostConfig);
        assert_eq!(identity, Some(cli));
        assert_eq!(source, Source::CliIdentity);

        let (identity, source) = resolve_identity(None, None, Source::ProxyHostConfig);
        assert_eq!(identity, None);
        assert_eq!(source, Source::Fallback);
    }

    #[test]
    fn user_prefers_explicit_then_host_config_then_inherited() {
        let (user, source) = resolve_user(
            Some("cfg-user".to_string()),
            "default-user",
            Some("jump-user"),
            Source::ProxyHostConfig,
            Source::JumpSpec,
        );
        assert_eq!(user, "jump-user");
        assert_eq!(source, Source::JumpSpec);

        let (user, source) = resolve_user(
            Some("cfg-user".to_string()),
            "default-user",
            None,
            Source::ProxyHostConfig,
            Source::JumpSpec,
        );
        assert_eq!(user, "cfg-user");
        assert_eq!(source, Source::ProxyHostConfig);

        let (user, source) = resolve_user(
            None,
            "default-user",
            None,
            Source::ProxyHostConfig,
            Source::JumpSpec,
        );
        assert_eq!(user, "default-user");
        assert_eq!(source, Source::InheritedDefault);
    }

    #[test]
    fn proxy_jump_parses_ipv6_and_port_forms() {
        let parsed = parse_proxy_jump("[::1]:2222,fe80::1,jump.example:2200").unwrap();
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].host, "::1");
        assert_eq!(parsed[0].port, Some(2222));
        assert_eq!(parsed[1].host, "fe80::1");
        assert_eq!(parsed[1].port, None);
        assert_eq!(parsed[2].host, "jump.example");
        assert_eq!(parsed[2].port, Some(2200));
    }
}
