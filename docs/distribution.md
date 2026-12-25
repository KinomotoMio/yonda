# Releases and local packaging

## Source release

The [v0.3.0 release](https://yonda.dev/releases) includes a source archive
and four ad hoc signed packages for Apple silicon on macOS 26 or later.
The source supports all four [build targets](../README.md#install).
Use the attached source ZIP to verify the checksum in `SHA256SUMS`.

Before tagging a version, run `make check` and confirm that the workspace
version in `Cargo.toml` matches the intended tag. Check the tracked tree from
a clean source export, without any generated bindings or existing build output.

```bash
set -eu
checkout=$(mktemp -d)
git archive HEAD | tar -x -C "$checkout"
(
  cd "$checkout"
  make cli
  ./build/yonda version
  make app
  make host
  make viewer
)
```

Confirm the reported version and test the [connection steps](../README.md#connect).
Keep signing material, local build directories and notarization logs out of
the source tree and release attachments.

## Installer assets

For a binary release, start from the clean, versioned commit on Apple silicon.
Check that `origin` points to the public repository. Use an explicit ad hoc
identity to keep personal signing credentials out of the archives.

```bash
YONDA_SIGN_IDENTITY=- make release
./Scripts/prepare-installer.sh <landing page directory>
./Scripts/test-installer.sh build/release/0.3.0-macos-arm64
```

Use the current version in the last command. The preparation script archives
the committed source alongside the four binary ZIPs, refreshes `SHA256SUMS`
and embeds the hashes and release URL in `install.sh`. The test uses a temporary
home and local copies of the archives to check installation, upgrades, failure
handling and removal. It also kills the installer before each of its steps and
checks that the next run finds or restores a complete state. Apps that are open,
or that somebody else put there, have to stay as they are. A directory in the
temporary one stands in for `/Applications`. This takes two to three minutes.
Inspect the signatures and license notices before publishing.

Upload those five ZIPs, `SHA256SUMS` and `install.sh` to the matching GitHub
release. Verify the downloads before running `npx wrangler deploy` from the
repository root. The static site in `build/installer-site` serves the installer
and redirects `/releases` to GitHub. The landing page is kept in a repository of
its own. Its directory, given to the preparation script, becomes the home page.
Without one, the home page redirects to GitHub too. The page describes the
release that the installer installs, so publish the release first. Compare the script at
`https://yonda.dev/install` byte for byte with the published asset.
The hashes protect against corrupted or mismatched archives. They depend on
trust in the installer itself. Ad hoc signatures do not establish publisher
identity, and macOS may block these downloads.

## Local signing

Normal builds work without an Apple Developer account. The Apple silicon linker
provides the standalone CLI's ad hoc signature. Local app, viewer and host
builds also default to ad hoc signing, even when the keychain contains a
development certificate.

For a consistent identity across rebuilds, choose your own Apple Development
certificate from `security find-identity -v -p codesigning`. Replace the
placeholder with its SHA-1 fingerprint.

```bash
YONDA_SIGN_IDENTITY="<fingerprint>" make app
```

Use `YONDA_SIGN_IDENTITY=-` to force an ad hoc signature if your shell has
a different default. Switching identities or rebuilding an ad hoc app may
require granting macOS permissions again.

## Optional binary packaging

Use `make release` for ad hoc packages. Only `make notarize` submits
software to Apple. Both targets leave publication to the maintainer.

Use the Rust and Xcode toolchains described in [Install](../README.md#install).
Packaging uses Python 3.9 or later from `uv` or the Xcode command line tools,
with standard library modules only. Install the Rust standard library notices
with `rustup component add rust-docs` if you use a minimal Rust toolchain.

The build uses the current Mac's architecture and the version from `yonda version`.
Both targets stage their products separately from `build/Yonda.app`.

## Local test archives

```bash
make release
```

Find the four ZIPs and `SHA256SUMS` in `build/release/<version>-macos-<arch>/`.
Local archives use ad hoc signatures by default. To select a signing identity,
set `YONDA_SIGN_IDENTITY`. A signing failure stops the build. These archives
have no notarization tickets and macOS may block a downloaded copy.

## Developer ID distribution

Install a [Developer ID Application identity](https://developer.apple.com/help/account/certificates/create-developer-id-certificates/)
with its private key in the build Mac's keychain. Check the signing identity
before distributing anything. Anyone with a copy of the executable can inspect
the certificate, including its subject name and team identifier.

```bash
security find-identity -v -p codesigning
```

If more than one Developer ID Application identity is available, set
`YONDA_SIGN_IDENTITY` to the exact name or SHA-1 fingerprint for the intended
team. For a different signing team, build and notarize again with that identity.

Store credentials interactively once. Keep private keys, passwords and
credentials out of the repository, logs and shell history.

```bash
xcrun notarytool store-credentials yonda-notary
```

The following command signs the executables with the hardened runtime and
secure timestamps, **submits all four products to Apple** and waits for a result.

```bash
export YONDA_NOTARY_PROFILE=yonda-notary
make notarize
```

If Apple rejects a submission, use the submission ID printed by the build
to inspect the report. Replace `<id>` with that value.

```bash
xcrun notarytool log <id> --keychain-profile "$YONDA_NOTARY_PROFILE"
```

After acceptance the build staples tickets to both apps, repackages them,
and checks fresh extractions. The standalone host and CLI may need network
access on first launch to retrieve their tickets. See Apple's
[notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow/).

## License files

Each binary ZIP includes a companion directory named after the product with the suffix
`-Licenses`. Keep it alongside the product when redistributing the ZIP.

| File | Contents |
|---|---|
| `LICENSE-MIT` and `LICENSE-APACHE` | The two license options for Yonda. Recipients may choose either. |
| `THIRD-PARTY.txt` | The combined CLI and app dependency inventory, versioned source links, license expressions and indexed notices. |
| `Rust-library.html` | Copyright and license information for the build toolchain's Rust standard library. |

`Scripts/package-licenses.py` reads the locked Cargo dependency trees for
`yonda-cli` and `yonda-ffi` and includes the Swift template generator.
The list covers all products together and includes some build-time macros.
It indexes license files supplied with the crates, including nested notices.
The UniFFI entries link to the corresponding source archives under MPL 2.0.
Review upstream notices and source availability whenever dependencies change.

## Final checks for binary distribution

Use only the ZIPs in `build/notarized/<version>-macos-<arch>/` for Developer ID
distribution. Confirm the build completed successfully for the intended version.
A previous successful build may still be present after a failure.

1. Run `shasum -a 256 -c SHA256SUMS` in the directory with all four ZIPs.
2. Extract each ZIP into a clean directory. Check the included licenses and
   verify both apps with `xcrun stapler validate` and `syspolicy_check distribution`.
   Verify the standalone executables with `codesign --verify --strict --check-notarization`.
3. Follow [Connect](../README.md#connect) on two Macs. Check a real window,
   keyboard input and pointer control with the full app and the standalone pair.
   The automated loopback test uses a generated test pattern.
4. Distribute the matching `SHA256SUMS` with the ZIPs. Changing even a companion
   text file changes the ZIP checksum.
