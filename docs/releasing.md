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
   - `macos` builds the universal `.dmg` and both macOS tarballs on `saas-macos-medium-m1`.
   - `linux_x86_64` and `linux_aarch64` build `.tar.gz`, `.deb`, and `.rpm`.
   - `publish` signs (if configured), writes `SHA256SUMS` and package-manager manifests, uploads every
     artifact to the Generic Package Registry, and creates a GitLab Release with asset links.

Artifacts are downloadable from the **Releases** page (Deploy → Releases → tag) and the **Package
Registry** (`packages/generic/litty/<version>/<file>`).

## Optional CI/CD variables

These map to the secrets used by the GitHub release workflow. Mark secrets as **Masked**; if you
want them available on tags, either protect the tag pattern `v*` or leave them **Unprotected**.

| Variable | Purpose |
| --- | --- |
| `MACOS_RUNNER_TAG` | Enables the macOS job. Set to `saas-macos-medium-m1` if the project has GitLab-hosted macOS runners (Premium/Ultimate/open-source), or to a self-hosted Mac runner tag (for example `macos-local`). When unset, the pipeline publishes Linux artifacts only. |
| `LITTY_SIGNING_KEY` | Ed25519 seed hex; writes `.sig` files for the self-updater |
| `MACOS_CERT_P12` | Base64-encoded Developer ID `.p12` to sign/notarize the macOS app |
| `MACOS_CERT_PASSWORD` | Password for `MACOS_CERT_P12` |
| `NOTARY_APPLE_ID` / `NOTARY_TEAM_ID` / `NOTARY_PASSWORD` | Apple notarization credentials |
| `WEBSITE_DEPLOY_HOOK` | POSTed after a release to refresh the website |
| `TAP_TOKEN` | GitHub token with `repo` scope to update `stawan15/homebrew-tap` |
| `CARGO_REGISTRY_TOKEN` | Token to run `cargo publish` |

Without these variables the pipeline still builds and publishes Linux artifacts and unsigned
checksums; macOS and the optional steps are skipped. If `MACOS_RUNNER_TAG` is set, the macOS app is
built and ad-hoc signed unless `MACOS_CERT_P12`/notary credentials are configured.

> GitLab.com hosted macOS runners require a Premium/Ultimate plan or the GitLab open-source program.
> On GitLab Free, either leave `MACOS_RUNNER_TAG` unset for Linux-only releases, or install
> `gitlab-runner` on a Mac and register it with a tag such as `macos-local`.

## Note on install URLs

The in-app self-updater (`src/update.rs`), `install.sh`, and the Homebrew templates currently point
at GitHub Releases. This GitLab pipeline publishes to GitLab Releases and the GitLab Package
Registry; update those URLs separately if GitLab should become the primary distribution host.
