# Known limitations

## Offline accounts

Offline accounts can be used for singleplayer and servers configured to accept
offline players. Servers requiring Microsoft/Mojang authentication need an
account with Minecraft access. Initial game, loader and mod downloads require
an internet connection.

PolyPlus world hosting, social and cosmetic features are unavailable with offline
accounts. The launcher's current PolyPlus integration requires an authenticated
Microsoft Minecraft account. Ely.by and custom accounts also do not enable these
services.

Offline Wardrobe skins and capes are visible only in your own game client. See
the [offline Wardrobe guide](offline-wardrobe.md) for details.

## PolyPlus account switching

Manage accounts in the launcher before starting Minecraft. PolyPlus may rewrite
the account file it discovers from the game folder, which can remove Ely.by or
custom-provider fields in the fork’s own library or update stock OneClient’s
account selection in a shared library.

When launching Minecraft with an Ely.by or custom Yggdrasil account, adding or
switching to a Microsoft account through PolyPlus's in-game account manager may
not work correctly.

Authlib-injector modifies the game's authentication environment at launch.
Switching accounts in-game does not restore the official Minecraft
authentication environment, which can prevent access to premium servers and
PolyPlus services even if Microsoft sign-in succeeds.

To switch between authentication providers, close Minecraft, select the desired
account in OneForAllLauncher and relaunch the game. Standalone offline and
Microsoft accounts are not affected by this specific authlib-injector limitation.

PolyPlus may also show an Ely.by account as “Microsoft” in its in-game account
switcher. The account still uses Ely.by authentication and skins, and the label
does not grant access to Microsoft or PolyPlus authenticated services.

## Unsigned Windows and macOS builds

Windows installers do not have trusted Authenticode signing, and macOS builds
are not Apple Developer ID signed or notarized. Windows SmartScreen and macOS
Gatekeeper may warn about or block them. Some macOS versions and hardware
combinations may also be incompatible with a particular build.

The launcher's signed updates verify update packages using its embedded public
key. See [installation warnings and troubleshooting](installation-troubleshooting.md)
for download verification, per-app opening steps and compatibility checks.
