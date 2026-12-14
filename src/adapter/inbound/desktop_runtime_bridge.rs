//! Owner-only reconnectable IPC for the user-scoped Desktop runtime.

use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::{Instant, timeout};

use super::desktop_confirmation_bridge::protocol::{
    FrameReader, IO_DEADLINE, MAX_FRAME_BYTES, write_frame,
};
use crate::private_ipc::{
    ClientConnection, PrivateIpcListener, connect_owner_checked, require_inherited_pipes,
    verify_client_owner,
};

const CAPACITY: usize = 16;
const PROTOCOL_VERSION: u64 = 1;
// Managed Tunnel startup and readiness together can take up to five minutes.
const REQUEST_DEADLINE: Duration = Duration::from_secs(310);
const SHUTDOWN_DRAIN_DEADLINE: Duration = Duration::from_secs(2);
type Request = (Value, oneshot::Sender<Value>);
pub(super) const USAGE: &str = "Usage: akra web-runtime <status|shutdown|start-web|stop-web|account|manual|tunnel-status|start-tunnel|stop-tunnel>\n  akra web-runtime start <desktop executable> <desktop data directory>";

fn endpoint() -> Result<String> {
    #[cfg(unix)]
    {
        let gateway = std::path::PathBuf::from(crate::gateway_endpoint::runtime_endpoint()?);
        Ok(gateway
            .with_file_name("web-runtime.sock")
            .display()
            .to_string())
    }
    #[cfg(windows)]
    {
        Ok(format!(
            "{}-web-runtime",
            crate::gateway_endpoint::runtime_endpoint()?
        ))
    }
}

pub(super) async fn serve() -> Result<()> {
    require_inherited_pipes()?;
    let mut parent = FrameReader::new(tokio::io::stdin());
    let mut output = tokio::io::stdout();
    let mut listener = bind()?;
    write_frame(
        &mut output,
        &json!({ "status": "ready", "protocolVersion": PROTOCOL_VERSION }),
    )
    .await?;

    let (requests, mut receiver) = mpsc::channel::<Request>(CAPACITY);
    let mut clients = JoinSet::new();
    let mut sequence = 0_u64;
    let mut pending = HashMap::<u64, oneshot::Sender<Value>>::new();
    loop {
        tokio::select! {
            input = parent.read() => {
                let Some(input) = input? else {
                    // Break pending requests without a reply, but let a completed shutdown reply
                    // reach its client before dropping the tasks and their IPC handles.
                    drop(pending);
                    drop(receiver);
                    drain_clients(&mut clients).await;
                    return Ok(());
                };
                let id = input["id"].as_u64().context("runtime response lacks its request id")?;
                let response = input.get("response").context("runtime response missing")?;
                if let Some(reply) = pending.remove(&id) {
                    let _ = reply.send(response.clone());
                }
            }
            result = listener.ipc.accept(), if clients.len() < CAPACITY => {
                let client = result?;
                let requests = requests.clone();
                clients.spawn(async move {
                    let _ = timeout(REQUEST_DEADLINE, serve_client(client, requests)).await;
                });
            }
            _ = clients.join_next(), if !clients.is_empty() => {}
            Some((request, reply)) = receiver.recv() => {
                if reply.is_closed() {
                    continue;
                }
                pending.retain(|_, reply| !reply.is_closed());
                sequence = sequence.checked_add(1).context("runtime request IDs exhausted")?;
                let frame = json!({ "id": sequence, "request": request });
                if serde_json::to_vec(&frame)?.len() >= MAX_FRAME_BYTES {
                    let _ = reply.send(json!({ "status": "failed" }));
                    continue;
                }
                timeout(IO_DEADLINE, write_frame(&mut output, &frame)).await??;
                pending.insert(sequence, reply);
            }
        }
    }
}

async fn drain_clients(clients: &mut JoinSet<()>) {
    let _ = timeout(SHUTDOWN_DRAIN_DEADLINE, async {
        while clients.join_next().await.is_some() {}
    })
    .await;
}

struct Listener {
    ipc: PrivateIpcListener,
    // Keep the lock until after the Unix socket is removed by the listener.
    #[cfg(unix)]
    _lock: std::fs::File,
}

fn bind() -> Result<Listener> {
    let endpoint = endpoint()?;
    #[cfg(unix)]
    let lock = {
        use std::fs::{OpenOptions, TryLockError};
        let path = std::path::Path::new(&endpoint);
        let parent = path.parent().context("runtime socket has no parent")?;
        crate::private_directory::ensure_private_directory(parent)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.with_extension("lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                anyhow::bail!("another Desktop runtime owns this profile")
            }
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        lock
    };
    let ipc = PrivateIpcListener::bind(&endpoint)?;
    Ok(Listener {
        ipc,
        #[cfg(unix)]
        _lock: lock,
    })
}

async fn serve_client(client: ClientConnection, requests: mpsc::Sender<Request>) -> Result<()> {
    verify_client_owner(&client)?;
    let (reader, mut writer) = tokio::io::split(client);
    let Some(request) = timeout(IO_DEADLINE, FrameReader::new(reader).read()).await?? else {
        return Ok(());
    };
    let (result, response) = oneshot::channel();
    requests
        .send((request, result))
        .await
        .context("runtime supervisor closed")?;
    write_frame(&mut writer, &response.await?).await
}

pub(super) async fn request(value: &Value) -> Result<Value> {
    timeout(REQUEST_DEADLINE, async {
        let socket = connect_owner_checked(&endpoint()?, Instant::now() + IO_DEADLINE).await?;
        let (input, mut output) = tokio::io::split(socket);
        write_frame(&mut output, value).await?;
        FrameReader::new(input)
            .read()
            .await?
            .context("runtime supervisor closed")
    })
    .await?
}

pub(super) async fn forward_stdio() -> Result<()> {
    require_inherited_pipes()?;
    let value = timeout(IO_DEADLINE, FrameReader::new(tokio::io::stdin()).read())
        .await??
        .context("runtime request missing")?;
    write_frame(&mut tokio::io::stdout(), &request(&value).await?).await
}

pub(super) async fn command(args: &[OsString]) -> Result<Value> {
    if let [start, executable, desktop_data] = args
        && start == OsStr::new("start")
    {
        return start_supervisor(Path::new(executable), Path::new(desktop_data)).await;
    }
    let [operation] = args else {
        anyhow::bail!("{USAGE}");
    };
    let value = match operation.to_str() {
        Some("status") => json!({ "operation": "status" }),
        Some("shutdown") => json!({ "operation": "shutdown" }),
        Some("start-web") => json!({ "operation": "startWeb" }),
        Some("stop-web") => json!({ "operation": "stopWeb" }),
        Some("account") => json!({ "operation": "webAccount" }),
        Some("manual") => json!({ "operation": "webManual" }),
        Some("tunnel-status") => json!({ "operation": "tunnelStatus" }),
        Some("start-tunnel") => {
            json!({ "operation": "tunnelControl", "request": {"operation": "start"} })
        }
        Some("stop-tunnel") => {
            json!({ "operation": "tunnelControl", "request": {"operation": "stop"} })
        }
        _ => anyhow::bail!("{USAGE}"),
    };
    request(&value).await
}

async fn start_supervisor(executable: &Path, desktop_data: &Path) -> Result<Value> {
    anyhow::ensure!(
        executable.is_absolute() && executable.is_file(),
        "expected an absolute Desktop executable path"
    );
    anyhow::ensure!(
        desktop_data.is_absolute(),
        "expected an absolute Desktop data directory"
    );
    let probe = json!({ "operation": "status" });
    if let Ok(Ok(status)) = timeout(Duration::from_secs(1), request(&probe)).await {
        return Ok(status);
    }
    launch_detached(executable, desktop_data)
        .context("could not launch the Desktop runtime supervisor")?;
    let deadline = Instant::now() + IO_DEADLINE;
    loop {
        if let Ok(Ok(status)) = timeout(Duration::from_secs(1), request(&probe)).await {
            return Ok(status);
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "Desktop runtime supervisor is unavailable"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn data_argument(desktop_data: &Path) -> OsString {
    let mut argument = OsString::from("--akra-runtime-desktop-data=");
    argument.push(desktop_data.as_os_str());
    argument
}

#[cfg(unix)]
fn launch_detached(executable: &Path, desktop_data: &Path) -> Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let mut command = Command::new(executable);
    command
        .arg("--akra-runtime-supervisor")
        .arg(data_argument(desktop_data))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and does not access shared process state.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.spawn()?;
    Ok(())
}

#[cfg(windows)]
fn launch_detached(executable: &Path, desktop_data: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        CREATE_NEW_PROCESS_GROUP, CreateProcessW, DETACHED_PROCESS, PROCESS_INFORMATION,
        STARTF_USESHOWWINDOW, STARTUPINFOW,
    };

    let mut program: Vec<u16> = executable.as_os_str().encode_wide().collect();
    let argument: Vec<u16> = data_argument(desktop_data).encode_wide().collect();
    anyhow::ensure!(
        !program.contains(&0) && !argument.contains(&0) && !argument.contains(&u16::from(b'"')),
        "invalid Desktop runtime path"
    );
    program.push(0);
    // lpApplicationName selects the executable. Quote the data argument for Windows argv parsing.
    let mut argv = vec![u16::from(b'"')];
    argv.extend(&program[..program.len() - 1]);
    argv.extend("\" --akra-runtime-supervisor \"".encode_utf16());
    argv.extend(&argument);
    argv.extend(
        argument
            .iter()
            .rev()
            .take_while(|unit| **unit == u16::from(b'\\')),
    );
    argv.extend([u16::from(b'"'), 0]);
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESHOWWINDOW,
        ..Default::default()
    };
    let mut process = PROCESS_INFORMATION::default();
    // SAFETY: Both strings are nul-terminated and the structures live through this call.
    // Disable inheritance so the detached GUI process cannot hold the CLI caller's pipes open.
    let started = unsafe {
        CreateProcessW(
            program.as_ptr(),
            argv.as_mut_ptr(),
            null(),
            null(),
            0,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
            null(),
            null(),
            &startup,
            &mut process,
        )
    };
    if started == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    // SAFETY: CreateProcessW returned both owned handles. Closing them does not end the process.
    unsafe {
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
    }
    Ok(())
}
