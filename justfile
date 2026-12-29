# `just jobs=N RECIPE` caps build and test parallelism for that run; unset leaves what the environment says, or the
# CPU count
jobs := ""
export CARGO_BUILD_JOBS := if jobs != "" { jobs } else { env_var_or_default('CARGO_BUILD_JOBS', num_cpus()) }
export NEXTEST_TEST_THREADS := if jobs != "" { jobs } else { env_var_or_default('NEXTEST_TEST_THREADS', 'num-cpus') }

# Bare `just` only lists the recipes
default:
    @just --list

# Every test. `just test --changed`: only what changed against main, where the `changedtests` tool is installed
test *flags:
    {{ if flags == "--changed" { "changedtests run" } else if flags == "" { just_executable() + " test-all" } else { error("just test: unknown " + flags + " (--changed or nothing)") } }}

# nextest runs no doc tests, so cargo test does
test-all:
    cargo nextest run --workspace --no-fail-fast
    cargo test --workspace --doc
    just fuzz-smoke

# The nightly of the fuzz recipe
nightly := "nightly-2026-11-19"
# cargo-fuzz builds for the host's own triple, not the one its binary was built for
fuzz_host_triple := `rustc -vV | sed -n 's/^host: //p'`

# libFuzzer's limits: 1 GiB of memory, no allocation over 128 MiB, 10 s an input; past one is a crash
fuzz_limits := "-rss_limit_mb=1024 -malloc_limit_mb=128 -timeout=10"

# A short run of every fuzz target from its seeds; new inputs go to fuzz/smoke
fuzz-smoke: (fuzz "command" "smoke" "-runs=20000") (fuzz "report" "smoke" "-runs=300")

# New inputs grow in fuzz/DIR/TARGET, a crash lands in fuzz/artifacts, both out of git; a finding goes to the seeds
# once fixed.
# Fuzz one target from fuzz/seeds/TARGET: `just fuzz command`
[working-directory('fuzz')]
fuzz TARGET DIR="corpus" *args:
    mkdir -p {{ DIR }}/{{ TARGET }}
    cargo +{{ nightly }} fuzz run -O --target {{ fuzz_host_triple }} {{ TARGET }} {{ DIR }}/{{ TARGET }} seeds/{{ TARGET }} -- -max_len={{ if TARGET == "report" { "262144" } else { "256" } }} {{ fuzz_limits }} {{ args }}

# Checks only, never edits. spl (https://github.com/romixlab/spirit_level) runs where it is installed
lint:
    cargo metadata --format-version 1 --locked > /dev/null
    cargo clippy --workspace --all-targets --locked -- -D warnings
    just check-wasm
    just check-server-deps
    just check-reader
    cargo fmt --all --check
    cargo deny --workspace check
    # through uv where it is not installed
    $(command -v shellcheck || echo uvx --quiet --from shellcheck-py@0.12.0.1 shellcheck) -x deploy/install.sh deploy/try/*.sh deploy/try/certbot
    if command -v spl > /dev/null; then spl check; else echo "spl is not installed: its checks are skipped"; fi

# The report format in a browser, where it packs and reads: its clippy.toml forbids what panics there
check-wasm:
    cargo clippy -p vhrd_report --target wasm32-unknown-unknown --locked -- -D warnings

# Who only reads reports builds no sender: its clippy, and no network, TLS or C in its tree
check-reader:
    cargo clippy -p vhrd_report --no-default-features --all-targets --locked -- -D warnings
    ! cargo tree --locked -p vhrd_report --no-default-features -e normal,build --target all --prefix none | grep -E '^(ureq|rustls|ring|cc) '

# The server knows nothing of the format and builds no C: it depends on neither vhrd_report nor what that brings
check-server-deps:
    ! cargo tree --locked -p vhrd_report_server -e normal,build --target all --prefix none | grep -E '^(vhrd_report|shrink_wrap|zip|png|ureq|rustls|ring|cc) '

# Format the code
fmt:
    cargo fmt --all
    if command -v taplo > /dev/null; then taplo fmt; fi

# The static binaries for a server, x86_64 and aarch64, in target/TARGET/release
build: (static "x86_64-unknown-linux-musl") (static "aarch64-unknown-linux-musl")

# The linker that comes with Rust, as everything is Rust: no C compiler for the other processor is needed.
# One static binary: `just static aarch64-unknown-linux-musl`
static TARGET:
    rustup target add {{ TARGET }}
    CARGO_TARGET_{{ uppercase(replace(TARGET, "-", "_")) }}_LINKER=rust-lld cargo build --release --locked -p vhrd_report_server --target {{ TARGET }}

# Installation on a server is deploy/install.sh, run there as root; this only says so
install:
    @echo "build with 'just build', then follow README.md, 'Run an inbox': deploy/install.sh installs on the server"

# Run deploy/install.sh in a container with systemd, nginx and sshd: needs podman, no root (deploy/try/README.md)
try-install: (static "x86_64-unknown-linux-musl")
    deploy/try/run.sh

# New security advisories on the dependencies, those of the fuzz target too
advisories:
    cargo deny --workspace check advisories
    cargo deny --manifest-path fuzz/Cargo.toml --config deny.toml check advisories
