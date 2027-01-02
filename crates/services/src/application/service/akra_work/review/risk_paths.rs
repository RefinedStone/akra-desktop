//! One path policy for current files and rename sources. Content is checked separately.
use crate::domain::akra_work::pull_merge::SensitiveChange;

// These repository-owned files select CI contracts and configure branch rules.
// Keep the list aligned with docs/reference/ci-branch-strategy.md and their consumers.
const REPOSITORY_CI_FILES: &[&str] = &[
    "deny.toml",
    "sonar-project.properties",
    "scripts/ci-crate-ownership.json",
    "scripts/ci-dev-policy.json",
    "scripts/ci-quality-policy.json",
    "scripts/ci-quality-gitleaks.toml",
    "scripts/ci-quality-gitleaks-exceptions.json",
];

const CI_DIRECTORIES: &[&str] = &[
    ".github/workflows/",
    ".github/actions/",
    ".circleci/",
    ".buildkite/",
    ".gitlab/",
    ".teamcity/",
    ".tekton/",
    ".woodpecker/",
];
const CI_FILES: &[&str] = &[
    "jenkinsfile",
    ".travis.yml",
    ".drone.yml",
    ".drone.yaml",
    ".woodpecker.yml",
    ".woodpecker.yaml",
    ".cirrus.yml",
    ".appveyor.yml",
    "appveyor.yml",
    "azure-pipelines.yml",
    "azure-pipelines.yaml",
    "bitbucket-pipelines.yml",
    "bitrise.yml",
    "bitrise.yaml",
    ".taskcluster.yml",
];
const DEPENDENCY_FILES: &[&str] = &[
    "build.rs",
    "setup.py",
    "setup.cfg",
    "cargo.toml",
    "package.json",
    "npm-shrinkwrap.json",
    "pyproject.toml",
    ".npmrc",
    ".yarnrc",
    ".yarnrc.yml",
    ".pnpmfile.cjs",
    "makefile",
    "pipfile",
    "gemfile",
    "go.mod",
    "go.sum",
    "go.work",
    "pom.xml",
    "ivy.xml",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    "gradle.properties",
    "gradle-wrapper.properties",
    "composer.json",
    "deno.json",
    "deno.jsonc",
    "pubspec.yaml",
    "packages.config",
    "nuget.config",
    "directory.packages.props",
    "directory.build.props",
    "directory.build.targets",
    "package.swift",
    "package.resolved",
    "podfile",
    "cartfile",
    "cartfile.resolved",
    "environment.yml",
    "environment.yaml",
    "vcpkg.json",
    "conanfile.py",
    "conanfile.txt",
    "mix.exs",
    "deps.edn",
    "project.clj",
];
const DEPENDENCY_SUFFIXES: &[&str] = &[".csproj", ".fsproj", ".vbproj", ".gemspec", ".podspec"];

pub(super) fn sensitive_path(path: &str) -> Option<SensitiveChange> {
    use SensitiveChange::*;
    let path = path.to_lowercase();
    let name = path.rsplit('/').next().unwrap_or_default();
    if path == "scripts/ci-branch-rules.json" {
        Some(RepositoryRules)
    } else if REPOSITORY_CI_FILES.contains(&path.as_str())
        || CI_DIRECTORIES.iter().any(|p| path.contains(p))
        || CI_FILES.contains(&name)
        || name.contains("gitlab-ci")
    {
        Some(CiConfiguration)
    } else if path.starts_with(".github/")
        || path.contains("ruleset")
        || matches!(name, "codeowners" | ".gitattributes" | ".gitmodules")
    {
        Some(RepositoryRules)
    } else if ["secret", "credential", ".env", ".pem", ".key"]
        .iter()
        .any(|s| path.contains(s))
    {
        Some(Secrets)
    } else if ["permission", "auth", "policy", "access", "privilege"]
        .iter()
        .any(|s| path.contains(s))
    {
        Some(Permissions)
    } else if path == "scripts/ci-python-requirements.txt"
        || DEPENDENCY_FILES.contains(&name)
        || DEPENDENCY_SUFFIXES
            .iter()
            .any(|suffix| name.ends_with(suffix))
        || name.contains("lock")
        || (name.starts_with("requirements") && (name.ends_with(".txt") || name.ends_with(".in")))
        || path.contains("install")
        || path.ends_with(".cargo/config.toml")
        || path.ends_with(".cargo/config")
    {
        Some(DependencyInstallScripts)
    } else {
        None
    }
}
