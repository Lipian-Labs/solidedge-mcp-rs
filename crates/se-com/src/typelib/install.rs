// SPDX-License-Identifier: MIT OR Apache-2.0
//! Finding a Solid Edge installation and the type libraries in it.

use std::collections::HashSet;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CLASSES_ROOT, KEY_READ, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegCloseKey,
    RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
};
use windows::core::{PCWSTR, PWSTR};

use super::error::TypeLibError;

/// The environment variable that names the installation (its root or its `Program` folder).
pub(crate) const INSTALL_ENV: &str = "SE_MCP_INSTALL";

/// The folder under the installation root that holds the executables and type libraries.
const PROGRAM: &str = "Program";

/// The ProgID every Solid Edge installation registers for its automation server.
const PROG_ID: &str = "SolidEdge.Application";

/// The longest registry string read, in UTF-16 units. Paths and CLSIDs are far shorter; the cap
/// only bounds what a damaged registry value can make the reader allocate.
const MAX_REG_STRING: usize = 32 * 1024;

/// A registry key name is at most 255 characters.
const MAX_KEY_NAME: usize = 256;

/// The registry subkey that holds a type library's file for this process's bitness.
#[cfg(target_pointer_width = "64")]
const PLATFORM_SUBKEY: &str = "win64";
#[cfg(not(target_pointer_width = "64"))]
const PLATFORM_SUBKEY: &str = "win32";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// An open registry key, closed on drop.
struct RegKey(HKEY);

impl RegKey {
    fn open(parent: HKEY, subkey: &str) -> Option<Self> {
        let name = wide(subkey);
        let mut key = HKEY::default();
        // SAFETY: `name` is NUL-terminated and outlives the call; `key` is a live out location.
        let status =
            unsafe { RegOpenKeyExW(parent, PCWSTR(name.as_ptr()), None, KEY_READ, &raw mut key) };
        (status == ERROR_SUCCESS).then_some(Self(key))
    }

    /// The names of the subkeys, in registry order. Stops at the first failure.
    fn subkeys(&self) -> Vec<String> {
        let mut names = Vec::new();
        let mut buffer = [0u16; MAX_KEY_NAME];
        for index in 0u32.. {
            let mut len = u32::try_from(buffer.len()).unwrap_or(0);
            // SAFETY: `buffer` is a live buffer of `len` UTF-16 units; the call writes at most
            // that many and stores the count written (without the NUL) in `len`.
            let status = unsafe {
                RegEnumKeyExW(
                    self.0,
                    index,
                    Some(PWSTR(buffer.as_mut_ptr())),
                    &raw mut len,
                    None,
                    None,
                    None,
                    None,
                )
            };
            if status != ERROR_SUCCESS {
                break;
            }
            let len = usize::try_from(len).unwrap_or(0);
            if let Some(name) = buffer.get(..len) {
                names.push(String::from_utf16_lossy(name));
            }
        }
        names
    }
}

impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful `RegOpenKeyExW` and is closed once, here.
        // A failure to close cannot be acted on and is ignored.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// Reads the default value of `parent\subkey` as a string (`REG_SZ`, or `REG_EXPAND_SZ` with its
/// variables expanded). `None` when it is missing, of another type or over the size cap.
fn reg_default_string(parent: HKEY, subkey: &str) -> Option<String> {
    let name = wide(subkey);
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
    let mut buffer: Vec<u16> = vec![0; 260];
    // Expanded values can outgrow the size first reported; retry a few times on ERROR_MORE_DATA.
    for _ in 0..4 {
        let mut bytes = u32::try_from(buffer.len().checked_mul(2)?).ok()?;
        // SAFETY: `name` is NUL-terminated; `buffer` is a live, writable buffer of `bytes` bytes,
        // and the call stores the byte count written (or needed) in `bytes`.
        let status = unsafe {
            RegGetValueW(
                parent,
                PCWSTR(name.as_ptr()),
                PCWSTR::null(),
                flags,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&raw mut bytes),
            )
        };
        let units = usize::try_from(bytes).ok()?.div_ceil(2);
        if status == ERROR_MORE_DATA && units <= MAX_REG_STRING && units > buffer.len() {
            buffer.resize(units, 0);
            continue;
        }
        if status != ERROR_SUCCESS {
            return None;
        }
        let text = buffer.get(..units.min(buffer.len()))?;
        let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        return text.get(..end).map(String::from_utf16_lossy);
    }
    None
}

/// The executable path at the start of a `LocalServer32` command line.
///
/// A quoted path is everything up to the closing quote. An unquoted one may hold spaces, so it runs
/// to the first `.exe` (any case) that ends a token: at the end of the line or before whitespace.
/// An `.exe` inside the path (a folder named `x.exe\`) is skipped. Without such an `.exe`, the
/// path is the first whitespace-separated token.
pub(crate) fn server_executable(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    let quoted = command.strip_prefix('"').and_then(|rest| rest.split_once('"'));
    let path = match quoted {
        Some((inside, _)) => inside,
        None => {
            let unquoted = command.strip_prefix('"').unwrap_or(command);
            exe_prefix(unquoted).or_else(|| unquoted.split_whitespace().next()).unwrap_or("")
        }
    };
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// The prefix of `command` up to and including the first `.exe` (any case) that ends a token.
fn exe_prefix(command: &str) -> Option<&str> {
    // ASCII lower-casing keeps every byte offset, so offsets found in `lower` index `command`.
    let lower = command.to_ascii_lowercase();
    lower.match_indices(".exe").find_map(|(start, suffix)| {
        let end = start.checked_add(suffix.len())?;
        let at_boundary = command.get(end..)?.chars().next().is_none_or(char::is_whitespace);
        if at_boundary { command.get(..end) } else { None }
    })
}

/// `true` for a CLSID in registry form, `{8-4-4-4-12}` hex digits.
pub(crate) fn is_clsid(text: &str) -> bool {
    let Some(inner) = text.strip_prefix('{').and_then(|t| t.strip_suffix('}')) else {
        return false;
    };
    let groups: Vec<&str> = inner.split('-').collect();
    groups.iter().map(|g| g.len()).eq([8, 4, 4, 4, 12])
        && groups.iter().all(|g| g.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Turns a `\\?\C:\...` path from `canonicalize` back into the ordinary `C:\...` form. Other
/// verbatim forms (UNC shares, device paths) are kept as they are.
pub(crate) fn strip_verbatim(path: PathBuf) -> PathBuf {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let prefix: Vec<u16> = r"\\?\".encode_utf16().collect();
    match wide.strip_prefix(prefix.as_slice()) {
        Some(rest @ [drive, colon, ..])
            if u8::try_from(*drive).is_ok_and(|d| d.is_ascii_alphabetic())
                && *colon == u16::from(b':') =>
        {
            PathBuf::from(OsString::from_wide(rest))
        }
        _ => path,
    }
}

/// The full, long-name form of an existing path (8.3 short names expanded), or the path as given
/// when it cannot be resolved.
fn long_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).map_or_else(|_| path.to_path_buf(), strip_verbatim)
}

/// The `Program` folder for `path`: `path\Program` when that is a folder (the installation root
/// was given), otherwise `path` itself when it is a folder.
pub(crate) fn program_dir(path: &Path) -> Option<PathBuf> {
    let program = path.join(PROGRAM);
    if program.is_dir() {
        Some(long_path(&program))
    } else {
        path.is_dir().then(|| long_path(path))
    }
}

/// The `Program` folder of the registered automation server: ProgID, then its CLSID (following
/// `CurVer` when the ProgID is version-independent), then the CLSID's `LocalServer32` command.
fn registered_program_dir() -> Option<PathBuf> {
    let prog_id = reg_default_string(HKEY_CLASSES_ROOT, &format!(r"{PROG_ID}\CurVer"))
        .filter(|v| !v.is_empty() && !v.contains('\\'))
        .unwrap_or_else(|| PROG_ID.to_owned());
    let clsid = reg_default_string(HKEY_CLASSES_ROOT, &format!(r"{prog_id}\CLSID"))?;
    let clsid = clsid.trim();
    if !is_clsid(clsid) {
        return None;
    }
    let command = reg_default_string(HKEY_CLASSES_ROOT, &format!(r"CLSID\{clsid}\LocalServer32"))?;
    let folder = server_executable(&command)?.parent()?.to_path_buf();
    folder.is_dir().then(|| long_path(&folder))
}

/// See [`super::find_install_dir`].
pub(crate) fn find_install_dir() -> Option<PathBuf> {
    match std::env::var_os(INSTALL_ENV) {
        Some(value) if !value.is_empty() => program_dir(Path::new(&value)),
        _ => registered_program_dir(),
    }
}

/// `true` when `path` has the extension `ext`, compared without regard to case.
fn has_extension(path: &Path, ext: &str) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// The start of a type library in the MSFT format (the one MIDL writes), version 2.1.
const MSFT_MAGIC: &[u8] = b"MSFT\x02\x00\x01\x00";
/// The start of a type library in the older SLTG format.
const SLTG_MAGIC: &[u8] = b"SLTG";
/// The start of a Windows executable image (DLL, EXE, OCX).
const PE_MAGIC: &[u8] = b"MZ";
/// The largest file searched for an embedded type library: far above any real module, it only
/// bounds the memory a wrong file can take.
const MAX_SCAN_BYTES: u64 = 512 * 1024 * 1024;

/// `true` when `bytes` hold a type library: a stand-alone one starts with the MSFT or SLTG magic;
/// an executable image embeds one as a resource, which is a complete library with the same magic.
pub(crate) fn holds_type_library(bytes: &[u8]) -> bool {
    let contains = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    bytes.starts_with(MSFT_MAGIC)
        || bytes.starts_with(SLTG_MAGIC)
        || (bytes.starts_with(PE_MAGIC) && (contains(MSFT_MAGIC) || contains(SLTG_MAGIC)))
}

/// Reads `path` (up to [`MAX_SCAN_BYTES`]) and checks [`holds_type_library`]. A file that cannot
/// be read is not a candidate.
fn file_holds_type_library(path: &Path) -> bool {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path) else { return false };
    let mut bytes = Vec::new();
    if file.take(MAX_SCAN_BYTES).read_to_end(&mut bytes).is_err() {
        return false;
    }
    holds_type_library(&bytes)
}

/// See [`super::find_type_libraries`].
pub(crate) fn find_type_libraries(dir: &Path) -> Result<Vec<PathBuf>, TypeLibError> {
    let io_error = |source| TypeLibError::Io { path: dir.to_path_buf(), source };
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(io_error)? {
        let path = entry.map_err(io_error)?.path();
        if has_extension(&path, "tlb") && path.is_file() && file_holds_type_library(&path) {
            found.push(path);
        }
    }
    found.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    Ok(found)
}

/// Splits a registered type-library path into the file and its resource index: `x.dll\2` names
/// the second type library in `x.dll`. A path that is itself a file has no index.
pub(crate) fn split_resource_index(path: &Path) -> (PathBuf, Option<u32>) {
    if !path.is_file()
        && let (Some(parent), Some(name)) = (path.parent(), path.file_name())
        && let Some(index) = name.to_str().and_then(|n| n.parse::<u32>().ok())
    {
        return (parent.to_path_buf(), Some(index));
    }
    (path.to_path_buf(), None)
}

/// `true` for a key under a type-library version that names a locale (hex digits, like `0` or
/// `409`), as opposed to `FLAGS` or `HELPDIR`.
pub(crate) fn is_locale_key(name: &str) -> bool {
    !name.is_empty() && name.len() <= 8 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `true` when `path` lies under `dir`; both are compared in their canonical long form, without
/// regard to case.
fn lies_under(path: &Path, dir_key: &str) -> bool {
    let key = canonical_key(path);
    key.strip_prefix(dir_key).is_some_and(|rest| rest.starts_with('\\'))
}

fn canonical_key(path: &Path) -> String {
    long_path(path).to_string_lossy().to_lowercase()
}

/// See [`super::find_registered_type_libraries`].
pub(crate) fn find_registered_type_libraries(dir: &Path) -> Vec<PathBuf> {
    let dir_key = canonical_key(dir);
    let dir_key = dir_key.trim_end_matches('\\');
    let Some(root) = RegKey::open(HKEY_CLASSES_ROOT, "TypeLib") else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for guid in root.subkeys() {
        let Some(guid_key) = RegKey::open(root.0, &guid) else { continue };
        for version in guid_key.subkeys() {
            let Some(version_key) = RegKey::open(guid_key.0, &version) else { continue };
            for locale in version_key.subkeys().into_iter().filter(|l| is_locale_key(l)) {
                let subkey = format!(r"{locale}\{PLATFORM_SUBKEY}");
                let Some(value) = reg_default_string(version_key.0, &subkey) else { continue };
                let registered = PathBuf::from(value.trim().trim_matches('"'));
                let (file, index) = split_resource_index(&registered);
                if !file.is_file() || !lies_under(&file, dir_key) || !file_holds_type_library(&file)
                {
                    continue;
                }
                let file = long_path(&file);
                let path = match index {
                    Some(index) => file.join(index.to_string()),
                    None => file,
                };
                if seen.insert(path.to_string_lossy().to_lowercase()) {
                    found.push(path);
                }
            }
        }
    }
    found.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    found
}

/// See [`super::discover_type_libraries`].
pub(crate) fn discover_type_libraries(
    dir: &Path,
    extra: &[PathBuf],
) -> Result<Vec<PathBuf>, TypeLibError> {
    let mut all = find_type_libraries(dir)?;
    all.extend(find_registered_type_libraries(dir));
    all.extend(extra.iter().cloned());
    let mut seen = HashSet::new();
    let mut unique = Vec::with_capacity(all.len());
    for path in all {
        let (file, index) = split_resource_index(&path);
        let key = format!("{}|{index:?}", canonical_key(&file));
        if seen.insert(key) {
            unique.push(path);
        }
    }
    unique.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    Ok(unique)
}

#[cfg(test)]
mod tests {
    use std::path::Component;

    use super::*;

    #[test]
    fn server_executable_table() {
        let cases: [(&str, Option<&str>); 13] = [
            // Short 8.3 path plus an argument, the shape the registry really holds.
            (
                r"C:\PROGRA~1\Vendor\APP~1\Program\Tool.exe /automation",
                Some(r"C:\PROGRA~1\Vendor\APP~1\Program\Tool.exe"),
            ),
            // A folder whose name ends in `.exe` is not the executable.
            (
                r"D:\vendor.exe\Program\Tool.exe /automation",
                Some(r"D:\vendor.exe\Program\Tool.exe"),
            ),
            (r"D:\a.exe\b.EXE\Tool.exe", Some(r"D:\a.exe\b.EXE\Tool.exe")),
            // Quoted, with arguments, and with a quoted folder named `.exe`.
            (
                r#""C:\Program Files\Some App\Program\Tool.exe" /automation -x"#,
                Some(r"C:\Program Files\Some App\Program\Tool.exe"),
            ),
            (r#""D:\odd.exe dir\Tool.exe" /automation"#, Some(r"D:\odd.exe dir\Tool.exe")),
            // Unquoted with spaces.
            (
                r"C:\Program Files\Some App\Program\Tool.exe /automation",
                Some(r"C:\Program Files\Some App\Program\Tool.exe"),
            ),
            // Trailing whitespace, tab separator.
            ("C:\\Some App\\Tool.exe   \t ", Some(r"C:\Some App\Tool.exe")),
            ("C:\\Some App\\Tool.exe\t/automation", Some(r"C:\Some App\Tool.exe")),
            // Upper-case extension.
            (
                r"C:\Program Files\Some App\Program\Tool.EXE",
                Some(r"C:\Program Files\Some App\Program\Tool.EXE"),
            ),
            // No `.exe` at all, or only inside the path: the first token.
            (r"C:\tools\server.com -x", Some(r"C:\tools\server.com")),
            (r"C:\tools.exe\server -x", Some(r"C:\tools.exe\server")),
            ("   ", None),
            (r#""""#, None),
        ];
        for (command, expected) in cases {
            assert_eq!(server_executable(command), expected.map(PathBuf::from), "{command:?}");
        }
        // An unterminated quote is read as an unquoted command.
        assert_eq!(
            server_executable(r#""C:\Some App\Tool.exe /automation"#),
            Some(PathBuf::from(r"C:\Some App\Tool.exe"))
        );
    }

    #[test]
    fn clsid_shape() {
        assert!(is_clsid("{00000000-0000-0000-C000-000000000046}"));
        assert!(is_clsid("{0000000a-000b-000c-000d-00000000000e}"));
        assert!(!is_clsid("00000000-0000-0000-C000-000000000046"));
        assert!(!is_clsid("{00000000-0000-0000-C000-00000000004}"));
        assert!(!is_clsid("{00000000-0000-0000-C000-00000000004G}"));
        assert!(!is_clsid(r"{..\..}"));
    }

    #[test]
    fn verbatim_prefix_is_stripped_for_drive_paths_only() {
        assert_eq!(strip_verbatim(PathBuf::from(r"\\?\C:\a\b")), PathBuf::from(r"C:\a\b"));
        assert_eq!(
            strip_verbatim(PathBuf::from(r"\\?\UNC\server\share")),
            PathBuf::from(r"\\?\UNC\server\share")
        );
        assert_eq!(strip_verbatim(PathBuf::from(r"C:\a")), PathBuf::from(r"C:\a"));
    }

    #[test]
    fn type_library_signatures() {
        assert!(holds_type_library(b"MSFT\x02\x00\x01\x00rest"));
        assert!(holds_type_library(b"SLTGrest"));
        assert!(holds_type_library(b"MZ....resources....MSFT\x02\x00\x01\x00...."));
        assert!(holds_type_library(b"MZ....SLTG...."));
        assert!(!holds_type_library(b"MZ....managed metadata only...."));
        assert!(!holds_type_library(b"MSFT\x01\x00\x00\x00"));
        assert!(!holds_type_library(b"plain text MSFT\x02\x00\x01\x00"));
        assert!(!holds_type_library(b""));
    }

    #[test]
    fn locale_keys() {
        assert!(is_locale_key("0"));
        assert!(is_locale_key("409"));
        assert!(!is_locale_key("FLAGS"));
        assert!(!is_locale_key("HELPDIR"));
        assert!(!is_locale_key(""));
    }

    /// A scratch folder under the target directory, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("se-com-typelib-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The canonical spelling of an existing folder, worked out here without the code under test:
    /// `std::fs::canonicalize`, then the `\\?\` prefix removed by hand.
    fn canonical_by_hand(path: &Path) -> PathBuf {
        let canonical = std::fs::canonicalize(path).unwrap();
        let text = canonical.to_str().unwrap();
        PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text))
    }

    #[test]
    fn program_dir_accepts_the_root_or_the_program_folder() {
        let scratch = Scratch::new("program");
        let root = scratch.0.join("Install");
        let program = root.join("Program");
        std::fs::create_dir_all(&program).unwrap();
        let expected = canonical_by_hand(&scratch.0).join("Install").join("Program");
        assert_eq!(program_dir(&root), Some(expected.clone()));
        assert_eq!(program_dir(&program), Some(expected.clone()));
        let found = program_dir(&root).unwrap();
        let tail: Vec<_> = found.components().rev().take(2).collect();
        assert_eq!(
            tail,
            [Component::Normal("Program".as_ref()), Component::Normal("Install".as_ref())]
        );
        assert!(found.components().all(|c| !c.as_os_str().to_string_lossy().contains('~')));
        assert_eq!(program_dir(&root.join("missing")), None);
    }

    /// The 8.3 short form of `path`, from `GetShortPathNameW`.
    fn short_path(path: &Path) -> PathBuf {
        use windows::Win32::Storage::FileSystem::GetShortPathNameW;
        let long = wide(path.to_str().unwrap());
        let mut buffer = vec![0u16; 1024];
        // SAFETY: `long` is NUL-terminated; the binding passes `buffer`'s length as its capacity.
        let len = unsafe { GetShortPathNameW(PCWSTR(long.as_ptr()), Some(&mut buffer)) };
        let len = usize::try_from(len).unwrap();
        assert!(len > 0 && len < buffer.len(), "GetShortPathNameW failed for {}", path.display());
        PathBuf::from(String::from_utf16(&buffer[..len]).unwrap())
    }

    #[test]
    fn long_path_expands_a_real_short_path() {
        let scratch = Scratch::new("short");
        let long = scratch.0.join("A Folder With A Long Name").join("Another Long Folder Name");
        std::fs::create_dir_all(&long).unwrap();
        let short = short_path(&long);
        if short == long {
            // 8.3 names are disabled on this volume: there is no short spelling to expand.
            println!("8.3 names disabled for {}; nothing to expand", long.display());
            return;
        }
        let expected = canonical_by_hand(&scratch.0)
            .join("A Folder With A Long Name")
            .join("Another Long Folder Name");
        assert_eq!(long_path(&short), expected);
    }

    #[test]
    fn type_libraries_are_listed_by_extension_and_sorted() {
        let scratch = Scratch::new("list");
        for name in ["b.tlb", "A.TLB", "c.dll", "d.tlb.txt"] {
            std::fs::write(scratch.0.join(name), b"MSFT\x02\x00\x01\x00 synthetic").unwrap();
        }
        // An executable image named like a type library but holding none is not listed.
        std::fs::write(scratch.0.join("f.tlb"), b"MZ no library here").unwrap();
        std::fs::create_dir(scratch.0.join("e.tlb")).unwrap();
        let found = find_type_libraries(&scratch.0).unwrap();
        let names: Vec<_> =
            found.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["A.TLB", "b.tlb"]);
        assert!(matches!(
            find_type_libraries(&scratch.0.join("missing")),
            Err(TypeLibError::Io { .. })
        ));
    }

    #[test]
    fn resource_index_is_split_off_a_registered_path() {
        let scratch = Scratch::new("index");
        let dll = scratch.0.join("lib.dll");
        std::fs::write(&dll, b"x").unwrap();
        assert_eq!(split_resource_index(&dll.join("2")), (dll.clone(), Some(2)));
        assert_eq!(split_resource_index(&dll), (dll.clone(), None));
        let missing = scratch.0.join("gone.tlb");
        assert_eq!(split_resource_index(&missing), (missing.clone(), None));
    }

    #[test]
    fn discovery_merges_extras_without_duplicates() {
        let scratch = Scratch::new("discover");
        let tlb = scratch.0.join("one.tlb");
        std::fs::write(&tlb, b"SLTG synthetic").unwrap();
        let elsewhere = Scratch::new("discover-extra");
        let dll = elsewhere.0.join("embedded.dll");
        std::fs::write(&dll, b"x").unwrap();
        let upper = PathBuf::from(tlb.to_string_lossy().to_uppercase());
        let found = discover_type_libraries(&scratch.0, &[dll.clone(), upper]).unwrap();
        assert_eq!(found.len(), 2);
        assert!(found.contains(&tlb));
        assert!(found.contains(&dll));
    }
}
