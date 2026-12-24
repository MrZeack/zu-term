//! Reads the process tree without spawning `ps` (~0.4 ms per scan instead of
//! ~40 ms): libproc on macOS, `/proc` on Linux.

/// Identity, parent and start time (µs since boot or epoch: only compared).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcBasic {
    pub ppid: u32,
    pub start: u64,
}

#[cfg(target_os = "macos")]
mod platform {
    use super::ProcBasic;

    const MAX_CHILDREN: usize = 4096;

    pub fn children(pid: u32) -> Vec<u32> {
        let mut buffer = vec![0i32; MAX_CHILDREN];
        let size = (buffer.len() * std::mem::size_of::<i32>()) as i32;
        // SAFETY: the buffer holds `size` bytes; libproc writes at most that.
        let count =
            unsafe { libc::proc_listchildpids(pid as i32, buffer.as_mut_ptr().cast(), size) };
        let Ok(count) = usize::try_from(count) else { return Vec::new() };
        // Recent macOS returns a pid count; older ones a byte count.
        let count = if count > buffer.len() { count / 4 } else { count };
        buffer.truncate(count.min(MAX_CHILDREN));
        buffer.into_iter().filter(|&pid| pid > 0).map(|pid| pid as u32).collect()
    }

    pub fn basic(pid: u32) -> Option<ProcBasic> {
        // SAFETY: zeroed POD struct of the size passed to libproc.
        unsafe {
            let mut info: libc::proc_bsdinfo = std::mem::zeroed();
            let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
            let read = libc::proc_pidinfo(
                pid as i32,
                libc::PROC_PIDTBSDINFO,
                0,
                (&raw mut info).cast(),
                size,
            );
            (read == size).then_some(ProcBasic {
                ppid: info.pbi_ppid,
                start: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec,
            })
        }
    }

    pub fn argv(pid: u32) -> Option<Vec<String>> {
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as i32];
        let mut size: usize = 0;
        // SAFETY: first call asks for the size, second fills a buffer of it.
        unsafe {
            if libc::sysctl(
                mib.as_mut_ptr(),
                3,
                std::ptr::null_mut(),
                &mut size,
                std::ptr::null_mut(),
                0,
            ) != 0
            {
                return None;
            }
            let mut buffer = vec![0u8; size];
            if libc::sysctl(
                mib.as_mut_ptr(),
                3,
                buffer.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            ) != 0
            {
                return None;
            }
            buffer.truncate(size);
            parse_procargs(&buffer)
        }
    }

    /// `argc`, exec path, NUL padding, then argv (environment follows).
    pub(super) fn parse_procargs(buffer: &[u8]) -> Option<Vec<String>> {
        let argc = i32::from_ne_bytes(buffer.get(..4)?.try_into().ok()?);
        let argc = usize::try_from(argc).ok()?;
        let rest = &buffer[4..];
        let rest = &rest[rest.iter().position(|&b| b == 0)?..];
        let rest = &rest[rest.iter().position(|&b| b != 0)?..];
        Some(
            rest.split(|&b| b == 0)
                .take(argc)
                .map(|arg| String::from_utf8_lossy(arg).into_owned())
                .collect(),
        )
    }

    pub fn cwd(pid: u32) -> Option<String> {
        // SAFETY: zeroed POD struct of the size passed to libproc.
        unsafe {
            let mut info: libc::proc_vnodepathinfo = std::mem::zeroed();
            let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as i32;
            let read = libc::proc_pidinfo(
                pid as i32,
                libc::PROC_PIDVNODEPATHINFO,
                0,
                (&raw mut info).cast(),
                size,
            );
            if read != size {
                return None;
            }
            let raw: &[u8; 1024] = &*(&raw const info.pvi_cdir.vip_path).cast();
            let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
            (end > 0).then(|| String::from_utf8_lossy(&raw[..end]).into_owned())
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::fs;

    use super::ProcBasic;

    pub fn children(pid: u32) -> Vec<u32> {
        let Ok(tasks) = fs::read_dir(format!("/proc/{pid}/task")) else { return Vec::new() };
        let mut out = Vec::new();
        for task in tasks.flatten() {
            if let Ok(list) = fs::read_to_string(task.path().join("children")) {
                out.extend(list.split_whitespace().filter_map(|pid| pid.parse::<u32>().ok()));
            }
        }
        out
    }

    /// Fields after the `(comm)` name, which may contain spaces or parens.
    pub(super) fn parse_stat(stat: &str) -> Option<ProcBasic> {
        let fields: Vec<&str> = stat.get(stat.rfind(')')? + 2..)?.split_whitespace().collect();
        Some(ProcBasic { ppid: fields.get(1)?.parse().ok()?, start: fields.get(19)?.parse().ok()? })
    }

    pub fn basic(pid: u32) -> Option<ProcBasic> {
        parse_stat(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
    }

    pub fn argv(pid: u32) -> Option<Vec<String>> {
        let raw = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        let args: Vec<String> = raw
            .split(|&b| b == 0)
            .filter(|arg| !arg.is_empty())
            .map(|arg| String::from_utf8_lossy(arg).into_owned())
            .collect();
        (!args.is_empty()).then_some(args)
    }

    pub fn cwd(pid: u32) -> Option<String> {
        fs::read_link(format!("/proc/{pid}/cwd"))
            .ok()
            .map(|path| path.to_string_lossy().into_owned())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod platform {
    use super::ProcBasic;
    pub fn children(_pid: u32) -> Vec<u32> {
        Vec::new()
    }
    pub fn basic(_pid: u32) -> Option<ProcBasic> {
        None
    }
    pub fn argv(_pid: u32) -> Option<Vec<String>> {
        None
    }
    pub fn cwd(_pid: u32) -> Option<String> {
        None
    }
}

pub use platform::{argv, basic, children, cwd};

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    #[test]
    fn finds_a_child_with_its_parent_start_argv_and_cwd() {
        let dir = std::env::temp_dir().canonicalize().expect("tmp");
        let mut child =
            Command::new("/bin/sleep").arg("7.25").current_dir(&dir).spawn().expect("spawn");
        let pid = child.id();
        let me = std::process::id();

        assert!(children(me).contains(&pid), "child not listed");
        let info = basic(pid).expect("basic");
        assert_eq!(info.ppid, me);
        assert!(info.start > 0);
        assert_eq!(argv(pid).expect("argv"), vec!["/bin/sleep".to_string(), "7.25".to_string()]);
        let cwd = cwd(pid).expect("cwd");
        assert_eq!(std::path::Path::new(&cwd).canonicalize().expect("cwd"), dir);

        child.kill().ok();
        child.wait().ok();
        assert!(basic(pid).is_none() || !children(me).contains(&pid));
    }

    #[test]
    fn unknown_processes_return_nothing() {
        assert!(children(u32::MAX - 1).is_empty());
        assert!(basic(u32::MAX - 1).is_none());
        assert!(argv(u32::MAX - 1).is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn parses_stat_even_with_spaces_and_parens_in_the_name() {
        let stat = "42 (my (odd) proc) S 7 42 42 0 -1 4194560 1 0 0 0 0 0 0 0 20 0 1 0 9988 0 0";
        assert_eq!(platform::parse_stat(stat), Some(ProcBasic { ppid: 7, start: 9988 }));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn parses_procargs_skipping_the_exec_path_and_padding() {
        let mut raw = 2i32.to_ne_bytes().to_vec();
        raw.extend_from_slice(b"/bin/ls\0\0\0ls\0-la\0HOME=/x\0");
        assert_eq!(platform::parse_procargs(&raw), Some(vec!["ls".into(), "-la".into()]));
    }
}
