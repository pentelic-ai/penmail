# Releasing Penmail

Every release is built, signed, notarized and published from Dylan's Mac. There is no hosted CI and there are no GitHub Actions (pentelic.ai `docs/BUILD.md`, "HARD RULE").

```
scripts/release.sh 0.1.0-beta.1 --channel beta            # a public beta
scripts/release.sh 0.1.0                                  # a stable release
scripts/release.sh 0.1.0 --draft                          # GitHub release stays a draft
scripts/release.sh 0.1.0 --dist                           # fat-LTO build (smaller binary, slower link)
scripts/release.sh 0.1.0-beta.1 --channel beta --dry-run  # everything local: no tag, release or site branch
```

## What a release does

`scripts/release.sh <version> [--channel beta|stable] [--draft] [--dry-run] [--dist]` runs these steps in order, printing each step's wall time and a final `build Xm Ys, notarize Xm Ys` summary:

1. **Checks the tree:** clean, on `main`, equal to `origin/main`, and the tag `v<version>` is unused.
2. **Reads the release notes** from the `## <version>` section of `CHANGELOG.md`, and stops if that section is missing.
3. **Runs `scripts/check.sh --release --notarize`** with the summary in `.local-ci/`:
   1. Rune pins, fmt, clippy and tests.
   2. `scripts/bundle.sh --notarize`:
      - a universal release build linked against Sparkle;
      - `Info.plist` with:
        - the version (`CFBundleShortVersionString` = `<version>`, `CFBundleVersion` = the commit count on `main`);
        - the feed;
        - the EdDSA public key;
      - Sparkle embedded in `Contents/Frameworks`;
      - inside-out Developer ID signing with the hardened runtime;
      - notarization (`pentelic-notary`) and stapling.
4. **Builds `build/release/<version>/Penmail-<version>.dmg`** with `scripts/make-dmg.sh`, then signs, notarizes and staples it. It then verifies the app and the DMG with `codesign --verify --deep --strict`, `spctl` and `stapler validate`.
5. **Updates the appcast:**
   1. Signs the DMG for Sparkle (`sign_update`, EdDSA).
   2. Adds an item to the appcast with the Markdown notes embedded (`scripts/appcast.py`).
   3. Signs the whole feed (`sign_update appcast.xml`), then verifies both signatures.
6. **Creates the GitHub release** with `gh release create v<version> Penmail-<version>.dmg Penmail-<version>.dmg.sha256`. It's a prerelease on the beta channel, and a draft with `--draft`.
7. **Commits the appcast** to a new branch `penmail/appcast-<version>` in the site repo (`/Users/dylan/DEV/pentelic.ai/site`, file `public/penmail/appcast.xml`) and pushes it. **It does not release the site.**

### Making the update live

Updates reach people when the site branch is merged and the site is released with `site/scripts/release.sh`. Order matters:

1. Publish the GitHub release first. With `--draft`, publish the draft, because the appcast points at its download URL.
2. Then merge and release the site.

An appcast that names a DMG that isn't downloadable yet produces a failed update for everyone who checks in between.

The site's download page switches on by itself once a GitHub release with a `.dmg` exists. It prefers the newest non-prerelease.

## Build profiles and expected times

`scripts/bundle.sh` builds `aarch64-apple-darwin` and `x86_64-apple-darwin` in parallel using separate target directories (`target/rel-aarch64` and `target/rel-x86_64`, or `$CARGO_TARGET_DIR/rel-*`) so Cargo's build-directory lock does not serialise them. Incremental artefacts are preserved across runs (no `cargo clean`, stable `MACOSX_DEPLOYMENT_TARGET=15.0` and feature set, and `scripts/check.sh` unsets `PENMAIL_VERSION` during debug `clippy` and `test` so version bumps do not invalidate the debug cache).

By default, releases use `[profile.release]` (`opt-level = "z"`, `lto = "thin"`, `codegen-units = 16`, `strip = true`, `panic = "abort"`), with `opt-level = 3` kept for hot rendering, text shaping, layout, PNG, crypto and SQLite crates and `opt-level = "s"` for `rune`. Pass `--dist` to `scripts/release.sh` or `scripts/bundle.sh` to build with `[profile.dist]` (`lto = "fat"`, `codegen-units = 1`) when maximum binary-size reduction is wanted.

### Expected wall times (local Mac)

| Scenario | Total | Breakdown (`release.sh` summary) | Notes |
|---|---|---|---|
| Cold universal compile (`scripts/bundle.sh`, empty release targets) | ~2m 22s (compile) | arm64 ~2m 21s, x86_64 ~2m 20s in parallel | Previously ~9-12m+ sequentially with fat LTO |
| Code-change release (one `.rs` file edited, warm deps, `--dry-run`) | ~3m | `build 1m 33s, notarize 1m 19s` (measured: 2m 52s) | Parallel `penmail` compile/link ~75s (arm64 75.5s, x86_64 72.8s) |
| Repeat release (no Rust changes, cached artefacts, `--dry-run`) | ~1.5m | `build 0m 13s, notarize 1m 14s` (measured: 1m 27s) | Cargo build 0.3s; dominated by Apple notarization |
| `--dist` release (`[profile.dist]`, fat LTO) | ~6-8m+ | Parallel fat-LTO link ~4-5m incremental per arch | Use for major public releases if smaller download size matters |

Apple's notarization queue usually takes 1-2 minutes combined for the `.app` and `.dmg`, though it can occasionally take longer when Apple's servers are busy.

### Thin LTO vs fat LTO measurements

Measured on `ca44a5f` (macOS arm64 host; runtime numbers are medians of 7 paired alternating runs built with `--features tooling`):

| Metric | Fat LTO (`[profile.dist]`, `codegen-units = 1`) | Thin LTO (`[profile.release]`, `codegen-units = 16`) | Delta |
|---|---|---|---|
| Universal binary (`lipo`, unsigned) | 81,378,432 B (77.61 MiB, signed baseline) | 95,653,008 B (91.22 MiB; signed: 95,831,056 B / 91.39 MiB) | +17.5% (+17.8% signed) |
| Notarized DMG | 38,865,646 B (37.07 MiB) | 42,961,645 B (40.97 MiB) | +10.5% |
| Cold-start proxy (`--scene inbox --snap`) | 76.4 ms wall / 9.08 ms first frame | 73.7 ms wall / 8.53 ms first frame | -3.5% wall / -6.1% first frame |
| 10k-message scroll @ 120 fps (8.33 ms budget) | 1.175 ms p50 / 1.788 ms p95 / 2.171 ms p99 (0/1,673 over budget) | 1.133 ms p50 / 1.833 ms p95 / 2.152 ms p99 (0/1,673 over budget) | 0 frame-budget misses |

Because the universal binary grew by more than 15%, `[profile.dist]` (`--dist`) retains the fat-LTO option while default releases use the fast thin-LTO profile.

### Binary size and `cargo bloat` (WP-7)

Measured on `67a9403` (macOS arm64, `MACOSX_DEPLOYMENT_TARGET=15.0`) before and after trimming `rune` (`default-features = false`, keeping `accessibility`, `metal-backend`, `png`, `svg`, `native-file-dialog`) and `objc2-*` default features, dropping Rune's duplicate embedded Inter faces (~1.25 MB, byte-identical to `app/penmail/assets/fonts/Inter-*.ttf`), enabling `-Wl,-dead_strip_dylibs` and `-Wl,-no_exported_symbols` (with `-Wl,-needed_framework,WebKit` and `UserNotifications`) in `app/penmail/build.rs`, and switching `[profile.release]` to the hybrid size-optimised profile:

| Metric | Before | After | Delta |
|---|---|---|---|
| arm64 `[profile.release]` (thin LTO, stripped) | 46,857,120 B (46.86 MB / 44.69 MiB) | 31,261,312 B (31.26 MB / 29.81 MiB) | -15.60 MB (-33.3%) |
| arm64 `[profile.dist]` (fat LTO, stripped) | 39,469,296 B (39.47 MB / 37.64 MiB) | 26,814,512 B (26.81 MB / 25.57 MiB) | -12.65 MB (-32.1%) |
| `.text` total (`cargo bloat --release --crates -p penmail`) | 29.9 MiB | 17.5 MiB | -12.4 MiB (-41.5%) |
| Normal dependency crates (`cargo tree -p penmail -e normal`) | 502 | 474 | -28 crates |
| Embedded `Inter-*.ttf` copies (thin LTO) | 2 | 1 | -1.25 MB |
| Linked system frameworks/libs (`otool -L`, excl. Swift runtime) | 31 | 21 | -10 frameworks/libs |
| 10k-message scroll @ 120 fps (`scroll-10k.json`, 8.33 ms budget) | 0.153 ms p50 / 0.651 ms p95 / 0.737 ms p99 (0/1,139 over) | 0.228 ms p50 / 0.839 ms p95 / 0.945 ms p99 (0/1,139 over) | 0 frame-budget misses |
| 10k-message j/k @ 120 fps (`jk.json`, 8.33 ms budget) | 0.313 ms p50 / 0.580 ms p95 / 1.794 ms p99 (0/959 over) | 0.389 ms p50 / 0.618 ms p95 / 2.022 ms p99 (0/959 over) | 0 frame-budget misses |

`otool -L` no longer lists `AudioToolbox`, `CoreAudio`, `CloudKit`, `CoreData`, `CoreImage`, `JavaScriptCore`, `ServiceManagement`, `ApplicationServices`, `IOSurface`, or `libiconv.2.dylib`. `AVFoundation` and `CoreMedia` remain linked (4 symbols each) because upstream Rune's windowed host unconditionally calls `rune_media::video::enable_playback()` at startup.

Top crates from `cargo bloat --release --crates -p penmail` (unstripped `.text` analysis; `symphonia_*` and `opuscule` are removed completely):

| Crate | Before `.text` | After `.text` |
|---|---|---|
| `rune` | 5.7 MiB | 4.2 MiB |
| `penmail` | 5.2 MiB | 1.1 MiB |
| `std` | 2.5 MiB | 1.4 MiB |
| `[Unknown]` (SQLCipher C + Swift bridge) | 1.5 MiB | 2.0 MiB |
| `rune_text` | 1.5 MiB | 1.4 MiB |
| `naga` | 1.2 MiB | 595.6 KiB |
| `wgpu_core` | 1.0 MiB | 461.6 KiB |
| `tokio` | 1.0 MiB | 356.8 KiB |
| `pm_sync` | 680.2 KiB | 312.3 KiB |
| `pm_store` | 489.9 KiB | 235.8 KiB |
| `read_fonts` | 483.4 KiB | 412.0 KiB |
| `skrifa` | 391.2 KiB | 371.7 KiB |
| `harfrust` | 382.2 KiB | 358.4 KiB |
| `serde_json` | 370.5 KiB | 127.0 KiB |
| `reqwest` | 331.1 KiB | 178.8 KiB |
| `rune_edit` | 277.7 KiB | 131.2 KiB |
| `rune_image` | 255.6 KiB | 154.2 KiB |
| `rune_gpu` | 252.2 KiB | 214.5 KiB |
| `usvg` | 206.4 KiB | 107.1 KiB |
| `rune_motion` | 185.9 KiB | 171.8 KiB |
| `winit` | 182.1 KiB | 64.7 KiB |
| `h2` | 181.0 KiB | 87.8 KiB |
| `wgpu_hal` | 167.3 KiB | 85.7 KiB |
| `tiny_skia` | 158.4 KiB | 96.8 KiB |
| `mail_parser` | 155.8 KiB | 84.3 KiB |
| `lettre` | 149.8 KiB | 85.7 KiB |
| `ammonia` | 140.4 KiB | 113.8 KiB |
| `rune_media` | 140.0 KiB | 66.3 KiB |
| `opuscule` + `symphonia_*` (11 crates) | ~680 KiB (+ ~544 KiB FFT tables in `__DATA`) | 0 B (removed) |
| **Total `.text`** | **29.9 MiB** | **17.5 MiB** |

## Version numbers

- **`CFBundleShortVersionString`:** the human version, `0.1.0-beta.1` or `0.1.0`. A prerelease suffix must go on the beta channel.
- **`CFBundleVersion`:** the build number Sparkle compares. It is `git rev-list --count HEAD` on `main`, so it always grows.
  - Never release two versions from the same commit. The second would have the same build number, and `appcast.py` replaces an item with the same build.
  - To re-release, merge a commit first, for example the CHANGELOG edit.
- **Changing the version:** nothing is committed. `PENMAIL_VERSION` and `BUILD_NUMBER` reach `scripts/bundle.sh`, and `app/penmail/build.rs` stamps the version into the binary (the welcome screen and the cloud's `app_version`). The workspace `Cargo.toml` version is only the default for unreleased builds.

## Channels and feeds

| Feed | Who reads it |
|---|---|
| `https://pentelic.ai/penmail/appcast.xml` | Production builds (`ai.pentelic.penmail`), stable and beta |
| `https://pentelic.ai/penmail/appcast-dev.xml` | The dev flavour (`ai.pentelic.penmail.dev`). Not published yet; dev builds report no feed when checking. |

- **One feed for both channels.** Beta items carry `<sparkle:channel>beta</sparkle:channel>`.
  - A build released with `--channel beta` has `PenmailUpdateChannel = beta` in its Info.plist, and its updater (`app/penmail/src/updater.rs`, `allowedChannelsForUpdater:`) also takes beta items.
  - Stable builds only see stable items.
  - Anyone can opt in with `defaults write ai.pentelic.penmail PenmailBetaUpdates -bool YES`.
  - Beta users move to stable on their own as soon as a stable build is newer.
- **Why a static, signed file in the site repo**, rather than the site generating the feed from GitHub releases:
  - The appcast must be signed with the EdDSA private key (the app sets `SURequireSignedFeed`).
  - That key must never live on a server. A dynamic route would need it, or would have to serve an unsigned feed that the app rejects.
  - A static file also keeps working when GitHub's API is rate-limited.
- **Item retention:** the appcast keeps the newest 20 items (`scripts/appcast.py`).

## Sparkle

- **Version:** Sparkle **2.10.1**, the official release tarball. It's pinned in `scripts/fetch-sparkle.sh` by version and SHA-256, which is the digest GitHub publishes for the asset.
- **Cache:** the tarball is cached in `build/cache/sparkle/` (gitignored, alongside `build/cache/venv/` for `scripts/make-dmg.sh`; override with `PENMAIL_CACHE`), never in git or `~/Library/Caches/penmail`. A wrong checksum deletes the download and stops the build.
- **Bumping it:** change both lines in one PR, then do a dry run.
- **Linking:**
  - `scripts/bundle.sh` sets `PENMAIL_SPARKLE_FRAMEWORKS`. `build.rs` then links `-needed_framework Sparkle` with an rpath to `@executable_path/../Frameworks`.
  - `cargo run` and the tests never link Sparkle. There, "Check for Updates…" is disabled.
- **The updater:** `updater.rs` creates `SPUStandardUpdaterController` through objc2 when the app is ready, and "Check for Updates…" in the app menu (after About) calls `checkForUpdates:`.
  - Penmail has no About window of its own; the standard About panel is AppKit's.
- **Info.plist keys** (`bundle/Info.plist.in`):

  | Key | Value |
  |---|---|
  | `SUFeedURL` | see "Channels and feeds" |
  | `SUPublicEDKey` | `g8cJfTqMGYQ41MUNAvLgQ5Hw05erlsbCSacXjyiDpLQ=` |
  | `SUEnableAutomaticChecks` | true (no first-run prompt) |
  | `SUScheduledCheckInterval` | 86400 (daily) |
  | `SUVerifyUpdateBeforeExtraction` | true |
  | `SURequireSignedFeed` | true |
  | `PenmailUpdateChannel` | `stable` or `beta` |

- **Signing order** (`scripts/bundle.sh`): sign inside out, each with `--options runtime --timestamp`, and never with `--deep`:
  1. `Installer.xpc`
  2. `Downloader.xpc` (`--preserve-metadata=entitlements`)
  3. `Autoupdate`
  4. `Updater.app`
  5. `Sparkle.framework`
  6. the app, with its entitlements and provisioning profile

## Keys and credentials

| What | Where | Notes |
|---|---|---|
| Sparkle EdDSA private key | Login Keychain, item "Private key for signing Sparkle updates" (account `ed25519`), made by `generate_keys` | Used by default by `sign_update` / `generate_appcast` |
| Its backup | `~/.config/pentelic/keys/sparkle_ed25519_private.key` (chmod 600) | Also keep an offline copy (1Password). **Never commit it.** |
| Sparkle EdDSA public key | `SPARKLE_PUBLIC_KEY` in `scripts/bundle.sh` → `SUPublicEDKey` | Public, committed |
| Developer ID Application cert | Login Keychain, "Developer ID Application: Dylan Johnston (P3299KUW6U)" | `IDENTITY` |
| Notary credentials | Keychain profile `pentelic-notary` (`xcrun notarytool store-credentials`) | `NOTARY_PROFILE` |
| Provisioning profile | `~/.config/pentelic/keys/Penmail_Developer_ID.provisionprofile` (expires 2044) | `PROVISIONING_PROFILE` |
| Google Desktop OAuth client | `GOOGLE_DESKTOP_CLIENT_ID` and `GOOGLE_DESKTOP_CLIENT_SECRET` in `~/.config/pentelic/prod.env` (`PENTELIC_ENV`) | Exported by `scripts/bundle.sh` as `PENMAIL_GOOGLE_CLIENT_ID` and `PENMAIL_GOOGLE_CLIENT_SECRET` for both production and `--dev` builds (never in git). Production builds stop if either is missing unless `ALLOW_NO_GMAIL=1`. |
| GitHub | `gh auth status` | Needs `repo` on `pentelic-ai/penmail` and push to `pentelic-ai/pentelic.ai` |

**Keychain prompts:**
- The first time `sign_update` reads the Keychain key, macOS asks for permission. Choose "Always Allow".
- In a non-interactive shell the prompt can't appear and `sign_update` waits. In that case run with `SPARKLE_KEY_FILE=~/.config/pentelic/keys/sparkle_ed25519_private.key`.

**Restoring the key on a new Mac:**
1. `$(scripts/fetch-sparkle.sh)/bin/generate_keys -f ~/.config/pentelic/keys/sparkle_ed25519_private.key`
2. Check that `generate_keys -p` prints the public key above.

## Recovery and rollback

- **A bad release is out:**
  1. Ship a fixed version with a higher build number; that's the normal way out. Sparkle never downgrades.
  2. Meanwhile, stop the spread by removing the bad item from `public/penmail/appcast.xml`:
     1. Delete the `<item>`.
     2. Re-sign with `sign_update public/penmail/appcast.xml`.
     3. Commit and release the site.
     4. Mark the GitHub release as a prerelease or delete its asset.

  People already on the bad build stay there until the fix ships.
- **Rolling people back** means re-releasing the previous good code as a new version with a higher build number, for example 0.1.2 built from 0.1.0's commit plus a CHANGELOG commit.
- **The site went out with a broken appcast:**
  - Sparkle rejects a feed whose signature doesn't verify, and shows nothing. Nobody gets a bad update, and nobody gets any update.
  - Fix: `git revert` in the site repo, re-sign, and release the site.
- **A release failed halfway:** everything up to step 5 is local in `build/`, so just run it again.
  - After step 6 (the GitHub release exists): delete it with `gh release delete v<version> --cleanup-tag -R pentelic-ai/penmail`, then re-run. Or finish by hand with the files in `build/release/<version>/`.
  - After step 7: delete the site branch and re-run.
- **Notarization failed:** `xcrun notarytool log <submission-id> --keychain-profile pentelic-notary` explains why. It's usually an unsigned nested binary or a missing `--timestamp`.
- **Lost EdDSA private key:**
  - Restore it from the backup or 1Password.
  - If every copy is gone, see Sparkle's [key rotation](https://sparkle-project.org/documentation/#rotating-signing-keys):
    1. Ship one update signed with the old key that carries the new `SUPublicEDKey`. That isn't possible without the old key.
    2. So instead rely on the Developer ID fallback: with `SUVerifyUpdateBeforeExtraction`, Sparkle accepts an update whose new public key differs as long as the Apple code signature (same Team ID) verifies.
  - The feed signature (`SURequireSignedFeed`) would then fail. Sparkle's `SUSignedFeedFailureExpirationInterval` (20 days by default) eventually lets updates through. A lost key means a slow rollout, not a dead app.
- **Leaked EdDSA private key:**
  - Treat it as urgent: anyone who controls the feed can then sign updates.
  - Generate a new key with `generate_keys --account penmail-2`.
  - Ship an update signed with the old key that carries the new public key, then retire the old one.

## Testing an update locally

This is the dry run that proved the pipeline (PR "Release pipeline"). It updates a build numbered 0 to the real DMG from a localhost appcast:

```sh
scripts/release.sh 0.1.0-beta.1 --channel beta --dry-run        # the real DMG + appcast in build/release/
# An old build that reads a local feed and follows the beta channel:
PENMAIL_VERSION=0.0.0 BUILD_NUMBER=0 UPDATE_CHANNEL=beta FEED_URL=http://127.0.0.1:8765/appcast.xml scripts/bundle.sh
# A feed whose enclosure is served from the same folder:
mkdir -p build/update-test && cp build/release/0.1.0-beta.1/Penmail-0.1.0-beta.1.dmg build/update-test/
python3 scripts/appcast.py --appcast build/update-test/appcast.xml --version 0.1.0-beta.1 \
  --build <the dry run's build> --channel beta --url http://127.0.0.1:8765/Penmail-0.1.0-beta.1.dmg \
  --length <bytes> --ed-signature "$(…/sign_update -p build/update-test/Penmail-0.1.0-beta.1.dmg)" \
  --notes build/release/0.1.0-beta.1/notes.md --link https://github.com/pentelic-ai/penmail
…/sign_update build/update-test/appcast.xml
(cd build/update-test && python3 -m http.server 8765 --bind 127.0.0.1)
```

Then:
1. Copy the old `Penmail.app` somewhere writable and open it.
2. Choose Penmail → Check for Updates… → Install Update.
3. After the relaunch, `CFBundleVersion` is the new build.
4. Afterwards, clear Sparkle's state: `defaults delete ai.pentelic.penmail` (keys `SU*`).
