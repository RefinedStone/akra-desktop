use std::fs;
use std::os::unix::fs::PermissionsExt;

use super::*;

struct FixtureDir(PathBuf);

impl Drop for FixtureDir {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!("fixture cleanup failed: {error}");
        }
    }
}

const SECRET_TOKEN: &str = "synthetic-secret-token-7f3a";

/// 가짜 curl 과 자격증명을 둔 adapter 이다. 가짜 curl 은 `script` 이다. 실계정과 네트워크를 쓰지 않는다.
fn fixture_adapter(script: &str) -> (FixtureDir, CloudChatsRestAdapter) {
    let root = std::env::temp_dir().join(format!(
        "akra-cloud-chats-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("system time")
            .as_nanos()
    ));
    fs::create_dir(&root).expect("fixture directory");
    let fixture = FixtureDir(root);
    let auth_path = fixture.0.join("auth.json");
    let curl = fixture.0.join("curl");
    fs::write(
        &curl,
        script.replace("$DIR", &fixture.0.display().to_string()),
    )
    .expect("write curl fixture");
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o700)).expect("make fixture executable");
    fs::write(
        &auth_path,
        format!(r#"{{"tokens":{{"access_token":"{SECRET_TOKEN}","account_id":"account-a"}}}}"#),
    )
    .expect("write credentials");
    let adapter = CloudChatsRestAdapter {
        auth_path,
        curl: Ok(curl),
        cache: Mutex::default(),
    };
    (fixture, adapter)
}

fn read_log(fixture: &FixtureDir, name: &str) -> String {
    fs::read_to_string(fixture.0.join(name)).unwrap_or_default()
}

#[test]
fn a_limited_detail_read_makes_the_list_stale_for_the_same_account() {
    let (_fixture, adapter) = fixture_adapter(
        r#"#!/bin/sh
case "$(cat)" in
    *'/conversation/c-1'*) printf 'HTTP/2 429\r\nRetry-After: 120\r\n\r\n{}\n429' ;;
    *) printf 'HTTP/2 200\r\n\r\n{"items":[{"id":"c-1"}]}\n200' ;;
esac
"#,
    );
    let previous = adapter.list_chats().expect("prime last-good list");
    assert!(matches!(
        adapter.read_chat("c-1"),
        Err(ChatsError::RateLimited {
            retry_after_seconds: Some(120)
        })
    ));

    let limited = adapter.list_chats().expect("serve last-good list");

    assert_eq!(limited.value, previous.value);
    assert!(
        limited.limited.is_some(),
        "a second upstream list would be fresh"
    );
}

#[test]
fn a_record_read_keeps_the_token_out_of_argv_environment_and_errors() {
    let (fixture, adapter) = fixture_adapter(
        r#"#!/bin/sh
cat > "$DIR/stdin.log"
printf '%s\n' "$@" >> "$DIR/argv.log"
env >> "$DIR/env.log"
if [ -e "$DIR/second" ]; then
    printf 'curl failed: %s\n' "$(cat "$DIR/stdin.log")" >&2
    exit 7
fi
: > "$DIR/second"
printf 'HTTP/2 401\r\n\r\n{"echo":"%s"}\n401' "$(cat "$DIR/stdin.log")"
"#,
    );

    let http_error = adapter
        .read_chat_record("c-1")
        .expect_err("HTTP 401 fails")
        .to_string();
    let curl_error = adapter
        .read_chat_record("c-1")
        .expect_err("curl failure fails")
        .to_string();

    assert!(
        read_log(&fixture, "stdin.log").contains(SECRET_TOKEN),
        "the token goes only through stdin"
    );
    for (name, text) in [
        ("argv", read_log(&fixture, "argv.log")),
        ("environment", read_log(&fixture, "env.log")),
        ("HTTP error", http_error),
        ("curl error", curl_error),
    ] {
        assert!(!text.is_empty(), "{name} was not captured");
        assert!(!text.contains(SECRET_TOKEN), "the token leaked into {name}");
    }
    for fixture_json in [
        include_str!("fixtures/text_turn.json"),
        include_str!("fixtures/thinking_turn.json"),
        include_str!("fixtures/tool_call_turn.json"),
        include_str!("fixtures/branched.json"),
    ] {
        assert!(!fixture_json.contains(SECRET_TOKEN));
    }
}

#[test]
fn a_limited_record_read_sends_no_request_before_the_retry_time() {
    let (fixture, adapter) = fixture_adapter(
        r#"#!/bin/sh
cat > /dev/null
printf 'call\n' >> "$DIR/calls.log"
printf 'HTTP/2 429\r\nRetry-After: 120\r\n\r\n{}\n429'
"#,
    );

    for _ in 0..2 {
        assert!(matches!(
            adapter.read_chat_record("c-1"),
            Err(ChatsError::RateLimited {
                retry_after_seconds: Some(1..=120)
            })
        ));
    }
    assert!(matches!(
        adapter.read_chat("c-1"),
        Err(ChatsError::RateLimited { .. })
    ));

    assert_eq!(read_log(&fixture, "calls.log").lines().count(), 1);
}

#[test]
fn a_record_read_parses_the_current_branch() {
    let (_fixture, adapter) = fixture_adapter(
        r#"#!/bin/sh
cat > /dev/null
printf 'HTTP/2 200\r\n\r\n{"title":"T","current_node":"n2","mapping":{"n1":{"parent":null,"message":{"id":"m1","author":{"role":"user"},"content":{"content_type":"text","parts":["hi"]}}},"n2":{"parent":"n1","message":{"id":"m2","author":{"role":"assistant"},"content":{"content_type":"text","parts":["hello"]},"end_turn":true}}}}\n200'
"#,
    );

    let record = adapter.read_chat_record("c-1").expect("reads the record");

    assert_eq!(record.messages.len(), 2);
    assert_eq!(record.messages[1].end_turn, Some(true));
    assert!(adapter.read_chat_record("../x").is_err());
}
