//! A single Desktop-approved local connection. Desktop controls it over inherited pipes.
use anyhow::{Result, ensure};
use rand::{Rng, rngs::OsRng};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, IsTerminal, Read};
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, split};
use tokio::time::{Instant, timeout};

use super::desktop_confirmation_bridge::protocol::{
    FrameReader, IO_DEADLINE, MAX_FRAME_BYTES, write_frame,
};
use crate::private_ipc::{
    PrivateIpcListener, connect_owner_checked, require_inherited_pipes, verify_client_owner,
};

const PAIR_DEADLINE: Duration = Duration::from_secs(120);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    request_id: String,
    method: String,
    params: Option<Value>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Done,
    AwaitingUser,
    Denied,
    Stale,
    NeedsUser,
    UserEditing,
    Busy,
    Timeout,
    TooLarge,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Control {
    Configure {
        methods: Vec<String>,
    },
    Decision {
        code: String,
        allow: bool,
    },
    Answer {
        request_id: String,
        status: Status,
        result: Option<Value>,
    },
}

fn valid_methods(methods: &[String]) -> bool {
    !methods.is_empty()
        && methods.len() <= 16
        && methods.iter().enumerate().all(|(index, method)| {
            method.len() <= 48
                && method != "session/pair"
                && method.split('/').all(|part| {
                    !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
                })
                && method.contains('/')
                && !methods[..index].contains(method)
        })
}

fn parse_request(frame: Value) -> Option<Request> {
    let request: Request = serde_json::from_value(frame).ok()?;
    (!request.request_id.is_empty()
        && request.request_id.len() <= 64
        && request
            .request_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')))
    .then_some(request)
}

fn reply(request_id: Option<&str>, status: Status) -> Value {
    json!({"request_id": request_id, "status": status})
}

struct Endpoint(PathBuf);

impl Endpoint {
    fn new() -> Result<Self> {
        Ok(Self(
            akra_native::private_temp::create_private_temp_directory("akra-agent")?,
        ))
    }

    fn address(&self) -> String {
        #[cfg(unix)]
        {
            self.0.join("agent.sock").to_string_lossy().into_owned()
        }
        #[cfg(windows)]
        {
            format!(
                r"\\.\pipe\{}",
                self.0.file_name().unwrap_or_default().to_string_lossy()
            )
        }
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

pub(super) async fn run() -> Result<()> {
    require_inherited_pipes()?;
    let mut control = FrameReader::new(tokio::io::stdin());
    let Some(configuration) = timeout(IO_DEADLINE, control.read()).await?? else {
        return Ok(());
    };
    let Control::Configure { methods } = serde_json::from_value(configuration)? else {
        anyhow::bail!("Desktop agent permissions were not configured");
    };
    ensure!(valid_methods(&methods), "invalid Desktop agent permissions");
    let endpoint = Endpoint::new()?;
    let mut listener = PrivateIpcListener::bind(&endpoint.address())?;
    let mut desktop = tokio::io::stdout();
    write_frame(
        &mut desktop,
        &json!({"type": "ready", "endpoint": listener.endpoint()}),
    )
    .await?;
    let client = tokio::select! {
        accepted = timeout(PAIR_DEADLINE, listener.accept()) => match accepted {
            Ok(client) => client?,
            Err(_) => return Ok(()),
        },
        _ = control.read() => return Ok(()),
    };
    drop(listener);
    let result = match verify_client_owner(&client) {
        Ok(()) => {
            let (input, output) = split(client);
            serve(&mut control, &mut desktop, input, output, &methods).await
        }
        Err(error) => Err(error),
    };
    // Tokio's stdin worker may still be waiting on the next control frame. Tell Desktop
    // to close its pipe explicitly instead of waiting for this process to exit.
    let _ = write_frame(&mut desktop, &json!({"type": "closed"})).await;
    result
}

async fn serve<C, D, R, W>(
    control: &mut FrameReader<C>,
    desktop: &mut D,
    input: R,
    mut output: W,
    methods: &[String],
) -> Result<()>
where
    C: AsyncRead + Unpin,
    D: AsyncWrite + Unpin,
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut input = FrameReader::new(input);
    let first = tokio::select! {
        first = timeout(IO_DEADLINE, input.read()) => first?,
        _ = control.read() => return Ok(()),
    };
    let first = match first {
        Ok(first) => first,
        Err(error) if error.to_string() == "frame limit exceeded" => {
            write_frame(&mut output, &reply(None, Status::TooLarge)).await?;
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };
    let Some(first) = first.and_then(parse_request) else {
        write_frame(&mut output, &reply(None, Status::Denied)).await?;
        return Ok(());
    };
    if first.method != "session/pair" || first.params.is_some() {
        write_frame(&mut output, &reply(Some(&first.request_id), Status::Denied)).await?;
        return Ok(());
    }

    let code = format!("{:06}", OsRng.gen_range(0..1_000_000));
    write_frame(
        &mut output,
        &json!({
            "request_id": first.request_id, "status": Status::AwaitingUser,
            "pairing_code": code, "methods": methods
        }),
    )
    .await?;
    write_frame(desktop, &json!({"type": "pair", "code": code})).await?;
    let status = tokio::select! {
        biased;
        _ = input.read() => Status::Denied,
        decision = timeout(PAIR_DEADLINE, control.read()) => match decision {
            Ok(Ok(Some(frame))) => match serde_json::from_value(frame) {
                Ok(Control::Decision { code: received, allow: true }) if received == code => Status::Done,
                _ => Status::Denied,
            },
            Ok(_) => Status::Stale,
            Err(_) => Status::Timeout,
        },
    };
    drop(code);
    write_frame(&mut output, &reply(Some(&first.request_id), status)).await?;
    if !matches!(status, Status::Done) {
        return Ok(());
    }

    loop {
        let frame = tokio::select! {
            frame = input.read() => frame,
            _ = control.read() => return Ok(()),
        };
        let request = match frame {
            Ok(Some(value)) => parse_request(value),
            Ok(None) => return Ok(()),
            Err(error) if error.to_string() == "frame limit exceeded" => {
                write_frame(&mut output, &reply(None, Status::TooLarge)).await?;
                return Ok(());
            }
            Err(_) => return Ok(()),
        };
        let Some(request) = request else {
            write_frame(&mut output, &reply(None, Status::Denied)).await?;
            continue;
        };
        if !methods.contains(&request.method) {
            write_frame(
                &mut output,
                &reply(Some(&request.request_id), Status::Denied),
            )
            .await?;
            continue;
        }
        write_frame(
            desktop,
            &json!({
                "type": "request", "request_id": request.request_id,
                "method": request.method, "params": request.params
            }),
        )
        .await?;
        match timeout(IO_DEADLINE, control.read()).await {
            Ok(Ok(Some(frame))) => {
                let Ok(Control::Answer {
                    request_id,
                    status,
                    result,
                }) = serde_json::from_value(frame)
                else {
                    write_frame(
                        &mut output,
                        &reply(Some(&request.request_id), Status::Stale),
                    )
                    .await?;
                    return Ok(());
                };
                if request_id != request.request_id {
                    write_frame(
                        &mut output,
                        &reply(Some(&request.request_id), Status::Stale),
                    )
                    .await?;
                    return Ok(());
                }
                let mut response = reply(Some(&request_id), status);
                if let Some(result) = result {
                    response["result"] = result;
                }
                write_frame(&mut output, &response).await?;
            }
            other => {
                let status = if other.is_err() {
                    Status::Timeout
                } else {
                    Status::Stale
                };
                write_frame(&mut output, &reply(Some(&request.request_id), status)).await?;
                return Ok(());
            }
        }
    }
}

fn valid_endpoint(endpoint: &str) -> bool {
    #[cfg(windows)]
    let name = endpoint.strip_prefix(r"\\.\pipe\akra-agent-");
    #[cfg(unix)]
    let name = endpoint
        .strip_prefix("/tmp/akra-agent-")
        .or_else(|| endpoint.strip_prefix("/private/tmp/akra-agent-"))
        .and_then(|rest| rest.strip_suffix("/agent.sock"));
    name.is_some_and(|nonce| {
        nonce.len() == 32
            && nonce
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

pub(super) async fn connect(endpoint: &str) -> Result<()> {
    ensure!(
        valid_endpoint(endpoint),
        "invalid local Desktop agent endpoint"
    );
    // Codes belong in the interactive terminal, never in redirected result output.
    ensure!(
        std::io::stderr().is_terminal(),
        "pairing requires a terminal on stderr"
    );
    let connect = connect_owner_checked(endpoint, Instant::now() + IO_DEADLINE).await?;
    let (input, mut output) = split(connect);
    let mut input = FrameReader::new(input);
    write_frame(
        &mut output,
        &json!({"request_id":"pair","method":"session/pair"}),
    )
    .await?;
    let prompt = timeout(IO_DEADLINE, input.read()).await??;
    let code = prompt
        .as_ref()
        .and_then(|value| value["pairing_code"].as_str());
    let Some(code) =
        code.filter(|value| value.len() == 6 && value.bytes().all(|b| b.is_ascii_digit()))
    else {
        anyhow::bail!("Desktop did not start pairing");
    };
    let methods: Vec<String> = serde_json::from_value(
        prompt
            .as_ref()
            .and_then(|value| value.get("methods"))
            .cloned()
            .unwrap_or_default(),
    )?;
    ensure!(valid_methods(&methods), "invalid Desktop agent permissions");
    eprintln!(
        "Pairing code: {code}. In the Desktop window, approve access to {}.",
        methods.join(", ")
    );
    drop(prompt);
    let Some(result) = timeout(PAIR_DEADLINE, input.read()).await?? else {
        anyhow::bail!("Desktop closed pairing");
    };
    println!("{result}");
    if result["status"] != "done" {
        return Ok(());
    }
    eprintln!(
        r#"Enter one JSON request per line, for example {{"request_id":"1","method":"session/status"}}. EOF disconnects."#
    );
    let mut requests = terminal_requests();
    loop {
        let frame = tokio::select! {
            frame = requests.recv() => frame,
            result = input.read() => {
                if let Some(result) = result? { println!("{result}"); }
                return Ok(());
            }
        };
        let Some(frame) = frame else {
            return Ok(());
        };
        match frame {
            Ok(frame) => write_frame(&mut output, &frame).await?,
            Err(status) => {
                println!("{}", reply(None, status));
                if matches!(status, Status::TooLarge) {
                    return Ok(());
                }
                continue;
            }
        }
        let Some(result) = timeout(IO_DEADLINE, input.read()).await?? else {
            return Ok(());
        };
        println!("{result}");
    }
}

fn terminal_requests() -> tokio::sync::mpsc::Receiver<Result<Value, Status>> {
    let (sender, receiver) = tokio::sync::mpsc::channel(1);
    // A detached blocking thread lets the CLI exit on Desktop disconnect even while a terminal
    // read is waiting for Enter. The buffer is capped before parsing.
    std::thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        loop {
            let mut line = Vec::new();
            match input
                .by_ref()
                .take((MAX_FRAME_BYTES + 1) as u64)
                .read_until(b'\n', &mut line)
            {
                Ok(0) | Err(_) => break,
                Ok(_) if line.len() > MAX_FRAME_BYTES => {
                    let _ = sender.blocking_send(Err(Status::TooLarge));
                    break;
                }
                Ok(_) => {
                    let request = serde_json::from_slice(&line).map_err(|_| Status::Denied);
                    if sender.blocking_send(request).is_err() {
                        break;
                    }
                }
            }
        }
    });
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    async fn exchange(before_approval: bool, wrong_answer_id: bool) {
        let (broker_control, mut control) = duplex(512);
        let (broker_events, events) = duplex(512);
        let (broker_client, mut client) = duplex(512);
        let (input, output) = split(broker_client);
        let (read, write) = split(&mut client);
        let mut read = FrameReader::new(read);
        let mut write = write;
        let mut events = FrameReader::new(events);
        let broker = tokio::spawn(async move {
            serve(
                &mut FrameReader::new(broker_control),
                &mut { broker_events },
                input,
                output,
                &["session/status".to_owned(), "screen/read".to_owned()],
            )
            .await
        });
        let send = |id: &str, method: &str| json!({"request_id":id,"method":method});
        write_frame(&mut write, &send("pair", "session/pair"))
            .await
            .unwrap();
        let prompt = read.read().await.unwrap().unwrap();
        let notice = events.read().await.unwrap().unwrap();
        assert_eq!(prompt["status"], "awaiting_user");
        assert_eq!(prompt["pairing_code"], notice["code"]);

        if before_approval {
            write_frame(&mut write, &send("early", "session/status"))
                .await
                .unwrap();
            assert_eq!(read.read().await.unwrap().unwrap()["status"], "denied");
            assert!(events.read().await.unwrap().is_none());
        } else {
            write_frame(
                &mut control,
                &json!({"type":"decision","code":notice["code"],"allow":true}),
            )
            .await
            .unwrap();
            assert_eq!(read.read().await.unwrap().unwrap()["status"], "done");
            write_frame(&mut write, &send("reuse", "session/pair"))
                .await
                .unwrap();
            assert_eq!(read.read().await.unwrap().unwrap()["status"], "denied");
            write_frame(&mut write, &send("unknown", "panel/open"))
                .await
                .unwrap();
            assert_eq!(read.read().await.unwrap().unwrap()["status"], "denied");
            write_frame(&mut write, &send("screen", "screen/read"))
                .await
                .unwrap();
            let request = events.read().await.unwrap().unwrap();
            assert_eq!(request["method"], "screen/read");
            write_frame(
                &mut control,
                &json!({"type":"answer","request_id":"screen","status":"user_editing"}),
            )
            .await
            .unwrap();
            assert_eq!(
                read.read().await.unwrap().unwrap()["status"],
                "user_editing"
            );
            write_frame(&mut write, &send("req_01", "session/status"))
                .await
                .unwrap();
            let request = events.read().await.unwrap().unwrap();
            assert_eq!(request["request_id"], "req_01");
            let id = if wrong_answer_id { "old" } else { "req_01" };
            write_frame(
                &mut control,
                &json!({"type":"answer","request_id":id,"status":"done"}),
            )
            .await
            .unwrap();
            let reply = read.read().await.unwrap().unwrap();
            assert_eq!(reply["request_id"], "req_01");
            assert_eq!(
                reply["status"],
                if wrong_answer_id { "stale" } else { "done" }
            );
        }
        drop(control);
        assert!(read.read().await.unwrap().is_none());
        broker.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn requests_before_approval_are_denied_and_connection_is_closed() {
        exchange(true, false).await;
    }

    #[tokio::test]
    async fn approval_is_used_once_and_parent_disconnect_revokes_the_session() {
        exchange(false, false).await;
    }

    #[tokio::test]
    async fn answer_for_another_request_revokes_the_session() {
        exchange(false, true).await;
    }

    #[test]
    fn rejects_nonlocal_or_nonbroker_names_before_connecting() {
        let nonce = "a".repeat(32);
        #[cfg(windows)]
        let local = format!(r"\\.\pipe\akra-agent-{nonce}");
        #[cfg(unix)]
        let local = format!("/tmp/akra-agent-{nonce}/agent.sock");
        assert!(valid_endpoint(&local));
        assert!(!valid_endpoint(&format!(
            r"\\remote\pipe\akra-agent-{nonce}"
        )));
        assert!(!valid_endpoint(&format!("{local}/../other")));
    }
}
