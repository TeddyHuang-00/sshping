# SSH ping

![Crates.io Version](https://img.shields.io/crates/v/sshping)
![Crates.io License](https://img.shields.io/crates/l/sshping)
![Crates.io Total Downloads](https://img.shields.io/crates/d/sshping)
![Crates.io Downloads (latest version)](https://img.shields.io/crates/dv/sshping)
![GitHub Repo stars](https://img.shields.io/github/stars/TeddyHuang-00/sshping)

SSH-based ping that measures interactive character echo latency and file transfer throughput. Pronounced "shipping".

> A continuation and re-work of the original [ssh-ping](https://github.com/spook/sshping) in Rust.

## Installation

### Cargo

`sshping` is published on [crates.io](https://crates.io/crates/sshping). With a [Rust toolchain](https://rustup.rs) installed, run:

```sh
cargo install sshping
```

### Homebrew (macOS/Linux)

`sshping` is available from the [`TeddyHuang-00/app`](https://github.com/TeddyHuang-00/homebrew-app) tap, which also installs the man page and shell completions:

```sh
brew install TeddyHuang-00/app/sshping
```

### AUR (Arch Linux)

`sshping` is available from the AUR as [`sshping-rs-bin`](https://aur.archlinux.org/packages/sshping-rs-bin), which packages the pre-built binary along with the man page and bash, zsh and fish completions. Install it with an AUR helper, for example:

```sh
paru -S sshping-rs-bin
# Or
yay -S sshping-rs-bin
```

### Pre-built binaries

Pre-built binaries are available on the [releases page](https://github.com/TeddyHuang-00/sshping/releases). The installer scripts download the right one for your platform:

```sh
# macOS/Linux
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/TeddyHuang-00/sshping/releases/latest/download/sshping-installer.sh | sh
```

```powershell
# Windows
powershell -ExecutionPolicy Bypass -c "irm https://github.com/TeddyHuang-00/sshping/releases/latest/download/sshping-installer.ps1 | iex"
```

The installers put `sshping` in `~/.cargo/bin`. Or download the archive for your platform and put the binary in your `$PATH`.

### From source

To install from source, you can clone the repository first:

```sh
git clone git@github.com:TeddyHuang-00/sshping.git
# Or
git clone https://github.com/TeddyHuang-00/sshping.git

# Then
cd sshping
```

Then build and install it with cargo:

```sh
cargo install --locked --path .
```

## Usage

```sh
Usage: sshping [OPTIONS] <TARGET>

Arguments:
  <TARGET>  [user@]host[:port]

Options:
  -f, --config <FILE>            Read the ssh config file FILE for options [default: ~/.ssh/config]
  -o, --format <FORMAT>          Output format [default: table] [possible values: table, json]
  -i, --identity <FILE>          Use identity FILE, i.e., ssh private key file
  -p, --password <PWD>           Use password PWD for authentication (not recommended)
  -A, --agent [<AGENT>]          Use SSH agent for authentication [default: true] [possible values: true, false]
  -T, --ssh-timeout <SECONDS>    Time limit for ssh connection in seconds [default: 10]
  -r, --run-tests <TEST>         Run TEST [default: both] [possible values: echo, speed, both]
  -w, --watch                    Follow the latency on the screen until you quit
  -c, --char-count <COUNT>       Number of characters to echo [default: 1000, or as many as fit in 15 seconds]
  -e, --echo-cmd <CMD>           Use CMD for echo command [default: cat]
  -t, --echo-timeout <SECONDS>   Time limit for echo test in seconds
  -s, --size <SIZE>              File SIZE for speed test [default: 8.0MB]
  -u, --chunk-size <CHUNK_SIZE>  Chunk SIZE for splitting file in speed test [default: 32KiB]
  -z, --remote-file <FILE>       Remote FILE path for speed tests [default: /tmp/sshping-test.tmp]
  -b, --table-style <STYLE>      Table style for output [default: rounded, or ascii with --legacy] [possible values: empty, blank, ascii, psql, markdown, modern, sharp, extended, dots, rst, rounded, ascii-rounded, modern-rounded]
  -d, --delimiter <DELIMITER>    Specify delimiters to use (or None for not using) in big numbers [default: ,]
      --raw                      Show exact numbers of nanoseconds and bytes in the table
  -H, --human-readable           Use human-friendly units, which is the default except with --legacy
      --legacy                   Print the results as sshping 0.5 did
  -k, --key-wait                 Wait for keyboard input before exiting
  -v, --verbose...               Show verbose output, use multiple for more noise
  -h, --help                     Print help (see more with '--help')
  -V, --version                  Print version
```

## Examples

Ping a host from the ssh config:

```sh
$ sshping devbox
devbox (alice@203.0.113.7:22)
╭──────────┬───────────┬──────────────────────────────────────────╮
│ Test     │    Result │ Details                                  │
├──────────┼───────────┼──────────────────────────────────────────┤
│ Connect  │    262 ms │ tcp 40.2 · key exchange 76.1 · login 146 │
│ Latency  │   45.1 ms │ median · p95 48.7 · p99 55.5 · max 134   │
│          │           │ ██▃▃▃▃▃▃▃▃▇▃▃▄▄▃█▃▃▃█▃▃▃█▄▃▄▃▃▄▃▅▄▄▆▄    │
│          │           │ jitter 3.10 · 1000 echoes                │
│ Upload   │ 12.8 MB/s │ 8.00 MB in 625 ms                        │
│ Download │ 15.7 MB/s │ 8.00 MB in 510 ms                        │
╰──────────┴───────────┴──────────────────────────────────────────╯
```

- **Latency** is the median time for a character to come back. 95% of the echoes took no longer than p95, and 99% no longer than p99, in the same unit as the median. The jitter is how much one echo differs from the next on average.
- The bars show the run from start to end, each with the slowest echo of its part.
- Ctrl-C ends the tests early and prints the results so far.

Use `-b` for another table style, such as `-b ascii` or `-b markdown`, and `--raw` for exact nanoseconds and bytes.

Follow the latency until you quit, for example while you move around with a laptop or change something in the network:

```sh
sshping devbox --watch
```

It shows a chart of the last five minutes and the distribution of all echoes. Press `s` for a speed test, `p` to pause, `r` to start over, and `q` to quit, which prints the results as above. If the connection stalls, it says for how long, and goes on when it recovers.

Output results in JSON format, where all numbers are exact and have their unit in the name:

```sh
$ sshping devbox -o json
{
  "echo_test": {
    "jitter_ns": 3104518,
    "max_ns": 134220915,
    "mean_ns": 46310277,
    "median_ns": 45101047,
    "min_ns": 42713860,
    "p95_ns": 48702113,
    "p99_ns": 55519340,
    "received": 1000,
    "requested": 1000,
    "std_dev_ns": 4871206
  },
  "host": "devbox (alice@203.0.113.7:22)",
  "speed_test": {
    "download": {
      "bytes": 8000000,
      "bytes_per_sec": 15683053,
      "elapsed_ns": 510104733,
      "requested_bytes": 8000000
    },
    "upload": {
      "bytes": 8000000,
      "bytes_per_sec": 12802643,
      "elapsed_ns": 624870951,
      "requested_bytes": 8000000
    }
  },
  "ssh_connect": {
    "auth_ns": 145880172,
    "key_exchange_ns": 76104358,
    "route": "tcp",
    "total_ns": 262200471,
    "transport_ns": 40210388
  }
}
```

A test that didn't run or got no result is left out. The exit status tells why: 1 if something failed, or 130 after Ctrl-C.

## Contributing

Contributions are welcome! Feel free to open an issue or a pull request. Anything from bug report to feature request to code contribution is appreciated.

Currently, there are a few things that can be added but haven't been yet. If you would like to help but don't know where to start, you can check this list below:

- [x] Table style customization
- [x] Unit tests
- [x] Man page generation
- [x] Shell autocompletion script generation
- [x] Packaging for various platforms
- [ ] More SSH tests
- [ ] Better error handling
- [ ] Code optimization

## FAQ

### My script reads the output of version 0.5

Version 0.6 changed both the table and the JSON output. `--legacy` brings the old ones back, including their defaults:

```sh
sshping user@host --legacy
sshping user@host --legacy -H -o json
```

### How to use public-private key pair for authentication?

Using public-private key pair is recommended. Provide the identity file (private key) path through the `-i` argument:

```sh
sshping user@host -i ~/.ssh/id_rsa
```

If your private key is encrypted with a passphrase, you can either:

- Provide it via the `-p` flag: `sshping user@host -i ~/.ssh/id_rsa -p "your-passphrase"` (not recommended for security)
- Let the tool prompt you interactively (recommended): When running in an interactive terminal, you'll be prompted to enter the passphrase securely

SSH agent authentication is always attempted first (when `--agent` is enabled, which is the default).
If agent authentication is not available (no agent running) or fails, authentication proceeds in this order:

1. Public key authentication with one identity file, picked per endpoint (the target and each `ProxyJump` hop):
   - the first `IdentityFile` from the matching `Host` block in the SSH config, if there is one;
   - otherwise the `--identity` file, if given;
   - otherwise each default key found under `~/.ssh` (`id_ed25519`, `id_ecdsa`, `id_ecdsa_sk`, `id_rsa`, `id_dsa`, `id_xmss`, `identity`), in that order
2. Password provided via `-p` flag
3. Interactive password prompt (when running in an interactive terminal)

This means proxy hops can use their own configured keys while the target can use a different key or fall back.

### What about password authentication?

Password authentication is supported but not recommended. By default, SSH agent authentication (if an agent is running) is tried first, followed by public key methods. If none of these succeed, the tool will:

- Use the password provided via `-p` flag if available
- Prompt you interactively for a password for the specific `user@host` endpoint when running in an interactive terminal (recommended over `-p` flag)
- Fail if neither is available or in non-interactive environments (scripts, CI/CD)

### Why isn't XXX functionality of SSH supported?

Many features like `BindAddress` are currently not supported due to the limitation of upstream libraries.

If they got implemented in the upstream libraries, they will be added to this project as well. Or you can open a pull request to add them yourself!

### Why isn't all my identity file in SSH config being used?

If more than one identity file is given in the configuration file, only the first one will be used. This is an opinionated design choice to keep the implementation simple.

### Shell autocompletion doesn't work

`sshping` supports **two completion engines**:

1. **Runtime dynamic completion (recommended)** with `clap_complete::CompleteEnv`:

   This is recommended because it stays in sync with the installed binary and supports dynamic candidates (for example SSH config hosts).
   - Bash:

     ```bash
     echo "source <(SSHPING_COMPLETE=bash sshping)" >> ~/.bashrc
     # Or source it directly in the current shell session:
     source <(SSHPING_COMPLETE=bash sshping)
     ```

   - Zsh:

     ```zsh
     echo "source <(SSHPING_COMPLETE=zsh sshping)" >> ~/.zshrc
     # Or source it directly in the current shell session:
     source <(SSHPING_COMPLETE=zsh sshping)
     ```

   - Fish:

     ```fish
     echo "source (SSHPING_COMPLETE=fish sshping)" >> ~/.config/fish/config.fish
     # Or source it directly in the current shell session:
     source (SSHPING_COMPLETE=fish sshping)
     ```

   - Elvish:

     ```elvish
     echo "eval (E:SSHPING_COMPLETE=elvish sshping | slurp)" >> ~/.elvish/rc.elv
     # Or source it directly in the current shell session:
     eval (E:SSHPING_COMPLETE=elvish sshping | slurp)
     ```

   - PowerShell:

     ```powershell
     $env:SSHPING_COMPLETE = "powershell"
     echo "sshping | Out-String | Invoke-Expression" >> $PROFILE
     Remove-Item Env:\SSHPING_COMPLETE
     # Or source it directly in the current shell session:
     $env:SSHPING_COMPLETE = "powershell"
     sshping | Out-String | Invoke-Expression
     Remove-Item Env:\SSHPING_COMPLETE
     ```

   - Xonsh:

     _Note: Xonsh support is currently not available in `clap_complete`, but it can be added using the following workaround_
     1. Install `fish` shell and follow the fish instructions above to generate the completion script for fish shell.
     2. Install `xontrib-fish-completer` xontrib to enable sourcing fish completion scripts in xonsh.
     3. Load `xontrib-fish-completer` in your xonsh configuration:

        ```xonsh
        xontrib load fish_completer
        ```

2. **Static completion scripts** generated at build time by `build.rs` (written under `target/<profile>/completions`, next to the man page in `target/<profile>/man`).

   The Homebrew and AUR packages install these for you. Otherwise, you can download the static files (`sshping.bash`, `_sshping`, `sshping.fish`, `sshping.elv`, `_sshping.ps1`) from the [releases page](https://github.com/TeddyHuang-00/sshping/releases) and source those manually if you prefer file-based setup.
