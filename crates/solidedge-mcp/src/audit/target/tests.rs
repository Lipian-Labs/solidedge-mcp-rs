// SPDX-License-Identifier: MIT OR Apache-2.0
//! Where the audit log goes, with an injected environment.

use super::*;
use crate::paths::FixedEnv;

fn default_folder() -> PathBuf {
    PathBuf::from(r"C:\Local").join("solidedge-mcp-rs").join("audit")
}

const LOCAL: (&str, &str) = ("LOCALAPPDATA", r"C:\Local");

#[test]
fn an_absolute_folder_in_the_variable_is_used() {
    let env = FixedEnv(&[LOCAL, ("SE_MCP_AUDIT", r"D:\logs\audit")]);
    let (setting, warning) = AuditSetting::from_env(&env).unwrap();
    assert_eq!(setting, AuditSetting::Folder(AuditFolder::new(PathBuf::from(r"D:\logs\audit"))));
    assert_eq!(warning, None);
}

#[test]
fn unset_or_empty_gives_the_per_user_folder() {
    for env in [FixedEnv(&[LOCAL]), FixedEnv(&[LOCAL, ("SE_MCP_AUDIT", "")])] {
        let (setting, warning) = AuditSetting::from_env(&env).unwrap();
        assert_eq!(setting.folder(), Some(default_folder().as_path()));
        assert_eq!(warning, None);
    }
}

#[test]
fn a_folder_that_is_not_absolute_and_local_is_refused_with_a_warning() {
    let refused = [
        "audit",
        r"logs\audit",
        r"\audit",
        "C:audit",
        "off",
        r"\\server\share\audit",
        "//server/share/audit",
        r"\\?\C:\audit",
        r"\\?\UNC\server\share\audit",
        r"\\.\C:\audit",
    ];
    for value in refused {
        let env = FixedEnv(&[LOCAL, ("SE_MCP_AUDIT", value)]);
        let (setting, warning) = AuditSetting::from_env(&env).unwrap();
        assert_eq!(setting.folder(), Some(default_folder().as_path()), "{value}");
        assert_eq!(
            warning.unwrap(),
            format!(
                "SE_MCP_AUDIT=\"{value}\" is not an absolute folder on a local drive; the \
                 audit log is kept in {} instead",
                default_folder().display()
            )
        );
    }
}

/// An environment whose drive N: is a network drive.
struct MappedN<'a>(FixedEnv<'a>);

impl Env for MappedN<'_> {
    fn var(&self, key: &str) -> Option<std::ffi::OsString> {
        self.0.var(key)
    }

    fn is_remote_drive(&self, letter: char) -> bool {
        letter.eq_ignore_ascii_case(&'n')
    }
}

#[test]
fn a_folder_on_a_network_drive_is_refused() {
    let env = MappedN(FixedEnv(&[LOCAL, ("SE_MCP_AUDIT", r"N:\audit")]));
    let (setting, warning) = AuditSetting::from_env(&env).unwrap();
    assert_eq!(setting.folder(), Some(default_folder().as_path()));
    assert!(warning.unwrap().starts_with(r#"SE_MCP_AUDIT="N:\audit" is not an absolute folder"#));
    let env = MappedN(FixedEnv(&[LOCAL, ("SE_MCP_AUDIT", r"D:\logs")]));
    assert_eq!(AuditSetting::from_env(&env).unwrap(), (on(r"D:\logs"), None));
}

fn on(path: &str) -> AuditSetting {
    AuditSetting::Folder(AuditFolder::new(PathBuf::from(path)))
}

#[test]
fn a_long_refused_value_is_shown_cut() {
    let long = "x".repeat(500);
    let env = FixedEnv(&[LOCAL, ("SE_MCP_AUDIT", &long)]);
    let warning = AuditSetting::from_env(&env).unwrap().1.unwrap();
    assert!(warning.starts_with(&format!("SE_MCP_AUDIT=\"{}\" is", "x".repeat(120))), "{warning}");
}

#[test]
fn without_a_data_folder_there_is_no_default() {
    let err = AuditSetting::from_env(&FixedEnv(&[])).unwrap_err();
    assert_eq!(err, NoAuditFolder);
    assert_eq!(
        err.to_string(),
        "cannot tell where to keep the audit log: LOCALAPPDATA is not set; set SE_MCP_AUDIT to \
         an absolute folder"
    );
    assert!(AuditSetting::from_env(&FixedEnv(&[("SE_MCP_AUDIT", "relative")])).is_err());
}

#[test]
fn off_has_no_folder_and_the_cap_is_ten_mebibytes() {
    assert_eq!(AuditSetting::Off.folder(), None);
    // 10 MiB: 10 * 1024 * 1024.
    assert_eq!(MAX_FILE_BYTES, 10_485_760);
    assert_eq!(AuditFolder::new(PathBuf::from(r"C:\a")).max_file_bytes, MAX_FILE_BYTES);
}
