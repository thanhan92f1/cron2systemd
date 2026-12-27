# Contributing

Thanks for your interest in improving cron2systemd!

## Ground rules

* Open an issue first for larger changes so the approach can be discussed.
* Keep the public library API small; new options should be useful to more
  than one person.
* Every behaviour change needs a test. Translation changes need a row in the
  table-driven tests in `src/schedule.rs`; whole-crontab changes need a golden
  file under `tests/golden/`.

## Development

```sh
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test
```

On Linux you can additionally cross-check translations against systemd:

```sh
CRON2SYSTEMD_SYSTEMD_ANALYZE=1 cargo test --test systemd_analyze
```

### Golden files

`tests/golden/NAME.crontab` is converted with the arguments listed in
`NAME.args` (one per line). The expected standard output, standard error and
exit status live in `NAME.stdout`, `NAME.stderr` and `NAME.status` (missing
files mean empty output / status 0). When a golden test fails, the actual
output is written to `target/tmp/golden-actual/`; review it carefully before
copying it over the expected files.

## Commit and PR style

* Write descriptive commit messages in the imperative mood.
* Update `CHANGELOG.md` under "Unreleased".
* CI (fmt, clippy, tests on Linux/macOS/Windows, MSRV) must be green.

By contributing you agree that your contributions are dual licensed under
MIT OR Apache-2.0, without any additional terms or conditions.
