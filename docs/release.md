# Releasing OpenLynx

The release contains one binary per target with the same embedded console. GitHub Actions builds macOS for Apple Silicon and Intel, Linux for x86-64 and ARM64 (GNU and musl), and Windows for x86-64 and ARM64. The installer uses the static musl asset on Linux. Each release includes a `SHA256SUMS.txt` manifest covering every binary.

The public installer URLs `https://get.lemconn.com/openlynx.sh` and `https://get.lemconn.com/openlynx.ps1` redirect to the scripts on `master`. Merging a script change updates the installer used with the current Latest release. [Unix installer](../scripts/install.sh) · [Windows installer](../scripts/install.ps1)

## Prepare a version

1. Start a `release/vX.Y.Z` branch from the tested `master` revision. Choose a previously unused version and tag.
2. Set `[workspace.package].version` in `Cargo.toml` and `version` in `console/package.json` to `X.Y.Z`. Refresh the workspace entries in `Cargo.lock` with `cargo update -w` and inspect the diff.
3. Build with `make release-check`. This runs the Rust and console checks and exercises a release binary with local upstreams and Chromium. Review the release notes against the changes since the previous tag. [Testing guide](testing/README.md)
4. Commit, push the release branch and merge its PR into `master` after CI passes. A manual run of the release workflow on the candidate builds and validates its artifacts before publication.

## Publish a new tag

Create `vX.Y.Z` on the merged release commit. The tag event checks the console version and each binary’s `--version` against the tag. The workflow tests the packaged Linux x86-64 GNU and musl binaries, generates and rechecks the checksum manifest, then creates a new GitHub Release with generated notes and verified assets. GitHub marks this release as Latest, which the installers follow when no version is specified. The historical Nyro changelogs and GitHub Releases are publication records.

To inspect an individual download, verify its entry in `SHA256SUMS.txt` and run `openlynx --version`. On Unix, mark the downloaded binary executable before running it. For a full local acceptance run, set `OPENLYNX_BINARY` to that file’s absolute path and run `make smoke`. [Release workflow](../.github/workflows/release.yml)
