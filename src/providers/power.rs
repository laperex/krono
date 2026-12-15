use crate::model::{ActionSpec, ExecOutcome, IconSource, PreviewContent, SearchItem};
use crate::util::spawn_detached_shell;

#[derive(Debug, Clone, Copy)]
pub struct PowerAction {
    pub id: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub icon: &'static str,
    pub keywords: &'static str,
    pub cmd: &'static str,
}

pub const POWER_ACTIONS: &[PowerAction] = &[
    PowerAction {
        id: "lock",
        title: "Lock Screen",
        subtitle: "Lock current Wayland session",
        icon: "system-lock-screen",
        keywords: "lock screen swaylock loginctl",
        cmd: "if [ -x \"$HOME/.local/bin/scripts/screen-lock\" ]; then \"$HOME/.local/bin/scripts/screen-lock\"; else loginctl lock-session; fi",
    },
    PowerAction {
        id: "suspend",
        title: "Suspend",
        subtitle: "Sleep to RAM (systemctl suspend)",
        icon: "system-suspend",
        keywords: "sleep suspend",
        cmd: "systemctl suspend",
    },
    PowerAction {
        id: "hibernate",
        title: "Hibernate",
        subtitle: "Suspend to disk (systemctl hibernate)",
        icon: "system-suspend-hibernate",
        keywords: "hibernate disk",
        cmd: "systemctl hibernate",
    },
    PowerAction {
        id: "logout",
        title: "Logout Session",
        subtitle: "Exit Niri / MangoWM / KDE Plasma session",
        icon: "system-log-out",
        keywords: "logout exit quit",
        cmd: "if [ -n \"$NIRI_SOCKET\" ]; then niri msg action quit --skip-confirmation; elif [ -n \"$MANGO_INSTANCE_SIGNATURE\" ]; then mmsg dispatch quit; else qdbus6 org.kde.Shutdown /Shutdown logout || loginctl terminate-user \"$USER\"; fi",
    },
    PowerAction {
        id: "reboot",
        title: "Reboot",
        subtitle: "Restart system (systemctl reboot)",
        icon: "system-reboot",
        keywords: "reboot restart",
        cmd: "systemctl reboot",
    },
    PowerAction {
        id: "shutdown",
        title: "Shutdown",
        subtitle: "Power off computer (systemctl poweroff)",
        icon: "system-shutdown",
        keywords: "shutdown poweroff halt off",
        cmd: "systemctl poweroff",
    },
];

pub fn power_to_item(p: &PowerAction, score: i64) -> SearchItem {
    SearchItem {
        id: format!("power:{}", p.id),
        provider_id: "power",
        badge: "SYS",
        title: p.title.into(),
        subtitle: p.subtitle.into(),
        icon: IconSource::ThemeName(p.icon.into()),
        copy_value: None,
        payload: p.cmd.into(),
        score,
        preview: PreviewContent::None,
        actions: vec![ActionSpec {
            id: "exec".into(),
            label: p.title.into(),
            shortcut: "Enter".into(),
            closes_launcher: true,
        }],
    }
}

pub fn execute_power(payload: &str) -> Result<ExecOutcome, String> {
    spawn_detached_shell(payload)?;
    Ok(ExecOutcome::Close)
}
