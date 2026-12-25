mod auth;
mod cli;
mod client;
mod completer;
mod interrupt;
mod summary;
mod tests;
mod transfer;
mod util;

use std::{env, io::Read, process::ExitCode, time::Instant};

use auth::Prompter;
use clap::{CommandFactory, Parser};
use clap_complete::CompleteEnv;
use cli::{Options, Test};
use client::{build_connection_plan, connect_plan};
use interrupt::Interrupt;
use log::{debug, error, trace, LevelFilter};
use simple_logger::SimpleLogger;
use summary::Record;
use tabled::{
    settings::{themes::BorderCorrection, Alignment, Span},
    Table,
};
use tests::{run_echo_test, run_speed_test, summarize_echo_test, summarize_speed_test, Transfers};
use util::Formatter;

#[tokio::main]
async fn main() -> ExitCode {
    CompleteEnv::with_factory(Options::command)
        .var("SSHPING_COMPLETE")
        .complete();

    let mut opts = Options::parse();

    // Initialize logging, on stderr so that stdout only carries the results
    SimpleLogger::new()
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
        .with_colors(env::var_os("NO_COLOR").is_none_or(|value| value.is_empty()))
        .init()
        .unwrap_or_else(|e| eprintln!("Failed to initialize logger: {e}"));

    // Get the formatter for output
    let formatter = Formatter::new(opts.human_readable, opts.delimiter);

    let plan = match build_connection_plan(&mut opts) {
        Ok(plan) => plan,
        Err(e) => {
            error!("{e}");
            return ExitCode::FAILURE;
        }
    };

    trace!("Options: {:?}", opts);
    debug!("User: {}", opts.target.user);
    debug!("Host: {}", opts.target.host);
    debug!("Port: {}", opts.target.port);

    let mut prompter = Prompter::default();
    let connect_start = Instant::now();
    let session = match connect_plan(
        &plan,
        opts.ssh_timeout,
        opts.password.as_deref(),
        &mut prompter,
    )
    .await
    {
        Ok(session) => session,
        Err(e) => {
            error!("Failed to connect/authenticate: {e}");
            return ExitCode::FAILURE;
        }
    };
    let ssh_connect_time = connect_start.elapsed() - prompter.waited;

    // Running tests, whose results so far still count if one fails or is
    // stopped
    let mut interrupt = Interrupt::listen();
    let mut exit_code = ExitCode::SUCCESS;
    let mut latencies = Vec::new();
    if opts.run_tests != Test::Speed
        && let Some(Err(e)) = interrupt
            .or(run_echo_test(
                &session,
                &opts.echo_cmd,
                opts.char_count,
                opts.echo_timeout,
                opts.ssh_timeout,
                &mut latencies,
            ))
            .await
    {
        error!("Failed to finish echo test: {e}");
        exit_code = ExitCode::FAILURE;
    }
    let mut transfers = Transfers::default();
    let disconnected = exit_code == ExitCode::FAILURE && session.is_closed();
    if opts.run_tests != Test::Echo
        && !disconnected
        && let Some(Err(e)) = interrupt
            .or(run_speed_test(
                &session,
                opts.size,
                opts.chunk_size,
                &opts.remote_file,
                opts.ssh_timeout,
                &mut transfers,
            ))
            .await
    {
        error!("Failed to finish speed test: {e}");
        exit_code = ExitCode::FAILURE;
    }
    if interrupt.happened() {
        exit_code = ExitCode::from(interrupt::EXIT_STATUS);
    }
    let echo_test_result = summarize_echo_test(latencies, opts.char_count, &formatter);
    let speed_test_result = summarize_speed_test(&transfers, &formatter);

    // Output results
    match opts.format {
        cli::Format::Table => {
            let mut data = vec![Record::new(
                "SSH",
                "Connect time",
                formatter.format_duration(ssh_connect_time),
            )];
            let mut modifications = vec![];
            let mut row_count = 1;
            if let Some(result) = echo_test_result {
                let records = result.to_formatted_frame();
                let Ok(span) = records.len().try_into() else {
                    unreachable!("records length always fits in isize")
                };
                modifications.push(((row_count + 1, 0), Span::row(span)));
                row_count += records.len();
                data.extend(records);
            }
            if let Some(result) = speed_test_result {
                let records = result.to_formatted_frame();
                let Ok(span) = records.len().try_into() else {
                    unreachable!("records length always fits in isize")
                };
                modifications.push(((row_count + 1, 0), Span::row(span)));
                data.extend(records);
            }
            let mut table = Table::new(data);
            modifications.into_iter().for_each(|(span, span_mod)| {
                table.modify(span, span_mod);
            });
            opts.table_style
                .stylize(&mut table)
                .with(Alignment::center())
                .with(Alignment::center_vertical())
                .with(BorderCorrection::span());
            println!("{table}");
        }
        cli::Format::Json => {
            let mut json = serde_json::json!({
                "ssh_connect_time": formatter.format_duration(ssh_connect_time),
            });
            if let Some(result) = echo_test_result {
                json["echo_test"] = serde_json::json!(result);
            }
            if let Some(result) = speed_test_result {
                json["speed_test"] = serde_json::json!(result);
            }
            match serde_json::to_string_pretty(&json) {
                Ok(s) => println!("{s}"),
                Err(e) => {
                    error!("Failed to serialize JSON output: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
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
