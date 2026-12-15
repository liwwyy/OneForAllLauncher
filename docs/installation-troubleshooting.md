# Installation warnings and compatibility

OneForAllLauncher does not currently have trusted Windows Authenticode signing
or Apple Developer ID signing/notarization. Windows SmartScreen and macOS
Gatekeeper may warn about or block a download. Some macOS versions and hardware
combinations may also be incompatible with a particular build.

The fork's **signed automatic updates** are separate: those signatures verify
update packages using the launcher's embedded public key. They do not supply a
Windows publisher certificate or Apple notarization.

## Check your download

Choose the installer for your operating system and processor from the [installation table](../README.md#installation).
On Windows, check **Settings → System → About → System type** for an x64 or ARM-based processor. On macOS, check **Apple menu → About This Mac** for an Apple chip or Intel processor.

Download `SHA256SUMS.txt` from the same release as the installer. In the download folder, run the command for your system, replacing `PACKAGE_FILENAME` with the file you downloaded.

| Operating system | Command |
| --- | --- |
| Windows (PowerShell) | `Get-FileHash -Algorithm SHA256 -LiteralPath './PACKAGE_FILENAME'` |
| macOS (Terminal) | `shasum -a 256 './PACKAGE_FILENAME'` |
| Linux (Terminal) | `sha256sum './PACKAGE_FILENAME'` |

Compare the result with the entry for that exact filename in `SHA256SUMS.txt`. If the hashes differ, download the package again from [GitHub Releases](https://github.com/liwwyy/OneForAllLauncher/releases) and check it before opening it.

## Windows: SmartScreen / Windows protected your PC

After verifying the release and deciding to trust it:

1. Open the downloaded installer.
2. In the SmartScreen dialog, select **More info**.
3. Select **Run anyway**, if Windows offers that option.
4. Continue through the installer. An **Unknown publisher** entry is expected
   for the unsigned installer; confirm the file is the one you verified.

These are the per-download steps described in [Microsoft's SmartScreen guidance](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/publish-first-app#step-6-handle-smartscreen-for-new-apps).
If the option is unavailable because of an organizational policy, contact the
device administrator. Keep Defender and SmartScreen enabled; no global security
setting needs to be changed for these steps.

### 1. Select More info

![Windows SmartScreen warning with More info](screenshots/windows-smartscreen.jpg)

### 2. Select Run anyway

![Expanded Windows SmartScreen dialog with Run anyway](screenshots/windows-smartscreen-runanyways.png)

These screenshots were supplied by the maintainer from Windows testing.

## macOS: unidentified developer / Apple cannot verify this app

1. Choose the correct release: **darwin_aarch64** for Apple Silicon (M-series)
   or **darwin_x86_64** for an Intel Mac. Find the chip under **Apple menu →
   About This Mac**.
2. Open the DMG and drag **OneForAllLauncher.app** into **Applications**. Launch
   that installed copy rather than running it from the mounted DMG.
3. If Gatekeeper blocks it, dismiss the dialog, then open **System Settings →
   Privacy & Security**. Older macOS versions call this **System Preferences →
   Security & Privacy → General**.
4. Find the message about the blocked application and choose **Open Anyway**.
5. Confirm **Open** and authenticate if macOS asks.

Apple documents this per-app exception in [Safely open apps on your Mac](https://support.apple.com/en-us/102445).
It is available only after an attempted launch, and managed devices may restrict
it. Do not disable Gatekeeper for the entire computer.

An explicit malware warning, a checksum mismatch, or an app reported as damaged
should not automatically be treated as an unsigned-app warning. Download the
correct asset again and check the exact message before proceeding; Apple's
[alert descriptions](https://support.apple.com/en-us/102445) distinguish
these cases.

## macOS: wrong architecture, unsupported OS, or launch failure

A Gatekeeper exception cannot fix a binary built for a different CPU or a missing
system API. Use the asset matching your chip and check the current release notes
for OS requirements. The 2.14.0 release workflow targets macOS 10.14 for the
Intel build. Compatibility on older Intel Macs depends on the hardware and
native dependencies. Apple Silicon requires its own build.

If the installed app closes immediately, launch its executable from Terminal to
collect the error:

```sh
"/Applications/OneForAllLauncher.app/Contents/MacOS/oneforall_app"
```

Report the release version, asset filename, macOS version, Intel/Apple Silicon
chip and exact error in [a fork issue](https://github.com/liwwyy/OneForAllLauncher/issues).
Messages such as **Bad CPU type**, **requires a newer version of macOS**, or a
`dyld` missing-symbol error indicate compatibility problems. Include sanitized
terminal output; remove account names, tokens and personal paths. A correct
architecture build, an OS update, or a compatible source build may be needed.

## Choosing the game data folder

Fresh setup selects **OneClient folder** by default. This follows stock
OneLauncher's configured game folder, including a custom location on another
drive or an older directory layout. **OneForAllLauncher folder** uses the fork's
own library, and **Another drive** lets you choose a custom location. Existing
libraries are recognized without adding a nested OneClient folder. If stock
OneLauncher's configured drive is disconnected, reconnect it before selecting
that library; the launcher will not silently substitute an empty folder.

**Upgrading users keep their existing OneForAllLauncher/custom game folder.**
The new default applies only to fresh setup. Accounts, launcher settings, themes,
update preferences and logs stay in the existing private fork folder.

Change libraries in **Settings → Launcher → Folders and files → Game library →
Use folder…**. Choose OneClient, OneForAllLauncher or another folder, then confirm
**Use folder and quit** and reopen the launcher. This selects that library without
copying, merging or deleting either library. **Move files…** separately copies
the current game files to an empty location. Reused/shared source libraries are
preserved and are never offered as disposable move leftovers.

Sharing reuses instances, Minecraft, assets, libraries, caches, managed Java and
the catalog database. Managed Java lives in `<game folder>/metadata/java`;
explicitly selected external Java paths remain unchanged. Use launchers based on
the same stable OneClient release and **one launcher at a time** with a shared library;
changes to instances and game files affect both. Nothing automatically switches
existing fork installations to upstream data. If a previous development build
selected the upstream configuration folder instead of its custom game folder,
select **OneClient folder** again in Settings to use its actual library.

## Launcher updates

GitHub release tags use the `oneforall-` prefix. See the [fork changelog](../FORK_CHANGELOG.md) for the upstream version used by each release.

Pushes to `main` automatically build and publish the workspace version when its release/tag does not already exist. Existing versions are skipped; the release workflow can also be started manually. Check [release build results](https://github.com/liwwyy/OneForAllLauncher/actions/workflows/oneclient_release.yml) for package availability and failures.

Setup shows **automatic updates selected by default**. Press **Enter** or **Next** to confirm it, or select **Update manually** to opt out. Viewing the page alone does not enable updates, and existing installations retain their saved preference. Change this later in **Settings → Launcher → Updates**. Opting out disables background update checks. The **Check for updates** button works with either setting and asks before installing an available update.

Updates come from this fork’s stable GitHub releases. The launcher verifies the package signature before installing an update. Restart the launcher to apply it. Windows installers, installed macOS app bundles and Linux AppImages support self-updates. DEB, RPM and Flatpak installations and debug builds show a download notice instead.

On Windows on ARM, choose the ARM64 installer for a fresh install. An emulated x64 launcher on version 2.14.0 or later can select a native ARM64 package when a newer release provides one. To switch from the x64 build now, download the ARM64 installer from GitHub Releases.

Upgrades use the existing fork data directory, including a previously selected custom data location, so accounts, settings and installed instances remain available. The fork keeps separate installation and launch identities from upstream OneClient so both can be installed and run on the same machine.

> [!IMPORTANT]
> **Upgrading from 2.6.9 or earlier?** Install 2.6.10 or newer manually once from [GitHub Releases](https://github.com/liwwyy/OneForAllLauncher/releases/latest). Those older versions have their updater disabled and cannot automatically install this first updater-enabled release.

[Return to installation](../README.md#installation).
