//! 저장소의 원격 주소에서 견줄 것만 남긴다 (#4564).
use http::Uri;

/// `host/path` 이다. 프로토콜, 사용자 이름, 비밀번호는 만들 때 버리므로 이 값을 적거나 출력해도 나오지 않는다.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RepositoryAddress(String);

impl RepositoryAddress {
    /// 알 수 없는 모양과 이 컴퓨터의 경로는 `None` 이다. 틀리게 같다고 하면 남의 대화가 섞이므로 모르면 견주지 않는다.
    pub fn parse(url: &str) -> Option<Self> {
        let url = url.trim();
        let uri: Uri = if url.contains("://") {
            url.parse().ok()?
        } else {
            // `git@host:path` 이다. host 가 한 글자이면 Windows 의 드라이브이다.
            let (host, path) = url.split_once(':')?;
            if host.len() < 2 || host.contains(['/', '\\']) {
                return None;
            }
            let path = path.trim_start_matches('/');
            format!("ssh://{host}/{path}").parse().ok()?
        };
        let usual_port = match uri.scheme_str()? {
            "ssh" => 22,
            "https" => 443,
            "http" => 80,
            "git" => 9418,
            _ => return None,
        };
        let host = uri.host()?.to_ascii_lowercase();
        let path = uri.path().trim_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path);
        // 경로의 `@` 는 잘못 적은 비밀번호의 나머지일 수 있다. query 에도 token 이 들어간다.
        if host.is_empty() || path.is_empty() || path.contains('@') || uri.query().is_some() {
            return None;
        }
        let path = if host == "github.com" {
            path.to_ascii_lowercase()
        } else {
            path.to_owned()
        };
        // 다른 port 는 다른 서버일 수 있다.
        let port = uri.port_u16().filter(|port| *port != usual_port);
        let port = port.map(|port| format!(":{port}")).unwrap_or_default();
        Some(Self(format!("{host}{port}/{path}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(url: &str) -> Option<String> {
        RepositoryAddress::parse(url).map(|address| address.0)
    }

    #[test]
    fn one_repository_has_one_address_in_every_form_and_no_credential() {
        for url in [
            "git@code.example.invalid:team/Sample.git",
            "code.example.invalid:/team/Sample",
            "ssh://git@code.example.invalid/team/Sample.git",
            "ssh://git@code.example.invalid:22/team/Sample",
            "https://code.example.invalid/team/Sample.git",
            "https://Code.Example.invalid:443/team/Sample/",
            "https://made-up-user:made-up-password@code.example.invalid/team/Sample.git",
            " https://made-up-token@code.example.invalid/team/Sample.git\n",
            "http://code.example.invalid/team/Sample",
            "git://code.example.invalid/team/Sample.git",
        ] {
            let found = address(url);
            assert_eq!(found.as_deref(), Some("code.example.invalid/team/Sample"));
        }
        assert_eq!(
            address("https://github.com/Sample-Owner/Sample.git"),
            address("git@github.com:sample-owner/sample.git")
        );
    }

    #[test]
    fn different_repositories_stay_different() {
        let sample = address("https://code.example.invalid/team/sample");
        for url in [
            "https://code.example.invalid/fork/sample",
            "https://code.example.invalid/team/Sample",
            "https://code.example.invalid:8443/team/sample",
            "https://other.example.invalid/team/sample",
        ] {
            assert!(address(url).is_some());
            assert_ne!(address(url), sample, "{url}");
        }
    }

    #[test]
    fn a_path_or_an_unclear_address_is_not_an_address() {
        for url in [
            "",
            "sample",
            "/srv/sample.git",
            "../sample",
            "./made:up",
            "C:\\work\\sample",
            "C:/work/sample",
            "file:///srv/sample.git",
            "file://localhost/srv/sample.git",
            "https://code.example.invalid",
            "https://code.example.invalid/.git",
            "https://code.example.invalid/sample?token=made-up",
            "https://made-up-user:made/up@code.example.invalid/team/sample",
            "https://made-up-user:12/up@code.example.invalid/team/sample",
            "made-up-user:made-up@code.example.invalid:team/sample",
        ] {
            assert_eq!(address(url), None, "{url}");
        }
    }
}
