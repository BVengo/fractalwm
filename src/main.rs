mod camera;
mod config;
mod decorations;
mod handlers;
mod input;
mod interaction;
mod launcher;
mod motion;
mod navigation;
mod pointer;
mod selection;
mod sizing;
mod state;
mod text;
mod winit;

use launcher::LaunchCommand;
use std::{ffi::OsString, path::PathBuf};

use smithay::reexports::{
    calloop::EventLoop,
    wayland_server::{Display, DisplayHandle},
};
pub use state::Compositor;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Parse command line arguments for the command to launch in the nested compositor.
    let (command, config_path) = match parse_arguments(std::env::args_os().skip(1))? {
        StartupAction::Help => {
            println!("Usage: fractalwm [--config PATH] [--command EXECUTABLE [ARG...]]");
            return Ok(());
        }

        StartupAction::Run {
            command,
            config_path,
        } => (command, config_path),
    };

    let config = config::Config::load(config_path.as_deref())?;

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
    let state = Compositor::new(&mut event_loop, display, command, config)?;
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
    Run {
        command: LaunchCommand,
        config_path: Option<PathBuf>,
    },
}

fn parse_arguments(
    arguments: impl IntoIterator<Item = OsString>,
) -> Result<StartupAction, &'static str> {
    let mut arguments = arguments.into_iter();
    let mut config_path = None;
    while let Some(flag) = arguments.next() {
        if flag == "--help" || flag == "-h" {
            return Ok(StartupAction::Help);
        }
        if flag == "--config" {
            if config_path.is_some() {
                return Err("--config can only be specified once");
            }
            config_path = Some(PathBuf::from(
                arguments.next().ok_or("--config requires a path")?,
            ));
        } else if flag == "--command" || flag == "-c" {
            let executable = arguments.next().ok_or("--command requires an executable")?;
            return Ok(StartupAction::Run {
                command: LaunchCommand {
                    executable,
                    arguments: arguments.collect(),
                },
                config_path,
            });
        } else {
            return Err("expected --config PATH, --command EXECUTABLE [ARG...], or --help");
        }
    }
    Ok(StartupAction::Run {
        command: LaunchCommand {
            executable: "alacritty".into(),
            arguments: Vec::new(),
        },
        config_path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_option_coexists_with_application_arguments() {
        let args = [
            "--config",
            "./config.toml",
            "--command",
            "foot",
            "--",
            "--config",
            "app.conf",
        ];
        let StartupAction::Run {
            command,
            config_path,
        } = parse_arguments(args.map(OsString::from)).unwrap()
        else {
            panic!("expected run");
        };
        assert_eq!(config_path, Some(PathBuf::from("./config.toml")));
        assert_eq!(command.executable, "foot");
        assert_eq!(
            command.arguments,
            ["--", "--config", "app.conf"].map(OsString::from)
        );
    }

    #[test]
    fn malformed_arguments_are_rejected() {
        for args in [
            vec!["--config"],
            vec!["--command"],
            vec!["--config", "a", "--config", "b"],
            vec!["--unknown"],
        ] {
            assert!(parse_arguments(args.into_iter().map(OsString::from)).is_err());
        }
    }
}
