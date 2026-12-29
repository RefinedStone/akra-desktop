//! One path policy for current files and rename sources. Content is checked separately.
use crate::domain::akra_work::pull_merge::SensitiveChange;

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
    if CI_DIRECTORIES.iter().any(|p| path.contains(p))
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
    } else if DEPENDENCY_FILES.contains(&name)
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
