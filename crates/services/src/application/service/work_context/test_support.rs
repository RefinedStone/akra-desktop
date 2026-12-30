use super::*;
use crate::application::port::outbound::thread_transcript_port::{
    ThreadTextFragment, ThreadTextPage,
};
use crate::application::port::outbound::work_context_store_port::WorkContextLink;
use std::sync::mpsc;

#[derive(Default)]
pub struct FakeTranscript {
    pub pages: Mutex<Vec<ThreadTextPage>>,
    pub requests: Mutex<Vec<Option<String>>>,
}

impl ThreadTranscriptPort for FakeTranscript {
    fn text_after(&self, _thread_id: &str, after: Option<&str>) -> Result<ThreadTextPage> {
        self.requests
            .lock()
            .unwrap()
            .push(after.map(str::to_string));
        let mut pages = self.pages.lock().unwrap();
        Ok(if pages.is_empty() {
            ThreadTextPage::default()
        } else {
            pages.remove(0)
        })
    }
}

#[derive(Default)]
pub struct FakeStore {
    pub links: Mutex<Vec<(String, WorkContextLink)>>,
    pub markers: Mutex<HashMap<String, String>>,
    pub manifests: Mutex<HashMap<(String, String), ContextManifest>>,
    pub link_reads: Mutex<Option<mpsc::Sender<()>>>,
}

pub fn same_document(link: &WorkContextLink, resource: &ExternalResourceRef) -> bool {
    link.resource.kind == resource.kind && link.resource.key == resource.key
}

impl WorkContextStorePort for FakeStore {
    fn save_manifest(&self, repository: &str, manifest: &ContextManifest) -> Result<()> {
        manifest.validate()?;
        self.manifests.lock().unwrap().insert(
            (repository.to_owned(), manifest.id.clone()),
            manifest.clone(),
        );
        Ok(())
    }

    fn load_manifest(&self, repository: &str, id: &str) -> Result<Option<ContextManifest>> {
        Ok(self
            .manifests
            .lock()
            .unwrap()
            .get(&(repository.to_owned(), id.to_owned()))
            .cloned())
    }

    fn set_repository_preference(
        &self,
        repository: &str,
        resource: &ExternalResourceRef,
        preference: ContextPreference,
    ) -> Result<()> {
        let target =
            crate::application::port::outbound::work_context_store_port::preference_scope_kind(
                preference,
            );
        for kind in [WORK_CONTEXT_SCOPE_PIN, WORK_CONTEXT_SCOPE_EXCLUDE] {
            if Some(kind) != target {
                let id = format!("{kind}\0{repository}");
                self.links
                    .lock()
                    .unwrap()
                    .retain(|(scope, link)| scope != &id || !same_document(link, resource));
            }
        }
        if let Some(kind) = target {
            self.link_resources(kind, repository, "user", std::slice::from_ref(resource))?;
        }
        if preference == ContextPreference::Pin {
            self.link_resources(
                WORK_CONTEXT_SCOPE_REPOSITORY,
                repository,
                "user",
                std::slice::from_ref(resource),
            )?;
        }
        Ok(())
    }

    fn link_resources(
        &self,
        scope_kind: &str,
        scope_id: &str,
        source: &str,
        resources: &[ExternalResourceRef],
    ) -> Result<()> {
        let scope_id = format!("{scope_kind}\0{scope_id}");
        let mut links = self.links.lock().unwrap();
        for resource in resources {
            let known = links.iter().any(|(scope, link)| {
                scope == &scope_id
                    && link.resource.kind == resource.kind
                    && link.resource.key == resource.key
            });
            if !known {
                // 확인한 버전은 문서의 값이다. 다른 범위가 적은 값이 새 연결에도 보인다.
                let checked_version = links
                    .iter()
                    .find(|(_, link)| same_document(link, resource))
                    .and_then(|(_, link)| link.checked_version.clone());
                links.push((
                    scope_id.to_string(),
                    WorkContextLink {
                        resource: resource.clone(),
                        source: source.to_string(),
                        first_seen_at: "2026-11-11T00:00:00Z".to_string(),
                        checked_version,
                        read_version: None,
                    },
                ));
            }
        }
        Ok(())
    }
    fn links(&self, scope_kind: &str, scope_id: &str) -> Result<Vec<WorkContextLink>> {
        let scope_id = format!("{scope_kind}\0{scope_id}");
        let links = self
            .links
            .lock()
            .unwrap()
            .iter()
            .filter(|(scope, _)| scope == &scope_id)
            .map(|(_, link)| link.clone())
            .collect();
        if let Some(observer) = self.link_reads.lock().unwrap().as_ref() {
            let _ = observer.send(());
        }
        Ok(links)
    }
    fn scan_marker(&self, _scope_kind: &str, scope_id: &str) -> Result<Option<String>> {
        Ok(self.markers.lock().unwrap().get(scope_id).cloned())
    }
    fn set_scan_marker(&self, _scope_kind: &str, scope_id: &str, marker: &str) -> Result<()> {
        self.markers
            .lock()
            .unwrap()
            .insert(scope_id.to_string(), marker.to_string());
        Ok(())
    }
    fn record_resource_version(
        &self,
        resource: &ExternalResourceRef,
        check: &ResourceVersionCheck,
    ) -> Result<()> {
        for (_, link) in self.links.lock().unwrap().iter_mut() {
            if same_document(link, resource) {
                link.checked_version = Some(check.clone());
            }
        }
        Ok(())
    }
    fn set_read_version(
        &self,
        scope_kind: &str,
        scope_id: &str,
        resource: &ExternalResourceRef,
        version: &str,
        replace: bool,
    ) -> Result<()> {
        let scope_id = format!("{scope_kind}\0{scope_id}");
        for (scope, link) in self.links.lock().unwrap().iter_mut() {
            if scope == &scope_id
                && same_document(link, resource)
                && (replace || link.read_version.is_none())
            {
                link.read_version = Some(version.to_string());
            }
        }
        Ok(())
    }
}

pub struct VersionCheckGate {
    pub started: mpsc::Sender<()>,
    pub release: mpsc::Receiver<()>,
}

/// 문서 키마다 지금 버전을 답하는 가짜 GitHub 이다. 버전이 없는 키는 닿지 않는 문서이다.
#[derive(Default)]
pub struct FakeVersions {
    pub versions: Mutex<HashMap<String, String>>,
    pub asked: Mutex<Vec<String>>,
    pub blocked: Mutex<std::collections::HashSet<String>>,
    pub first_check: Mutex<Option<VersionCheckGate>>,
}

impl FakeVersions {
    pub fn set(&self, key: &str, version: &str) {
        self.versions
            .lock()
            .unwrap()
            .insert(key.to_string(), version.to_string());
    }
}

impl ExternalResourceVersionPort for FakeVersions {
    fn kind(&self) -> &'static str {
        "github"
    }
    fn available(&self, resource: &ExternalResourceRef) -> bool {
        !self.blocked.lock().unwrap().contains(&resource.key)
    }
    fn current_version(&self, resource: &ExternalResourceRef) -> Result<String> {
        let key = &resource.key;
        self.asked.lock().unwrap().push(key.to_string());
        let first_check = self.first_check.lock().unwrap().take();
        if let Some(gate) = first_check {
            gate.started.send(()).unwrap();
            gate.release.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        self.versions
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("the document cannot be read"))
    }
}

/// 시험이 움직이는 시계이다.
pub fn test_clock(start: &str) -> (Clock, Arc<Mutex<DateTime<Utc>>>) {
    let now = Arc::new(Mutex::new(
        DateTime::parse_from_rfc3339(start)
            .unwrap()
            .with_timezone(&Utc),
    ));
    let shared = now.clone();
    (Arc::new(move || *shared.lock().unwrap()), now)
}

pub fn fragment(source: &str, text: &str) -> ThreadTextFragment {
    ThreadTextFragment {
        item_id: String::new(),
        source: source.to_string(),
        text: text.to_string(),
        said_at: None,
    }
}

/// 폴더 이름의 첫 조각을 저장소 식별자로 쓰는 가짜이다. `/one/wt` 와 `/one/main` 은 같은 저장소이다.
pub struct FakeRepositories;

impl RepositoryIdentityPort for FakeRepositories {
    fn repository_identity(&self, cwd: &str) -> Result<String> {
        match cwd.split('/').nth(1) {
            Some(name) if !name.is_empty() => Ok(format!("repo-{name}")),
            _ => bail!("not a repository"),
        }
    }
    fn task_exists(&self, _cwd: &str, task_id: &str) -> Result<bool> {
        Ok(task_id == "T-1")
    }
    fn validate_path(&self, _cwd: &str, path: &str) -> Result<()> {
        if path.starts_with("escape/") {
            bail!("outside fixture repository");
        }
        Ok(())
    }
}

pub fn scope(cwd: &str, scope: ContextScope) -> ContextScopeRequest {
    ContextScopeRequest {
        cwd: cwd.to_string(),
        scope,
    }
}

pub fn attach(scope: ContextScopeRequest, url: &str) -> AttachContextRequest {
    AttachContextRequest {
        scope,
        url: url.to_string(),
        source: "agent".to_string(),
    }
}

pub fn path(path: &str) -> ContextScope {
    ContextScope::Path {
        path: path.to_string(),
    }
}
