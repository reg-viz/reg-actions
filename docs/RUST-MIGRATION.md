# Rust migration

## Comparison engine

The action runs a signed native Rust binary through `action.yml`. The binary
uses the `reg_core` image comparator from reg-cli `0.19.0-rc0`, with
dependency versions recorded in `Cargo.lock`. The [vendored source and report
assets](../vendor/reg-cli/README.md) keep the comparison and report
implementations available at build time.

Native comparison handles images whose decoded size exceeded the previous
Wasm guest memory limit. WebP supports up to 16,383 pixels per side. When a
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
- `aarch64-unknown-linux-gnu` (via `cross`)
- `x86_64-apple-darwin`
- `aarch64-apple-darwin`
- `x86_64-pc-windows-msvc`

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

Notes:
- Marked as a GitHub *prerelease* so it never appears as "Latest".
- Tag is force-replaced (delete + recreate) on every `develop` push, so
  pinning a SHA via Dependabot/Renovate is recommended for production
  consumers — `@rc-rust` is for try-it-out and dogfooding only.
- Once Phase 7 cutover lands, the regular `@rc` channel will switch to
  the Rust binary and `@rc-rust` will be retired.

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

## Dropping the legacy JS bundle

The legacy JS implementation is kept on disk during the migration. Once
Phase 7 confirms parity, run:

```sh
git rm -r src/*.ts dist/ package.json pnpm-lock.yaml tsconfig.json
git rm .github/workflows/test.yml          # superseded by rust.yml + rust-self-test.yml
git rm .github/workflows/deploy.yml        # superseded by release.yml
git rm .github/workflows/deploy-rc.yml     # superseded by release.yml
```

…and remove the corresponding entries from `.gitignore`.
