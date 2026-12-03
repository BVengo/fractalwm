mod handlers;
mod input;
mod launcher;
mod state;
mod winit;

use launcher::LaunchCommand;
use std::ffi::OsString;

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
    let state = Compositor::new(&mut event_loop, display, command)?;
    let mut data = CalloopData {
        state,
        display_handle,
    };
    crate::winit::init_winit(&mut event_loop, &mut data)?;
    tracing::info!(socket = ?data.state.socket_name, "Nested compositor listening");

    data.state.launch_window()?;
    event_loop.run(None, &mut data, |_| {})?;
    Ok(())
}

pub struct CalloopData {
    state: Compositor,
    display_handle: DisplayHandle,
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
