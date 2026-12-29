use super::*;
use std::fs;

struct Fixture {
    root: PathBuf,
    repository: WorkRepository,
}

impl Fixture {
    fn new() -> Self {
        let name = format!("akra-work-code-{:016x}", rand::random::<u64>());
        let root = crate::test_utils::platform_safe_temp_dir().join(name);
        crate::private_directory::ensure_private_directory(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let repository = WorkRepository {
            id: "R_1".into(),
            workspace: root.to_str().unwrap().into(),
            base_branch: "dev".into(),
        };
        let fixture = Self { root, repository };
        fixture.git(&["init", "-q", "-b", "main"]);
        fixture.git(&["config", "user.name", "Fixture"]);
        fixture.git(&["config", "user.email", "fixture@example.invalid"]);
        fixture.git(&["config", "core.autocrlf", "false"]);
        fixture
    }

    fn git(&self, args: &[&str]) {
        let mut command = crate::test_utils::git_command();
        let output = command.arg("-C").arg(&self.root).args(args).output();
        let output = output.unwrap();
        assert!(output.status.success(), "{args:?} {output:?}");
    }

    fn write(&self, path: &str, bytes: &[u8]) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn commit(&self) {
        self.git(&["add", "-A", "-f"]);
        self.git(&["commit", "-q", "-m", "fixture"]);
    }

    fn paths(&self) -> Vec<String> {
        GitAkraWorkCodeAdapter.paths(&self.repository).unwrap()
    }

    fn read(&self, paths: &[&str]) -> Vec<(String, String)> {
        let paths: Vec<String> = paths.iter().map(|path| (*path).into()).collect();
        let files = GitAkraWorkCodeAdapter.read(&self.repository, &paths);
        let files = files.unwrap().into_iter();
        files.map(|file| (file.path, file.text)).collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn only_committed_text_that_may_be_shared_is_listed_and_read() {
    let fixture = Fixture::new();
    let key = format!("key = \"ghp_{}\"\n", "a1B2".repeat(9));
    fixture.write("app/write.rs", b"fn write() {}\n");
    fixture.write("app/key.rs", key.as_bytes());
    fixture.write("app/big.rs", &vec![b'a'; MAX_FILE_BYTES + 1]);
    fixture.write("app/data.bin", &[0, 159, 146, 150]);
    fixture.write("logo.png", b"png");
    fixture.write(".env", b"A=1\n");
    fixture.write("deploy/.env.local", b"A=1\n");
    fixture.write(".github/workflows/ci.yml", b"on: push\n");
    fixture.write("deploy/Server.PEM", b"pem\n");
    fixture.commit();
    fixture.write("app/write.rs", b"not committed\n");
    fixture.write("app/new.rs", b"not committed\n");
    assert_eq!(
        fixture.paths(),
        ["app/big.rs", "app/data.bin", "app/key.rs", "app/write.rs"]
    );
    let asked = [
        "app/big.rs",
        "app/data.bin",
        "app/gone.rs",
        "app/key.rs",
        "app/write.rs",
    ];
    assert_eq!(
        fixture.read(&asked),
        [("app/write.rs".into(), "fn write() {}\n".into())]
    );
    let refused = GitAkraWorkCodeAdapter.read(&fixture.repository, &["deploy/.env.local".into()]);
    assert!(refused.is_err());
}

#[test]
fn the_development_branch_is_read_even_when_another_branch_is_open() {
    let fixture = Fixture::new();
    fixture.write("a.rs", b"dev\n");
    fixture.commit();
    fixture.git(&["update-ref", "refs/remotes/origin/dev", "HEAD"]);
    fixture.write("a.rs", b"mine\n");
    fixture.write("b.rs", b"mine\n");
    fixture.commit();
    assert_eq!(fixture.paths(), ["a.rs"]);
    assert_eq!(fixture.read(&["a.rs"]), [("a.rs".into(), "dev\n".into())]);
}

#[test]
fn a_folder_that_is_not_the_repository_is_an_error_and_not_an_empty_repository() {
    let mut fixture = Fixture::new();
    fixture.write("app/a.rs", b"a\n");
    fixture.commit();
    fixture.repository.workspace.push_str("/app");
    assert!(GitAkraWorkCodeAdapter.paths(&fixture.repository).is_err());
}
