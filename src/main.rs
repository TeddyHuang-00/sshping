mod auth;
mod cli;
mod client;
mod completer;
mod interrupt;
mod legacy;
mod progress;
mod report;
mod summary;
mod tests;
mod transfer;
mod units;
mod util;
mod watch;

use std::{env, io::Read, process::ExitCode};

use auth::Prompter;
use clap::{CommandFactory, Parser};
use clap_complete::CompleteEnv;
use cli::{Options, TableStyle, Test};
use client::{build_connection_plan, connect_plan, Endpoint};
use interrupt::Interrupt;
use log::{debug, error, trace, warn, LevelFilter};
use progress::Progress;
use simple_logger::SimpleLogger;
use summary::{Latencies, Summary};
use tests::{run_echo_test, run_speed_test, Transfers};
use util::Formatter;

/// E.g. "devbox (alice@203.0.113.7:22)", or without a name in the ssh config
/// just the part in the brackets.
fn display_host(requested: &str, target: &Endpoint) -> String {
    let login = format!("{}@{}:{}", target.auth.user, target.host, target.port);
    if requested == target.host {
        login
    } else {
        format!("{requested} ({login})")
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    CompleteEnv::with_factory(Options::command)
        .var("SSHPING_COMPLETE")
        .complete();

    let mut opts = Options::parse();

    // Initialize logging, on stderr so that stdout only carries the results
    let progress = Progress::default();
    let logger = SimpleLogger::new()
        .with_level(LevelFilter::Off)
        .with_module_level(
            "sshping",
            match opts.verbose {
                0 => LevelFilter::Error,
                1 => LevelFilter::Warn,
                2 => LevelFilter::Info,
                3 => LevelFilter::Debug,
                4.. => LevelFilter::Trace,
            },
        )
        .without_timestamps()
        .with_colors(env::var_os("NO_COLOR").is_none_or(|value| value.is_empty()));
    log::set_max_level(logger.max_level());
    log::set_boxed_logger(progress.wrap(logger))
        .unwrap_or_else(|e| eprintln!("Failed to initialize logger: {e}"));

    // Get the formatter for output
    let formatter = Formatter::new(
        opts.human_readable || !(opts.raw || opts.legacy),
        opts.delimiter,
    );
    let units = if opts.raw {
        units::Style::Raw {
            delimiter: opts.delimiter,
        }
    } else {
        units::Style::Fitting
    };
    let requested_host = opts.target.host.clone();

    let plan = match build_connection_plan(&mut opts) {
        Ok(plan) => plan,
        Err(e) => {
            error!("{e}");
            return ExitCode::FAILURE;
        }
    };

    if opts.watch && !watch::has_terminal() {
        error!("--watch needs a terminal");
        return ExitCode::FAILURE;
    }

    trace!("Options: {:?}", opts);
    debug!("User: {}", opts.target.user);
    debug!("Host: {}", opts.target.host);
    debug!("Port: {}", opts.target.port);

    let mut prompter = Prompter::new(progress.step("connect"));
    let connection = match connect_plan(
        &plan,
        opts.ssh_timeout,
        opts.password.as_deref(),
        &mut prompter,
    )
    .await
    {
        Ok(connection) => connection,
        Err(e) => {
            prompter.status.finish_and_clear();
            error!("Failed to connect/authenticate: {e}");
            return ExitCode::FAILURE;
        }
    };
    let session = connection.session;
    progress::finish(
        &prompter.status,
        Some(units::Style::Fitting.time(connection.time.total)),
    );

    // Running tests, whose results so far still count if one fails or is
    // stopped
    let mut interrupt = Interrupt::listen();
    let mut exit_code = ExitCode::SUCCESS;
    let mut latencies = Vec::new();
    let mut requested_echoes = opts.echo_count();
    let transfers = tokio::sync::watch::Sender::new(Transfers::default());
    let host = display_host(&requested_host, &plan.target);
    if opts.watch {
        progress.clear();
        progress.hold_messages();
        let mut state = watch::State::new(&host, opts.size);
        let result = interrupt.or(watch::run(&session, &opts, &mut state)).await;
        progress.release_messages();
        if let Some(Err(e)) = result {
            error!("Stopped watching: {e}");
            exit_code = ExitCode::FAILURE;
        }
        requested_echoes = state.latencies.count();
        latencies = state.latencies.samples().to_vec();
        transfers.send_replace(state.transfers);
    }
    if opts.run_tests != Test::Speed
        && !opts.watch
        && let Some(Err(e)) = interrupt
            .or(run_echo_test(
                &session,
                &opts.echo_cmd,
                opts.echo_count(),
                opts.echo_limit(),
                opts.ssh_timeout,
                &progress,
                &mut latencies,
            ))
            .await
    {
        error!("Failed to finish echo test: {e}");
        exit_code = ExitCode::FAILURE;
    }
    let disconnected = exit_code == ExitCode::FAILURE && session.is_closed();
    if opts.run_tests != Test::Echo
        && !opts.watch
        && !disconnected
        && let Some(Err(e)) = interrupt
            .or(run_speed_test(
                &session,
                opts.size,
                opts.chunk_size,
                &opts.remote_file,
                opts.ssh_timeout,
                &progress,
                &transfers,
            ))
            .await
    {
        error!("Failed to finish speed test: {e}");
        exit_code = ExitCode::FAILURE;
    }
    if interrupt.happened() {
        progress.interrupted();
        exit_code = ExitCode::from(interrupt::EXIT_STATUS);
    }
    progress.clear();
    if (1..20).contains(&latencies.len()) {
        warn!("Insufficient data points for accurate latency measurement");
    }
    let summary = Summary {
        host,
        connect: connection.time,
        latencies: (!latencies.is_empty()).then(|| Latencies::from(latencies)),
        requested_echoes,
        upload: transfers.borrow().upload,
        download: transfers.borrow().download,
        requested_bytes: opts.size,
    };

    // Output results
    legacy::log_details(&summary, &formatter);
    match opts.format {
        cli::Format::Table if opts.legacy => {
            let style = opts.table_style.unwrap_or(TableStyle::ASCII);
            println!("{}", legacy::table(&summary, &formatter, &style));
        }
        cli::Format::Table => {
            let style = opts.table_style.unwrap_or(TableStyle::Rounded);
            println!("{}", report::table(&summary, units, &style));
        }
        cli::Format::Json if !opts.legacy => println!("{:#}", report::json(&summary)),
        cli::Format::Json => match legacy::json(&summary, &formatter) {
            Ok(json) => println!("{json}"),
            Err(e) => {
                error!("Failed to serialize JSON output: {e}");
                return ExitCode::FAILURE;
            }
        },
    }

    // Waiting for key input before exiting
    if opts.key_wait {
        eprintln!("Press enter to exit...");
        let mut buf = [0u8; 1];
        if let Err(e) = std::io::stdin().read(&mut buf) {
            error!("Failed to read keyboard input: {e}");
            return ExitCode::FAILURE;
        }
    }

    exit_code
}
