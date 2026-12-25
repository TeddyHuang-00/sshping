//! The output of sshping 0.5, for whatever reads it.

use log::{info, log_enabled, Level};
use serde::Serialize;
use tabled::{
    settings::{themes::BorderCorrection, Alignment, Span},
    Table, Tabled,
};

use crate::{
    cli::TableStyle,
    summary::{Latencies, Summary},
    transfer::Transfer,
    util::Formatter,
};

#[derive(Serialize)]
struct Results {
    #[serde(skip_serializing_if = "Option::is_none")]
    echo_test: Option<EchoTest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    speed_test: Option<SpeedTest>,
    ssh_connect_time: String,
}

#[derive(Serialize)]
struct EchoTest {
    avg_latency: String,
    char_sent: usize,
    max_latency: String,
    med_latency: String,
    min_latency: String,
    std_latency: String,
}

impl EchoTest {
    fn new(latencies: &Latencies, formatter: &Formatter) -> Self {
        Self {
            avg_latency: formatter.format_duration(latencies.mean()),
            char_sent: latencies.count(),
            max_latency: formatter.format_duration(latencies.max()),
            med_latency: formatter.format_duration(latencies.median()),
            min_latency: formatter.format_duration(latencies.min()),
            std_latency: formatter.format_duration(latencies.std_dev()),
        }
    }
}

#[derive(Serialize)]
struct SpeedTest {
    #[serde(skip_serializing_if = "Option::is_none")]
    download: Option<Speed>,
    #[serde(skip_serializing_if = "Option::is_none")]
    upload: Option<Speed>,
}

#[derive(Serialize)]
struct Speed {
    size: String,
    speed: String,
    time: String,
}

impl Speed {
    fn new(transfer: Transfer, formatter: &Formatter) -> Self {
        Self {
            size: formatter.format_size(transfer.bytes),
            speed: formatter.format_size(transfer.bytes_per_second()) + "/s",
            time: formatter.format_duration(transfer.elapsed),
        }
    }
}

impl Results {
    fn new(summary: &Summary, formatter: &Formatter) -> Self {
        let speed = |transfer| Speed::new(transfer, formatter);
        let speed_test = SpeedTest {
            download: summary.download.map(speed),
            upload: summary.upload.map(speed),
        };
        Self {
            echo_test: summary
                .latencies
                .as_ref()
                .map(|latencies| EchoTest::new(latencies, formatter)),
            speed_test: (summary.upload.is_some() || summary.download.is_some())
                .then_some(speed_test),
            ssh_connect_time: formatter.format_duration(summary.connect.total),
        }
    }
}

#[derive(Tabled)]
#[tabled(rename_all = "PascalCase")]
struct Row {
    test: &'static str,
    metric: &'static str,
    result: String,
}

pub fn json(summary: &Summary, formatter: &Formatter) -> serde_json::Result<String> {
    serde_json::to_string_pretty(&Results::new(summary, formatter))
}

pub fn table(summary: &Summary, formatter: &Formatter, style: &TableStyle) -> String {
    let results = Results::new(summary, formatter);
    let mut tests = vec![("SSH", vec![("Connect time", results.ssh_connect_time)])];
    if let Some(echo) = results.echo_test {
        tests.push((
            "Latency",
            vec![
                ("Average", echo.avg_latency),
                ("Std deviation", echo.std_latency),
                ("Median", echo.med_latency),
                ("Minimum", echo.min_latency),
                ("Maximum", echo.max_latency),
            ],
        ));
    }
    if let Some(speed) = results.speed_test {
        let metrics = [("Upload", speed.upload), ("Download", speed.download)];
        let metrics = metrics.into_iter();
        tests.push((
            "Speed",
            metrics
                .filter_map(|(metric, speed)| Some((metric, speed?.speed)))
                .collect(),
        ));
    }

    let mut rows = Vec::new();
    let mut spans = Vec::new();
    for (test, metrics) in tests {
        // Below the header
        spans.push((rows.len() + 1, metrics.len() as isize));
        rows.extend(metrics.into_iter().map(|(metric, result)| Row {
            test,
            metric,
            result,
        }));
    }
    let mut table = Table::new(rows);
    for (row, height) in spans {
        table.modify((row, 0), Span::row(height));
    }
    style
        .stylize(&mut table)
        .with(Alignment::center())
        .with(Alignment::center_vertical())
        .with(BorderCorrection::span());
    table.to_string()
}

pub fn log_details(summary: &Summary, formatter: &Formatter) {
    let connect = summary.connect;
    for (part, time) in [
        ("jump hosts", connect.jump_hosts),
        ("reaching the host", Some(connect.transport)),
        ("key exchange", Some(connect.key_exchange)),
        ("authentication", Some(connect.auth)),
    ] {
        if let Some(time) = time {
            info!("Time for {part}: {}", formatter.format_duration(time));
        }
    }
    if let Some(latencies) = &summary.latencies
        && log_enabled!(Level::Info)
    {
        for percent in [1, 5, 10] {
            info!(
                "{percent}% of the echoes took at least {}",
                formatter.format_duration(latencies.percentile(100 - percent))
            );
        }
    }
}
