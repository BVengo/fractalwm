mod handlers;
mod input;
mod state;
mod window_slots;
mod winit;

use std::ffi::OsString;
use std::process::Child;

use smithay::reexports::{
    calloop::EventLoop,
    wayland_server::{Display, DisplayHandle},
};
pub use state::Compositor;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Parse command line arguments for the command to launch in the nested compositor.
    let command = match parse_arguments(std::env::args_os().skip(1))? {
        StartupAction::Help => {
            println!("Usage: fractalwm [--command EXECUTABLE [ARG...]]");
            return Ok(());
        }

        StartupAction::Run(command) => command,
    };

    // Initialize tracing subscriber for logging.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "fractalwm=info,warn".into()),
        )
        .init();

    // Create the event loop and display for the nested compositor.
    let mut event_loop: EventLoop<CalloopData> = EventLoop::try_new()?;
    let display: Display<Compositor> = Display::new()?;
    let display_handle = display.handle();
    let state = Compositor::new(&mut event_loop, display)?;
    let mut data = CalloopData {
        state,
        display_handle,
    };
    crate::winit::init_winit(&mut event_loop, &mut data)?;
    tracing::info!(socket = ?data.state.socket_name, "Nested compositor listening");

    // Set only the children's environment; preserve our connection to the host.
    let mut children = Children::default();
    for _ in 0..2 {
        let child = std::process::Command::new(&command.executable)
            .args(&command.arguments)
            .env("WAYLAND_DISPLAY", &data.state.socket_name)
            .env_remove("WAYLAND_SOCKET")
            .env_remove("DISPLAY")
            .spawn()
            .map_err(|err| {
                format!(
                    "could not launch {}: {err}",
                    command.executable.to_string_lossy()
                )
            })?;

        children.track(child);
    }
    event_loop.run(None, &mut data, |_| {})?;
    Ok(())
}

pub struct CalloopData {
    state: Compositor,
    display_handle: DisplayHandle,
}

struct LaunchCommand {
    executable: OsString,
    arguments: Vec<OsString>,
}

enum StartupAction {
    Help,
    Run(LaunchCommand),
}

fn parse_arguments(
    arguments: impl IntoIterator<Item = OsString>,
) -> Result<StartupAction, &'static str> {
    let mut arguments = arguments.into_iter();

    let executable = match arguments.next() {
        None => OsString::from("alacritty"),

        Some(flag) if flag == "--help" || flag == "-h" => {
            return Ok(StartupAction::Help);
        }

        Some(flag) if flag == "--command" || flag == "-c" => {
            arguments.next().ok_or("--command requires an executable")?
        }

        Some(_) => {
            return Err("expected --command EXECUTABLE [ARG...] or --help");
        }
    };

    Ok(StartupAction::Run(LaunchCommand {
        executable,
        arguments: arguments.collect(),
    }))
}

/// Reap the two directly launched processes when the outer window closes.
#[derive(Default)]
struct Children {
    processes: Vec<Child>,
}

impl Children {
    fn track(&mut self, child: Child) {
        self.processes.push(child);
    }
}

impl Drop for Children {
    fn drop(&mut self) {
        for child in &mut self.processes {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
