set shell := ["bash", "-euo", "pipefail", "-c"]

# Fast loop: run after every edit (no Docker or network required; also lints compliance-tests)
check:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace --exclude compliance-tests
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps

# Download checksum-pinned compliance bundles into ignored compliance/cache/
fetch-compliance:
    ./compliance/fetch-assets.sh

# Start or rebuild the local KoSIT + veraPDF Docker oracle
oracle-up: fetch-compliance
    docker compose -f compliance/docker-compose.yml up -d --build --wait

# Stop and remove local Docker oracle containers
oracle-down:
    docker compose -f compliance/docker-compose.yml down -v

# Compliance loop: runs Docker-backed KoSIT + veraPDF oracle tests
test-compliance: fetch-compliance
    docker compose -f compliance/docker-compose.yml up -d --build --wait
    cargo test -p compliance-tests

# Dependency license & vulnerability gate (open-core safety)
deny:
    cargo deny check

# Full CI gate (mirrors .github/workflows/ci.yml)
ci: fetch-compliance
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    cargo test --workspace --exclude compliance-tests --locked
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
    cargo deny --locked check
    docker compose -f compliance/docker-compose.yml up -d --build --wait
    cargo test -p compliance-tests --locked
