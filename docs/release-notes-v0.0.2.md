# Byakko v0.0.2 Alpha

- Experimental native Bluetooth configuration for the stock Menel Nia87.
  Pair it in the operating system, wake the keyboard with a key press, and
  choose Bluetooth in Byakko. See [Bluetooth configuration](nia87-bluetooth.md).
- Wired USB and the 2.4 GHz receiver remain available. Screen- and
  music-following lighting still require wired USB.
- Includes keyboard workspace and recovery fixes and browser tester improvements.

Linux Bluetooth was tested on a physical stock Nia87. Windows Bluetooth has
automated coverage but is not qualified on physical Windows hardware.
This release remains an alpha. USB or the receiver is the fallback if
Bluetooth configuration is unavailable.

On Windows x64, extract the portable ZIP and run `byakko-desktop.exe`.
The ZIP includes the CLI, source-build instructions and third-party notices.
Linux users building from source should review the optional Bluetooth access
rule described in [Linux installation](linux-install.md#bluetooth-access).
