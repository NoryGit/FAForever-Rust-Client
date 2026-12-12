//! Registering this executable for `faf://` links and replay files, for the
//! current user: what the Tauri installer writes (`deep-link` and
//! `fileAssociations` in `src-tauri/tauri.conf.json`), until the native client
//! has an installer of its own.
//!
//! Only on request, never at startup: a development build registering itself
//! would take the links and replays away from an installed client.
//!
//! - `faf-gpui --register-handlers` points `faf://`, `.fafreplay` and
//!   `.scfareplay` at this executable;
//! - `faf-gpui --unregister-handlers` removes those keys, and only those that
//!   still point at this executable.
//!
//! A link or a replay then starts the client with it as an argument, which the
//! single-instance hand-over (`instance.rs`) passes to a running client.

const REGISTER: &str = "--register-handlers";
const UNREGISTER: &str = "--unregister-handlers";

/// The URL scheme, as in `faf_domain::protocol::deep_link`.
#[cfg(any(windows, test))]
const SCHEME: &str = "faf";
/// The replay types and their descriptions (`fileAssociations`).
#[cfg(any(windows, test))]
const REPLAY_TYPES: [(&str, &str); 2] = [
    ("fafreplay", "Forged Alliance Forever replay"),
    ("scfareplay", "Supreme Commander: Forged Alliance replay"),
];

/// One registry value under `HKEY_CURRENT_USER\Software\Classes`: the key,
/// the value's name (`None` for the key's default value) and its text.
#[cfg(any(windows, test))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    key: String,
    name: Option<&'static str>,
    data: String,
}

#[cfg(any(windows, test))]
fn entry(key: impl Into<String>, name: Option<&'static str>, data: impl Into<String>) -> Entry {
    Entry {
        key: key.into(),
        name,
        data: data.into(),
    }
}

/// The program identifier a replay type is opened with.
#[cfg(any(windows, test))]
fn prog_id(extension: &str) -> String {
    format!("com.faforever.rustclient.{extension}")
}

/// The command Windows runs for a link or a file.
#[cfg(any(windows, test))]
fn open_command(exe: &str) -> String {
    format!("\"{exe}\" \"%1\"")
}

/// Everything `--register-handlers` writes for `exe`.
#[cfg(any(windows, test))]
fn entries(exe: &str) -> Vec<Entry> {
    let icon = format!("\"{exe}\",0");
    let mut entries = vec![
        entry(SCHEME, None, "URL:FAForever link"),
        entry(SCHEME, Some("URL Protocol"), ""),
        entry(format!("{SCHEME}\\DefaultIcon"), None, icon.clone()),
        entry(
            format!("{SCHEME}\\shell\\open\\command"),
            None,
            open_command(exe),
        ),
    ];
    for (extension, description) in REPLAY_TYPES {
        let id = prog_id(extension);
        entries.push(entry(id.clone(), None, description));
        entries.push(entry(format!("{id}\\DefaultIcon"), None, icon.clone()));
        entries.push(entry(
            format!("{id}\\shell\\open\\command"),
            None,
            open_command(exe),
        ));
        entries.push(entry(format!(".{extension}"), None, id.clone()));
    }
    entries
}

/// Whether a registered command starts `exe`. Compared without regard to case,
/// as Windows compares paths.
#[cfg(any(windows, test))]
fn points_at(command: &str, exe: &str) -> bool {
    command
        .to_lowercase()
        .starts_with(&format!("\"{}\"", exe.to_lowercase()))
}

/// Act on `--register-handlers` or `--unregister-handlers`, and return the
/// exit code; `None` when neither was asked for.
pub fn run_if_asked(arguments: &[String]) -> Option<i32> {
    let register = arguments
        .iter()
        .skip(1)
        .any(|argument| argument == REGISTER);
    let unregister = arguments
        .iter()
        .skip(1)
        .any(|argument| argument == UNREGISTER);
    if !register && !unregister {
        return None;
    }
    let result = std::env::current_exe()
        .map_err(|error| error.to_string())
        .and_then(|exe| {
            let exe = exe.to_string_lossy().into_owned();
            if register {
                imp::register(&exe)
            } else {
                imp::unregister(&exe)
            }
        });
    match result {
        Ok(()) => {
            eprintln!(
                "{} faf:// links and replay files {} this program.",
                if register {
                    "Registered"
                } else {
                    "Unregistered"
                },
                if register { "for" } else { "from" }
            );
            Some(0)
        }
        Err(reason) => {
            eprintln!("Could not change the registration: {reason}");
            Some(1)
        }
    }
}

#[cfg(windows)]
mod imp {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW,
        RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
        RRF_RT_REG_SZ,
    };
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};

    use super::{entries, points_at, prog_id, Entry, REPLAY_TYPES, SCHEME};

    const CLASSES: &str = "Software\\Classes";

    fn check(code: WIN32_ERROR, what: &str) -> Result<(), String> {
        if code == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!(
                "{what}: {}",
                windows::core::Error::from(code.to_hresult())
            ))
        }
    }

    fn write(entry: &Entry) -> Result<(), String> {
        let path = HSTRING::from(format!("{CLASSES}\\{}", entry.key));
        let mut key = HKEY::default();
        // Safety: plain registry calls on a key opened and closed here.
        unsafe {
            check(
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    &path,
                    None,
                    PCWSTR::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_SET_VALUE,
                    None,
                    &mut key,
                    None,
                ),
                &entry.key,
            )?;
            let name = entry.name.map(HSTRING::from);
            let data: Vec<u8> = entry
                .data
                .encode_utf16()
                .chain(std::iter::once(0))
                .flat_map(u16::to_le_bytes)
                .collect();
            let written = RegSetValueExW(
                key,
                name.as_ref()
                    .map_or(PCWSTR::null(), |name| PCWSTR(name.as_ptr())),
                None,
                REG_SZ,
                Some(&data),
            );
            let _ = RegCloseKey(key);
            check(written, &entry.key)
        }
    }

    /// The key's default value, if it has one.
    fn read_default(key: &str) -> Option<String> {
        let path = HSTRING::from(format!("{CLASSES}\\{key}"));
        let mut buffer = [0u16; 1024];
        let mut size = std::mem::size_of_val(&buffer) as u32;
        // Safety: the buffer and its size describe the same memory.
        let code = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &path,
                PCWSTR::null(),
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        (code == ERROR_SUCCESS).then(|| {
            let length = buffer.iter().position(|&unit| unit == 0).unwrap_or(0);
            String::from_utf16_lossy(&buffer[..length])
        })
    }

    fn delete_tree(key: &str) -> Result<(), String> {
        let path = HSTRING::from(format!("{CLASSES}\\{key}"));
        // Safety: deletes one key of ours under the user's classes.
        let code = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &path) };
        if code == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        check(code, key)?;
        // Safety: as above; the now empty key itself.
        let _ =
            unsafe { windows::Win32::System::Registry::RegDeleteKeyW(HKEY_CURRENT_USER, &path) };
        Ok(())
    }

    fn notify_shell() {
        // Safety: tells Explorer that file associations changed.
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    }

    pub fn register(exe: &str) -> Result<(), String> {
        for entry in entries(exe) {
            write(&entry)?;
        }
        notify_shell();
        Ok(())
    }

    pub fn unregister(exe: &str) -> Result<(), String> {
        let ours = |key: &str| {
            read_default(&format!("{key}\\shell\\open\\command"))
                .is_some_and(|command| points_at(&command, exe))
        };
        if ours(SCHEME) {
            delete_tree(SCHEME)?;
        }
        for (extension, _) in REPLAY_TYPES {
            let id = prog_id(extension);
            if ours(&id) {
                delete_tree(&id)?;
                let key = format!(".{extension}");
                if read_default(&key).as_deref() == Some(id.as_str()) {
                    let path = HSTRING::from(format!("{CLASSES}\\{key}"));
                    // Safety: removes the default value we set.
                    let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &path, PCWSTR::null()) };
                }
            }
        }
        notify_shell();
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn register(_exe: &str) -> Result<(), String> {
        Err("registering is only available on Windows so far".into())
    }

    pub fn unregister(_exe: &str) -> Result<(), String> {
        Err("registering is only available on Windows so far".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\Games\FAF\faf-gpui.exe";

    #[test]
    fn registers_the_scheme_and_both_replay_types_for_this_program() {
        let all = entries(EXE);
        let command = open_command(EXE);
        assert!(all.contains(&entry("faf", Some("URL Protocol"), "")));
        assert!(all.contains(&entry("faf\\shell\\open\\command", None, command.clone())));
        for extension in ["fafreplay", "scfareplay"] {
            let id = prog_id(extension);
            assert!(all.contains(&entry(format!(".{extension}"), None, id.clone())));
            assert!(all.contains(&entry(
                format!("{id}\\shell\\open\\command"),
                None,
                command.clone()
            )));
        }
    }

    #[test]
    fn only_a_command_for_this_program_counts_as_ours() {
        assert!(points_at(&open_command(EXE), EXE));
        assert!(points_at(&open_command(&EXE.to_uppercase()), EXE));
        assert!(!points_at(
            r#""C:\Program Files\FAForever Client\faf.exe" "%1""#,
            EXE
        ));
    }

    #[test]
    fn nothing_happens_without_the_flags() {
        assert_eq!(
            run_if_asked(&["faf-gpui".into(), "faf://game/1".into()]),
            None
        );
    }
}
