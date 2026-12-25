//! The results as a table, with one line per test and the details next to it,
//! or as JSON.

use std::time::Duration;

use serde_json::{json, Value};
use tabled::{
    builder::Builder,
    settings::{object::Columns, Alignment},
};

use crate::{
    cli::TableStyle,
    summary::{Latencies, Summary},
    transfer::Transfer,
    units::Style,
};

/// Everything in numbers, with the unit in the name. Tests that did not run or
/// got no result are left out.
pub fn json(summary: &Summary) -> Value {
    let nanos = |time: Duration| time.as_nanos() as u64;
    let transfer = |transfer: Transfer| {
        json!({
            "requested_bytes": summary.requested_bytes,
            "bytes": transfer.bytes,
            "elapsed_ns": nanos(transfer.elapsed),
            "bytes_per_sec": transfer.bytes_per_second(),
        })
    };

    let connect = summary.connect;
    let mut json = json!({
        "host": summary.host,
        "ssh_connect": {
            "total_ns": nanos(connect.total),
            "route": connect.route,
            "transport_ns": nanos(connect.transport),
            "key_exchange_ns": nanos(connect.key_exchange),
            "auth_ns": nanos(connect.auth),
        },
    });
    if let Some(time) = connect.jump_hosts {
        json["ssh_connect"]["jump_hosts_ns"] = nanos(time).into();
    }
    if let Some(latencies) = &summary.latencies {
        json["echo_test"] = json!({
            "requested": summary.requested_echoes,
            "received": latencies.count(),
            "min_ns": nanos(latencies.min()),
            "mean_ns": nanos(latencies.mean()),
            "median_ns": nanos(latencies.median()),
            "p95_ns": nanos(latencies.percentile(95)),
            "p99_ns": nanos(latencies.percentile(99)),
            "max_ns": nanos(latencies.max()),
            "std_dev_ns": nanos(latencies.std_dev()),
            "jitter_ns": nanos(latencies.jitter()),
        });
    }
    if let Some(upload) = summary.upload {
        json["speed_test"]["upload"] = transfer(upload);
    }
    if let Some(download) = summary.download {
        json["speed_test"]["download"] = transfer(download);
    }
    json
}

/// How many bars the latencies are drawn with.
const BARS: usize = 38;

pub fn table(summary: &Summary, units: Style, style: &TableStyle) -> String {
    let mut table = Builder::default();
    table.push_record(["Test", "Result", "Details"]);
    let connect = summary.connect.total;
    table.push_record([
        "Connect".to_string(),
        units.time(connect),
        connect_details(summary, units),
    ]);
    if let Some(latencies) = &summary.latencies {
        table.push_record([
            "Latency".to_string(),
            units.time(latencies.median()),
            latency_details(latencies, summary.requested_echoes, units),
        ]);
    }
    for (test, transfer) in [("Upload", summary.upload), ("Download", summary.download)] {
        if let Some(transfer) = transfer {
            table.push_record([
                test.to_string(),
                units.bytes(transfer.bytes_per_second()) + "/s",
                transfer_details(transfer, summary.requested_bytes, units),
            ]);
        }
    }
    let mut table = table.build();
    style
        .stylize(&mut table)
        .modify(Columns::one(1), Alignment::right());

    // Markdown only takes a table for one after an empty line.
    let gap = if *style == TableStyle::Markdown {
        "\n"
    } else {
        ""
    };
    format!("{}\n{gap}{table}", summary.host)
}

fn connect_details(summary: &Summary, units: Style) -> String {
    let connect = summary.connect;
    let scale = units.time_scale(connect.total);
    let [transport, key_exchange, auth] =
        [connect.transport, connect.key_exchange, connect.auth].map(|time| scale.time(time));
    let jump_hosts = connect.jump_hosts.map_or_else(String::new, |time| {
        format!("jump hosts {}\n", scale.time(time))
    });
    let route = connect.route;
    format!("{jump_hosts}{route} {transport} · key exchange {key_exchange} · login {auth}")
}

fn latency_details(latencies: &Latencies, requested: usize, units: Style) -> String {
    let scale = units.time_scale(latencies.median());
    let [p95, p99, max, jitter] = [
        latencies.percentile(95),
        latencies.percentile(99),
        latencies.max(),
        latencies.jitter(),
    ]
    .map(|time| scale.time(time));
    let count = latencies.count();
    let echoes = if count < requested {
        format!("{count} of {requested} echoes")
    } else {
        format!("{count} echoes")
    };
    let bars = bars(latencies.samples(), BARS);
    format!("median · p95 {p95} · p99 {p99} · max {max}\n{bars}\njitter {jitter} · {echoes}")
}

fn transfer_details(transfer: Transfer, requested: u64, units: Style) -> String {
    let bytes = units.bytes(transfer.bytes);
    let time = units.time(transfer.elapsed);
    if transfer.bytes < requested {
        format!("{bytes} of {} in {time}", units.bytes(requested))
    } else {
        format!("{bytes} in {time}")
    }
}

/// The run from left to right, with the slowest echo of each part as its bar,
/// so that no spike gets lost. The bars start at zero.
pub fn bars(samples: &[Duration], width: usize) -> String {
    const LEVELS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let top = samples.iter().max().map_or(0.0, Duration::as_secs_f64);
    let width = width.min(samples.len());
    (0..width)
        .filter_map(|bar| {
            let part = samples.len() * bar / width..samples.len() * (bar + 1) / width;
            let slowest = samples[part].iter().max()?.as_secs_f64();
            let level = (slowest / top * LEVELS.len() as f64).ceil() as usize;
            Some(LEVELS[level.clamp(1, LEVELS.len()) - 1])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{bars, json, table};
    use crate::{
        cli::TableStyle,
        client::ConnectTime,
        summary::{Latencies, Summary},
        transfer::Transfer,
        units::Style,
    };

    fn example() -> Summary {
        let ms = Duration::from_millis;
        Summary {
            host: "devbox (alice@203.0.113.7:22)".to_string(),
            connect: ConnectTime {
                total: ms(255),
                jump_hosts: None,
                route: "tcp",
                transport: ms(40),
                key_exchange: ms(85),
                auth: ms(130),
            },
            latencies: Latencies::new(vec![ms(45), ms(46), ms(44), ms(90)]),
            requested_echoes: 1000,
            upload: Some(Transfer {
                bytes: 2_000_000,
                elapsed: ms(500),
            }),
            download: None,
            requested_bytes: 8_000_000,
        }
    }

    #[test]
    fn bars_keep_spikes_and_start_at_zero() {
        let mut samples = vec![Duration::from_millis(50); 100];
        samples[42] = Duration::from_millis(100);
        assert_eq!(bars(&samples, 10), "▄▄▄▄█▄▄▄▄▄");
        assert_eq!(bars(&samples[..3], 10), "███");
        assert_eq!(bars(&[], 10), "");
        assert_eq!(bars(&[Duration::ZERO], 10), "▁");
    }

    #[test]
    fn table_shows_what_there_is() {
        let expected = "\
devbox (alice@203.0.113.7:22)
╭─────────┬───────────┬────────────────────────────────────────╮
│ Test    │    Result │ Details                                │
├─────────┼───────────┼────────────────────────────────────────┤
│ Connect │    255 ms │ tcp 40.0 · key exchange 85.0 · login 130          │
│ Latency │   45.5 ms │ median · p95 90.0 · p99 90.0 · max 90.0 │
│         │           │ ▄▅▄█                                   │
│         │           │ jitter 16.3 · 4 of 1000 echoes         │
│ Upload  │ 4.00 MB/s │ 2.00 MB of 8.00 MB in 500 ms           │
╰─────────┴───────────┴────────────────────────────────────────╯";
        let table = table(&example(), Style::Fitting, &TableStyle::Rounded);
        assert_eq!(squeezed(&table), squeezed(expected));
    }

    #[test]
    fn json_has_numbers_and_leaves_out_what_is_missing() {
        let json = json(&example());
        assert_eq!(json["ssh_connect"]["total_ns"], 255_000_000);
        assert_eq!(json["echo_test"]["median_ns"], 45_500_000);
        assert_eq!(json["echo_test"]["received"], 4);
        assert_eq!(json["speed_test"]["upload"]["bytes_per_sec"], 4_000_000);
        assert!(json["speed_test"].get("download").is_none());
        assert!(json["ssh_connect"].get("jump_hosts_ns").is_none());
    }

    /// Without the padding, which depends on the longest line.
    fn squeezed(table: &str) -> String {
        let words = table.replace('─', "");
        words.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}
