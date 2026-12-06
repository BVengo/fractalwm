//! Explicit host rebuilds for sessions started with --dev.
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

pub(crate) struct Development {
    root: PathBuf,
    prefix: PathBuf,
    child: Option<Child>,
}

impl Development {
    pub(crate) fn new(root: PathBuf, executable: &Path) -> io::Result<Self> {
        // Installed hosts keep their prefix, including non-default installations.
        // A host launched by cargo installs into the normal user prefix.
        let prefix = executable
            .parent()
            .filter(|parent| parent.file_name().is_some_and(|name| name == "bin"))
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local")))
            .ok_or_else(|| io::Error::other("Cannot locate development installation prefix"))?;
        Ok(Self {
            root: root.canonicalize()?,
            prefix,
            child: None,
        })
    }

    pub(crate) fn installed_host(&self) -> PathBuf {
        self.prefix.join("bin/fractalwm")
    }

    pub(crate) fn start(&mut self) -> io::Result<()> {
        if self.child.is_some() {
            return Ok(());
        }
        let directory = self.root.join("target/fractalwm-dev");
        fs::create_dir_all(&directory)?;
        let log_path = directory.join("host-build.log");
        let log = File::create(&log_path)?;
        self.child = Some(
            Command::new("python3")
                .arg(self.root.join("scripts/install-dev.py"))
                .arg("--prefix")
                .arg(&self.prefix)
                .current_dir(&self.root)
                .stdin(Stdio::null())
                .stderr(Stdio::from(log.try_clone()?))
                .stdout(Stdio::from(log))
                .spawn()?,
        );
        tracing::info!(log = %log_path.display(), "Rebuilding host; successful installation will restart the session and close application windows");
        Ok(())
    }

    /// Poll without blocking input/rendering. Failed builds leave the session up.
    pub(crate) fn poll(&mut self) -> io::Result<bool> {
        let Some(child) = &mut self.child else {
            return Ok(false);
        };
        let Some(status) = child.try_wait()? else {
            return Ok(false);
        };
        self.child = None;
        if status.success() {
            tracing::info!("Host installed; restarting development session");
            Ok(true)
        } else {
            tracing::error!(%status, log = %self.root.join("target/fractalwm-dev/host-build.log").display(), "Host build/install failed; keeping current session");
            Ok(false)
        }
    }
}

impl crate::Compositor {
    pub(crate) fn rebuild_host(&mut self) {
        if let Some(development) = &mut self.development
            && let Err(error) = development.start()
        {
            tracing::error!(%error, "Cannot start host build/install; keeping current session");
        }
    }

    pub(crate) fn poll_host_build(&mut self) {
        if let Some(development) = &mut self.development {
            match development.poll() {
                Ok(true) => {
                    self.restart_executable = Some(development.installed_host());
                    self.restart_requested = true;
                    self.loop_signal.stop();
                }
                Ok(false) => {}
                Err(error) => tracing::error!(%error, "Cannot poll host build/install"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebuild_runs_once_and_only_success_requests_restart() {
        let directory =
            std::env::temp_dir().join(format!("fractalwm-host-build-{}", std::process::id()));
        let root = directory.join("checkout with spaces");
        let prefix = directory.join("custom prefix");
        fs::create_dir_all(root.join("scripts")).unwrap();
        let script = root.join("scripts/install-dev.py");
        fs::write(&script, "import sys\nprint(sys.argv)\nsys.exit(1)\n").unwrap();
        let mut development =
            Development::new(root.clone(), &prefix.join("bin/fractalwm")).unwrap();
        assert_eq!(development.installed_host(), prefix.join("bin/fractalwm"));
        assert!(!development.poll().unwrap());
        development.start().unwrap();
        let pid = development.child.as_ref().unwrap().id();
        development.start().unwrap();
        assert_eq!(development.child.as_ref().unwrap().id(), pid);
        development.child.as_mut().unwrap().wait().unwrap();
        assert!(!development.poll().unwrap());
        assert!(development.child.is_none());
        let log = fs::read_to_string(root.join("target/fractalwm-dev/host-build.log")).unwrap();
        assert!(log.contains("--prefix"));
        assert!(log.contains(prefix.to_str().unwrap()));
        fs::write(&script, "print('installed')\n").unwrap();
        development.start().unwrap();
        development.child.as_mut().unwrap().wait().unwrap();
        assert!(development.poll().unwrap());
        assert!(!development.poll().unwrap());
        assert_eq!(
            fs::read_to_string(root.join("target/fractalwm-dev/host-build.log")).unwrap(),
            "installed\n"
        );
        fs::remove_dir_all(directory).unwrap();
    }
}
