# Working on OneForAllLauncher

For the current implementation status, owner test results and remaining
publication work, start with [the maintainer handoff](docs/maintainer-handoff.md).

## Fork scope

Maintain a small, reviewable set of changes over Polyfrost OneLauncher/OneClient.
Only add or modify features directly associated with standalone offline accounts,
Ely.by and custom authentication server support. Keep modifications to OneLauncher
minimal so the fork stays easy to maintain and update. Necessary maintenance must
support this scope without introducing additional features. Direct unrelated
features and general launcher improvements upstream.
Prefer upstream implementations, UI components, artwork and icons. Keep the
existing `oneclient_*` crate names and workspace structure. Avoid broad refactors,
mechanical renames, formatting unrelated files and new dependencies without a
concrete need. Preserve LICENSE, ATTRIBUTION.md and original copyright notices.

Retain these account features:

- Standalone offline accounts, live username validation, the invalid-name
  override, both random-name generators and optional online-name lookup.
- Microsoft, Ely.by and custom Yggdrasil authentication, refresh and profile skins.
- Authlib-injector support for Ely.by/custom game launches.

Use upstream instance import/export and sharing. Do not restore the removed
fork-specific Prism/ZIP exporters, templates, presets or file-selection UI.

## Upgrade compatibility and side-by-side installs

Visible branding and operating-system identity serve different purposes. Restore
upstream presentation where agreed, while retaining the identities needed to
upgrade existing fork installs and coexist with upstream:

- Preserve `com` / `OneForAll` / `OneForAllLauncher` in
  `oneclient_common::paths`, including legacy-directory detection, custom data
  locations and the separate `OneForAllLauncher-dev` debug directory.
- Preserve settings, `auth.json`, account kinds, offline UUID generation,
  database migrations, instance metadata and stored account-provider fields.
  Test loading data from older releases when changing these formats.
- Keep the fork's executable (`oneforall_app`), package/bundle identity
  (`com.oneforall.OneForAllLauncher`), install paths, desktop entries, IPC
  endpoints and `oneforall://` / `oneforall-dev://` handlers distinct from
  upstream. Check platform-specific packaging before changing any identifier.
- Preserve the fork-owned updater endpoint, public verification key and release
  tag scheme. Existing installed versions must trust the next release. Do not
  replace the signing identity or direct fork users to upstream update packages.
- In fresh onboarding, preselect automatic updates and focus Next for Enter.
  Confirm/save that choice on Next, preserve a manual selection when revisiting
  the step, and retain existing installs' saved update preferences. Merely opening
  the page must not start updates.
- Preserve automatic-update consent and manual installation confirmation. Keep
  fork crash reporting unconfigured unless explicitly enabled for the build.
- Preserve existing installs' fork/custom game locations, including saved
  `data_dir: null`; changing fresh-setup defaults must never redirect upgrades.
  Fresh onboarding defaults to **OneClient folder**, following upstream's saved
  custom `data_dir` as well as release/legacy layouts. An unavailable configured
  drive must produce an error, not a fallback empty library or new downloads.
- Keep fork configuration, accounts, themes, logs and IPC in the existing private
  fork folder. Only game data/database, instances, caches and managed Java share
  the selected library. Offer OneClient, OneForAllLauncher and custom libraries in
  Settings → Launcher → Folders and files, alongside the private folder's opener.
  Switching libraries saves the exact path and requires reopening; do not copy,
  merge, delete or offer the previous shared library as removable leftovers.
  Keep explicit file moves separate from library selection, and exclude both
  launchers' configuration from copies. Recognize compatible existing libraries
  without nesting a new OneClient directory. Shared libraries are intended for
  matching stable releases; use one launcher at a time.
- Do not automatically import or modify upstream OneClient installations. Test
  sharing and database round trips only in temporary directories, never a user's
  live accounts or game library.

## Code and UI conventions

Follow nearby Rust 2024 code and the existing Freya component/builder patterns.
Keep UI changes consistent with OneLauncher's existing Freya components,
styling, layout and interaction patterns. Reuse its settings rows, context menus,
buttons, dialogs and wardrobe previews instead of building parallel UI systems.
Keep authentication logic in `oneclient_auth`, game-launch integration in
`oneclient_core` and UI state/presentation in `oneclient_app`. Reuse existing
settings, error, event, cancellation and network abstractions where appropriate.
Keep blocking work off the UI thread and avoid holding shared locks across
network requests. Never log passwords, access/refresh tokens or device codes.

Use the existing `Icon` / `IconType` SVG pipeline and theme colors. Account
buttons should reuse upstream icons rather than introduce unrelated icon styles
or hardcoded white tints. When integrating upstream 2.10.0, retain its pixel-icon,
theme, text-sizing and translation support in fork-modified views.

The VanillaHUD preview workaround was retired after verifying the fix in the
stable 1.8.9 Ornithe bundle and confirming the Ely.by preview in game. Preserve
authlib-injector for Ely.by and custom launches.

The separate source-built Ely.by fallback uses the selected account's registered
UUID for a signed texture lookup when the game supplies that account's exact
offline UUID and name without a texture. The per-instance Force skin opt-in
also uses this hook for verified provider skins and for a selected offline PNG.
Force skin replaces only the launched account's skin and preserves decoded
capes and elytra, multiplayer identity, native signature checks and TLS. Keep
the toggle off by default and hide it for Microsoft accounts. Only load the
hook for a custom account when Force skin is enabled.

Use the upstream Launch flow for all account types. Preserve the applied
`offline_launch_settings` migration for upgrades from older fork releases.

The local skin client hook must run only for `AccountKind::Offline`,
with a selected local skin or cape. Use loader-independent authlib and legacy skin paths;
retain verified direct hooks only where necessary. Test against real authlib API
generations and keep in-game validation separate from headless tests. Gate hook/classpath/agent
injection in the launcher before starting Minecraft. Never load this hook for
Microsoft, Ely.by or custom accounts, even if internet is unavailable.
Authlib-injector retains its separate provider scope.
Resolve authlib/legacy hook calls through the source-built bootstrap bridge;
do not load helper classes through a mod loader from inside a transformer.
Keep regression coverage for a loader that denies the bridge package as well as
real loader isolation. Keep diagnostics brief and free of names, paths or credentials.
Exercise the real Secure Skins URL rewrite when changing local skin transport.
Restore HTTP only for the exact private skin capability URL (host, port and
random path), after URL-modifying mods run. Preserve other HTTPS requests,
certificate validation and unrelated loopback endpoints; never disable TLS
validation globally to support a local skin.

PolyPlus/OneConfig head previews also perform direct session-profile lookups.
Preserve the hook's route for the selected offline UUID to its private
unsigned profile response, alongside the PNG capability. Do not broaden this
route to other UUIDs or authentication services. Keep the checksum-pinned shipped
OneConfig head-reader regression; authlib-only tests do not cover this path.
The owner confirmed offline and Ely.by skins and head previews work in game on
2026-11-12; this does not establish every game/loader combination.

Use the upstream Wardrobe page, cards, preview, import panel and outfit controls
for offline accounts. Disable its Cosmetics tab and authenticated wardrobe/store
queries while exposing custom and Minecraft capes in the same page. Keep the
local-only notice below the Wardrobe title. Reuse the skin import panel for
custom cape files and URLs. Maintain the Minecraft catalog as public Mojang CDN
texture references with verified checksums.

By default, use the local wardrobe hook as a fallback when Minecraft has no
server-supplied texture property. Preserve the full server property and native
validation. In Ornithe, favor Minecraft's non-default resolved skin and model
unless Force skin is enabled for the launched offline profile.

The local wardrobe stores its versioned manifest and UUID-named PNGs in each
account's existing private local-skins folder. Read legacy skin.json/skin.png
without writing on view; retain those files when persisting the new library.
Keep skin and cape selections independent, including cape-only launches, and
save arm models in outfits. Deleted textures must not leave dangling outfit
references. Reject unsupported manifest versions without overwriting them.
Never derive file paths from display names or imported URLs. Bound PNG file and
network reads and verify dimensions before decoding. Version 8 agent/bridge
assets must coexist with previous versions for running games. Preserve exact private
skin, cape and profile HTTP exceptions and the shipped OneConfig head regression.
Keep work on the separate PolyPlus cosmetics agent deferred until after Wardrobe acceptance.

Accept PolyPlus showing an Ely.by launch account as Microsoft as a documented
display quirk. The owner explicitly chose not to maintain a PolyPlus fork or add
a label workaround. Keep the README note; do not treat the label as eligibility
for Microsoft/PolyPlus authenticated services. Do not expose or redirect the
fork's private auth store to PolyPlus to supply provider labels: its writer does
not preserve the fork's provider-specific fields.

## Verification

Read Cargo.toml and README.md for current toolchain and build requirements. The
current workspace requires Rust 1.97+, Python 3 and JDK 17+ with `javac`.

Run checks appropriate to the change, keeping Cargo.lock fixed unless dependency
or version changes require updating it. Useful commands include:

```sh
cargo +stable build --locked -p oneclient_app --bin oneforall_app
cargo +stable test --locked -p oneclient_auth
cargo +stable test --locked -p oneclient_common -p oneclient_db
cargo +stable test --locked -p oneclient_core -p oneclient_events -p oneclient_app --lib -- --skip components::markdown::image::tests --skip components::lobby::panel::tests
cargo +stable fmt --all -- --check
cargo +stable clippy --locked -p oneclient_auth -p oneclient_core -p oneclient_app --all-targets
python3 -B -m unittest discover -s distribution -p 'test_*.py'
```

Distinguish pre-existing failures from regressions. Add focused tests for changed
behavior and upgrade compatibility; documentation-only changes need link and
diff checks rather than application builds. Agent tests and prerequisites are
documented in `distribution/offline-skin/README.md`. Keep headless hook checks
and in-game rendering results separate.

GitHub uses managed CodeQL default setup; see `docs/security-verification.md`.
Do not add a duplicate CodeQL workflow without intentionally migrating that
configuration. Before release, review the scan for the exact published commit;
a successful analysis job does not mean there are no alerts.

**Do not take screenshots or perform automated visual comparisons unless the
owner explicitly requests them. The owner manually tests UI changes.** Report
which checks ran and which behaviors still need manual verification. Do not claim
historical entries in VALIDATION.md as results from the current checkout.

After verification and during upstream integrations, check the checkout size
with `du -sh target`. Prune superseded Cargo executables and abandoned build
outputs once builds have stopped. Keep the current test build and reusable
dependencies where practical. Limit cleanup to generated workspace files.
Preserve launcher data, accounts, instances, worlds and shared game libraries.

## Commits, upstream updates and releases

Keep upstream history intact. Build any agreed replacement fork history from a
pinned upstream release with a small series of focused commits. Separate storage
and OS identity, account features, compatibility changes, updates/distribution
and documentation where each can be reviewed meaningfully. Include relevant
tests with the behavior they verify; avoid commits that only record test counts
or publication status. Use clear imperative subjects and explain non-obvious
tradeoffs in commit bodies. Respect the existing changeset workflow.

Before an authorized published-history rewrite, make a recoverable backup and
record the old and new tips. Review both the patch series and final diff against
upstream; use an explicit expected remote SHA with `--force-with-lease` for the
agreed branch. Preserve published release tags and assets unless their removal
is separately requested. Replacing a branch does not erase commits retained by
tags. Do not reset, force-push, delete refs or publish outside the authorized
scope.

Normally align fork version numbers with the upstream release being integrated.
For an owner-authorized fork-only fix, use an unused patch version and record the
upstream base in the release notes. Keep fork versions increasing so installed
launchers can receive the next update even if upstream uses the same version.
Sync the fork to stable OneLauncher/OneClient releases, rather than following
individual upstream commits or development builds. The usual update target is
within a day of an upstream stable release; do not promise an unconditional
deadline or bypass validation to meet it.
When integrating a stable upstream release, compare its package formats and
architectures with the fork release workflow. Carry forward new formats with
fork-specific app IDs, desktop entries and URLs. Build the x86_64 Flatpak from
the fork DEB, include its checksum in the release, and keep Flatpak out of the
in-launcher updater manifest. Publish one installer per platform, architecture
and package format. Omit upstream's duplicate Windows and AppImage aliases.
The release workflow runs on pushes to `main` and supports manual dispatch. It
skips already tagged/released versions on automatic pushes and publishes after
successful packaging/signing. Keep existing releases immutable. The stable-sync
badge checks upstream release ancestry hourly and writes only to `badges`;
badge updates must not create source commits or trigger release builds.
Prepare signed update artifacts and notes for the exact release commit, verify
upgrade continuity and side-by-side installation, and obtain the owner's manual
UI test result before publishing. Do not describe planned features as released.

## Documentation

**Release notes must be publication-ready.** Never include internal testing
notes, development-only headings, placeholders, or statements such as "local
testing, not released" in public changelogs or GitHub releases. Review the final
release text before publishing and include only verified, user-facing changes.
Keep test results, local-only status and publication instructions in
`docs/validation.md` and `docs/maintainer-handoff.md`, not the public changelog.

README.md is the user entry point and source-build guide. Keep user-visible
instructions accurate and link to focused guides instead of duplicating them.
For every stable release, refresh the README's Stable Releases table against the
actual GitHub release assets. Include direct download links for every application
package, its operating system and architecture, and mark packages supporting
in-launcher automatic updates with 🔄. Keep the release version and checksum link
current. The custom fork icon in `docs/fork-icon/` is for the README only;
preserve upstream application artwork and branding.
Prepare the next version's deterministic download URLs from the release workflow
with the full update, without temporary publication-status text; verify them
against the uploaded assets after publication.
The proposed application changes and their acceptance checks are recorded in
`docs/implementation-plan.md`; keep planned behavior distinct from shipped
features and respect the owner's authorized implementation scope.
The maintainer-approved community route in
`docs/oneclient-modpack-alternative-guide.md` uses a standalone launcher with
offline-account and Modrinth modpack support (Freesm is the documented example)
to install the official OneClient pack. Keep its README
link current and verify UI/download links against the projects' official sources.
Distinguish an offline player identity from playing without internet or accessing
authenticated services. Do not invent installation steps or additional community
endorsements. Keep upstream/fork attribution clear. Do not recreate README_LOCAL.md.

## OneForAll Plus ecosystem planning

The parent workspace AGENTS.md, DECISIONS.md and PLAN.md coordinate the proposed Plus integration. The owner has authorized research and planning. Existing launcher scope continues to govern implementation until a separate approval identifies the Plus milestone. Preserve the independent local wardrobe, Microsoft-only official Plus eligibility, existing game accounts and custom-provider authlib-injector behavior. Keep OneForAll service credentials and consent in their own provider scope.

For an approved milestone, start with the existing custom account flow, bundle manager, oneclient_polyplus and Freya wardrobe. Hand off an exact upstream PolyPlus/PlusBridge pair, isolated account and cache behavior, bundle install/update/rollback evidence and wardrobe synchronization results. Keep internal handoffs and test notes out of release packages and public release notes.
