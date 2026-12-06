use std::{ffi::OsString, process::Child};

pub(crate) struct LaunchCommand {
    pub executable: OsString,
    pub arguments: Vec<OsString>,
}

pub(crate) struct Launcher {
    command: LaunchCommand,
    children: Vec<Child>,
}

impl Launcher {
    pub(crate) fn new(command: LaunchCommand) -> Self {
        Self {
            command,
            children: Vec::new(),
        }
    }

    pub(crate) fn launch(
        &mut self,
        socket_name: &std::ffi::OsStr,
        native: bool,
    ) -> std::io::Result<()> {
        self.children
            .retain_mut(|child| !matches!(child.try_wait(), Ok(Some(_))));

        let mut command = std::process::Command::new(&self.command.executable);
        if native {
            command
                .env("XDG_CURRENT_DESKTOP", "fractalwm")
                .env("XDG_SESSION_TYPE", "wayland");
        }
        let child = command
            .args(&self.command.arguments)
            .env("WAYLAND_DISPLAY", socket_name)
            .env_remove("WAYLAND_SOCKET")
            .env_remove("DISPLAY")
            .spawn()?;

        self.children.push(child);

        Ok(())
    }
}

impl Drop for Launcher {
    fn drop(&mut self) {
        for child in &mut self.children {
            // Reap exited children before considering a kill, avoiding reused PIDs.
            if matches!(child.try_wait(), Ok(None)) {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
    }
}
