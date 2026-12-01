//! Creates the ACP process inside its job and AppContainer before it executes.
use super::windows_container::Container;
use std::{
    ffi::OsStr,
    fs::File,
    mem::{size_of, size_of_val},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr,
    sync::Arc,
};
use windows_sys::Win32::{
    Foundation::{
        SetHandleInformation, GENERIC_WRITE, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
    },
    Security::{GetTokenInformation, TokenIsAppContainer, SECURITY_ATTRIBUTES, TOKEN_QUERY},
    Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    },
    System::{
        JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        Pipes::CreatePipe,
        Threading::{
            CreateProcessW, DeleteProcThreadAttributeList, InitializeProcThreadAttributeList,
            OpenProcessToken, ResumeThread, UpdateProcThreadAttribute, CREATE_NO_WINDOW,
            CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT,
            LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
            PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
            STARTF_USESTDHANDLES, STARTUPINFOEXW,
        },
    },
};

fn failure(action: &str) -> String {
    let code = std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or_default();
    format!("Cockpit could not {action} for the ACP agent (Windows error {code}).")
}

fn wide(value: &OsStr) -> Result<Vec<u16>, String> {
    let mut encoded: Vec<_> = value.encode_wide().collect();
    if encoded.contains(&0) {
        return Err("The ACP launch configuration contains an embedded null character.".into());
    }
    encoded.push(0);
    Ok(encoded)
}

// Every argument is quoted. Backslashes before quotes and the closing quote
// follow the Windows C runtime command-line rules.
fn append_argument(command: &mut Vec<u16>, argument: &[u16]) {
    command.push(b'"' as u16);
    let mut backslashes = 0;
    for &character in argument {
        if character == b'\\' as u16 {
            backslashes += 1;
            continue;
        }
        let count = if character == b'"' as u16 {
            backslashes * 2 + 1
        } else {
            backslashes
        };
        command.extend(std::iter::repeat_n(b'\\' as u16, count));
        command.push(character);
        backslashes = 0;
    }
    command.extend(std::iter::repeat_n(b'\\' as u16, backslashes * 2));
    command.push(b'"' as u16);
}

fn command_line(executable: &OsStr, arguments: &[&OsStr]) -> Result<Vec<u16>, String> {
    let mut command = Vec::new();
    for argument in std::iter::once(executable).chain(arguments.iter().copied()) {
        if !command.is_empty() {
            command.push(b' ' as u16);
        }
        let argument = wide(argument)?;
        append_argument(&mut command, &argument[..argument.len() - 1]);
        if command.len() >= 32_767 {
            return Err("The ACP launch command exceeds the Windows command-line limit.".into());
        }
    }
    command.push(0);
    Ok(command)
}

fn environment(native: bool) -> Result<Vec<u16>, String> {
    let mut block = Vec::new();
    // Windows uses the profile directories when constructing an AppContainer
    // environment. Supply only those directories and the Windows system root.
    for name in [
        "ANTHROPIC_API_KEY",
        "APPDATA",
        "CODEX_API_KEY",
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        "HOME",
        "LOCALAPPDATA",
        "OPENAI_API_KEY",
        "PATH",
        "SystemRoot",
        "TEMP",
        "TMP",
        "USERPROFILE",
        "WINDIR",
    ] {
        if !native
            && matches!(
                name,
                "HOME" | "PATH" | "ANTHROPIC_API_KEY" | "OPENAI_API_KEY" | "CODEX_API_KEY"
                    | "GEMINI_API_KEY" | "GOOGLE_API_KEY"
            )
        {
            continue;
        }
        if let Some(value) = std::env::var_os(name) {
            let mut entry = std::ffi::OsString::from(name);
            entry.push("=");
            entry.push(value);
            block.extend(wide(&entry)?);
        }
    }
    block.push(0);
    if block.len() == 1 {
        block.push(0);
    }
    Ok(block)
}

fn inheritable() -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: 1,
    }
}

fn pipe() -> Result<(OwnedHandle, OwnedHandle), String> {
    let mut read = ptr::null_mut();
    let mut write = ptr::null_mut();
    // Successful CreatePipe transfers two distinct, owned handles to us.
    if unsafe { CreatePipe(&mut read, &mut write, &inheritable(), 0) } == 0 {
        return Err(failure("create standard streams"));
    }
    Ok(unsafe {
        (
            OwnedHandle::from_raw_handle(read),
            OwnedHandle::from_raw_handle(write),
        )
    })
}

fn parent_only(handle: &OwnedHandle) -> Result<(), String> {
    if unsafe { SetHandleInformation(handle.as_raw_handle(), HANDLE_FLAG_INHERIT, 0) } == 0 {
        return Err(failure("restrict standard-stream inheritance"));
    }
    Ok(())
}

struct Attributes(Vec<usize>);

impl Attributes {
    fn new(count: u32) -> Result<Self, String> {
        let mut bytes = 0;
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), count, 0, &mut bytes) };
        if bytes == 0 {
            return Err(failure("size process attributes"));
        }
        let mut storage = vec![0; bytes.div_ceil(size_of::<usize>())];
        if unsafe {
            InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), count, 0, &mut bytes)
        } == 0
        {
            return Err(failure("initialize process attributes"));
        }
        Ok(Self(storage))
    }

    fn pointer(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }

    fn handles(&mut self, attribute: u32, handles: &[HANDLE]) -> Result<(), String> {
        self.set(attribute, handles.as_ptr().cast(), size_of_val(handles))
    }

    fn set(
        &mut self,
        attribute: u32,
        value: *const std::ffi::c_void,
        size: usize,
    ) -> Result<(), String> {
        if unsafe {
            UpdateProcThreadAttribute(
                self.pointer(),
                0,
                attribute as usize,
                value,
                size,
                ptr::null_mut(),
                ptr::null(),
            )
        } == 0
        {
            return Err(failure("set process attributes"));
        }
        Ok(())
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.pointer()) };
    }
}

pub(super) fn spawn(
    executable: &Path,
    arguments: &[&OsStr],
    cwd: &Path,
    container: &Container,
) -> Result<super::AgentChild, String> {
    spawn_inner(executable, arguments, cwd, Some(container))
}

pub(super) fn spawn_native(
    executable: &Path,
    arguments: &[&OsStr],
    cwd: &Path,
) -> Result<super::AgentChild, String> {
    spawn_inner(executable, arguments, cwd, None)
}

fn spawn_inner(
    executable: &Path,
    arguments: &[&OsStr],
    cwd: &Path,
    container: Option<&Container>,
) -> Result<super::AgentChild, String> {
    if !executable.is_absolute() || !cwd.is_absolute() {
        return Err("The ACP executable and working directory must be absolute paths.".into());
    }
    let application = wide(executable.as_os_str())?;
    let directory = wide(cwd.as_os_str())?;
    let mut command = command_line(executable.as_os_str(), arguments)?;
    let environment = environment(container.is_none())?;

    let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if job.is_null() {
        return Err(failure("create the process job"));
    }
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    limits.BasicLimitInformation.ActiveProcessLimit = if container.is_some() { 1 } else { 16 };
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
        )
    } == 0
    {
        return Err(failure("limit the process job"));
    }

    let (child_stdin, parent_stdin) = pipe()?;
    parent_only(&parent_stdin)?;
    let (parent_stdout, child_stdout) = pipe()?;
    parent_only(&parent_stdout)?;
    let null_name = wide(OsStr::new("NUL"))?;
    let stderr = unsafe {
        CreateFileW(
            null_name.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            &inheritable(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            ptr::null_mut(),
        )
    };
    if stderr == INVALID_HANDLE_VALUE {
        return Err(failure("open the agent error sink"));
    }
    let stderr = unsafe { OwnedHandle::from_raw_handle(stderr) };
    let inherited = [
        child_stdin.as_raw_handle(),
        child_stdout.as_raw_handle(),
        stderr.as_raw_handle(),
    ];
    let jobs = [job.as_raw_handle()];
    let capabilities = container.map(Container::capabilities);
    let mut attributes = Attributes::new(if container.is_some() { 3 } else { 2 })?;
    attributes.handles(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &inherited)?;
    attributes.handles(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
    if let Some(capabilities) = &capabilities {
        attributes.set(
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
            ptr::from_ref(capabilities).cast(),
            size_of_val(capabilities),
        )?;
    }

    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = inherited[0];
    startup.StartupInfo.hStdOutput = inherited[1];
    startup.StartupInfo.hStdError = inherited[2];
    startup.lpAttributeList = attributes.pointer();
    let mut process = PROCESS_INFORMATION::default();
    if unsafe {
        CreateProcessW(
            application.as_ptr(),
            command.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT
                | CREATE_UNICODE_ENVIRONMENT
                | CREATE_NO_WINDOW
                | CREATE_SUSPENDED,
            environment.as_ptr().cast(),
            directory.as_ptr(),
            &startup.StartupInfo,
            &mut process,
        )
    } == 0
    {
        return Err(failure("start the agent inside its process job"));
    }
    // The job owns the process lifetime from creation. Close child-side stream
    // handles in the parent so EOF is observable once the agent exits.
    let process_handle = unsafe { OwnedHandle::from_raw_handle(process.hProcess) };
    let thread_handle = unsafe { OwnedHandle::from_raw_handle(process.hThread) };
    if container.is_some() {
        verify_appcontainer(&process_handle)?;
    }
    if unsafe { ResumeThread(thread_handle.as_raw_handle()) } == u32::MAX {
        return Err(failure("start the owned agent process thread"));
    }
    drop(thread_handle);
    drop(child_stdin);
    drop(child_stdout);
    drop(stderr);
    Ok(super::AgentChild {
        stdin: Some(tokio::fs::File::from_std(File::from(parent_stdin))),
        stdout: Some(tokio::fs::File::from_std(File::from(parent_stdout))),
        process: Arc::new(process_handle),
        job,
    })
}

fn verify_appcontainer(process: &OwnedHandle) -> Result<(), String> {
    let mut token = ptr::null_mut();
    if unsafe { OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(failure("inspect the agent process token"));
    }
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut contained = 0u32;
    let mut result_len = 0u32;
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenIsAppContainer,
            (&mut contained as *mut u32).cast(),
            size_of_val(&contained) as u32,
            &mut result_len,
        )
    } == 0
    {
        return Err(failure("verify the agent AppContainer token"));
    }
    if contained != 1 {
        return Err("The ACP agent did not receive an AppContainer token.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_preserves_spaces_quotes_empty_arguments_and_trailing_slashes() {
        let command = command_line(
            OsStr::new("C:\\Program Files\\agent.exe"),
            &[
                OsStr::new(""),
                OsStr::new("a b"),
                OsStr::new("a\"b"),
                OsStr::new("C:\\tail\\"),
            ],
        )
        .unwrap();
        let command = String::from_utf16(&command[..command.len() - 1]).unwrap();
        assert_eq!(
            command,
            "\"C:\\Program Files\\agent.exe\" \"\" \"a b\" \"a\\\"b\" \"C:\\tail\\\\\""
        );
    }

    #[test]
    fn command_line_rejects_nulls_and_the_windows_size_limit() {
        assert!(command_line(OsStr::new("C:\\agent.exe"), &[OsStr::new("bad\0argument")]).is_err());
        assert!(command_line(
            OsStr::new("C:\\agent.exe"),
            &[OsStr::new(&"x".repeat(32_767))]
        )
        .is_err());
    }
}
