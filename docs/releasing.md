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

## Performance profiling and PGO

`litty bench [iterations]` runs the headless parser/renderer benchmark without opening a window.
`ci/pgo-build.sh` builds an instrumented binary, trains it with `litty bench`, and produces a
profile-guided optimized binary at `target/pgo/release/litty` (requires
`rustup component add llvm-tools-preview`). Set `LITTY_PROFILE=1` on a normal launch to print
startup phase timings.

## Optional CI/CD variables

These map to the secrets used by the GitHub release workflow. Mark secrets as **Protected** and
**Masked**. The tag pattern `v*` is protected (**Settings → Repository → Protected tags**), so
protected variables are available to release tag pipelines only. If a tag is not protected, protected
variables are not injected and the related step is silently skipped.

The pipeline logs a clear message when an optional secret is missing instead of failing the release.
macOS artifacts are always ad-hoc signed; Developer ID signing/notarization (which needs a paid Apple
Developer Program membership) is intentionally not part of the GitLab pipeline.

| Variable | Purpose |
| --- | --- |
| `MACOS_RUNNER_TAG` | Enables the macOS job. Set to `saas-macos-medium-m1` if the project has GitLab-hosted macOS runners (Premium/Ultimate/open-source), or to a self-hosted Mac runner tag (for example `macos-local`). When unset, the pipeline publishes Linux artifacts only. |
| `LITTY_SIGNING_KEY` | Ed25519 seed hex; writes `.sig` files for the self-updater. Must match one of the keys in `PUBLIC_KEYS` in `src/update.rs`. The current key pairs with GitLab releases; the previous key remains trusted for GitHub-mirror releases. Generate a new pair with `cargo run --release --example sign -- keygen`; keep the seed securely backed up (masked GitLab variables cannot be read back). |
| `WEBSITE_DEPLOY_HOOK` | POSTed after a release to refresh the website |
| `TAP_TOKEN` | GitHub token with `repo` scope to update `stawan15/homebrew-tap` |
| `CARGO_REGISTRY_TOKEN` | Token to run `cargo publish` |

Without these variables the pipeline still builds and publishes artifacts and unsigned checksums;
signing and the optional steps are skipped. If `MACOS_RUNNER_TAG` is set, the macOS app is built and
ad-hoc signed (no paid Apple Developer certificate or notarization required).

### Recommended variable setup

Set these as **Protected + Masked** under **Settings → CI/CD → Variables**:

| Variable | Needed for | Notes |
| --- | --- | --- |
| `LITTY_SIGNING_KEY` | `.sig` files for the self-updater | Current release-signing seed matching `PUBLIC_KEYS` in `src/update.rs`; back it up securely |
| `TAP_TOKEN` | Homebrew tap update | GitHub token with `repo` scope |
| `CARGO_REGISTRY_TOKEN` | crates.io publish | crates.io API token |
| `WEBSITE_DEPLOY_HOOK` | Website refresh | Optional deploy hook URL |

`MACOS_RUNNER_TAG=macos-local` is intentionally **not** secret and can stay unprotected; it selects
the self-hosted Mac runner.

> GitLab.com hosted macOS runners require a Premium/Ultimate plan or the GitLab open-source program.
> On GitLab Free, either leave `MACOS_RUNNER_TAG` unset for Linux-only releases, or install
> `gitlab-runner` on a Mac and register it with a tag such as `macos-local`.

## Distribution URLs

The in-app self-updater (`src/update.rs`), `install.sh`, Homebrew templates, README and package
metadata point at GitLab Releases and the GitLab Generic Package Registry as the primary download
source. The GitHub mirror release workflow remains for legacy clients (and signs with the previous
key, which new builds also trust). The self-updater checks the GitLab latest-release permalink and
downloads files from `https://gitlab.com/api/v4/projects/sutipojr%2Flitty/packages/generic/litty/<version>/<file>`,
falling back to the GitHub mirror's `releases/latest` and `releases/download/v<version>/<file>` when
GitLab is unreachable or rate-limited. All downloads still pass ed25519 signature verification.
