# Changelog

All notable changes to this project will be documented in this file.

## [0.6.0] - 2026-12-25

### 🚀 Features

- *(output)* [**breaking**] Show one line per test, with percentiles and a graph
- *(output)* [**breaking**] Use numbers in the JSON output
- *(progress)* Show what is going on from the start
- *(echo)* [**breaking**] End the default echo test after 15 seconds
- *(watch)* Follow the latency on the screen with --watch

### 🚜 Refactor

- *(summary)* Keep the results as numbers until they are printed
- *(client)* Time each part of connecting

## [0.5.4] - 2026-12-25

### 🐛 Bug Fixes

- *(log)* Write log messages to stderr
- *(output)* Stop padding the first line of the table
- *(cli)* Accept None as the delimiter
- *(cli)* Reject sizes, counts, and time limits that can't work
- *(cli)* Report a --config file that doesn't exist
- *(echo)* Leave the remote shell's start-up out of the latency
- *(echo)* Say why the echo command failed
- *(speed)* Pace the transfer to the link and count confirmed bytes
- *(client)* Let downloads keep 2 MiB under way
- *(speed)* Name the file in errors, and say when there is no SFTP
- Give up on a server that stops answering
- *(client)* Keep the connection while a passphrase is typed
- *(client)* Honour --agent false for jump hosts
- *(auth)* Say why each way to log in failed
- *(auth)* Don't wait for RSA details unless the key is RSA
- *(auth)* Leave the typing out of the connect time
- Keep what was measured when a test fails
- Print the results so far on Ctrl-C
- *(output)* Prompt for --key-wait on stderr
- *(progress)* Count echoes in echoes and bytes in decimal units
- *(client)* Use the ProxyCommand of a host with a HostName

### ⚙️ Miscellaneous Tasks

- Revert temporary file
- Test what goes to stdout and what Ctrl-C prints

## [0.5.3] - 2026-12-06

### 🐛 Bug Fixes

- *(homebrew)* Drop the openssl@3 and zlib dependencies
- *(homebrew)* Install the man page into man1

### 🚜 Refactor

- Format durations without humantime

### 📚 Documentation

- *(readme)* Give the AUR its own installation section
- *(readme)* Correct the authentication order in the FAQ
- *(readme)* Note the packaged completions and tick packaging off
- *(cli)* Say the speed test runs over SFTP, not scp
- *(cli)* Lead the identity key examples with ed25519
- *(github)* Ask for CLI details in the bug report template

## [0.5.2] - 2026-12-06

### 🐛 Bug Fixes

- *(build)* Drop unused serde build dependencies
- *(build)* Find the profile directory under cargo 1.100's build layout

### 💼 Other

- Optimize release builds with thin LTO and one codegen unit

### ⚙️ Miscellaneous Tasks

- *(changelog)* Leave dependency and release commits out of the notes
- *(renovate)* Commit updates as chore, group them, maintain the lockfile
- Check typos, unused dependencies, manifest order, and advisories
- Run on main and pull requests, and keep caches within budget
- *(release)* Build and publish releases with cargo-dist
- *(release)* Publish to crates.io, the AUR, and Homebrew after a release
- Use aws-lc-sys's prebuilt NASM objects on Windows

## [0.5.1] - 2026-10-17

### 🐛 Bug Fixes

- *(ci)* Upload manpage in github release
- *(ci)* Update manpage upload path

## [0.5.0] - 2026-10-17

### 🚀 Features

- *(client)* Add support for recursively expanding `Include` directives
- *(man)* Add man page generation

### 🐛 Bug Fixes

- *(client)* Skip parsing `Match` keywords in ssh config

### 📚 Documentation

- Update to-do list

### ⚙️ Miscellaneous Tasks

- Fix code format
- Set renovate range strategy to bump for it to update Cargo.toml as well

## [0.4.1] - 2026-06-15

### 🐛 Bug Fixes

- Allow setting --agent to false

### 📚 Documentation

- Update changelod

### ⚙️ Miscellaneous Tasks

- Add 6 end-to-end ssh test in workflow
- Add rust cache to builds; add unit test step
- Rewire task dependencies
- Bump runner image version
- Bump version to 0.4.1

## [0.4.0] - 2026-06-14

### 🚀 Features

- Add SSH agent authentication support

### 🎨 Styling

- Format code

### ⚙️ Miscellaneous Tasks

- Bump version to 0.4.0

## [0.3.2] - 2026-06-14

### 🐛 Bug Fixes

- Use checked_div instead of manual checking

### ⚙️ Miscellaneous Tasks

- Add pattern for pre-lease recipe
- Bump version to 0.3.2
- Cargo lock maintenance

## [0.3.1] - 2026-04-04

### 🚀 Features

- Add runtime completion engine

### 🐛 Bug Fixes

- Stabilize echo test by removing PTY/shell dependency and hardening channel byte handling (#197)

### 📚 Documentation

- Update changelog

### 🎨 Styling

- Use inclusive slice

### ⚙️ Miscellaneous Tasks

- Pin changelog action version to latest 1.10.3
- Bump version to 0.3.1

## [0.3.0] - 2026-04-04

### 🚀 Features

- Add SSH config `ProxyJump` + `ProxyCommand` support via multi-hop authenticated sessions (#194)

### 🐛 Bug Fixes

- [**breaking**] Migrate SSH config resolution from `ssh2-config` to `russh-config` (#193)
- Fix code format and linting errors
- Harden summary parsing and test flow edge cases
- Exclude data generation time from speed transfer timing
- Remove redundant type conversion

### 🚜 Refactor

- Harden parsing auth tests and docs for strict quality pass
- Use invariant let-else for guaranteed span conversion

### ⚙️ Miscellaneous Tasks

- Add format and lint check in CI workflow
- Add config for clippy
- Rename workflow
- Continue strict refactor implementation
- Address code review follow-ups
- Bump version to 0.3.0

## [0.2.4] - 2026-04-04

### ⚙️ Miscellaneous Tasks

- Bump version to 0.2.4

## [0.2.3] - 2025-12-18

### 🚀 Features

- Add interactive password/passphrase prompts for SSH authentication (#140)

### 🐛 Bug Fixes

- Fixes #152 Gracefully handle cases where ssh config doesn't exist

### ⚙️ Miscellaneous Tasks

- Migrate from ssh2 to russh (#136)
- Clean up empty feature
- Update macos runner images
- Bump version to 0.2.3

## [0.2.2] - 2025-08-27

### 🐛 Bug Fixes

- Reorder derive attributes for consistency and clarity; update Cargo.toml features section

### ⚙️ Miscellaneous Tasks

- Add configuration for git-cliff and cargo-release; add just recipes
- Add repository field to Cargo.toml

## [0.2.1] - 2025-07-09

### 🐛 Bug Fixes

- :bug: Try to fix openssl issue by enforcing building openssl from source
- :bug: Allow cross-compilation by setting PKG_CONFIG_ALLOW_CROSS environment variable

### ⚙️ Miscellaneous Tasks

- Allow running all tests for full diagnosis
- :construction_worker: Remove limitation on the branch name
- :construction_worker: Ensure all branches trigger CI workflow
- [**breaking**] Fix cross compilation
- *(app)* Maintenance release v0.2.1
- Fix wrong template prefix

### ◀️ Revert

- "fix: :bug: Try to fix openssl issue by enforcing building openssl from source"
- "fix: :bug: Allow cross-compilation by setting PKG_CONFIG_ALLOW_CROSS environment variable"

## [0.2.0] - 2025-02-08

### 🚀 Features

- Add json output format option
- Use regex for parsing target tuple

### 🐛 Bug Fixes

- Update rustfmt configuration to use style_edition
- [**breaking**] Generate shell completions at compilation

### 🚜 Refactor

- Improve code readability and consistency

### 📚 Documentation

- Update README to include JSON output format and shell completions
- Update README to clarify shell autocompletion usage and options

### ⚙️ Miscellaneous Tasks

- Add completion files to release
- *(app)* Bump version to 0.2.0

## [0.1.5] - 2024-11-20

### ⚙️ Miscellaneous Tasks

- Maintenance release v0.1.5

## [0.1.4] - 2024-09-02

### 📚 Documentation

- Update Homebrew installation instructions for sshping

### ⚙️ Miscellaneous Tasks

- Add sha256 checksums for release artifacts
- Update CI workflow to include main and renovate branches for testing
- Add indicatif to dependencies
- Add progress bar for all tests
- Bump sshping version to 0.1.4
- Update release workflow to generate checksums with actions
- Update release workflow to generate checksums with python

### ◀️ Revert

- Use action to generate checksum

## [0.1.3] - 2024-06-14

### 🚀 Features

- Add TableStyle option for different output styles

### 🐛 Bug Fixes

- Fix bug in Formatter human readable logic

### 🚜 Refactor

- Remove unused char_count in EchoTestSummary
- Remove unnecessary public function visibility
- Simplify Formatter initialization logic
- Use more ergonomic ExitCode in main.rs

### 📚 Documentation

- Update SSH ping results and FAQ
- Add some more description to examples
- Update usage and example for table style
- Update sshping usage with wrapped help
- Add better error handling to future goals

### 🎨 Styling

- Sort and group imports; Wrap long comments

### ⚙️ Miscellaneous Tasks

- Update issue templates
- Configure Renovate (#1)
- Update Renovate configuration to include automergeAll
- Add GitHub Actions workflow for testing building binaries
- Add rustfmt.toml configuration file
- Auto generate changelog for release
- Bump version to 0.1.3
- Update dependencies for wrap_help feature in clap
- Ignore tags in push events; add permission for writing changelog

## [0.1.2] - 2024-06-13

### ⚙️ Miscellaneous Tasks

- Update README with pre-built binaries and installation instructions
- Bump version to 0.1.2

## [0.1.1] - 2024-06-13

### 🚀 Features

- Initialize project files and dependencies
- Update delimit option in CLI to allow specifying delimiters for big numbers
- Time ssh authentication
- Add debug logging for options in main.rs
- Implement echo test
- Add Formatter struct for time and size formatting
- Accepting more size description
- Update main.rs to use Formatter for time and size formatting
- Add chunk size to CLI options for speed test
- Implement speed test
- Add color to CLI styles
- Add value hints to CLI options for better user experience
- Add table formatting and output in main.rs
- Improve error handling in echo and speed tests

### 🐛 Bug Fixes

- Remove redundant unit and fix prompt description
- Improve table border
- Replace users with whoami in hope for support for Windows

### 🚜 Refactor

- Refactor run_echo_test function to improve latency calculation and logging
- Remove unnecessary extern crate
- Update main.rs to include chunk size in speed test options
- Remove unused imports and clean up main.rs
- Remove unused bind_address parameter in main.rs
- Remove ping_summary option from CLI options
- Add summary module for test result summaries
- Refactor summary structs to store formatted strings

### 📚 Documentation

- Add SSH ping functionality and usage documentation
- Remove bind_address parameter
- Update CLI options with additional descriptions and examples
- Update README for usage and examples
- Add installation instructions to README.md

### ⚙️ Miscellaneous Tasks

- Add MIT License
- Update logging level for available authentication methods
- Update ssh2 dependency to use vendored-openssl feature
- Update dependencies
- Update authentication method error message to use static string; Update log level
- Sort import
- Update logger configuration to remove timestamps
- Add rand to dependencies
- Format code
- Add tabled crate
- Update license information in Cargo.toml
- Add feature to opt-in vendored-openssl
- Update version to 0.1.1 in Cargo.toml and Cargo.lock
- Add default feature in Cargo.toml
- Add GitHub Actions workflow for building release binaries
- Fix feature name
- Revert changes to enable include-openssl in pre-built binaries

<!-- generated by git-cliff -->
