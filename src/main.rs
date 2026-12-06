mod appearance;
mod camera;
mod config;
#[cfg(feature = "native")]
mod cursor;
mod decorations;
mod development;
mod handlers;
mod input;
mod interaction;
mod keybindings;
mod launcher;
mod motion;
#[cfg(feature = "native")]
mod native;
mod navigation;
mod pointer;
mod policy;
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
    let (command, config_path, backend, dev) = match parse_arguments(std::env::args_os().skip(1))? {
        StartupAction::Help => {
            println!(
                "Usage: fractalwm [--backend nested|native] [--dev SOURCE_DIR] [--config PATH] [--command EXECUTABLE [ARG...]]"
            );
            return Ok(());
        }

        StartupAction::Run {
            command,
            config_path,
            backend,
            dev,
        } => (command, config_path, backend, dev),
    };

    // Keep the pathname while this inode is still installed. Atomic upgrades can
    // make /proc/self/exe (and current_exe) report a deleted pathname afterward.
    let executable = std::env::current_exe()?;
    let config = if backend == Backend::Native {
        config::Config::load_with_modifier(config_path.as_deref(), config::InputModifier::Meta)?
    } else {
        config::Config::load(config_path.as_deref())?
    };

    // Initialize tracing subscriber for logging.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "fractalwm=info,warn".into()),
        )
        .init();

    if let Some(root) = &dev {
        policy::runtime::start(root.clone())?;
    }

    // Create the event loop and display for the nested compositor.
    let mut event_loop: EventLoop<CalloopData> = EventLoop::try_new()?;
    let display: Display<Compositor> = Display::new()?;
    let display_handle = display.handle();
    let mut state = Compositor::new(&mut event_loop, display, command, config)?;
    state.native_session = backend == Backend::Native;
    state.development = dev
        .map(|root| development::Development::new(root, &executable))
        .transpose()?;
    let mut data = CalloopData {
        state,
        display_handle,
    };
    match backend {
        Backend::Nested => crate::winit::init_winit(&mut event_loop, &mut data)?,
        Backend::Native => {
            #[cfg(feature = "native")]
            crate::native::init(&mut event_loop, &mut data)?;
            #[cfg(not(feature = "native"))]
            return Err("native backend was disabled at build time".into());
        }
    }
    tracing::info!(socket = ?data.state.socket_name, ?backend, "Compositor listening");

    if data.state.native_session {
        appearance::init_session(&data.state.socket_name);
        let scheme = data.state.config.appearance.color_scheme;
        appearance::apply(scheme);
        // The portal can itself connect as a Wayland client. Keep the event loop
        // running during activation, then start the first application once ready.
        use smithay::reexports::calloop::channel::{self, Event};
        let (sender, channel) = channel::channel();
        event_loop
            .handle()
            .insert_source(channel, |event, _, data| {
                if let Event::Msg(()) = event
                    && let Err(error) = data.state.launch_window()
                {
                    tracing::error!(%error, "Could not launch initial application");
                    data.state.loop_signal.stop();
                }
            })?;
        std::thread::Builder::new()
            .name("appearance-portal".into())
            .spawn(move || {
                appearance::prepare_portal(scheme);
                let _ = sender.send(());
            })?;
    } else {
        data.state.launch_window()?;
    }
    event_loop.run(None, &mut data, |_| {})?;
    let restart = data.state.restart_requested;
    let executable = data.state.restart_executable.take().unwrap_or(executable);
    // Release DRM/libseat and the Wayland socket before starting another host.
    drop(event_loop);
    drop(data);
    if restart {
        use std::os::unix::process::CommandExt;
        return Err(std::process::Command::new(executable)
            .args(std::env::args_os().skip(1))
            .exec()
            .into());
    }
    Ok(())
}

pub struct CalloopData {
    state: Compositor,
    display_handle: DisplayHandle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Backend {
    Nested,
    Native,
}

enum StartupAction {
    Help,
    Run {
        command: LaunchCommand,
        config_path: Option<PathBuf>,
        backend: Backend,
        dev: Option<PathBuf>,
    },
}

fn parse_arguments(
    arguments: impl IntoIterator<Item = OsString>,
) -> Result<StartupAction, &'static str> {
    let mut arguments = arguments.into_iter();
    let mut config_path = None;
    let mut backend = None;
    let mut dev = None;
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
        } else if flag == "--backend" {
            if backend.is_some() {
                return Err("--backend can only be specified once");
            }
            backend = Some(match arguments.next().as_deref().and_then(|s| s.to_str()) {
                Some("nested") => Backend::Nested,
                Some("native") => Backend::Native,
                _ => return Err("--backend requires nested or native"),
            });
        } else if flag == "--dev" {
            if dev.is_some() {
                return Err("--dev can only be specified once");
            }
            dev = Some(PathBuf::from(
                arguments
                    .next()
                    .ok_or("--dev requires a source directory")?,
            ));
        } else if flag == "--command" || flag == "-c" {
            let executable = arguments.next().ok_or("--command requires an executable")?;
            return Ok(StartupAction::Run {
                command: LaunchCommand {
                    executable,
                    arguments: arguments.collect(),
                },
                config_path,
                backend: backend.unwrap_or(Backend::Nested),
                dev,
            });
        } else {
            return Err("expected --backend, --dev, --config, --command, or --help");
        }
    }
    Ok(StartupAction::Run {
        command: LaunchCommand {
            executable: "alacritty".into(),
            arguments: Vec::new(),
        },
        config_path,
        backend: backend.unwrap_or(Backend::Nested),
        dev,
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
            ..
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
