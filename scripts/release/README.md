# Preparing downloads

Run these workflows from `main`. Build jobs have read-only repository access and
receive no Apple credentials. Signing and publication are separate operations.

1. Run **Apple signing** with **check**. This signs a temporary executable,
   verifies the signature and requests submission history. It does not submit
   the test binary or save artifacts. Tool output is suppressed, including on
   failure. Debug runs are disabled.
2. Dispatch **AG32 OpenOCD** and **AG32 fabric toolchain**. For each successful
   run, dispatch **Apple signing** again, select `ag32-openocd` or `ag32-fabric`
   and enter that build's numeric Actions run ID.
3. Use the signed macOS archives and the original Linux archives. Include
   checksums and the exact OpenOCD source archive. Confirm the archive versions
   match the release tags. Verify downloads before pinning their SHA-256 hashes
   in the CLI toolchain manifest. Never replace an already pinned release.
4. After committing the new pins, run **CLI and desktop downloads**. Use that
   build ID for **Apple signing** with `downloads`. Use the signed CLI and
   stapled app archives on macOS. Use the original Linux and Windows packages.
   The desktop downloads fetch development tools on first use.
5. Run **Desktop update feed** on the same commit. Enter the downloads and Apple
   signing run IDs. It signs the stapled Mac app tarballs, Linux Debian packages
   and Windows installer, then verifies them against the public key compiled
   into Weirdo. Publish the entire `release` artifact as assets of the latest
   stable `v<version>` release, including `latest.json` and `SHA256SUMS`. Keep
   AG32 tool releases out of the latest slot.
6. Check the release archives and licenses before publishing. Test the CLI in
   an empty store and check the installed app on each supported platform.
   Update Homebrew with the published SHA-256 hashes.

## When Apple silicon runners are unavailable

The fabric and downloads workflows can cross-compile for Apple silicon on
an Intel Mac. Select `cross_arm64` when dispatching either workflow. CI
checks the architecture of each executable and uses the native CLI to
generate the starters. Before publishing, run these checks on an Apple
silicon Mac using the actual signed downloads.

- Run `python3 scripts/check-ag32-fabric-archive.py <archive>` on the ARM64 tarball.
- Validate the app with `xcrun stapler validate Weirdo.app`. Open a starter
  in the app, run its terminal and build with the packaged CLI.
- Unpack the standalone CLI and build the starters from an empty tool store.

## Desktop links on the websites

Attach all files to a draft before publishing the stable `v<version>` release.
Publishing requests a fresh **Deploy websites** run on `main`. The build uses the
first complete public desktop release in GitHub’s release list. It requires both
Mac ZIPs, all five update packages and their signature files, `latest.json` and
`SHA256SUMS`. This checks that the files are present. The signing workflow
verifies the contents. Until a release qualifies, both sites hide the links.

If you publish through a workflow using `GITHUB_TOKEN` or add assets after
publication, run **Deploy websites** on `main` to refresh both sites. Verify
the five links on [the install page](https://docs.weirdware.net/start/install/#desktop)
and in **Get Weirdo for desktop** on the browser welcome screen. Check
**Continue on desktop** in the project menu for both folder and ZIP transfers.
For local testing, pass the JSON value of the `desktop` output from
`website.py` to `PUBLIC_DESKTOP_DOWNLOADS` for the docs and
`VITE_DESKTOP_DOWNLOADS` for the IDE build and tests.

## Apple credentials

Restrict the GitHub environment `macos-signing` to the `main` branch. Store a
base64 PKCS#12 export of one Developer ID Application identity and its private
key in `APPLE_CERTIFICATE`, with the export password in
`APPLE_CERTIFICATE_PASSWORD`. Use an App Store Connect team key. Put the Key ID
in `APPLE_API_KEY`, the Issuer ID in `APPLE_API_ISSUER` and the original multiline
key file in `APPLE_API_KEY_P8`. Never commit credentials or copy diagnostic
output containing them into an issue.

Published Developer ID signatures identify the signing organization. The private
keys and the temporary test executable are never part of the downloads.


## Desktop update key

The separate `desktop-updates` environment only allows `main`. Its
`TAURI_SIGNING_PRIVATE_KEY` contains the Tauri signing key. Keep a secure backup.
Existing installations only accept packages signed with the corresponding key.
Do not regenerate it for each release. The updater requires the signed version
to match the version in the feed. Sign after notarization and stapling, since
changing any package bytes invalidates its signature.
