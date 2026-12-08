//! Windows Gateway naming shares the existing authority-profile identity unchanged.
use super::*;
use std::fs;
use std::process::Command;
use std::time::Duration;

struct ProfileFixture(PathBuf);
impl ProfileFixture {
    fn new() -> Self {
        let root = crate::test_utils::platform_safe_temp_dir().join(format!(
            "akra-gateway-profile-{}-{:016x}",
            std::process::id(),
            rand::random::<u64>()
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn endpoint(&self, name: &str) -> String {
        let profile = profile_at(self.0.join(name)).unwrap();
        crate::gateway_endpoint::windows_pipe_name(&profile.id).unwrap()
    }
}
impl Drop for ProfileFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn gateway_pipe_keeps_exact_profile_identity_before_and_after_creation() {
    let fixture = ProfileFixture::new();
    let before = fixture.endpoint("MixedProfileName");
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 0);
    fs::create_dir(fixture.0.join("MixedProfileName")).unwrap();
    assert_eq!(before, fixture.endpoint("MixedProfileName"));
    assert_ne!(before, fixture.endpoint("OtherProfile"));

    let canonical = profile_at(fixture.0.join("MixedProfileName")).unwrap();
    let alias = PathBuf::from(
        fixture
            .0
            .join("MixedProfileName")
            .to_str()
            .unwrap()
            .to_ascii_uppercase(),
    );
    let alias = profile_at(alias).unwrap();
    assert_eq!(canonical.id, alias.id);
    assert_eq!(
        before,
        crate::gateway_endpoint::windows_pipe_name(&alias.id).unwrap()
    );
    assert!(before.ends_with(&format!("-{}", canonical.id)));
    for invalid in ["".to_string(), "a".repeat(63), "g".repeat(64)] {
        assert!(crate::gateway_endpoint::windows_pipe_name(&invalid).is_err());
    }
}

#[test]
fn gateway_pipe_resolves_supported_ancestor_junction_but_rejects_junction_profile_root() {
    let fixture = ProfileFixture::new();
    let actual = fixture.0.join("actual");
    let home = actual.join("Profile");
    fs::create_dir_all(&home).unwrap();
    let alias = fixture.0.join("alias");
    let mut command = Command::new("cmd");
    command
        .args(["/C", "mklink", "/J"])
        .arg(&alias)
        .arg(&actual)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let output = crate::subprocess::wait_with_output_timeout(
        crate::subprocess::spawn(&mut command).unwrap(),
        "Gateway profile junction fixture",
        Duration::from_secs(30),
    )
    .unwrap();
    assert!(output.status.success());

    let direct = profile_at(home).unwrap();
    let through_ancestor = profile_at(alias.join("Profile")).unwrap();
    assert_eq!(direct.id, through_ancestor.id);
    assert_eq!(
        crate::gateway_endpoint::windows_pipe_name(&direct.id).unwrap(),
        crate::gateway_endpoint::windows_pipe_name(&through_ancestor.id).unwrap()
    );
    assert!(profile_at(alias.clone()).is_err());
    fs::remove_dir(alias).unwrap();
    assert!(actual.join("Profile").is_dir());
}

#[tokio::test]
async fn two_profile_named_pipes_exchange_separate_data_and_reject_duplicate_owner() {
    use crate::private_ipc::PrivateIpcListener;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::windows::named_pipe::ClientOptions;

    let fixture = ProfileFixture::new();
    let first = fixture.endpoint("first");
    let second = fixture.endpoint("second");
    assert_ne!(first, second);
    let mut first_listener = PrivateIpcListener::bind(&first).unwrap();
    let mut second_listener = PrivateIpcListener::bind(&second).unwrap();
    assert!(PrivateIpcListener::bind(&fixture.endpoint("first")).is_err());

    tokio::time::timeout(Duration::from_secs(5), async {
        let mut first_client = ClientOptions::new().open(&first).unwrap();
        let mut second_client = ClientOptions::new().open(&second).unwrap();
        let mut first_server = first_listener.accept().await.unwrap();
        let mut second_server = second_listener.accept().await.unwrap();
        first_client.write_all(b"first").await.unwrap();
        second_client.write_all(b"other").await.unwrap();
        let mut received = [0_u8; 5];
        first_server.read_exact(&mut received).await.unwrap();
        assert_eq!(&received, b"first");
        second_server.read_exact(&mut received).await.unwrap();
        assert_eq!(&received, b"other");
        first_server.write_all(b"one").await.unwrap();
        second_server.write_all(b"two").await.unwrap();
        let mut reply = [0_u8; 3];
        first_client.read_exact(&mut reply).await.unwrap();
        assert_eq!(&reply, b"one");
        second_client.read_exact(&mut reply).await.unwrap();
        assert_eq!(&reply, b"two");
    })
    .await
    .expect("each client must exchange data only with its own profile pipe");

    drop(first_listener);
    drop(second_listener);
    // IOCP completes cancelled registrations asynchronously after the handles are dropped.
    let restarted = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(listener) = PrivateIpcListener::bind(&first) {
                break listener;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the original profile pipe must become available after its owner closes");
    assert_eq!(restarted.endpoint(), first);
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 0);
}
