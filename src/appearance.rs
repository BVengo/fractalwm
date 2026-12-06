//! Native desktop appearance, shared by GTK and the GTK Settings portal backend.
use crate::config::ColorScheme;
use std::process::Command;

/// D-Bus activated portals need the same desktop identity and display as clients.
pub(crate) fn init_session(socket: &std::ffi::OsStr) {
    let mut display = std::ffi::OsString::from("WAYLAND_DISPLAY=");
    display.push(socket);
    match Command::new("dbus-update-activation-environment")
        .args([
            "--systemd",
            "XDG_CURRENT_DESKTOP=fractalwm",
            "XDG_SESSION_TYPE=wayland",
        ])
        .arg(display)
        .output()
    {
        Ok(output) if output.status.success() => {}
        Ok(output) => tracing::warn!(error = %String::from_utf8_lossy(&output.stderr),
            "Could not update portal activation environment"),
        Err(error) => tracing::warn!(%error, "Could not update portal activation environment"),
    }
}

/// GSettings emits change notifications, so running clients and the Settings
/// portal see reloads as well as newly launched applications. Never call this
/// from the nested backend: it would change the host desktop's preference.
pub(crate) fn apply(scheme: ColorScheme) {
    for (key, value) in settings(scheme) {
        match Command::new("gsettings")
            .args(["set", "org.gnome.desktop.interface", key, value])
            .output()
        {
            Ok(output) if output.status.success() => {}
            Ok(output) => tracing::warn!(key, error = %String::from_utf8_lossy(&output.stderr),
                "Could not apply desktop appearance; install gsettings-desktop-schemas and a D-Bus session"),
            Err(error) => tracing::warn!(%error, "Could not run gsettings for desktop appearance"),
        }
    }
}

/// Some client decoration libraries time out after only 100ms when reading the
/// appearance portal. Activate it before the first application, while the main
/// event loop services any Wayland requests from the GTK portal backend.
pub(crate) fn prepare_portal(scheme: ColorScheme) {
    let output = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--timeout",
            "5",
            "--dest",
            "org.freedesktop.portal.Desktop",
            "--object-path",
            "/org/freedesktop/portal/desktop",
            "--method",
            "org.freedesktop.portal.Settings.Read",
            "org.freedesktop.appearance",
            "color-scheme",
        ])
        .output();
    let expected = match scheme {
        ColorScheme::Dark => "uint32 1",
        ColorScheme::Light => "uint32 2",
    };
    match output {
        Ok(output)
            if output.status.success()
                && String::from_utf8_lossy(&output.stdout).contains(expected) =>
        {
            tracing::info!(?scheme, "Desktop Settings portal appearance ready");
        }
        Ok(output) => tracing::warn!(reply = %String::from_utf8_lossy(&output.stdout),
            error = %String::from_utf8_lossy(&output.stderr),
            "Settings portal did not expose the configured color scheme; check the GTK portal backend"),
        Err(error) => tracing::warn!(%error, "Could not prepare the desktop Settings portal"),
    }
}

fn settings(scheme: ColorScheme) -> [(&'static str, &'static str); 2] {
    [
        ("color-scheme", scheme.preference()),
        // GTK 3 clients also need the matching theme variant.
        (
            "gtk-theme",
            match scheme {
                ColorScheme::Dark => "Adwaita-dark",
                ColorScheme::Light => "Adwaita",
            },
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_and_legacy_gtk_preferences_agree() {
        assert_eq!(
            settings(ColorScheme::Dark),
            [
                ("color-scheme", "prefer-dark"),
                ("gtk-theme", "Adwaita-dark")
            ]
        );
        assert_eq!(
            settings(ColorScheme::Light),
            [("color-scheme", "prefer-light"), ("gtk-theme", "Adwaita")]
        );
    }
}
