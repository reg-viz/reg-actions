# Rust migration

## Comparison engine

The action runs a signed native Rust binary through `action.yml`. The binary
uses the `reg_core` image comparator from reg-cli `0.19.0-rc0`, with
dependency versions recorded in `Cargo.lock`. The [vendored source and report
assets](../vendor/reg-cli/README.md) keep the comparison and report
implementations available at build time.

The host embeds [guest/reg.wasm](../guest/reg.wasm). Each comparison runs
the complete reg_core pipeline with fresh shared memory. The WASI Preview 1
guest enumerates images, checks dimensions, compares pairs, writes diffs
and generates JSON and HTML. For two or more matched pairs the guest
uses two Rayon workers. Each worker processes one pair per full batch.
The coordinator writes the diffs before starting the next batch. Runs
that require PNG fallback use sequential comparison to conserve memory.

The host implements WASI thread-spawn with two worker slots. Each worker
has its own Wasmtime store and WASI context with the same directory
mappings. Workers share the module's linear memory and cannot spawn more
threads. The coordinator transfers a third of the run's fuel to each worker.
The Action CLI exits on a trap because other guest threads may be blocked
waiting for the failed worker.

Wasmtime 51 classifies shared memory as [Tier 2](https://docs.wasmtime.dev/stability-tiers.html#tier-2).
The runtime does not promise security backports for this feature. Review
the runtime version when updating the embedded guest.

The host grants read-only access to the two staged input directories and
read-write access to the diff directory and a temporary report directory.
It passes comparison options as JSON and captures stderr in a bounded buffer.
The guest inherits no environment variables, GitHub credentials or network
access. GitHub requests, artifact staging and publishing the portable report
remain host operations.

Each run has a 2 GiB linear memory limit and 500 trillion Wasmtime fuel
units. Fuel bounds execution work, not elapsed time. These limits do not
cover host I/O or total process memory. A trap aborts the comparison.
Ordinary image decode errors count as failed images.

Rebuild the embedded module after changes to the guest, its lockfile or
vendored reg_core with Rust 1.100.1 and WASI SDK 25.0:

```sh
rustup target add wasm32-wasip1-threads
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
