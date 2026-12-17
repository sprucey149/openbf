# Release Signing and Versioned Update Contract

## Verify a download

The launcher checks every update by itself. To check the first download by
hand, get `SHA256SUMS.txt` and `SHA256SUMS.txt.minisig` from the same release,
then:

1. Check the signature with [minisign](https://jedisct1.github.io/minisign/):

   ```sh
   minisign -Vm SHA256SUMS.txt -P RWSU6VwSxGL/41MXdM0wyfsbKc4ALZEvFhSExZ4vhLTKTKdFZGAEHiTr
   ```

   It must print `Signature and comment signature verified`, and the trusted
   comment must name the release's tag (`tag:vX.Y.Z`).
2. Check the archive against `SHA256SUMS.txt`:

   | System | Command |
   |---|---|
   | Linux | `sha256sum -c --ignore-missing SHA256SUMS.txt` |
   | macOS | `shasum -a 256 openbf-macos-arm64.tar.gz` |
   | Windows (PowerShell) | `Get-FileHash openbf-windows-x64.zip` |

   On macOS and Windows, compare the hash with the archive's line in
   `SHA256SUMS.txt` (Windows prints it in capitals).

The rest of this page is the contract for maintainers.

This document defines the exact wire and filesystem contract between the public
release workflow (`.github/workflows/release.yml`) and the launcher updater
(`engine/crates/launcher/src/updater/`).

## Release Tags

Release tags must strictly match `vMAJOR.MINOR.PATCH` (for example `v0.2.0`,
no `-rc` suffix) and must equal `v` + the workspace version in
`engine/Cargo.toml` on a commit reachable from `main`. Pushing the tag is the
release: when every build, smoke check and signature check passes, the
workflow publishes it as the latest release with no further step. The launcher installs each update to `versions/<tag>/` and
only treats valid version names as version folders; the release workflow
refuses any other tag and requires curated notes at
`docs/release-notes/<tag>.md` (never auto-generated notes).

## Required Release Assets

Every published GitHub Release on `sprucey149/openbf` must include:

1. Platform archive(s):
   - `openbf-windows-x64.zip`
   - `openbf-linux-x64.tar.gz`
   - `openbf-macos-arm64.tar.gz`
2. `release-manifest.json` (mandatory; updates fail closed if absent), written
   by `cargo xtask release manifest` (engine/xtask) from the platform archives:
   - `version`: must equal the exact release tag (e.g. `"v0.2.0"`).
   - `full_tree`: `true`. Each platform list names every file of the install
     tree. Manifests without it are never used for delta updates; the
     launcher installs the full archive instead.
   - `min_launcher_version`: minimum launcher SemVer required to apply the
     release cleanly.
   - `bake_versions`: map of asset-bake group names to integer format versions
     read from `engine/crates/bake/src/versions.rs`.
   - `platforms`: map of `"windows-x64"`, `"linux-x64"`, `"macos-arm64"` to
     arrays of `{ rel_path, sha256, size, executable, zurl, zsize, zsha256 }`.
     `sha256` and `size` describe the installed file; `zurl`, `zsize` and
     `zsha256` describe its own zstd compressed asset. Every file has one:
     `cargo xtask release stage` writes each file of the packed archive to
     the delta folder compressed (level 19), and `release manifest` fails if
     any file lacks its asset or an asset matches no file. Asset names are
     `openbf-<platform>-<name>.zst` for the launcher, engine, baker, ffmpeg,
     `THIRD_PARTY_LICENSES.txt` and the macOS bundle seal (`CodeResources`),
     and `openbf-<platform>--` plus the file's path with `/` written `--`,
     then `.zst`, for every other file (for example
     `openbf-linux-x64--licenses--FFMPEG_NOTICE.txt.zst`); see `asset_name`
     in `engine/xtask/src/release/manifest.rs`.
   - The old uncompressed `url` field is left out. A v0.2.0 launcher reads
     it as empty and installs the full archive, which is smaller than its
     files uncompressed. Releases since v0.3.0 upload no uncompressed
     per-file copies; the manifest step refuses one as a stray asset.
   - `archive_sizes`: map of platform to the size of its archive. The
     launcher downloads the changed files' zst assets, unpacks each (never
     past `size`) and checks `zsha256` and `sha256`; when the changed files'
     `zsize` total is not smaller than the archive, it installs the archive
     instead. The size is read from the manifest, which is checked against
     the signed `SHA256SUMS.txt`, never from the unsigned GitHub API data.
   - Every platform archive includes `THIRD_PARTY_LICENSES.txt` (generated via
     `cargo-about generate --fail`, so a crate licence missing from
     `engine/about.toml` stops the release) and the bundled FFmpeg's notices: `licenses/FFMPEG_LICENSE.LGPL` and
     `licenses/FFMPEG_NOTICE.txt` (source links, hashes and configure line,
     also appended to `THIRD_PARTY_LICENSES.txt`).
   - Every platform bundles `bin/ffmpeg(.exe)`, so players install nothing for
     setup. It is a small LGPL 2.1+ FFmpeg with libvorbis that
     `cargo xtask release ffmpeg build` builds from pinned, hash-checked source: the
     `build-ffmpeg` job builds linux-x64 and cross-builds windows-x64 with
     mingw-w64; the macOS job builds macos-arm64 for macOS 11 and later and
     checks that with `otool`. `cargo xtask release ffmpeg check` runs each binary (LGPL
     licence, no GPL, version 3 or nonfree switches, every component the bake
     uses, real encodes and a real MPEG-PS movie decode) before staging, staging and
     smoke-check refuse an FFmpeg without its licence and source notice, and
     the manifest step fails if any platform lacks it. The three source
     tarballs are attached to the release.
   - On macOS, paths live under `OpenBF.app/Contents/...` (the updater also
     accepts legacy `Contents/...` entries).
   - Archives must hold only regular files and folders. The launcher does not
     unpack links, so `cargo xtask release stage` refuses links, enforces a
     forbidden-extension asset guard, and the manifest generator fails on any
     link.
   - Releases after v0.2.0 bundle no Python: setup makes the missions in the
     launcher itself. Smoke-check refuses an archive with `bin/python/` or a
     CPython licence. Updating from v0.2.0 works because each version is its
     own folder: the new one simply has no `bin/python`, and v0.2.0 keeps its
     own for a rollback.
3. `SHA256SUMS.txt`:
   - Lowercase SHA-256 checksums covering `release-manifest.json`, every
     platform archive, and every individual delta asset.
4. `SHA256SUMS.txt.minisig`:
   - Minisign Ed25519 signature over `SHA256SUMS.txt`.

## Minisign Signature & Anti-Replay Contract

Release signing must bind the exact release tag in the minisign **trusted
comment** so an older signed release cannot be replayed under a newer GitHub
Release tag:

```sh
minisign -Sm SHA256SUMS.txt -s "$MINISIGN_KEY" -t "timestamp:$(date -u +%s)	file:SHA256SUMS.txt	tag:${TAG}"
```

The `publish` job runs inside the GitHub `release` environment
(`permissions: contents: write`). `MINISIGN_SECRET_KEY` is an environment
secret of that environment, holding a password-less minisign secret key
(`minisign -G -W`). There is no repository-level copy of the secret: a
repository secret is readable by any workflow run, so it must stay deleted.
The environment's settings are:

- Deployment branches and tags: selected tags matching `v*` only. Do not use
  "protected branches only", which blocks tag runs.
- No required reviewer, so a tag publishes without anyone waiting on it.
  Adding the maintainer as a required reviewer would hold each release until
  approved, before the secret is readable.

If the secret is empty, the workflow fails closed rather than publishing an
unsigned release.

Two checks stop a release whose launcher could never update:

- The `verify` job runs `cargo xtask release keys check --min 2`, which fails
  unless `EMBEDDED_SIGNING_PUBKEYS` holds at least the release key and the
  spare.
- After signing, the `publish` job verifies `SHA256SUMS.txt.minisig` with
  `minisign -V` against the first embedded key (the release key) and checks
  the trusted comment binds `tag:<TAG>`. If the secret holds any other key,
  the job fails before anything is uploaded. Only the signing step can read
  the secret, and nothing derived from it is printed.

The job then publishes the GitHub Release directly as the latest release
(`draft: false`, `make_latest: true`) with the curated
`docs/release-notes/<tag>.md` as its notes. Launchers see it at once, so tag
only a commit that is ready to ship.

The matching public key and a spare for rotation are in
`EMBEDDED_SIGNING_PUBKEYS`:

| Key | minisign key ID | Where the secret half lives |
|---|---|---|
| Release | `E3FF62C4125CE994` | the `release` environment's `MINISIGN_SECRET_KEY` |
| Spare | `436ADF91EE9A625E` | offline with the maintainer, never in CI |

To rotate after a lost or leaked release key: put the spare's secret key in
`MINISIGN_SECRET_KEY`, remove the old key from `EMBEDDED_SIGNING_PUBKEYS`, add
a new spare, and release. Launchers already in use accept the spare's
signature, so they update to the build that drops the old key.

The launcher enforces:

- Every signature is verified against `EMBEDDED_SIGNING_PUBKEYS` (supporting
  both `Ed` and prehashed `ED` minisign modes, key-ID matching, and multi-key
  rotation with a spare embedded public key).
- When `EMBEDDED_SIGNING_PUBKEYS` is empty, verification fails closed and the
  UI hides the update controls.
- The verified `trusted comment` must contain a whitespace-delimited token
  `tag:<TAG>` (or `release:<TAG>`) that **exact-matches** the release's
  `tag_name` string (no SemVer coercion; `v0.2.0-rc1` does not match `v0.2.0`).
- `release-manifest.json` must be listed in the signed `SHA256SUMS.txt`, its
  SHA-256 must match, and `manifest.version` must exact-match `tag_name`.
- All API and asset URLs must use `https://` and stay on pinned GitHub release
  hosts across every redirect hop (max 3 hops).

## Versioned Install Layout & Rollback

Installed releases live in immutable per-version folders under `<install_root>`:

```text
<install_root>/
  OpenBF(.exe)              # Initial root launcher (or OpenBF.app on macOS)
  current.json              # Atomic pointer { current, previous, pending_health, boot_attempts }
  versions/
    v0.2.0/
      OpenBF(.exe)          # Or OpenBF.app/Contents/MacOS/OpenBF on macOS
      bin/                  # Or OpenBF.app/Contents/Resources/bin/ on macOS
        openbf-engine(.exe)
        openbf-bake(.exe)
        ffmpeg(.exe)        # the LGPL FFmpeg setup uses (cargo xtask release ffmpeg)
      .healthy              # Written only after the first presented UI frame
  openbf_data/              # Portable player data, saves, mods, built game/pak
```

- A delta update stages exactly the files the manifest lists into
  `versions/<tag>.staging.<pid>/`: files whose hash matches the active version
  are linked or copied from it, changed files are downloaded from their
  `zurl` (or a plain `url` in older manifests) and unpacked, and the
  launcher installs the full archive instead if a changed file has neither
  or the changed files are not smaller than the archive. A failed or bad
  per-file download removes the staging folder and installs the archive
  instead (unless the player cancelled); the active version is untouched
  until a new one is promoted. Nothing
  unlisted is carried over. The folder is then promoted to `versions/<tag>/`
  and `current.json` is replaced atomically.
- If a newly installed version fails to spawn or crashes before presenting its
  first frame (never writing `.healthy`), startup automatically rolls back to
  `previous` (or removes `current.json` when rolling back the first versioned
  update to root), deletes the broken folder, and records the failed tag so it
  is not re-offered until a newer release ships.
