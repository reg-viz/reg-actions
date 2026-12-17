# Rust migration

## Comparison engine

The action runs a signed native Rust binary through `action.yml`. The binary
uses the `reg_core` image comparator from reg-cli `0.19.0-rc0`, with
dependency versions recorded in `Cargo.lock`. The [vendored source and report
assets](../vendor/reg-cli/README.md) keep the comparison and report
implementations available at build time.

The host embeds [guest/reg.wasm](../guest/reg.wasm), a single-threaded
WASI Preview 1 module. Wasmtime caches the compiled code. Each invocation
gets its own store, linear memory, WASI context and bounded stderr buffer.
Guests inherit no environment variables, credentials or network access.

1. The planning instance enumerates both read-only image directories and
   checks the dimensions of matched pairs. It either completes the run
   itself or writes a sorted image inventory to a temporary directory.
2. For parallel runs the Rust host runs two independent instances on two
   host threads. They take alternating entries from the same read-only
   inventory. Each has read-only access to the inputs and writes diffs
   and a status byte per pair to its own private temporary directory.
3. After both workers succeed, a fresh instance reads their output and
   the inventory, validates the status lists, copies diffs in the sandbox,
   and generates JSON and HTML. The host publishes the portable report.
   Temporary storage must accommodate an extra copy of the diffs.

The guest compares pairs sequentially when there are fewer than two
matches, diff names collide, PNG fallback is needed or a pair's expanded
canvas exceeds 33,554,432 pixels. The pixel cutoff is a scheduling heuristic.
The serial path, planner and merger can each use 2 GiB of linear memory.
Concurrent workers have 1 GiB each. The run starts with 500 trillion fuel
units. The workers and merger each get one third of the planner's remaining
fuel. These limits cover guest execution and linear memory. Host I/O,
total process memory and elapsed time are outside those limits. A trap
fails the run. Ordinary image decode errors count as failed images.

Rebuild the embedded module after changes to the guest, its lockfile or
vendored reg_core with Rust 1.100.1 and WASI SDK 25.0:

```sh
rustup target add wasm32-wasip1
WASI_SDK_PATH=/absolute/path/to/wasi-sdk sh guest/build.sh
cargo test --locked
```

WebP supports up to 16,383 pixels per side. When a
matched image pair exceeds that limit, the action uses PNG for the diff
images in that run. Other runs use WebP.

The Rust binary stages the comparison in `__reg__`. The composite action
uploads that directory with `actions/upload-artifact`, then passes the
artifact ID to the Rust report step. A failed artifact upload produces a
warning and the report step can still finish. The configured
`report-file-path` also receives an HTML report with usable image links.

## Distribution

A composite action plus prebuilt binaries per the dprint / taplo-cli pattern.

Targets (matrix in [`.github/workflows/release.yml`](../.github/workflows/release.yml)):

- `x86_64-unknown-linux-gnu`
- `aarch64-unknown-linux-gnu` (cross-compiled via GCC)
- `x86_64-apple-darwin`
- `aarch64-apple-darwin`
- `x86_64-pc-windows-msvc`

Linux binaries require glibc 2.35 or newer (Ubuntu 22.04 or newer).

Each release publishes:

- `reg-actions-${target}.tar.gz` (containing the binary)
- `checksums.txt` (sha256)
- `checksums.txt.sig` + `checksums.txt.pem` (cosign keyless signature)
- SLSA build provenance attestation via `actions/attest-build-provenance`

`action.yml` always SHA256-verifies the download. If `cosign` is on PATH
(install via `sigstore/cosign-installer` in your workflow), it additionally
verifies the keyless signature against the release workflow's OIDC identity:

```
--certificate-identity-regexp 'https://github\.com/reg-viz/reg-actions/\.github/workflows/release\.yml@.*'
--certificate-oidc-issuer 'https://token.actions.githubusercontent.com'
```

## Publish a stable Rust version

Set `release-version.txt` to the full version before merging the release
commit to `main`. Push the annotated tag (for example, `v4.0.0`) from
that commit. The release workflow publishes signed binaries under the full
version and attaches the same artifacts to the moving `v4` release.
The action reads the full download version from its own checkout when
invoked by a major tag or commit SHA.

## Preview channel: `@rc-rust`

While the legacy JS bundle continues to power `@rc` (via `deploy-rc.yml`
pushing `dist/` to the `rc` branch), every push to `develop` also
**force-updates** a moving GitHub Release tagged `rc-rust` containing
fresh binaries for all 5 targets, signed with cosign keyless OIDC.

Try the Rust port without disturbing existing `@rc` users:

```yaml
- uses: reg-viz/reg-actions@rc-rust
  with:
    github-token: ${{ secrets.GITHUB_TOKEN }}
    image-directory-path: ./screenshots
```

The preview is a GitHub prerelease. Use `@v4` for the stable Rust release or
pin a full release version or its commit SHA for reproducible installs.

## Local development

```sh
# Run unit + e2e tests (requires no network).
cargo test --all

# Build the release binary.
cargo build --release --bin reg-actions

# Smoke test: should print `::error::load config: 'github-token' is not set`.
./target/release/reg-actions

# Lint & format.
cargo fmt --all
cargo clippy --all-targets -- -D warnings
```

## Legacy JavaScript releases

The JavaScript build workflows continue to publish the `v3` and `rc` branches.
