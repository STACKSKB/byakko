//! Request active-seat access through the OS authentication agent.
use crate::form::application::AccessRule;
use std::{path::Path, process::Command};

const INSTALL: &str = include_str!("../../../packaging/linux/install-seat-rule.sh");
const RULE: &str = include_str!("../../../packaging/linux/71-byakko-seat.rules");
const EVENTS: &str = include_str!("../../../packaging/linux/71-byakko-receiver-events.rules");
const BLUETOOTH: &str = include_str!("../../../packaging/linux/71-byakko-bluetooth.rules");

fn installer_arguments(rule: AccessRule) -> [&'static str; 3] {
    match rule {
        AccessRule::Usb => ["usb", RULE.trim_end(), ""],
        AccessRule::Receiver => ["receiver", RULE.trim_end(), EVENTS.trim_end()],
        AccessRule::Bluetooth => ["bluetooth", BLUETOOTH.trim_end(), ""],
    }
}

pub(crate) fn enable(rule: AccessRule) -> Result<String, String> {
    // A job launched with & may inherit a tty but cannot read its password prompt.
    // SAFETY: these calls only query the foreground and current process groups.
    let terminal = unsafe { libc::tcgetpgrp(libc::STDIN_FILENO) == libc::getpgrp() };
    let has_polkit = Path::new("/usr/bin/pkexec").is_file();
    let mut auth = if terminal && Path::new("/usr/bin/sudo").is_file() {
        Command::new("/usr/bin/sudo")
    } else if has_polkit {
        let mut cmd = Command::new("/usr/bin/pkexec");
        cmd.arg("--disable-internal-agent");
        cmd
    } else {
        return Err("Launch Byakko from a terminal with sudo available, or install a graphical polkit authentication agent.".into());
    };
    let status = auth
        .args(["/bin/sh", "-c", INSTALL, "byakko-keyboard-access"])
        .args(installer_arguments(rule))
        .status()
        .map_err(|e| format!("Could not start system authentication: {e}"))?;
    if status.success() && rule == AccessRule::Bluetooth {
        Ok("Bluetooth access rule installed. Wake the keyboard and choose Read / reconnect if needed.".into())
    } else if status.success() && rule == AccessRule::Receiver {
        Ok("Receiver live-update rule installed. Use Read / reconnect to restart the listener if needed.".into())
    } else if status.success() {
        Ok(
            "Keyboard access rule installed. Use Read / reconnect if a read is still needed."
                .into(),
        )
    } else if has_polkit && !terminal && status.code() == Some(126) {
        Err("Authentication cancelled.".into())
    } else {
        Err(format!(
            "System setup did not finish ({status}). Check administrator access. If no prompt appeared, launch Byakko from a terminal and try again."
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bluetooth_and_usb_installers_never_grant_each_others_access() {
        let [mode, rule, extra] = installer_arguments(AccessRule::Bluetooth);
        assert_eq!(mode, "bluetooth");
        assert_eq!(rule, BLUETOOTH.trim_end());
        assert!(rule.contains("0005:3151:4013."));
        assert!(extra.is_empty());
        for request in [AccessRule::Usb, AccessRule::Receiver] {
            let [mode, rule, extra] = installer_arguments(request);
            assert_ne!(mode, "bluetooth");
            assert_eq!(rule, RULE.trim_end());
            assert_eq!(extra.is_empty(), request == AccessRule::Usb);
            assert!(!extra.contains("0005:3151:4013."));
        }
    }
}
