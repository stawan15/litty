# Releasing litty (GitLab CI)

Releases are built and published by `.gitlab-ci.yml`, mirroring `.github/workflows/release.yml`.
Pushing a `v*` tag starts a release pipeline.

## Steps

1. Bump `version` in `Cargo.toml` (and `Cargo.lock` with `cargo check`), merge it into `master`.
2. Optionally add CI/CD variables under **Settings → CI/CD → Variables** (see below).
3. Create and push the tag:

   ```sh
   git tag v0.8.6
   git push origin v0.8.6
   ```

4. Watch the tag pipeline at **CI/CD → Pipelines**:
   - `verify_tag` fails if the tag does not match `Cargo.toml`.
   - `macos` builds the universal `.dmg` and both macOS tarballs on the runner named by `MACOS_RUNNER_TAG`.
   - `linux_x86_64` and `linux_aarch64` build `.tar.gz`, `.deb`, and `.rpm`.
   - `publish` signs (if configured), writes `SHA256SUMS` and package-manager manifests, uploads every
     artifact to the Generic Package Registry, and creates a GitLab Release with asset links.

Artifacts are downloadable from the **Releases** page (Deploy → Releases → tag) and the **Package
Registry** (`packages/generic/litty/<version>/<file>`).

## Optional CI/CD variables

These map to the secrets used by the GitHub release workflow. Mark secrets as **Protected** and
**Masked**. The tag pattern `v*` is protected (**Settings → Repository → Protected tags**), so
protected variables are available to release tag pipelines only. If a tag is not protected, protected
variables are not injected and the related step is silently skipped.

The pipeline logs a clear message when an optional secret is missing instead of failing the release.

| Variable | Purpose |
| --- | --- |
| `MACOS_RUNNER_TAG` | Enables the macOS job. Set to `saas-macos-medium-m1` if the project has GitLab-hosted macOS runners (Premium/Ultimate/open-source), or to a self-hosted Mac runner tag (for example `macos-local`). When unset, the pipeline publishes Linux artifacts only. |
| `LITTY_SIGNING_KEY` | Ed25519 seed hex; writes `.sig` files for the self-updater. Must match `PUBLIC_KEY` in `src/update.rs` (the same seed as the GitHub `UPDATE_SIGNING_KEY` secret). Generate a new pair with `cargo run --release --example sign -- keygen`, but rotating the key requires updating `PUBLIC_KEY` and shipping that version before old clients can verify the new `.sig` files. |
| `MACOS_CERT_P12` | Base64-encoded Developer ID `.p12` to sign/notarize the macOS app |
| `MACOS_CERT_PASSWORD` | Password for `MACOS_CERT_P12` |
| `NOTARY_APPLE_ID` / `NOTARY_TEAM_ID` / `NOTARY_PASSWORD` | Apple notarization credentials |
| `WEBSITE_DEPLOY_HOOK` | POSTed after a release to refresh the website |
| `TAP_TOKEN` | GitHub token with `repo` scope to update `stawan15/homebrew-tap` |
| `CARGO_REGISTRY_TOKEN` | Token to run `cargo publish` |

Without these variables the pipeline still builds and publishes artifacts and unsigned checksums;
signing and the optional steps are skipped. If `MACOS_RUNNER_TAG` is set, the macOS app is built and
ad-hoc signed unless `MACOS_CERT_P12`/notary credentials are configured.

### Recommended variable setup

Set these as **Protected + Masked** under **Settings → CI/CD → Variables**:

| Variable | Needed for | Notes |
| --- | --- | --- |
| `LITTY_SIGNING_KEY` | `.sig` files for the self-updater | Reuse the seed matching `PUBLIC_KEY` in `src/update.rs`; do not rotate casually |
| `MACOS_CERT_P12` + `MACOS_CERT_PASSWORD` | Developer ID codesigning | Base64 of a `.p12` containing a Developer ID Application identity |
| `NOTARY_APPLE_ID` + `NOTARY_TEAM_ID` + `NOTARY_PASSWORD` | macOS notarization | Optional even with a Developer ID cert |
| `TAP_TOKEN` | Homebrew tap update | GitHub token with `repo` scope |
| `CARGO_REGISTRY_TOKEN` | crates.io publish | crates.io API token |
| `WEBSITE_DEPLOY_HOOK` | Website refresh | Optional deploy hook URL |

`MACOS_RUNNER_TAG=macos-local` is intentionally **not** secret and can stay unprotected; it selects
the self-hosted Mac runner.

> GitLab.com hosted macOS runners require a Premium/Ultimate plan or the GitLab open-source program.
> On GitLab Free, either leave `MACOS_RUNNER_TAG` unset for Linux-only releases, or install
> `gitlab-runner` on a Mac and register it with a tag such as `macos-local`.

## Note on install URLs

The in-app self-updater (`src/update.rs`), `install.sh`, and the Homebrew templates currently point
at GitHub Releases. This GitLab pipeline publishes to GitLab Releases and the GitLab Package
Registry; update those URLs separately if GitLab should become the primary distribution host.
