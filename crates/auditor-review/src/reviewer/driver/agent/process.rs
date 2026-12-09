//! What every runtime's process shares: a directory of its own under the
//! work directory, a minimal environment, and its standard error in a log.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

/// The environment a runtime keeps; its login lives under `HOME`.
const KEPT_ENVIRONMENT: [&str; 4] = ["HOME", "PATH", "USER", "LANG"];

/// One question's session directory: the runtime's empty working
/// directory, its standard error, and whatever else the runtime keeps there.
pub(super) struct SessionDirectory {
    base: PathBuf,
    runtime: &'static str,
    /// The runtime's empty working directory.
    pub directory: PathBuf,
    /// The runtime's standard error.
    pub stderr: PathBuf,
}

impl SessionDirectory {
    /// Makes the question's directory, with its working directory and the
    /// named subdirectories empty, whatever an earlier session left.
    pub fn make(
        work_dir: &Path,
        question_id: &str,
        runtime: &'static str,
        subdirectories: &[&str],
    ) -> Result<Self, String> {
        let name = question_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>();
        let base = work_dir.join(name);
        let session = Self {
            directory: base.join("cwd"),
            stderr: base.join("stderr.log"),
            base,
            runtime,
        };
        for directory in std::iter::once(&session.directory)
            .cloned()
            .chain(subdirectories.iter().map(|name| session.path(name)))
        {
            if directory.exists() {
                fs::remove_dir_all(&directory).map_err(|error| session.error(error))?;
            }
            fs::create_dir_all(&directory).map_err(|error| session.error(error))?;
        }
        Ok(session)
    }

    /// A file or directory in the session's directory.
    pub fn path(&self, name: &str) -> PathBuf {
        self.base.join(name)
    }

    /// The error for a session file that could not be made.
    pub fn error(&self, error: std::io::Error) -> String {
        format!("the {} session's files: {error}", self.runtime)
    }
}

/// Clears the command's environment down to what a runtime keeps.
pub(super) fn minimal_environment(command: &mut Command) -> &mut Command {
    command.env_clear().envs(
        KEPT_ENVIRONMENT
            .iter()
            .filter_map(|name| std::env::var_os(name).map(|value| (*name, value))),
    )
}

/// Starts `runtime`'s command with its standard error written to `log`.
pub(super) fn spawn_logged(
    command: &mut Command,
    log: &Path,
    runtime: &str,
) -> Result<Child, String> {
    let stderr = fs::File::create(log)
        .map_err(|error| format!("{runtime}'s log could not be made: {error}"))?;
    command
        .stderr(stderr)
        .spawn()
        .map_err(|error| format!("{runtime} did not start: {error}"))
}

/// Writes a test's fake runtime as an executable. Another process makes it,
/// so this one never holds it open for writing: a test thread forking at that
/// moment would keep that open, and running the fake would fail as busy.
#[cfg(test)]
pub(super) fn fake_executable(path: &Path, script: &str) {
    let source = path.with_extension("script");
    fs::write(&source, script).unwrap();
    let installed = Command::new("install")
        .args(["-m", "755"])
        .arg(&source)
        .arg(path)
        .status()
        .unwrap();
    assert!(installed.success(), "install {}", path.display());
}
