//! Which programs hold a file open, and closing them once the user has agreed. Windows refuses to
//! delete a file that another program has open; Linux deletes it anyway.

#[cfg(windows)]
pub use here::*;

#[cfg(windows)]
mod here {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows::core::{BOOL, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, WPARAM};
    use windows::Win32::System::RestartManager::{
        RmCritical, RmEndSession, RmExplorer, RmGetList, RmRegisterResources, RmService, RmStartSession,
        CCH_RM_SESSION_KEY, RM_PROCESS_INFO,
    };
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
    };

    pub struct Holder {
        pub name: String,
        /// Not a part of Windows and not this program itself.
        pub closable: bool,
        pid: u32,
        started: FILETIME,
    }

    /// The file could not be deleted because a program has it open.
    pub fn in_use(e: &std::io::Error) -> bool {
        matches!(e.raw_os_error(), Some(32 | 33))
    }

    /// Asks Windows itself (the Restart Manager, which installers use) who has the file open.
    pub fn of(file: &Path) -> Vec<Holder> {
        let name: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
        let mut list = Vec::new();
        unsafe {
            let mut session = 0u32;
            let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
            if RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())).is_err() {
                return Vec::new();
            }
            if RmRegisterResources(session, Some(&[PCWSTR(name.as_ptr())]), None, None).is_ok() {
                let (mut needed, mut reasons) = (0u32, 0u32);
                // The number can grow between two questions.
                for _ in 0..4 {
                    let mut n = list.len() as u32;
                    let to = (n > 0).then_some(list.as_mut_ptr());
                    if RmGetList(session, &mut needed, &mut n, to, &mut reasons).is_ok() {
                        list.truncate(n as usize);
                        break;
                    }
                    list = vec![RM_PROCESS_INFO::default(); needed as usize + 2];
                }
            }
            let _ = RmEndSession(session);
        }
        let own = std::process::id();
        list.iter()
            .filter(|p| p.Process.dwProcessId != 0)
            .map(|p| {
                let end = p.strAppName.iter().position(|c| *c == 0).unwrap_or(p.strAppName.len());
                Holder {
                    name: String::from_utf16_lossy(&p.strAppName[..end]),
                    closable: p.Process.dwProcessId != own && ![RmExplorer, RmService, RmCritical].contains(&p.ApplicationType),
                    pid: p.Process.dwProcessId,
                    started: p.Process.ProcessStartTime,
                }
            })
            .collect()
    }

    /// Opens the program, but only if the number still belongs to the one that was listed.
    unsafe fn open(h: &Holder) -> Option<HANDLE> {
        let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
        let process = OpenProcess(rights, false, h.pid).ok()?;
        let (mut born, mut a, mut b, mut c) = Default::default();
        let same = GetProcessTimes(process, &mut born, &mut a, &mut b, &mut c).is_ok() && born == h.started;
        if h.closable && same {
            return Some(process);
        }
        let _ = CloseHandle(process);
        None
    }

    /// Closes the windows of these programs the way a click on the X does. False if they have none.
    pub fn ask_to_close(holders: &[Holder]) -> bool {
        struct Search<'a> {
            holders: &'a [Holder],
            asked: bool,
        }
        unsafe extern "system" fn each(w: HWND, data: LPARAM) -> BOOL {
            let s = &mut *(data.0 as *mut Search);
            let mut pid = 0;
            GetWindowThreadProcessId(w, Some(&mut pid));
            if IsWindowVisible(w).as_bool() && s.holders.iter().any(|h| h.closable && h.pid == pid) {
                s.asked |= PostMessageW(Some(w), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok();
            }
            true.into()
        }
        let mut s = Search { holders, asked: false };
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut s as *mut Search as isize));
        }
        s.asked
    }

    /// Ends them for good.
    pub fn end(holders: &[Holder]) {
        for h in holders {
            unsafe {
                if let Some(process) = open(h) {
                    log::info!("ending {} ({}), it holds a video that is to be deleted", h.name, h.pid);
                    if TerminateProcess(process, 1).is_ok() {
                        let _ = WaitForSingleObject(process, 3000);
                    }
                    let _ = CloseHandle(process);
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        #[test]
        fn a_program_that_holds_a_file_is_found_and_ended() {
            let file = std::env::temp_dir().join(format!("anl-held-{}.mp4", std::process::id()));
            std::fs::write(&file, b"video").unwrap();
            let script = format!("$f = [IO.File]::Open('{}', 'Open', 'Read', 'Read'); Start-Sleep 60", file.display());
            let mut child = Command::new("powershell")
                .args(["-NoProfile", "-Command", &script])
                .stdin(Stdio::null())
                .spawn()
                .unwrap();
            let until = Instant::now() + Duration::from_secs(30);
            let holders = loop {
                let h = of(&file);
                if !h.is_empty() {
                    break h;
                }
                assert!(Instant::now() < until, "the file should be held");
                std::thread::sleep(Duration::from_millis(50));
            };
            assert!(in_use(&std::fs::remove_file(&file).unwrap_err()));
            assert_eq!(holders.len(), 1);
            assert!(holders[0].closable && holders[0].pid == child.id() && !holders[0].name.is_empty());
            end(&holders);
            std::fs::remove_file(&file).unwrap();
            assert!(!child.wait().unwrap().success());
        }

        #[test]
        fn this_program_is_never_closed() {
            let file = std::env::temp_dir().join(format!("anl-own-{}.mp4", std::process::id()));
            let open = std::fs::File::create(&file).unwrap();
            let holders = of(&file);
            assert!(holders.len() == 1 && !holders[0].closable);
            end(&holders);
            drop(open);
            std::fs::remove_file(&file).unwrap();
        }
    }
}

#[cfg(not(windows))]
mod here {
    pub struct Holder {
        pub name: String,
        pub closable: bool,
    }
    pub fn in_use(_: &std::io::Error) -> bool {
        false
    }
    pub fn of(_: &std::path::Path) -> Vec<Holder> {
        Vec::new()
    }
    pub fn ask_to_close(_: &[Holder]) -> bool {
        false
    }
    pub fn end(_: &[Holder]) {}
}

#[cfg(not(windows))]
pub use here::*;
