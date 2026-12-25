use std::{
    env, fmt,
    future::Future,
    io::{self, IsTerminal},
    iter,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use indicatif::ProgressBar;
use log::{debug, info, warn};
use russh::{
    client::{self, AuthResult},
    keys::{
        self, agent::client::AgentClient, decode_secret_key, Algorithm, HashAlg, PrivateKey,
        PrivateKeyWithHashAlg,
    },
    MethodKind, MethodSet,
};

use crate::client::Endpoint;

/// Why one way to log in did not work.
#[derive(Debug)]
enum Failure {
    /// The server turned it down, or with `partial`, wants another one as well.
    Rejected {
        partial: bool,
        accepted: MethodSet,
    },
    Disconnected,
    Timeout(f64),
    Other(String),
}

impl Failure {
    fn other(reason: impl fmt::Display) -> Self {
        Self::Other(reason.to_string())
    }

    fn wrong_passphrase(reason: impl fmt::Display) -> Self {
        Self::Other(format!("wrong passphrase? ({reason})"))
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected { partial: false, .. } => write!(f, "rejected by the server"),
            Self::Rejected { partial: true, .. } => {
                write!(f, "accepted, but the server wants more than that")
            }
            Self::Disconnected => write!(f, "the server closed the connection"),
            Self::Timeout(timeout) => write!(f, "no answer within {timeout} seconds"),
            Self::Other(reason) => write!(f, "{reason}"),
        }
    }
}

/// Everything that was tried to log in, and why it did not work.
#[derive(Debug)]
pub struct AuthError {
    login: String,
    failures: Vec<(String, Failure)>,
}

impl AuthError {
    fn add(&mut self, method: String, failure: Failure) {
        warn!("{method}: {failure}");
        self.failures.push((method, failure));
    }

    /// What the server last said it accepts, unless it has hung up since.
    fn accepted(&self) -> Option<&MethodSet> {
        self.failures
            .iter()
            .rev()
            .take_while(|(_, failure)| !matches!(failure, Failure::Disconnected))
            .find_map(|(_, failure)| match failure {
                Failure::Rejected { accepted, .. } => Some(accepted),
                _ => None,
            })
    }
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "All authentication methods failed for {}", self.login)?;
        if self.failures.is_empty() {
            write!(f, "\n  there was no key or password to try")?;
        }
        for (method, failure) in &self.failures {
            write!(f, "\n  {method}: {failure}")?;
        }
        if let Some(accepted) = self.accepted() {
            let methods: Vec<&str> = accepted.iter().map(Into::into).collect();
            write!(f, "\n  the server still accepts: {}", methods.join(", "))?;
        }
        Ok(())
    }
}

impl std::error::Error for AuthError {}

/// Waits for the server's answer to a login request.
async fn answer<E: fmt::Display>(
    timeout: f64,
    request: impl Future<Output = Result<AuthResult, E>>,
) -> Result<(), Failure> {
    let result = tokio::time::timeout(Duration::from_secs_f64(timeout), request)
        .await
        .map_err(|_| Failure::Timeout(timeout))?
        .map_err(Failure::other)?;
    match result {
        AuthResult::Success => Ok(()),
        // This is how russh reports that there was no answer.
        AuthResult::Failure {
            remaining_methods, ..
        } if remaining_methods.is_empty() => Err(Failure::Disconnected),
        AuthResult::Failure {
            remaining_methods,
            partial_success,
        } => Err(Failure::Rejected {
            partial: partial_success,
            accepted: remaining_methods,
        }),
    }
}

/// Asks for passphrases and passwords.
pub struct Prompter {
    /// Shows what is going on, but not while the user types.
    pub status: ProgressBar,
    /// How long the answers took, which says nothing about the connection.
    pub waited: Duration,
}

impl Prompter {
    pub const fn new(status: ProgressBar) -> Self {
        let waited = Duration::ZERO;
        Self { status, waited }
    }

    /// Asks a question without showing the answer. There is no answer if nobody
    /// is at a terminal, or if it was left empty.
    fn ask(&mut self, question: &str) -> Option<String> {
        if !io::stdin().is_terminal() {
            return None;
        }
        let start = Instant::now();
        let answer = self.status.suspend(|| {
            eprint!("{question}");
            rpassword::read_password()
        });
        self.waited += start.elapsed();
        answer.ok().filter(|answer| !answer.is_empty())
    }
}

/// Reads a private key, asking for its passphrase if there is no `password`.
fn load_key(
    path: &Path,
    password: Option<&str>,
    prompter: &mut Prompter,
) -> Result<PrivateKey, Failure> {
    let content = std::fs::read_to_string(path).map_err(Failure::other)?;
    match decode_secret_key(&content, password) {
        Ok(key) => Ok(key),
        // Without a key in it, there is no passphrase to ask for.
        Err(keys::Error::CouldNotReadKey) => Err(Failure::other("not a private key")),
        Err(e) if password.is_some() => Err(Failure::wrong_passphrase(e)),
        Err(e) => {
            let passphrase = prompter
                .ask(&format!("Enter passphrase for key '{}': ", path.display()))
                .ok_or_else(|| Failure::other(e))?;
            decode_secret_key(&content, Some(&passphrase)).map_err(Failure::wrong_passphrase)
        }
    }
}

/// The hash to sign with, which only RSA keys have a choice of. Finding out
/// takes a second when the server doesn't say, so don't ask for other keys.
async fn signature_hash<H: client::Handler>(
    session: &client::Handle<H>,
    mut keys: impl Iterator<Item = Algorithm>,
) -> Result<Option<HashAlg>, Failure> {
    if !keys.any(Algorithm::is_rsa) {
        return Ok(None);
    }
    let supported = session.best_supported_rsa_hash().await;
    supported.map(Option::flatten).map_err(Failure::other)
}

async fn authenticate_publickey<H: client::Handler>(
    session: &mut client::Handle<H>,
    user: &str,
    identity: &Path,
    password: Option<&str>,
    timeout: f64,
    prompter: &mut Prompter,
) -> Result<(), Failure> {
    let key = load_key(identity, password, prompter)?;
    let hash = signature_hash(session, iter::once(key.algorithm())).await?;
    let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
    answer(timeout, session.authenticate_publickey(user, key)).await?;
    info!("Public key authentication succeeded");
    Ok(())
}

fn discover_default_identity_files() -> Vec<PathBuf> {
    let Some(home) = env::var_os("HOME") else {
        return vec![];
    };
    let ssh_dir = PathBuf::from(home).join(".ssh");
    [
        "id_ed25519",
        "id_ecdsa",
        "id_ecdsa_sk",
        "id_rsa",
        "id_dsa",
        "id_xmss",
        "identity",
    ]
    .iter()
    .map(|name| ssh_dir.join(name))
    .filter(|path| path.exists() && path.is_file())
    .collect()
}

/// Tries the keys in the agent one by one. Fails if there is no agent;
/// otherwise returns whether one of them worked.
async fn authenticate_agent<H: client::Handler>(
    session: &mut client::Handle<H>,
    user: &str,
    timeout: f64,
    failures: &mut AuthError,
) -> Result<bool, Failure> {
    // Connect to the SSH agent (platform-specific)
    #[cfg(unix)]
    let mut agent = {
        AgentClient::connect_env()
            .await
            .map_err(Failure::other)?
            .dynamic()
    };

    #[cfg(windows)]
    let mut agent = {
        // Try named pipe first, fall back to Pageant
        match AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await {
            Ok(client) => client.dynamic(),
            Err(_) => AgentClient::connect_pageant()
                .await
                .map_err(Failure::other)?
                .dynamic(),
        }
    };

    // Request identities from the agent
    let identities = agent.request_identities().await.map_err(Failure::other)?;
    if identities.is_empty() {
        return Err(Failure::other("it holds no keys"));
    }

    let algorithms = identities.iter().map(|key| key.public_key().algorithm());
    let hash = signature_hash(session, algorithms).await?;

    // Try each identity
    for identity in &identities {
        let public_key = identity.public_key().into_owned();
        let request =
            session.authenticate_publickey_with(user.to_string(), public_key, hash, &mut agent);
        match answer(timeout, request).await {
            Ok(()) => {
                debug!("SSH agent authentication succeeded");
                return Ok(true);
            }
            Err(failure) => {
                let gone = matches!(failure, Failure::Disconnected | Failure::Timeout(_));
                failures.add(format!("agent key {}", identity.comment()), failure);
                if gone {
                    break;
                }
            }
        }
    }
    Ok(false)
}

/// Logs in to `endpoint` with the first thing that works: the keys in the
/// agent, the given key or else the default ones, and a password.
pub async fn authenticate_all<H: client::Handler>(
    session: &mut client::Handle<H>,
    endpoint: &Endpoint,
    password: Option<&str>,
    timeout: f64,
    prompter: &mut Prompter,
) -> Result<(), AuthError> {
    let user = endpoint.auth.user.as_str();
    let mut failures = AuthError {
        login: format!("{user}@{}:{}", endpoint.host, endpoint.port),
        failures: Vec::new(),
    };

    if endpoint.auth.use_agent {
        match authenticate_agent(session, user, timeout, &mut failures).await {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(failure) => {
                debug!("SSH agent: {failure}");
                failures.failures.push(("SSH agent".to_string(), failure));
            }
        }
    }

    let identities = endpoint
        .auth
        .identity
        .clone()
        .map_or_else(discover_default_identity_files, |identity| vec![identity]);
    for identity in identities {
        // The server may have had enough, so don't ask for a passphrase in
        // vain.
        if session.is_closed() {
            return Err(failures);
        }
        match authenticate_publickey(session, user, &identity, password, timeout, prompter).await {
            Ok(()) => return Ok(()),
            Err(failure) => failures.add(identity.display().to_string(), failure),
        }
    }

    let password = password.map(ToString::to_string).or_else(|| {
        let futile = session.is_closed()
            || failures
                .accepted()
                .is_some_and(|accepted| !accepted.contains(&MethodKind::Password));
        (!futile)
            .then(|| prompter.ask(&format!("Password for {user}@{}: ", endpoint.host)))
            .flatten()
    });
    if let Some(password) = password
        && !session.is_closed()
    {
        match answer(timeout, session.authenticate_password(user, password)).await {
            Ok(()) => {
                info!("Password authentication succeeded");
                return Ok(());
            }
            Err(failure) => failures.add("password".to_string(), failure),
        }
    }

    Err(failures)
}
