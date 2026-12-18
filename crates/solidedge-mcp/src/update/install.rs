// SPDX-License-Identifier: MIT OR Apache-2.0
//! Running Windows Installer on a verified package, in the scope of the current install.
//!
//! The scope is read from where the running program is: the package's per-user folder
//! (`%LOCALAPPDATA%\Programs\solidedge-mcp`) or its per-machine folder
//! (`%ProgramFiles%\solidedge-mcp`, `installer/solidedge-mcp.wxs`). The uninstall registry key
//! cannot tell (Windows writes it under HKLM for both scopes, `installer/README.md`), and the
//! folder needs no registry read. A copy anywhere else (another `INSTALLFOLDER`, a development
//! build) has no scope this code can tell; `--scope` names it.
//!
//! `msiexec.exe` is started by its full path in the system folder, never through a shell, with
//! each argument passed on its own; [`Runner`] lets tests record the invocation instead.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::paths::Env;

/// The install folder's name under the scope's programs folder (`solidedge-mcp.wxs`).
pub const INSTALL_DIR_NAME: &str = "solidedge-mcp";
/// The per-user programs folder under `%LOCALAPPDATA%`.
const USER_PROGRAMS: &str = "Programs";
/// Windows Installer exit codes (Microsoft's list, linked from `installer/README.md`): the
/// code, whether the product is installed after it, and what it means.
const INSTALLER_CODES: [(i32, bool, &str); 7] = [
    (0, true, "installed"),
    (3010, true, "installed; a file was in use, so Windows finishes at the next restart"),
    (1641, true, "installed; Windows Installer started a restart"),
    (1602, false, "cancelled, or the elevation prompt was declined"),
    (1603, false, "a fatal error during installation (a log says why: msiexec /l*v <file>)"),
    (1618, false, "another installation is running; try again when it has finished"),
    (1625, false, "refused by system policy"),
];

/// Per user or per machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Installed for one user, no administrator rights.
    PerUser,
    /// Installed for every user, needs an elevated prompt.
    PerMachine,
}

impl Scope {
    /// Reads `--scope`: `user` or `machine`.
    ///
    /// # Errors
    ///
    /// A message for any other value.
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "user" => Ok(Self::PerUser),
            "machine" => Ok(Self::PerMachine),
            other => Err(format!("--scope must be user or machine, not '{other}'")),
        }
    }

    /// The package properties that select this scope (`installer/README.md`, "Properties").
    #[must_use]
    pub fn properties(self) -> &'static [&'static str] {
        match self {
            Self::PerUser => &["ALLUSERS=2", "MSIINSTALLPERUSER=1"],
            Self::PerMachine => &["ALLUSERS=1"],
        }
    }

    /// The value of `--scope` that names this scope.
    #[must_use]
    pub fn option_value(self) -> &'static str {
        match self {
            Self::PerUser => "user",
            Self::PerMachine => "machine",
        }
    }

    /// The scope in words.
    #[must_use]
    pub fn words(self) -> &'static str {
        match self {
            Self::PerUser => "per user",
            Self::PerMachine => "per machine",
        }
    }
}

/// The folders the scope is read from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folders {
    /// The folder of the running program.
    pub exe_dir: Option<PathBuf>,
    /// `%LOCALAPPDATA%`.
    pub local_app_data: Option<PathBuf>,
    /// `%ProgramW6432%`, else `%ProgramFiles%` (the 64-bit programs folder).
    pub program_files: Option<PathBuf>,
    /// `%SystemRoot%`, else `%windir%`.
    pub system_root: Option<PathBuf>,
}

impl Folders {
    /// The folders from the environment and the running program's path.
    #[must_use]
    pub fn from_env(env: &dyn Env) -> Self {
        let var = |keys: &[&str]| {
            keys.iter().find_map(|key| env.var(key).filter(|v| !v.is_empty())).map(PathBuf::from)
        };
        let exe = std::env::current_exe().ok();
        Self {
            exe_dir: exe.as_deref().and_then(Path::parent).map(Path::to_path_buf),
            local_app_data: var(&["LOCALAPPDATA"]),
            program_files: var(&["ProgramW6432", "ProgramFiles"]),
            system_root: var(&["SystemRoot", "windir"]),
        }
    }

    /// The scope of the running program, when it is in the package's default folder of one.
    #[must_use]
    pub fn detect_scope(&self) -> Option<Scope> {
        let exe_dir = self.exe_dir.as_deref()?;
        let user =
            self.local_app_data.as_ref().map(|d| d.join(USER_PROGRAMS).join(INSTALL_DIR_NAME));
        let machine = self.program_files.as_ref().map(|d| d.join(INSTALL_DIR_NAME));
        if user.is_some_and(|dir| same_folder(&dir, exe_dir)) {
            return Some(Scope::PerUser);
        }
        if machine.is_some_and(|dir| same_folder(&dir, exe_dir)) {
            return Some(Scope::PerMachine);
        }
        None
    }

    /// `msiexec.exe` in the system folder, when it is there.
    ///
    /// # Errors
    ///
    /// A message when the system folder is unknown or holds no `msiexec.exe`.
    pub fn msiexec(&self) -> Result<PathBuf, String> {
        let root = self
            .system_root
            .as_ref()
            .ok_or_else(|| "cannot find Windows Installer: SystemRoot is not set".to_owned())?;
        let path = root.join("System32").join("msiexec.exe");
        if !path.is_file() {
            return Err(format!("cannot find Windows Installer at {}", path.display()));
        }
        Ok(path)
    }
}

/// Whether two folders are the same, ignoring case and a final separator (Windows paths).
fn same_folder(a: &Path, b: &Path) -> bool {
    let norm =
        |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    norm(a) == norm(b)
}

/// A program and its arguments, each passed on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    /// The program, by full path.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<OsString>,
}

impl Invocation {
    /// `msiexec.exe /i <package> /passive /norestart <scope properties>`.
    #[must_use]
    pub fn msiexec(msiexec: &Path, package: &Path, scope: Scope) -> Self {
        let mut args: Vec<OsString> = vec!["/i".into(), package.into(), "/passive".into()];
        args.push("/norestart".into());
        args.extend(scope.properties().iter().copied().map(OsString::from));
        Self { program: msiexec.to_path_buf(), args }
    }

    /// The command line as the user would type it (for the output only; nothing parses it).
    #[must_use]
    pub fn display(&self) -> String {
        let quote = |text: String| if text.contains(' ') { format!("\"{text}\"") } else { text };
        let mut line = quote(self.program.display().to_string());
        for arg in &self.args {
            line.push(' ');
            line.push_str(&quote(arg.to_string_lossy().into_owned()));
        }
        line
    }
}

/// Starts a program and waits for it.
pub trait Runner {
    /// Runs `invocation` to its end; its exit code (`None` when it has none).
    ///
    /// # Errors
    ///
    /// The error of starting it.
    fn run(&self, invocation: &Invocation) -> std::io::Result<Option<i32>>;
}

/// Runs programs for real.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessRunner;

impl Runner for ProcessRunner {
    fn run(&self, invocation: &Invocation) -> std::io::Result<Option<i32>> {
        Command::new(&invocation.program).args(&invocation.args).status().map(|s| s.code())
    }
}

/// What a Windows Installer exit code means: whether the product is now installed, and words.
#[must_use]
pub fn outcome(code: i32) -> (bool, &'static str) {
    INSTALLER_CODES.iter().find(|(known, _, _)| *known == code).map_or(
        (false, "failed (see Windows Installer's list of error codes)"),
        |(_, ok, words)| (*ok, *words),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folders(exe_dir: &str) -> Folders {
        Folders {
            exe_dir: Some(PathBuf::from(exe_dir)),
            local_app_data: Some(PathBuf::from(r"C:\Users\Ann\AppData\Local")),
            program_files: Some(PathBuf::from(r"C:\Program Files")),
            system_root: None,
        }
    }

    #[test]
    fn the_scope_comes_from_the_default_folders() {
        let table = [
            (r"C:\Users\Ann\AppData\Local\Programs\solidedge-mcp", Some(Scope::PerUser)),
            (r"c:\users\ann\appdata\local\programs\SOLIDEDGE-MCP\", Some(Scope::PerUser)),
            (r"C:\Program Files\solidedge-mcp", Some(Scope::PerMachine)),
            ("C:/Program Files/solidedge-mcp", Some(Scope::PerMachine)),
            (r"C:\Program Files\solidedge-mcp\bin", None),
            (r"C:\Users\Ann\AppData\Local\Programs", None),
            (r"D:\Tools\solidedge-mcp", None),
            (r"C:\src\solidedge-mcp-rs\target\release", None),
        ];
        for (exe_dir, expected) in table {
            assert_eq!(folders(exe_dir).detect_scope(), expected, "{exe_dir}");
        }
        assert_eq!(Folders::default().detect_scope(), None);
    }

    #[test]
    fn the_scope_option_takes_two_words() {
        assert_eq!(Scope::parse("user"), Ok(Scope::PerUser));
        assert_eq!(Scope::parse("machine"), Ok(Scope::PerMachine));
        assert_eq!(Scope::parse("all"), Err("--scope must be user or machine, not 'all'".into()));
    }

    #[test]
    fn msiexec_gets_the_package_and_the_scope_as_separate_arguments() {
        let msiexec = Path::new(r"C:\Windows\System32\msiexec.exe");
        let package = Path::new(r"C:\Users\Ann Lee\Temp\run\solidedge-mcp-1.2.3-x64.msi");
        let user = Invocation::msiexec(msiexec, package, Scope::PerUser);
        assert_eq!(user.program, msiexec);
        let args: Vec<_> = user.args.iter().map(|a| a.to_str().unwrap()).collect();
        let package_arg = package.to_str().unwrap();
        let expected = ["/i", package_arg, "/passive", "/norestart"];
        assert_eq!(args[..4], expected);
        assert_eq!(args[4..], ["ALLUSERS=2", "MSIINSTALLPERUSER=1"]);
        assert_eq!(
            user.display(),
            r#"C:\Windows\System32\msiexec.exe /i "C:\Users\Ann Lee\Temp\run\solidedge-mcp-1.2.3-x64.msi" /passive /norestart ALLUSERS=2 MSIINSTALLPERUSER=1"#
        );
        let machine = Invocation::msiexec(msiexec, package, Scope::PerMachine);
        assert_eq!(machine.args.last().unwrap(), "ALLUSERS=1");
        assert_eq!(machine.args.len(), 5);
    }

    #[test]
    fn msiexec_is_looked_for_in_the_system_folder() {
        let none = Folders::default();
        assert!(none.msiexec().unwrap_err().contains("SystemRoot is not set"));
        let wrong = Folders { system_root: Some(PathBuf::from(r"Z:\no-such-windows")), ..none };
        assert!(wrong.msiexec().unwrap_err().contains(r"Z:\no-such-windows\System32\msiexec.exe"));
    }

    #[test]
    fn installer_codes_read_as_words() {
        assert_eq!(outcome(0), (true, "installed"));
        assert!(outcome(3010).0);
        assert!(outcome(1641).0);
        for code in [1602, 1603, 1618, 1625, 1] {
            assert!(!outcome(code).0, "{code}");
        }
    }
}
